//! FR-TAB-18: which agent a process is. By its program, not by its output: any text can name an
//! agent, and the tab would say what is not there.

use std::path::Path;
use std::time::{Duration, Instant};

use ferma_proto::Agent;

/// What tells the program of an agent.
struct Program {
    /// File names it is started by.
    names: &'static [&'static str],
    /// Folders its files are in, with the names around them: for a file named after its version,
    /// or a script of a package.
    folders: &'static [&'static str],
}

fn program(agent: Agent) -> Program {
    let p = |names, folders| Program { names, folders };
    match agent {
        // The installer of its own puts it in ~/.local/share/claude/versions/2.1.351 and links
        // ~/.local/bin/claude there: macOS calls that process "2.1.351".
        Agent::Claude => p(&["claude"], &["/share/claude/versions/", "/node_modules/@anthropic-ai/claude-code/"]),
        Agent::Codex => p(&["codex"], &["/node_modules/@openai/codex/"]),
        // Its npm package calls the program of macOS so too.
        Agent::OpenCode => p(&["opencode", "opencode.exe"], &["/node_modules/opencode-ai/"]),
        Agent::Copilot => p(&["copilot"], &["/node_modules/@github/copilot/"]),
        Agent::Gemini => p(&["gemini"], &["/node_modules/@google/gemini-cli/"]),
        Agent::Antigravity => p(&["agy"], &[]),
        // Also started as `agent`, a word too common to go by: a node of its own runs index.js.
        Agent::Cursor => p(&["cursor-agent"], &["/cursor-agent/versions/", "/Caskroom/cursor-cli/"]),
        Agent::Qwen => p(&["qwen"], &["/node_modules/@qwen-code/qwen-code/"]),
        // It writes "kimi-code" over the words it was started with.
        Agent::Kimi => p(&["kimi", "kimi-code"], &["/node_modules/@moonshot-ai/kimi-code/"]),
        // ~/.grok/bin/grok is a link to grok-1.0.112.
        Agent::Grok => p(&["grok"], &["/.grok/bin/", "/node_modules/@xai-official/grok"]),
    }
}

/// The agent whose file this is.
fn of_file(path: &str) -> Option<Agent> {
    let name = Path::new(path).file_name()?.to_str()?;
    Agent::ALL.iter().copied().find(|&a| {
        let p = program(a);
        p.names.contains(&name) || p.folders.iter().any(|f| path.contains(f))
    })
}

/// Programs that run others from a file: the process has the name of the interpreter.
fn interprets(program: &str) -> bool {
    let name = program.rsplit('/').next().unwrap_or(program);
    // "Python" is how the framework build of macOS calls itself, "python3.14" others.
    matches!(name, "node" | "bun" | "deno" | "Python") || name.starts_with("python") || crate::talk::is_shell(name)
}

/// The agent process `pid` is, by its name, then its file, then the script it runs.
pub fn of_process(pid: i32, name: &str) -> Option<Agent> {
    if let Some(a) = of_file(name) {
        return Some(a);
    }
    // The file may be gone (an update took it away): what it was started from stays.
    let file = ferma_pty::process_path(pid);
    let file = file.as_deref().and_then(Path::to_str);
    if let Some(a) = file.and_then(of_file) {
        return Some(a);
    }
    if file.is_some() && !interprets(name) {
        return None;
    }
    let (started, args) = ferma_pty::started_as(pid)?;
    of_start(&started.to_string_lossy(), &args, name)
}

/// The script an interpreter was started with. The words after it are its own: `node build.js
/// claude` is no agent; nor is the text of a command (`sh -c`, `node -e`) or a module a file.
fn script<'a>(interpreter: &str, args: &'a [String]) -> Option<&'a String> {
    let name = interpreter.rsplit('/').next().unwrap_or(interpreter);
    let (inline, long): (&str, &[&str]) = match name {
        "node" | "bun" | "deno" => ("ep", &["--eval", "--print"]),
        n if n.to_ascii_lowercase().starts_with("python") => ("cm", &[]),
        _ => ("c", &["--command"]),
    };
    for a in args.iter().skip(1) {
        let Some(option) = a.strip_prefix('-') else { return Some(a) };
        let of_text = match option.strip_prefix('-') {
            Some(_) => long.iter().any(|l| a.split('=').next() == Some(l)),
            None => option.contains(|c| inline.contains(c)),
        };
        if of_text {
            return None;
        }
    }
    None
}

/// By what it was started with: its file or the name it goes by, else the script of an
/// interpreter.
fn of_start(file: &str, args: &[String], name: &str) -> Option<Agent> {
    of_file(file)
        .or_else(|| args.first().and_then(|a| of_file(a)))
        .or_else(|| script(name, args).filter(|_| interprets(name)).and_then(|s| of_file(s)))
}

/// Looks at a program that may yet become an agent, after the first one: an agent starts through
/// `env`, a shell script and an interpreter, for over a second when the disk is cold.
const LOOKS: [Duration; 3] = [Duration::from_millis(300), Duration::from_secs(1), Duration::from_secs(3)];

/// What was last seen in front of a tab: asked of the system again only when that changes.
#[derive(Debug, Default)]
pub struct Seen {
    pid: i32,
    name: String,
    pub agent: Option<Agent>,
    /// The process group in front at the last look, and the one whose title the tab
    /// has; None when not known (after an update of Ferma).
    pub group: Option<i32>,
    pub titled: Option<i32>,
    /// Whether the terminal had nothing left to read at some time since `group` was first seen in
    /// front as what it is now, and whether what was read last was written after that: not by the
    /// shell that started it, nor by the one whose place it took (`exec`).
    emptied: bool,
    pub wrote: bool,
    /// The next of `LOOKS`, and how many there were.
    pub due: Option<Instant>,
    looks: usize,
}

impl Seen {
    /// `pid`, named `name`, is in front now. True when that changed the agent.
    pub fn front(&mut self, pid: i32, name: &str) -> bool {
        if (self.pid, self.name.as_str()) == (pid, name) {
            return false;
        }
        // Counted for a process, whatever it turns into.
        if self.pid != pid {
            self.looks = 0;
        }
        self.pid = pid;
        name.clone_into(&mut self.name);
        let was = std::mem::replace(&mut self.agent, of_process(pid, name));
        self.again(Instant::now());
        was != self.agent
    }

    /// The process group in front now. True when it is another one. `empty`, asked after `group`:
    /// nothing is left to read.
    pub fn in_front(&mut self, group: i32, empty: impl FnOnce() -> bool) -> bool {
        if self.group.replace(group) == Some(group) {
            return false;
        }
        (self.wrote, self.emptied) = (false, empty());
        true
    }

    /// Another agent, or none, was seen in that group, and `empty` was asked after it: the title the
    /// tab has is not of it.
    pub fn another(&mut self, empty: bool) {
        (self.titled, self.wrote, self.emptied) = (None, false, empty);
    }

    /// The terminal is about to be read, and was read to its end.
    pub fn reading(&mut self) {
        self.wrote = self.emptied;
    }
    pub fn read_all(&mut self) {
        self.emptied = true;
    }

    /// Its time has come (`due`): the same process by the same name is asked about again. It may
    /// have become another program: a script that started an agent, itself a script.
    pub fn ask_again(&mut self) {
        self.due = None;
        self.name.clear();
    }

    /// The process that was in front.
    pub fn pid(&self) -> i32 {
        self.pid
    }

    /// When to look next, if at all.
    fn again(&mut self, now: Instant) {
        let becomes = self.pid != 0 && self.agent.is_none() && (self.name == "env" || interprets(&self.name));
        self.due = LOOKS.get(self.looks).filter(|_| becomes).map(|&d| now + d);
        self.looks += usize::from(self.due.is_some());
    }

    /// No program in front but the shell, or none at all. True when there was an agent.
    pub fn nobody(&mut self) -> bool {
        (self.pid, self.due) = (0, None);
        self.agent.take().is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_program_wrote_is_told_from_what_the_shell_wrote_before_it() {
        // FR-AG-17 (security review): the shell is 1, the agent it starts is 2.
        let (more, empty) = (|| false, || true);
        let read = |s: &mut Seen, all| {
            s.reading();
            if all {
                s.read_all();
            }
        };
        let mut s = Seen::default();
        assert!(s.in_front(1, empty));
        read(&mut s, true);
        assert!(s.wrote);
        assert!(s.in_front(2, more) && !s.wrote, "the shell may have written it");
        // Written after that reading, but maybe before the look: still the shell.
        read(&mut s, false);
        assert!(!s.in_front(2, more) && !s.wrote);
        // The reading before did not come to the end: this may be the rest of it.
        read(&mut s, true);
        assert!(!s.in_front(2, more) && !s.wrote);
        read(&mut s, true);
        assert!(!s.in_front(2, more) && s.wrote);
        // Ctrl+Z and `fg`. Nothing was left to read: what comes next is of the agent.
        assert!(s.in_front(1, more) && !s.wrote && s.in_front(2, empty) && !s.wrote);
        read(&mut s, true);
        assert!(s.wrote);
        // `exec`: the group is the same, the title in it is not.
        s.titled = Some(2);
        s.another(false);
        assert!(s.titled.is_none() && !s.wrote);
        read(&mut s, true);
        assert!(!s.wrote);
        read(&mut s, true);
        assert!(s.wrote);
    }

    fn start(words: &[&str]) -> Option<Agent> {
        let args: Vec<String> = words.iter().map(|w| w.to_string()).collect();
        of_start(words[0], &args, words[0])
    }

    #[test]
    fn an_agent_is_told_by_its_file_or_its_script() {
        let claude = Some(Agent::Claude);
        assert_eq!(of_file("claude"), claude);
        assert_eq!(of_file("/opt/homebrew/Caskroom/claude-code@latest/2.1.351/claude"), claude);
        assert_eq!(of_file("/Users/x/.local/share/claude/versions/2.1.351"), claude);
        assert_eq!(start(&["/opt/homebrew/bin/node", "/opt/homebrew/bin/claude", "--resume"]), claude);
        assert_eq!(start(&["node", "--no-warnings", "/x/node_modules/@anthropic-ai/claude-code/cli.js"]), claude);
        assert_eq!(start(&["/bin/bash", "/Users/x/bin/claude"]), claude);
        // As the real ones were seen to run (docs/checklist.md): by file, then by words.
        for (file, agent) in [
            ("/x/node_modules/@openai/codex-darwin-arm64/vendor/aarch64-apple-darwin/bin/codex", Agent::Codex),
            ("/x/node_modules/opencode-ai/bin/opencode.exe", Agent::OpenCode),
            ("/opt/homebrew/Caskroom/copilot-cli/1.0.128/copilot", Agent::Copilot),
            ("/Users/x/.local/bin/agy", Agent::Antigravity),
            ("/Users/x/.local/share/cursor-agent/versions/2026.12.15-99da7c2/node", Agent::Cursor),
            ("/opt/homebrew/Caskroom/cursor-cli/2026.12.15-99da7c2/dist-package/node", Agent::Cursor),
            ("/Users/x/.grok/bin/grok-1.0.112", Agent::Grok),
        ] {
            assert_eq!(of_file(file), Some(agent), "{file}");
        }
        for (words, agent) in [
            (&["node", "/opt/homebrew/bin/codex"][..], Agent::Codex),
            (&["node", "/opt/homebrew/bin/copilot"], Agent::Copilot),
            (&["node", "/opt/homebrew/bin/gemini"], Agent::Gemini),
            (&["node", "/opt/homebrew/bin/qwen"], Agent::Qwen),
            (&["node", "/opt/homebrew/bin/grok"], Agent::Grok),
            (&["kimi-code"], Agent::Kimi),
            // An option of the interpreter before the script.
            (&["/bin/bash", "-e", "/opt/homebrew/bin/codex"], Agent::Codex),
        ] {
            assert_eq!(start(words), Some(agent), "{words:?}");
        }
    }

    #[test]
    fn a_word_about_an_agent_is_no_agent() {
        // Its folder, its file in an editor, a script with it among its words.
        for words in [
            &["/usr/bin/vim", "claude"][..],
            &["/bin/zsh", "-l"],
            &["/bin/sh", "-c", "echo claude"],
            // The text of a command is no file, whatever its end or its middle.
            &["/bin/bash", "-c", "npm test; cat /w/claude"],
            &["/bin/zsh", "-lc", "cd /x/node_modules/opencode-ai/ && make"],
            &["/opt/homebrew/bin/node", "-e", "require('/x/claude')", "/x/claude"],
            &["/opt/homebrew/bin/node", "--eval=1", "/x/claude"],
            &["/usr/bin/python3", "-m", "x/claude"],
            &["/opt/homebrew/bin/node", "build.js", "claude"],
            &["/opt/homebrew/bin/python3.14", "/w/claude/main.py"],
            &["/Users/x/claude/target/debug/server"],
            &["claude-monitor"],
            &["/Users/x/.local/bin/agent"],
            &["/usr/bin/grep", "codex"],
        ] {
            assert_eq!(start(words), None, "{words:?}");
        }
    }
}
