//! Reflow of soft-wrapped lines when the width changes (FR-VT-13).

mod common;

use std::path::Path;

use common::{Collect, feed, screen, term, term_with_history};
use ferma_core::{Cell, Color, NoScrollback, RowFlags, Terminal};
use proptest::prelude::*;

fn cursor(t: &Terminal) -> (usize, usize) {
    (t.cursor().x, t.cursor().y)
}

fn row_text(t: &Terminal, cells: &[Cell]) -> String {
    let mut s = String::new();
    ferma_core::cells_to_text(cells, t.graphemes(), &mut s);
    s.trim_end().to_string()
}

fn history_text(t: &Terminal) -> Vec<String> {
    (0..t.history_len()).map(|i| row_text(t, t.history_row(i))).collect()
}

/// Every row of history and screen, cell by cell with its flags, and the cursor.
type Dump = (Vec<(Vec<u64>, u8)>, (usize, usize, bool));

/// Every row of history and screen, cell by cell with its flags, and the cursor.
fn dump(t: &Terminal) -> Dump {
    dump_with(t, u8::MAX)
}

/// The same with only the flags in `mask`: SPILL and FILL are hints that reflow checks
/// against the cells (padding before a wide character that is no longer there is a
/// plain blank), so after an edit they may stay where the cells no longer need them.
fn dump_with(t: &Terminal, mask: u8) -> Dump {
    let mut rows: Vec<(Vec<u64>, u8)> = (0..t.history_len())
        .map(|i| (t.history_row(i).iter().map(|c| c.raw()).collect(), t.history_row_flags(i).raw() & mask))
        .collect();
    rows.extend((0..t.rows()).map(|y| (t.row(y).iter().map(|c| c.raw()).collect(), t.row_flags(y).raw() & mask)));
    let c = t.cursor();
    (rows, (c.x, c.y, c.visible))
}

/// Rows of history and screen as one list, and the cursor as the place in it where the
/// next character goes: what a reader sees scrolling and what the program writes next,
/// whatever part of it is on the screen. A cursor waiting to wrap is the start of the next
/// row: an edit can leave a row joined to the next one by an old wrap, and the same place
/// then reads either way.
fn content_with(t: &Terminal, mask: u8) -> Dump {
    let (rows, (x, y, visible)) = dump_with(t, mask);
    let row = t.history_len() + y;
    let next =
        if t.pending_wrap() && t.modes().contains(ferma_core::Modes::AUTOWRAP) { (0, row + 1) } else { (x, row) };
    (rows, (next.0, next.1, visible))
}

#[test]
fn a_long_line_wraps_anew_when_narrower_and_joins_when_wider() {
    // FR-VT-13
    let mut t = term_with_history(10, 4, 100);
    feed(&mut t, "0123456789abcde\r\n$ ");
    assert_eq!(screen(&t), "0123456789\nabcde\n$");
    t.resize(6, 4, &mut NoScrollback);
    assert_eq!(screen(&t), "012345\n6789ab\ncde\n$");
    assert_eq!(cursor(&t), (2, 3));
    assert!(t.row_flags(0).contains(RowFlags::WRAPPED) && t.row_flags(1).contains(RowFlags::WRAPPED));
    assert!(!t.row_flags(2).contains(RowFlags::WRAPPED), "the line ends where it ended");
    assert_eq!(t.history_len(), 0, "a free row below takes the growth instead of history");
    t.resize(10, 4, &mut NoScrollback);
    assert_eq!(screen(&t), "0123456789\nabcde\n$");
    assert_eq!(cursor(&t), (2, 2));
    feed(&mut t, "ls");
    assert_eq!(screen(&t), "0123456789\nabcde\n$ ls", "the shell types on where it was");
}

#[test]
fn a_cursor_at_the_bottom_stays_there_and_history_comes_down() {
    let mut t = term_with_history(8, 3, 100);
    for _ in 0..3 {
        feed(&mut t, "1234567890\r\n");
    }
    feed(&mut t, "$ ");
    assert_eq!(screen(&t), "12345678\n90\n$");
    assert_eq!(cursor(&t), (2, 2));
    // Narrower: more rows, the prompt stays on its row and the rest goes up.
    t.resize(5, 3, &mut NoScrollback);
    assert_eq!(screen(&t), "12345\n67890\n$");
    assert_eq!(cursor(&t), (2, 2));
    // Wider than ever: the lines fit, and what went up comes back down.
    t.resize(12, 3, &mut NoScrollback);
    assert_eq!(screen(&t), "1234567890\n1234567890\n$");
    assert_eq!(cursor(&t), (2, 2));
    assert_eq!(history_text(&t), ["1234567890"]);
}

#[test]
fn after_clear_the_prompt_stays_at_the_top() {
    // ED 2 leaves the history: a new width must not bring it back over the screen.
    let mut t = term_with_history(10, 4, 100);
    for _ in 0..6 {
        feed(&mut t, "abcdefghijkl\r\n");
    }
    feed(&mut t, "\x1b[H\x1b[2J$ ");
    assert_eq!(cursor(&t), (2, 0));
    t.resize(6, 4, &mut NoScrollback);
    assert_eq!(screen(&t), "$");
    assert_eq!(cursor(&t), (2, 0));
    t.resize(14, 4, &mut NoScrollback);
    assert_eq!(screen(&t), "$");
    assert_eq!(cursor(&t), (2, 0));
    // The last line lost its end to ED 2; it is a line of its own now, not one with "$ ".
    let h = history_text(&t);
    assert_eq!(h.last().map(String::as_str), Some("abcdefghij"));
    assert!(h[..h.len() - 1].iter().all(|r| r == "abcdefghijkl"), "{h:?}");
}

#[test]
fn a_wide_character_is_never_cut_and_its_padding_is_not_text() {
    let mut t = term_with_history(5, 3, 100);
    feed(&mut t, "abcd漢x");
    assert_eq!(screen(&t), "abcd\n漢x");
    assert!(t.row_flags(0).contains(RowFlags::SPILL), "the last column is padding");
    t.resize(7, 3, &mut NoScrollback);
    assert_eq!(screen(&t), "abcd漢x", "no blank where the padding was");
    assert_eq!(cursor(&t), (6, 0), "after the text that fills the row, waiting to wrap");
    feed(&mut t, "y");
    assert_eq!(screen(&t), "abcd漢x\ny");
    feed(&mut t, "\x08\x1b[K");
    assert_eq!(screen(&t), "abcd漢x");
    t.resize(6, 3, &mut NoScrollback);
    assert_eq!(screen(&t), "abcd漢\nx", "the wide character fits the row exactly");
    assert!(!t.row_flags(0).contains(RowFlags::SPILL));
    t.resize(5, 3, &mut NoScrollback);
    assert_eq!(screen(&t), "abcd\n漢x");
    assert!(t.row_flags(0).contains(RowFlags::SPILL));
    // One column holds no wide character: it is left out, the rest stays in order.
    t.resize(1, 3, &mut NoScrollback);
    let all = [history_text(&t), (0..3).map(|y| row_text(&t, t.row(y))).collect()].concat();
    assert_eq!(all.concat(), "abcdx");
}

#[test]
fn a_cursor_at_the_end_of_a_row_keeps_waiting_to_wrap() {
    // FR-VT-2: after the last column the next character wraps; after a reflow too.
    let mut t = term(6, 3);
    feed(&mut t, "abcdef");
    t.resize(3, 3, &mut NoScrollback);
    assert_eq!(screen(&t), "abc\ndef");
    assert_eq!(cursor(&t), (2, 1));
    feed(&mut t, "g");
    assert_eq!(screen(&t), "abc\ndef\ng");
    // The cursor after "abcd" on a row of 5 is in the middle of a row of 3.
    let mut t = term(5, 3);
    feed(&mut t, "abcde");
    t.resize(3, 3, &mut NoScrollback);
    assert_eq!(cursor(&t), (2, 1));
    feed(&mut t, "f");
    assert_eq!(screen(&t), "abc\ndef");
}

#[test]
fn the_saved_cursor_follows_its_text() {
    let mut t = term(8, 4);
    feed(&mut t, "0123456789AB\x1b[1;7H\x1b7\x1b[3;1H");
    t.resize(4, 4, &mut NoScrollback);
    feed(&mut t, "\x1b8*");
    assert_eq!(screen(&t), "0123\n45*7\n89AB");
}

#[test]
fn the_primary_screen_is_laid_out_again_behind_the_alternate_one() {
    let mut t = term_with_history(10, 4, 100);
    feed(&mut t, "0123456789abc\r\n$ ");
    feed(&mut t, "\x1b[?1049h\x1b[Hfull-screen");
    t.resize(5, 4, &mut NoScrollback);
    assert_eq!(screen(&t), "full-\nn", "the alternate screen is cut, its program redraws");
    feed(&mut t, "\x1b[?1049l");
    assert_eq!(screen(&t), "01234\n56789\nabc\n$");
    assert_eq!(cursor(&t), (2, 3));
}

#[test]
fn a_coloured_background_to_the_end_of_the_row_comes_back_whole() {
    let mut t = term(10, 3);
    feed(&mut t, "\x1b[44mbar\x1b[K\x1b[0m\r\n$ ");
    let before = dump(&t);
    // Narrower: the fill reaches the end of the row and makes no rows of its own.
    t.resize(4, 3, &mut NoScrollback);
    assert_eq!(screen(&t), "bar\n$");
    assert_eq!(t.styles().get(t.row(0)[3].style()).bg, Color::indexed(4), "coloured to the end of the row");
    // Wider than before: to the end of the row too.
    t.resize(14, 3, &mut NoScrollback);
    assert_eq!(t.styles().get(t.row(0)[13].style()).bg, Color::indexed(4));
    t.resize(10, 3, &mut NoScrollback);
    assert_eq!(dump(&t), before);
}

#[test]
fn hot_history_keeps_its_cells_and_the_rest_goes_on_in_order() {
    // A narrower width cuts the same text into more rows: hot history keeps as many cells
    // as it held (3 rows of 10 are 10 rows of 3), not more; the rows past that leave for the
    // warm tier numbered on from the rows that left before them.
    let mut sink = Collect::default();
    let mut t = term_with_history(10, 2, 3);
    for _ in 0..5 {
        t.advance(b"0123456789\r\n", &mut sink);
    }
    assert_eq!(t.history_len(), 3);
    let first = t.first_abs_row();
    assert_eq!(sink.0.iter().map(|r| r.0).collect::<Vec<_>>(), [0]);
    t.resize(3, 2, &mut sink);
    assert_eq!(t.history_len(), 10, "the cells it held");
    let gone: Vec<_> = sink.0[1..].to_vec();
    assert_eq!(
        gone,
        [(first, "012"), (first + 1, "345"), (first + 2, "678"), (first + 3, "9"), (first + 4, "012")]
            .map(|(a, s)| (a, s.to_string()))
    );
    assert_eq!(t.first_abs_row(), first + 5);
    // Wide again, the hot rows join back into the lines they were; the start of the one
    // that went to the warm tier stays there.
    t.resize(10, 2, &mut sink);
    assert_eq!(history_text(&t), ["3456789", "0123456789"]);
    assert_eq!(screen(&t), "0123456789");
}

#[test]
fn the_primary_screen_keeps_its_rows_behind_an_alternate_screen_entered_without_saving() {
    // Review: ?47h and ?1047h save no cursor (nor does DECSTR inside ?1049h leave one);
    // the rows of the primary screen below its first must not be dropped by a reflow.
    // A DECSC from before (or a vim run, ?1049h and ?1049l) says nothing about ?47h.
    for (before, enter) in [
        ("", "\x1b[?47h"),
        ("", "\x1b[?1047h"),
        ("", "\x1b[?1049h\x1b[!p"),
        ("\x1b7", "\x1b[?47h"),
        ("\x1b[?1049h\x1b[?1049l", "\x1b[?1047h"),
    ] {
        let mut t = term_with_history(20, 4, 100);
        feed(&mut t, before);
        feed(&mut t, "AAAAAAAAAAAAAAA\r\nBBBBBBBBBBBBBBB\r\nCCCCCCCCCCCCCCC\r\n$ ");
        feed(&mut t, enter);
        t.resize(10, 4, &mut NoScrollback);
        feed(&mut t, &enter.replace('h', "l").replace("\x1b[!p", ""));
        let all = [history_text(&t), (0..4).map(|y| row_text(&t, t.row(y))).collect()].concat();
        assert_eq!(all.concat(), "AAAAAAAAAAAAAAABBBBBBBBBBBBBBBCCCCCCCCCCCCCCC$", "{before:?} {enter:?}: {all:?}");
    }
}

#[test]
fn a_saved_cursor_far_right_puts_no_blank_row_into_the_output() {
    // Review: a DECSC left right of the text is no reason to make its line longer.
    let mut t = term(40, 4);
    feed(&mut t, "ab\x1b[1;35H\x1b7\x1b[2;1Hcd\r\nef");
    t.resize(20, 4, &mut NoScrollback);
    assert_eq!(screen(&t), "ab\ncd\nef");
}

#[test]
fn text_below_a_cursor_moved_up_stays_when_the_cursor_can_keep_it_in_view() {
    // Review: a prompt with a status line under it (the cursor moved up): narrower, the
    // screen goes down for the rows below the cursor rather than drop them.
    let mut t = term_with_history(20, 5, 100);
    feed(&mut t, "line1\r\n> input\r\nstatus line here\r\nhint below it\x1b[2A\x1b[3G");
    t.resize(8, 5, &mut NoScrollback);
    let all = [history_text(&t), (0..5).map(|y| row_text(&t, t.row(y))).collect()].concat();
    assert_eq!(all.concat(), "line1> inputstatus line herehint below it");
    assert_eq!(row_text(&t, t.row(t.cursor().y)), "> input", "the cursor stays on its line");
}

#[test]
fn rows_erased_with_a_background_below_the_cursor_are_no_text_to_keep_in_view() {
    // Review: blanks with a colour under the prompt must not push its lines into history.
    let mut t = term_with_history(20, 6, 100);
    feed(&mut t, "\x1b[44m\x1b[2J\x1b[H\x1b[0maaaaaaaaaaaaaaaaaa\r\nbbbbbbbbbbbbbbbbbb\r\n$ ");
    t.resize(10, 6, &mut NoScrollback);
    assert_eq!(t.history_len(), 0, "{:?}", history_text(&t));
    assert_eq!(screen(&t).lines().next(), Some("aaaaaaaaaa"));
}

#[test]
fn rows_moved_by_il_and_dl_lose_the_lines_they_went_on_into() {
    // Review: IL and DL move rows away from what they wrapped into.
    let mut t = term(10, 4);
    feed(&mut t, "0123456789abc\r\nnext\x1b[2;1H\x1b[M");
    assert!(!t.row_flags(0).contains(RowFlags::WRAPPED), "its rest was deleted");
    t.resize(5, 4, &mut NoScrollback);
    assert_eq!(screen(&t), "01234\n56789\nnext");
    let mut t = term(10, 4);
    feed(&mut t, "0123456789abc\x1b[2;1H\x1b[L");
    assert!(!t.row_flags(0).contains(RowFlags::WRAPPED), "a blank row came between");
    t.resize(5, 5, &mut NoScrollback);
    assert_eq!(screen(&t), "01234\n56789\n\nabc");
}

#[test]
fn a_line_wrapped_at_the_bottom_of_a_region_stays_one_line() {
    // FR-VT-13: a region below the first row scrolls in place; a line wrapped at its bottom
    // goes on in the row the region opens there, as on the whole screen. It lost the wrap:
    // wider, it stayed two lines, and a copy split it.
    let all = |t: &Terminal| [history_text(t), (0..t.rows()).map(|y| row_text(t, t.row(y))).collect()].concat();
    let mut t = term_with_history(10, 6, 100);
    feed(&mut t, "top\x1b[2;5r\x1b[5;1H0123456789abc\x1b[r\x1b[6;1Hstatus");
    assert_eq!(screen(&t), "top\n\n\n0123456789\nabc\nstatus");
    assert!(t.row_flags(3).contains(RowFlags::WRAPPED), "the line goes on in the row below");
    assert!(!t.row_flags(3).contains(RowFlags::SPILL), "its last column is text, not padding");
    t.resize(20, 6, &mut NoScrollback);
    assert!(all(&t).contains(&"0123456789abc".to_string()), "{:?}", all(&t));
    // A wide character that did not fit the last column: the padding goes with the wrap.
    let mut t = term_with_history(10, 6, 100);
    feed(&mut t, "top\x1b[2;5r\x1b[5;1H012345678漢\x1b[r\x1b[6;1Hstatus");
    assert!(t.row_flags(3).contains(RowFlags::WRAPPED.union(RowFlags::SPILL)), "{:?}", t.row_flags(3));
    t.resize(20, 6, &mut NoScrollback);
    assert!(all(&t).contains(&"012345678漢".to_string()), "{:?}", all(&t));
    // The smallest region, two rows, and a line longer than it: the row above the region is not
    // the start of what is left of the line.
    let mut t = term_with_history(10, 6, 100);
    feed(&mut t, "top\x1b[2;3r\x1b[3;1H0123456789abcdefghijKLM\x1b[r");
    assert_eq!(screen(&t), "top\nabcdefghij\nKLM");
    assert!(!t.row_flags(0).contains(RowFlags::WRAPPED) && t.row_flags(1).contains(RowFlags::WRAPPED));
    // On the alternate screen a region from the first row scrolls in place too (FR-VT-17).
    let mut t = term_with_history(10, 6, 100);
    feed(&mut t, "\x1b[?1049h\x1b[1;5r\x1b[5;1H0123456789abc");
    assert_eq!(screen(&t), "\n\n\n0123456789\nabc");
    assert!(t.row_flags(3).contains(RowFlags::WRAPPED), "the alternate screen");
    // A row wrapped into the row below the region before the region was set: a line feed
    // at the region's bottom moves it away from its rest, which stays below.
    let mut t = term_with_history(10, 6, 100);
    feed(&mut t, "top\r\n\r\n0123456789abc\x1b[2;3r\x1b[3;1H\n\x1b[r");
    assert_eq!(screen(&t), "top\n0123456789\n\nabc");
    assert!(!t.row_flags(1).contains(RowFlags::WRAPPED), "its rest did not come along");
}

#[test]
fn ich_and_dch_keep_the_padding_and_fill_marks_true() {
    // Review: ICH pushes text into the padding column; DCH erases the freed end with the
    // background, a fill.
    let mut t = term(5, 3);
    feed(&mut t, "abcd漢x\x1b[1;1H\x1b[@");
    t.resize(8, 3, &mut NoScrollback);
    assert_eq!(screen(&t), " abcd漢x", "d was pushed into the last column: text, not padding");
    let mut t = term(6, 2);
    feed(&mut t, "abcdef\x1b[44m\x1b[1;1H\x1b[2P");
    t.resize(8, 2, &mut NoScrollback);
    assert_eq!(t.styles().get(t.row(0)[7].style()).bg, Color::indexed(4), "the fill reaches the new end");
}

fn replay(name: &str, cols: usize, rows: usize) -> Terminal {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(format!("{name}.bytes"));
    let bytes = std::fs::read(path).unwrap();
    let mut t = term_with_history(cols, rows, 2000);
    for part in bytes.chunks(4096) {
        t.advance(part, &mut NoScrollback);
        t.clear_responses();
    }
    t
}

#[test]
fn recordings_look_the_same_after_a_resize_there_and_back() {
    // FR-VT-13, the roadmap's acceptance: ls, git log, Claude Code (and wide text), recorded
    // at 100x30, narrower and back, wider and back: every cell, flag and the cursor.
    for name in ["ls-colors", "git-log-graph", "claude-start", "unicode"] {
        for width in [61, 33, 137] {
            let mut t = replay(name, 100, 30);
            let before = dump(&t);
            let text: String = {
                let mut s = String::new();
                for (cells, _) in &before.0 {
                    for c in cells {
                        if let Some(ch) = Cell::from_raw(*c).char() {
                            s.push(ch);
                        }
                    }
                }
                s
            };
            t.resize(width, 30, &mut NoScrollback);
            // In between nothing is lost: the same characters in the same order.
            let (mid, _) = dump(&t);
            let mid_text: String =
                mid.iter().flat_map(|(cells, _)| cells.iter().filter_map(|c| Cell::from_raw(*c).char())).collect();
            assert_eq!(mid_text, text, "{name} at {width} columns keeps every character");
            t.resize(100, 30, &mut NoScrollback);
            assert!(dump(&t) == before, "{name}: 100 -> {width} -> 100 columns differs");
        }
    }
}

/// Output of a shell session in pieces: words, wide characters, clusters, colours, erasing
/// and editing within the row, line breaks. Not the cursor going up to write over rows it
/// left (CUU, IL, DL, scroll regions): wrapped rows written over keep their old joins, and
/// no width gives back the same rows then; tests/fuzz.rs resizes such output and checks
/// that the screen stays whole.
fn output() -> impl Strategy<Value = String> {
    let piece = prop_oneof![
        4 => "[a-z]{1,12}".prop_map(String::from),
        2 => Just(" ".to_string()),
        2 => Just("漢字".to_string()),
        1 => Just("👍🏽".to_string()),
        1 => Just("e\u{301}".to_string()),
        2 => Just("\r\n".to_string()),
        1 => (0u8..8).prop_map(|c| format!("\x1b[3{c}m")),
        1 => (0u8..8).prop_map(|c| format!("\x1b[4{c}m")),
        1 => Just("\x1b[0m".to_string()),
        1 => Just("\x1b[K".to_string()),
        1 => Just("\r".to_string()),
        1 => Just("\x08".to_string()),
        1 => Just("\t".to_string()),
        1 => (1u8..4).prop_map(|n| format!("\x1b[{n}X")),
        1 => (1u8..4).prop_map(|n| format!("\x1b[{n}P")),
        1 => (1u8..4).prop_map(|n| format!("\x1b[{n}@")),
        1 => Just("\x1b[1K".to_string()),
        1 => Just("\x1b[2K".to_string()),
        1 => Just("\x1b[J".to_string()),
        1 => (1u8..30).prop_map(|n| format!("\x1b[{n}G")),
    ];
    prop::collection::vec(piece, 0..120).prop_map(|v| v.concat())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(500))]

    #[test]
    fn there_and_back_gives_the_same_cells(text in output(), wide in 2usize..50, narrow in 2usize..50, rows in 1usize..10) {
        // FR-VT-13: a width and back restore every cell, the line breaks and the cursor,
        // while the rows fit the hot history.
        let mut t = term_with_history(wide, rows, 10_000);
        feed(&mut t, &text);
        // What follows the cursor is dropped when it does not fit the narrower screen
        // below it, as rows below the cursor always were. Then compared is what comes before
        // the cursor's row: with the rest of its line gone, a cursor at the start of a row
        // reads as one after the text, and goes back to wait at the end of the row above.
        // Where the screen starts may move by a row (a row the old screen began in the
        // middle of), what is in the rows and where the cursor is in them may not.
        let upto = |t: &Terminal, cursor_too: bool| {
            let (mut rows, cursor) = content_with(t, RowFlags::WRAPPED.raw());
            let y = cursor.1;
            if cursor_too {
                rows.truncate(y + 1);
                rows.resize(y + 1, (Vec::new(), 0));
                if let Some((cells, flags)) = rows.last_mut() {
                    cells.truncate(cursor.0);
                    *flags = 0;
                }
                return (rows, Some(cursor));
            }
            // The rows of lines that end before the cursor's line.
            let mut line = y;
            while line > 0 && rows[line - 1].1 & RowFlags::WRAPPED.raw() != 0 {
                line -= 1;
            }
            rows.truncate(line);
            (rows, None)
        };
        let chars = |t: &Terminal| {
            let (rows, _) = dump_with(t, 0);
            rows.iter().flat_map(|(cells, _)| cells.iter().filter(|c| !Cell::from_raw(**c).is_empty())).count()
        };
        // A cursor moved onto the padding a wide character left at the end of a row is on no
        // character: at another width the padding is not there, and it goes to the wide one.
        let on_padding = |t: &Terminal| {
            let (x, y) = (t.cursor().x, t.cursor().y);
            x + 1 == t.cols() && t.row_flags(y).contains(RowFlags::SPILL) && y + 1 < t.rows()
                && t.row(y + 1)[0].kind() == ferma_core::CellKind::Wide
        };
        let (all, kept) = (upto(&t, true), upto(&t, false));
        let total = chars(&t);
        let padding = on_padding(&t);
        t.resize(narrow, rows, &mut NoScrollback);
        let dropped = chars(&t) < total || padding;
        t.resize(wide, rows, &mut NoScrollback);
        if dropped {
            // The rows that came before the cursor's line, as many as there were.
            let (mut after, _) = content_with(&t, RowFlags::WRAPPED.raw());
            after.truncate(kept.0.len());
            prop_assert!(after == kept.0, "{wide} -> {narrow} -> {wide} differs before the cursor's line");
        } else {
            prop_assert!(upto(&t, true) == all, "{wide} -> {narrow} -> {wide} differs");
        }
    }
}
