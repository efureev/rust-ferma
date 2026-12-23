//! Settings (FR-CFG-1, FR-CFG-2, FR-CFG-6). The file is a small subset of TOML:
//! sections, `key = value` with strings, numbers, booleans and arrays of strings.
//! Without the file defaults apply; a wrong key or value yields a warning that the
//! window shows and, on the first read, the default; on a reload the value in force
//! stays (`load_over`).

use std::path::{Path, PathBuf};

pub mod themes;

pub use themes::ThemeColors;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OptionAsMeta {
    Left,
    Right,
    Both,
    None,
}

/// NFR-SEC-3: what the window says when a program writes to the clipboard (OSC 52).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClipboardNotice {
    /// A copy right after the user's key, click or paste in that tab is told quietly in the
    /// session line; one with no such action, on a card.
    Unexpected,
    /// A card every time.
    Always,
    /// Nothing.
    Never,
}

/// FR-TAB-14: the folder a new tab or a new window opens in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NewDir {
    /// The folder of the current tab (FR-TAB-2).
    Current,
    /// The home folder.
    Home,
    /// A folder of one's own, as the file has it: absolute, or `~` and what follows it.
    Path(String),
}

impl NewDir {
    /// `"current"`, `"home"` or a path; None for anything else (a relative path says nothing
    /// about where it starts).
    pub fn parse(s: &str) -> Option<NewDir> {
        Some(match s {
            "current" => NewDir::Current,
            "home" => NewDir::Home,
            p if p.starts_with('/') || p == "~" || p.starts_with("~/") => NewDir::Path(p.to_string()),
            _ => return None,
        })
    }

    /// The value in file syntax, unquoted.
    pub fn id(&self) -> &str {
        match self {
            NewDir::Current => "current",
            NewDir::Home => "home",
            NewDir::Path(p) => p,
        }
    }

    /// The folder of one's own with `~` put in as `home`; None for the other two.
    pub fn folder(&self, home: &Path) -> Option<PathBuf> {
        let NewDir::Path(p) = self else { return None };
        Some(match p.strip_prefix('~') {
            Some(rest) => home.join(rest.trim_start_matches('/')),
            None => PathBuf::from(p),
        })
    }
}

/// `path` as the settings show it: under `home`, with `~` in its place.
pub fn tilde_path(path: &Path, home: &Path) -> String {
    match path.strip_prefix(home) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".into(),
        Ok(rest) if home != Path::new("/") => format!("~/{}", rest.display()),
        _ => path.display().to_string(),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ThemeName {
    /// Ferma Dark, `theme = "dark"`.
    Dark,
    /// Ferma Light, `theme = "light"`.
    Light,
    /// `dark_theme` or `light_theme` after the system appearance (FR-CFG-4).
    System,
    /// Another theme of the gallery or of the `themes` folder, by its id (FR-CFG-2).
    Named(String),
}

impl ThemeName {
    /// What `theme =` says in the file.
    pub fn id(&self) -> &str {
        match self {
            ThemeName::Dark => "dark",
            ThemeName::Light => "light",
            ThemeName::System => "system",
            ThemeName::Named(id) => id,
        }
    }

    /// A theme by its id as the settings file names it, also one whose file is gone (it draws
    /// as Ferma Dark, and the settings say so); None for an empty name.
    pub fn parse_id(id: &str) -> Option<ThemeName> {
        match id {
            "dark" => Some(ThemeName::Dark),
            "light" => Some(ThemeName::Light),
            "system" => Some(ThemeName::System),
            "" => None,
            other => Some(ThemeName::Named(other.to_string())),
        }
    }

    /// A theme by its id; None for a name no theme has.
    pub fn from_id(id: &str) -> Option<ThemeName> {
        match id {
            "dark" => Some(ThemeName::Dark),
            "light" => Some(ThemeName::Light),
            "system" => Some(ThemeName::System),
            other => themes::find(other).is_ok().then(|| ThemeName::Named(other.to_string())),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Colors {
    pub foreground: Option<[u8; 3]>,
    pub background: Option<[u8; 3]>,
    pub cursor: Option<[u8; 3]>,
    pub selection: Option<[u8; 3]>,
    pub palette: [Option<[u8; 3]>; 16],
}

/// A key with modifiers, as written in [keys] (FR-CFG-5): "cmd+shift+t", "ctrl+enter".
/// The key is a lower-case character or a name (enter, tab, space, escape, backspace,
/// delete, home, end, pageup, pagedown, left, right, up, down, f1…f12).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shortcut {
    pub cmd: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub key: String,
}

/// What Shift and `base` type on a US keyboard: "]" → "}", "d" → "D". AppKit
/// reports this in `charactersIgnoringModifiers`, and menus match on it.
pub fn with_shift(base: &str) -> String {
    let mut chars = base.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) => match SHIFTED.iter().find(|(_, b)| *b == c) {
            Some((s, _)) => s.to_string(),
            None => c.to_uppercase().collect(),
        },
        _ => base.to_string(),
    }
}

/// The longest `notifications.prefix`, in characters: the name of the tab comes after it.
const PREFIX: usize = 24;

const KEY_NAMES: [&str; 14] = [
    "enter",
    "tab",
    "space",
    "escape",
    "backspace",
    "delete",
    "home",
    "end",
    "pageup",
    "pagedown",
    "left",
    "right",
    "up",
    "down",
];

/// A symbol typed with Shift on a US keyboard and the key it is on: "cmd++" is
/// Cmd+Shift+=, as the key arrives (FR-CFG-5).
const SHIFTED: [(char, char); 21] = [
    ('+', '='),
    ('_', '-'),
    ('{', '['),
    ('}', ']'),
    ('|', '\\'),
    (':', ';'),
    ('"', '\''),
    ('<', ','),
    ('>', '.'),
    ('?', '/'),
    ('~', '`'),
    ('!', '1'),
    ('@', '2'),
    ('#', '3'),
    ('$', '4'),
    ('%', '5'),
    ('^', '6'),
    ('&', '7'),
    ('*', '8'),
    ('(', '9'),
    (')', '0'),
];

impl Shortcut {
    pub fn parse(text: &str) -> Option<Shortcut> {
        let text = text.trim().to_lowercase();
        // "cmd++": the key is the plus sign itself.
        let (mods, key) = match text.strip_suffix("++") {
            Some(m) => (m, "+".to_string()),
            None => {
                let (m, k) = text.rsplit_once('+').unwrap_or(("", &text));
                (m, k.to_string())
            }
        };
        let mut s = Shortcut { cmd: false, ctrl: false, alt: false, shift: false, key: String::new() };
        for m in mods.split('+').filter(|m| !m.is_empty()) {
            match m {
                "cmd" | "command" => s.cmd = true,
                "ctrl" | "control" => s.ctrl = true,
                "alt" | "opt" | "option" => s.alt = true,
                "shift" => s.shift = true,
                _ => return None,
            }
        }
        s.key = match key.as_str() {
            "return" => "enter".into(),
            "esc" => "escape".into(),
            "pgup" => "pageup".into(),
            "pgdn" => "pagedown".into(),
            k if k.chars().count() == 1 => {
                let c = k.chars().next().unwrap_or(' ');
                match SHIFTED.iter().find(|(s, _)| *s == c) {
                    Some((_, base)) => {
                        s.shift = true;
                        base.to_string()
                    }
                    None => k.into(),
                }
            }
            k if KEY_NAMES.contains(&k) => k.into(),
            k if k.strip_prefix('f').and_then(|n| n.parse::<u8>().ok()).is_some_and(|n| (1..=12).contains(&n)) => {
                k.into()
            }
            _ => return None,
        };
        Some(s)
    }
}

/// The key under Esc wherever a keyboard has it: § on a European one, ` on an American one.
pub const BELOW_ESC: &str = "below_esc";

impl Shortcut {
    /// FR-WIN-11: a shortcut that works in every app, as `[quick_terminal]` has it: written as in
    /// [keys], or with `below_esc`. None too for one that would take a plain key from all apps:
    /// it has Cmd, Ctrl or Option, or is a function key.
    pub fn parse_global(text: &str) -> Option<Shortcut> {
        let text = text.trim().to_lowercase();
        let s = match text.strip_suffix(BELOW_ESC) {
            Some(mods) => Shortcut { key: BELOW_ESC.into(), ..Shortcut::parse(&format!("{mods}a"))? },
            None => Shortcut::parse(&text)?,
        };
        s.is_global().then_some(s)
    }

    /// Whether an app may ask macOS for it (see [`Shortcut::parse_global`]).
    pub fn is_global(&self) -> bool {
        let function = self.key.len() > 1 && self.key.starts_with('f') && self.key[1..].parse::<u8>().is_ok();
        self.cmd || self.ctrl || self.alt || function
    }

    /// As the settings file writes it.
    pub fn id(&self) -> String {
        let mut out = String::new();
        for (on, name) in [(self.ctrl, "ctrl+"), (self.alt, "alt+"), (self.shift, "shift+"), (self.cmd, "cmd+")] {
            if on {
                out.push_str(name);
            }
        }
        out + &self.key
    }
}

/// FR-WIN-11: the side of the screen the quick terminal comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Top,
    Bottom,
    Left,
    Right,
}

impl Edge {
    pub const ALL: [Edge; 4] = [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right];

    pub fn id(self) -> &'static str {
        match self {
            Edge::Top => "top",
            Edge::Bottom => "bottom",
            Edge::Left => "left",
            Edge::Right => "right",
        }
    }
}

/// FR-WIN-11: the screen the quick terminal comes on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OnScreen {
    Pointer,
    Keyboard,
}

impl OnScreen {
    pub fn id(self) -> &'static str {
        match self {
            OnScreen::Pointer => "pointer",
            OnScreen::Keyboard => "keyboard",
        }
    }
}

/// `[quick_terminal]` (FR-WIN-11).
#[derive(Clone, Debug, PartialEq)]
pub struct QuickTerminal {
    pub enabled: bool,
    pub shortcut: Shortcut,
    pub edge: Edge,
    /// Percent of the free part of the screen: along the edge and away from it.
    pub length: u8,
    pub depth: u8,
    pub screen: OnScreen,
    /// It stays when the keyboard goes to another window.
    pub keep_open: bool,
}

impl QuickTerminal {
    /// The least of `length` and `depth`; the most is 100.
    pub const LEAST: u8 = 20;
}

impl Default for QuickTerminal {
    fn default() -> Self {
        QuickTerminal {
            enabled: false,
            shortcut: Shortcut { cmd: false, ctrl: false, alt: true, shift: false, key: BELOW_ESC.into() },
            edge: Edge::Top,
            length: 80,
            depth: 45,
            screen: OnScreen::Pointer,
            keep_open: false,
        }
    }
}

/// What a shortcut of [keys] does (FR-CFG-5).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeyAction {
    NewWindow,
    NewTab,
    CloseTab,
    NextTab,
    PreviousTab,
    NextWaiting,
    /// Tab 1…8; 9 is the last one.
    Tab(u8),
    ClearHistory,
    Copy,
    Paste,
    SelectAll,
    Bigger,
    Smaller,
    ResetFont,
    Settings,
    MoveTabToNewWindow,
    MergeWindows,
    /// FR-TAB-3: the last tab closed in this window, again.
    ReopenClosedTab,
    /// FR-TAB-15: the tab in front is pinned, or an ordinary one again.
    PinTab,
    /// FR-HIS-8: the output of the last command that ended, to the clipboard.
    CopyLastOutput,
    /// FR-HIS-6: the find bar, the next match (older) and the previous (newer).
    Find,
    FindNext,
    FindPrevious,
    /// FR-WIN-7: the command palette, and the same panel at the search of tabs.
    CommandPalette,
    QuickOpen,
    /// The shortcut does nothing, not even what the menu gives it.
    Nothing,
    /// These bytes go to the program ("text:" in the file; \e is Escape).
    Text(String),
}

impl KeyAction {
    pub fn parse(text: &str) -> Option<KeyAction> {
        if let Some(t) = text.strip_prefix("text:") {
            return Some(KeyAction::Text(t.to_string()));
        }
        Some(match text.trim() {
            "new_window" => KeyAction::NewWindow,
            "new_tab" => KeyAction::NewTab,
            "close_tab" => KeyAction::CloseTab,
            "next_tab" => KeyAction::NextTab,
            "previous_tab" => KeyAction::PreviousTab,
            "next_waiting" => KeyAction::NextWaiting,
            "clear_history" => KeyAction::ClearHistory,
            "copy" => KeyAction::Copy,
            "paste" => KeyAction::Paste,
            "select_all" => KeyAction::SelectAll,
            "bigger" => KeyAction::Bigger,
            "smaller" => KeyAction::Smaller,
            "reset_font" => KeyAction::ResetFont,
            "settings" => KeyAction::Settings,
            "move_tab_to_new_window" => KeyAction::MoveTabToNewWindow,
            "merge_windows" => KeyAction::MergeWindows,
            "reopen_closed_tab" => KeyAction::ReopenClosedTab,
            "pin_tab" => KeyAction::PinTab,
            "copy_last_output" => KeyAction::CopyLastOutput,
            "find" => KeyAction::Find,
            "find_next" => KeyAction::FindNext,
            "find_previous" => KeyAction::FindPrevious,
            "command_palette" => KeyAction::CommandPalette,
            "quick_open" => KeyAction::QuickOpen,
            "none" => KeyAction::Nothing,
            t => match t.strip_prefix("tab_").and_then(|n| n.parse::<u8>().ok()) {
                Some(n) if (1..=9).contains(&n) => KeyAction::Tab(n),
                _ => return None,
            },
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    pub font: String,
    pub font_size: f32,
    pub theme: ThemeName,
    /// The themes `theme = "system"` takes in the dark and in the light appearance.
    pub dark_theme: String,
    pub light_theme: String,
    pub colors: Colors,
    pub option_as_meta: OptionAsMeta,
    /// Default command of new tabs; empty means the login shell (FR-SES-2).
    pub command: Vec<String>,
    /// FR-IN-11: the command that opens a path from the output, with {file}, {line} and
    /// {column}; empty means the default text editor of macOS.
    pub editor: String,
    /// FR-TAB-14: where new tabs and new windows open.
    pub new_tab_dir: NewDir,
    pub new_window_dir: NewDir,
    pub cursor_blink: bool,
    /// FR-WIN-6: the session line under the terminal (folder, branch, commands).
    pub status_line: bool,
    pub history_rows: usize,
    /// FR-HIS-3 budgets: warm per session and for all sessions, cold per session (bytes).
    pub warm_bytes: usize,
    pub warm_total_bytes: usize,
    pub cold_bytes: u64,
    pub cold_total_bytes: u64,
    /// FR-HIS-4: history may go to disk.
    pub history_disk: bool,
    /// FR-SES-4 grace periods.
    pub kill_grace: f64,
    /// FR-AG-2 silence threshold.
    pub idle_after: f64,
    pub notifications: bool,
    /// FR-UPD-1: look for a new release once an hour and offer it.
    pub update_check: bool,
    /// FR-AG-9: working and waiting sessions also in the menu bar.
    pub menu_bar_icon: bool,
    /// FR-HIS-8: zsh of new tabs marks its prompts and commands (OSC 133); bash and fish add
    /// the marks by hand.
    pub shell_integration: bool,
    /// FR-VT-12: BEL plays the system sound besides flashing the tab.
    pub bell_sound: bool,
    /// NFR-SEC-3: how a program's write to the clipboard is told.
    pub clipboard_notice: ClipboardNotice,
    /// FR-AG-5: at most one notification per session in this many seconds.
    pub notify_interval: f64,
    /// FR-AG-17: a program with its arguments, run when an agent has waited for the user for so many
    /// seconds; empty: none.
    pub notify_command: Vec<String>,
    pub notify_command_after: f64,
    /// The same for an agent that stands until it is answered; 0: `notify_command_after`.
    pub notify_question_after: f64,
    /// FR-AG-17: which Ferma calls, before the name of the tab in what the command tells: one of several
    /// Macs. Empty: none.
    pub notify_prefix: String,
    /// FR-WIN-11.
    pub quick: QuickTerminal,
    /// FR-CFG-5: shortcuts of [keys], later lines over earlier ones.
    pub keys: Vec<(Shortcut, KeyAction)>,
}

impl Config {
    /// What `shortcut` is bound to in [keys], if anything.
    pub fn key_action(&self, shortcut: &Shortcut) -> Option<&KeyAction> {
        self.keys.iter().rev().find(|(s, _)| s == shortcut).map(|(_, a)| a)
    }
}

impl Config {
    /// System resolved to dark or light: the window knows the appearance and tells
    /// fermad; whoever draws or answers colours uses the result.
    pub fn resolved(&self, system_dark: bool) -> Config {
        let mut c = self.clone();
        if c.theme == ThemeName::System {
            let id = if system_dark { &c.dark_theme } else { &c.light_theme };
            c.theme = ThemeName::parse_id(id).filter(|t| *t != ThemeName::System).unwrap_or(if system_dark {
                ThemeName::Dark
            } else {
                ThemeName::Light
            });
        }
        c
    }

    /// The colours in force: the theme's, with the colours set in [colors] over them. An
    /// unresolved System counts as Ferma Dark ([`Config::resolved`] first), and so does a
    /// theme whose file is gone.
    pub fn theme_colors(&self) -> ThemeColors {
        let mut t = match &self.theme {
            ThemeName::Dark | ThemeName::System => themes::builtin("dark"),
            ThemeName::Light => themes::builtin("light"),
            ThemeName::Named(id) => themes::find(id).unwrap_or_else(|_| themes::builtin("dark")),
        };
        let o = &self.colors;
        t.foreground = o.foreground.unwrap_or(t.foreground);
        t.background = o.background.unwrap_or(t.background);
        t.cursor = o.cursor.unwrap_or(t.cursor);
        t.selection = o.selection.unwrap_or(t.selection);
        for (p, o) in t.palette.iter_mut().zip(o.palette) {
            *p = o.unwrap_or(*p);
        }
        // Colours of its own over a theme: its messages are made from them (ADR-0019).
        if o.foreground.is_some() || o.background.is_some() || o.palette.iter().any(Option::is_some) {
            t.notice = None;
        }
        t
    }

    /// Text, background and cursor colours after the theme and the overrides.
    pub fn terminal_colors(&self) -> [[u8; 3]; 3] {
        let t = self.theme_colors();
        [t.foreground, t.background, t.cursor]
    }
}

impl Default for Config {
    fn default() -> Self {
        Config {
            font: "Monaco".into(),
            font_size: 12.0,
            theme: ThemeName::Dark,
            dark_theme: "dark".into(),
            light_theme: "light".into(),
            colors: Colors { foreground: None, background: None, cursor: None, selection: None, palette: [None; 16] },
            option_as_meta: OptionAsMeta::Left,
            command: Vec::new(),
            editor: String::new(),
            new_tab_dir: NewDir::Current,
            new_window_dir: NewDir::Home,
            cursor_blink: false,
            status_line: true,
            history_rows: 2000,
            warm_bytes: 8 << 20,
            warm_total_bytes: 64 << 20,
            cold_bytes: 1 << 30,
            cold_total_bytes: 10 << 30,
            history_disk: true,
            kill_grace: 3.0,
            idle_after: 5.0,
            notifications: true,
            update_check: true,
            menu_bar_icon: false,
            shell_integration: true,
            bell_sound: false,
            clipboard_notice: ClipboardNotice::Unexpected,
            notify_interval: 30.0,
            notify_command: Vec::new(),
            notify_command_after: 60.0,
            notify_question_after: 0.0,
            notify_prefix: String::new(),
            quick: QuickTerminal::default(),
            keys: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Value {
    Str(String),
    Num(f64),
    Bool(bool),
    Array(Vec<String>),
}

/// `$FERMA_CONFIG`, else ~/.config/ferma/config.toml.
pub fn path() -> PathBuf {
    if let Some(p) = std::env::var_os("FERMA_CONFIG") {
        return PathBuf::from(p);
    }
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"));
    home.join(".config/ferma/config.toml")
}

/// Reads the settings file. A missing file is not an error.
pub fn load() -> (Config, Vec<String>) {
    load_over(&Config::default())
}

/// Reads the settings file again: a key whose value is wrong keeps its value from
/// `previous` instead of the default, so a typo does not shrink a budget at once.
pub fn load_over(previous: &Config) -> (Config, Vec<String>) {
    match std::fs::read_to_string(path()) {
        Ok(text) => parse_over(&text, previous),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            // FR-WIN-11: an editor may write the file anew, and for a moment there is none: the
            // quick terminal must not give its tabs away for that.
            let mut c = Config::default();
            c.quick.enabled = previous.quick.enabled;
            (c, Vec::new())
        }
        Err(e) => (previous.clone(), vec![format!("{}: {e}", path().display())]),
    }
}

fn parse_string(s: &str) -> Option<(String, &str)> {
    let s = s.strip_prefix('"')?;
    let mut out = String::new();
    let mut chars = s.char_indices();
    while let Some((i, c)) = chars.next() {
        match c {
            '"' => return Some((out, &s[i + 1..])),
            '\\' => match chars.next()?.1 {
                'n' => out.push('\n'),
                'e' => out.push('\x1b'),
                't' => out.push('\t'),
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                other => out.push(other),
            },
            c => out.push(c),
        }
    }
    None
}

fn parse_value(s: &str) -> Option<Value> {
    let s = s.trim();
    if s.starts_with('"') {
        let (v, rest) = parse_string(s)?;
        return rest.trim().is_empty().then_some(Value::Str(v));
    }
    if let Some(inner) = s.strip_prefix('[') {
        let mut items = Vec::new();
        let mut rest = inner.trim_start();
        loop {
            if let Some(r) = rest.strip_prefix(']') {
                return r.trim().is_empty().then_some(Value::Array(items));
            }
            let (v, r) = parse_string(rest)?;
            items.push(v);
            rest = r.trim_start();
            rest = rest.strip_prefix(',').map(str::trim_start).unwrap_or(rest);
        }
    }
    match s {
        "true" => return Some(Value::Bool(true)),
        "false" => return Some(Value::Bool(false)),
        _ => {}
    }
    s.replace('_', "").parse().ok().map(Value::Num)
}

fn strip_comment(line: &str) -> &str {
    let mut quoted = false;
    let mut escaped = false;
    for (i, c) in line.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' if quoted => escaped = true,
            '"' => quoted = !quoted,
            '#' if !quoted => return &line[..i],
            _ => {}
        }
    }
    line
}

fn hex_color(s: &str) -> Option<[u8; 3]> {
    let h = s.strip_prefix('#')?;
    if h.len() != 6 {
        return None;
    }
    let n = u32::from_str_radix(h, 16).ok()?;
    Some([(n >> 16) as u8, (n >> 8) as u8, n as u8])
}

pub fn parse(text: &str) -> (Config, Vec<String>) {
    parse_over(text, &Config::default())
}

/// [`parse`], where a known key with a wrong value keeps its value from `previous`.
pub fn parse_over(text: &str, previous: &Config) -> (Config, Vec<String>) {
    let mut c = Config::default();
    let keep = |c: &mut Config, full: &str| {
        if let Some(s) = full.strip_prefix("keys.").and_then(Shortcut::parse) {
            c.keys.extend(previous.key_action(&s).map(|a| (s.clone(), a.clone())));
            return;
        }
        let before = entries(previous).into_iter().find(|(k, _)| k == full).and_then(|(_, v)| v);
        if let Some(v) = before.as_deref().and_then(parse_value) {
            apply(c, full, v);
        }
    };
    let mut warnings = Vec::new();
    let mut section = String::new();
    let mut quick_told = false;
    for (no, raw) in text.lines().enumerate() {
        let line = strip_comment(raw).trim();
        if line.is_empty() {
            continue;
        }
        let at = no + 1;
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            section = name.trim().to_string();
            continue;
        }
        let Some((key, eq)) = split_key(line) else {
            warnings.push(format!("line {at}: expected key = value"));
            continue;
        };
        let value = &line[eq + 1..];
        let full = if section.is_empty() { key.to_string() } else { format!("{section}.{key}") };
        quick_told |= full == "quick_terminal.enabled";
        let Some(v) = parse_value(value) else {
            warnings.push(format!("line {at}: cannot read the value of {full}"));
            keep(&mut c, &full);
            continue;
        };
        if !apply(&mut c, &full, v) {
            warnings.push(format!("line {at}: unknown key or wrong value: {full}"));
            keep(&mut c, &full);
        }
    }
    if !warnings.is_empty() {
        // A misspelt key or section reads as "not set": on a reload it must not shrink
        // the history of open tabs, which a smaller limit for all tabs does at once.
        c.warm_total_bytes = c.warm_total_bytes.max(previous.warm_total_bytes);
        c.cold_total_bytes = c.cold_total_bytes.max(previous.cold_total_bytes);
        // FR-WIN-11: nor turn the quick terminal off, which moves its tabs out of it.
        if !quick_told {
            c.quick.enabled = previous.quick.enabled;
        }
    }
    // A theme the settings name but no file has stays named (a file may come back, and a change
    // elsewhere in the settings must not drop it); it draws as Ferma Dark meanwhile. Checked after
    // the budgets: it is no misspelt key, and its warning must not keep larger history limits.
    for (key, id) in [
        ("theme", c.theme.id().to_string()),
        ("dark_theme", c.dark_theme.clone()),
        ("light_theme", c.light_theme.clone()),
    ] {
        if !matches!(id.as_str(), "dark" | "light" | "system") && themes::find(&id).is_err() {
            warnings.push(format!(
                "{key}: no theme \"{id}\" among the built-in ones or in {}; Ferma Dark is drawn instead",
                themes::themes_dir().display()
            ));
        }
    }
    (c, warnings)
}

fn apply(c: &mut Config, key: &str, v: Value) -> bool {
    use Value::*;
    match (key, v) {
        ("font", Str(s)) if !s.is_empty() => c.font = s,
        ("font_size", Num(n)) if (6.0..=72.0).contains(&n) => c.font_size = n as f32,
        ("theme", Str(s)) => match ThemeName::parse_id(&s) {
            Some(t) => c.theme = t,
            None => return false,
        },
        ("dark_theme" | "light_theme", Str(s)) => {
            if !matches!(ThemeName::parse_id(&s), Some(t) if t != ThemeName::System) {
                return false;
            }
            if key == "dark_theme" {
                c.dark_theme = s;
            } else {
                c.light_theme = s;
            }
        }
        ("option_as_meta", Str(s)) => {
            c.option_as_meta = match s.as_str() {
                "left" => OptionAsMeta::Left,
                "right" => OptionAsMeta::Right,
                "both" => OptionAsMeta::Both,
                "none" => OptionAsMeta::None,
                _ => return false,
            }
        }
        ("command", Array(a)) => c.command = a,
        ("command", Str(s)) => c.command = vec![s],
        ("editor", Str(s)) => c.editor = s,
        ("new_tab_dir" | "new_window_dir", Str(s)) => {
            let Some(d) = NewDir::parse(&s) else { return false };
            if key == "new_tab_dir" {
                c.new_tab_dir = d;
            } else {
                c.new_window_dir = d;
            }
        }
        ("cursor_blink", Bool(b)) => c.cursor_blink = b,
        ("status_line", Bool(b)) => c.status_line = b,
        ("history.hot_rows", Num(n)) if (100.0..=100_000.0).contains(&n) => c.history_rows = n as usize,
        ("history.warm_mb", Num(n)) if (1.0..=4096.0).contains(&n) => c.warm_bytes = (n * 1048576.0) as usize,
        ("history.warm_total_mb", Num(n)) if (1.0..=16384.0).contains(&n) => {
            c.warm_total_bytes = (n * 1048576.0) as usize
        }
        ("history.cold_mb", Num(n)) if (0.0..=1_048_576.0).contains(&n) => c.cold_bytes = (n * 1048576.0) as u64,
        ("history.cold_total_mb", Num(n)) if (0.0..=16_777_216.0).contains(&n) => {
            c.cold_total_bytes = (n * 1048576.0) as u64
        }
        ("history.disk", Bool(b)) => c.history_disk = b,
        ("session.kill_grace", Num(n)) if (0.1..=60.0).contains(&n) => c.kill_grace = n,
        ("session.idle_after", Num(n)) if (0.5..=3600.0).contains(&n) => c.idle_after = n,
        ("notifications.enabled", Bool(b)) => c.notifications = b,
        ("updates.check", Bool(b)) => c.update_check = b,
        ("menu_bar_icon", Bool(b)) => c.menu_bar_icon = b,
        ("shell_integration", Bool(b)) => c.shell_integration = b,
        ("bell_sound", Bool(b)) => c.bell_sound = b,
        ("clipboard_notice", Str(s)) => {
            c.clipboard_notice = match s.as_str() {
                "unexpected" => ClipboardNotice::Unexpected,
                "always" => ClipboardNotice::Always,
                "never" => ClipboardNotice::Never,
                _ => return false,
            }
        }
        ("notifications.min_interval", Num(n)) if (0.0..=3600.0).contains(&n) => c.notify_interval = n,
        ("notifications.command", Array(a)) => c.notify_command = a,
        ("notifications.command", Str(s)) => c.notify_command = Some(s).filter(|s| !s.is_empty()).into_iter().collect(),
        ("notifications.command_after", Num(n)) if (0.1..=86400.0).contains(&n) => c.notify_command_after = n,
        ("notifications.command_after_question", Num(n)) if n == 0.0 || (0.1..=86400.0).contains(&n) => {
            c.notify_question_after = n
        }
        ("notifications.prefix", Str(s)) => {
            let s = s.trim();
            if s.chars().count() > PREFIX || s.contains(char::is_control) {
                return false;
            }
            c.notify_prefix = s.into();
        }
        ("quick_terminal.enabled", Bool(b)) => c.quick.enabled = b,
        ("quick_terminal.keep_open", Bool(b)) => c.quick.keep_open = b,
        ("quick_terminal.shortcut", Str(s)) => match Shortcut::parse_global(&s) {
            Some(s) => c.quick.shortcut = s,
            None => return false,
        },
        ("quick_terminal.edge", Str(s)) => match Edge::ALL.into_iter().find(|e| e.id() == s) {
            Some(e) => c.quick.edge = e,
            None => return false,
        },
        ("quick_terminal.length" | "quick_terminal.depth", Num(n))
            if (f64::from(QuickTerminal::LEAST)..=100.0).contains(&n) =>
        {
            let n = n.round() as u8;
            if key == "quick_terminal.length" {
                c.quick.length = n;
            } else {
                c.quick.depth = n;
            }
        }
        ("quick_terminal.screen", Str(s)) => {
            c.quick.screen = match s.as_str() {
                "pointer" => OnScreen::Pointer,
                "keyboard" => OnScreen::Keyboard,
                _ => return false,
            }
        }
        (k, Str(s)) if k.starts_with("keys.") => {
            let (Some(shortcut), Some(action)) = (Shortcut::parse(&k["keys.".len()..]), KeyAction::parse(&s)) else {
                return false;
            };
            c.keys.push((shortcut, action));
        }
        (k, Str(s)) if k.starts_with("colors.") => {
            let Some(rgb) = hex_color(&s) else { return false };
            let name = &k["colors.".len()..];
            match name {
                "foreground" => c.colors.foreground = Some(rgb),
                "background" => c.colors.background = Some(rgb),
                "cursor" => c.colors.cursor = Some(rgb),
                "selection" => c.colors.selection = Some(rgb),
                _ => match name.strip_prefix("color").and_then(|n| n.parse::<usize>().ok()) {
                    Some(i) if i < 16 => c.colors.palette[i] = Some(rgb),
                    _ => return false,
                },
            }
        }
        _ => return false,
    }
    true
}

// ---- writing (the settings window, FR-CFG-6) ----

/// Every setting as `(key, value)` in file syntax; colours that follow the theme are None.
pub fn entries(c: &Config) -> Vec<(String, Option<String>)> {
    let s = |v: &str| Some(quote(v));
    let n = |v: f64| Some(number(v));
    let list = |a: &[String]| Some(format!("[{}]", a.iter().map(|a| quote(a)).collect::<Vec<_>>().join(", ")));
    let b = |v: bool| Some(v.to_string());
    let mb = |v: f64| Some(number((v / 1048576.0 * 100.0).round() / 100.0));
    let mut out = vec![
        ("font".to_string(), s(&c.font)),
        // As typed: 13.3 stays 13.3, not the f64 of the nearest f32.
        (
            "font_size".into(),
            Some(if c.font_size.fract() == 0.0 {
                format!("{}", c.font_size as i64)
            } else {
                format!("{}", c.font_size)
            }),
        ),
        ("theme".into(), s(c.theme.id())),
        ("dark_theme".into(), s(&c.dark_theme)),
        ("light_theme".into(), s(&c.light_theme)),
        ("cursor_blink".into(), b(c.cursor_blink)),
        ("status_line".into(), b(c.status_line)),
        ("bell_sound".into(), b(c.bell_sound)),
        (
            "clipboard_notice".into(),
            s(match c.clipboard_notice {
                ClipboardNotice::Unexpected => "unexpected",
                ClipboardNotice::Always => "always",
                ClipboardNotice::Never => "never",
            }),
        ),
        (
            "option_as_meta".into(),
            s(match c.option_as_meta {
                OptionAsMeta::Left => "left",
                OptionAsMeta::Right => "right",
                OptionAsMeta::Both => "both",
                OptionAsMeta::None => "none",
            }),
        ),
        ("command".into(), list(&c.command)),
        ("editor".into(), s(&c.editor)),
        ("new_tab_dir".into(), s(c.new_tab_dir.id())),
        ("new_window_dir".into(), s(c.new_window_dir.id())),
        ("session.kill_grace".into(), n(c.kill_grace)),
        ("session.idle_after".into(), n(c.idle_after)),
        ("history.hot_rows".into(), n(c.history_rows as f64)),
        ("history.warm_mb".into(), mb(c.warm_bytes as f64)),
        ("history.warm_total_mb".into(), mb(c.warm_total_bytes as f64)),
        ("history.cold_mb".into(), mb(c.cold_bytes as f64)),
        ("history.cold_total_mb".into(), mb(c.cold_total_bytes as f64)),
        ("history.disk".into(), b(c.history_disk)),
        ("notifications.enabled".into(), b(c.notifications)),
        ("updates.check".into(), b(c.update_check)),
        ("menu_bar_icon".into(), b(c.menu_bar_icon)),
        ("shell_integration".into(), b(c.shell_integration)),
        ("notifications.min_interval".into(), n(c.notify_interval)),
        ("notifications.command".into(), list(&c.notify_command)),
        ("notifications.command_after".into(), n(c.notify_command_after)),
        ("notifications.command_after_question".into(), n(c.notify_question_after)),
        ("notifications.prefix".into(), s(&c.notify_prefix)),
        ("quick_terminal.enabled".into(), b(c.quick.enabled)),
        ("quick_terminal.shortcut".into(), s(&c.quick.shortcut.id())),
        ("quick_terminal.edge".into(), s(c.quick.edge.id())),
        ("quick_terminal.length".into(), n(c.quick.length.into())),
        ("quick_terminal.depth".into(), n(c.quick.depth.into())),
        ("quick_terminal.screen".into(), s(c.quick.screen.id())),
        ("quick_terminal.keep_open".into(), b(c.quick.keep_open)),
    ];
    let named = [
        ("foreground", c.colors.foreground),
        ("background", c.colors.background),
        ("cursor", c.colors.cursor),
        ("selection", c.colors.selection),
    ];
    for (name, v) in named {
        out.push((format!("colors.{name}"), v.map(hex)));
    }
    for (i, v) in c.colors.palette.iter().enumerate() {
        out.push((format!("colors.color{i}"), v.map(hex)));
    }
    out
}

/// `c` with `key = value` (file syntax) applied, or None when the file would not accept it.
pub fn with_value(c: &Config, key: &str, value: &str) -> Option<Config> {
    let mut out = c.clone();
    apply(&mut out, key, parse_value(value)?).then_some(out)
}

/// A command line as the settings window shows it: words split by spaces, quotes group.
pub fn split_command(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut word = String::new();
    let mut started = false;
    let mut quote: Option<char> = None;
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some('"') | None, '\\') => {
                if let Some(n) = chars.next() {
                    word.push(n);
                }
                started = true;
            }
            (Some(_), c) => word.push(c),
            (None, '"' | '\'') => {
                quote = Some(c);
                started = true;
            }
            (None, c) if c.is_whitespace() => {
                if started {
                    out.push(std::mem::take(&mut word));
                    started = false;
                }
            }
            (None, c) => {
                word.push(c);
                started = true;
            }
        }
    }
    if started {
        out.push(word);
    }
    out
}

/// The opposite of [`split_command`].
pub fn join_command(argv: &[String]) -> String {
    let word = |a: &String| {
        if !a.is_empty() && !a.chars().any(|c| c.is_whitespace() || matches!(c, '"' | '\'' | '\\')) {
            return a.clone();
        }
        let mut q = String::from("\"");
        for c in a.chars() {
            if matches!(c, '"' | '\\') {
                q.push('\\');
            }
            q.push(c);
        }
        q.push('"');
        q
    };
    argv.iter().map(word).collect::<Vec<_>>().join(" ")
}

/// The file text with the settings that differ between `old` and `new` rewritten
/// in place; comments, order and unknown keys stay as they were.
pub fn edit(text: &str, old: &Config, new: &Config) -> String {
    let mut text = text.to_string();
    for ((key, before), (_, after)) in entries(old).into_iter().zip(entries(new)) {
        if before != after {
            text = set_key(&text, &key, after.as_deref());
        }
    }
    text
}

/// Writes into the settings file the keys that differ between `old` (what the
/// settings window showed) and `new`; everything else in the file, including edits
/// made meanwhile in an editor, stays. A symlinked file (dotfiles) is written where
/// the link points, with the permissions it had.
pub fn save(old: &Config, new: &Config) -> std::io::Result<()> {
    save_to(&path(), old, new)
}

/// Where a link points, also when its target (or a link it leads to) does not exist yet.
fn resolve(link: &std::path::Path) -> std::path::PathBuf {
    if let Ok(p) = std::fs::canonicalize(link) {
        return p;
    }
    let mut at = link.to_path_buf();
    // A bound on the chain: a loop of links ends here instead of spinning.
    for _ in 0..16 {
        match std::fs::read_link(&at) {
            Ok(t) if t.is_absolute() => at = t,
            Ok(t) => at = at.parent().map(|d| d.join(&t)).unwrap_or(t),
            Err(_) => break,
        }
    }
    at
}

fn save_to(link: &std::path::Path, old: &Config, new: &Config) -> std::io::Result<()> {
    let target = resolve(link);
    let text = match std::fs::read_to_string(&target) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e),
    };
    let out = edit(&text, old, new);
    if out == text {
        return Ok(());
    }
    if let Some(dir) = target.parent() {
        std::fs::create_dir_all(dir)?;
    }
    // A whole file or none: an editor or the daemon never reads half of it. The
    // temporary file has the target's permissions from its first byte (`command`
    // may hold a token) and is never a file or link someone left in its place.
    use std::io::Write;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let mode = std::fs::metadata(&target).map(|m| m.permissions().mode() & 0o7777).unwrap_or(0o600);
    let tmp = target.with_extension("toml.saving");
    let _ = std::fs::remove_file(&tmp);
    let written = (|| {
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(mode).open(&tmp)?;
        f.write_all(out.as_bytes())?;
        f.sync_all()?;
        std::fs::rename(&tmp, &target)
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    written
}

/// A number typed into the settings window in file syntax, or None when it is
/// ambiguous: a decimal comma is a point ("1,5"), but "10,240" may mean ten thousand.
pub fn number_text(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if let Some((int, frac)) = raw.split_once(',') {
        let digits = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit());
        if digits(int) && int != "0" && frac.len() == 3 && digits(frac) {
            return None;
        }
    }
    Some(raw.replace(',', "."))
}

fn quote(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn number(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e15 { format!("{}", v as i64) } else { format!("{v}") }
}

fn hex(rgb: [u8; 3]) -> String {
    format!("\"#{:02x}{:02x}{:02x}\"", rgb[0], rgb[1], rgb[2])
}

/// The key of a `key = value` line without the quotes TOML wants around "cmd+shift+t", and the
/// byte offset of its `=`: a quoted key may hold one itself ("cmd+=").
fn split_key(line: &str) -> Option<(&str, usize)> {
    let start = line.len() - line.trim_start().len();
    let quoted = line[start..].strip_prefix('"').and_then(|rest| rest.find('"')).map(|end| start + end + 2);
    let from = quoted.unwrap_or(0);
    let eq = from + line[from..].find('=')?;
    let key = line[..eq].trim();
    Some((key.strip_prefix('"').and_then(|k| k.strip_suffix('"')).unwrap_or(key), eq))
}

/// The full key of a `key = value` line in `section`, and the byte offset of its `=`.
fn line_key(section: &str, line: &str) -> Option<(String, usize)> {
    let (key, eq) = split_key(strip_comment(line))?;
    if key.is_empty() || key.starts_with('[') {
        return None;
    }
    Some((if section.is_empty() { key.to_string() } else { format!("{section}.{key}") }, eq))
}

fn section_of(line: &str) -> Option<&str> {
    strip_comment(line).trim().strip_prefix('[')?.strip_suffix(']').map(str::trim)
}

/// Sets `key` to `value` (file syntax) or removes it (None).
pub fn set_key(text: &str, key: &str, value: Option<&str>) -> String {
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    let mut section = String::new();
    let mut found = false;
    let mut i = 0;
    while i < lines.len() {
        if let Some(name) = section_of(&lines[i]) {
            section = name.to_string();
            i += 1;
            continue;
        }
        let Some((full, eq)) = line_key(&section, &lines[i]) else {
            i += 1;
            continue;
        };
        if full != key {
            i += 1;
            continue;
        }
        found = true;
        let Some(value) = value else {
            lines.remove(i);
            continue;
        };
        let line = &lines[i];
        let code = strip_comment(line);
        let comment = &line[code.len()..];
        let gap = if comment.is_empty() { 0 } else { (code.len() - code.trim_end().len()).max(1) };
        lines[i] = format!("{} {value}{}{comment}", &line[..eq + 1], " ".repeat(gap));
        i += 1;
    }
    if found || value.is_none() {
        return join(lines, text);
    }
    let value = value.unwrap();
    let (sec, leaf) = key.rsplit_once('.').unwrap_or(("", key));
    // Where the key goes: after the last line of its section, or of the top level.
    let mut section = String::new();
    let mut last_in: Option<usize> = None;
    let mut header: Option<usize> = None;
    let mut first_header: Option<usize> = None;
    // `notifications.enabled = true` at the top: TOML forbids a [notifications] header then.
    let mut last_dotted: Option<usize> = None;
    let prefix = format!("{sec}.");
    for (n, l) in lines.iter().enumerate() {
        if let Some(name) = section_of(l) {
            section = name.to_string();
            first_header.get_or_insert(n);
            if section == sec {
                header = Some(n);
            }
            continue;
        }
        let Some((full, _)) = line_key(&section, l) else { continue };
        if section == sec {
            last_in = Some(n);
        } else if section.is_empty() && !sec.is_empty() && full.starts_with(&prefix) {
            last_dotted = Some(n);
        }
    }
    let line = format!("{leaf} = {value}");
    match (last_in.or(header), sec.is_empty()) {
        (Some(n), _) => lines.insert(n + 1, line),
        (None, false) if last_dotted.is_some() => lines.insert(last_dotted.unwrap() + 1, format!("{key} = {value}")),
        (None, true) => {
            // Before the first section and the comment lines that belong to it.
            let mut at = first_header.unwrap_or(lines.len());
            while first_header.is_some() && at > 0 && lines[at - 1].trim_start().starts_with('#') {
                at -= 1;
            }
            lines.insert(at, line);
            if first_header.is_some() {
                lines.insert(at + 1, String::new());
            }
        }
        (None, false) => {
            if lines.last().is_some_and(|l| !l.trim().is_empty()) {
                lines.push(String::new());
            }
            lines.push(format!("[{sec}]"));
            lines.push(line);
        }
    }
    join(lines, text)
}

fn join(lines: Vec<String>, original: &str) -> String {
    // A file written on Windows keeps its line ends.
    let eol = if original.contains("\r\n") { "\r\n" } else { "\n" };
    let mut out = lines.join(eol);
    if !out.is_empty() && (original.ends_with('\n') || original.is_empty()) {
        out.push_str(eol);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_settings_and_reports_mistakes() {
        // FR-CFG-1, FR-CFG-2.
        let (c, w) = parse(
            r##"
            font = "JetBrains Mono"   # comment
            font_size = 14
            theme = "light"
            option_as_meta = "both"
            command = ["claude", "--resume"]
            [session]
            kill_grace = 1.5
            [colors]
            background = "#101010"
            color1 = "#ff0000"
            [oops]
            what = 1
            font_size = 1000
            "##,
        );
        assert_eq!(c.font, "JetBrains Mono");
        assert_eq!(c.font_size, 14.0);
        assert_eq!(c.theme, ThemeName::Light);
        assert_eq!(c.option_as_meta, OptionAsMeta::Both);
        assert_eq!(c.command, vec!["claude", "--resume"]);
        assert_eq!(c.kill_grace, 1.5);
        assert_eq!(c.colors.background, Some([0x10, 0x10, 0x10]));
        assert_eq!(c.colors.palette[1], Some([0xff, 0, 0]));
        assert_eq!(w.len(), 2, "{w:?}");
        assert!(w[0].contains("oops.what"));
    }

    #[test]
    fn wrong_values_keep_defaults() {
        let (c, w) = parse("font_size = \"big\"\ntheme = \"pink\"\nbroken line\n");
        // A theme no file has keeps its name (ADR-0014 review, round 4: choosing Ferma Dark
        // must then write it) and draws as the default; the warning says so.
        assert_eq!(c, Config { theme: ThemeName::Named("pink".into()), ..Config::default() });
        assert_eq!(c.theme_colors(), Config::default().theme_colors());
        assert_eq!(w.len(), 3);
        assert!(w.iter().any(|w| w.contains("no theme \"pink\"")), "{w:?}");
    }
    #[test]
    fn the_window_rewrites_only_what_changed() {
        // FR-CFG-6: comments, order and unknown keys survive; a value keeps its comment.
        let text = "# my settings\nfont = \"Menlo\"   # the font\ntheme = \"dark\"\nmystery = 1\n\n[history]\nhot_rows = 500\n";
        let old = parse(text).0;
        let mut new = old.clone();
        new.theme = ThemeName::Light;
        new.history_rows = 3000;
        let out = edit(text, &old, &new);
        assert_eq!(
            out,
            "# my settings\nfont = \"Menlo\"   # the font\ntheme = \"light\"\nmystery = 1\n\n[history]\nhot_rows = 3000\n"
        );
        let mut size = new.clone();
        size.font = "SF Mono".into();
        assert_eq!(edit(&out, &new, &size).lines().nth(1), Some("font = \"SF Mono\"   # the font"));
    }

    #[test]
    fn a_new_key_goes_to_its_section() {
        // FR-CFG-6.
        let text = "font = \"Menlo\"\n\n[session]\nkill_grace = 2\n";
        let old = parse(text).0;
        let mut new = old.clone();
        new.cursor_blink = true;
        new.idle_after = 9.5;
        new.warm_bytes = 16 << 20;
        new.colors.background = Some([1, 2, 255]);
        let out = edit(text, &old, &new);
        assert_eq!(
            out,
            "font = \"Menlo\"\ncursor_blink = true\n\n[session]\nkill_grace = 2\nidle_after = 9.5\n\n[history]\nwarm_mb = 16\n\n[colors]\nbackground = \"#0102ff\"\n"
        );
        let (back, warnings) = parse(&out);
        assert_eq!(back, new);
        assert!(warnings.is_empty());
    }

    #[test]
    fn a_dotted_key_at_the_top_is_rewritten_in_place() {
        // docs/settings.md writes notifications.enabled at the top level.
        let text = "notifications.enabled = true\n";
        let old = parse(text).0;
        let mut new = old.clone();
        new.notifications = false;
        assert_eq!(edit(text, &old, &new), "notifications.enabled = false\n");
    }

    #[test]
    fn a_colour_back_to_the_theme_leaves_the_file() {
        let text = "[colors]\nbackground = \"#101010\"   # dim\ncolor1 = \"#ff0000\"\n";
        let old = parse(text).0;
        let mut new = old.clone();
        new.colors.background = None;
        assert_eq!(edit(text, &old, &new), "[colors]\ncolor1 = \"#ff0000\"\n");
    }

    #[test]
    fn the_command_for_an_agent_that_waits_is_a_word_or_a_list() {
        // FR-AG-17: empty for nothing, however it is written.
        let command = |v: &str| {
            let (c, w) = parse(&format!("notifications.command = {v}\n"));
            assert_eq!(w.len(), 0, "{v}: {w:?}");
            c.notify_command
        };
        assert_eq!(command("[\"/bin/sh\", \"-c\", \"say \\\"hi\\\"\"]"), ["/bin/sh", "-c", "say \"hi\""]);
        assert_eq!(command("\"~/bin/tell me\""), ["~/bin/tell me"]);
        assert_eq!((command("[]").len(), command("\"\"").len()), (0, 0));
        assert_eq!(parse("notifications.command_after = 0\n").1.len(), 1, "it would call at once");
        // Of a question sooner, or 0: at the same time.
        let question = |v: &str| parse(&format!("notifications.command_after_question = {v}\n"));
        assert_eq!((question("20").1.len(), question("0").1.len()), (0, 0));
        assert_eq!((question("0.05").1.len(), question("-1").1.len(), question("90000").1.len()), (1, 1, 1));
    }

    #[test]
    fn the_prefix_of_messages_is_one_short_line() {
        // FR-AG-17: it stands before the name of the tab, on the screen of a phone.
        let prefix = |v: &str| {
            let (c, w) = parse(&format!("notifications.prefix = {v}\n"));
            (c.notify_prefix, w.len())
        };
        assert_eq!(prefix("\"Дом\""), ("Дом".into(), 0));
        assert_eq!(prefix("\"  🏠 \""), ("🏠".into(), 0));
        assert_eq!((prefix("\"\""), prefix("\"  \"")), ((String::new(), 0), (String::new(), 0)));
        assert_eq!(prefix(&format!("\"{}\"", "я".repeat(24))), ("я".repeat(24), 0));
        for bad in [format!("\"{}\"", "я".repeat(25)), "\"a\\nb\"".into(), "5".into(), "true".into()] {
            assert_eq!(prefix(&bad), (String::new(), 1), "{bad}");
        }
    }

    #[test]
    fn every_setting_survives_a_write_and_a_read() {
        // FR-CFG-6: every key the window writes reads back the same.
        let mut c = Config {
            font: "Fira \"Code\" \\ Mono".into(),
            font_size: 15.5,
            theme: ThemeName::Light,
            option_as_meta: OptionAsMeta::None,
            command: vec!["claude".into(), "--resume".into()],
            editor: "code -g \"{file}\":{line}:{column}".into(),
            new_tab_dir: NewDir::Path("~/work/my \"repo\"".into()),
            new_window_dir: NewDir::Current,
            bell_sound: true,
            clipboard_notice: ClipboardNotice::Never,
            cursor_blink: true,
            status_line: false,
            history_rows: 4000,
            warm_bytes: 3 << 20,
            warm_total_bytes: 100 << 20,
            cold_bytes: 0,
            cold_total_bytes: 2 << 30,
            history_disk: false,
            kill_grace: 0.5,
            idle_after: 12.0,
            notifications: false,
            notify_interval: 0.0,
            notify_command: vec!["~/bin/tell me".into(), "--quiet".into()],
            notify_command_after: 300.0,
            notify_question_after: 20.0,
            notify_prefix: "Дом \"1\"".into(),
            update_check: false,
            menu_bar_icon: true,
            shell_integration: false,
            quick: QuickTerminal {
                enabled: true,
                shortcut: Shortcut::parse_global("ctrl+shift+f5").unwrap(),
                edge: Edge::Left,
                length: 100,
                depth: 20,
                screen: OnScreen::Keyboard,
                keep_open: true,
            },
            ..Config::default()
        };
        c.colors.foreground = Some([1, 2, 3]);
        c.colors.cursor = Some([4, 5, 6]);
        c.colors.selection = Some([7, 8, 9]);
        c.colors.palette[15] = Some([0xfe, 0xdc, 0xba]);
        let text = edit("", &Config::default(), &c);
        let (back, warnings) = parse(&text);
        assert!(warnings.is_empty(), "{warnings:?}\n{text}");
        assert_eq!(back, c, "{text}");
        assert_eq!(edit(&text, &back, &c), text, "nothing changes, nothing is written");
    }

    #[test]
    fn the_folder_of_new_tabs_and_windows() {
        // FR-TAB-14: like before by default, a keyword or a path that says where it starts.
        let c = Config::default();
        assert_eq!((c.new_tab_dir.clone(), c.new_window_dir.clone()), (NewDir::Current, NewDir::Home));
        let (c, warnings) = parse("new_tab_dir = \"~/work\"\nnew_window_dir = \"current\"\n");
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(c.new_tab_dir, NewDir::Path("~/work".into()));
        assert_eq!(c.new_window_dir, NewDir::Current);
        for bad in ["work", "./work", "~user/work", "", "Home"] {
            let (c, warnings) = parse(&format!("new_tab_dir = \"{bad}\"\n"));
            assert_eq!(c.new_tab_dir, NewDir::Current, "{bad}");
            assert_eq!(warnings.len(), 1, "{bad}: {warnings:?}");
        }
        let home = Path::new("/Users/me");
        assert_eq!(NewDir::Path("~".into()).folder(home).unwrap(), home);
        assert_eq!(NewDir::Path("~/a b".into()).folder(home).unwrap(), home.join("a b"));
        assert_eq!(NewDir::Path("/srv/x".into()).folder(home).unwrap(), Path::new("/srv/x"));
        assert_eq!(NewDir::Home.folder(home), None);
        assert_eq!(tilde_path(Path::new("/Users/me/work"), home), "~/work");
        assert_eq!(tilde_path(home, home), "~");
        assert_eq!(tilde_path(Path::new("/Users/meta"), home), "/Users/meta");
        assert_eq!(tilde_path(Path::new("/tmp"), Path::new("/")), "/tmp");
    }

    #[test]
    fn values_out_of_range_are_not_taken() {
        let c = Config::default();
        assert_eq!(with_value(&c, "font_size", "14").map(|c| c.font_size), Some(14.0));
        assert!(with_value(&c, "font_size", "1000").is_none());
        assert!(with_value(&c, "history.hot_rows", "many").is_none());
        assert!(with_value(&c, "colors.color3", "\"#00ff00\"").is_some());
        assert!(with_value(&c, "colors.color16", "\"#00ff00\"").is_none());
    }

    #[test]
    fn a_command_line_splits_into_words_and_back() {
        let argv = split_command(r#"claude --resume "my session" 'a b' x\ y"#);
        assert_eq!(argv, ["claude", "--resume", "my session", "a b", "x y"]);
        for case in [vec!["sh", "-c", "echo \"hi\" \\ there"], vec!["", "a"], vec![]] {
            let argv: Vec<String> = case.iter().map(|s| s.to_string()).collect();
            assert_eq!(split_command(&join_command(&argv)), argv, "{}", join_command(&argv));
        }
        assert!(split_command("   ").is_empty());
    }

    #[test]
    fn saving_writes_through_a_symlink() {
        // FR-CFG-6: dotfiles keep their link and a private file stays private.
        let dir = std::env::temp_dir().join(format!("ferma-config-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("dotfiles")).unwrap();
        let real = dir.join("dotfiles/ferma.toml");
        std::fs::write(&real, "# mine\ntheme = \"dark\"\n").unwrap();
        let link = dir.join("config.toml");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let c = Config { theme: ThemeName::Light, ..Config::default() };
        std::fs::set_permissions(&real, std::os::unix::fs::PermissionsExt::from_mode(0o600)).unwrap();
        save_to(&link, &Config::default(), &c).unwrap();
        assert!(std::fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
        assert_eq!(std::fs::read_to_string(&real).unwrap(), "# mine\ntheme = \"light\"\n");
        // A private file stays private: `command` may hold a token.
        assert_eq!(
            std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&real).unwrap().permissions()) & 0o777,
            0o600
        );
        // A link whose target is not there yet (dotfiles not deployed) stays a link.
        let dangling = dir.join("dangling.toml");
        std::os::unix::fs::symlink(dir.join("dotfiles/later.toml"), &dangling).unwrap();
        save_to(&dangling, &Config::default(), &c).unwrap();
        assert!(std::fs::symlink_metadata(&dangling).unwrap().file_type().is_symlink());
        assert_eq!(std::fs::read_to_string(dir.join("dotfiles/later.toml")).unwrap(), "theme = \"light\"\n");
        // A missing file and folder are created.
        let fresh = dir.join("new/config.toml");
        save_to(&fresh, &Config::default(), &c).unwrap();
        assert_eq!(std::fs::read_to_string(&fresh).unwrap(), "theme = \"light\"\n");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_edit_made_in_an_editor_meanwhile_stays() {
        // Review: the window showed font_size 13, the file says 15 by now; a theme change keeps 15.
        let dir = std::env::temp_dir().join(format!("ferma-config-meanwhile-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("config.toml");
        std::fs::write(&file, "font_size = 15\n").unwrap();
        let shown = Config::default();
        let new = Config { theme: ThemeName::Light, ..shown.clone() };
        save_to(&file, &shown, &new).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "font_size = 15\ntheme = \"light\"\n");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_wrong_value_keeps_the_value_in_force() {
        // Review: a typo in a budget must not shrink it to the default at once.
        let previous = Config { warm_total_bytes: 1024 << 20, font_size: 15.0, ..Config::default() };
        let (c, w) = parse_over("[history]\nwarm_total_mb = 1O24\n", &previous);
        assert_eq!(w.len(), 1);
        assert_eq!(c.warm_total_bytes, 1024 << 20);
        // A key that is gone from the file goes back to the default.
        assert_eq!(c.font_size, Config::default().font_size);
    }

    #[test]
    fn a_new_key_follows_dotted_keys_and_section_comments() {
        let text = "notifications.enabled = true\n";
        let old = parse(text).0;
        let new = Config { notify_interval: 60.0, ..old.clone() };
        assert_eq!(edit(text, &old, &new), "notifications.enabled = true\nnotifications.min_interval = 60\n");
        let text = "# Budgets\n[history]\nhot_rows = 500\n";
        let old = parse(text).0;
        let new = Config { cursor_blink: true, ..old.clone() };
        assert_eq!(edit(text, &old, &new), "cursor_blink = true\n\n# Budgets\n[history]\nhot_rows = 500\n");
    }

    #[test]
    fn line_ends_and_odd_sizes_are_kept() {
        let text = "theme = \"dark\"\r\n";
        let old = parse(text).0;
        let new = Config { theme: ThemeName::Light, font_size: 13.3, ..old.clone() };
        assert_eq!(edit(text, &old, &new), "theme = \"light\"\r\nfont_size = 13.3\r\n");
    }

    #[test]
    fn a_misspelt_key_does_not_shrink_limits_for_all_tabs() {
        // FR-CFG-3, review round 2: "not set" by a typo must not cut the history of open tabs.
        let previous = Config { warm_total_bytes: 1024 << 20, cold_total_bytes: 50 << 30, ..Config::default() };
        for text in
            ["[history]\nwarm_totl_mb = 1024\n", "[histroy]\nwarm_total_mb = 1024\n", "[history]\nwarm_total_mb 1024\n"]
        {
            let (c, w) = parse_over(text, &previous);
            assert!(!w.is_empty(), "{text}");
            assert_eq!(c.warm_total_bytes, 1024 << 20, "{text}");
            assert_eq!(c.cold_total_bytes, 50 << 30, "{text}");
        }
        // Without a mistake a smaller limit is a choice and applies.
        assert_eq!(parse_over("[history]\nwarm_total_mb = 32\n", &previous).0.warm_total_bytes, 32 << 20);
    }

    #[test]
    fn a_typed_number_with_a_comma() {
        // FR-CFG-6: "1,5" is one and a half; "10,240" could be ten thousand and is not taken.
        assert_eq!(number_text(" 1,5 ").as_deref(), Some("1.5"));
        assert_eq!(number_text("0,125").as_deref(), Some("0.125"));
        assert_eq!(number_text("10,240"), None);
        assert_eq!(number_text("1,000"), None);
        assert_eq!(number_text("2048").as_deref(), Some("2048"));
    }

    #[test]
    fn the_system_theme_follows_the_appearance() {
        // FR-CFG-4.
        let (c, w) = parse("theme = \"system\"\n");
        assert!(w.is_empty());
        assert_eq!(c.theme, ThemeName::System);
        assert_eq!(c.resolved(true).theme, ThemeName::Dark);
        assert_eq!(c.resolved(false).terminal_colors()[1], [0xfa; 3]);
        assert_eq!(c.resolved(true).terminal_colors()[1], [0x1e; 3]);
        // Dark and light stay what they are whatever the system shows.
        assert_eq!(parse("theme = \"light\"").0.resolved(true).theme, ThemeName::Light);
        let text = edit("", &Config::default(), &c);
        assert_eq!(text, "theme = \"system\"\n");
    }

    #[test]
    fn shortcuts_of_the_keys_section() {
        // FR-CFG-5.
        let (c, w) = parse(
            r#"
            [keys]
            "cmd+shift+t" = "new_window"
            "ctrl+alt+return" = "text:\e[13;7u"
            "cmd+k" = "none"
            "Option+F5" = "tab_9"
            "cmd++" = "bigger"
            "cmd+=" = "none"
            "cmd+shift+t" = "new_tab"
            "hyper+x" = "new_tab"
            "cmd+x" = "fly"
            "#,
        );
        assert_eq!(w.len(), 2, "{w:?}");
        let sc = |s: &str| Shortcut::parse(s).unwrap();
        // A later line wins over an earlier one for the same shortcut.
        assert_eq!(c.key_action(&sc("shift+cmd+t")), Some(&KeyAction::NewTab));
        assert_eq!(c.key_action(&sc("ctrl+opt+enter")), Some(&KeyAction::Text("\x1b[13;7u".into())));
        assert_eq!(c.key_action(&sc("cmd+k")), Some(&KeyAction::Nothing));
        assert_eq!(c.key_action(&sc("alt+f5")), Some(&KeyAction::Tab(9)));
        assert_eq!(c.key_action(&sc("cmd++")), Some(&KeyAction::Bigger));
        // "+" is Shift and "=" on the keyboard: both spellings are one shortcut.
        assert_eq!(sc("cmd++"), sc("cmd+shift+="));
        assert_eq!(sc("cmd+}"), sc("cmd+shift+]"));
        assert_eq!(c.key_action(&sc("cmd+j")), None);
        // A quoted key may hold "=".
        assert_eq!(c.key_action(&sc("cmd+=")), Some(&KeyAction::Nothing));
        assert!(Shortcut::parse("cmd+f13").is_none());
        assert!(Shortcut::parse("cmd+shift").is_none());
        // The settings window does not touch [keys].
        let text = "[keys]\n\"cmd+k\" = \"none\"\n";
        let old = parse(text).0;
        let new = Config { theme: ThemeName::Light, ..old.clone() };
        assert_eq!(edit(text, &old, &new), "theme = \"light\"\n\n[keys]\n\"cmd+k\" = \"none\"\n");
    }

    #[test]
    fn shift_types_the_upper_symbol_of_the_key() {
        assert_eq!(with_shift("]"), "}");
        assert_eq!(with_shift("="), "+");
        assert_eq!(with_shift("1"), "!");
        assert_eq!(with_shift("d"), "D");
        assert_eq!(with_shift("enter"), "enter", "a named key stays as it is");
        assert_eq!(with_shift("ü"), "Ü");
    }

    #[test]
    fn a_theme_is_named_by_its_id() {
        // FR-CFG-2: the gallery by id; a name no theme has is a warning, not a theme.
        let (c, w) = parse("theme = \"classic\"\n");
        assert!(w.is_empty(), "{w:?}");
        assert_eq!(c.theme, ThemeName::Named("classic".into()));
        assert_eq!(c.theme_colors().palette[4], [0, 0, 0xee]);
        assert_eq!(c.terminal_colors(), [[0xe5; 3], [0; 3], [0xe5; 3]]);
        let (c, w) = parse("theme = \"no such theme\"\n");
        assert_eq!(w.len(), 1);
        assert!(w[0].contains("no theme \"no such theme\""), "{w:?}");
        assert_eq!(c.theme, ThemeName::Named("no such theme".into()), "the name stays");
        assert_eq!(c.theme_colors().background, [0x1e; 3], "and draws as Ferma Dark");
        let written: Vec<_> =
            entries(&parse("theme = \"nord\"\n").0).into_iter().filter(|(k, _)| k == "theme").collect();
        assert_eq!(written, [("theme".to_string(), Some("\"nord\"".to_string()))]);
    }

    #[test]
    fn system_takes_the_dark_and_the_light_theme() {
        // FR-CFG-4 with the gallery: dark_theme and light_theme, Ferma's own by default.
        let (c, w) = parse("theme = \"system\"\ndark_theme = \"dracula\"\nlight_theme = \"gruvbox-light\"\n");
        assert!(w.is_empty(), "{w:?}");
        assert_eq!(c.resolved(true).theme_colors().background, [0x28, 0x2a, 0x36]);
        assert_eq!(c.resolved(false).theme_colors().background, [0xfb, 0xf1, 0xc7]);
        let plain = parse("theme = \"system\"\n").0;
        assert_eq!(plain.resolved(true).theme, ThemeName::Dark);
        assert_eq!(plain.resolved(false).theme, ThemeName::Light);
        let (_, w) = parse("dark_theme = \"system\"\nlight_theme = \"nope\"\n");
        assert_eq!(w.len(), 2, "system is not a theme of its own: {w:?}");
    }

    #[test]
    fn colours_set_in_the_file_go_over_any_theme() {
        let (c, _) = parse("theme = \"nord\"\n[colors]\ncolor4 = \"#123456\"\nbackground = \"#000000\"\n");
        let t = c.theme_colors();
        assert_eq!((t.palette[4], t.background), ([0x12, 0x34, 0x56], [0, 0, 0]));
        assert_eq!(t.palette[1], [0xbf, 0x61, 0x6a], "the rest is Nord's");
    }

    #[test]
    fn a_missing_theme_stays_named_over_a_reload() {
        // Review, round 4: the name of a theme whose file went turned into "dark" on the next
        // reload, and then choosing Ferma Dark wrote nothing.
        let (first, _) = parse("theme = \"Gone\"\nfont_size = 13\n");
        let (again, w) = parse_over("theme = \"Gone\"\nfont_size = 15\n", &first);
        assert_eq!(again.theme, ThemeName::Named("Gone".into()));
        assert_eq!(w.len(), 1, "{w:?}");
        let chosen = Config { theme: ThemeName::Dark, ..again.clone() };
        assert_ne!(chosen, again, "choosing Ferma Dark is a change to write");
    }

    #[test]
    fn a_missing_theme_does_not_hold_the_history_limits() {
        // Review, round 5: its warning kept larger history limits than the file sets, as a
        // misspelt key does.
        let text = "dark_theme = \"Gone\"\n[history]\nwarm_total_mb = 16\ncold_total_mb = 100\n";
        let (c, w) = parse(text);
        assert_eq!(w.len(), 1, "{w:?}");
        assert_eq!((c.warm_total_bytes, c.cold_total_bytes), (16 << 20, 100 << 20));
        let lower = text.replace("16", "8");
        let (again, _) = parse_over(&lower, &c);
        assert_eq!(again.warm_total_bytes, 8 << 20, "a smaller limit applies on reload too");
    }

    #[test]
    fn a_typo_in_a_shortcut_keeps_the_one_in_force() {
        // FR-CFG-1, review: `"cmd+w" = "nonee"` on a reload took the binding away, and Cmd+W
        // closed the tab again.
        let (before, _) = parse("[keys]\n\"cmd+w\" = \"none\"\n\"cmd+j\" = \"copy\"\n");
        let (after, warnings) = parse_over("[keys]\n\"cmd+w\" = \"nonee\"\n", &before);
        assert_eq!(after.keys, before.keys[..1], "the other one was taken out of the file");
        assert!(warnings.iter().any(|w| w.contains("cmd+w")), "{warnings:?}");
    }

    #[test]
    fn the_quick_terminal_section() {
        // FR-WIN-11: off until the user turns it on; the values of the section.
        let (c, w) = parse("");
        assert_eq!((c.quick, w.len()), (QuickTerminal::default(), 0));
        let d = QuickTerminal::default();
        assert_eq!(
            (d.enabled, d.shortcut.id().as_str(), d.edge, d.length, d.depth),
            (false, "alt+below_esc", Edge::Top, 80, 45)
        );
        assert_eq!((d.screen, d.keep_open), (OnScreen::Pointer, false));
        let text = "[quick_terminal]\nenabled = true\nshortcut = \"cmd+Below_Esc\"\nedge = \"right\"\nlength = 20\n\
                    depth = 100\nscreen = \"keyboard\"\nkeep_open = true\n";
        let (c, w) = parse(text);
        assert!(w.is_empty(), "{w:?}");
        let q = c.quick;
        assert_eq!(
            (q.enabled, q.shortcut.id().as_str(), q.edge, q.length, q.depth),
            (true, "cmd+below_esc", Edge::Right, 20, 100)
        );
        assert_eq!((q.screen, q.keep_open), (OnScreen::Keyboard, true));
        for wrong in ["length = 19", "depth = 101", "edge = \"middle\"", "screen = \"main\"", "enabled = 1"] {
            let (c, w) = parse(&format!("[quick_terminal]\n{wrong}\n"));
            assert_eq!((c.quick, w.len()), (QuickTerminal::default(), 1), "{wrong}");
        }
    }

    #[test]
    fn a_shortcut_of_every_app_has_a_modifier_or_is_a_function_key() {
        // FR-WIN-11: a plain key is not taken from all the other programs.
        for (text, id) in [
            ("alt+below_esc", "alt+below_esc"),
            ("shift+cmd+BELOW_ESC", "shift+cmd+below_esc"),
            ("opt+space", "alt+space"),
            ("cmd+ctrl+t", "ctrl+cmd+t"),
            ("f12", "f12"),
            ("shift+f1", "shift+f1"),
        ] {
            assert_eq!(Shortcut::parse_global(text).map(|s| s.id()).as_deref(), Some(id), "{text}");
        }
        for text in ["below_esc", "shift+below_esc", "t", "shift+t", "f", "escape", "f13", "alt+", "", "hyper+t"] {
            assert_eq!(Shortcut::parse_global(text), None, "{text}");
        }
        assert_eq!(Shortcut::parse("alt+below_esc"), None, "[keys] are of the window in front");
    }

    #[test]
    fn a_typo_does_not_turn_the_quick_terminal_off() {
        // FR-WIN-11, AT-13 12: off moves its tabs to an ordinary window. What the file says holds
        // whatever else is wrong in it; what it does not say for sure stays as it was.
        let on = Config { quick: QuickTerminal { enabled: true, ..Default::default() }, ..Config::default() };
        let off = Config::default();
        let after = |text: &str, before: &Config| parse_over(text, before).0.quick.enabled;
        for text in [
            "[quick_terminal]\nenabled = ture\n",
            "[quick_terminal]\nenabled = \"yes\"\n",
            "[quick_terminal]\nenabeld = true\n",
            "[quick_termnal]\nenabled = true\n",
            "[quick_terminal]\nenabled true\n",
            "nosuch = 1\n",
        ] {
            assert!(after(text, &on), "stays on: {text}");
            assert!(!after(text, &off), "nor is it turned on: {text}");
        }
        // Another mistake in the file is not in the way of the checkbox.
        for (word, value) in [("true", true), ("false", false)] {
            let text = format!("nosuch = 1\n[quick_terminal]\nenabled = {word}\nedge = \"up\"\n");
            for before in [&on, &off] {
                assert_eq!(after(&text, before), value, "{text}");
            }
        }
        // Not in a file with nothing wrong: the default.
        assert!(!after("font_size = 14\n", &on));
        // A theme whose file is gone is no misspelt key.
        assert!(!after("theme = \"Gone\"\n", &on));
    }

    #[test]
    fn a_quoted_key_is_found_when_a_setting_is_written() {
        // Review: it was read, and the settings window did not know its line: a second one was
        // added, and a colour could not be taken out.
        let text = "\"font_size\" = 14 # mine\n[colors]\n\"background\" = \"#000000\"\n[keys]\n\"cmd+=\" = \"copy\"\n";
        let (old, _) = parse(text);
        let mut new = old.clone();
        new.font_size = 15.0;
        new.colors.background = None;
        let out = edit(text, &old, &new);
        assert_eq!(parse(&out).0, new, "{out}");
        assert_eq!((out.matches("font_size").count(), out.contains("# mine")), (1, true), "{out}");
    }
}
