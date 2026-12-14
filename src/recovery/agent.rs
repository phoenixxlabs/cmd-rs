//! Only remember which native picker to offer and an explicit UUID, if known.
//! Never infer a chat from modification time or inspect the provider's transcripts.

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Resume {
    provider: &'static str,
    id: Option<String>,
}

fn uuid(value: &str) -> bool {
    value.len() == 36
        && value.bytes().enumerate().all(|(i, b)| if matches!(i, 8 | 13 | 18 | 23) { b == b'-' } else { b.is_ascii_hexdigit() })
}

impl Resume {
    pub(super) fn detect(path: &str, tail: &str) -> Option<Self> {
        let (stem, ext) = path.rsplit(['\\', '/']).next()?.rsplit_once('.')?;
        if !matches!(ext, "cmd" | "bat" | "exe") || !matches!(stem, "claude" | "codex" | "xmas") {
            return None;
        }
        let words = crate::unix::split(tail);
        let args: Vec<_> = words.iter().map(|a| a.text.as_str()).collect();
        let has = |flag: &str| args.iter().any(|a| a.split('=').next() == Some(flag));
        if ["--help", "-h", "--version", "-V", "--no-session-persistence", "--ephemeral", "--cd", "-C", "--worktree", "--setup", "--update"]
            .iter()
            .any(|flag| has(flag))
        {
            return None;
        }
        let provider = match stem {
            "claude" => "claude",
            "codex" => "codex",
            _ if has("--claude") => "xmas-claude",
            _ if has("--codex") => "xmas-codex",
            _ => "xmas",
        };
        let codex = matches!(provider, "codex" | "xmas-codex");
        if (!codex && (has("--print") || has("-p")))
            || matches!(
                args.first().copied(),
                Some("exec" | "e" | "login" | "logout" | "mcp" | "review" | "doctor" | "update" | "help" | "sessions" | "app-server")
            )
        {
            return None;
        }
        let mut id = None;
        for (i, arg) in args.iter().enumerate() {
            if *arg == "--" {
                break;
            }
            let (flag, inline) = arg.split_once('=').map_or((*arg, None), |(k, v)| (k, Some(v)));
            if (codex && i == 0 && flag == "resume") || (stem != "codex" && matches!(flag, "--resume" | "-r" | "--session-id")) {
                id = inline.or_else(|| args.get(i + 1).copied()).filter(|s| uuid(s)).map(str::to_owned);
                break;
            }
        }
        if has("--fork-session") {
            id = None;
        }
        Some(Self { provider, id })
    }

    pub(super) fn name(&self) -> &str {
        self.provider
    }

    pub(super) fn label(&self) -> &str {
        if self.id.is_some() {
            "Resume by ID"
        } else {
            "Choose a saved conversation"
        }
    }

    pub(super) fn encode(&self) -> String {
        format!("{} {}", self.provider, self.id.as_deref().unwrap_or(""))
    }

    pub(super) fn decode(row: &str) -> Option<Self> {
        let (name, value) = row.split_once(' ')?;
        let provider = ["claude", "codex", "xmas", "xmas-claude", "xmas-codex"].into_iter().find(|s| *s == name)?;
        let id = if value.is_empty() {
            None
        } else if uuid(value) {
            Some(value.to_owned())
        } else {
            return None;
        };
        Some(Self { provider, id })
    }

    pub(super) fn command(&self) -> String {
        let base = match self.provider {
            "claude" => "claude --resume",
            "codex" => "codex resume",
            "xmas-claude" => "xmas --claude --safe --resume",
            "xmas-codex" => "xmas --codex --safe --resume",
            _ => "xmas --safe --resume",
        };
        self.id.as_ref().map_or_else(|| base.to_owned(), |id| format!("{base} {id}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const ID: &str = "01234567-89ab-cdef-0123-456789abcdef";
    #[test]
    fn only_resume_syntax_survives() {
        for (path, tail, command) in [
            ("claude.cmd", format!(" --resume {ID} --dangerously-skip-permissions"), format!("claude --resume {ID}")),
            ("codex.exe", format!(" resume {ID} private"), format!("codex resume {ID}")),
            ("claude.exe", format!(" --session-id={ID}"), format!("claude --resume {ID}")),
            ("xmas.exe", " --codex -y".into(), "xmas --codex --safe --resume".into()),
            ("xmas.cmd", " --claude --resume anything".into(), "xmas --claude --safe --resume".into()),
            ("codex.exe", " resume --last".into(), "codex resume".into()),
            ("claude.cmd", format!(" --resume {ID} --fork-session"), "claude --resume".into()),
        ] {
            let hint = Resume::detect(path, &tail).unwrap();
            assert_eq!(Resume::decode(&hint.encode()).unwrap().command(), command);
        }
    }
    #[test]
    fn no_arbitrary_arguments_or_transient_runs() {
        for row in ["claude name & echo unsafe", "tool ", "codex --last", "xmas-claude /c run"] {
            assert!(Resume::decode(row).is_none());
        }
        for (path, tail) in [
            ("claude.cmd", " -p hello"),
            ("codex.exe", " exec test"),
            ("codex.exe", " --ephemeral"),
            ("mycodex.exe", ""),
            ("claude.exe", " --no-session-persistence"),
        ] {
            assert!(Resume::detect(path, tail).is_none());
        }
    }
}
