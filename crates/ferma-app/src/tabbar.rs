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
/// FR-TAB-15: a pinned tab is as wide as its name between these.
pub const PIN_MIN: f64 = 80.0;
pub const PIN_MAX: f64 = 160.0;
/// Where room is short every pinned tab but the one in front is no wider than this.
pub const PIN_TIGHT: f64 = 88.0;
/// The gap between the pinned tabs and the others.
pub const PIN_GAP: f64 = 9.0;
/// The pin of the quick terminal without its words (FR-WIN-11).
pub const KEEP: f64 = 24.0;
/// Room on the right of the info.
const RIGHT: f64 = 12.0;
const GAP: f64 = 6.0;

/// The width of a pinned tab whose title takes `title` points in the heavier font (the tab in
/// front has it: coming in front changes no width), after the sign of its agent when it has one.
pub fn pin_width(title: f64, agent: bool) -> f64 {
    let parts = ferma_render::tabbar::PIN_PARTS + if agent { ferma_render::tabbar::AGENT_ROOM } else { 0.0 };
    (title + parts).ceil().clamp(PIN_MIN, PIN_MAX)
}

/// What the bar holds.
#[derive(Clone, Debug, PartialEq)]
pub struct Input {
    /// Width of the window in points.
    pub width: f64,
    /// The window buttons are there (not in full screen).
    pub lights: bool,
    /// All the tabs, the pinned ones first.
    pub tabs: usize,
    /// The widths of the pinned ones (`pin_width`).
    pub pinned: Vec<f64>,
    pub active: usize,
    /// Width of the chip of background sessions, when there is one.
    pub chip: Option<f64>,
    /// FR-AG-13: width of the mark of the account's limit, when there is one: left of the chip,
    /// and it gives way with it.
    pub limit: Option<f64>,
    /// FR-WIN-11: the pin of the quick terminal at the right end: its width with the words beside
    /// it. The words give way first, the pin stays.
    pub keep: Option<f64>,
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
    pub limit: Option<Span>,
    /// The pin of the quick terminal, and whether its words fit beside it.
    pub keep: Option<(Span, bool)>,
}

impl Geometry {
    /// FR-TAB-15: the gap between the pinned tabs and the others, when both show.
    pub fn border(&self) -> Option<Span> {
        self.tabs.windows(2).map(|w| (w[0].1.1, w[1].1.0)).find(|s| s.1 - s.0 > 0.5)
    }

    /// The empty part of the bar at `x`: it drags the window, a double click there is the
    /// system's (zoom or minimize).
    pub fn is_empty_at(&self, x: f64) -> bool {
        let inside = |s: Span| x >= s.0 && x < s.1;
        !(self.sessions.is_some_and(inside)
            || self.tabs.iter().any(|t| inside(t.1))
            || self.overflow.is_some_and(|o| inside(o.0))
            || inside(self.plus)
            || inside(self.menu)
            || self.chip.is_some_and(inside)
            || self.keep.is_some_and(|k| inside(k.0)))
    }
}

/// Lays the bar out: the pinned tabs first, as wide as their names, then the others, which
/// share what the buttons, the info and a place to drag the window leave; when even the
/// narrowest do not all fit, as many as fit are shown, the active one among them, and the rest
/// go under a button.
pub fn layout(i: Input) -> Geometry {
    let mut x = if i.lights { LIGHTS } else { EDGE };
    let mut right = (i.width - RIGHT).max(x);
    let n = i.tabs;
    let p = i.pinned.len().min(n);
    let others = n - p;
    let active = i.active.min(n.saturating_sub(1));
    // A pinned tab where room is short.
    let tight = |k: usize| if k == active { i.pinned[k] } else { i.pinned[k].min(PIN_TIGHT) };
    let split = if p > 0 && others > 0 { PIN_GAP } else { 0.0 };
    // The chip gives way first, then the button of all sessions, when that lets every tab show
    // at its narrowest; when not even that is enough, they stay (the tabs that do not fit go
    // under a button anyway), unless one tab with that button would not fit beside them.
    let fixed = BUTTON + MENU + GAP + DRAG_MIN;
    let all = if n == 0 { TAB_MIN } else { (0..p).map(tight).sum::<f64>() + split + others as f64 * TAB_MIN };
    let one = if active < p { tight(active) } else { TAB_MIN };
    let least = if n < 2 { one } else { all.min(one + OVERFLOW) };
    let keep = i.keep.map(|w| {
        let words = right - x - fixed - (BUTTON + GAP) - i.limit.map_or(0.0, |w| w + GAP) - (w + GAP) >= all;
        let s = (right - if words { w } else { KEEP }, right);
        right = s.0 - GAP;
        (s, words)
    });
    let room = |chip: bool, sessions: bool| {
        right
            - x
            - fixed
            - if chip { i.chip.map_or(0.0, |w| w + GAP) + i.limit.map_or(0.0, |w| w + GAP) } else { 0.0 }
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
    let limit = i.limit.filter(|_| keep_chip).map(|w| {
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
    let mut tabs = Vec::with_capacity(n.min(64));
    let mut overflow = None;
    if n > 0 {
        // The pinned ones take what the others do not need at their widest, and half of the room
        // at the most when they need it all.
        let wide: f64 = i.pinned[..p].iter().sum();
        let spare = avail - split - others as f64 * TAB_MAX;
        let cap = if others > 0 { (avail / 2.0).max(spare) } else { avail };
        let roomy = wide <= cap && wide + split + others as f64 * TAB_MIN <= avail;
        let width = |k: usize| if roomy { i.pinned[k] } else { tight(k) };
        let taken = (0..p).map(width).sum::<f64>() + split;
        let (pins, rest, w) = if taken + others as f64 * TAB_MIN <= avail {
            (0..p, p..n, if others > 0 { ((avail - taken) / others as f64).min(TAB_MAX) } else { 0.0 })
        } else {
            let room = (avail - OVERFLOW).max(0.0);
            let for_pins = if others > 0 { (room / 2.0).max(room - split - others as f64 * TAB_MIN) } else { room };
            // The one in front gives way too when the window is hardly wider than it.
            let tight = |k: usize| tight(k).min(room.max(1.0));
            // From the first pinned one, or the last that fit up to the one in front.
            let fit = |from: usize| {
                let mut sum = 0.0;
                (from..p)
                    .take_while(|&k| {
                        sum += tight(k);
                        sum <= for_pins
                    })
                    .count()
            };
            let mut from = 0;
            while active < p && active >= from + fit(from).max(1) {
                from += 1;
            }
            let shown = if active < p { fit(from).max(1) } else { fit(from) };
            let pins = from..(from + shown).min(p);
            let taken = pins.clone().map(tight).sum::<f64>() + if pins.is_empty() { 0.0 } else { split };
            let left = (room - taken).max(0.0);
            // One of the others at least when the tab in front is one, or no pinned one shows.
            let least = usize::from(others > 0 && (active >= p || pins.is_empty()));
            let fit = ((left / TAB_MIN).floor() as usize).clamp(least, others);
            let at = active.saturating_sub(p);
            let first = if active < p || at < fit { 0 } else { at + 1 - fit };
            let first = p + first.min(others - fit);
            let w = if fit > 0 { (left / fit as f64).clamp(TAB_MIN.min(left.max(1.0)), TAB_MAX) } else { 0.0 };
            (pins, first..first + fit, w)
        };
        let shown = pins.len() + rest.len();
        let gap = !pins.is_empty() && !rest.is_empty();
        let room = (avail - OVERFLOW).max(1.0);
        for k in pins {
            let w = if shown == n { width(k) } else { tight(k).min(room) };
            tabs.push((k, (x, x + w)));
            x += w;
        }
        if gap {
            x += PIN_GAP;
        }
        let w = w.floor();
        for k in rest {
            tabs.push((k, (x, x + w)));
            x += w;
        }
        if shown < n {
            overflow = Some(((x, x + OVERFLOW), n - shown));
            x += OVERFLOW;
        }
    }
    x += GAP;
    let plus = (x, x + BUTTON);
    let menu = (plus.1, plus.1 + MENU);
    Geometry { sessions, tabs, overflow, plus, menu, chip, limit, keep }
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

/// FR-AG-12: the line about a tab's agent: what it asks while it asks, otherwise what it is doing,
/// with how long that has run from a minute on ("cargo test · 2m"). Empty when there is nothing.
pub fn agent_line(t: &crate::draw::Tab, now: std::time::Instant) -> String {
    if t.status == ferma_proto::Status::Asking && !t.asks.is_empty() {
        return t.asks.clone();
    }
    match t.doing_since.map(|since| now.saturating_duration_since(since).as_secs() / 60) {
        _ if t.doing.is_empty() => String::new(),
        Some(m @ 1..60) => format!("{} · {m}m", t.doing),
        Some(m @ 60..) => format!("{} · {}h {}m", t.doing, m / 60, m % 60),
        _ => t.doing.clone(),
    }
}

/// The line under a tab's title: that of its agent, and while there is none, the agent's own title
/// when the user named the tab (FR-TAB-5). A pinned tab has no room for it.
pub fn second_line(t: &crate::draw::Tab, now: std::time::Instant) -> String {
    if t.pinned {
        return String::new();
    }
    let line = agent_line(t, now);
    if line.is_empty() { t.topic.clone() } else { line }
}

/// FR-TAB-12: what goes on in a tab, as the list of tabs tells it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Now {
    /// What an agent asks or does, that a tab waits, the command that runs, or the last one and how
    /// it ended; each with how urgent it is.
    pub what: Vec<(String, Level)>,
    /// How far the command is (FR-TAB-17).
    pub progress: Option<(String, Level)>,
    /// How long that has run, or took; empty for none.
    pub time: String,
}

impl Now {
    /// All of it, in the order it is told.
    pub fn parts(&self) -> impl Iterator<Item = (&str, Level)> {
        let time = (!self.time.is_empty()).then_some((self.time.as_str(), Level::Calm));
        self.what.iter().chain(&self.progress).map(|(s, lv)| (s.as_str(), *lv)).chain(time)
    }
}

pub fn going_on(t: &crate::draw::Tab, now: std::time::Instant) -> Now {
    use ferma_proto::{Progress, Status};
    let calm = |s: &str| (s.to_string(), Level::Calm);
    let since = |at: std::time::Instant| crate::status::running_time(now.saturating_duration_since(at));
    let only = |what: (String, Level)| Now { what: vec![what], ..Default::default() };
    let exit = |code: i32| (code != 0).then(|| (format!("exit {code}"), Level::Bad));
    if t.asleep {
        return only(calm("Asleep"));
    }
    match t.status {
        Status::Asking => {
            let asks = if t.asks.is_empty() { "Needs your answer" } else { &t.asks };
            return only((asks.to_string(), Level::Warn));
        }
        Status::Waiting => return only(("Waiting for input".into(), Level::Warn)),
        Status::Exited => {
            let what = std::iter::once(calm("Ended")).chain(exit(t.exit_code)).collect();
            return Now { what, ..Default::default() };
        }
        _ if !t.doing.is_empty() => {
            return Now { time: t.doing_since.map(since).unwrap_or_default(), ..only(calm(&t.doing)) };
        }
        Status::TurnDone => return only(calm("Turn done")),
        _ => {}
    }
    let progress = match t.progress {
        Progress::Share(p) => Some((format!("{p}%"), Level::Calm)),
        Progress::Error(p) => Some((format!("failed at {p}%"), Level::Bad)),
        Progress::Paused(p) => Some((format!("paused at {p}%"), Level::Warn)),
        Progress::None | Progress::Busy => None,
    };
    if let Some((name, at)) = &t.running {
        // The agent's own title says more than its name, when the tab's is the user's (FR-TAB-5).
        if !t.topic.is_empty() {
            return only(calm(&t.topic));
        }
        let name = if name.is_empty() { "Running" } else { name };
        return Now { progress, time: since(*at), ..only(calm(name)) };
    }
    match &t.last {
        // The shell tells where commands start and end, and none runs: it is at its prompt, though
        // it may have printed that a moment ago. One that ended well and has no name says nothing.
        Some((name, code, ms)) if !name.is_empty() || *code != 0 => {
            let what = (!name.is_empty()).then(|| calm(name)).into_iter().chain(exit(*code)).collect();
            Now { what, progress: None, time: crate::status::took(*ms) }
        }
        Some(_) => Now::default(),
        // A shell that does not tell its commands: what the tab itself shows.
        None if !t.topic.is_empty() => only(calm(&t.topic)),
        None if t.status == Status::Working => Now { progress, ..only(calm("Working")) },
        None => Now { progress, ..Default::default() },
    }
}

/// FR-AG-12: when the line of a tab changes by itself: its time, at the next whole minute. None
/// while nothing runs.
pub fn agent_tick(t: &crate::draw::Tab, now: std::time::Instant) -> Option<std::time::Duration> {
    let since = t.doing_since.filter(|_| !t.doing.is_empty())?;
    if t.status == ferma_proto::Status::Asking && !t.asks.is_empty() {
        return None;
    }
    let run = now.saturating_duration_since(since);
    Some(std::time::Duration::from_secs((run.as_secs() / 60 + 1) * 60).saturating_sub(run))
}

/// FR-AG-13: how urgent a share is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Level {
    Calm,
    Warn,
    Bad,
}

/// A share yellow from `warn` on, red from 90.
pub fn level(share: u8, warn: u8) -> Level {
    if share >= 90 {
        Level::Bad
    } else if share >= warn {
        Level::Warn
    } else {
        Level::Calm
    }
}

/// FR-AG-13: from this share of its context on a tab shows it, in place of its number.
pub const CONTEXT_SHOWN: u8 = 70;
/// FR-AG-13: from this share of the account's limit on the bar shows it; yellow from 70.
pub const LIMIT_SHOWN: u8 = 50;

/// FR-AG-13: the share of its agent's context a tab shows in place of its number, from 70% on.
pub fn context_meter(t: &crate::draw::Tab) -> Option<(String, Level)> {
    t.agent?;
    let c = t.context.filter(|&c| c >= CONTEXT_SHOWN)?;
    Some((format!("{c}%"), level(c, CONTEXT_SHOWN)))
}

/// FR-AG-13: the account's limits that still hold at `now` (Unix seconds): their name, share and
/// when they reset (0: not told), the five hours first.
pub fn limits_now(l: &ferma_proto::Limits, now: u64) -> Vec<(&'static str, u8, u64)> {
    [("5h", l.five_hours), ("7d", l.seven_days)]
        .into_iter()
        .filter_map(|(name, x)| x.map(|(share, resets)| (name, share, resets)))
        .filter(|&(_, _, resets)| resets == 0 || resets > now)
        .collect()
}

/// FR-AG-13: the mark of the account's limit at the end of the bar: the fuller one, from 50% on;
/// from 90% on with the time it resets (`clock`). One told a while ago (`as_of`, 0: it is as of now)
/// says when, and alarms nobody: it may have been reset since.
pub fn limit_mark(
    l: &ferma_proto::Limits,
    as_of: u64,
    now: u64,
    clock: impl Fn(u64) -> String,
) -> Option<(String, Level)> {
    let (name, share, resets) = limits_now(l, now).into_iter().max_by_key(|l| l.1).filter(|l| l.1 >= LIMIT_SHOWN)?;
    if as_of > 0 {
        return Some((format!("{name} {share}% as of {}", clock(as_of)), Level::Calm));
    }
    let lv = level(share, 70);
    let mut text = format!("{name} {share}%");
    if lv == Level::Bad && resets > 0 {
        text.push_str(&format!(" · {}", clock(resets)));
    }
    Some((text, lv))
}

/// FR-AG-13: the account's limits that still hold, as the session line and the list of tabs say them:
/// "5h 74% until 16:40" from 70% on, the rest bare; those told a while ago (`as_of`) with that time.
pub fn limit_texts(
    l: &ferma_proto::Limits,
    as_of: u64,
    now: u64,
    clock: impl Fn(u64) -> String,
) -> Vec<(String, Level)> {
    let mut all: Vec<(String, Level)> = limits_now(l, now)
        .into_iter()
        .map(|(name, share, resets)| {
            let lv = if as_of > 0 { Level::Calm } else { level(share, 70) };
            let until =
                if lv != Level::Calm && resets > 0 { format!(" until {}", clock(resets)) } else { String::new() };
            (format!("{name} {share}%{until}"), lv)
        })
        .collect();
    // Once for all of them: they were told together.
    if let Some((text, _)) = all.last_mut().filter(|_| as_of > 0) {
        text.push_str(&format!(" as of {}", clock(as_of)));
    }
    all
}

/// FR-AG-13: when what the account's limits show changes by themselves: the next reset, in seconds
/// from `now`.
pub fn limit_tick(l: &ferma_proto::Limits, now: u64) -> Option<std::time::Duration> {
    limits_now(l, now).into_iter().filter(|l| l.2 > 0).map(|l| std::time::Duration::from_secs(l.2 - now)).min()
}

/// A tab's mark and its colour from the theme's colours of kinds (`draw::Kind as usize`),
/// the most urgent first: an agent that asks, one that waits for the user, a program that failed, news, a bell, at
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
    // FR-SES-12: no program, so nothing of one.
    if t.asleep {
        return (ferma_render::tabbar::ASLEEP, k(Kind::Info));
    }
    match t.status {
        // It stands still until it is answered; one that waits has finished or rang.
        Status::Asking => (ferma_render::tabbar::ASKS, k(Kind::Warning)),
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

/// FR-TAB-18: the sign of an agent and its inks: the colours of its maker, or the text's where the
/// mark is black and white. One colour goes as far toward the text as it takes to read as a sign
/// (WCAG 1.4.11, 3:1) on the grounds a tab has; of several one is enough, and they stay.
pub fn agent_sign(
    agent: ferma_proto::Agent,
    t: &crate::theme::Theme,
) -> (ferma_render::tabbar::AgentSign, Vec<ferma_render::Rgba>) {
    sign_in(agent, t.bar_text, |ink| crate::theme::sign_color(t, ink))
}

/// The same in the list of tabs, on the `ground` of its card or of a chosen row.
pub fn agent_sign_on_card(
    agent: ferma_proto::Agent,
    t: &crate::theme::Theme,
    ground: ferma_render::Rgba,
) -> (ferma_render::tabbar::AgentSign, Vec<ferma_render::Rgba>) {
    sign_in(agent, t.notice_title, |ink| crate::theme::card_color(t, ground, ink, 3.0))
}

fn sign_in(
    agent: ferma_proto::Agent,
    text: ferma_render::Rgba,
    fit: impl Fn(ferma_render::Rgba) -> ferma_render::Rgba,
) -> (ferma_render::tabbar::AgentSign, Vec<ferma_render::Rgba>) {
    use ferma_proto::Agent;
    use ferma_render::{Rgba, tabbar::AgentSign};
    let c = |v: u32| Rgba::rgb((v >> 16) as u8, (v >> 8) as u8, v as u8);
    let (sign, inks) = match agent {
        Agent::Claude => (AgentSign::Claude, vec![c(0xd97757)]),
        Agent::Codex => (AgentSign::Codex, vec![text]),
        Agent::OpenCode => (AgentSign::OpenCode, vec![text]),
        Agent::Copilot => (AgentSign::Copilot, vec![text]),
        Agent::Gemini => (AgentSign::Gemini, vec![c(0x217bfe), c(0x8f7ee6), c(0xf0506e)]),
        Agent::Antigravity => (AgentSign::Antigravity, vec![c(0xfc5b3d), c(0xf2a33a), c(0x4fae7a), c(0x3186ff)]),
        Agent::Cursor => (AgentSign::Cursor, vec![text]),
        Agent::Qwen => (AgentSign::Qwen, vec![c(0x082dff)]),
        Agent::Kimi => (AgentSign::Kimi, vec![text, c(0x1783ff)]),
        Agent::Grok => (AgentSign::Grok, vec![text]),
    };
    let fitted: Vec<Rgba> = inks.iter().map(|&i| fit(i)).collect();
    let as_they_are = inks.len() > 1 && inks.iter().zip(&fitted).any(|(a, b)| a == b);
    (sign, if as_they_are { inks } else { fitted })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab(id: u32, last: Option<(&str, i32, u32)>) -> crate::draw::Tab {
        crate::draw::Tab { id, last: last.map(|(n, c, ms)| (n.to_string(), c, ms)), ..Default::default() }
    }

    #[test]
    fn the_list_tells_what_goes_on_in_a_tab() {
        // FR-TAB-12.
        use crate::draw::Tab;
        use ferma_proto::{Progress, Status};
        use std::time::{Duration, Instant};
        let now = Instant::now();
        let ago = |s: u64| now.checked_sub(Duration::from_secs(s)).unwrap();
        let told = |t: &Tab| {
            let all: Vec<String> = going_on(t, now)
                .parts()
                .map(|(s, lv)| match lv {
                    Level::Calm => s.to_string(),
                    Level::Warn => format!("{s}?"),
                    Level::Bad => format!("{s}!"),
                })
                .collect();
            all.join(" · ")
        };
        let running = Some(("docker".to_string(), ago(75)));
        let at = |status| Tab { status, running: running.clone(), ..tab(1, Some(("make", 2, 48_000))) };
        assert_eq!(told(&at(Status::Idle)), "docker · 1 min", "what runs, not what ran before");
        assert_eq!(told(&Tab { progress: Progress::Share(64), ..at(Status::Working) }), "docker · 64% · 1 min");
        assert_eq!(
            told(&Tab { progress: Progress::Error(64), ..at(Status::Working) }),
            "docker · failed at 64%! · 1 min"
        );
        assert_eq!(
            told(&Tab { progress: Progress::Paused(64), ..at(Status::Idle) }),
            "docker · paused at 64%? · 1 min"
        );
        assert_eq!(told(&Tab { running: Some((String::new(), ago(4))), ..at(Status::Idle) }), "Running · 4 s");
        assert_eq!(told(&Tab { running: None, ..at(Status::Idle) }), "make · exit 2! · 48 s");
        assert_eq!(told(&tab(1, Some(("git", 0, 3_000)))), "git · 3.0 s");
        assert_eq!(told(&tab(1, Some(("", 1, 3_000)))), "exit 1! · 3.0 s");
        assert_eq!(told(&tab(1, Some(("", 0, 3_000)))), "", "nothing to say");
        assert_eq!(told(&tab(1, None)), "");
        assert_eq!(
            told(&Tab { running: None, ..at(Status::Working) }),
            "make · exit 2! · 48 s",
            "it printed its prompt"
        );
        assert_eq!(told(&Tab { status: Status::Working, ..tab(1, None) }), "Working", "a shell without marks");
        let bare = |status| Tab { status, progress: Progress::Share(64), ..tab(1, None) };
        assert_eq!(told(&bare(Status::Working)), "Working · 64%");
        assert_eq!(told(&bare(Status::Idle)), "64%", "as the line of progress on the tab");
        assert_eq!(told(&Tab { topic: "Fix the limit".into(), ..bare(Status::Idle) }), "Fix the limit");
        // Of an agent: what it asks or does comes before the program itself.
        let doing = |status| Tab { doing: "cargo test".into(), doing_since: Some(ago(130)), ..at(status) };
        assert_eq!(told(&doing(Status::Working)), "cargo test · 2 min");
        assert_eq!(told(&Tab { doing_since: None, ..doing(Status::Working) }), "cargo test");
        assert_eq!(told(&Tab { asks: "Allow Bash: make".into(), ..doing(Status::Asking) }), "Allow Bash: make?");
        assert_eq!(told(&doing(Status::Asking)), "Needs your answer?", "asked by a hook that does not say what");
        assert_eq!(told(&at(Status::Waiting)), "Waiting for input?");
        assert_eq!(told(&at(Status::TurnDone)), "Turn done");
        assert_eq!(told(&Tab { topic: "Fix the limit".into(), ..at(Status::Working) }), "Fix the limit");
        assert_eq!(told(&at(Status::Exited)), "Ended");
        assert_eq!(told(&Tab { exit_code: 9, ..at(Status::Exited) }), "Ended · exit 9!");
        assert_eq!(told(&Tab { asleep: true, ..at(Status::Idle) }), "Asleep");
    }

    #[test]
    fn the_line_of_an_agent_tells_its_time_from_a_minute_on_and_what_it_asks() {
        // FR-AG-12.
        use std::time::{Duration, Instant};
        let now = Instant::now();
        let ago = |s: u64| now.checked_sub(Duration::from_secs(s));
        let doing = |since| crate::draw::Tab { doing: "cargo test".into(), doing_since: since, ..tab(1, None) };
        assert_eq!(agent_line(&tab(1, None), now), "");
        assert_eq!(agent_line(&doing(ago(59)), now), "cargo test");
        assert_eq!(agent_line(&doing(ago(61)), now), "cargo test · 1m");
        assert_eq!(agent_line(&doing(ago(3725)), now), "cargo test · 1h 2m");
        assert_eq!(agent_line(&doing(None), now), "cargo test", "it ended: no time");
        // The next change: the next whole minute; none for a call that ended.
        assert_eq!(agent_tick(&doing(ago(59)), now), Some(Duration::from_secs(1)));
        assert_eq!(agent_tick(&doing(ago(61)), now), Some(Duration::from_secs(59)));
        assert_eq!(agent_tick(&doing(None), now), None);
        assert_eq!(agent_tick(&tab(1, None), now), None);
        // While it asks: what it asks, and no time goes on.
        let asking = crate::draw::Tab {
            status: ferma_proto::Status::Asking,
            asks: "Allow Bash: rm -rf x".into(),
            ..doing(ago(300))
        };
        assert_eq!(agent_line(&asking, now), "Allow Bash: rm -rf x");
        assert_eq!(agent_tick(&asking, now), None);
        // FR-TAB-5: in a tab the user named, the agent's title while there is nothing of these.
        let named = |t| crate::draw::Tab { topic: "Fix the build".into(), ..t };
        assert_eq!(second_line(&named(tab(1, None)), now), "Fix the build");
        assert_eq!(second_line(&named(doing(None)), now), "cargo test");
        assert_eq!(second_line(&named(asking), now), "Allow Bash: rm -rf x");
        assert_eq!(second_line(&crate::draw::Tab { pinned: true, ..named(tab(1, None)) }, now), "");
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
        let asking = crate::draw::Tab { status: Status::Asking, ..tab(1, None) };
        assert_eq!(tab_mark(&asking, Some(News::Failed), true, &kinds).0, ferma_render::tabbar::ASKS);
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
        Input { width, lights: true, tabs, pinned: Vec::new(), active, chip: Some(110.0), limit: None, keep: None }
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
        let g = layout(Input { width: 756.0, ..input(756.0, 5, 0) });
        assert_eq!((g.tabs.len(), g.overflow, g.chip), (5, None, None), "{g:?}");
        let g = layout(Input { chip: None, ..input(400.0, 2, 1) });
        assert_eq!((g.tabs.len(), g.overflow), (2, None), "the sessions button gives way: {g:?}");
        // Many tabs in a wide window: hiding the chip would not show them all; it stays.
        let g = layout(input(1400.0, 30, 0));
        assert!(g.chip.is_some() && g.sessions.is_some() && g.overflow.is_some(), "{g:?}");
    }

    fn pinned(width: f64, pinned: &[f64], others: usize, active: usize) -> Input {
        Input { pinned: pinned.to_vec(), chip: None, ..input(width, pinned.len() + others, active) }
    }

    fn widths(g: &Geometry) -> Vec<f64> {
        g.tabs.iter().map(|t| t.1.1 - t.1.0).collect()
    }

    /// What holds for any bar: every tab is shown or counted, in order, side by side, the one in
    /// front among them, and nothing lies over the buttons.
    #[test]
    fn what_an_agent_tells_shows_from_its_thresholds() {
        // FR-AG-13: the context from 70% (yellow), 90% red; the fuller limit from 50%, with its reset
        // from 90%; a limit that has reset is gone.
        use crate::draw::Tab;
        let agent = Some(ferma_proto::Agent::Claude);
        let tab = |context| Tab { agent, context, ..Tab::default() };
        assert_eq!(context_meter(&tab(Some(43))), None);
        assert_eq!(context_meter(&tab(Some(76))), Some(("76%".into(), Level::Warn)));
        assert_eq!(context_meter(&tab(Some(93))), Some(("93%".into(), Level::Bad)));
        assert_eq!(context_meter(&Tab { agent: None, ..tab(Some(93)) }), None, "a shell tab");
        let now = 1_000_000;
        let l = |five: u8, seven: u8| ferma_proto::Limits {
            five_hours: Some((five, now + 3600)),
            seven_days: Some((seven, now + 86_400)),
        };
        let clock = |t: u64| format!("@{}", t - now);
        assert_eq!(limit_mark(&l(38, 31), 0, now, clock), None);
        assert_eq!(limit_mark(&l(74, 31), 0, now, clock), Some(("5h 74%".into(), Level::Warn)));
        assert_eq!(limit_mark(&l(40, 55), 0, now, clock), Some(("7d 55%".into(), Level::Calm)));
        assert_eq!(limit_mark(&l(94, 31), 0, now, clock), Some(("5h 94% · @3600".into(), Level::Bad)));
        assert_eq!(limit_mark(&l(94, 31), 0, now + 3600, clock), None, "the five hours reset, the week is low");
        let week = |seven: u8| ferma_proto::Limits { five_hours: None, seven_days: Some((seven, now + 86_400)) };
        assert_eq!(limits_now(&week(12), now), [("7d", 12, now + 86_400)], "a plan without five hours");
        assert_eq!(limit_mark(&week(74), 0, now, clock), Some(("7d 74%".into(), Level::Warn)));
        assert_eq!(limit_mark(&week(94), 0, now, clock), Some(("7d 94% · @86400".into(), Level::Bad)));
        // Told a while ago, the owner: 91% stood in red though the limit had been reset early.
        let clock = |t: u64| format!("@{t}");
        assert_eq!(limit_mark(&week(91), 900, now, clock), Some(("7d 91% as of @900".into(), Level::Calm)));
        assert_eq!(limit_mark(&week(31), 900, now, clock), None);
        assert_eq!(limit_mark(&week(91), 900, now + 86_400, clock), None, "it reset");
        let texts = |l: &ferma_proto::Limits, as_of| -> Vec<(String, Level)> { limit_texts(l, as_of, now, clock) };
        let now_texts = [("5h 74% until @1003600".to_string(), Level::Warn), ("7d 31%".to_string(), Level::Calm)];
        assert_eq!(texts(&l(74, 31), 0), now_texts);
        let old_texts = [("5h 74%".to_string(), Level::Calm), ("7d 31% as of @900".to_string(), Level::Calm)];
        assert_eq!(texts(&l(74, 31), 900), old_texts);
        assert_eq!(texts(&ferma_proto::Limits::default(), 900), []);
        assert_eq!(limit_tick(&l(94, 31), now), Some(std::time::Duration::from_secs(3600)));
        assert_eq!(limit_tick(&ferma_proto::Limits::default(), now), None);
    }

    #[test]
    fn the_mark_of_the_limit_stands_left_of_the_chip_and_gives_way_with_it() {
        // FR-AG-13.
        let g = layout(Input { limit: Some(70.0), ..input(1200.0, 3, 0) });
        let (chip, limit) = (g.chip.unwrap(), g.limit.unwrap());
        assert!(limit.1 <= chip.0 && (limit.1 - limit.0 - 70.0).abs() < 0.5, "{limit:?} {chip:?}");
        let g = layout(Input { limit: Some(70.0), chip: None, ..input(1200.0, 3, 0) });
        assert!(g.limit.is_some() && g.chip.is_none());
        let narrow = layout(Input { limit: Some(70.0), ..input(400.0, 6, 0) });
        assert_eq!((narrow.chip, narrow.limit), (None, None), "a narrow window: the tabs first");
    }

    fn sound(i: &Input) -> Geometry {
        let g = layout(i.clone());
        let hidden = g.overflow.map_or(0, |o| o.1);
        assert_eq!(g.tabs.len() + hidden, i.tabs, "{i:?} {g:?}");
        assert!(i.tabs == 0 || g.tabs.iter().any(|t| t.0 == i.active), "the one in front shows: {i:?} {g:?}");
        for w in g.tabs.windows(2) {
            let border = w[0].0 < i.pinned.len() && w[1].0 >= i.pinned.len();
            assert!(w[0].0 < w[1].0, "{g:?}");
            assert_eq!(w[1].1.0 - w[0].1.1, if border { PIN_GAP } else { 0.0 }, "{g:?}");
        }
        assert!(g.tabs.last().is_none_or(|t| t.1.1 <= g.plus.0), "{i:?} {g:?}");
        let end = g.chip.map_or(i.width, |c| c.0);
        if i.width >= 320.0 {
            assert!(g.menu.1 <= end, "{i:?} {g:?}");
        }
        g
    }

    #[test]
    fn pinned_tabs_are_as_wide_as_their_names() {
        // FR-TAB-15.
        assert_eq!(pin_width(0.0, false), PIN_MIN);
        assert_eq!(pin_width(1000.0, true), PIN_MAX);
        let mid = pin_width(50.3, false);
        assert!(pin_width(50.3, true) >= mid + 19.0, "the sign of an agent takes nothing from the name");
        assert!(mid > PIN_MIN && mid < PIN_MAX && mid.fract() == 0.0, "{mid}");
        let g = sound(&pinned(1200.0, &[84.0, 138.0, 92.0], 2, 4));
        assert_eq!(widths(&g)[..3], [84.0, 138.0, 92.0]);
        assert!(widths(&g)[3] > 150.0, "the others share the rest: {g:?}");
        // Only pinned ones: no gap, and they are not stretched.
        assert_eq!(g.border(), Some((g.tabs[2].1.1, g.tabs[3].1.0)));
        let g = sound(&pinned(1200.0, &[84.0, 138.0], 0, 0));
        assert_eq!(widths(&g), [84.0, 138.0]);
        assert_eq!(g.border(), None);
    }

    #[test]
    fn many_pinned_tabs_get_tight_but_not_the_one_in_front() {
        let g = sound(&pinned(1000.0, &[140.0; 5], 3, 2));
        assert_eq!(widths(&g)[..5], [88.0, 88.0, 140.0, 88.0, 88.0]);
        // One other tab at its widest leaves them room: they stay as they are.
        let g = sound(&pinned(1100.0, &[140.0; 4], 1, 0));
        assert_eq!(widths(&g)[..4], [140.0; 4]);
    }

    #[test]
    fn pinned_tabs_that_do_not_fit_go_under_the_button_too() {
        for active in [0, 7, 11, 12, 19] {
            let g = sound(&pinned(800.0, &[120.0; 12], 8, active));
            assert!(g.overflow.is_some());
            let pins = g.tabs.iter().filter(|t| t.0 < 12).count();
            assert!(pins > 0 && pins < g.tabs.len(), "both parts are there, active {active}: {g:?}");
        }
    }

    #[test]
    fn any_bar_is_sound() {
        // Every mix of widths and counts, the one in front anywhere.
        for width in [320.0, 380.0, 520.0, 756.0, 960.0, 1400.0, 2400.0] {
            for p in 0..9usize {
                for others in 0..9usize {
                    for active in 0..p + others {
                        for lights in [true, false] {
                            for chip in [None, Some(110.0)] {
                                let names: Vec<f64> = (0..p).map(|k| 80.0 + (k * 37 % 81) as f64).collect();
                                let i = Input { lights, chip, ..pinned(width, &names, others, active) };
                                sound(&i);
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_tab_asleep_says_only_that() {
        let kinds = [ferma_render::Rgba::rgb(1, 1, 1); 7];
        let t = crate::draw::Tab {
            asleep: true,
            pinned: true,
            status: ferma_proto::Status::Exited,
            exit_code: 3,
            ..tab(1, None)
        };
        assert_eq!(tab_mark(&t, Some(News::Failed), true, &kinds).0, ferma_render::tabbar::ASLEEP);
    }

    #[test]
    fn full_screen_starts_at_the_edge() {
        let g = layout(Input { lights: false, ..input(960.0, 2, 0) });
        assert!(g.sessions.is_some_and(|s| s.0 < 20.0));
    }
}
