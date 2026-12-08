//! Command marks of shell integration (OSC 133, FR-HIS-8): the prompt row, the result of
//! the command typed after it, and how they stay with their line.

mod common;

use common::{feed, term_with_history};
use ferma_core::{Event, EvictedRow, NoScrollback, RowFlags, Scrollback, Terminal};

const A: &str = "\x1b]133;A\x07";
const C: &str = "\x1b]133;C\x07";

fn d(code: i32) -> String {
    format!("\x1b]133;D;{code}\x07")
}

fn marks(f: RowFlags) -> u8 {
    f.intersection(RowFlags::MARKS).raw()
}

/// Every row of history and screen with its marks.
fn all_marks(t: &Terminal) -> Vec<u8> {
    let mut v: Vec<u8> = (0..t.history_len()).map(|i| marks(t.history_row_flags(i))).collect();
    v.extend((0..t.rows()).map(|y| marks(t.row_flags(y))));
    v
}

#[test]
fn a_prompt_row_is_marked_and_its_command_gets_its_result() {
    let mut t = term_with_history(20, 6, 100);
    feed(&mut t, &format!("{A}$ ls\r\n"));
    assert_eq!(marks(t.row_flags(0)), RowFlags::PROMPT.raw(), "a prompt waiting for a command");
    feed(&mut t, &format!("{C}a b\r\n"));
    assert_eq!(marks(t.row_flags(0)), RowFlags::PROMPT.union(RowFlags::RUNNING).raw(), "ls runs");
    assert_eq!(marks(t.row_flags(1)), 0, "output rows carry no mark");
    feed(&mut t, &format!("{}{A}$ false\r\n", d(0)));
    assert_eq!(marks(t.row_flags(0)), RowFlags::PROMPT.union(RowFlags::DONE).raw(), "ls ended well");
    assert_eq!(marks(t.row_flags(2)), RowFlags::PROMPT.raw(), "the next prompt waits");
    feed(&mut t, &format!("{C}{}{A}$ ", d(1)));
    let failed = RowFlags::PROMPT.union(RowFlags::DONE).union(RowFlags::FAILED).raw();
    assert_eq!(marks(t.row_flags(2)), failed, "false failed");
    let events: Vec<Event> = t.drain_events().collect();
    let commands: Vec<&Event> =
        events.iter().filter(|e| matches!(e, Event::CommandStart | Event::CommandEnd(_))).collect();
    assert_eq!(
        commands,
        [&Event::CommandStart, &Event::CommandEnd(Some(0)), &Event::CommandStart, &Event::CommandEnd(Some(1))]
    );
}

#[test]
fn a_result_without_a_prompt_or_twice_changes_nothing() {
    let mut t = term_with_history(20, 4, 100);
    feed(&mut t, &format!("x\r\n{}", d(2)));
    assert!(all_marks(&t).iter().all(|&m| m == 0), "no prompt: nothing marked");
    feed(&mut t, &format!("{A}$ a\r\n{}{}", d(0), d(3)));
    assert_eq!(marks(t.row_flags(1)), RowFlags::PROMPT.union(RowFlags::DONE).raw(), "the first result counts");
    feed(&mut t, "\x1b]133;D\x07");
    assert_eq!(marks(t.row_flags(1)), RowFlags::PROMPT.union(RowFlags::DONE).raw());
}

#[test]
fn marks_stay_on_the_first_row_of_their_line_through_a_reflow() {
    // A long prompt line wraps at 10 columns; at 40 it is one row, back at 10 it wraps again.
    let mut t = term_with_history(10, 6, 100);
    feed(&mut t, &format!("{A}$ echo 1234567890abcdef\r\n{C}out\r\n{}{A}$ ", d(1)));
    let failed = RowFlags::PROMPT.union(RowFlags::DONE).union(RowFlags::FAILED).raw();
    let before = all_marks(&t);
    assert_eq!(before.iter().filter(|&&m| m == failed).count(), 1);
    t.resize(40, 6, &mut NoScrollback);
    let wide = all_marks(&t);
    assert_eq!(wide.iter().filter(|&&m| m == failed).count(), 1, "{wide:?}");
    assert_eq!(wide.iter().filter(|&&m| m == RowFlags::PROMPT.raw()).count(), 1, "{wide:?}");
    t.resize(10, 6, &mut NoScrollback);
    assert_eq!(all_marks(&t), before, "back where they were");
}

#[derive(Default)]
struct Flags(Vec<(u64, u8)>);

impl Scrollback for Flags {
    fn evict(&mut self, row: EvictedRow<'_>) {
        self.0.push((row.abs, marks(row.flags)));
    }
}

#[test]
fn marks_leave_with_their_rows_for_the_history() {
    let mut t = term_with_history(20, 3, 2);
    let mut sink = Flags::default();
    // Two rows of hot history: the rows scrolled further leave, with their marks.
    let text = format!("{A}$ a\r\n{C}{}{A}$ b\r\n1\r\n2\r\n3\r\n4\r\n5\r\n6\r\n", d(0));
    t.advance(text.as_bytes(), &mut sink);
    let prompts: Vec<(u64, u8)> = sink.0.iter().copied().filter(|(_, m)| *m != 0).collect();
    assert_eq!(prompts.first(), Some(&(0, RowFlags::PROMPT.union(RowFlags::DONE).raw())), "{:?}", sink.0);
}

#[test]
fn a_changed_mark_is_sent_again() {
    // Review of the live check: the result lands on a row printed long before, and a prompt
    // mark on a row whose cells stay the same; the window gets rows it is told are dirty.
    let mut t = term_with_history(20, 6, 100);
    feed(&mut t, &format!("{A}$ ls\r\na\r\nb\r\n"));
    t.clear_dirty();
    feed(&mut t, C);
    assert_eq!(t.dirty_rows().collect::<Vec<_>>(), [0], "the prompt row of ls, now running");
    t.clear_dirty();
    feed(&mut t, &d(0));
    assert_eq!(t.dirty_rows().collect::<Vec<_>>(), [0], "the prompt row of ls");
    t.clear_dirty();
    feed(&mut t, A);
    assert_eq!(t.dirty_rows().collect::<Vec<_>>(), [3], "the row the next prompt starts on");
}
