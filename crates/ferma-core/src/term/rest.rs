//! A terminal between two programs (FR-SES-12): a pinned tab keeps its screen when the
//! program is gone, and another one goes on under it.

use super::{Cell, CursorShape, KittyStack, Modes, Scrollback, State, Terminal, default_tabs};

impl Terminal {
    /// The program is gone: the modes it set go with it (the mouse, bracketed paste, the
    /// margins, the pen…) and the alternate screen closes; the text of the main screen stays.
    /// A command that was running is neither done nor running any more.
    pub fn program_gone(&mut self) {
        let st = &mut self.st;
        st.exit_alt();
        st.soft_reset();
        st.modes = Modes::initial();
        st.cursor_shape = CursorShape::Block;
        st.tabs = default_tabs(st.cols);
        st.kitty = [KittyStack::default(); 2];
        st.last_char = None;
        st.last_cell = None;
        st.join_next = false;
        st.prompt_at_wrap = false;
        st.output_row = None;
        st.primary.stop_current();
        st.responses.clear();
        st.dirty_all();
        self.carry_len = 0;
    }

    /// While `on`, what is on the screen and in the history cannot be erased whole: clearing
    /// the screen (ED 2, ED 0 from its first cell, RIS) moves its text into the history first,
    /// and ED 3 does nothing. For the start-up files of a shell that begins under the saved
    /// rows of its tab.
    pub fn hold_scrollback(&mut self, on: bool) {
        self.st.held = on;
    }

    /// Numbers the rows of a new terminal from `abs` on.
    pub fn start_rows_at(&mut self, abs: u64) {
        self.st.primary.set_first_abs(abs);
    }

    /// Rows of the screen down to the last one with anything on it.
    pub fn text_rows(&self) -> usize {
        self.st.text_rows()
    }
}

impl State {
    fn text_rows(&self) -> usize {
        let g = self.grid();
        let top = g.lines() - self.rows;
        // `used` bounds the cells to look at; an erased row still has some.
        let text = |y: usize| g.row(top + y)[..g.used(top + y)].iter().any(|c| *c != Cell::EMPTY);
        (0..self.rows).rev().find(|&y| text(y)).map_or(0, |y| y + 1)
    }

    /// The text of the main screen goes into the history, as if it had scrolled there.
    pub(super) fn lift_screen(&mut self, sink: &mut dyn Scrollback) {
        if !self.held || self.alt.is_some() {
            return;
        }
        let n = self.text_rows();
        let margins = (self.scroll_top, self.scroll_bottom);
        (self.scroll_top, self.scroll_bottom) = (0, self.rows - 1);
        self.scroll_up(n, sink);
        (self.scroll_top, self.scroll_bottom) = margins;
    }
}
