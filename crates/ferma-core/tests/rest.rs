//! FR-SES-12: a terminal whose program is gone and that goes on with another one.

mod common;

use common::{feed, term_with_history};
use ferma_core::{EvictedRow, Modes, NoScrollback, RowFlags, Scrollback, Terminal};

/// Counts what goes to the history, and the clears asked of it.
#[derive(Default)]
struct Sink {
    rows: Vec<String>,
    cleared: usize,
}

impl Scrollback for Sink {
    fn evict(&mut self, r: EvictedRow<'_>) {
        let mut s = String::new();
        ferma_core::cells_to_text(r.cells, r.graphemes, &mut s);
        self.rows.push(s.trim_end().to_string());
    }
    fn clear_history(&mut self) {
        self.cleared += 1;
    }
}

fn hot(t: &Terminal) -> Vec<String> {
    (0..t.history_len())
        .map(|i| {
            let mut s = String::new();
            ferma_core::cells_to_text(t.history_row(i), t.graphemes(), &mut s);
            s.trim_end().to_string()
        })
        .collect()
}

#[test]
fn a_gone_program_leaves_its_text_and_none_of_its_modes() {
    let mut t = term_with_history(20, 5, 50);
    feed(&mut t, "one\r\ntwo\r\n\x1b[?2004h\x1b[?1000h\x1b[?1006h\x1b[?1h\x1b[?25l\x1b[?7l\x1b[?2026h\x1b[>5u\x1b[3 q");
    // Setting the margins homes the cursor: "red" goes over "one".
    feed(&mut t, "\x1b[2;3r\x1b[31mred");
    let before = t.visible_text();
    t.program_gone();
    assert_eq!(t.visible_text(), before);
    assert_eq!(t.modes().raw(), Terminal::new(20, 5, Default::default()).modes().raw());
    assert_eq!(t.kitty_keyboard_flags(), 0);
    assert!(t.cursor().visible);
    // The margins and the pen too: the next line scrolls the whole screen, in no colour.
    feed(&mut t, "\r\n\r\n\r\n\r\n\r\nplain");
    let y = t.cursor().y;
    assert_eq!(y, 4);
    assert_eq!(t.styles().get(t.row(y)[0].style()).fg, ferma_core::Color::default());
    assert_eq!(hot(&t), ["red"], "the first row went to the history, the margins did not hold it");
}

#[test]
fn a_gone_program_closes_the_alternate_screen_and_its_command_no_longer_runs() {
    let mut t = term_with_history(20, 5, 50);
    feed(&mut t, "\x1b]133;A\x07$ vim\r\n\x1b]133;C\x07\x1b[?1049h\x1b[Hframe");
    assert!(t.modes().contains(Modes::ALT_SCREEN));
    t.program_gone();
    assert!(!t.modes().contains(Modes::ALT_SCREEN));
    assert!(t.visible_text().starts_with("$ vim"), "{}", t.visible_text());
    assert!(!t.visible_text().contains("frame"));
    let f = t.row_flags(0);
    assert!(f.contains(RowFlags::PROMPT) && !f.contains(RowFlags::RUNNING), "{f:?}");
    assert_eq!(t.output_row(), None);
    // A late D of the new shell ends nothing of the old one.
    feed(&mut t, "\x1b]133;D;0\x07");
    assert!(!t.row_flags(0).contains(RowFlags::DONE));
}

#[test]
fn held_rows_survive_the_clears_of_a_starting_shell() {
    for clear in ["\x1b[H\x1b[2J", "\x1b[H\x1b[J", "\x1b[H\x1b[2J\x1b[3J", "\x1bc", "\x1b[3J\x1b[H\x1b[2J\x1b[3J"] {
        let mut t = term_with_history(20, 4, 50);
        let mut s = Sink::default();
        for i in 0..6 {
            t.advance(format!("row {i}\r\n").as_bytes(), &mut s);
        }
        t.hold_scrollback(true);
        t.advance(clear.as_bytes(), &mut s);
        t.advance(b"$ ", &mut s);
        assert_eq!(hot(&t), ["row 0", "row 1", "row 2", "row 3", "row 4", "row 5"], "{clear:?}");
        assert_eq!(t.visible_text().trim_end(), "$", "{clear:?}: the screen is clear all the same");
        assert_eq!(t.cursor().y, 0, "{clear:?}");
        // Released, the same bytes do what they say.
        t.hold_scrollback(false);
        t.advance(b"\x1b[H\x1b[2J\x1b[3J", &mut s);
        assert!(hot(&t).is_empty() && s.cleared > 0, "{clear:?}");
    }
}

#[test]
fn a_held_clear_moves_only_the_rows_with_text() {
    let mut t = term_with_history(20, 6, 50);
    feed(&mut t, "a\r\nb");
    t.hold_scrollback(true);
    feed(&mut t, "\x1b[H\x1b[2J\x1b[H\x1b[2J");
    assert_eq!(hot(&t), ["a", "b"], "no empty rows, and the second clear finds nothing");
    // Erasing a part of the screen is as always: a shell draws its prompt with it.
    feed(&mut t, "$ x\x1b[1;2H\x1b[J");
    assert_eq!(t.visible_text().trim_end(), "$");
    assert_eq!(hot(&t), ["a", "b"]);
}

#[test]
fn rows_can_start_at_a_number() {
    let mut t = term_with_history(20, 3, 10);
    t.start_rows_at(700);
    assert_eq!(t.first_abs_row(), 700);
    t.advance(b"a\r\nb\r\nc\r\nd", &mut NoScrollback);
    assert_eq!((t.first_abs_row(), t.history_len()), (700, 1));
}

#[test]
fn the_end_of_the_text_is_found() {
    let mut t = term_with_history(20, 5, 10);
    assert_eq!(t.text_rows(), 0);
    feed(&mut t, "a\r\n\r\nb\r\n\r\n");
    assert_eq!(t.text_rows(), 3);
}
