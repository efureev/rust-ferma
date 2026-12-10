//! The tab bar in the title bar (ADR-0020): where its parts go, in points from the left of
//! the window. No AppKit here: the rules of room are tested on their own.

/// Height of the bar; the window buttons are centred in it.
pub const BAR: f64 = ferma_render::tabbar::BAR;
/// Room the window buttons take on the left (none in full screen).
pub const LIGHTS: f64 = 78.0;
/// Room from the edge without them.
const EDGE: f64 = 8.0;
/// A button of the bar (all sessions, a new tab) and the menu's chevron beside "+".
pub const BUTTON: f64 = 28.0;
pub const MENU: f64 = 16.0;
/// Tabs share the room evenly between these widths (FR-TAB-8).
pub const TAB_MIN: f64 = 104.0;
pub const TAB_MAX: f64 = 240.0;
/// Room kept empty to drag the window by, at the least.
pub const DRAG_MIN: f64 = 40.0;
/// The button that lists the tabs that do not fit ("+3").
pub const OVERFLOW: f64 = 40.0;
/// Room on the right of the info.
const RIGHT: f64 = 12.0;
const GAP: f64 = 6.0;

/// What the bar holds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Input {
    /// Width of the window in points.
    pub width: f64,
    /// The window buttons are there (not in full screen).
    pub lights: bool,
    pub tabs: usize,
    pub active: usize,
    /// Width of the chip of background sessions, when there is one.
    pub chip: Option<f64>,
}

/// A part of the bar: its left and right edge in points.
pub type Span = (f64, f64);

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Geometry {
    /// The button of all sessions; None when the window is too narrow for it.
    pub sessions: Option<Span>,
    /// The tabs shown: their place in the whole list and their span.
    pub tabs: Vec<(usize, Span)>,
    /// The button of the tabs that do not fit, and how many they are.
    pub overflow: Option<(Span, usize)>,
    pub plus: Span,
    pub menu: Span,
    pub chip: Option<Span>,
}

impl Geometry {
    /// The empty part of the bar at `x`: it drags the window, a double click there is the
    /// system's (zoom or minimize).
    pub fn is_empty_at(&self, x: f64) -> bool {
        let inside = |s: Span| x >= s.0 && x < s.1;
        !(self.sessions.is_some_and(inside)
            || self.tabs.iter().any(|t| inside(t.1))
            || self.overflow.is_some_and(|o| inside(o.0))
            || inside(self.plus)
            || inside(self.menu)
            || self.chip.is_some_and(inside))
    }
}

/// Lays the bar out: the tabs share what the buttons, the info and a place to drag the window
/// leave; when even the narrowest do not all fit, as many as fit are shown, the active one
/// among them, and the rest go under a button.
pub fn layout(i: Input) -> Geometry {
    let mut x = if i.lights { LIGHTS } else { EDGE };
    let mut right = (i.width - RIGHT).max(x);
    // The chip gives way first, then the button of all sessions, when that lets every tab show
    // at its narrowest; when not even that is enough, they stay (the tabs that do not fit go
    // under a button anyway), unless one tab with that button would not fit beside them.
    let fixed = BUTTON + MENU + GAP + DRAG_MIN;
    let all = i.tabs.max(1) as f64 * TAB_MIN;
    let least = match i.tabs {
        0 | 1 => TAB_MIN,
        n => (n as f64 * TAB_MIN).min(TAB_MIN + OVERFLOW),
    };
    let room = |chip: bool, sessions: bool| {
        right
            - x
            - fixed
            - if chip { i.chip.map_or(0.0, |w| w + GAP) } else { 0.0 }
            - if sessions { BUTTON + GAP } else { 0.0 }
    };
    let (keep_chip, keep_sessions) = if room(true, true) >= all {
        (true, true)
    } else if room(false, true) >= all {
        (false, true)
    } else if room(false, false) >= all {
        (false, false)
    } else if room(true, true) >= least {
        (true, true)
    } else if room(false, true) >= least {
        (false, true)
    } else {
        (false, false)
    };
    let chip = i.chip.filter(|_| keep_chip).map(|w| {
        let s = (right - w, right);
        right -= w + GAP;
        s
    });
    let sessions = keep_sessions.then(|| {
        let s = (x, x + BUTTON);
        x += BUTTON + GAP;
        s
    });
    let avail = (right - x - fixed).max(0.0);
    let n = i.tabs;
    let mut tabs = Vec::with_capacity(n.min(64));
    let mut overflow = None;
    if n > 0 {
        let (first, fit, w) = if n as f64 * TAB_MIN <= avail {
            (0, n, (avail / n as f64).min(TAB_MAX))
        } else {
            let room = (avail - OVERFLOW).max(0.0);
            let fit = ((room / TAB_MIN).floor() as usize).clamp(1, n);
            let active = i.active.min(n - 1);
            let first = if active < fit { 0 } else { active + 1 - fit };
            (first.min(n - fit), fit, (room / fit as f64).clamp(TAB_MIN.min(room.max(1.0)), TAB_MAX))
        };
        let w = w.floor();
        for k in first..first + fit {
            tabs.push((k, (x, x + w)));
            x += w;
        }
        if fit < n {
            overflow = Some(((x, x + OVERFLOW), n - fit));
            x += OVERFLOW;
        }
    }
    x += GAP;
    let plus = (x, x + BUTTON);
    let menu = (plus.1, plus.1 + MENU);
    Geometry { sessions, tabs, overflow, plus, menu, chip }
}

/// News a tab in the back has for the user until it is shown (ADR-0020): its last command
/// failed, or ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum News {
    Failed,
    Done,
}

/// Watches the commands of tabs for news: a command that ends while its tab is in the back.
#[derive(Clone, Debug, Default)]
pub struct Watch {
    last: std::collections::HashMap<u32, Option<(String, i32, u32)>>,
    news: std::collections::HashMap<u32, News>,
}

impl Watch {
    /// The tabs as they are now: a command ended since the last look, in a tab not in front,
    /// is news; the tab in front has none. Tabs seen for the first time bring none (a window
    /// that opens, a tab that moves in).
    pub fn update(&mut self, tabs: &[crate::draw::Tab], active: u32) {
        self.last.retain(|id, _| tabs.iter().any(|t| t.id == *id));
        self.news.retain(|id, _| *id != active && tabs.iter().any(|t| t.id == *id));
        for t in tabs {
            let before = self.last.insert(t.id, t.last.clone());
            let ended = before.is_some_and(|b| b != t.last);
            if t.id == active || !ended {
                continue;
            }
            match &t.last {
                Some((_, code, _)) if *code != 0 => {
                    self.news.insert(t.id, News::Failed);
                }
                // Any command that ends in a tab in the back: the user started it and went on.
                Some(_) => {
                    self.news.insert(t.id, News::Done);
                }
                None => {}
            }
        }
    }

    pub fn news(&self, id: u32) -> Option<News> {
        self.news.get(&id).copied()
    }
}

/// A tab's mark and its colour from the theme's colours of kinds (`draw::Kind as usize`),
/// the most urgent first: waiting for the user, a program that failed, news, a bell, at
/// work (a command running, or output coming), at rest.
pub fn tab_mark(
    t: &crate::draw::Tab,
    news: Option<News>,
    attention: bool,
    kinds: &[ferma_render::Rgba; 7],
) -> (&'static str, ferma_render::Rgba) {
    use crate::draw::Kind;
    use ferma_proto::Status;
    let k = |kind: Kind| kinds[kind as usize];
    match t.status {
        Status::Waiting => ("◆", k(Kind::Warning)),
        Status::Exited if t.exit_code != 0 => ("▲", k(Kind::Error)),
        _ if news == Some(News::Failed) => ("▲", k(Kind::Error)),
        _ if attention => ("●", k(Kind::Security)),
        _ if news == Some(News::Done) => ("✓", k(Kind::Done)),
        Status::TurnDone => ("✓", k(Kind::Done)),
        // A command runs (the shell's marks say so): at work, output or none (`sleep`).
        _ if t.running.is_some() => ("●", k(Kind::Progress)),
        Status::Working => ("●", k(Kind::Progress)),
        Status::Exited => ("■", k(Kind::Info)),
        Status::Idle => ("○", k(Kind::Info)),
        Status::Unknown => (" ", k(Kind::Info)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab(id: u32, last: Option<(&str, i32, u32)>) -> crate::draw::Tab {
        crate::draw::Tab { id, last: last.map(|(n, c, ms)| (n.to_string(), c, ms)), ..Default::default() }
    }

    #[test]
    fn a_command_that_ends_in_a_tab_in_the_back_is_news_until_it_is_shown() {
        // ADR-0020: ▲ for a failed command, ✓ for a long one, in a tab not in front.
        let mut w = Watch::default();
        w.update(&[tab(1, None), tab(2, None), tab(3, Some(("make", 2, 50)))], 1);
        assert_eq!(w.news(3), None, "seen for the first time: no news");
        w.update(&[tab(1, None), tab(2, Some(("cargo", 101, 900))), tab(3, Some(("sleep", 0, 12_000)))], 1);
        assert_eq!((w.news(2), w.news(3)), (Some(News::Failed), Some(News::Done)));
        w.update(
            &[tab(1, Some(("ls", 1, 3))), tab(2, Some(("cargo", 101, 900))), tab(3, Some(("sleep", 0, 12_000)))],
            1,
        );
        assert_eq!(w.news(1), None, "the tab in front has none");
        assert_eq!(w.news(2), Some(News::Failed), "news stays until the tab is shown");
        w.update(&[tab(1, None), tab(2, Some(("cargo", 101, 900))), tab(3, Some(("ls", 0, 4)))], 2);
        assert_eq!(w.news(2), None, "shown: gone");
        assert_eq!(w.news(3), Some(News::Done), "a short command after it leaves the news");
        // The owner: `sleep 6` in a tab in the back showed no ✓; no length makes a command news,
        // its end in a tab in the back does.
        w.update(&[tab(1, None), tab(2, Some(("sleep", 0, 6_000))), tab(3, Some(("ls", 0, 4)))], 1);
        assert_eq!(w.news(2), Some(News::Done));
        // Shown (its news gone), then in the back again: a command of 3 ms is news too.
        w.update(&[tab(1, None), tab(2, Some(("sleep", 0, 6_000))), tab(3, Some(("ls", 0, 4)))], 2);
        assert_eq!(w.news(2), None);
        w.update(&[tab(1, None), tab(2, Some(("true", 0, 3))), tab(3, Some(("ls", 0, 4)))], 1);
        assert_eq!(w.news(2), Some(News::Done), "a command of 3 ms too");
    }

    #[test]
    fn the_most_urgent_mark_wins() {
        use ferma_proto::Status;
        let kinds = [ferma_render::Rgba::rgb(1, 1, 1); 7];
        let waiting = crate::draw::Tab { status: Status::Waiting, ..tab(1, None) };
        assert_eq!(tab_mark(&waiting, Some(News::Failed), true, &kinds).0, "◆");
        let working = crate::draw::Tab { status: Status::Working, ..tab(1, None) };
        assert_eq!(tab_mark(&working, Some(News::Failed), true, &kinds).0, "▲");
        assert_eq!(tab_mark(&working, None, true, &kinds).0, "●");
        assert_eq!(tab_mark(&working, Some(News::Done), false, &kinds).0, "✓");
        let idle = crate::draw::Tab { status: Status::Idle, ..tab(1, None) };
        assert_eq!(tab_mark(&idle, None, false, &kinds).0, "○");
        // The owner: `sleep` prints nothing, its tab went ● and ○ by turns; the shell's marks
        // say a command runs.
        let sleeping = crate::draw::Tab { running: Some(("sleep".into(), std::time::Instant::now())), ..idle };
        assert_eq!(tab_mark(&sleeping, None, false, &kinds).0, "●");
    }

    fn input(width: f64, tabs: usize, active: usize) -> Input {
        Input { width, lights: true, tabs, active, chip: Some(110.0) }
    }

    #[test]
    fn tabs_share_the_room_and_leave_a_place_to_drag_the_window() {
        // FR-TAB-8, ADR-0020.
        let g = layout(input(960.0, 3, 0));
        assert_eq!(g.tabs.len(), 3);
        let widths: Vec<f64> = g.tabs.iter().map(|t| t.1.1 - t.1.0).collect();
        assert!(widths.iter().all(|w| *w == widths[0] && *w >= TAB_MIN && *w <= TAB_MAX), "{widths:?}");
        assert!(g.tabs[0].1.0 >= LIGHTS, "after the window buttons");
        let chip = g.chip.expect("the chip fits");
        assert_eq!(chip.1, 960.0 - RIGHT, "the chip ends at the right edge, inside the margin");
        assert!(g.menu.1 + DRAG_MIN <= chip.0, "a place to drag between the buttons and the chip");
        assert!(g.is_empty_at(g.menu.1 + 1.0) && !g.is_empty_at(g.tabs[1].1.0 + 1.0));
        assert!(g.sessions.is_some_and(|s| s.0 == LIGHTS));
    }

    #[test]
    fn one_tab_is_no_wider_than_the_widest() {
        let g = layout(input(1600.0, 1, 0));
        assert_eq!(g.tabs[0].1.1 - g.tabs[0].1.0, TAB_MAX);
    }

    #[test]
    fn too_many_tabs_keep_the_active_one_and_list_the_rest() {
        // FR-TAB-8: the active tab stays visible.
        for active in [0, 7, 19] {
            let g = layout(input(960.0, 20, active));
            assert!(g.tabs.iter().any(|t| t.0 == active), "active {active}: {:?}", g.tabs);
            let (_, hidden) = g.overflow.expect("a button for the rest");
            assert_eq!(hidden + g.tabs.len(), 20);
            assert!(g.tabs.iter().all(|t| t.1.1 - t.1.0 >= TAB_MIN));
            let end = g.chip.map_or(960.0, |c| c.0);
            assert!(g.menu.1 <= end, "nothing over the chip");
        }
    }

    #[test]
    fn a_narrow_window_gives_up_the_chip_then_the_sessions_button() {
        let wide = layout(input(960.0, 2, 0));
        assert!(wide.chip.is_some() && wide.sessions.is_some());
        let narrow = layout(input(380.0, 2, 1));
        assert!(narrow.chip.is_none(), "{narrow:?}");
        let narrowest = layout(Input { width: 320.0, ..input(320.0, 2, 1) });
        assert!(narrowest.sessions.is_none());
        assert!(narrowest.tabs.iter().any(|t| t.0 == 1), "the active tab still shows");
        assert!(narrowest.menu.1 <= 320.0);
    }

    #[test]
    fn a_narrow_window_gives_up_the_chip_before_a_tab() {
        // ADR-0020, review: with the chip three of five tabs showed, without it all five fit.
        let g = layout(Input { width: 756.0, lights: true, tabs: 5, active: 0, chip: Some(110.0) });
        assert_eq!((g.tabs.len(), g.overflow, g.chip), (5, None, None), "{g:?}");
        let g = layout(Input { width: 400.0, lights: true, tabs: 2, active: 1, chip: None });
        assert_eq!((g.tabs.len(), g.overflow), (2, None), "the sessions button gives way: {g:?}");
        // Many tabs in a wide window: hiding the chip would not show them all; it stays.
        let g = layout(Input { width: 1400.0, lights: true, tabs: 30, active: 0, chip: Some(110.0) });
        assert!(g.chip.is_some() && g.sessions.is_some() && g.overflow.is_some(), "{g:?}");
    }

    #[test]
    fn full_screen_starts_at_the_edge() {
        let g = layout(Input { lights: false, ..input(960.0, 2, 0) });
        assert!(g.sessions.is_some_and(|s| s.0 < 20.0));
    }
}
