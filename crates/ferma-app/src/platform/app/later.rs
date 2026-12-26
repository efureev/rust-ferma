//! FR-TAB-4: what is pressed before the tab it is for has come. The window learns the tab in front
//! from fermad's answer, and how its program takes a key from its screen. Until both are here a
//! press waits, everything after it waits behind it, and then each goes the way it would have gone
//! at once: the same keys in the same order come to the same, however late fermad answers.

use super::*;

/// No more than this many wait: fermad that does not answer costs no memory without end.
const MOST: usize = 256;
/// Nothing has moved for so long: a shortcut pressed now goes past what waits. Cmd+Q must work when
/// fermad does not answer.
const PATIENCE: Duration = Duration::from_secs(1);

/// To another tab, from the one in front.
#[derive(Clone, Copy)]
pub(super) enum Go {
    /// The tab beside, in a circle.
    Step(i64),
    /// Cmd+1…9.
    Number(usize),
    /// Cmd+J: the next one that waits.
    Waiting,
}

pub(super) enum Later {
    Go(Go),
    /// A key, with Cmd or without.
    Press(Retained<NSEvent>),
    /// Text or a command for the tab in front, by another way than a key.
    Do(Box<dyn FnOnce(&mut App)>),
    /// A message that changes the tabs, as it goes to fermad: a click made meanwhile.
    Ask(Vec<u8>),
}

/// The last request that brings another tab in front.
#[derive(Clone, Copy)]
struct Awaits {
    /// Its number; 0: answered, and something waits still.
    n: u32,
    /// The tab, once known.
    tab: Option<u32>,
    refused: bool,
}

/// Seconds since the Mac started, as `NSEvent::timestamp` counts them.
pub(super) fn uptime() -> f64 {
    objc2_foundation::NSProcessInfo::processInfo().systemUptime()
}

/// What waits, first come first.
pub(super) struct Queue {
    of: std::collections::VecDeque<Later>,
    /// The first of them came, or the last one went on.
    since: Instant,
    /// The first of them goes on now: it does not wait for itself, and what cannot go yet comes
    /// back to its place.
    goes: bool,
    /// Something was let go for want of room: what follows it goes with it, or a line cut short
    /// would run.
    full: bool,
    /// The tab that what is typed waits for.
    awaits: Option<Awaits>,
    /// Keys pressed before this were typed for a tab that did not come (`uptime`).
    stale: f64,
}

impl Default for Queue {
    fn default() -> Self {
        Queue { of: Default::default(), since: Instant::now(), goes: false, full: false, awaits: None, stale: 0.0 }
    }
}

impl Queue {
    /// Something came before what is done now, and waits.
    pub(super) fn waits(&self) -> bool {
        !self.goes && !self.of.is_empty()
    }

    fn long(&self) -> bool {
        self.since.elapsed() >= PATIENCE
    }

    pub(super) fn clear(&mut self) {
        self.of.clear();
        (self.full, self.awaits) = (false, None);
    }

    #[cfg(test)]
    pub(super) fn long_ago(&mut self) {
        self.since -= PATIENCE;
    }
}

impl App {
    /// The tab in front is not here yet: fermad has not said which one it is, its screen has not
    /// come, or it is about to leave.
    fn coming(&self) -> bool {
        let s = self.shared.lock().unwrap();
        match if s.asked == self.asks { Some(s.active) } else { self.going } {
            _ if !self.connected => false,
            // The network thread has put the news down, `on_network` has not acted on them yet.
            _ if (s.asked, s.active) != self.heard => true,
            None => true,
            // The window has no tabs.
            Some(0) => false,
            Some(id) => s.active != id || s.mirror.session != id || self.leaves(id),
        }
    }

    /// The answer to the last request came with its screen while the windows were busy, and somebody
    /// will tell this one (tests).
    #[cfg(feature = "appkit-tests")]
    pub fn told_while_busy(&self) -> bool {
        let s = self.shared.lock().unwrap();
        s.asked == self.asks && s.mirror.session == s.active && DEFERRED.with(|d| !d.borrow().is_empty())
    }

    /// What is typed now is for a tab that is not here yet. The palette and the name of a tab take
    /// text whatever tab comes.
    pub(super) fn early(&self) -> bool {
        self.palette.is_none() && self.renaming.is_none() && self.coming()
    }

    /// Text or a command for the tab in front has to wait; `hold` keeps it.
    pub(super) fn must_wait(&self) -> bool {
        self.later.waits() || self.early()
    }

    /// True: `what` waits, and is done when the tab in front is here.
    pub(super) fn put_off(&mut self, what: impl FnOnce(&mut App) + 'static) -> bool {
        let wait = self.must_wait();
        if wait {
            self.hold(Later::Do(Box::new(what)));
        }
        wait
    }

    /// True: the key waits behind what came before it, or goes with it.
    pub(super) fn press_waits(&mut self, e: &NSEvent) -> bool {
        // The window was busy, and the beginning of the line is gone: its end would run. Keys come in
        // the order they were pressed; one made up by a program may carry no time.
        if self.later.stale > 0.0 && e.timestamp() > 0.0 {
            if e.timestamp() < self.later.stale {
                return true;
            }
            self.later.stale = 0.0;
        }
        // Every key comes by here: nothing is asked of the event when nothing waits.
        if !self.later.waits() || self.later.long() && modifier_flags(e).contains(NSEventModifierFlags::Command) {
            return false;
        }
        self.hold(Later::Press(e.retain()));
        true
    }

    /// True: a message that changes the tabs waits behind what came before it. After a while it goes
    /// at once, and what waited is let go: it was for the tabs of before.
    pub(super) fn ask_waits(&mut self, m: &Msg<'_>) -> bool {
        if !self.later.waits() {
            return false;
        }
        if self.later.long() {
            self.later.clear();
            return false;
        }
        let mut out = Vec::new();
        m.encode(&mut out);
        self.hold(Later::Ask(out));
        true
    }

    pub(super) fn hold(&mut self, what: Later) {
        if self.later.goes {
            return self.later.of.push_front(what);
        }
        if self.later.of.is_empty() {
            self.later.since = Instant::now();
        }
        self.later.full |= self.later.of.len() >= MOST;
        if !self.later.full {
            match (self.later.of.back_mut(), &what) {
                // One move, however long the key is held.
                (Some(Later::Go(Go::Step(all))), Later::Go(Go::Step(by))) => *all += by,
                _ => self.later.of.push_back(what),
            }
        }
        self.go_on();
        self.want_screen();
    }

    /// The request `m` has gone, the last one: whether what is typed next is for a tab that it
    /// brings. `before`: the one in front until then.
    pub(super) fn awaits(&mut self, m: &Msg<'_>, before: Option<u32>) {
        let comes = match *m {
            Msg::TabClose { session, .. } => before == Some(session),
            Msg::TabToWindow { session, window, .. } => window == self.window_id || before == Some(session),
            Msg::CloseOthers { session, .. } => before != Some(session),
            Msg::TabRestart { session, .. } | Msg::TabContinue { session, .. } => {
                if before == Some(session) {
                    // It stays in front, under a new number or its own.
                    self.later.awaits = None;
                }
                false
            }
            Msg::TabMove { .. } | Msg::SetPinned { .. } | Msg::TabsFrom { .. } => false,
            _ => true,
        };
        if comes {
            self.later.awaits = Some(Awaits { n: self.asks, tab: self.going, refused: false });
        }
    }

    /// fermad has not done request `n`: an error or a question has said why.
    pub(super) fn refused(&mut self, n: u32) {
        if let Some(w) = self.later.awaits.as_mut().filter(|w| w.n == n) {
            w.refused = true;
        }
    }

    /// Whether the tab that what is typed waits for has come, now that the window has heard. If not
    /// (it did not open, asks before it closes, has ended), what was pressed for it is for no other.
    pub(super) fn answered(&mut self) {
        let (asked, front) = self.heard;
        let Some(w) = self.later.awaits.filter(|w| asked >= w.n) else { return };
        let came = !w.refused && w.tab.is_none_or(|id| front == id);
        self.later.awaits = came.then_some(Awaits { n: 0, tab: Some(front), refused: false });
        if came {
            return;
        }
        // Behind a move to another tab it is for that one.
        let next = self.later.of.iter().position(|l| matches!(l, Later::Go(_) | Later::Ask(_)));
        self.later.of.drain(..next.unwrap_or(self.later.of.len()));
        if next.is_none() {
            self.later.stale = uptime();
        }
    }

    /// What waits goes on, as far as it can now. A key goes on from the run loop, outside the borrow
    /// of the windows: the view and the menu come back into them.
    pub(super) fn go_on(&mut self) {
        if self.resume() {
            let wid = self.wid;
            from_run_loop(move || replay(wid));
        }
    }

    /// The same up to the first key that can go; true: there is one.
    pub(super) fn resume(&mut self) -> bool {
        while !self.later.goes {
            let key = match self.later.of.front() {
                None => {
                    self.later.full = false;
                    // It came, and all that waited for it has gone there.
                    self.later.awaits = self.later.awaits.filter(|w| w.n > 0);
                    return false;
                }
                // They know themselves what they wait for.
                Some(Later::Go(_) | Later::Ask(_)) => false,
                Some(l) => {
                    if self.coming() {
                        return false;
                    }
                    matches!(l, Later::Press(_))
                }
            };
            if key {
                return true;
            }
            let Some(next) = self.later.of.pop_front() else { return false };
            let left = self.later.of.len();
            self.later.goes = true;
            match next {
                Later::Go(to) => self.go(to),
                Later::Do(what) => what(self),
                Later::Ask(m) => self.ask_again(&m),
                Later::Press(_) => {}
            }
            self.later.goes = false;
            if self.later.of.len() > left {
                return false;
            }
            self.later.since = Instant::now();
        }
        false
    }

    fn ask_again(&mut self, m: &[u8]) {
        let mut r = ferma_proto::FrameReader::default();
        if r.read_from(&mut &m[..]).is_ok()
            && let Ok(Some((kind, payload))) = r.next_frame()
            && let Ok(m) = Msg::decode(kind, payload)
        {
            self.send(&m);
        }
    }

    /// The key at the front, on its way until `key_done`.
    pub(super) fn take_key(&mut self) -> Option<Retained<NSEvent>> {
        let e = match self.later.of.pop_front()? {
            Later::Press(e) => e,
            other => {
                self.later.of.push_front(other);
                return None;
            }
        };
        (self.later.goes, self.later.since) = (true, Instant::now());
        Some(e)
    }

    pub(super) fn key_done(&mut self) {
        self.later.goes = false;
    }

    /// FR-SES-12: what was typed before its tab was here does not go to one that waits for Enter to
    /// start its command.
    pub(super) fn typed_for_a_sleeper(&self) -> bool {
        self.later.goes && rests(&self.shared.lock().unwrap())
    }

    /// A covered window draws nothing (NFR-IDLE-3), so it owes fermad for the last screen and gets
    /// no other; the keys that wait need the one of their tab.
    pub(super) fn want_screen(&mut self) {
        if !self.visible && !self.later.of.is_empty() && std::mem::take(&mut self.shared.lock().unwrap().screen_pending)
        {
            self.send(&Msg::FrameReady);
        }
    }
}

/// The tab in front has no program: a key would start it.
pub(super) fn rests(s: &state::Shared) -> bool {
    s.tabs.iter().find(|t| t.id == s.active).is_none_or(|t| t.asleep || t.status == Status::Exited)
}

/// The keys that waited, one after another, the way they came.
fn replay(wid: usize) {
    loop {
        let next = with_window(wid, |a| {
            let e = a.resume().then(|| a.take_key()).flatten()?;
            Some((e, a.window.clone()))
        });
        let (e, window) = match next {
            Some(Some(n)) => n,
            Some(None) => return,
            // The windows are busy, or this one has gone.
            None => return later_window(wid, App::go_on),
        };
        if let (Some(mtm), Some(window)) = (MainThreadMarker::new(), window) {
            if window.isKeyWindow() {
                NSApplication::sharedApplication(mtm).sendEvent(&e);
            } else {
                // Another window or app has the keyboard by now, and this was not pressed for it.
                super::super::start::press_behind(mtm, &window, &e);
            }
        }
        with_window(wid, App::key_done);
    }
}
