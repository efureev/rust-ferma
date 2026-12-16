//! The window for a long text (FR-WIN-10, docs/design/whats-new.md): what can be said to it
//! ([`Say`]), what it tells ([`Told`]), and its markup ([`markup`]). One line each way; the text
//! comes by its length. The window knows nothing of who opened it and what for.

pub mod markup;

use std::io::{BufRead, Read, Write};

/// A longer line is skipped.
pub const MAX_LINE: usize = 4096;
/// Of a longer text the beginning is shown.
pub const MAX_TEXT: usize = 1 << 20;
/// More buttons are left out.
pub const MAX_BUTTONS: usize = 3;

/// The colours of the window of whoever opened this one; without them it has the system's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Theme {
    /// What AppKit draws itself (buttons, the scroll bar) is of the dark kind.
    pub dark: bool,
    pub ground: [u8; 3],
    pub text: [u8; 3],
    /// Dates, small headings, notes, the status.
    pub quiet: [u8; 3],
    pub link: [u8; 3],
}

impl Theme {
    fn to_words(self) -> String {
        let hex = |c: [u8; 3]| format!("{:02x}{:02x}{:02x}", c[0], c[1], c[2]);
        let kind = if self.dark { "dark" } else { "light" };
        format!("{kind} {} {} {} {}", hex(self.ground), hex(self.text), hex(self.quiet), hex(self.link))
    }

    fn from_words(s: &str) -> Option<Theme> {
        let color = |w: &str| {
            let n = u32::from_str_radix(w, 16).ok().filter(|_| w.len() == 6 && !w.starts_with('+'))?;
            Some([(n >> 16) as u8, (n >> 8) as u8, n as u8])
        };
        let words: Vec<&str> = s.split_whitespace().collect();
        let [kind @ ("dark" | "light"), ground, text, quiet, link] = words[..] else { return None };
        let dark = kind == "dark";
        Some(Theme { dark, ground: color(ground)?, text: color(text)?, quiet: color(quiet)?, link: color(link)? })
    }
}

/// One line to the window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Say {
    /// The colours, also of a window that is open already.
    Theme(Theme),
    /// The title of the window.
    Title(String),
    /// A large line above the text, and a note under it.
    Header(String),
    Note(String),
    /// In place of the text: it loads, or why there is none.
    Status(String),
    /// At the left of the bottom; opens in the browser. https only.
    Link {
        url: String,
        label: String,
    },
    /// At the right of the bottom, in the order given; `main` is pressed by Enter.
    Button {
        id: String,
        label: String,
        main: bool,
    },
    /// The buttons and the link go.
    Clear,
    /// The window appears.
    Show,
    /// The window comes to the front.
    Front,
    /// In place of the status or the text before.
    Text(String),
    /// A click on a button or the link, for the tests ("esc": the key).
    #[cfg(debug_assertions)]
    Press(String),
}

/// One line from the window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Told {
    Pressed(String),
    Closed,
}

/// One line of text: no line breaks and nothing that steers.
fn one_line(s: &str) -> String {
    s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect::<String>().trim().to_string()
}

impl Say {
    pub fn write(&self, out: &mut impl Write) -> std::io::Result<()> {
        match self {
            Say::Theme(t) => writeln!(out, "theme {}", t.to_words()),
            Say::Title(s) => writeln!(out, "title {}", one_line(s)),
            Say::Header(s) => writeln!(out, "header {}", one_line(s)),
            Say::Note(s) => writeln!(out, "note {}", one_line(s)),
            Say::Status(s) => writeln!(out, "status {}", one_line(s)),
            Say::Link { url, label } => writeln!(out, "link {} {}", one_line(url), one_line(label)),
            Say::Button { id, label, main } => {
                writeln!(out, "button {}{} {}", one_line(id), if *main { "!" } else { "" }, one_line(label))
            }
            Say::Clear => writeln!(out, "clear"),
            Say::Show => writeln!(out, "show"),
            Say::Front => writeln!(out, "front"),
            #[cfg(debug_assertions)]
            Say::Press(id) => writeln!(out, "press {}", one_line(id)),
            Say::Text(t) => {
                writeln!(out, "text {}", t.len())?;
                out.write_all(t.as_bytes())
            }
        }
    }

    /// All but the text, whose bytes follow its line. None for a line this window does not know.
    fn from_line(line: &str) -> Option<Say> {
        let (word, rest) = line.split_once(' ').unwrap_or((line, ""));
        let rest = rest.trim();
        let pair = || rest.split_once(' ').map(|(a, b)| (a.to_string(), b.trim().to_string()));
        Some(match word {
            "theme" => Say::Theme(Theme::from_words(rest)?),
            "title" => Say::Title(rest.into()),
            "header" => Say::Header(rest.into()),
            "note" => Say::Note(rest.into()),
            "status" => Say::Status(rest.into()),
            "link" => {
                let (url, label) = pair().filter(|(u, l)| is_https(u) && !l.is_empty())?;
                Say::Link { url, label }
            }
            "button" => {
                let (id, label) = pair().filter(|(_, l)| !l.is_empty())?;
                let name = id.strip_suffix('!');
                Say::Button { main: name.is_some(), id: name.unwrap_or(&id).to_string(), label }
            }
            "clear" => Say::Clear,
            "show" => Say::Show,
            "front" => Say::Front,
            #[cfg(debug_assertions)]
            "press" => Say::Press(rest.into()),
            _ => return None,
        })
    }
}

impl Told {
    pub fn to_line(&self) -> String {
        match self {
            Told::Pressed(id) => format!("pressed {}", one_line(id)),
            Told::Closed => "closed".into(),
        }
    }

    pub fn from_line(line: &str) -> Option<Told> {
        match line.trim().split_once(' ') {
            Some(("pressed", id)) => Some(Told::Pressed(id.into())),
            None if line.trim() == "closed" => Some(Told::Closed),
            _ => None,
        }
    }
}

/// Only these links open: a page in the browser, never a file or a program.
pub fn is_https(url: &str) -> bool {
    url.strip_prefix("https://").is_some_and(|r| !r.is_empty())
        && !url.chars().any(|c| c.is_whitespace() || c.is_control())
}

/// Reads to the end of `input`; every line known goes to `on`. Returns when the other side is gone.
pub fn read(mut input: impl BufRead, mut on: impl FnMut(Say)) -> std::io::Result<()> {
    let mut line = Vec::new();
    loop {
        line.clear();
        // One byte over the limit tells a line that is too long; the rest of it is passed over.
        if input.by_ref().take(MAX_LINE as u64 + 1).read_until(b'\n', &mut line)? == 0 {
            return Ok(());
        }
        let whole = line.last() == Some(&b'\n');
        if !whole && line.len() > MAX_LINE {
            input.skip_until(b'\n')?;
            continue;
        }
        let text = String::from_utf8_lossy(&line);
        let text = text.trim_end_matches(['\n', '\r']);
        let Some(len) = text.strip_prefix("text ") else {
            if let Some(s) = Say::from_line(text) {
                on(s);
            }
            continue;
        };
        let Ok(len) = len.trim().parse::<u64>() else { continue };
        let mut body = Vec::new();
        let got = input.by_ref().take(len.min(MAX_TEXT as u64)).read_to_end(&mut body)? as u64;
        if got < len.min(MAX_TEXT as u64) {
            // Cut short: whoever wrote it is gone.
            return Ok(());
        }
        std::io::copy(&mut input.by_ref().take(len - got), &mut std::io::sink())?;
        // Cut in the middle of a character, the rest of it goes.
        let end = match std::str::from_utf8(&body) {
            Err(e) if e.error_len().is_none() => e.valid_up_to(),
            _ => body.len(),
        };
        on(Say::Text(String::from_utf8_lossy(&body[..end]).into_owned()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn heard(bytes: &[u8]) -> Vec<Say> {
        let mut out = Vec::new();
        // Pieces of 7 bytes: what comes through a pipe comes in parts.
        read(std::io::BufReader::with_capacity(7, bytes), |s| out.push(s)).unwrap();
        out
    }

    fn written(says: &[Say]) -> Vec<u8> {
        let mut out = Vec::new();
        says.iter().for_each(|s| s.write(&mut out).unwrap());
        out
    }

    #[test]
    fn everything_said_is_heard() {
        // FR-WIN-10: the contract both ways, and a text with lines that look like commands.
        let theme = Theme { dark: true, ground: [0x1e; 3], text: [212, 0, 9], quiet: [1, 2, 3], link: [0, 255, 0] };
        let says = vec![
            Say::Theme(theme),
            Say::Theme(Theme { dark: false, ..theme }),
            Say::Title("What's New in Ferma — since 0.1.22".into()),
            Say::Header("A large line".into()),
            Say::Note("and a note".into()),
            Say::Status("Loading…".into()),
            Say::Link { url: "https://example.com/a...b".into(), label: "Code Changes".into() },
            Say::Button { id: "close".into(), label: "Close".into(), main: false },
            Say::Button { id: "update".into(), label: "Update Now".into(), main: true },
            Say::Show,
            Say::Text("close\nshow\n\nРусский текст\n".into()),
            Say::Clear,
            Say::Text(String::new()),
            Say::Front,
        ];
        assert_eq!(heard(&written(&says)), says);
        for t in [Told::Pressed("update".into()), Told::Closed] {
            assert_eq!(Told::from_line(&t.to_line()), Some(t));
        }
        assert_eq!(Told::from_line("opened"), None);
    }

    #[test]
    fn what_is_not_known_is_passed_over() {
        let long = format!("title {}\n", "x".repeat(MAX_LINE));
        let input = format!("colour red\n\n{long}text many\nbutton\nbutton ok\nshow");
        assert_eq!(heard(input.as_bytes()), [Say::Show], "the last line needs no end");
        // Only pages of the web: no files, no programs, nothing hidden in the address.
        for url in ["http://a.b", "file:///etc/passwd", "ferma://x", "https://", "javascript:1"] {
            assert_eq!(heard(format!("link {url} Page\n").as_bytes()), [], "{url}");
        }
        // Colours that are none leave those there are.
        for t in [
            "",
            "dark",
            "dim 1e1e1e 1e1e1e 1e1e1e 1e1e1e",
            "dark 1e1e1e 1e1e1e 1e1e1e",
            "dark 1e1e1e 1e1e1e 1e1e1e +1e1e",
            "dark #1e1e1e 0 0 0",
        ] {
            assert_eq!(heard(format!("theme {t}\n").as_bytes()), [], "{t}");
        }
        // Nothing said to it makes two lines of one.
        let two = Say::Title("a\nbutton x! Update".into());
        assert_eq!(heard(&written(&[two])), [Say::Title("a button x! Update".into())]);
    }

    #[test]
    fn a_text_is_taken_by_its_length() {
        // Over the limit: the beginning of it, whole characters only, and the line after it is
        // still a line.
        let text = "я".repeat(MAX_TEXT);
        let mut bytes = written(&[Say::Text(format!("a{text}"))]);
        bytes.extend(b"show\n");
        let got = heard(&bytes);
        let Say::Text(t) = &got[0] else { panic!("{:?}", got.len()) };
        assert!(t.len() >= MAX_TEXT - 2 && t.len() <= MAX_TEXT && t.ends_with('я'), "{}", t.len());
        assert_eq!(got[1..], [Say::Show]);
        // The other side died in the middle: half a text is none.
        assert_eq!(heard(b"title a\ntext 100\nhalf"), [Say::Title("a".into())]);
        assert_eq!(heard(b"text 18446744073709551615\nhalf"), []);
    }
}
