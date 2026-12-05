use vte::{Params, ParamsIter};

use crate::style::{Attrs, Color, Style, UnderlineStyle};

/// Applies an SGR sequence to `style`.
pub(crate) fn apply(style: &mut Style, params: &Params) {
    if params.is_empty() {
        *style = Style::default();
        return;
    }
    let mut it = params.iter();
    while let Some(p) = it.next() {
        let a = &mut style.attrs;
        match p[0] {
            0 => *style = Style::default(),
            1 => a.insert(Attrs::BOLD),
            2 => a.insert(Attrs::DIM),
            3 => a.insert(Attrs::ITALIC),
            4 => a.set_underline(match p.get(1) {
                Some(0) => UnderlineStyle::None,
                Some(2) => UnderlineStyle::Double,
                Some(3) => UnderlineStyle::Curly,
                Some(4) => UnderlineStyle::Dotted,
                Some(5) => UnderlineStyle::Dashed,
                _ => UnderlineStyle::Single,
            }),
            5 | 6 => a.insert(Attrs::BLINK),
            7 => a.insert(Attrs::INVERSE),
            8 => a.insert(Attrs::HIDDEN),
            9 => a.insert(Attrs::STRIKE),
            21 => a.set_underline(UnderlineStyle::Double),
            22 => {
                a.remove(Attrs::BOLD);
                a.remove(Attrs::DIM);
            }
            23 => a.remove(Attrs::ITALIC),
            24 => a.set_underline(UnderlineStyle::None),
            25 => a.remove(Attrs::BLINK),
            27 => a.remove(Attrs::INVERSE),
            28 => a.remove(Attrs::HIDDEN),
            29 => a.remove(Attrs::STRIKE),
            n @ 30..=37 => style.fg = Color::indexed((n - 30) as u8),
            38 => {
                if let Some(c) = extended_color(p, &mut it) {
                    style.fg = c;
                }
            }
            39 => style.fg = Color::DEFAULT,
            n @ 40..=47 => style.bg = Color::indexed((n - 40) as u8),
            48 => {
                if let Some(c) = extended_color(p, &mut it) {
                    style.bg = c;
                }
            }
            49 => style.bg = Color::DEFAULT,
            58 => {
                if let Some(c) = extended_color(p, &mut it) {
                    style.underline_color = c;
                }
            }
            59 => style.underline_color = Color::DEFAULT,
            n @ 90..=97 => style.fg = Color::indexed((n - 90 + 8) as u8),
            n @ 100..=107 => style.bg = Color::indexed((n - 100 + 8) as u8),
            _ => {}
        }
    }
}

/// Parses `38;5;n`, `38;2;r;g;b` and the colon forms `38:5:n`, `38:2:r:g:b`, `38:2:cs:r:g:b`.
fn extended_color(p: &[u16], it: &mut ParamsIter<'_>) -> Option<Color> {
    if p.len() > 1 {
        return match p[1] {
            5 => p.get(2).map(|&i| Color::indexed(i as u8)),
            2 => {
                let rgb = match p.len() {
                    5 => &p[2..5],
                    n if n >= 6 => &p[3..6],
                    _ => return None,
                };
                Some(Color::rgb(rgb[0] as u8, rgb[1] as u8, rgb[2] as u8))
            }
            _ => None,
        };
    }
    match it.next()?[0] {
        5 => Some(Color::indexed(it.next()?[0] as u8)),
        2 => {
            let r = it.next()?[0];
            let g = it.next()?[0];
            let b = it.next()?[0];
            Some(Color::rgb(r as u8, g as u8, b as u8))
        }
        _ => None,
    }
}
