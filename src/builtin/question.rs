//! Read each prompt and its reply alphabet from the same Windows message table.
use super::help;
use crate::io;

pub(crate) enum Question {
    Sure,
    Delete,
    Overwrite,
    Terminate,
}

#[derive(Debug, PartialEq)]
pub(crate) enum Answer {
    No,
    Yes,
    All,
}

impl Answer {
    pub fn approved(self) -> bool {
        self == Self::Yes
    }
}

pub(crate) struct Prompt {
    pub text: String,
    keys: Vec<char>,
}

fn same(a: char, b: char) -> bool {
    a.to_uppercase().eq(b.to_uppercase())
}

impl Prompt {
    fn new(template: &str, path: &str, alphabet: &str, expected: usize) -> Option<Self> {
        let keys: Vec<_> = alphabet.chars().collect();
        if keys.len() != expected
            || template.trim().is_empty()
            || (!path.is_empty() && !template.contains("%1"))
            || keys
                .iter()
                .enumerate()
                .any(|(i, &k)| !k.is_alphabetic() || keys[..i].iter().any(|&other| same(k, other)))
        {
            return None;
        }
        Some(Self {
            text: template.replace("%1", path),
            keys,
        })
    }

    pub fn parse(&self, line: &str) -> Option<Answer> {
        let key = line.chars().next()?;
        match self.keys.iter().position(|&c| same(c, key))? {
            0 => Some(Answer::No),
            1 => Some(Answer::Yes),
            2 => Some(Answer::All),
            _ => None,
        }
    }
}

impl Question {
    pub fn prompt(&self, path: &str) -> Prompt {
        let (id, fallback) = match self {
            Self::Sure => (0x234e, "%1, Are you sure (Y/N)? "),
            Self::Delete => (0x232c, "%1, Delete (Y/N)? "),
            Self::Overwrite => (0x400023d3, "Overwrite %1? (Yes/No/All): "),
            Self::Terminate => (0x237b, "Terminate batch job (Y/N)? "),
        };
        let (keys, english) = if matches!(self, Self::Overwrite) {
            (0x400023d4, "NYA")
        } else {
            (0x2328, "NY")
        };
        if let Some(pair) = help::resources(&[id, keys]) {
            if let Some(prompt) = Prompt::new(&pair[0], path, &pair[1], english.len()) {
                return prompt;
            }
        }
        Prompt {
            text: fallback.replace("%1", path),
            keys: english.chars().collect(),
        }
    }

    pub fn ask(&self, path: &str) -> Answer {
        let prompt = self.prompt(path);
        loop {
            io::out(&prompt.text);
            let Some(line) = io::read_reply() else {
                io::out("\r\n");
                return Answer::No;
            };
            if let Some(answer) = prompt.parse(&line) {
                return answer;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translated_replies_use_first_character_without_skipping_spaces() {
        let p = Prompt::new("%1 (J/N/A)? ", "a%1&b", "NJA", 3).unwrap();
        assert_eq!(p.text, "a%1&b (J/N/A)? ");
        assert_eq!(p.parse("ja"), Some(Answer::Yes));
        assert_eq!(p.parse("Nein"), Some(Answer::No));
        assert_eq!(p.parse("alle"), Some(Answer::All));
        for invalid in ["", " j", "y"] {
            assert_eq!(p.parse(invalid), None);
        }
    }

    #[test]
    fn localized_keys_and_invalid_tables() {
        let p = Prompt::new("Удалить %1?", "тест", "НД", 2).unwrap();
        assert_eq!(p.parse("да"), Some(Answer::Yes));
        assert_eq!(p.parse("нет"), Some(Answer::No));
        for invalid in ["Y", "Nn", "N ", "NYA"] {
            assert!(Prompt::new("%1?", "file", invalid, 2).is_none());
        }
        assert!(Prompt::new("?", "file", "NY", 2).is_none());
    }
}
