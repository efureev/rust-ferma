//! Settings (FR-CFG-1, FR-CFG-2). The file is a small subset of TOML: sections,
//! `key = value` with strings, numbers, booleans and arrays of strings. Without
//! the file defaults apply; a wrong key or value keeps the default and yields a
//! warning that the window shows.

use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OptionAsMeta {
    Left,
    Right,
    Both,
    None,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeName {
    Dark,
    Light,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Colors {
    pub foreground: Option<[u8; 3]>,
    pub background: Option<[u8; 3]>,
    pub cursor: Option<[u8; 3]>,
    pub selection: Option<[u8; 3]>,
    pub palette: [Option<[u8; 3]>; 16],
}

#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    pub font: String,
    pub font_size: f32,
    pub theme: ThemeName,
    pub colors: Colors,
    pub option_as_meta: OptionAsMeta,
    /// Default command of new tabs; empty means the login shell (FR-SES-2).
    pub command: Vec<String>,
    pub cursor_blink: bool,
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
    /// FR-AG-5: at most one notification per session in this many seconds.
    pub notify_interval: f64,
}

impl Config {
    /// Text, background and cursor colours after the theme and the overrides. The
    /// window draws with them and fermad reports them to programs (OSC 10/11/12).
    pub fn terminal_colors(&self) -> [[u8; 3]; 3] {
        let base = match self.theme {
            ThemeName::Dark => [[0xd8; 3], [0x1e; 3], [0xd8; 3]],
            ThemeName::Light => [[0x38, 0x3a, 0x42], [0xfa; 3], [0x38, 0x3a, 0x42]],
        };
        [
            self.colors.foreground.unwrap_or(base[0]),
            self.colors.background.unwrap_or(base[1]),
            self.colors.cursor.unwrap_or(base[2]),
        ]
    }
}

impl Default for Config {
    fn default() -> Self {
        Config {
            font: "Menlo".into(),
            font_size: 13.0,
            theme: ThemeName::Dark,
            colors: Colors { foreground: None, background: None, cursor: None, selection: None, palette: [None; 16] },
            option_as_meta: OptionAsMeta::Left,
            command: Vec::new(),
            cursor_blink: false,
            history_rows: 2000,
            warm_bytes: 8 << 20,
            warm_total_bytes: 64 << 20,
            cold_bytes: 1 << 30,
            cold_total_bytes: 10 << 30,
            history_disk: true,
            kill_grace: 3.0,
            idle_after: 5.0,
            notifications: true,
            notify_interval: 30.0,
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
    match std::fs::read_to_string(path()) {
        Ok(text) => parse(&text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (Config::default(), Vec::new()),
        Err(e) => (Config::default(), vec![format!("{}: {e}", path().display())]),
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
    let mut c = Config::default();
    let mut warnings = Vec::new();
    let mut section = String::new();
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
        let Some((key, value)) = line.split_once('=') else {
            warnings.push(format!("line {at}: expected key = value"));
            continue;
        };
        let key = key.trim();
        let full = if section.is_empty() { key.to_string() } else { format!("{section}.{key}") };
        let Some(v) = parse_value(value) else {
            warnings.push(format!("line {at}: cannot read the value of {full}"));
            continue;
        };
        if !apply(&mut c, &full, v) {
            warnings.push(format!("line {at}: unknown key or wrong value: {full}"));
        }
    }
    (c, warnings)
}

fn apply(c: &mut Config, key: &str, v: Value) -> bool {
    use Value::*;
    match (key, v) {
        ("font", Str(s)) if !s.is_empty() => c.font = s,
        ("font_size", Num(n)) if (6.0..=72.0).contains(&n) => c.font_size = n as f32,
        ("theme", Str(s)) => {
            c.theme = match s.as_str() {
                "dark" => ThemeName::Dark,
                "light" => ThemeName::Light,
                _ => return false,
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
        ("cursor_blink", Bool(b)) => c.cursor_blink = b,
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
        ("notifications.min_interval", Num(n)) if (0.0..=3600.0).contains(&n) => c.notify_interval = n,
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
        assert_eq!(c, Config::default());
        assert_eq!(w.len(), 3);
    }
}
