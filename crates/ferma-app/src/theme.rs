//! Colours of the window: built-in dark and light themes, the 256-colour
//! palette and overrides from the settings (FR-CFG-2).

use ferma_config::{Config, ThemeName};
use ferma_core::{Attrs, Color, ColorKind, Style};
use ferma_render::Rgba;

#[derive(Clone, Debug)]
pub struct Theme {
    pub foreground: Rgba,
    pub background: Rgba,
    pub cursor: Rgba,
    pub selection: Rgba,
    pub palette: [Rgba; 256],
    /// Tab bar.
    pub bar: Rgba,
    pub bar_active: Rgba,
    pub bar_text: Rgba,
    pub bar_dim: Rgba,
}

const DARK16: [[u8; 3]; 16] = [
    [0x1e, 0x1e, 0x1e],
    [0xe0, 0x6c, 0x75],
    [0x98, 0xc3, 0x79],
    [0xe5, 0xc0, 0x7b],
    [0x61, 0xaf, 0xef],
    [0xc6, 0x78, 0xdd],
    [0x56, 0xb6, 0xc2],
    [0xd8, 0xd8, 0xd8],
    [0x5c, 0x63, 0x70],
    [0xf0, 0x8a, 0x92],
    [0xb5, 0xe0, 0x90],
    [0xf5, 0xd4, 0x95],
    [0x86, 0xc4, 0xf7],
    [0xd9, 0x9c, 0xea],
    [0x7c, 0xd0, 0xdb],
    [0xff, 0xff, 0xff],
];

const LIGHT16: [[u8; 3]; 16] = [
    [0x38, 0x3a, 0x42],
    [0xca, 0x12, 0x43],
    [0x40, 0xa0, 0x2b],
    [0xc1, 0x84, 0x01],
    [0x40, 0x78, 0xf2],
    [0xa6, 0x26, 0xa4],
    [0x01, 0x84, 0xbc],
    [0xa0, 0xa1, 0xa7],
    [0x69, 0x6c, 0x77],
    [0xe4, 0x56, 0x49],
    [0x50, 0xa1, 0x4f],
    [0xc1, 0x84, 0x01],
    [0x52, 0x6f, 0xff],
    [0xb8, 0x3b, 0xc8],
    [0x0e, 0x97, 0xa5],
    [0xfa, 0xfa, 0xfa],
];

fn rgb(c: [u8; 3]) -> Rgba {
    Rgba([c[0], c[1], c[2], 255])
}

impl Theme {
    pub fn from_config(c: &Config) -> Theme {
        let (base16, fg, bg, cursor, sel, bar, bar_active, bar_text, bar_dim) = match c.theme {
            ThemeName::Dark => (
                DARK16,
                [0xd8, 0xd8, 0xd8],
                [0x1e, 0x1e, 0x1e],
                [0xd8, 0xd8, 0xd8],
                [0x3e, 0x51, 0x6e],
                [0x16, 0x16, 0x16],
                [0x2a, 0x2a, 0x2a],
                [0xd0, 0xd0, 0xd0],
                [0x80, 0x80, 0x80],
            ),
            ThemeName::Light => (
                LIGHT16,
                [0x38, 0x3a, 0x42],
                [0xfa, 0xfa, 0xfa],
                [0x38, 0x3a, 0x42],
                [0xc8, 0xd8, 0xf0],
                [0xe6, 0xe6, 0xe6],
                [0xfa, 0xfa, 0xfa],
                [0x30, 0x30, 0x30],
                [0x80, 0x80, 0x80],
            ),
        };
        let mut palette = [Rgba::default(); 256];
        for (i, p) in palette.iter_mut().enumerate().take(16) {
            *p = rgb(c.colors.palette[i].unwrap_or(base16[i]));
        }
        // 6x6x6 cube and the grey ramp, as in xterm.
        let level = |v: usize| if v == 0 { 0 } else { (55 + v * 40) as u8 };
        for (n, p) in palette[16..232].iter_mut().enumerate() {
            *p = Rgba::rgb(level(n / 36), level((n / 6) % 6), level(n % 6));
        }
        for (n, p) in palette[232..].iter_mut().enumerate() {
            let v = (8 + n * 10) as u8;
            *p = Rgba::rgb(v, v, v);
        }
        Theme {
            foreground: rgb(c.colors.foreground.unwrap_or(fg)),
            background: rgb(c.colors.background.unwrap_or(bg)),
            cursor: rgb(c.colors.cursor.unwrap_or(cursor)),
            selection: rgb(c.colors.selection.unwrap_or(sel)),
            palette,
            bar: rgb(bar),
            bar_active: rgb(bar_active),
            bar_text: rgb(bar_text),
            bar_dim: rgb(bar_dim),
        }
    }

    fn color(&self, c: Color, default: Rgba) -> Rgba {
        match c.kind() {
            ColorKind::Default => default,
            ColorKind::Indexed(i) => self.palette[i as usize],
            ColorKind::Rgb(r, g, b) => Rgba::rgb(r, g, b),
        }
    }

    /// Foreground and background of a cell after inverse, dim and hidden.
    pub fn cell_colors(&self, s: &Style) -> (Rgba, Rgba) {
        let mut fg = self.color(s.fg, self.foreground);
        let mut bg = self.color(s.bg, self.background);
        if s.attrs.contains(Attrs::INVERSE) {
            std::mem::swap(&mut fg, &mut bg);
        }
        if s.attrs.contains(Attrs::DIM) {
            fg = mix(fg, bg, 0.6);
        }
        if s.attrs.contains(Attrs::HIDDEN) {
            fg = bg;
        }
        (fg, bg)
    }

    pub fn underline_color(&self, s: &Style, fg: Rgba) -> Rgba {
        self.color(s.underline_color, fg)
    }
}

/// `a` weighted by `t`, `b` by 1 - t.
pub fn mix(a: Rgba, b: Rgba, t: f32) -> Rgba {
    let m = |x: u8, y: u8| (x as f32 * t + y as f32 * (1.0 - t)).round() as u8;
    Rgba([m(a.0[0], b.0[0]), m(a.0[1], b.0[1]), m(a.0[2], b.0[2]), 255])
}
