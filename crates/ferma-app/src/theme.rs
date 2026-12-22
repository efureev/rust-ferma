//! Colours of the window: the theme in force (`ferma_config::themes`) with the overrides
//! of the settings, the 256-colour palette and the tab bar derived from it (FR-CFG-2).

use ferma_config::Config;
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
    /// FR-WIN-6: the hairline over the session line.
    pub rule: Rgba,
    /// ADR-0019: the theme is dark; the colours of its message cards: the card, its title and
    /// text, and one a kind (`draw::Kind as usize`).
    pub dark: bool,
    pub notice_card: Rgba,
    pub notice_title: Rgba,
    pub notice_text: Rgba,
    pub notice_kinds: [Rgba; 7],
    /// ADR-0020: the outline of a tab being dragged (`tab_lift`).
    pub tab_lift: Rgba,
    /// FR-TAB-15: the pin of a tab in the back: quiet, at 3:1 to the bar at least.
    pub pin: Rgba,
    /// FR-HIS-6: matches of the find bar on the screen, the current one, and its text.
    pub found: Rgba,
    pub found_current: Rgba,
    pub found_text: Rgba,
}

fn rgb(c: [u8; 3]) -> Rgba {
    Rgba([c[0], c[1], c[2], 255])
}

fn scale(c: [u8; 3], k: f32) -> [u8; 3] {
    c.map(|v| (v as f32 * k).round() as u8)
}

fn toward_white(c: [u8; 3], t: f32) -> [u8; 3] {
    c.map(|v| (v as f32 + (255.0 - v as f32) * t).round() as u8)
}

/// WCAG contrast ratio of two colours.
pub(crate) fn contrast(a: [u8; 3], b: [u8; 3]) -> f32 {
    let lum = |c: [u8; 3]| {
        let ch = |v: u8| {
            let v = v as f32 / 255.0;
            if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * ch(c[0]) + 0.7152 * ch(c[1]) + 0.0722 * ch(c[2])
    };
    let (x, y) = (lum(a), lum(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

/// A tab under the pointer: a step from the bar toward its text.
pub fn bar_hover(t: &Theme) -> Rgba {
    mix(t.bar_text, t.bar, 0.07)
}

/// The quietest mix of the text's colour and the bar's that still reads as a sign (WCAG
/// 1.4.11, 3:1) on the bar and on a tab under the pointer.
fn pin_color(t: &Theme) -> Rgba {
    let c3 = |x: Rgba| [x.0[0], x.0[1], x.0[2]];
    let reads = |c: &Rgba| [t.bar, bar_hover(t)].iter().all(|&g| contrast(c3(*c), c3(g)) >= 3.05);
    (35..=100).map(|k| mix(t.foreground, t.bar, k as f32 / 100.0)).find(reads).unwrap_or(t.foreground)
}

/// `hue`, as little toward the text of the bar as reads as a sign (WCAG 1.4.11, 3:1) on every
/// ground a tab has: the bar, under the pointer, in front.
pub fn sign_color(t: &Theme, hue: Rgba) -> Rgba {
    let c3 = |x: Rgba| [x.0[0], x.0[1], x.0[2]];
    let reads = |c: &Rgba| [t.bar, bar_hover(t), t.background].iter().all(|&g| contrast(c3(*c), c3(g)) >= 3.05);
    (0..=100).map(|k| mix(t.bar_text, hue, k as f32 / 100.0)).find(reads).unwrap_or(t.bar_text)
}

/// `hue`, as little toward the text of the cards as reads on `ground` (a card, a chosen row of a
/// list on it): `ratio` is 4.5 for text (WCAG 1.4.3), 3 for a sign (1.4.11). The text itself where
/// nothing does.
pub fn card_color(t: &Theme, ground: Rgba, hue: Rgba, ratio: f32) -> Rgba {
    let c3 = |x: Rgba| [x.0[0], x.0[1], x.0[2]];
    let reads = |c: &Rgba| contrast(c3(*c), c3(ground)) >= ratio + 0.05;
    (0..=100).map(|k| mix(t.notice_title, hue, k as f32 / 100.0)).find(reads).unwrap_or(t.notice_title)
}

/// `a` weighted by `t`, `b` by 1 - t.
fn blend(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    let m = mix(rgb(a), rgb(b), t);
    [m.0[0], m.0[1], m.0[2]]
}

impl Theme {
    pub fn from_config(c: &Config) -> Theme {
        // The theme with the colours set in [colors] over it (FR-CFG-2); the tab bar follows
        // its background: a shade darker under a dark theme, lighter above a black one.
        let t = c.theme_colors();
        let (bar, bar_active) = if !t.dark {
            (scale(t.background, 0.92), t.background)
        } else if t.background.iter().all(|&v| v < 0x10) {
            (toward_white(t.background, 0.06), toward_white(t.background, 0.14))
        } else {
            (scale(t.background, 0.733), toward_white(t.background, 0.053))
        };
        let mut palette = [Rgba::default(); 256];
        for (p, c) in palette.iter_mut().zip(t.palette) {
            *p = rgb(c);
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
        // Chosen for a theme of Ferma, else made from the palette.
        let n = t.notice.unwrap_or_else(|| ferma_config::themes::notice_colors(&t));
        let mut theme = Theme {
            tab_lift: Rgba::default(),
            pin: Rgba::default(),
            dark: t.dark,
            notice_card: rgb(n.card),
            notice_title: rgb(n.title),
            notice_text: rgb(n.text),
            notice_kinds: n.kinds.map(rgb),
            foreground: rgb(t.foreground),
            background: rgb(t.background),
            cursor: rgb(t.cursor),
            selection: rgb(t.selection),
            palette,
            bar: rgb(bar),
            bar_active: rgb(bar_active),
            bar_text: rgb(blend(t.foreground, t.background, 0.95)),
            bar_dim: rgb(blend(t.foreground, t.background, 0.55)),
            rule: rgb(blend(t.foreground, bar, 0.14)),
            // The theme's yellow: half way to the background for every match, bright for the
            // current one, its text whichever of the two theme colours stands out more.
            found: rgb(blend(t.palette[3], t.background, 0.45)),
            found_current: rgb(t.palette[11]),
            found_text: rgb(if contrast(t.palette[11], t.background) >= contrast(t.palette[11], t.foreground) {
                t.background
            } else {
                t.foreground
            }),
        };
        theme.tab_lift = tab_lift(&theme);
        theme.pin = pin_color(&theme);
        theme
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

/// ADR-0020: the outline of a tab being dragged: the theme's colour of progress mixed into
/// the tab's ground, as little as reads against both it and the bar (2:1), so it is quiet and
/// clear. A ground as light as that colour (a theme of one's own) takes black or white
/// instead, as little of it as reads.
fn tab_lift(t: &Theme) -> Rgba {
    let c3 = |x: Rgba| [x.0[0], x.0[1], x.0[2]];
    let reads = |m: Rgba| contrast(c3(m), c3(t.background)).min(contrast(c3(m), c3(t.bar)));
    let toward = |to: Rgba| (6..=20).map(|k| mix(to, t.background, k as f32 * 0.05)).find(|&m| reads(m) >= 2.0);
    let (black, white) = (Rgba::rgb(0, 0, 0), Rgba::rgb(255, 255, 255));
    toward(t.notice_kinds[crate::draw::Kind::Progress as usize])
        .or_else(|| toward(black))
        .or_else(|| toward(white))
        // Nothing reads at 2:1 (a bar far from the ground): the pole that reads best.
        .unwrap_or(if reads(black) >= reads(white) { black } else { white })
}

/// FR-WIN-10: the window for text in the colours of the terminal. Its small text and its links read
/// on the ground as text does (WCAG 1.4.3, 4.5:1), or as well as the theme's own text.
pub fn text_window(t: &Theme) -> ferma_text::Theme {
    let c3 = |x: Rgba| [x.0[0], x.0[1], x.0[2]];
    let reads = |c: &Rgba| contrast(c3(*c), c3(t.background)) >= 4.5;
    let toward_text = |from: Rgba, start: i32| {
        (start..=100).map(|k| mix(t.foreground, from, k as f32 / 100.0)).find(reads).unwrap_or(t.foreground)
    };
    ferma_text::Theme {
        dark: t.dark,
        ground: c3(t.background),
        text: c3(t.foreground),
        quiet: c3(toward_text(t.background, 60)),
        link: c3(toward_text(t.notice_kinds[crate::draw::Kind::Offer as usize], 0)),
    }
}

/// `a` weighted by `t`, `b` by 1 - t.
pub fn mix(a: Rgba, b: Rgba, t: f32) -> Rgba {
    let m = |x: u8, y: u8| (x as f32 * t + y as f32 * (1.0 - t)).round() as u8;
    Rgba([m(a.0[0], b.0[0]), m(a.0[1], b.0[1]), m(a.0[2], b.0[2]), 255])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sign_of_an_agent_reads_in_every_theme() {
        // FR-TAB-18.
        for e in ferma_config::themes::list() {
            let c =
                ferma_config::Config { theme: ferma_config::ThemeName::parse_id(&e.id).unwrap(), ..Default::default() };
            let t = Theme::from_config(&c);
            let c3 = |x: Rgba| [x.0[0], x.0[1], x.0[2]];
            for &agent in ferma_proto::Agent::ALL {
                let (sign, inks) = crate::tabbar::agent_sign(agent, &t);
                assert_eq!(inks.len(), ferma_render::signs::inks(sign), "{agent:?}");
                for (ground, g) in [("bar", t.bar), ("hover", bar_hover(&t)), ("front", t.background)] {
                    let k = inks.iter().map(|&i| contrast(c3(i), c3(g))).fold(0.0, f32::max);
                    assert!(k >= 3.0, "{}: {agent:?} on the {ground}: {k:.2}", e.id);
                }
            }
        }
    }

    #[test]
    fn the_list_of_tabs_reads_in_every_theme() {
        // FR-TAB-12: its small coloured and quiet texts 4.5:1, its marks and signs 3:1, on the card
        // and on a chosen row, or as well as the theme's own text there.
        use crate::draw::Kind;
        let c3 = |x: Rgba| [x.0[0], x.0[1], x.0[2]];
        for e in ferma_config::themes::list() {
            let c =
                ferma_config::Config { theme: ferma_config::ThemeName::parse_id(&e.id).unwrap(), ..Default::default() };
            let t = Theme::from_config(&c);
            for ground in [t.notice_card, t.selection] {
                let on = |x: Rgba| contrast(c3(x), c3(ground));
                let own = on(t.notice_title);
                for kind in [Kind::Warning, Kind::Error, Kind::Progress, Kind::Done] {
                    let hue = t.notice_kinds[kind as usize];
                    assert!(on(card_color(&t, ground, hue, 4.5)) >= own.min(4.5), "{}: {kind:?} as text", e.id);
                    assert!(on(card_color(&t, ground, hue, 3.0)) >= own.min(3.0), "{}: {kind:?} as a mark", e.id);
                }
                assert!(on(card_color(&t, ground, t.notice_text, 4.5)) >= own.min(4.5), "{}: quiet", e.id);
                for &agent in ferma_proto::Agent::ALL {
                    let (_, inks) = crate::tabbar::agent_sign_on_card(agent, &t, ground);
                    let k = inks.iter().map(|&i| on(i)).fold(0.0, f32::max);
                    assert!(k >= own.min(3.0), "{}: {agent:?}: {k:.2}", e.id);
                }
            }
        }
    }

    #[test]
    fn the_outline_of_a_dragged_tab_reads_in_every_theme_and_is_quiet() {
        // ADR-0020, the owner: a dragged tab is outlined, not loud, clear in every theme.
        for e in ferma_config::themes::list() {
            let c =
                ferma_config::Config { theme: ferma_config::ThemeName::parse_id(&e.id).unwrap(), ..Default::default() };
            let t = Theme::from_config(&c);
            let l = t.tab_lift;
            let c3 = |x: Rgba| [x.0[0], x.0[1], x.0[2]];
            let (bg, bar) = (contrast(c3(l), c3(t.background)), contrast(c3(l), c3(t.bar)));
            assert!(bg.min(bar) >= 2.0, "{}: {bg:.2} {bar:.2}", e.id);
            assert!(bg.min(bar) < 2.6, "{}: not quiet: {bg:.2} {bar:.2}", e.id);
        }
    }

    #[test]
    fn the_pin_reads_in_every_theme_and_under_the_pointer() {
        // FR-TAB-15: 3:1 to the bar, also on the ground of a tab under the pointer; quieter than
        // the pin of the tab in front.
        let c3 = |x: Rgba| [x.0[0], x.0[1], x.0[2]];
        for e in ferma_config::themes::list() {
            let c =
                ferma_config::Config { theme: ferma_config::ThemeName::parse_id(&e.id).unwrap(), ..Default::default() };
            let t = Theme::from_config(&c);
            for ground in [t.bar, bar_hover(&t)] {
                let read = contrast(c3(t.pin), c3(ground));
                assert!(read >= 3.0, "{}: {read:.2}", e.id);
            }
            assert!(contrast(c3(t.pin), c3(t.bar)) < contrast(c3(t.bar_text), c3(t.bar)), "{}", e.id);
        }
    }

    #[test]
    fn the_window_for_text_reads_in_every_theme() {
        // FR-WIN-10, the owner: the colours of the window it was opened from.
        for e in ferma_config::themes::list() {
            let c =
                ferma_config::Config { theme: ferma_config::ThemeName::parse_id(&e.id).unwrap(), ..Default::default() };
            let t = Theme::from_config(&c);
            let w = text_window(&t);
            assert_eq!((w.ground, w.text, w.dark), (c.theme_colors().background, c.theme_colors().foreground, t.dark));
            let text = contrast(w.text, w.ground);
            for (what, color) in [("quiet", w.quiet), ("link", w.link)] {
                let read = contrast(color, w.ground);
                assert!(read >= text.min(4.5) - 0.01, "{} {what}: {read:.2}, its text {text:.2}", e.id);
            }
            assert!(w.link != w.text || text < 4.6, "{}: a link is seen", e.id);
        }
    }

    #[test]
    fn the_outline_reads_on_a_ground_of_ones_own() {
        // ADR-0020, review: a ground of [colors] as light as the colour of progress showed no
        // outline (1.0:1). Greys, in a light and a dark theme, with the bar as Ferma makes it.
        let c3 = |x: Rgba| [x.0[0], x.0[1], x.0[2]];
        for dark in [false, true] {
            for v in (0..=255u16).step_by(5) {
                let v = v as u8;
                let mut t = Theme::from_config(&ferma_config::Config::default());
                t.dark = dark;
                t.background = Rgba::rgb(v, v, v);
                t.bar = mix(Rgba::rgb(0, 0, 0), t.background, if dark { 0.27 } else { 0.08 });
                let l = super::tab_lift(&t);
                let read = contrast(c3(l), c3(t.background)).min(contrast(c3(l), c3(t.bar)));
                assert!(read >= 2.0, "grey {v} dark {dark}: {read:.2}");
            }
        }
    }
}
