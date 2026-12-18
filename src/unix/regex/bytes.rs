//! A line of a file as text that can be searched, and back to the very bytes it was made of.

use crate::io;
use crate::shell::console_cp;
use crate::win::CP_UTF8;
use std::borrow::Cow;

/// How the bytes of a line were read.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Enc {
    Utf8,
    /// not UTF-8, but text in the console's code page
    Page(u32),
    /// neither: the bytes that mean nothing are kept as characters of the last private plane
    Raw,
}

const STRAY: u32 = 0x10FF00;

fn stray(c: char) -> Option<u8> {
    u8::try_from((c as u32).checked_sub(STRAY)?).ok()
}

/// Bytes as text, in a way that `bytes` can undo.
pub fn text(b: &[u8]) -> (Cow<'_, str>, Enc) {
    if let Ok(s) = std::str::from_utf8(b) {
        return (Cow::Borrowed(s), Enc::Utf8);
    }
    let cp = console_cp();
    if cp != CP_UTF8 {
        let s = io::decode(b, cp);
        if io::encode(&s, cp) == b {
            return (Cow::Owned(s), Enc::Page(cp));
        }
    }
    (Cow::Owned(raw(b)), Enc::Raw)
}

fn raw(b: &[u8]) -> String {
    let mut s = String::with_capacity(b.len() + 16);
    let odd = |s: &mut String, bytes: &[u8]| s.extend(bytes.iter().filter_map(|b| char::from_u32(STRAY + *b as u32)));
    for chunk in b.utf8_chunks() {
        for c in chunk.valid().chars() {
            if stray(c).is_some() {
                odd(&mut s, c.encode_utf8(&mut [0; 4]).as_bytes());
            } else {
                s.push(c);
            }
        }
        odd(&mut s, chunk.invalid());
    }
    s
}

/// Text back as the bytes of its line. What a script added and the code page does not have is UTF-8 then,
/// as it is in the script.
pub fn bytes(s: &str, enc: Enc) -> Cow<'_, [u8]> {
    match enc {
        Enc::Utf8 => Cow::Borrowed(s.as_bytes()),
        _ if s.is_ascii() => Cow::Borrowed(s.as_bytes()),
        Enc::Raw => {
            let mut out = Vec::with_capacity(s.len());
            for c in s.chars() {
                match stray(c) {
                    Some(b) => out.push(b),
                    None => out.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes()),
                }
            }
            Cow::Owned(out)
        }
        Enc::Page(cp) => {
            let whole = io::encode(s, cp);
            if io::decode(&whole, cp) == s {
                return Cow::Owned(whole);
            }
            let mut out = Vec::with_capacity(s.len());
            for c in s.chars() {
                let one = c.to_string();
                let b = io::encode(&one, cp);
                out.extend_from_slice(if io::decode(&b, cp) == one { &b } else { one.as_bytes() });
            }
            Cow::Owned(out)
        }
    }
}

/// Text with the way to write it.
#[derive(Clone, Debug)]
pub struct Piece {
    pub text: String,
    pub enc: Enc,
}

impl Default for Piece {
    fn default() -> Piece {
        Piece { text: String::new(), enc: Enc::Utf8 }
    }
}

impl Piece {
    pub fn new(b: &[u8]) -> Piece {
        let (text, enc) = text(b);
        Piece { text: text.into_owned(), enc }
    }

    pub fn bytes(&self) -> Cow<'_, [u8]> {
        bytes(&self.text, self.enc)
    }

    /// Add a separator and another text. When they were read in different ways, both are made raw bytes.
    pub fn join(&mut self, by: char, other: &Piece) {
        self.text.push(by);
        if self.enc != other.enc {
            if self.text.is_ascii() {
                self.enc = other.enc;
            } else if !other.text.is_ascii() {
                self.text = raw(&self.bytes());
                self.enc = Enc::Raw;
                self.text.push_str(&raw(&other.bytes()));
                return;
            }
        }
        self.text.push_str(&other.text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn there_and_back() {
        for b in [&b"plain"[..], "caf\u{e9}".as_bytes(), b"caf\xe9 \xff\xfe\x80", b"\xf4\x8f\xbe\x80 \xff", b"\xc3", b""] {
            assert_eq!(&*bytes(&raw(b), Enc::Raw), b);
            let (s, enc) = text(b);
            assert_eq!(&*bytes(&s, enc), b);
        }
        let mut a = Piece::new("caf\u{e9}".as_bytes());
        a.join('\n', &Piece { text: raw(b"\xe9"), enc: Enc::Raw });
        a.join('\n', &Piece::new(b"x"));
        assert_eq!(&*a.bytes(), b"caf\xc3\xa9\n\xe9\nx");
        // a code page with bytes it has no character for
        let mut a = Piece { text: "\u{e9}".into(), enc: Enc::Page(1252) };
        a.join('+', &Piece::new("\u{e9}\u{4e2d}".as_bytes()));
        assert_eq!(&*a.bytes(), b"\xe9+\xc3\xa9\xe4\xb8\xad");
        assert_eq!(&*bytes("\u{e9}\u{4e2d}", Enc::Page(1252)), b"\xe9\xe4\xb8\xad");
    }
}
