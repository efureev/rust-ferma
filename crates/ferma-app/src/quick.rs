//! FR-WIN-11: what the quick terminal works out without AppKit: its place on a screen, a drag of
//! its edges, its shortcut as text and what already uses it (docs/design/quick-terminal.md).

use ferma_config::{BELOW_ESC, Edge, KeyAction, QuickTerminal, Shortcut};

/// The least size, as an ordinary window's (points).
pub const LEAST: (f64, f64) = (320.0, 160.0);
/// How far from an edge of the window a press takes that edge.
pub const GRIP: f64 = 5.0;
/// The round corners on the side away from the wall.
pub const CORNER: f64 = 12.0;
/// How long it slides in.
pub const SLIDE: f64 = 0.14;
/// Without a screen of fermad the window comes after this long, with what there is.
pub const FRESH: std::time::Duration = std::time::Duration::from_millis(100);
/// How long after the shortcut the window that had the keyboard may get it back without the user:
/// what `FRESH` and `SLIDE` take together.
pub const SETTLES: std::time::Duration = std::time::Duration::from_millis(240);
/// The same after a click on a notification: macOS brings Ferma forward, to another Space too.
pub const CLICKED: std::time::Duration = std::time::Duration::from_secs(1);
/// macOS tells of another Space while the app that leaves full screen is still on the list of
/// windows, for 10 to 150 ms as measured: after this long the room is looked at once more.
pub const LEAVES: std::time::Duration = std::time::Duration::from_millis(500);
/// What is typed before the first tab opens waits, up to this many bytes.
pub const TYPED: usize = 4096;

/// A rectangle of the screen as AppKit has it: points, y grows upwards.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    pub const fn new(x: f64, y: f64, w: f64, h: f64) -> Rect {
        Rect { x, y, w, h }
    }

    pub fn has(&self, x: f64, y: f64) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
}

/// Top and bottom: `length` is a width. Left and right: a height.
fn lies(edge: Edge) -> bool {
    matches!(edge, Edge::Top | Edge::Bottom)
}

/// A window `w` × `h` at its edge of the free part of a screen, in the middle of that edge.
fn against(free: Rect, edge: Edge, w: f64, h: f64) -> Rect {
    let (w, h) = (w.max(LEAST.0).min(free.w).round(), h.max(LEAST.1).min(free.h).round());
    let (mx, my) = ((free.x + (free.w - w) / 2.0).round(), (free.y + (free.h - h) / 2.0).round());
    match edge {
        Edge::Top => Rect::new(mx, free.y + free.h - h, w, h),
        Edge::Bottom => Rect::new(mx, free.y, w, h),
        Edge::Left => Rect::new(free.x, my, w, h),
        Edge::Right => Rect::new(free.x + free.w - w, my, w, h),
    }
}

/// Where the window stands on a screen whose free part is `free`.
pub fn place(free: Rect, q: &QuickTerminal) -> Rect {
    let part = |all: f64, percent: u8| all * f64::from(percent.clamp(QuickTerminal::LEAST, 100)) / 100.0;
    let (w, h) = if lies(q.edge) {
        (part(free.w, q.length), part(free.h, q.depth))
    } else {
        (part(free.w, q.depth), part(free.h, q.length))
    };
    against(free, q.edge, w, h)
}

/// The size as the settings write it: (`length`, `depth`) in percent.
pub fn percent(free: Rect, edge: Edge, r: Rect) -> (u8, u8) {
    let part =
        |size: f64, all: f64| (size / all.max(1.0) * 100.0).round().clamp(f64::from(QuickTerminal::LEAST), 100.0) as u8;
    let (w, h) = (part(r.w, free.w), part(r.h, free.h));
    if lies(edge) { (w, h) } else { (h, w) }
}

/// The edges a press takes: the one away from the wall (`deep`), one at the side (-1 the left or
/// the lower one, 1 the other, 0 none).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Grip {
    pub deep: bool,
    pub side: i8,
}

/// What a point of the window (from its lower left corner) takes; None: no edge.
pub fn grip(edge: Edge, size: (f64, f64), x: f64, y: f64) -> Option<Grip> {
    let (w, h) = size;
    let near = |v: f64, all: f64| (v < GRIP, v >= all - GRIP);
    let ((left, right), (low, high)) = (near(x, w), near(y, h));
    let deep = match edge {
        Edge::Top => low,
        Edge::Bottom => high,
        Edge::Left => right,
        Edge::Right => left,
    };
    let (less, more) = if lies(edge) { (left, right) } else { (low, high) };
    let side = i8::from(more) - i8::from(less);
    (deep || side != 0).then_some(Grip { deep, side })
}

/// The window after the edges in `g` were dragged by (`dx`, `dy`) from where it was, `from`: it
/// stays at the wall and in the middle of it, so a side takes the other one along.
pub fn dragged(free: Rect, edge: Edge, from: Rect, g: Grip, dx: f64, dy: f64) -> Rect {
    let (along, away) = if lies(edge) { (dx, dy) } else { (dy, dx) };
    let deeper = match edge {
        Edge::Top | Edge::Right => -away,
        Edge::Bottom | Edge::Left => away,
    };
    let longer = 2.0 * along * f64::from(g.side);
    let deeper = if g.deep { deeper } else { 0.0 };
    let (w, h) = if lies(edge) { (from.w + longer, from.h + deeper) } else { (from.w + deeper, from.h + longer) };
    let least = f64::from(QuickTerminal::LEAST) / 100.0;
    against(free, edge, w.max(free.w * least), h.max(free.h * least))
}

/// Which corners are round: (left lower, right lower, left upper, right upper). Those at the wall
/// are straight, and all of them when the window is as long as the wall.
pub fn corners(edge: Edge, whole: bool) -> [bool; 4] {
    if whole {
        return [false; 4];
    }
    match edge {
        Edge::Top => [true, true, false, false],
        Edge::Bottom => [false, false, true, true],
        Edge::Left => [false, true, false, true],
        Edge::Right => [true, false, true, false],
    }
}

/// Where the content starts its way in: by how much it is moved out of the window, (x, y).
pub fn slide_from(edge: Edge, size: (f64, f64)) -> (f64, f64) {
    match edge {
        Edge::Top => (0.0, size.1),
        Edge::Bottom => (0.0, -size.1),
        Edge::Left => (-size.0, 0.0),
        Edge::Right => (size.0, 0.0),
    }
}

/// A window of another app covers the whole screen (a full-screen app, a game, a slide show), so
/// there is neither a menu bar nor a Dock on it. Beside a notch such a window begins below it.
pub fn covers(all: Rect, notch: f64, w: Rect) -> bool {
    let near = |a: f64, b: f64| (a - b).abs() <= 1.0;
    let top = all.y + all.h - (w.y + w.h);
    near(w.x, all.x)
        && near(w.w, all.w)
        && near(w.y, all.y)
        && top >= -1.0
        && top <= if notch > 0.0 { notch + 2.0 } else { 1.0 }
}

/// The part of a screen the window may take: the one without the menu bar and the Dock
/// (`visible`), and with nothing of them there (`covered`) from the edges of the screen; the part
/// beside a notch is never taken.
pub fn free_part(all: Rect, visible: Rect, notch: f64, covered: bool) -> Rect {
    if !covered {
        return visible;
    }
    let top = if notch > 0.0 { visible.y + visible.h } else { all.y + all.h };
    Rect { h: top - all.y, ..all }
}

/// The keyboards of macOS by the place of their keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Keyboard {
    Ansi,
    Iso,
    /// It has no key at `below_esc`.
    Jis,
}

/// A shortcut as the menus show it; `below_esc` as the key of the keyboard typed on last.
pub fn sign(s: &Shortcut, keyboard: Keyboard) -> String {
    if s.key != BELOW_ESC {
        return crate::palette::shortcut_text(s);
    }
    let key = if keyboard == Keyboard::Iso { "§" } else { "`" };
    crate::palette::shortcut_text(&Shortcut { key: key.into(), shift: false, ..s.clone() })
        .replace(key, &if s.shift { format!("⇧{key}") } else { key.to_string() })
}

/// The virtual key codes of a shortcut's key: two for `below_esc` (10 on European keyboards, 50 on
/// American ones) and for Enter.
pub fn codes(s: &Shortcut) -> Vec<u16> {
    if s.key == BELOW_ESC {
        return vec![10, 50];
    }
    (0..128)
        .filter(|&c| crate::keys::shortcut(c, None, false, false, false, false).is_some_and(|k| k.key == s.key))
        .collect()
}

/// The shortcut of a key pressed in the field of the settings. None: a key Ferma could not ask
/// macOS for (one of the numeric pad, a letter outside the American layout).
pub fn pressed(code: u16, keyboard: Keyboard, (cmd, ctrl, alt, shift): (bool, bool, bool, bool)) -> Option<Shortcut> {
    let below_esc = match keyboard {
        Keyboard::Iso => code == 10,
        Keyboard::Ansi => code == 50,
        Keyboard::Jis => false,
    };
    if below_esc {
        return Some(Shortcut { cmd, ctrl, alt, shift, key: BELOW_ESC.into() });
    }
    crate::keys::shortcut(code, None, cmd, ctrl, alt, shift).filter(|s| codes(s).contains(&code))
}

fn same_mods(a: &Shortcut, b: &Shortcut) -> bool {
    (a.cmd, a.ctrl, a.alt, a.shift) == (b.cmd, b.ctrl, b.alt, b.shift)
}

/// Two shortcuts that one press would mean.
fn same(a: &Shortcut, b: &Shortcut) -> bool {
    same_mods(a, b) && {
        let b = codes(b);
        codes(a).iter().any(|c| b.contains(c))
    }
}

/// A shortcut that macOS uses itself, as it tells it: a key code and the modifiers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct System {
    pub code: u16,
    pub cmd: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
}

/// Why a shortcut cannot call the quick terminal, for the line under the field and the card at the
/// start; None: nothing Ferma knows of uses it. `menu`: the shortcuts of Ferma's menus with the
/// names of their items.
pub fn taken(
    s: &Shortcut,
    keyboard: Keyboard,
    keys: &[(Shortcut, KeyAction)],
    menu: &[(Shortcut, String)],
    system: &[System],
) -> Option<String> {
    let name = sign(s, keyboard);
    if !s.is_global() {
        return Some("Add ⌘, ⌃ or ⌥, or use F1–F12: a plain key would stop typing everywhere.".into());
    }
    // [keys] comes before the menu there as well.
    let bound = keys.iter().rev().find(|(k, _)| same(k, s));
    let menu = menu.iter().find(|(k, _)| same(k, s));
    let ferma = match bound {
        Some((_, KeyAction::Nothing)) => None,
        Some((k, a)) => Some(action_name(a).unwrap_or_else(|| k.id())),
        None => menu.map(|m| m.1.clone()),
    };
    if let Some(what) = ferma {
        return Some(format!("{name} is {what} in Ferma."));
    }
    let codes = codes(s);
    let system = system
        .iter()
        .any(|k| codes.contains(&k.code) && (k.cmd, k.ctrl, k.alt, k.shift) == (s.cmd, s.ctrl, s.alt, s.shift));
    system.then(|| format!("{name} is used by macOS."))
}

/// What `[keys]` binds, in words.
fn action_name(a: &KeyAction) -> Option<String> {
    match a {
        KeyAction::Text(_) => Some("text of your own".into()),
        a => crate::palette::action_name(a),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn q(edge: Edge, length: u8, depth: u8) -> QuickTerminal {
        QuickTerminal { edge, length, depth, ..QuickTerminal::default() }
    }

    #[test]
    fn a_key_pressed_in_the_field_is_the_one_that_will_work() {
        let alt = (false, false, true, false);
        let id = |code, keyboard| pressed(code, keyboard, alt).map(|s| s.id());
        // The key below Esc by its place: § (10) on a European keyboard, ` (50) on an American one.
        assert_eq!(id(10, Keyboard::Iso).as_deref(), Some("alt+below_esc"));
        assert_eq!(id(50, Keyboard::Ansi).as_deref(), Some("alt+below_esc"));
        // On a European one 50 is the key beside the left Shift, on a Japanese one there is none.
        assert_eq!(id(50, Keyboard::Iso).as_deref(), Some("alt+`"));
        assert_eq!(id(10, Keyboard::Jis), None);
        assert_eq!(id(49, Keyboard::Iso).as_deref(), Some("alt+space"));
        assert_eq!(pressed(96, Keyboard::Iso, (false, false, false, false)).unwrap().id(), "f5");
        // 1 of the numeric pad: asked for as "1" it would be the one above the letters.
        assert_eq!(id(83, Keyboard::Iso), None);
        assert_eq!(id(18, Keyboard::Iso).as_deref(), Some("alt+1"));
    }

    fn inside(r: Rect, of: Rect) -> bool {
        r.x >= of.x && r.y >= of.y && r.x + r.w <= of.x + of.w && r.y + r.h <= of.y + of.h
    }

    const EDGES: [Edge; 4] = Edge::ALL;

    #[test]
    fn it_stands_in_the_middle_of_its_edge_and_within_the_free_part() {
        // A screen above and to the right of the main one; a Dock at the bottom of a MacBook.
        for free in [Rect::new(0.0, 74.0, 1728.0, 1010.0), Rect::new(1728.0, 1117.0, 3008.0, 1662.0)] {
            for edge in EDGES {
                for percent in [20, 45, 100] {
                    let r = place(free, &q(edge, percent, percent));
                    assert!(inside(r, free), "{edge:?} {percent}: {r:?} in {free:?}");
                    let (cx, cy) = (free.x + free.w / 2.0, free.y + free.h / 2.0);
                    match edge {
                        Edge::Top => assert_eq!(r.y + r.h, free.y + free.h),
                        Edge::Bottom => assert_eq!(r.y, free.y),
                        Edge::Left => assert_eq!(r.x, free.x),
                        Edge::Right => assert_eq!(r.x + r.w, free.x + free.w),
                    }
                    if lies(edge) {
                        assert!((r.x + r.w / 2.0 - cx).abs() <= 1.0, "{edge:?}: {r:?}");
                    } else {
                        assert!((r.y + r.h / 2.0 - cy).abs() <= 1.0, "{edge:?}: {r:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn width_and_height_are_percents_of_the_free_part_and_never_too_small() {
        let free = Rect::new(0.0, 0.0, 1000.0, 1000.0);
        let r = place(free, &q(Edge::Top, 80, 45));
        assert_eq!((r.w, r.h), (800.0, 450.0));
        let r = place(free, &q(Edge::Left, 80, 45));
        assert_eq!((r.w, r.h), (450.0, 800.0), "length is along the edge");
        let r = place(Rect::new(0.0, 0.0, 900.0, 600.0), &q(Edge::Top, 20, 20));
        assert_eq!((r.w, r.h), LEAST);
        let tiny = Rect::new(0.0, 0.0, 300.0, 100.0);
        assert_eq!(place(tiny, &q(Edge::Top, 20, 20)), tiny, "no larger than the screen");
    }

    #[test]
    fn a_size_read_back_from_the_window_is_the_one_it_was_made_of() {
        for free in [Rect::new(0.0, 74.0, 1728.0, 1010.0), Rect::new(-10.0, 5.0, 3008.0, 1662.0)] {
            for edge in EDGES {
                for (length, depth) in [(80, 45), (33, 67), (100, 100), (20, 20)] {
                    let r = place(free, &q(edge, length, depth));
                    let got = percent(free, edge, r);
                    let near = |a: u8, b: u8| a.abs_diff(b) <= u8::from(b == 20);
                    assert!(near(got.0, length) && near(got.1, depth), "{edge:?} {length} {depth}: {got:?}");
                }
            }
        }
    }

    #[test]
    fn a_side_takes_the_other_along_and_the_wall_stays() {
        let free = Rect::new(0.0, 0.0, 1000.0, 1000.0);
        for edge in EDGES {
            let from = place(free, &q(edge, 50, 50));
            // Away from the wall by 40, the side after (right, upper) out by 30.
            let (dx, dy) = match edge {
                Edge::Top => (30.0, -40.0),
                Edge::Bottom => (30.0, 40.0),
                Edge::Left => (40.0, 30.0),
                Edge::Right => (-40.0, 30.0),
            };
            let r = dragged(free, edge, from, Grip { deep: true, side: 1 }, dx, dy);
            let (length, depth) = if lies(edge) { (r.w, r.h) } else { (r.h, r.w) };
            assert_eq!((length, depth), (560.0, 540.0), "{edge:?}: {r:?}");
            // Only the edge that was taken moves.
            let r = dragged(free, edge, from, Grip { deep: false, side: -1 }, dx, dy);
            let (length, depth) = if lies(edge) { (r.w, r.h) } else { (r.h, r.w) };
            assert_eq!((length, depth), (440.0, 500.0), "{edge:?}: {r:?}");
            // No smaller than the settings take, no larger than the screen.
            let r = dragged(free, edge, from, Grip { deep: true, side: 1 }, 5000.0, 5000.0);
            assert!(inside(r, free), "{edge:?}: {r:?}");
            let r = dragged(free, edge, from, Grip { deep: true, side: 1 }, -5000.0, -5000.0);
            assert!(inside(r, free) && percent(free, edge, r).0 >= 20, "{edge:?}: {r:?}");
        }
    }

    #[test]
    fn the_wall_side_is_no_edge_to_take() {
        let size = (800.0, 400.0);
        let deep = Some(Grip { deep: true, side: 0 });
        assert_eq!(grip(Edge::Top, size, 400.0, 1.0), deep);
        assert_eq!(grip(Edge::Top, size, 400.0, 399.0), None, "the menu bar's side");
        assert_eq!(grip(Edge::Bottom, size, 400.0, 399.0), deep);
        assert_eq!(grip(Edge::Bottom, size, 400.0, 1.0), None);
        assert_eq!(grip(Edge::Left, size, 799.0, 200.0), deep);
        assert_eq!(grip(Edge::Right, size, 1.0, 200.0), deep);
        assert_eq!(grip(Edge::Top, size, 1.0, 200.0), Some(Grip { deep: false, side: -1 }));
        assert_eq!(grip(Edge::Left, size, 400.0, 399.0), Some(Grip { deep: false, side: 1 }));
        assert_eq!(grip(Edge::Top, size, 799.0, 1.0), Some(Grip { deep: true, side: 1 }), "a corner takes both");
        assert_eq!(grip(Edge::Top, size, 400.0, 200.0), None);
    }

    #[test]
    fn corners_at_the_wall_are_straight() {
        assert_eq!(corners(Edge::Top, false), [true, true, false, false]);
        assert_eq!(corners(Edge::Right, false), [true, false, true, false]);
        assert!(EDGES.iter().all(|e| corners(*e, true) == [false; 4]));
    }

    /// The numbers are those macOS 27 gave for a MacBook and a screen beside it.
    #[test]
    fn over_a_full_screen_app_the_room_starts_below_the_notch() {
        let all = Rect::new(0.0, 0.0, 1728.0, 1117.0);
        let visible = Rect::new(0.0, 74.0, 1728.0, 1010.0);
        let app = Rect::new(0.0, 0.0, 1728.0, 1084.0);
        assert!(covers(all, 32.0, app));
        assert!(!covers(all, 32.0, visible), "an ordinary window as large as it gets");
        assert_eq!(free_part(all, visible, 32.0, false), visible);
        assert_eq!(free_part(all, visible, 32.0, true), app);
        let all = Rect::new(1728.0, -575.0, 3008.0, 1692.0);
        let visible = Rect::new(1728.0, -575.0, 3008.0, 1662.0);
        assert!(covers(all, 0.0, all));
        assert!(!covers(all, 0.0, visible), "there is no Dock on this screen: a zoomed window");
        assert!(!covers(all, 0.0, Rect::new(0.0, 0.0, 1728.0, 1117.0)), "of the other screen");
        assert_eq!(free_part(all, visible, 0.0, true), all);
    }

    fn short(t: &str) -> Shortcut {
        Shortcut::parse_global(t).unwrap_or_else(|| Shortcut::parse(t).expect("a shortcut"))
    }

    #[test]
    fn the_key_below_esc_is_told_as_the_keyboard_has_it() {
        let s = short("alt+below_esc");
        assert_eq!(sign(&s, Keyboard::Iso), "⌥§");
        assert_eq!(sign(&s, Keyboard::Ansi), "⌥`");
        assert_eq!(sign(&short("ctrl+shift+below_esc"), Keyboard::Iso), "⌃⇧§");
        assert_eq!(sign(&short("cmd+shift+f5"), Keyboard::Iso), "⇧⌘F5");
    }

    #[test]
    fn both_codes_of_the_key_below_esc_are_asked_for() {
        assert_eq!(codes(&short("alt+below_esc")), [10, 50]);
        assert_eq!(codes(&short("ctrl+space")), [49]);
        assert_eq!(codes(&short("cmd+enter")), [36, 76]);
        assert_eq!(codes(&short("cmd+t")), [17]);
        // Each key the settings take has one, or the shortcut could never come.
        for k in ["f1", "f12", "left", "pageup", "home", "delete", "`", "]", "9", "tab", "escape"] {
            assert!(!codes(&short(&format!("cmd+{k}"))).is_empty(), "{k}");
        }
    }

    #[test]
    fn a_shortcut_in_use_says_what_uses_it() {
        let menu = [(short("cmd+t"), "New Tab".to_string()), (short("cmd+h"), "Hide Ferma".to_string())];
        let system = [System { code: 49, cmd: false, ctrl: true, alt: false, shift: false }];
        let keys = [
            (short("cmd+d"), KeyAction::NewWindow),
            (short("cmd+h"), KeyAction::Nothing),
            (short("alt+`"), KeyAction::Text("a".into())),
        ];
        let why = |t: &str, keys: &[(Shortcut, KeyAction)]| taken(&short(t), Keyboard::Iso, keys, &menu, &system);
        assert_eq!(why("cmd+t", &[]).as_deref(), Some("⌘T is New Tab in Ferma."));
        assert_eq!(why("cmd+d", &keys).as_deref(), Some("⌘D is New Window in Ferma."));
        assert_eq!(why("cmd+h", &keys), None, "[keys] took it from the menu");
        assert_eq!(why("ctrl+space", &[]).as_deref(), Some("⌃Space is used by macOS."));
        assert_eq!(why("ctrl+shift+space", &[]), None);
        assert_eq!(why("alt+below_esc", &[]), None);
        assert_eq!(why("alt+below_esc", &keys).as_deref(), Some("⌥§ is text of your own in Ferma."));
        assert!(why("shift+a", &[]).is_some_and(|w| w.starts_with("Add ⌘")));
        assert_eq!(why("f5", &[]), None);
    }
}
