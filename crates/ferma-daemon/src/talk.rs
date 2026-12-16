//! FR-AG-11: the conversation with an agent that was cut short in a tab, and the command that
//! goes on with it. Its number comes from the agent's hooks (`fermactl status … --hook`); the
//! conversation itself is the agent's, and Ferma never looks at it.

use std::path::Path;

/// The agent whose conversations are known. Kept beside the number wherever that is written.
pub const AGENT: &str = "claude";

/// The conversation of a tab.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Talk {
    /// Its number, a UUID (`is_id`).
    pub id: String,
    /// Another command was run instead: it is not typed for the user any more, only on request.
    pub declined: bool,
    /// It was asked to go on and the agent has said nothing since: an error now means that there
    /// is no such conversation.
    pub trying: bool,
    /// The process of the agent that named it, and when that started (`process_started`).
    pub pid: i32,
    pub started: u64,
}

impl Talk {
    /// Its agent still runs: in tmux or screen it outlives the tab, or it is stopped (Ctrl+Z).
    /// A second one in the same conversation would lose messages.
    pub fn lives(&self) -> bool {
        self.started != 0 && ferma_pty::process_started(self.pid) == Some(self.started)
    }

    /// The program `pid` of the tab ends, and its agent with it: it may take a while to die, and
    /// nobody waits for that. One in tmux or screen is in another terminal session and lives on.
    pub fn ends_with(&mut self, pid: i32) {
        if pid > 0 && ferma_pty::session_of(self.pid) == Some(pid) {
            (self.pid, self.started) = (0, 0);
        }
    }
}

/// What a shell was given of the conversation of its tab.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Offer {
    #[default]
    None,
    /// To be typed once the shell that began under the saved screen takes a line.
    Due,
    /// The same, and the user has asked for it.
    Asked,
    /// Asked for while something was on the line: Ctrl+C was sent first.
    Again,
    /// On the line, as it was typed.
    Made,
    /// A line of text above the prompt.
    Shown,
    /// The user typed something.
    Edited,
}

impl Offer {
    const ALL: [Offer; 6] = [Offer::None, Offer::Due, Offer::Asked, Offer::Made, Offer::Shown, Offer::Edited];

    /// In a hand-over (FR-SES-10). What lasts a moment only (`Again`) is none.
    pub fn byte(self) -> u8 {
        Offer::ALL.iter().position(|o| *o == self).map_or(0, |i| i as u8)
    }

    pub fn of(b: u8) -> Offer {
        Offer::ALL.get(usize::from(b)).copied().unwrap_or_default()
    }
}

/// A UUID, and nothing else: it goes onto the line of a shell.
pub fn is_id(s: &str) -> bool {
    s.len() == 36
        && s.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            _ => b.is_ascii_hexdigit(),
        })
}

/// What is typed into a shell.
pub fn command(id: &str) -> String {
    format!("{AGENT} --resume {id}")
}

/// Whether a shell of this name reads its line with an editor, key by key. /bin/sh of macOS has that
/// name for a moment only, then it is bash.
pub fn has_editor(name: &str) -> bool {
    !matches!(name, "dash" | "csh")
}

/// Whether a process of this name is a shell: the user's own by its name too, but /bin/sh of macOS
/// runs as bash.
pub fn is_shell(name: &str) -> bool {
    const KNOWN: &[&str] = &["sh", "bash", "zsh", "dash", "ksh", "fish", "csh", "tcsh", "nu", "elvish", "xonsh"];
    KNOWN.contains(&name) || ferma_pty::user_shell().file_name().is_some_and(|s| s.to_string_lossy() == name)
}

/// Whether the command is typed into a shell by itself. Into the others, the bash of macOS (3.2)
/// among them, it is typed when the user asks: a line above the prompt shows it.
pub fn takes_a_line(shell: &Path) -> bool {
    match shell.file_name().and_then(|n| n.to_str()) {
        Some("zsh" | "fish") => true,
        Some("bash") => !shell.starts_with("/bin") && !shell.starts_with("/usr/bin"),
        _ => false,
    }
}

/// What the agent may do without asking: right after the number, so that the hint never cuts it
/// off.
const RIGHTS: &[&str] = &["--dangerously-skip-permissions", "--allow-dangerously-skip-permissions"];
const RIGHTS_WITH_ONE: &[&str] = &["--permission-mode"];
/// Flags that are passed again, by the number of their values: those a conversation that goes on
/// does not remember. The model it does.
const ALONE: &[&str] = &[
    "--strict-mcp-config",
    "--verbose",
    "--ide",
    "--chrome",
    "--no-chrome",
    "--disable-slash-commands",
    "--safe-mode",
    "--restricted",
    "--ax-screen-reader",
    "--brief",
];
const WITH_ONE: &[&str] = &[
    "--settings",
    "--setting-sources",
    "--plugin-dir",
    "--plugin-url",
    "--fallback-model",
    "--agent",
    "--agents",
    "--effort",
    "--system-prompt",
    "--append-system-prompt",
];
/// As the agent reads them: every word up to the next flag.
const WITH_MANY: &[&str] = &[
    "--add-dir",
    "--mcp-config",
    "--tools",
    "--allowedTools",
    "--allowed-tools",
    "--disallowedTools",
    "--disallowed-tools",
    "--betas",
];
/// No conversation in this terminal.
const ELSEWHERE: &[&str] = &["--bg", "--background", "--cloud", "--desktop"];

/// The arguments that go on with conversation `id` in a tab started with `argv`; None when its
/// program is not the agent. The first prompt stays behind: it would be sent a second time.
pub fn arguments(argv: &[String], id: &str) -> Option<Vec<String>> {
    let program = argv.first()?;
    if Path::new(program).file_name()?.to_str()? != AGENT || ferma_client::answers_once(argv) {
        return None;
    }
    let (mut rights, mut out) = (Vec::new(), Vec::new());
    let mut rest = argv[1..].iter().peekable();
    while let Some(a) = rest.next() {
        let name = a.split_once('=').map_or(a.as_str(), |(n, _)| n);
        if a == "--" {
            break;
        }
        if ELSEWHERE.contains(&name) {
            return None;
        }
        let right = RIGHTS.contains(&name) || RIGHTS_WITH_ONE.contains(&name);
        let one = WITH_ONE.contains(&name) || RIGHTS_WITH_ONE.contains(&name);
        let many = WITH_MANY.contains(&name);
        if !right && !one && !many && !ALONE.contains(&name) {
            // A flag we do not know goes without its value: that is a word like any other.
            continue;
        }
        let to = if right { &mut rights } else { &mut out };
        to.push(a.clone());
        if name.len() < a.len() {
            continue;
        }
        if one {
            to.extend(rest.next().cloned());
        }
        while many && let Some(v) = rest.next_if(|v| !v.starts_with('-')) {
            to.push(v.clone());
        }
    }
    let head = [program.clone(), "--resume".into(), id.to_string()];
    Some(head.into_iter().chain(rights).chain(out).collect())
}

/// The command for the eye: the number by its start, the home folder as "~", at most about
/// `width` characters. What the agent may do without asking is there whatever the width.
pub fn shown(argv: &[String], id: &str, home: &Path, width: usize) -> String {
    let home = home.to_string_lossy();
    let word = |a: &String| match a {
        a if a == id => format!("{}…", &id[..8]),
        a => match a.strip_prefix(&*home) {
            Some(r) if !home.is_empty() && (r.is_empty() || r.starts_with('/')) => format!("~{r}"),
            _ => a.clone(),
        },
    };
    // The first word that may be cut: after the number, and after the last of the rights.
    let after = |(i, a): (usize, &String)| match a.as_str() {
        a if RIGHTS_WITH_ONE.contains(&a) => Some(i + 2),
        a if RIGHTS.iter().chain(RIGHTS_WITH_ONE).any(|r| a.starts_with(r)) => Some(i + 1),
        _ => None,
    };
    let must = argv.iter().enumerate().filter_map(after).max().unwrap_or(3);
    let mut out = String::new();
    for (i, a) in argv.iter().enumerate() {
        let w = word(a);
        let room = width.saturating_sub(out.chars().count() + 1);
        if i >= must && w.chars().count() > room {
            out.push(' ');
            out.extend(w.chars().take(room));
            out.push('…');
            break;
        }
        if i > 0 {
            out.push(' ');
        }
        out.push_str(&w);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "3f2a9c1e-5b7d-4e21-9a60-8c4f1d2b7e55";

    fn argv(s: &[&str]) -> Vec<String> {
        s.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn only_a_uuid_is_a_number() {
        // It is typed into a shell: nothing else may get there.
        assert!(is_id(ID) && is_id(&ID.to_uppercase()));
        for bad in [
            "",
            "x",
            "3f2a9c1e5b7d4e219a608c4f1d2b7e55",
            "3f2a9c1e-5b7d-4e21-9a60-8c4f1d2b7e5",
            "3f2a9c1e-5b7d-4e21-9a60-8c4f1d2b7e555",
            "3f2a9c1e-5b7d-4e21-9a60-8c4f1d2b7e5\n",
            "3f2a9c1e-5b7d-4e21-9a60-8c4f1d2b;ls;",
            "$(touch /tmp/x)-4e21-9a60-8c4f1d2b7e5",
            "3f2a9c1e_5b7d_4e21_9a60_8c4f1d2b7e55",
            "3f2a9c1e-5b7d-4e21-9a60-8c4f1d2b7eж",
        ] {
            assert!(!is_id(bad), "{bad:?}");
        }
    }

    #[test]
    fn the_flags_of_the_tab_stay_and_its_first_prompt_does_not() {
        // D-4 of docs/design/agent-resume.md.
        let of = |s: &[&str]| arguments(&argv(s), ID).map(|a| a[3..].join(" "));
        assert_eq!(arguments(&argv(&["claude"]), ID).unwrap(), argv(&["claude", "--resume", ID]));
        assert_eq!(arguments(&argv(&["/opt/homebrew/bin/claude"]), ID).unwrap()[0], "/opt/homebrew/bin/claude");
        for (had, left) in [
            (&["claude", "fix the tests"][..], ""),
            (&["claude", "fix the tests", "--add-dir", "/a", "/b", "--verbose"], "--add-dir /a /b --verbose"),
            (&["claude", "--settings", "s.json", "fix it"], "--settings s.json"),
            (&["claude", "--settings=s.json", "fix it"], "--settings=s.json"),
            (&["claude", "--allowedTools", "Bash(git *)", "Edit", "--ide"], "--allowedTools Bash(git *) Edit --ide"),
            (&["claude", "--permission-mode", "plan"], "--permission-mode plan"),
            // What it may do without asking comes first, where the hint shows it.
            (
                &["claude", "--add-dir", "/a", "--dangerously-skip-permissions", "--permission-mode=plan", "go"],
                "--dangerously-skip-permissions --permission-mode=plan --add-dir /a",
            ),
            // The conversation knows its model; another one is not looked for.
            (&["claude", "--model", "opus"], ""),
            (&["claude", "--continue"], ""),
            (&["claude", "-r", "11111111-5b7d-4e21-9a60-8c4f1d2b7e55", "--fork-session"], ""),
            (&["claude", "--session-id", "11111111-5b7d-4e21-9a60-8c4f1d2b7e55"], ""),
            (&["claude", "--new-flag", "value", "--ide"], "--ide"),
            (&["claude", "--ide", "--", "--verbose"], "--ide"),
            (&["claude", "--settings"], "--settings"),
        ] {
            assert_eq!(of(had).as_deref(), Some(left), "{had:?}");
        }
        for other in [
            &["zsh"][..],
            &[],
            &["sh", "-c", "claude"],
            &["claude-wrapper"],
            &["claude", "-p", "say hi"],
            &["claude", "-cp", "say hi"],
            &["claude", "--print"],
            &["claude", "--bg", "go"],
        ] {
            assert_eq!(of(other), None, "{other:?}");
        }
    }

    #[test]
    fn the_hint_is_short_and_hides_no_rights() {
        let of = |s: &[&str], width| {
            let a = arguments(&argv(s), ID).unwrap();
            shown(&a, ID, Path::new("/Users/me"), width)
        };
        let s = of(&["claude", "--add-dir", "/Users/me/lib", "/Users/menu"], 60);
        assert_eq!(s, "claude --resume 3f2a9c1e… --add-dir ~/lib /Users/menu");
        let long = ["/Users/me/some/where/bin/claude", "--add-dir", "/private/tmp", "--dangerously-skip-permissions"];
        let s = of(&long, 60);
        assert_eq!(s, "~/some/where/bin/claude --resume 3f2a9c1e… --dangerously-skip-permissions …");
        let s = of(&["claude", "--settings", "/private/tmp/a/very/long/name.json", "--permission-mode", "plan"], 60);
        assert_eq!(s, "claude --resume 3f2a9c1e… --permission-mode plan --settings …");
        let s = of(&["claude", "--settings", "/private/tmp/a/very/long/name.json"], 60);
        assert_eq!(s, "claude --resume 3f2a9c1e… --settings /private/tmp/a/very/lon…");
        assert_eq!(command(ID), format!("claude --resume {ID}"));
    }

    #[test]
    fn the_bash_of_macos_does_not_say_when_it_takes_a_line() {
        for (shell, takes) in [
            ("/bin/zsh", true),
            ("/opt/homebrew/bin/fish", true),
            ("/opt/homebrew/bin/bash", true),
            ("/usr/local/bin/bash", true),
            ("/bin/bash", false),
            ("/bin/sh", false),
            ("/opt/homebrew/bin/nu", false),
        ] {
            assert_eq!(takes_a_line(Path::new(shell)), takes, "{shell}");
        }
    }
}
