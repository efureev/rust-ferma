//! The tab group of the quick terminal (FR-WIN-11, FR-TAB-19; ADR-0023): one marked group. No
//! other window takes it, no session lands in it unasked, and it is no second window beside the
//! last ordinary one.

use ferma_proto::{Event, Msg};

use super::{Daemon, TabWindow};

impl Daemon {
    pub(super) fn quick_group(&self) -> Option<usize> {
        self.windows.iter().position(|w| w.quick)
    }

    /// The first ordinary group that `ok`: where windows are looked for, the quick terminal is
    /// none of them.
    pub(super) fn ordinary(&self, ok: impl Fn(&TabWindow) -> bool) -> Option<usize> {
        self.windows.iter().position(|w| !w.quick && ok(w))
    }

    /// Window `id` was used last. The quick terminal has a flag of its own: `last_window` stays
    /// the ordinary one the user comes back to.
    pub(super) fn used(&mut self, id: u32) {
        self.uses += 1;
        let uses = self.uses;
        let w = self.win(id);
        if let Some(w) = w {
            self.windows[w].used = uses;
        }
        self.quick_last = w.is_some_and(|w| self.windows[w].quick);
        if !self.quick_last {
            self.last_window = id;
        }
    }

    /// The quick terminal, while it is on the screen and was used last.
    pub(super) fn quick_used(&self) -> Option<usize> {
        self.quick_group().filter(|_| self.quick_last)
    }

    /// With the quick terminal on, Ferma goes on without sessions: its key would not work.
    pub(super) fn stays(&self) -> bool {
        self.quick_on == Some(true)
    }

    /// The group is not the client's any more: its window closes, the tabs go on.
    fn quick_gone(&mut self, slot: usize) {
        for w in self.windows.iter_mut().filter(|w| w.quick && w.client == Some(slot)) {
            w.client = None;
        }
        self.quick_last = false;
        if let Some(c) = self.client(slot) {
            c.window = None;
            c.view = None;
            c.send(&Msg::QuickGone);
        }
    }

    /// `Quick`: an ordinary window says whether the quick terminal is on.
    pub(super) fn quick_turned(&mut self, slot: usize, on: bool) {
        self.quick_on = Some(on);
        let Some(g) = self.quick_group().filter(|_| !on) else { return };
        if let Some(c) = self.windows[g].client {
            self.quick_gone(c);
        }
        self.window_state_dirty = true;
        // The list of pinned tabs has the mark.
        self.list_soon();
        let Some(to) = self.client_window(slot).map(|w| self.windows[w].id) else {
            // Ferma starts: an ordinary group from now on, it opens with the others.
            self.windows[g].quick = false;
            self.windows.retain(|w| w.client.is_some() || !w.tabs.is_empty());
            return;
        };
        let group = self.windows.remove(g);
        let Some(w) = self.win(to).filter(|_| !group.tabs.is_empty()) else { return };
        let front = if group.tabs.contains(&group.active) { group.active } else { group.tabs[0] };
        let hidden = self.client(slot).is_some_and(|c| c.hidden);
        let empty = self.windows[w].tabs.is_empty();
        self.windows[w].tabs.extend(group.tabs);
        self.settle_tabs(w);
        self.tell_window_again(to);
        if hidden || empty {
            self.activate(front);
        }
        // Nobody would see them there.
        if hidden {
            self.reply(slot, &Msg::SessionEvent { session: front, event: Event::Focus });
        }
    }

    /// `QuickAttach`: the window of the quick terminal takes its group, with `adopt` in it.
    pub(super) fn quick_attach(&mut self, slot: usize, adopt: u32, cols: u16, rows: u16, hidden: bool) {
        if self.quick_on == Some(false) {
            // It was on its way when the quick terminal was turned off.
            return self.quick_gone(slot);
        }
        self.quick_on = Some(true);
        let g = match self.quick_group() {
            Some(g) => g,
            None => {
                let g = self.add_window();
                self.windows[g].quick = true;
                g
            }
        };
        let id = self.windows[g].id;
        // Who asked last has it: after a break in the connection the old one may still seem alive.
        if let Some(old) = self.windows[g].client.filter(|&c| c != slot) {
            self.quick_gone(old);
        }
        if let Some(w) = self.client_window(slot) {
            self.windows[w].client = None;
        }
        self.windows[g].client = Some(slot);
        if let Some(c) = self.client(slot) {
            c.window = Some(id);
        }
        if let Some(from) = self.window_of(adopt) {
            if from != g {
                self.take_tab(adopt);
                self.windows[g].tabs.push(adopt);
                self.settle_tabs(g);
            }
            self.windows[g].active = adopt;
        }
        self.windows.retain(|x| x.client.is_some() || !x.tabs.is_empty());
        if hidden {
            if let Some(c) = self.client(slot) {
                c.view = None;
                c.hidden = true;
            }
            self.quick_last = false;
            self.window_state_dirty = true;
            return;
        }
        // No shell in place of a tab that ended on its way here.
        self.show_group(slot, id, adopt == 0, cols, rows, "");
    }
}
