//! Key encoding for the program in the terminal: xterm sequences (FR-IN-1),
//! Option as Meta (FR-IN-2), Ctrl combinations (FR-IN-4) and the kitty keyboard
//! protocol "disambiguate" flag (FR-VT-8).

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    /// A text key; the character without modifiers applied (lowercase letter).
    Char(char),
    Enter,
    Tab,
    Backspace,
    Escape,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    Insert,
    Delete,
    /// F1..F20.
    F(u8),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mods {
    pub shift: bool,
    /// Option used as Meta.
    pub alt: bool,
    pub ctrl: bool,
}

impl Mods {
    /// xterm modifier parameter: 1 + shift + 2 alt + 4 ctrl.
    fn param(self) -> u8 {
        1 + self.shift as u8 + 2 * self.alt as u8 + 4 * self.ctrl as u8
    }

    fn any(self) -> bool {
        self.shift || self.alt || self.ctrl
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modes {
    pub app_cursor: bool,
    /// Kitty keyboard flags of the session; bit 0 is "disambiguate".
    pub kitty: u8,
}

const KITTY_DISAMBIGUATE: u8 = 1;

fn csi_u(out: &mut Vec<u8>, code: u32, mods: Mods) {
    if mods.any() {
        out.extend_from_slice(format!("\x1b[{code};{}u", mods.param()).as_bytes());
    } else {
        out.extend_from_slice(format!("\x1b[{code}u").as_bytes());
    }
}

/// Appends the bytes for a key press. False when the key sends nothing.
pub fn encode(key: Key, mods: Mods, m: Modes, out: &mut Vec<u8>) -> bool {
    let kitty = m.kitty & KITTY_DISAMBIGUATE != 0;
    let cursor = |out: &mut Vec<u8>, c: u8| {
        if mods.any() {
            out.extend_from_slice(format!("\x1b[1;{}{}", mods.param(), c as char).as_bytes());
        } else if m.app_cursor {
            out.extend_from_slice(&[0x1b, b'O', c]);
        } else {
            out.extend_from_slice(&[0x1b, b'[', c]);
        }
    };
    let tilde = |out: &mut Vec<u8>, n: u8| {
        if mods.any() {
            out.extend_from_slice(format!("\x1b[{n};{}~", mods.param()).as_bytes());
        } else {
            out.extend_from_slice(format!("\x1b[{n}~").as_bytes());
        }
    };
    match key {
        Key::Up => cursor(out, b'A'),
        Key::Down => cursor(out, b'B'),
        Key::Right => cursor(out, b'C'),
        Key::Left => cursor(out, b'D'),
        Key::Home => cursor(out, b'H'),
        Key::End => cursor(out, b'F'),
        Key::Insert => tilde(out, 2),
        Key::Delete => tilde(out, 3),
        Key::PageUp => tilde(out, 5),
        Key::PageDown => tilde(out, 6),
        Key::F(n @ 1..=4) => {
            let c = b"PQRS"[n as usize - 1];
            if mods.any() {
                out.extend_from_slice(format!("\x1b[1;{}{}", mods.param(), c as char).as_bytes());
            } else {
                out.extend_from_slice(&[0x1b, b'O', c]);
            }
        }
        Key::F(n @ 5..=20) => {
            const CODES: [u8; 16] = [15, 17, 18, 19, 20, 21, 23, 24, 25, 26, 28, 29, 31, 32, 33, 34];
            tilde(out, CODES[n as usize - 5]);
        }
        Key::F(_) => return false,
        Key::Enter => {
            if kitty && mods.any() {
                csi_u(out, 13, mods);
            } else {
                if mods.alt {
                    out.push(0x1b);
                }
                out.push(b'\r');
            }
        }
        Key::Tab => {
            if kitty && (mods.ctrl || mods.alt) {
                csi_u(out, 9, mods);
            } else if mods.shift {
                out.extend_from_slice(b"\x1b[Z");
            } else {
                out.push(b'\t');
            }
        }
        Key::Backspace => {
            if kitty && mods.any() {
                csi_u(out, 127, mods);
            } else {
                if mods.alt {
                    out.push(0x1b);
                }
                out.push(if mods.ctrl { 0x08 } else { 0x7f });
            }
        }
        Key::Escape => {
            if kitty {
                csi_u(out, 27, mods);
            } else {
                if mods.alt {
                    out.push(0x1b);
                }
                out.push(0x1b);
            }
        }
        Key::Char(c) => {
            if kitty && (mods.ctrl || mods.alt) {
                csi_u(out, c.to_lowercase().next().unwrap_or(c) as u32, mods);
                return true;
            }
            if mods.ctrl {
                let Some(b) = ctrl_byte(c) else { return false };
                if mods.alt {
                    out.push(0x1b);
                }
                out.push(b);
                return true;
            }
            if mods.alt {
                out.push(0x1b);
            }
            let mut buf = [0u8; 4];
            let c = if mods.shift { c.to_uppercase().next().unwrap_or(c) } else { c };
            out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
        }
    }
    true
}

/// The character of a key on the US layout by its virtual key code, for Meta and
/// the kitty protocol when the current layout is not Latin (Cyrillic, Greek...).
pub fn qwerty(code: u16) -> Option<char> {
    const KEYS: [(u16, char); 47] = [
        (0, 'a'),
        (1, 's'),
        (2, 'd'),
        (3, 'f'),
        (4, 'h'),
        (5, 'g'),
        (6, 'z'),
        (7, 'x'),
        (8, 'c'),
        (9, 'v'),
        (11, 'b'),
        (12, 'q'),
        (13, 'w'),
        (14, 'e'),
        (15, 'r'),
        (16, 'y'),
        (17, 't'),
        (18, '1'),
        (19, '2'),
        (20, '3'),
        (21, '4'),
        (22, '6'),
        (23, '5'),
        (24, '='),
        (25, '9'),
        (26, '7'),
        (27, '-'),
        (28, '8'),
        (29, '0'),
        (30, ']'),
        (31, 'o'),
        (32, 'u'),
        (33, '['),
        (34, 'i'),
        (35, 'p'),
        (37, 'l'),
        (38, 'j'),
        (39, '\''),
        (40, 'k'),
        (41, ';'),
        (42, '\\'),
        (43, ','),
        (44, '/'),
        (45, 'n'),
        (46, 'm'),
        (47, '.'),
        (50, '`'),
    ];
    KEYS.iter().find(|(k, _)| *k == code).map(|(_, c)| *c)
}

/// The shortcut of a key press as [keys] writes it (FR-CFG-5): the key by its code
/// (its place on a US keyboard), so a shortcut works in any layout as menu shortcuts
/// do; `typed` is the character for a key outside the US layout.
pub fn shortcut(
    code: u16,
    typed: Option<char>,
    cmd: bool,
    ctrl: bool,
    alt: bool,
    shift: bool,
) -> Option<ferma_config::Shortcut> {
    let named = match code {
        36 | 76 => Some("enter"),
        48 => Some("tab"),
        49 => Some("space"),
        51 => Some("backspace"),
        53 => Some("escape"),
        117 => Some("delete"),
        115 => Some("home"),
        119 => Some("end"),
        116 => Some("pageup"),
        121 => Some("pagedown"),
        123 => Some("left"),
        124 => Some("right"),
        125 => Some("down"),
        126 => Some("up"),
        122 => Some("f1"),
        120 => Some("f2"),
        99 => Some("f3"),
        118 => Some("f4"),
        96 => Some("f5"),
        97 => Some("f6"),
        98 => Some("f7"),
        100 => Some("f8"),
        101 => Some("f9"),
        109 => Some("f10"),
        103 => Some("f11"),
        111 => Some("f12"),
        _ => None,
    };
    let key = match named {
        Some(n) => n.to_string(),
        None => qwerty(code).or(typed)?.to_lowercase().to_string(),
    };
    Some(ferma_config::Shortcut { cmd, ctrl, alt, shift, key })
}

/// What the menu looks for among its shortcuts: `typed` as the event has it, but the letter of the
/// US keyboard for a key that types another alphabet, as AppKit does with Cmd held.
pub fn menu_text(code: u16, typed: &str, shift: bool) -> String {
    match qwerty(code) {
        Some(k) if typed.chars().all(|c| c.is_alphabetic() && !c.is_ascii()) => {
            if shift {
                ferma_config::with_shift(&k.to_string())
            } else {
                k.to_string()
            }
        }
        _ => typed.to_string(),
    }
}

/// The C0 byte Ctrl produces with a key, as in xterm.
fn ctrl_byte(c: char) -> Option<u8> {
    Some(match c.to_ascii_lowercase() {
        c @ 'a'..='z' => c as u8 - b'a' + 1,
        '@' | ' ' | '2' => 0,
        '[' | '3' => 0x1b,
        '\\' | '4' => 0x1c,
        ']' | '5' => 0x1d,
        '^' | '6' => 0x1e,
        '_' | '-' | '/' | '7' => 0x1f,
        '?' | '8' => 0x7f,
        _ => return None,
    })
}

/// Paste text for the program: in bracketed paste mode (2004) the text is wrapped
/// and every ESC inside it removed, so pasted text cannot end the paste (FR-IN-5).
pub fn paste_bytes(text: &str, bracketed: bool) -> Vec<u8> {
    let text = text.replace("\r\n", "\r").replace('\n', "\r");
    if !bracketed {
        return text.into_bytes();
    }
    let mut out = Vec::with_capacity(text.len() + 12);
    out.extend_from_slice(b"\x1b[200~");
    out.extend(text.bytes().filter(|&b| b != 0x1b));
    out.extend_from_slice(b"\x1b[201~");
    out
}

/// Largest piece of a paste in flight (docs/architecture.md, section 6.5).
pub const PASTE_PIECE: usize = 64 * 1024;
const PASTE_END: &[u8] = b"\x1b[201~";

/// A paste going out piece by piece (FR-IN-6): the next piece waits until fermad
/// says the previous one reached the program, so at most one piece is queued
/// anywhere and Ctrl+C drops the rest. The paste stays with the tab it began in.
#[derive(Default)]
pub struct PasteQueue {
    session: u32,
    queue: std::collections::VecDeque<u8>,
    waiting: bool,
    /// A bracketed paste was started and its end marker has not gone out.
    open: bool,
}

impl PasteQueue {
    pub fn session(&self) -> Option<u32> {
        (!self.queue.is_empty() || self.open).then_some(self.session)
    }

    /// Adds bytes from [`paste_bytes`] for `session`. A paste still going to another
    /// session is cancelled first: the bytes that close it come back.
    pub fn push(&mut self, session: u32, bytes: &[u8]) -> Option<(u32, &'static [u8])> {
        let cancelled = if self.session != session { self.cancel() } else { None };
        self.session = session;
        self.queue.extend(bytes);
        cancelled
    }

    /// The next piece to send, unless one is in flight.
    pub fn next_piece(&mut self) -> Option<(u32, Vec<u8>)> {
        if self.waiting || self.queue.is_empty() {
            return None;
        }
        let mut n = self.queue.len().min(PASTE_PIECE);
        if n < self.queue.len() {
            // Never cut a marker in two: ESC only comes in markers of a bracketed paste.
            if let Some(k) = (1..PASTE_END.len()).find(|&k| n > k && self.queue[n - k] == 0x1b) {
                n -= k;
            }
        }
        let piece: Vec<u8> = self.queue.drain(..n).collect();
        for w in piece.windows(PASTE_END.len()) {
            match w {
                b"\x1b[200~" => self.open = true,
                b"\x1b[201~" => self.open = false,
                _ => {}
            }
        }
        if self.queue.is_empty() {
            self.queue = Default::default();
        }
        self.waiting = true;
        Some((self.session, piece))
    }

    /// fermad took the piece in flight.
    pub fn taken(&mut self, session: u32) {
        if session == self.session {
            self.waiting = false;
        }
    }

    /// Drops what is not sent yet. Returns the end marker when a bracketed paste
    /// was cut, so the program leaves paste mode before the Ctrl+C that follows.
    pub fn cancel(&mut self) -> Option<(u32, &'static [u8])> {
        self.queue = Default::default();
        self.waiting = false;
        std::mem::take(&mut self.open).then_some((self.session, PASTE_END))
    }
}

/// A path quoted for the shell, for dropped files (FR-IN-7). File names may hold
/// newlines or ESC; those go as ANSI-C escapes (\xNN inside $'...') so that
/// dropping a file can never press Enter or send a control sequence.
pub fn shell_quote(path: &str) -> String {
    if !path.is_empty() && path.bytes().all(|b| b.is_ascii_alphanumeric() || b"/._-+,:@%".contains(&b)) {
        return path.to_string();
    }
    if path.chars().any(char::is_control) {
        let mut out = String::from("$'");
        for c in path.chars() {
            match c {
                '\'' => out.push_str("\\'"),
                '\\' => out.push_str("\\\\"),
                c if c.is_control() => {
                    let mut b = [0u8; 4];
                    for byte in c.encode_utf8(&mut b).bytes() {
                        out.push_str(&format!("\\x{byte:02x}"));
                    }
                }
                c => out.push(c),
            }
        }
        out.push('\'');
        return out;
    }
    format!("'{}'", path.replace('\'', "'\\''"))
}

/// ADR-0019: the key of Cmd+. — the key that types "." in the layout, or, in a layout whose
/// letters are not Latin (Russian: "ю"), the key in the place of "." on US keyboards (47).
/// Never another Latin key there (Dvorak's V).
pub fn is_period(code: u16, chars: &str) -> bool {
    chars == "." || (code == 47 && !chars.is_empty() && !chars.is_ascii())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cmd_period_is_the_key_of_the_period_in_any_layout() {
        // ADR-0019, review round 2: in Dvorak the key in the place of "." types V: Cmd+V there
        // closed the message instead of pasting.
        assert!(is_period(47, "."), "US");
        assert!(is_period(47, "ю"), "Russian: the same key");
        assert!(is_period(9, "."), "Dvorak: the key that types the period");
        assert!(!is_period(47, "v"), "Dvorak: V");
        assert!(!is_period(47, ""));
    }

    fn enc(key: Key, mods: Mods, m: Modes) -> String {
        let mut out = Vec::new();
        encode(key, mods, m, &mut out);
        String::from_utf8(out).unwrap()
    }

    const NONE: Mods = Mods { shift: false, alt: false, ctrl: false };
    const SHIFT: Mods = Mods { shift: true, alt: false, ctrl: false };
    const CTRL: Mods = Mods { shift: false, alt: false, ctrl: true };
    const ALT: Mods = Mods { shift: false, alt: true, ctrl: false };

    #[test]
    fn cursor_keys_follow_application_mode_and_modifiers() {
        // FR-IN-1.
        assert_eq!(enc(Key::Up, NONE, Modes::default()), "\x1b[A");
        assert_eq!(enc(Key::Up, NONE, Modes { app_cursor: true, kitty: 0 }), "\x1bOA");
        assert_eq!(enc(Key::Left, CTRL, Modes::default()), "\x1b[1;5D");
        assert_eq!(enc(Key::PageDown, SHIFT, Modes::default()), "\x1b[6;2~");
        assert_eq!(enc(Key::F(1), NONE, Modes::default()), "\x1bOP");
        assert_eq!(enc(Key::F(5), NONE, Modes::default()), "\x1b[15~");
        assert_eq!(enc(Key::F(12), ALT, Modes::default()), "\x1b[24;3~");
    }

    #[test]
    fn ctrl_and_meta() {
        // FR-IN-2, FR-IN-4: Ctrl+V reaches the program as 0x16.
        assert_eq!(enc(Key::Char('v'), CTRL, Modes::default()), "\x16");
        assert_eq!(enc(Key::Char('c'), CTRL, Modes::default()), "\x03");
        assert_eq!(enc(Key::Char('b'), ALT, Modes::default()), "\x1bb");
        assert_eq!(enc(Key::Backspace, ALT, Modes::default()), "\x1b\x7f");
        assert_eq!(enc(Key::Tab, SHIFT, Modes::default()), "\x1b[Z");
    }

    #[test]
    fn kitty_disambiguate_makes_shift_enter_distinct() {
        // FR-VT-8: Shift+Enter in agent TUIs.
        let k = Modes { app_cursor: false, kitty: 1 };
        assert_eq!(enc(Key::Enter, SHIFT, k), "\x1b[13;2u");
        assert_eq!(enc(Key::Enter, NONE, k), "\r");
        assert_eq!(enc(Key::Escape, NONE, k), "\x1b[27u");
        assert_eq!(enc(Key::Char('c'), CTRL, k), "\x1b[99;5u");
        assert_eq!(enc(Key::Char('a'), SHIFT, k), "A", "shifted text stays text");
        assert_eq!(enc(Key::Enter, SHIFT, Modes::default()), "\r");
    }

    #[test]
    fn latin_letters_by_key_code() {
        // Review: Option-as-Meta on the Russian layout sent ESC + a Cyrillic letter.
        assert_eq!(qwerty(8), Some('c'));
        assert_eq!(qwerty(0), Some('a'));
        assert_eq!(qwerty(36), None);
        assert_eq!(enc(Key::Char(qwerty(11).unwrap()), ALT, Modes::default()), "\x1bb");
        assert_eq!(enc(Key::Char('/'), CTRL, Modes::default()), "\x1f");
    }

    #[test]
    fn bracketed_paste_strips_escape() {
        // FR-IN-5.
        assert_eq!(paste_bytes("a\x1b[201~b\nc", true), b"\x1b[200~a[201~b\rc\x1b[201~".to_vec());
        assert_eq!(paste_bytes("x\r\ny", false), b"x\ry".to_vec());
    }

    #[test]
    fn dropped_paths_are_quoted() {
        // FR-IN-7.
        assert_eq!(shell_quote("/tmp/a.txt"), "/tmp/a.txt");
        assert_eq!(shell_quote("/tmp/my file's.png"), "'/tmp/my file'\\''s.png'");
        // Security review: a newline or ESC in a name must not reach the shell raw.
        let q = shell_quote("/tmp/a\nrm -rf ~\u{1b}[201~.txt");
        assert!(!q.chars().any(char::is_control), "{q:?}");
        assert_eq!(q, "$'/tmp/a\\x0arm -rf ~\\x1b[201~.txt'");
    }

    #[test]
    fn a_paste_goes_one_piece_at_a_time() {
        // FR-IN-6: the next piece waits for fermad.
        let mut q = PasteQueue::default();
        let bytes = paste_bytes(&"x".repeat(3 * PASTE_PIECE), true);
        assert!(q.push(5, &bytes).is_none());
        let (s, first) = q.next_piece().unwrap();
        assert_eq!(s, 5);
        assert!(first.len() <= PASTE_PIECE);
        assert!(q.next_piece().is_none(), "a second piece went out before the first was taken");
        q.taken(5);
        let mut sent = first;
        while let Some((_, p)) = q.next_piece() {
            sent.extend(p);
            q.taken(5);
        }
        assert_eq!(sent, bytes);
    }

    #[test]
    fn ctrl_c_ends_a_cut_bracketed_paste() {
        // FR-IN-6: after Ctrl+C the program must not stay in paste mode, or the
        // Ctrl+C itself would be pasted as text.
        let mut q = PasteQueue::default();
        q.push(2, &paste_bytes(&"y".repeat(2 * PASTE_PIECE), true));
        q.next_piece().unwrap();
        assert_eq!(q.cancel(), Some((2, &b"\x1b[201~"[..])));
        assert!(q.next_piece().is_none(), "the rest was dropped");
        assert_eq!(q.cancel(), None);
        // A paste that ended completely needs nothing more.
        q.push(2, &paste_bytes("short", true));
        q.next_piece().unwrap();
        assert_eq!(q.cancel(), None);
    }

    #[test]
    fn a_paste_piece_never_cuts_a_marker() {
        let mut q = PasteQueue::default();
        let mut bytes = vec![b'a'; PASTE_PIECE - 3];
        bytes.extend(paste_bytes("z", true));
        q.push(1, &bytes);
        let (_, p) = q.next_piece().unwrap();
        assert_eq!(p.len(), PASTE_PIECE - 3, "the cut moved before the marker");
        q.taken(1);
        let (_, rest) = q.next_piece().unwrap();
        assert!(rest.starts_with(b"\x1b[200~"));
    }

    #[test]
    fn a_paste_into_another_tab_closes_the_first() {
        let mut q = PasteQueue::default();
        q.push(1, &paste_bytes(&"q".repeat(2 * PASTE_PIECE), true));
        q.next_piece().unwrap();
        assert_eq!(q.push(2, b"next"), Some((1, &b"\x1b[201~"[..])));
        assert_eq!(q.next_piece().unwrap(), (2, b"next".to_vec()));
    }

    #[test]
    fn a_key_press_reads_as_its_shortcut_in_any_layout() {
        // FR-CFG-5: Cmd+Shift+= is "cmd++"; the key code decides, not the layout.
        let p = |s: &str| ferma_config::Shortcut::parse(s);
        assert_eq!(shortcut(24, Some('='), true, false, false, true), p("cmd++"));
        assert_eq!(shortcut(30, Some(']'), true, false, false, true), p("cmd+}"));
        // The "t" key in a Russian layout types "е" and is still "t".
        assert_eq!(shortcut(17, Some('е'), true, false, false, false), p("cmd+t"));
        assert_eq!(shortcut(36, None, false, true, true, false), p("ctrl+alt+enter"));
        assert_eq!(shortcut(122, None, false, false, true, false), p("alt+f1"));
    }

    #[test]
    fn the_menu_knows_its_shortcuts_in_any_layout() {
        // FR-TAB-4, review: Cmd+T that waited while another window took the keyboard was "е" in a Russian
        // layout: no tab opened, and what was typed for it ran in the one before.
        assert_eq!(menu_text(17, "е", false), "t");
        assert_eq!(menu_text(5, "П", true), "G");
        assert_eq!(menu_text(30, "Ъ", true), "}");
        // A Latin layout has its own places for the letters, and an arrow types none.
        assert_eq!(menu_text(12, "a", false), "a");
        assert_eq!(menu_text(124, "\u{F703}", false), "\u{F703}");
    }
}
