//! SET: environment variables, `/A` arithmetic and `/P` prompts.

use crate::io::{self, errln, out, outln};
use crate::shell::Shell;
use crate::win::*;

pub fn set(sh: &mut Shell, args: &str) -> i32 {
    let a = args.trim_start_matches([' ', '\t']);
    if a.is_empty() {
        for (k, v) in env_entries(&env_block()) {
            if !k.starts_with('=') {
                outln(&format!("{k}={v}"));
            }
        }
        return 0;
    }
    if !sh.ext {
        // SET as it was before command extensions: name=value and nothing else. No /A, no /P, no
        // quotes around the pair, no listing by the start of a name.
        return match a.find('=') {
            Some(eq) if eq > 0 && !a.starts_with('"') && !a[eq + 1..].starts_with('=') => {
                let value = &a[eq + 1..];
                set_env(&a[..eq], if value.is_empty() { None } else { Some(value) });
                0
            }
            _ => {
                errln(super::files::SYNTAX);
                1
            }
        };
    }
    if a.as_bytes().get(..2).is_some_and(|s| s.eq_ignore_ascii_case(b"/a")) {
        return arith(sh, &a[2..]);
    }
    let (prompted, a) = if a.as_bytes().get(..2).is_some_and(|s| s.eq_ignore_ascii_case(b"/p")) {
        (true, a[2..].trim_start_matches([' ', '\t']))
    } else {
        (false, a)
    };
    if !prompted && a.starts_with('/') {
        errln(super::files::SYNTAX); // no such switch
        return 1;
    }
    // set "name=value": the quotes are not part of it, and anything after the last quote is ignored
    let text = match a.strip_prefix('"') {
        Some(body) => match body.rfind('"') {
            Some(i) => &body[..i],
            None => body,
        },
        None => a,
    };
    let Some(eq) = text.find('=') else {
        if prompted {
            errln("The syntax of the command is incorrect.");
            return 1;
        }
        // no `=`: list the variables that start with this text
        let prefix = text.trim_end();
        let mut any = false;
        for (k, v) in env_entries(&env_block()) {
            if !k.starts_with('=')
                && k.len() >= prefix.len()
                && k.is_char_boundary(prefix.len())
                && k[..prefix.len()].eq_ignore_ascii_case(prefix)
            {
                outln(&format!("{k}={v}"));
                any = true;
            }
        }
        if !any {
            errln(&format!("Environment variable {text} not defined"));
            return 1;
        }
        return 0;
    };
    if eq == 0 && !prompted {
        errln("The syntax of the command is incorrect.");
        return 1;
    }
    let (name, value) = (&text[..eq], &text[eq + 1..]);
    if prompted {
        // Blanks in front of the prompt are dropped, in front of and inside its own quotes:
        // set /p x="  Name: " shows "Name: ". Text after the closing quote is ignored.
        let blank = [' ', '\t'];
        let p = value.trim_start_matches(blank);
        let p = match p.strip_prefix('"') {
            Some(body) => match body.rfind('"') {
                Some(i) => &body[..i],
                None => body,
            },
            None => p,
        };
        let p = p.trim_start_matches(blank);
        if p.starts_with('=') {
            errln("The syntax of the command is incorrect.");
            return 1;
        }
        out(p);
        return match io::read_answer() {
            Some(line) if !line.is_empty() => {
                // `set /p =text` has no variable: it only shows the text and waits for the line
                if !name.is_empty() {
                    set_env(name, Some(&line));
                }
                0
            }
            Some(_) => 1,
            None => {
                if sh.in_batch() && io::is_console(io::stdin()) {
                    out("^C"); // Ctrl+C at the question, inside a batch file
                }
                1
            }
        };
    }
    if value.is_empty() {
        set_env(name, None);
        return 0;
    }
    set_env(name, Some(value));
    0
}

// ---- SET /A --------------------------------------------------------------------------------------

const UNBALANCED: i32 = 1073750988;
const MISSING_OPERAND: i32 = 1073750989;
const MISSING_OPERATOR: i32 = 1073750990;
const BAD_NUMBER: i32 = 1073750991;
const TOO_BIG: i32 = 1073750992;
const DIV_ZERO: i32 = 1073750993;

fn message(code: i32) -> &'static str {
    match code {
        UNBALANCED => "Unbalanced parenthesis.",
        MISSING_OPERAND => "Missing operand.",
        MISSING_OPERATOR => "Missing operator.",
        TOO_BIG => "Invalid number.  Numbers are limited to 32-bits of precision.",
        BAD_NUMBER => "Invalid number.  Numeric constants are either decimal (17),\r\nhexadecimal (0x11), or octal (021).",
        _ => "Divide by zero error.",
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Num(i32),
    Name(String),
    Op(&'static str),
}

const OPS: [&str; 26] = [
    "<<=", ">>=", "<<", ">>", "+=", "-=", "*=", "/=", "%=", "&=", "^=", "|=", "(", ")", "!", "~", "-", "*", "/", "%", "+", "&", "^", "|",
    "=", ",",
];

fn number(text: &str) -> Result<i32, i32> {
    let (digits, radix) = if let Some(h) = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        (h, 16)
    } else if text.len() > 1 && text.starts_with('0') {
        (&text[1..], 8)
    } else {
        (text, 10)
    };
    if digits.is_empty() || !digits.chars().all(|c| c.is_digit(radix)) {
        return Err(BAD_NUMBER);
    }
    match u64::from_str_radix(digits, radix) {
        // hex and octal may fill all 32 bits; decimal is signed
        Ok(v) if radix != 10 && v <= u32::MAX as u64 => Ok(v as u32 as i32),
        Ok(v) if v <= i32::MAX as u64 => Ok(v as i32),
        _ => Err(TOO_BIG),
    }
}

fn lex(src: &str) -> Result<Vec<Tok>, i32> {
    let cs: Vec<char> = src.chars().collect();
    let mut toks = Vec::new();
    let mut i = 0;
    let is_op_char = |c: char| "()!~-*/%+&^|=,<>".contains(c);
    while i < cs.len() {
        let c = cs[i];
        if c.is_whitespace() || c == '"' {
            i += 1;
            continue;
        }
        if c.is_ascii_digit() {
            let start = i;
            while i < cs.len() && cs[i].is_ascii_alphanumeric() {
                i += 1;
            }
            toks.push(Tok::Num(number(&cs[start..i].iter().collect::<String>())?));
            continue;
        }
        if is_op_char(c) {
            let rest: String = cs[i..(i + 3).min(cs.len())].iter().collect();
            match OPS.iter().find(|op| rest.starts_with(**op)) {
                Some(op) => {
                    toks.push(Tok::Op(op));
                    i += op.len();
                }
                None => return Err(if toks.is_empty() { MISSING_OPERAND } else { MISSING_OPERATOR }),
            }
            continue;
        }
        let start = i;
        while i < cs.len() && !cs[i].is_whitespace() && !is_op_char(cs[i]) && cs[i] != '"' {
            i += 1;
        }
        toks.push(Tok::Name(cs[start..i].iter().collect()));
    }
    Ok(toks)
}

struct Calc<'a> {
    toks: Vec<Tok>,
    i: usize,
    sh: &'a Shell,
}

impl Calc<'_> {
    fn op(&self) -> Option<&'static str> {
        match self.toks.get(self.i) {
            Some(Tok::Op(o)) => Some(o),
            _ => None,
        }
    }
    fn value_of(&self, name: &str) -> i32 {
        let v = self.sh.var(name).unwrap_or_default();
        let t = v.trim();
        let (neg, body) = match t.strip_prefix('-') {
            Some(r) => (true, r),
            None => (false, t),
        };
        let n = number(body).unwrap_or(0);
        if neg {
            n.wrapping_neg()
        } else {
            n
        }
    }
    fn sequence(&mut self) -> Result<i32, i32> {
        let mut v = self.assign()?;
        while self.op() == Some(",") {
            self.i += 1;
            v = self.assign()?;
        }
        Ok(v)
    }
    fn assign(&mut self) -> Result<i32, i32> {
        if let (Some(Tok::Name(name)), Some(Tok::Op(op))) = (self.toks.get(self.i).cloned(), self.toks.get(self.i + 1).cloned()) {
            if matches!(op, "=" | "+=" | "-=" | "*=" | "/=" | "%=" | "&=" | "^=" | "|=" | "<<=" | ">>=") {
                self.i += 2;
                let rhs = self.assign()?;
                let v = if op == "=" { rhs } else { binary(&op[..op.len() - 1], self.value_of(&name), rhs)? };
                set_env(&name, Some(&v.to_string()));
                return Ok(v);
            }
        }
        self.level(0)
    }
    /// Binary operators, loosest first.
    fn level(&mut self, lvl: usize) -> Result<i32, i32> {
        const LEVELS: [&[&str]; 6] = [&["|"], &["^"], &["&"], &["<<", ">>"], &["+", "-"], &["*", "/", "%"]];
        if lvl == LEVELS.len() {
            return self.unary();
        }
        let mut v = self.level(lvl + 1)?;
        while let Some(op) = self.op().filter(|o| LEVELS[lvl].contains(o)) {
            self.i += 1;
            let rhs = self.level(lvl + 1)?;
            v = binary(op, v, rhs)?;
        }
        Ok(v)
    }
    fn unary(&mut self) -> Result<i32, i32> {
        match self.op() {
            Some("!") => {
                self.i += 1;
                Ok((self.unary()? == 0) as i32)
            }
            Some("~") => {
                self.i += 1;
                Ok(!self.unary()?)
            }
            Some("-") => {
                self.i += 1;
                Ok(self.unary()?.wrapping_neg())
            }
            Some("+") => {
                self.i += 1;
                self.unary()
            }
            _ => self.primary(),
        }
    }
    fn primary(&mut self) -> Result<i32, i32> {
        match self.toks.get(self.i).cloned() {
            Some(Tok::Num(n)) => {
                self.i += 1;
                Ok(n)
            }
            Some(Tok::Name(n)) => {
                self.i += 1;
                Ok(self.value_of(&n))
            }
            Some(Tok::Op("(")) => {
                self.i += 1;
                let v = self.sequence()?;
                if self.op() != Some(")") {
                    return Err(UNBALANCED);
                }
                self.i += 1;
                Ok(v)
            }
            _ => Err(MISSING_OPERAND),
        }
    }
}

fn binary(op: &str, a: i32, b: i32) -> Result<i32, i32> {
    Ok(match op {
        "|" => a | b,
        "^" => a ^ b,
        "&" => a & b,
        "<<" => {
            if (0..32).contains(&b) {
                a.wrapping_shl(b as u32)
            } else {
                0
            }
        }
        ">>" => {
            if (0..32).contains(&b) {
                a >> b
            } else if a < 0 {
                -1
            } else {
                0
            }
        }
        "+" => a.wrapping_add(b),
        "-" => a.wrapping_sub(b),
        "*" => a.wrapping_mul(b),
        "/" => {
            if b == 0 {
                return Err(DIV_ZERO);
            }
            a.wrapping_div(b)
        }
        _ => {
            if b == 0 {
                return Err(DIV_ZERO);
            }
            a.wrapping_rem(b)
        }
    })
}

fn evaluate(sh: &Shell, expr: &str) -> Result<i32, i32> {
    let toks = lex(expr)?;
    if toks.is_empty() {
        return Err(MISSING_OPERAND);
    }
    let mut c = Calc { toks, i: 0, sh };
    let v = c.sequence()?;
    if c.i < c.toks.len() {
        return Err(MISSING_OPERATOR);
    }
    Ok(v)
}

fn arith(sh: &mut Shell, expr: &str) -> i32 {
    if expr.trim().is_empty() {
        errln(super::files::SYNTAX);
        return 1;
    }
    match evaluate(sh, expr) {
        Ok(v) => {
            // typed at the prompt, the result is shown; in a batch file it is not
            if !sh.in_batch() {
                out(&v.to_string());
            }
            0
        }
        Err(code) => {
            errln(message(code));
            code
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eval(e: &str) -> Result<i32, i32> {
        evaluate(&Shell::new(), e)
    }

    #[test]
    fn arithmetic() {
        assert_eq!(eval("1+2*3"), Ok(7));
        assert_eq!(eval("(1+2)*3"), Ok(9));
        assert_eq!(eval("7/2"), Ok(3));
        assert_eq!(eval("-5 % 3"), Ok(-2));
        assert_eq!(eval("~5"), Ok(-6));
        assert_eq!(eval("!0"), Ok(1));
        assert_eq!(eval("0x10+010"), Ok(24));
        assert_eq!(eval("1<<4 | 3"), Ok(19));
        assert_eq!(eval("\"6 & 3\""), Ok(2));
        assert_eq!(eval("2147483647+1"), Ok(i32::MIN));
        assert_eq!(eval("1,2,3"), Ok(3));
    }

    #[test]
    fn errors() {
        assert_eq!(eval("1/0"), Err(DIV_ZERO));
        assert_eq!(eval("1 2"), Err(MISSING_OPERATOR));
        assert_eq!(eval("1+"), Err(MISSING_OPERAND));
        assert_eq!(eval("(1+2"), Err(UNBALANCED));
        assert_eq!(eval("09"), Err(BAD_NUMBER));
    }

    #[test]
    fn variables_and_assignment() {
        set_env("CMDRS_T1", Some("5"));
        assert_eq!(eval("CMDRS_T1*2"), Ok(10));
        assert_eq!(eval("CMDRS_T2=CMDRS_T1+=3"), Ok(8));
        assert_eq!(get_env("CMDRS_T1").as_deref(), Some("8"));
        assert_eq!(get_env("CMDRS_T2").as_deref(), Some("8"));
        assert_eq!(eval("CMDRS_UNDEFINED+1"), Ok(1));
        set_env("CMDRS_T1", None);
        set_env("CMDRS_T2", None);
    }
}
