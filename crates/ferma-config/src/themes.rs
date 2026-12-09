//! Colour themes (FR-CFG-2): the built-in gallery, and themes from files in the `themes`
//! folder next to the settings file — `.itermcolors` of iTerm2 and `.toml` of Alacritty,
//! read as they are. Both the window and fermad take their colours from here.

use std::path::{Path, PathBuf};

/// The colours of a theme: text, background, cursor, selection and the 16 colours of
/// the palette that programs ask for by number.
/// ADR-0019: the colours of the window's messages in a theme: the card, its title and text,
/// and one a kind of message, in the order of `ferma_app::draw::Kind` (error, warning,
/// security, offer, progress, done, info).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NoticeColors {
    pub card: [u8; 3],
    pub title: [u8; 3],
    pub text: [u8; 3],
    pub kinds: [[u8; 3]; 7],
}

#[derive(Clone, Debug, PartialEq)]
pub struct ThemeColors {
    /// What the settings window shows.
    pub name: String,
    pub dark: bool,
    pub foreground: [u8; 3],
    pub background: [u8; 3],
    pub cursor: [u8; 3],
    pub selection: [u8; 3],
    pub palette: [[u8; 3]; 16],
    /// Chosen for a theme of Ferma; None: made from the palette (`notice_colors`).
    pub notice: Option<NoticeColors>,
}

struct Builtin {
    id: &'static str,
    name: &'static str,
    dark: bool,
    fg: u32,
    bg: u32,
    cursor: u32,
    selection: u32,
    palette: [u32; 16],
    /// ADR-0019: the colours of messages, chosen for this theme (`NoticeColors`, in its order).
    notice: [u32; 10],
}

/// The gallery, in the order the settings window lists it. Text on the background keeps
/// WCAG AA contrast (4.5:1, checked by a test); Solarized Light takes base01 for text,
/// as base00 falls short of it.
const BUILTIN: &[Builtin] = &[
    Builtin {
        id: "dark",
        name: "Ferma Dark",
        dark: true,
        fg: 0xd8d8d8,
        bg: 0x1e1e1e,
        cursor: 0xd8d8d8,
        selection: 0x3e516e,
        palette: [
            0x1e1e1e, 0xe06c75, 0x98c379, 0xe5c07b, 0x61afef, 0xc678dd, 0x56b6c2, 0xd8d8d8, 0x5c6370, 0xf08a92,
            0xb5e090, 0xf5d495, 0x86c4f7, 0xd99cea, 0x7cd0db, 0xffffff,
        ],
        notice: [0x313131, 0xd8d8d8, 0xa6a6a6, 0xf08a92, 0xf8b364, 0xf5d495, 0x86c4f7, 0x86c4f7, 0xb5e090, 0x8d8d8d],
    },
    Builtin {
        id: "light",
        name: "Ferma Light",
        dark: false,
        fg: 0x383a42,
        bg: 0xfafafa,
        cursor: 0x383a42,
        selection: 0xc8d8f0,
        palette: [
            0x383a42, 0xca1243, 0x40a02b, 0xc18401, 0x4078f2, 0xa626a4, 0x0184bc, 0xa0a1a7, 0x696c77, 0xe45649,
            0x50a14f, 0xc18401, 0x526fff, 0xb83bc8, 0x0e97a5, 0xfafafa,
        ],
        notice: [0xfdfdfd, 0x383a42, 0x707177, 0xca1243, 0xd87711, 0xc18401, 0x4b80f3, 0x4b80f3, 0x40a02b, 0x919296],
    },
    // The palette of xterm: mc, dialog and other programs that paint backgrounds with the
    // basic colours look as they were made to.
    Builtin {
        id: "classic",
        name: "Classic",
        dark: true,
        fg: 0xe5e5e5,
        bg: 0x000000,
        cursor: 0xe5e5e5,
        selection: 0x4a4a4a,
        palette: [
            0x000000, 0xcd0000, 0x00cd00, 0xcdcd00, 0x0000ee, 0xcd00cd, 0x00cdcd, 0xe5e5e5, 0x7f7f7f, 0xff0000,
            0x00ff00, 0xffff00, 0x5c5cff, 0xff00ff, 0x00ffff, 0xffffff,
        ],
        notice: [0x171717, 0xe5e5e5, 0xa7a7a7, 0xe80000, 0xffac04, 0xffff00, 0x5c5cff, 0x5c5cff, 0x00ff00, 0x888888],
    },
    Builtin {
        id: "solarized-dark",
        name: "Solarized Dark",
        dark: true,
        fg: 0x839496,
        bg: 0x002b36,
        cursor: 0x93a1a1,
        selection: 0x073642,
        palette: [
            0x073642, 0xdc322f, 0x859900, 0xb58900, 0x268bd2, 0xd33682, 0x2aa198, 0xeee8d5, 0x002b36, 0xcb4b16,
            0x586e75, 0x657b83, 0x839496, 0x6c71c4, 0x93a1a1, 0xfdf6e3,
        ],
        notice: [0x0d3640, 0xb7c1c2, 0x8b9da1, 0xd46a3e, 0xd38508, 0xb58900, 0x268bd2, 0x268bd2, 0x859900, 0x768b90],
    },
    Builtin {
        id: "solarized-light",
        name: "Solarized Light",
        dark: false,
        fg: 0x586e75,
        bg: 0xfdf6e3,
        cursor: 0x586e75,
        selection: 0xeee8d5,
        palette: [
            0x073642, 0xdc322f, 0x859900, 0xb58900, 0x268bd2, 0xd33682, 0x2aa198, 0xeee8d5, 0x002b36, 0xcb4b16,
            0x586e75, 0x657b83, 0x839496, 0x6c71c4, 0x93a1a1, 0xfdf6e3,
        ],
        notice: [0xfefcf5, 0x46575c, 0x6a7476, 0xdc322f, 0xd07c0c, 0xb58900, 0x268bd2, 0x268bd2, 0x859900, 0x868f8f],
    },
    Builtin {
        id: "dracula",
        name: "Dracula",
        dark: true,
        fg: 0xf8f8f2,
        bg: 0x282a36,
        cursor: 0xf8f8f2,
        selection: 0x44475a,
        palette: [
            0x21222c, 0xff5555, 0x50fa7b, 0xf1fa8c, 0xbd93f9, 0xff79c6, 0x8be9fd, 0xf8f8f2, 0x6272a4, 0xff6e6e,
            0x69ff94, 0xffffa5, 0xd6acff, 0xff92df, 0xa4ffff, 0xffffff,
        ],
        notice: [0x3d3f49, 0xf8f8f2, 0xc0c0bf, 0xff6e6e, 0xffc164, 0xffffa5, 0xbd93f9, 0xbd93f9, 0x69ff94, 0xa4a5a6],
    },
    Builtin {
        id: "nord",
        name: "Nord",
        dark: true,
        fg: 0xd8dee9,
        bg: 0x2e3440,
        cursor: 0xd8dee9,
        selection: 0x434c5e,
        palette: [
            0x3b4252, 0xbf616a, 0xa3be8c, 0xebcb8b, 0x81a1c1, 0xb48ead, 0x88c0d0, 0xe5e9f0, 0x4c566a, 0xbf616a,
            0xa3be8c, 0xebcb8b, 0x81a1c1, 0xb48ead, 0x8fbcbb, 0xeceff4,
        ],
        notice: [0x3f4551, 0xd8dee9, 0xafb5bf, 0xcb7d85, 0xe9a757, 0xebcb8b, 0x81a1c1, 0x81a1c1, 0xa3be8c, 0x9399a5],
    },
    Builtin {
        id: "gruvbox-dark",
        name: "Gruvbox Dark",
        dark: true,
        fg: 0xebdbb2,
        bg: 0x282828,
        cursor: 0xebdbb2,
        selection: 0x504945,
        palette: [
            0x282828, 0xcc241d, 0x98971a, 0xd79921, 0x458588, 0xb16286, 0x689d6a, 0xa89984, 0x928374, 0xfb4934,
            0xb8bb26, 0xfabd2f, 0x83a598, 0xd3869b, 0x8ec07c, 0xebdbb2,
        ],
        notice: [0x3c3a36, 0xebdbb2, 0xb6ab8d, 0xfb4934, 0xfc9c23, 0xfabd2f, 0x569093, 0x569093, 0xb8bb26, 0x9c937a],
    },
    Builtin {
        id: "gruvbox-light",
        name: "Gruvbox Light",
        dark: false,
        fg: 0x3c3836,
        bg: 0xfbf1c7,
        cursor: 0x3c3836,
        selection: 0xd5c4a1,
        palette: [
            0xfbf1c7, 0xcc241d, 0x98971a, 0xd79921, 0x458588, 0xb16286, 0x689d6a, 0x7c6f64, 0x928374, 0x9d0006,
            0x79740e, 0xb57614, 0x076678, 0x8f3f71, 0x427b58, 0x3c3836,
        ],
        notice: [0xfefaeb, 0x3c3836, 0x736f69, 0xcc241d, 0xce7816, 0xb7821c, 0x417d80, 0x417d80, 0x939219, 0x938f88],
    },
    Builtin {
        id: "tokyo-night",
        name: "Tokyo Night",
        dark: true,
        fg: 0xc0caf5,
        bg: 0x1a1b26,
        cursor: 0xc0caf5,
        selection: 0x283457,
        palette: [
            0x15161e, 0xf7768e, 0x9ece6a, 0xe0af68, 0x7aa2f7, 0xbb9af7, 0x7dcfff, 0xa9b1d6, 0x414868, 0xf7768e,
            0x9ece6a, 0xe0af68, 0x7aa2f7, 0xbb9af7, 0x7dcfff, 0xc0caf5,
        ],
        notice: [0x2b2d3b, 0xc0caf5, 0x939bbd, 0xf7768e, 0xe0af68, 0xecc53e, 0x7aa2f7, 0x7aa2f7, 0x9ece6a, 0x8187a4],
    },
    Builtin {
        id: "catppuccin-mocha",
        name: "Catppuccin Mocha",
        dark: true,
        fg: 0xcdd6f4,
        bg: 0x1e1e2e,
        cursor: 0xf5e0dc,
        selection: 0x585b70,
        palette: [
            0x45475a, 0xf38ba8, 0xa6e3a1, 0xf9e2af, 0x89b4fa, 0xf5c2e7, 0x94e2d5, 0xbac2de, 0x585b70, 0xf38ba8,
            0xa6e3a1, 0xf9e2af, 0x89b4fa, 0xf5c2e7, 0x94e2d5, 0xa6adc8,
        ],
        notice: [0x303042, 0xcdd6f4, 0x9ea4bf, 0xf38ba8, 0xfaba74, 0xf9e2af, 0x89b4fa, 0x89b4fa, 0xa6e3a1, 0x868ba4],
    },
    Builtin {
        id: "catppuccin-latte",
        name: "Catppuccin Latte",
        dark: false,
        fg: 0x4c4f69,
        bg: 0xeff1f5,
        cursor: 0xdc8a78,
        selection: 0xacb0be,
        palette: [
            0x5c5f77, 0xd20f39, 0x40a02b, 0xdf8e1d, 0x1e66f5, 0xea76cb, 0x179299, 0xacb0be, 0x6c6f85, 0xd20f39,
            0x40a02b, 0xdf8e1d, 0x1e66f5, 0xea76cb, 0x179299, 0xbcc0cc,
        ],
        notice: [0xf9fafc, 0x4c4f69, 0x6d6f7f, 0xd20f39, 0xc47d1a, 0xb3870d, 0x1e66f5, 0x1e66f5, 0x40a02b, 0x8c8e9c],
    },
];

fn rgb(v: u32) -> [u8; 3] {
    [(v >> 16) as u8, (v >> 8) as u8, v as u8]
}

impl Builtin {
    fn colors(&self) -> ThemeColors {
        ThemeColors {
            name: self.name.to_string(),
            dark: self.dark,
            foreground: rgb(self.fg),
            background: rgb(self.bg),
            cursor: rgb(self.cursor),
            selection: rgb(self.selection),
            palette: self.palette.map(rgb),
            notice: Some(NoticeColors {
                card: rgb(self.notice[0]),
                title: rgb(self.notice[1]),
                text: rgb(self.notice[2]),
                kinds: [3, 4, 5, 6, 7, 8, 9].map(|i| rgb(self.notice[i])),
            }),
        }
    }
}

/// A theme in the list of the settings window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThemeEntry {
    /// What `theme =` in the settings file names.
    pub id: String,
    pub name: String,
}

/// The `themes` folder next to the settings file.
pub fn themes_dir() -> PathBuf {
    crate::path().parent().map_or_else(|| PathBuf::from("themes"), |p| p.join("themes"))
}

fn theme_files(dir: &Path) -> Vec<PathBuf> {
    let Ok(dir) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut out: Vec<PathBuf> = dir
        .flatten()
        .map(|e| e.path())
        .filter(|p| matches!(p.extension().and_then(|e| e.to_str()), Some("itermcolors" | "toml")))
        .collect();
    out.sort();
    out
}

fn file_id(p: &Path) -> String {
    p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

/// A name a file cannot take: a built-in theme's id or name, "system" or "Match System"
/// (letter case aside). Such a file is neither listed nor found; its import gets " (imported)".
fn reserved(id: &str) -> bool {
    let id = id.to_lowercase();
    id == "system" || id == "match system" || BUILTIN.iter().any(|b| b.id == id || b.name.to_lowercase() == id)
}

/// Every theme: the gallery, then the files of the `themes` folder by name. A file with a
/// reserved name ([`reserved`]) is not listed: the built-in one keeps the name. Of two files
/// with one name the first in order counts (an import leaves one); a file that does not read as
/// a theme is left out.
pub fn list() -> Vec<ThemeEntry> {
    list_in(&themes_dir())
}

fn list_in(dir: &Path) -> Vec<ThemeEntry> {
    let mut out: Vec<ThemeEntry> =
        BUILTIN.iter().map(|b| ThemeEntry { id: b.id.into(), name: b.name.into() }).collect();
    for p in theme_files(dir) {
        let id = file_id(&p);
        // A file that does not read as a theme is not offered: choosing it would do nothing.
        if !reserved(&id) && !out.iter().any(|e| e.id == id) && load_file(&p).is_ok() {
            out.push(ThemeEntry { name: id.clone(), id });
        }
    }
    out
}

/// The colours of theme `id`: built-in, or a file of the `themes` folder.
pub fn find(id: &str) -> Result<ThemeColors, String> {
    find_in(&themes_dir(), id)
}

fn find_in(dir: &Path, id: &str) -> Result<ThemeColors, String> {
    if let Some(b) = BUILTIN.iter().find(|b| b.id == id) {
        return Ok(b.colors());
    }
    if reserved(id) {
        return Err(format!("no theme {id}"));
    }
    match theme_files(dir).into_iter().find(|p| file_id(p) == id) {
        Some(p) => load_file(&p),
        None => Err(format!("no theme {id}")),
    }
}

/// The built-in theme `id`; Ferma Dark for anything else.
pub fn builtin(id: &str) -> ThemeColors {
    BUILTIN.iter().find(|b| b.id == id).unwrap_or(&BUILTIN[0]).colors()
}

/// Reads a theme file: `.itermcolors` (iTerm2) or `.toml` (Alacritty).
pub fn load_file(p: &Path) -> Result<ThemeColors, String> {
    let text = std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))?;
    let name = file_id(p);
    let theme = match p.extension().and_then(|e| e.to_str()) {
        Some("itermcolors") => parse_itermcolors(&text, &name),
        Some("toml") => parse_alacritty(&text, &name),
        _ => Err("not an .itermcolors or .toml file".to_string()),
    };
    theme.map_err(|e| format!("{}: {e}", p.display()))
}

/// Copies a theme file into the `themes` folder once it reads as a theme, and gives the
/// name it goes by. A reserved name gets " (imported)"; a file of that name in the other
/// format goes, so the new one is the one in force; a file already in the folder stays as it is.
pub fn import(p: &Path) -> Result<String, String> {
    import_into(&themes_dir(), p)
}

fn import_into(dir: &Path, p: &Path) -> Result<String, String> {
    load_file(p)?;
    let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("toml");
    let mut id = file_id(p);
    if reserved(&id) {
        id.push_str(" (imported)");
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let to = dir.join(format!("{id}.{ext}"));
    // Copying a file onto itself empties it on macOS.
    let same = |a: &Path, b: &Path| matches!((a.canonicalize(), b.canonicalize()), (Ok(x), Ok(y)) if x == y);
    // A theme of that name in another format or another letter case goes: the file system of
    // a Mac does not tell "Night Owl" from "night owl", and the new file must be the one in force
    // under the name the settings get.
    for old in theme_files(dir) {
        if file_id(&old).to_lowercase() == id.to_lowercase() && !same(p, &old) {
            let _ = std::fs::remove_file(&old);
        }
    }
    // The file system finds a name in another letter case or Unicode form too (APFS): the
    // other format goes by what it resolves to.
    for other in ["itermcolors", "toml"] {
        let old = dir.join(format!("{id}.{other}"));
        if other != ext && old.exists() && !same(p, &old) {
            let _ = std::fs::remove_file(&old);
        }
    }
    if !same(p, &to) {
        std::fs::copy(p, &to).map_err(|e| format!("{}: {e}", to.display()))?;
    }
    // The name the file has on disk: a copy onto a file APFS takes for the same keeps that
    // file's name ("night owl" for "Night Owl", é in another Unicode form).
    let on_disk = std::fs::read_dir(dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .flatten()
        .map(|e| e.path())
        .find(|e| same(e, &to))
        .map_or(id, |e| file_id(&e));
    Ok(on_disk)
}

/// What the `themes` folder holds, to tell a change: every theme file with its time and size.
/// The window looks at it when Ferma comes to the front, as at the settings file.
pub fn folder_stamp() -> Vec<(PathBuf, std::time::SystemTime, u64)> {
    theme_files(&themes_dir())
        .into_iter()
        .filter_map(|p| {
            let m = std::fs::metadata(&p).ok()?;
            Some((p, m.modified().ok()?, m.len()))
        })
        .collect()
}

/// Whether two theme names lead to one file in the `themes` folder: the file system of a Mac
/// takes "Café" in either Unicode form, and letter case aside, for one name.
pub fn same_file_name(a: &str, b: &str) -> bool {
    same_file_name_in(&themes_dir(), a, b)
}

fn same_file_name_in(dir: &Path, a: &str, b: &str) -> bool {
    ["itermcolors", "toml"].iter().any(|ext| {
        let (x, y) = (dir.join(format!("{a}.{ext}")), dir.join(format!("{b}.{ext}")));
        matches!((x.canonicalize(), y.canonicalize()), (Ok(x), Ok(y)) if x == y)
    })
}

/// The contrast of two colours as WCAG 2 defines it: 1 to 21.
pub fn contrast(a: [u8; 3], b: [u8; 3]) -> f64 {
    let lum = |c: [u8; 3]| {
        let ch = |v: u8| {
            let s = v as f64 / 255.0;
            if s <= 0.03928 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * ch(c[0]) + 0.7152 * ch(c[1]) + 0.0722 * ch(c[2])
    };
    let (x, y) = (lum(a), lum(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

fn is_dark(bg: [u8; 3]) -> bool {
    contrast(bg, [0, 0, 0]) < contrast(bg, [255, 255, 255])
}

fn mix(a: [u8; 3], b: [u8; 3], t: f64) -> [u8; 3] {
    let m = |x: u8, y: u8| (x as f64 * t + y as f64 * (1.0 - t)).round() as u8;
    [m(a[0], b[0]), m(a[1], b[1]), m(a[2], b[2])]
}

/// What a theme file must and may give; the rest follows from it.
struct Parts {
    foreground: Option<[u8; 3]>,
    background: Option<[u8; 3]>,
    cursor: Option<[u8; 3]>,
    selection: Option<[u8; 3]>,
    palette: [Option<[u8; 3]>; 16],
}

impl Parts {
    fn new() -> Parts {
        Parts { foreground: None, background: None, cursor: None, selection: None, palette: [None; 16] }
    }

    fn finish(self, name: &str) -> Result<ThemeColors, String> {
        let foreground = self.foreground.ok_or("no foreground colour")?;
        let background = self.background.ok_or("no background colour")?;
        let mut palette = [[0u8; 3]; 16];
        for i in 0..16 {
            palette[i] = match (self.palette[i], i) {
                (Some(c), _) => c,
                // Bright colours a file leaves out are the normal ones.
                (None, 8..) if self.palette[i - 8].is_some() => self.palette[i - 8].unwrap(),
                (None, _) => return Err(format!("no colour {i} of the palette")),
            };
        }
        Ok(ThemeColors {
            name: name.to_string(),
            dark: is_dark(background),
            foreground,
            background,
            cursor: self.cursor.unwrap_or(foreground),
            selection: self.selection.unwrap_or_else(|| mix(foreground, background, 0.3)),
            palette,
            notice: None,
        })
    }
}

/// ADR-0019: the colours of messages made from a theme's palette, as the themes of Ferma were
/// chosen: red, green, blue and yellow of the palette (the bright ones in a dark theme, when
/// they are colours), the yellow turned to orange for a warning; each moved in lightness until
/// it stands out from the card by 3:1, the text of a button on it by 4.5:1.
pub fn notice_colors(t: &ThemeColors) -> NoticeColors {
    let f = |c: [u8; 3]| c.map(f64::from);
    let back = |c: [f64; 3]| c.map(|v| v.round().clamp(0.0, 255.0) as u8);
    let mixf = |a: [f64; 3], b: [f64; 3], k: f64| [0, 1, 2].map(|i| a[i] * (1.0 - k) + b[i] * k);
    let lum = |c: [f64; 3]| {
        let ch = |v: f64| {
            let v = v / 255.0;
            if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * ch(c[0]) + 0.7152 * ch(c[1]) + 0.0722 * ch(c[2])
    };
    let contrast = |a: [f64; 3], b: [f64; 3]| {
        let (x, y) = (lum(a), lum(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    };
    let sat = |c: [f64; 3]| {
        let (mx, mn) = (c[0].max(c[1]).max(c[2]), c[0].min(c[1]).min(c[2]));
        if mx == 0.0 { 0.0 } else { (mx - mn) / mx }
    };
    let hue = |c: [f64; 3]| {
        let [r, g, b] = c.map(|v| v / 255.0);
        let (mx, mn) = (r.max(g).max(b), r.min(g).min(b));
        if mx == mn {
            return -1.0;
        }
        let h = if mx == r {
            ((g - b) / (mx - mn)).rem_euclid(6.0)
        } else if mx == g {
            (b - r) / (mx - mn) + 2.0
        } else {
            (r - g) / (mx - mn) + 4.0
        };
        h * 60.0
    };
    let (white, ink) = ([255.0; 3], [28.0, 28.0, 30.0]);
    let (fg, bg, p) = (f(t.foreground), f(t.background), t.palette.map(f));
    let card = if t.dark { mixf(bg, fg, 0.10) } else { mixf(bg, white, 0.65) };
    let fit = |c: [f64; 3], min: f64| {
        let to = if t.dark { white } else { [0.0; 3] };
        let (mut x, mut k) = (c, 0.0);
        while contrast(x, card) < min && k < 1.0 {
            k += 0.03;
            x = mixf(c, to, k);
        }
        x
    };
    let label = |c: [f64; 3]| contrast(white, c).max(contrast(ink, c));
    let button = |c: [f64; 3]| {
        // A little over each bound: the colour is rounded to bytes after.
        if label(c) >= 4.6 {
            return c;
        }
        for step in 1..=20 {
            for to in [[0.0; 3], white] {
                let x = mixf(c, to, f64::from(step) * 0.03);
                if label(x) >= 4.6 && contrast(x, card) >= 3.05 {
                    return x;
                }
            }
        }
        c
    };
    let pick = |n: usize, b: usize| if t.dark && sat(p[b]) >= 0.35 { p[b] } else { p[n] };
    let (yellow, red) = (pick(3, 11), pick(1, 9));
    let orange_already = (22.0..=36.0).contains(&hue(yellow));
    let warning = if orange_already { yellow } else { mixf(mixf(yellow, red, 0.3), [255.0, 159.0, 10.0], 0.35) };
    let security = if orange_already { mixf(yellow, [255.0, 230.0, 0.0], 0.4) } else { yellow };
    let kinds = [red, warning, security, pick(4, 12), pick(4, 12), pick(2, 10), mixf(fg, card, 0.45)];
    let title = fit(fg, 7.05);
    NoticeColors {
        card: back(card),
        title: back(title),
        text: back(fit(mixf(title, card, 0.3), 4.6)),
        kinds: kinds.map(|c| back(button(fit(c, 3.05)))),
    }
}

/// A Display P3 colour (components 0…1, the sRGB transfer curve) as sRGB bytes.
fn p3_to_srgb(c: [f64; 3]) -> [u8; 3] {
    let lin = |v: f64| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
    let gam = |v: f64| if v <= 0.0031308 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
    let [r, g, b] = c.map(lin);
    let out = [
        1.224_940_2 * r - 0.224_940_2 * g,
        -0.042_056_9 * r + 1.042_056_9 * g,
        -0.019_637_6 * r - 0.078_636_0 * g + 1.098_273_6 * b,
    ];
    out.map(|v| (gam(v.clamp(0.0, 1.0)) * 255.0).round() as u8)
}

/// An iTerm2 colour preset: a property list of colour dictionaries with components from 0
/// to 1 ("Ansi 0 Color" … "Ansi 15 Color", "Foreground Color", "Background Color",
/// "Cursor Color", "Selection Color"). Display P3 colours are converted to sRGB, the rest
/// taken as sRGB. A preset of iTerm2 3.5 with only "… Color (Dark)" and "(Light)" keys
/// gives its dark colours.
pub fn parse_itermcolors(text: &str, name: &str) -> Result<ThemeColors, String> {
    let mut plain = Parts::new();
    let mut dark = Parts::new();
    let mut rest = text;
    let mut found = false;
    while let Some(at) = rest.find("<key>") {
        rest = &rest[at + 5..];
        let Some(end) = rest.find("</key>") else { break };
        let key = rest[..end].trim().to_string();
        rest = &rest[end + 6..];
        // Only a key whose value is a dictionary is a colour.
        let after = rest.trim_start();
        if !after.starts_with("<dict>") {
            continue;
        }
        let Some(close) = after.find("</dict>") else { break };
        let body = &after[6..close];
        rest = &after[close + 7..];
        let component = |want: &str| -> Option<f64> {
            let at = body.find(&format!("<key>{want}</key>"))?;
            let v = &body[at + want.len() + 11..];
            let v = v.trim_start();
            let (open, close) = if v.starts_with("<real>") {
                ("<real>", "</real>")
            } else if v.starts_with("<integer>") {
                ("<integer>", "</integer>")
            } else {
                return None;
            };
            v[open.len()..v.find(close)?].trim().parse().ok()
        };
        let (Some(r), Some(g), Some(b)) =
            (component("Red Component"), component("Green Component"), component("Blue Component"))
        else {
            continue;
        };
        let space = body
            .find("<key>Color Space</key>")
            .and_then(|at| body[at..].find("<string>").map(|s| at + s + 8))
            .and_then(|s| body[s..].find("</string>").map(|e| body[s..s + e].trim().to_string()))
            .unwrap_or_default();
        let c = if space.eq_ignore_ascii_case("P3") {
            p3_to_srgb([r, g, b].map(|v| v.clamp(0.0, 1.0)))
        } else {
            [r, g, b].map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
        };
        found = true;
        let (parts, key) = match key.strip_suffix(" (Dark)") {
            Some(k) => (&mut dark, k.to_string()),
            None if key.ends_with(" (Light)") => continue,
            None => (&mut plain, key),
        };
        match key.as_str() {
            "Foreground Color" => parts.foreground = Some(c),
            "Background Color" => parts.background = Some(c),
            "Cursor Color" => parts.cursor = Some(c),
            "Selection Color" => parts.selection = Some(c),
            k => {
                if let Some(i) =
                    k.strip_prefix("Ansi ").and_then(|k| k.strip_suffix(" Color")).and_then(|n| n.parse::<usize>().ok())
                    && i < 16
                {
                    parts.palette[i] = Some(c);
                }
            }
        }
    }
    if !found {
        return Err("no colours: not an iTerm2 colour preset".to_string());
    }
    if plain.background.is_none() && dark.background.is_some() {
        return dark.finish(name);
    }
    plain.finish(name)
}

const ALACRITTY_NAMES: [&str; 8] = ["black", "red", "green", "yellow", "blue", "magenta", "cyan", "white"];

/// An Alacritty theme (TOML): [colors.primary] background and foreground, [colors.normal]
/// and [colors.bright] black … white, [colors.cursor] cursor, [colors.selection] background.
/// Colours are "#rrggbb" or "0xrrggbb"; other values (CellForeground) are left to Ferma.
pub fn parse_alacritty(text: &str, name: &str) -> Result<ThemeColors, String> {
    let mut parts = Parts::new();
    let mut section = String::new();
    for raw in text.lines() {
        let line = strip_comment(raw).trim();
        if let Some(s) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            section = s.trim().to_string();
            continue;
        }
        let Some((key, value)) = line.split_once('=') else { continue };
        let key = key.trim().trim_matches(|c| c == '"' || c == '\'');
        // [colors] with primary.background = … or primary = { background = …, … }
        let (sect, key) = match key.rsplit_once('.') {
            Some((s, k)) if section.is_empty() => (s.to_string(), k.to_string()),
            Some((s, k)) => (format!("{section}.{s}"), k.to_string()),
            None => (section.clone(), key.to_string()),
        };
        let value = value.trim();
        let pairs: Vec<(String, String, String)> = match value.strip_prefix('{').and_then(|v| v.strip_suffix('}')) {
            Some(inner) => inner
                .split(',')
                .filter_map(|kv| kv.split_once('='))
                .map(|(k, v)| {
                    let k = k.trim().trim_matches(|c| c == '"' || c == '\'');
                    (format!("{sect}.{key}"), k.to_string(), v.to_string())
                })
                .collect(),
            None => vec![(sect, key, value.to_string())],
        };
        for (sect, key, value) in pairs {
            alacritty_entry(&mut parts, &sect, &key, &value);
        }
    }
    if parts.background.is_none() && parts.palette.iter().all(Option::is_none) {
        return Err("no [colors] sections: not an Alacritty theme".to_string());
    }
    parts.finish(name)
}

fn alacritty_entry(parts: &mut Parts, section: &str, key: &str, value: &str) {
    {
        let Some(c) = alacritty_color(value) else { return };
        let at = |names: &[&str]| names.iter().position(|n| *n == key);
        match section {
            "colors.primary" if key == "background" => parts.background = Some(c),
            "colors.primary" if key == "foreground" => parts.foreground = Some(c),
            "colors.normal" => {
                if let Some(i) = at(&ALACRITTY_NAMES) {
                    parts.palette[i] = Some(c);
                }
            }
            "colors.bright" => {
                if let Some(i) = at(&ALACRITTY_NAMES) {
                    parts.palette[i + 8] = Some(c);
                }
            }
            "colors.cursor" if key == "cursor" => parts.cursor = Some(c),
            "colors.selection" if key == "background" => parts.selection = Some(c),
            _ => {}
        }
    }
}

fn strip_comment(line: &str) -> &str {
    let mut quote = None;
    for (i, ch) in line.char_indices() {
        match (quote, ch) {
            (None, '"' | '\'') => quote = Some(ch),
            (Some(q), c) if c == q => quote = None,
            (None, '#') => return &line[..i],
            _ => {}
        }
    }
    line
}

fn alacritty_color(value: &str) -> Option<[u8; 3]> {
    let v = value.trim().trim_matches(|c| c == '"' || c == '\'');
    let hex = v.strip_prefix('#').or_else(|| v.strip_prefix("0x")).or_else(|| v.strip_prefix("0X"))?;
    if hex.len() != 6 {
        return None;
    }
    let n = u32::from_str_radix(hex, 16).ok()?;
    Some(rgb(n))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// WCAG contrast of two colours.
    fn contrast(a: [u8; 3], b: [u8; 3]) -> f64 {
        let lum = |c: [u8; 3]| {
            let ch = |v: u8| {
                let v = f64::from(v) / 255.0;
                if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
            };
            0.2126 * ch(c[0]) + 0.7152 * ch(c[1]) + 0.0722 * ch(c[2])
        };
        let (x, y) = (lum(a), lum(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    #[test]
    fn the_colours_of_messages_read_in_every_theme() {
        // ADR-0019: in each theme of Ferma, chosen and made from its palette alike: a status
        // stands out from the card by 3:1, the text on its button by 4.5:1, the text of a
        // message by 4.5:1, its title by 7:1.
        for b in BUILTIN {
            let t = b.colors();
            for (what, n) in [("chosen", t.notice.unwrap()), ("made", notice_colors(&t))] {
                assert!(contrast(n.title, n.card) >= 7.0, "{} {what}: title", b.id);
                assert!(contrast(n.text, n.card) >= 4.5, "{} {what}: text", b.id);
                for (i, k) in n.kinds.iter().enumerate() {
                    assert!(contrast(*k, n.card) >= 3.0, "{} {what}: kind {i}", b.id);
                    let label = contrast([255; 3], *k).max(contrast([28, 28, 30], *k));
                    assert!(label >= 4.5, "{} {what}: the button of kind {i}", b.id);
                }
            }
        }
    }

    #[test]
    fn every_built_in_theme_keeps_text_readable() {
        // Roadmap, section 4: the contrast of text is at least WCAG AA (4.5:1).
        for b in BUILTIN {
            let c = b.colors();
            let ratio = contrast(c.foreground, c.background);
            assert!(ratio >= 4.5, "{}: text on the background {ratio:.2}", b.name);
            assert_eq!(c.dark, is_dark(c.background), "{} says dark = {}", b.name, b.dark);
        }
        let ids: Vec<&str> = BUILTIN.iter().map(|b| b.id).collect();
        let mut once = ids.clone();
        once.sort();
        once.dedup();
        assert_eq!(once.len(), ids.len(), "{ids:?}");
    }

    #[test]
    fn classic_paints_the_basic_colours_of_xterm() {
        // mc paints its panels with colour 4 under colour 7: dark blue and light grey.
        let c = find("classic").unwrap();
        assert_eq!(c.palette[4], [0x00, 0x00, 0xee]);
        assert_eq!(c.palette[7], [0xe5, 0xe5, 0xe5]);
        assert!(contrast(c.palette[7], c.palette[4]) >= 4.5, "white on blue reads");
    }

    const ITERM: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0">
<dict>
	<key>Ansi 0 Color</key>
	<dict>
		<key>Alpha Component</key>
		<real>1</real>
		<key>Blue Component</key>
		<real>0.0</real>
		<key>Color Space</key>
		<string>sRGB</string>
		<key>Green Component</key>
		<real>0.0</real>
		<key>Red Component</key>
		<real>0.0</real>
	</dict>
	<key>Ansi 4 Color</key>
	<dict>
		<key>Blue Component</key>
		<real>0.78</real>
		<key>Green Component</key>
		<integer>0</integer>
		<key>Red Component</key>
		<real>0.0078</real>
	</dict>
	<key>Background Color</key>
	<dict>
		<key>Blue Component</key><real>0.1</real>
		<key>Green Component</key><real>0.1</real>
		<key>Red Component</key><real>0.1</real>
	</dict>
	<key>Foreground Color</key>
	<dict>
		<key>Blue Component</key><real>0.9</real>
		<key>Green Component</key><real>0.9</real>
		<key>Red Component</key><real>0.9</real>
	</dict>
	<key>Selection Color</key>
	<dict>
		<key>Blue Component</key><real>1</real>
		<key>Green Component</key><real>0.5</real>
		<key>Red Component</key><real>0.25</real>
	</dict>
</dict>
</plist>"#;

    fn full_iterm() -> String {
        // The sample has colours 0 and 4; the rest of 0…7 as grey steps.
        let mut s = ITERM.to_string();
        for i in [1, 2, 3, 5, 6, 7] {
            let v = i as f64 / 10.0;
            let entry = format!(
                "\t<key>Ansi {i} Color</key>\n\t<dict><key>Blue Component</key><real>{v}</real><key>Green Component</key><real>{v}</real><key>Red Component</key><real>{v}</real></dict>\n"
            );
            s = s.replacen("\t<key>Background Color</key>", &format!("{entry}\t<key>Background Color</key>"), 1);
        }
        s
    }

    #[test]
    fn an_iterm2_preset_reads_as_a_theme() {
        let t = parse_itermcolors(&full_iterm(), "Mine").unwrap();
        assert_eq!(t.name, "Mine");
        assert_eq!(t.background, [26, 26, 26]);
        assert_eq!(t.foreground, [230, 230, 230]);
        assert_eq!(t.palette[4], [2, 0, 199]);
        assert_eq!(t.palette[12], [2, 0, 199], "a bright colour left out is the normal one");
        assert_eq!(t.selection, [64, 128, 255]);
        assert_eq!(t.cursor, t.foreground, "no cursor colour: the text colour");
        assert!(t.dark);
        assert!(parse_itermcolors(ITERM, "x").unwrap_err().contains("palette"), "colours 1–3 missing");
        assert!(parse_itermcolors("<plist><dict></dict></plist>", "x").is_err());
    }

    const ALACRITTY: &str = r##"# A theme of Alacritty
[colors.primary]
background = '#fdf6e3'   # base3
foreground = "0x586e75"

[colors.cursor]
text = 'CellBackground'
cursor = 'CellForeground'

[colors.selection]
background = '#eee8d5'

[colors.normal]
black   = '#073642'
red     = '#dc322f'
green   = '#859900'
yellow  = '#b58900'
blue    = '#268bd2'
magenta = '#d33682'
cyan    = '#2aa198'
white   = '#eee8d5'

[colors.bright]
black   = '#002b36'
red     = '#cb4b16'
"##;

    #[test]
    fn an_alacritty_theme_reads_as_a_theme() {
        let t = parse_alacritty(ALACRITTY, "Sol").unwrap();
        assert_eq!(t.background, [0xfd, 0xf6, 0xe3]);
        assert_eq!(t.foreground, [0x58, 0x6e, 0x75], "0x colours too");
        assert_eq!(t.palette[4], [0x26, 0x8b, 0xd2]);
        assert_eq!(t.palette[9], [0xcb, 0x4b, 0x16]);
        assert_eq!(t.palette[12], [0x26, 0x8b, 0xd2], "bright blue left out: the normal blue");
        assert_eq!(t.cursor, t.foreground, "CellForeground is left to Ferma");
        assert_eq!(t.selection, [0xee, 0xe8, 0xd5]);
        assert!(!t.dark);
        assert!(parse_alacritty("[window]\nopacity = 0.9\n", "x").is_err());
    }

    #[test]
    fn imported_themes_join_the_list_and_keep_built_in_names() {
        let dir = std::env::temp_dir().join(format!("ferma-themes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (downloads, themes) = (dir.join("Downloads"), dir.join("themes"));
        std::fs::create_dir_all(&downloads).unwrap();
        let src = downloads.join("Night Owl.toml");
        std::fs::write(&src, ALACRITTY).unwrap();
        assert_eq!(import_into(&themes, &src).unwrap(), "Night Owl");
        let same = downloads.join("dracula.itermcolors");
        std::fs::write(&same, full_iterm()).unwrap();
        assert_eq!(import_into(&themes, &same).unwrap(), "dracula (imported)");
        let bad = downloads.join("broken.toml");
        std::fs::write(&bad, "[window]\n").unwrap();
        assert!(import_into(&themes, &bad).is_err(), "a file that is not a theme is not copied");
        assert!(!themes.join("broken.toml").exists());
        let ids: Vec<String> = list_in(&themes).into_iter().map(|e| e.id).collect();
        assert_eq!(&ids[..3], ["dark", "light", "classic"]);
        assert!(ids.contains(&"Night Owl".to_string()) && ids.contains(&"dracula (imported)".to_string()));
        assert_eq!(find_in(&themes, "Night Owl").unwrap().palette[4], [0x26, 0x8b, 0xd2]);
        assert_eq!(find_in(&themes, "dracula").unwrap().name, "Dracula", "the built-in one keeps its name");
        assert!(find_in(&themes, "nothing").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn importing_a_file_of_the_folder_keeps_it_and_a_new_format_replaces_the_old() {
        // Review: a copy onto itself emptied the file; two files of one name kept the old one.
        let dir = std::env::temp_dir().join(format!("ferma-themes-again-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let themes = dir.join("themes");
        std::fs::create_dir_all(&themes).unwrap();
        let inside = themes.join("Mine.toml");
        std::fs::write(&inside, ALACRITTY).unwrap();
        assert_eq!(import_into(&themes, &inside).unwrap(), "Mine");
        assert_eq!(std::fs::read_to_string(&inside).unwrap(), ALACRITTY, "the file stays as it was");
        let iterm = dir.join("Mine.itermcolors");
        std::fs::write(&iterm, full_iterm()).unwrap();
        assert_eq!(import_into(&themes, &iterm).unwrap(), "Mine");
        assert!(!inside.exists(), "the other format of that name goes");
        assert_eq!(find_in(&themes, "Mine").unwrap().background, [26, 26, 26], "the new one is in force");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reserved_names_stay_with_the_gallery_and_the_system_choice() {
        // Review: a file titled like a built-in theme or "Match System" shifted the list.
        let dir = std::env::temp_dir().join(format!("ferma-themes-reserved-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let themes = dir.join("themes");
        std::fs::create_dir_all(&themes).unwrap();
        for name in ["Nord.toml", "Match System.toml", "system.toml", "DRACULA.itermcolors"] {
            std::fs::write(themes.join(name), ALACRITTY).unwrap();
        }
        let names: Vec<String> = list_in(&themes).into_iter().map(|e| e.name).collect();
        assert_eq!(names.len(), BUILTIN.len(), "{names:?}");
        assert!(find_in(&themes, "system").is_err() && find_in(&themes, "Match System").is_err());
        assert_eq!(find_in(&themes, "nord").unwrap().name, "Nord");
        let src = dir.join("system.toml");
        std::fs::write(&src, ALACRITTY).unwrap();
        assert_eq!(import_into(&themes, &src).unwrap(), "system (imported)");
        let src = dir.join("Nord.toml");
        std::fs::write(&src, ALACRITTY).unwrap();
        assert_eq!(import_into(&themes, &src).unwrap(), "Nord (imported)");
        assert_eq!(list_in(&themes).len(), BUILTIN.len() + 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn alacritty_tables_may_be_inline_or_dotted() {
        // Review: [colors] with primary = { … } or primary.background = … read as no colours.
        let palette = "[colors.normal]\nblack = '#000000'\nred = '#110000'\ngreen = '#001100'\nyellow = '#111100'\n\
                       blue = '#000011'\nmagenta = '#110011'\ncyan = '#001111'\nwhite = '#eeeeee'\n";
        let inline = format!("[colors]\nprimary = {{ background = '#102030', foreground = \"#f0f0f0\" }}\n{palette}");
        let t = parse_alacritty(&inline, "x").unwrap();
        assert_eq!((t.background, t.foreground), ([0x10, 0x20, 0x30], [0xf0; 3]));
        let dotted = format!("[colors]\nprimary.background = '#102030'\nprimary.foreground = '#f0f0f0'\n{palette}");
        assert_eq!(parse_alacritty(&dotted, "x").unwrap().background, [0x10, 0x20, 0x30]);
    }

    #[test]
    fn display_p3_colours_turn_into_srgb_and_dark_variants_count() {
        // Review: P3 was read as sRGB; iTerm2 3.5 writes "… Color (Dark)" and "(Light)" keys.
        // sRGB red written as Display P3 comes back as sRGB red.
        let red = p3_to_srgb([0.9175, 0.2003, 0.1386]);
        assert!(red[0] >= 253 && red[1] <= 3 && red[2] <= 3, "{red:?}");
        assert_eq!(p3_to_srgb([0.5, 0.5, 0.5]), [128, 128, 128], "grey stays grey");
        let p3 = full_iterm().replacen("<string>sRGB</string>", "<string>P3</string>", 1);
        assert_eq!(parse_itermcolors(&p3, "x").unwrap().palette[0], [0, 0, 0]);
        let variants = full_iterm().replace(" Color</key>", " Color (Dark)</key>");
        let light =
            variants.replace(" (Dark)</key>", " (Light)</key>").replace("<real>0.1</real>", "<real>0.95</real>");
        let entries = &light[light.find("<key>Ansi 0").unwrap()..light.rfind("</dict>").unwrap()];
        let both = variants.replacen("</dict>\n</plist>", &format!("{entries}</dict>\n</plist>"), 1);
        let t = parse_itermcolors(&both, "x").unwrap();
        assert_eq!(t.background, [26, 26, 26], "the dark colours");
    }

    #[test]
    fn a_name_in_another_letter_case_is_the_same_theme() {
        // Review, round 2: on a Mac "night owl.toml" and "Night Owl.toml" are one file; the
        // import kept the old name, and the settings named a theme that was not found.
        let dir = std::env::temp_dir().join(format!("ferma-themes-case-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (themes, downloads) = (dir.join("themes"), dir.join("Downloads"));
        std::fs::create_dir_all(&downloads).unwrap();
        let old = downloads.join("night owl.toml");
        std::fs::write(&old, ALACRITTY).unwrap();
        assert_eq!(import_into(&themes, &old).unwrap(), "night owl");
        let new = downloads.join("Night Owl.toml");
        let _ = std::fs::remove_file(&old);
        std::fs::write(&new, ALACRITTY.replace("#fdf6e3", "#102030")).unwrap();
        assert_eq!(import_into(&themes, &new).unwrap(), "Night Owl");
        let t = find_in(&themes, "Night Owl").expect("the name the settings get");
        assert_eq!(t.background, [0x10, 0x20, 0x30]);
        assert_eq!(list_in(&themes).len(), BUILTIN.len() + 1, "one theme of that name");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn importing_a_file_of_the_folder_drops_its_other_format() {
        // Review, round 2: the file already in the folder skipped the removal of the other one.
        let dir = std::env::temp_dir().join(format!("ferma-themes-inside-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let themes = dir.join("themes");
        std::fs::create_dir_all(&themes).unwrap();
        std::fs::write(themes.join("Mine.itermcolors"), full_iterm()).unwrap();
        let toml = themes.join("Mine.toml");
        std::fs::write(&toml, ALACRITTY).unwrap();
        assert_eq!(import_into(&themes, &toml).unwrap(), "Mine");
        assert!(!themes.join("Mine.itermcolors").exists());
        assert_eq!(find_in(&themes, "Mine").unwrap().background, [0xfd, 0xf6, 0xe3]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn dotted_keys_may_start_at_the_top() {
        // Review, round 2: colors.primary.background = … outside any section.
        let text = "colors.primary.background = '#102030'\ncolors.primary.foreground = '#f0f0f0'\n\
                    colors.normal = { black = '#000000', red = '#110000', green = '#001100', yellow = '#111100', \
                    blue = '#000011', magenta = '#110011', cyan = '#001111', white = '#eeeeee' }\n";
        let t = parse_alacritty(text, "x").unwrap();
        assert_eq!((t.background, t.palette[4]), ([0x10, 0x20, 0x30], [0, 0, 0x11]));
    }

    #[test]
    fn a_file_that_is_no_theme_is_not_offered() {
        // Review, round 2: chosen in the list it silently fell back to Ferma Dark.
        let dir = std::env::temp_dir().join(format!("ferma-themes-junk-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let themes = dir.join("themes");
        std::fs::create_dir_all(&themes).unwrap();
        std::fs::write(themes.join("notes.toml"), "[window]\nopacity = 0.9\n").unwrap();
        std::fs::write(themes.join("Good.toml"), ALACRITTY).unwrap();
        let ids: Vec<String> = list_in(&themes).into_iter().map(|e| e.id).collect();
        assert!(ids.contains(&"Good".to_string()) && !ids.contains(&"notes".to_string()), "{ids:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_import_names_the_theme_as_the_file_on_disk_is_named() {
        // Review, round 3: APFS takes "Night Owl" for "night owl" and é in either Unicode form
        // for the same name; the import returned the source's name, which find did not know.
        let dir = std::env::temp_dir().join(format!("ferma-themes-disk-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (themes, downloads) = (dir.join("themes"), dir.join("Downloads"));
        std::fs::create_dir_all(&themes).unwrap();
        std::fs::create_dir_all(&downloads).unwrap();
        std::fs::write(dir.join("probe"), "").unwrap();
        if !dir.join("PROBE").exists() {
            // A case-sensitive volume keeps the names apart: nothing to check.
            return;
        }
        std::fs::write(themes.join("night owl.toml"), ALACRITTY).unwrap();
        let id = import_into(&themes, &themes.join("Night Owl.toml")).unwrap();
        assert_eq!(id, "night owl");
        assert!(find_in(&themes, &id).is_ok());
        let nfc = "Caf\u{e9}";
        std::fs::write(themes.join(format!("{nfc}.toml")), ALACRITTY).unwrap();
        let nfd = downloads.join("Cafe\u{301}.toml");
        std::fs::write(&nfd, ALACRITTY.replace("#fdf6e3", "#102030")).unwrap();
        let id = import_into(&themes, &nfd).unwrap();
        let t = find_in(&themes, &id).expect("the name on disk");
        assert_eq!(t.background, [0x10, 0x20, 0x30], "the new colours");
        std::fs::write(themes.join("mine.toml"), ALACRITTY).unwrap();
        let link = downloads.join("Mine.toml");
        std::os::unix::fs::symlink(themes.join("mine.toml"), &link).unwrap();
        assert_eq!(import_into(&themes, &link).unwrap(), "mine");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn two_names_of_one_file_are_one_theme() {
        // Review, round 6: dark_theme in another Unicode form than the imported file.
        let dir = std::env::temp_dir().join(format!("ferma-themes-same-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("probe"), "").unwrap();
        let folds = dir.join("PROBE").exists();
        std::fs::write(dir.join("Caf\u{e9}.itermcolors"), "").unwrap();
        assert!(same_file_name_in(&dir, "Caf\u{e9}", "Caf\u{e9}"));
        assert!(!same_file_name_in(&dir, "Caf\u{e9}", "Other"));
        if folds {
            assert!(same_file_name_in(&dir, "Cafe\u{301}", "Caf\u{e9}"), "NFD and NFC name one file");
            assert!(same_file_name_in(&dir, "caf\u{e9}", "Caf\u{e9}"));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
