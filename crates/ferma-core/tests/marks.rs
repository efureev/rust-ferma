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

#[test]
fn a_cleared_screen_takes_the_marks_with_it() {
    // Review: Ctrl+L in zsh (ED 2, the prompt drawn again without A) left the marks on the
    // blank rows; the next commands' C and D then landed on them: a red mark beside `true`,
    // a grey one for good beside `echo y`.
    let mut t = term_with_history(20, 6, 100);
    feed(&mut t, &format!("{A}$ false\r\n{C}{}{A}$ echo x\r\n{C}x\r\n{}{A}$ ", d(1), d(0)));
    feed(&mut t, "\x1b[H\x1b[2J$ ");
    assert!(all_marks(&t).iter().all(|&m| m == 0), "nothing left: {:?}", all_marks(&t));
    feed(&mut t, &format!("true\r\n{C}{}{A}$ echo y\r\n{C}y\r\n{}{A}$ ", d(0), d(0)));
    assert_eq!(marks(t.row_flags(0)), 0, "true ran after a prompt nobody marked");
    assert_eq!(marks(t.row_flags(1)), RowFlags::PROMPT.union(RowFlags::DONE).raw(), "echo y ended well");
    assert_eq!(marks(t.row_flags(3)), RowFlags::PROMPT.raw(), "the prompt that waits");
}

#[test]
fn erasing_below_keeps_the_marks_of_the_prompt_row() {
    // A shell redraws its prompt with ED 0 from the prompt's row: its mark stays.
    let mut t = term_with_history(20, 6, 100);
    feed(&mut t, &format!("{A}$ ls\r\n"));
    feed(&mut t, "\x1b[1;1H\x1b[J$ ls -l");
    assert_eq!(marks(t.row_flags(0)), RowFlags::PROMPT.raw());
}

#[test]
fn a_prompt_on_a_row_that_continues_a_line_keeps_its_mark_through_a_reflow() {
    // Review: output without a newline at its end (printf '%0100d' 0) wraps, the prompt
    // starts on the wrapped row, and a resize dropped its mark for good.
    let mut t = term_with_history(10, 6, 100);
    feed(&mut t, &format!("{}{A}$ t\r\n{C}{}", "0".repeat(15), d(0)));
    let done = RowFlags::PROMPT.union(RowFlags::DONE).raw();
    assert_eq!(marks(t.row_flags(1)), done);
    t.resize(40, 6, &mut NoScrollback);
    assert!(t.visible_text().starts_with("000000000000000$ t"), "{}", t.visible_text());
    assert_eq!(marks(t.row_flags(0)), done, "one line now: the mark is on it");
    // Narrow again: where in that one row the prompt started is not kept, so the mark goes
    // to the first row of the line; it stays with its line and is not lost.
    t.resize(10, 6, &mut NoScrollback);
    let at = t.visible_text().lines().position(|l| l.contains('$')).unwrap();
    let marked: Vec<usize> = (0..6).filter(|&y| marks(t.row_flags(y)) != 0).collect();
    assert_eq!(marked.len(), 1, "{:?}", all_marks(&t));
    assert!(marked[0] <= at, "on the prompt's line: {marked:?}, prompt on {at}");
    assert!(
        (marked[0]..at).all(|y| t.row_flags(y).contains(RowFlags::WRAPPED)),
        "one line from the mark to the prompt"
    );
    assert_eq!(marks(t.row_flags(marked[0])), done);
}

#[test]
fn after_a_cleared_screen_a_result_does_not_reach_an_older_prompt() {
    // Review: after Ctrl+L the next command's C and D found the empty prompt of an Enter
    // pressed earlier, now in history: a red mark beside an empty prompt.
    let mut t = term_with_history(20, 6, 100);
    feed(&mut t, &format!("{A}$ echo a\r\n{C}a\r\n{}", d(0)));
    for _ in 0..8 {
        feed(&mut t, &format!("{A}$ \r\n"));
    }
    feed(&mut t, &format!("{A}$ "));
    t.drain_events().for_each(drop);
    feed(&mut t, "\x1b[H\x1b[2J$ ");
    assert_eq!(
        t.drain_events().collect::<Vec<_>>(),
        [Event::PromptsErased { count: 6, newest: true }],
        "the prompts on the screen went"
    );
    feed(&mut t, &format!("false\r\n{C}{}", d(1)));
    let history: Vec<u8> = (0..t.history_len()).map(|i| marks(t.history_row_flags(i))).collect();
    assert!(
        history
            .iter()
            .all(|&m| m == 0 || m == RowFlags::PROMPT.raw() || m == RowFlags::PROMPT.union(RowFlags::DONE).raw()),
        "{history:?}"
    );
    assert_eq!(marks(t.row_flags(0)), 0, "the prompt of false was not marked: nothing to put its result on");
    assert!(t.drain_events().all(|e| !matches!(e, Event::CommandStart | Event::CommandEnd(_))), "nor told");
    feed(&mut t, &format!("{A}$ true\r\n{C}{}{A}$ ", d(0)));
    assert_eq!(marks(t.row_flags(1)), RowFlags::PROMPT.union(RowFlags::DONE).raw(), "the next prompt counts again");
}

#[test]
fn a_reset_cuts_the_marks_too() {
    let mut t = term_with_history(20, 6, 100);
    feed(&mut t, &format!("{A}$ \r\n{A}$ reset\r\n{C}\x1bc{}{A}$ ", d(0)));
    // Only the prompt after the reset is left, and the result of reset went nowhere.
    let all = all_marks(&t);
    assert_eq!(all.iter().filter(|&&m| m != 0).count(), 1, "{all:?}");
    assert!(all.iter().all(|&m| m == 0 || m == RowFlags::PROMPT.raw()), "no result anywhere: {all:?}");
}

#[test]
fn a_prompt_after_output_that_fills_its_row_starts_on_the_next_row() {
    // Review: printf '%010d' at 10 columns leaves the cursor waiting to wrap; the A that
    // came then marked the row of the zeros, and the prompt was on the next one.
    let mut t = term_with_history(10, 6, 100);
    feed(&mut t, &format!("{}{A}$ x\r\n{C}{}", "0".repeat(10), d(0)));
    assert_eq!(marks(t.row_flags(0)), 0, "the output row");
    assert_eq!(marks(t.row_flags(1)), RowFlags::PROMPT.union(RowFlags::DONE).raw(), "the prompt row");
    // The same with a carriage return before the prompt: it stays on the row of the zeros.
    let mut t = term_with_history(10, 6, 100);
    feed(&mut t, &format!("{}{A}\r$ x\r\n{C}{}", "0".repeat(10), d(0)));
    assert_eq!(marks(t.row_flags(0)), RowFlags::PROMPT.union(RowFlags::DONE).raw());
}

#[test]
fn erasing_older_prompts_below_the_prompt_keeps_its_command_marked() {
    // Review: zsh drew its prompt at the top (after printf '\e[H') and its ED 0 erased the old
    // prompts below; those were taken for the newest, and false got no mark.
    let mut t = term_with_history(20, 8, 100);
    feed(&mut t, &format!("x\r\n{A}$ true\r\n{C}{}{A}$ echo hi\r\n{C}hi\r\n{}", d(0), d(0)));
    // The output of printf '\e[H', then the prompt as zsh draws it.
    feed(&mut t, &format!("\x1b[H{A}$ \x1b[J"));
    let events: Vec<Event> = t.drain_events().collect();
    assert!(events.contains(&Event::PromptsErased { count: 2, newest: false }), "{events:?}");
    feed(&mut t, &format!("false\r\n{C}{}{A}$ ", d(1)));
    assert_eq!(
        marks(t.row_flags(0)),
        RowFlags::PROMPT.union(RowFlags::DONE).union(RowFlags::FAILED).raw(),
        "false failed"
    );
    // The same with ED 1 above a prompt on the last row.
    let mut t = term_with_history(20, 4, 100);
    feed(&mut t, &format!("{A}$ a\r\n{C}{}{A}$ b\r\n{C}{}\x1b[4;1H{A}$ \x1b[1J", d(0), d(0)));
    let events: Vec<Event> = t.drain_events().collect();
    assert!(events.contains(&Event::PromptsErased { count: 2, newest: false }), "{events:?}");
    feed(&mut t, &format!("x{C}{}", d(4)));
    assert_eq!(marks(t.row_flags(3)), RowFlags::PROMPT.union(RowFlags::DONE).union(RowFlags::FAILED).raw());
}

#[test]
fn a_restored_terminal_keeps_the_state_of_its_marks() {
    // Review: after a hand-over C and D reached the old empty prompt again (the cut was lost),
    // and a prompt waiting for its row lost its mark.
    let mut t = term_with_history(20, 6, 100);
    for _ in 0..8 {
        feed(&mut t, &format!("{A}$ \r\n"));
    }
    feed(&mut t, &format!("{A}$ \x1b[H\x1b[2J$ "));
    let mut r = Terminal::restore(
        ferma_core::Config { max_history: 100, ..ferma_core::Config::default() },
        &t.snapshot(),
        &mut NoScrollback,
    )
    .unwrap();
    feed(&mut r, &format!("false\r\n{C}{}", d(1)));
    let all = all_marks(&r);
    assert!(all.iter().all(|&m| m == 0 || m == RowFlags::PROMPT.raw()), "no result anywhere: {all:?}");
    // A waiting for its row.
    let mut t = term_with_history(10, 6, 100);
    feed(&mut t, &format!("{}{A}", "0".repeat(10)));
    let mut r = Terminal::restore(
        ferma_core::Config { max_history: 100, ..ferma_core::Config::default() },
        &t.snapshot(),
        &mut NoScrollback,
    )
    .unwrap();
    feed(&mut r, "$ x");
    assert_eq!(marks(r.row_flags(1)), RowFlags::PROMPT.raw(), "the prompt is on its own row");
    // A snapshot of format 1 (without that state) is still read.
    let mut old = t.snapshot();
    old[4] = 1;
    old.pop();
    assert!(
        Terminal::restore(
            ferma_core::Config { max_history: 100, ..ferma_core::Config::default() },
            &old,
            &mut NoScrollback
        )
        .is_some()
    );
}

#[test]
fn a_program_that_clears_from_the_top_erases_the_newest_prompts() {
    // Review: python printed \e[H\e[J with an old prompt on the top row; the prompts it
    // erased were taken for older ones, and the result of python went on the prompt of clear.
    for top in [format!("{A}$ clear\r\n{C}{}", d(0)), format!("{A}$ \r\n")] {
        let mut t = term_with_history(20, 8, 100);
        feed(&mut t, &top);
        feed(&mut t, &format!("{A}$ true\r\n{C}{}{A}$ python3 s.py\r\n{C}", d(0)));
        let before = marks(t.row_flags(0));
        t.drain_events().for_each(drop);
        feed(&mut t, &format!("\x1b[H\x1b[Jout1\r\nout2\r\n{}{A}$ ", d(1)));
        let events: Vec<Event> = t.drain_events().collect();
        assert!(events.contains(&Event::PromptsErased { count: 2, newest: true }), "{events:?}");
        assert!(
            !events.iter().any(|e| matches!(e, Event::CommandEnd(_))),
            "the result of python went nowhere: {events:?}"
        );
        assert_eq!(marks(t.row_flags(0)), before, "the top prompt keeps what it had");
        assert_eq!(marks(t.row_flags(1)), 0, "out1 is output");
        assert_eq!(marks(t.row_flags(2)), RowFlags::PROMPT.raw(), "the new prompt");
    }
}

#[test]
fn the_prompt_being_drawn_is_known_after_a_resize_and_a_restore() {
    // Review: its absolute row changed with a reflow (or was lost with a hand-over), and an
    // ED 0 below it then counted the older prompts it erased as the newest.
    let out = "x".repeat(30);
    let setup = |t: &mut Terminal| {
        for i in 0..4 {
            feed(t, &format!("{A}$ c{i}\r\n{C}{out}\r\n{}", d(0)));
        }
        feed(t, &format!("\x1b[H{A}$ "));
    };
    let mut t = term_with_history(20, 8, 100);
    setup(&mut t);
    t.resize(40, 8, &mut NoScrollback);
    t.drain_events().for_each(drop);
    feed(&mut t, "\r\x1b[J");
    let events: Vec<Event> = t.drain_events().collect();
    assert!(events.iter().all(|e| !matches!(e, Event::PromptsErased { newest: true, .. })), "{events:?}");
    feed(&mut t, &format!("$ ls\r\n{C}{}", d(2)));
    assert_eq!(
        marks(t.row_flags(0)),
        RowFlags::PROMPT.union(RowFlags::DONE).union(RowFlags::FAILED).raw(),
        "ls marked"
    );
    // A hand-over while the prompt is drawn.
    let mut t = term_with_history(20, 8, 100);
    setup(&mut t);
    let config = ferma_core::Config { max_history: 100, ..ferma_core::Config::default() };
    let mut r = Terminal::restore(config, &t.snapshot(), &mut NoScrollback).unwrap();
    feed(&mut r, "\r\x1b[J");
    let events: Vec<Event> = r.drain_events().collect();
    assert!(events.iter().all(|e| !matches!(e, Event::PromptsErased { newest: true, .. })), "{events:?}");
    feed(&mut r, &format!("$ ls\r\n{C}{}", d(2)));
    assert_eq!(marks(r.row_flags(0)), RowFlags::PROMPT.union(RowFlags::DONE).union(RowFlags::FAILED).raw());
}

#[test]
fn a_hand_over_while_a_command_runs_keeps_its_prompt_current() {
    // Review: after a restore the prompt being drawn was guessed from the rows, and an old
    // empty prompt on the cursor's row (the program moved the cursor up) was taken for it.
    let mut t = term_with_history(20, 8, 100);
    feed(&mut t, &format!("{A}$ \r\n{A}$ true\r\n{C}{}{A}$ python3 s.py\r\n{C}\x1b[H", d(0)));
    let config = ferma_core::Config { max_history: 100, ..ferma_core::Config::default() };
    let mut r = Terminal::restore(config, &t.snapshot(), &mut NoScrollback).unwrap();
    feed(&mut r, &format!("\x1b[Jout1\r\nout2\r\n{}{A}$ ", d(1)));
    let events: Vec<Event> = r.drain_events().collect();
    assert!(events.contains(&Event::PromptsErased { count: 2, newest: true }), "{events:?}");
    assert!(!events.iter().any(|e| matches!(e, Event::CommandEnd(_))), "{events:?}");
    assert_eq!(marks(r.row_flags(0)), RowFlags::PROMPT.raw(), "the old empty prompt keeps what it had");
}

const FAILED_MARK: u8 = 8 | 16 | 32;

#[test]
fn a_command_in_the_alternate_screen_ends_on_its_prompt_after_a_resize() {
    // Review: a resize while vim was open lost the prompt, and the command ran for good.
    let mut t = term_with_history(20, 6, 100);
    feed(&mut t, &format!("{A}$ vim\r\n{C}\x1b[?1049hvim"));
    t.resize(30, 5, &mut NoScrollback);
    feed(&mut t, &format!("\x1b[?1049l{}", d(1)));
    let all = all_marks(&t);
    assert!(all.contains(&FAILED_MARK), "{all:?}");
}

#[test]
fn rows_that_move_without_new_numbers_keep_their_prompt() {
    // Review: a scroll region (as apt draws its progress), an inserted line or a resize after
    // the cursor went up moved the prompt row away from the number kept for it.
    type Moves = Box<dyn Fn(&mut Terminal)>;
    let cases: [(&str, Moves); 4] = [
        ("region", Box::new(|t| feed(t, "\x1b[1;5r\x1b[5H\r\n1\r\n2\x1b[r\x1b[6H"))),
        ("region below the top", Box::new(|t| feed(t, "\x1b[2;5r\x1b[5H\r\n1\r\n2\x1b[r\x1b[6H"))),
        ("inserted line", Box::new(|t| feed(t, "\x1b[1H\x1b[L\x1b[6H"))),
        (
            "resize after the cursor went up",
            Box::new(|t| {
                feed(t, "\x1b[H");
                t.resize(20, 7, &mut NoScrollback);
            }),
        ),
    ];
    for (name, moves) in cases {
        let mut t = term_with_history(20, 6, 100);
        feed(&mut t, &format!("x\r\ny\r\n{A}$ \r\n{A}$ cmd\r\n{C}"));
        moves(&mut t);
        feed(&mut t, &d(1));
        let all = all_marks(&t);
        assert_eq!(all.iter().filter(|&&m| m == FAILED_MARK).count(), 1, "{name}: {all:?}");
        assert_eq!(
            all.iter().filter(|&&m| m & (16 | 32 | 64) != 0).count(),
            1,
            "{name}: no other row has a result: {all:?}"
        );
    }
}

#[test]
fn a_prompt_in_the_alternate_screen_leaves_the_outer_one_alone() {
    // Review: a shell in the alternate screen took the outer prompt's place for good; erasing
    // it there was taken for older prompts.
    let mut t = term_with_history(20, 6, 100);
    feed(&mut t, &format!("{A}$ x\r\n{C}\x1b[?1049h{A}in\r\n{C}{}\x1b[?1049l{}", d(0), d(1)));
    assert_eq!(marks(t.row_flags(0)), FAILED_MARK, "the outer command ended with its own code");
    let mut t = term_with_history(20, 6, 100);
    feed(&mut t, &format!("{A}$ x\r\n{C}\x1b[?1049h{A}in"));
    t.drain_events().for_each(drop);
    feed(&mut t, "\x1b[2J");
    assert_eq!(t.drain_events().collect::<Vec<_>>(), [Event::PromptsErased { count: 1, newest: true }]);
}

/// A snapshot of format 2 made from one of today's: the current prompt is not a flag of its
/// rows there, and its last byte has bit 1 when the prompt was erased.
fn as_format_2(mut s: Vec<u8>, erased: bool) -> Vec<u8> {
    s.truncate(s.len() - 8);
    s[4] = 2;
    let n = u32::from_le_bytes(s[17..21].try_into().unwrap()) as usize;
    for f in &mut s[21..21 + n] {
        *f &= !128;
    }
    if erased {
        *s.last_mut().unwrap() |= 2;
    }
    s
}

#[test]
fn a_snapshot_of_format_2_gives_its_command_the_right_prompt() {
    // Review: read from a fermad of the previous commit while vim was open, the prompt of the
    // command was lost; after a Ctrl+L the result went on an old empty prompt.
    let config = || ferma_core::Config { max_history: 100, ..ferma_core::Config::default() };
    let mut t = term_with_history(20, 6, 100);
    feed(&mut t, &format!("{A}$ \r\n{A}$ vim\r\n{C}\x1b[?1049hvim"));
    let mut r = Terminal::restore(config(), &as_format_2(t.snapshot(), false), &mut NoScrollback).unwrap();
    feed(&mut r, &format!("\x1b[?1049l{}", d(0)));
    assert_eq!(marks(r.row_flags(1)), RowFlags::PROMPT.union(RowFlags::DONE).raw(), "vim ended on its prompt");
    let mut t = term_with_history(20, 3, 100);
    for _ in 0..4 {
        feed(&mut t, &format!("{A}$ \r\n"));
    }
    feed(&mut t, &format!("{A}$ \x1b[H\x1b[2J$ "));
    let mut r = Terminal::restore(config(), &as_format_2(t.snapshot(), true), &mut NoScrollback).unwrap();
    feed(&mut r, &format!("ls\r\n{C}out\r\n{}", d(1)));
    let all = all_marks(&r);
    assert!(all.iter().all(|&m| m == 0 || m == RowFlags::PROMPT.raw()), "no result on an old prompt: {all:?}");
}

#[test]
fn a_prompt_that_left_the_screen_and_history_gets_nothing() {
    // Review: the slot of an evicted row waits empty until the ring comes round, and still
    // said it held the current prompt: D marked it and was told.
    for (cols, rows, history, alt) in [(20, 5, 10, false), (80, 24, 2000, false), (20, 5, 10, true), (20, 5, 0, false)]
    {
        let mut t = term_with_history(cols, rows, history);
        let lines = if history > 100 { history + 30 } else { 20 };
        let enter = if alt { "\x1b[?1049h" } else { "" };
        let mut out = format!("{enter}{A}$ seq\r\n{C}");
        for i in 0..lines {
            out.push_str(&format!("{i}\r\n"));
        }
        feed(&mut t, &out);
        t.drain_events().for_each(drop);
        feed(&mut t, &d(1));
        let events: Vec<Event> = t.drain_events().collect();
        assert!(events.is_empty(), "{cols}x{rows}, history {history}, alt {alt}: {events:?}");
    }
}

#[test]
fn the_output_of_a_command_begins_where_it_started() {
    // FR-HIS-8, Copy Last Command Output: the row of the cursor at OSC 133;C, as an absolute
    // row that stays its number while lines scroll into the history; none on the alternate
    // screen.
    let mut t = term_with_history(20, 4, 100);
    assert_eq!(t.output_row(), None);
    feed(&mut t, &format!("{A}$ ls\r\n{C}one\r\ntwo\r\nthree\r\nfour\r\n"));
    let first = t.output_row().expect("its row");
    // The prompt row is the first; the output the next one.
    assert_eq!(first, t.first_abs_row() + 1);
    feed(&mut t, &format!("{}{A}$ ", d(0)));
    assert_eq!(t.last_output(), Some((first, first + 4)), "four rows, D on the row after them");
    // Output that does not end its line: its row is in.
    feed(&mut t, &format!("x\r\n{C}partial{}{A}$ ", d(0)));
    let (from, end) = t.last_output().unwrap();
    assert_eq!(end - from, 1, "the row with 'partial'");
    // In the same chunk as its output: the row at C, not where the cursor ended.
    let mut u = term_with_history(20, 4, 100);
    feed(&mut u, &format!("{A}$ x\r\n{C}a\r\nb\r\nc\r\nd\r\ne\r\nf\r\n{}", d(0)));
    assert_eq!(u.last_output(), Some((u.first_abs_row() + 1, u.first_abs_row() + 7)));
    // The alternate screen: no rows of the primary; the last output stays as it was.
    let before = u.last_output();
    feed(&mut u, &format!("{A}$ vim\r\n\x1b[?1049h{C}x{}", d(0)));
    assert_eq!(u.last_output(), before);
}

/// The text of absolute rows `from..end` (hot history and screen), a row a line.
fn rows_text(t: &Terminal, from: u64, end: u64) -> Vec<String> {
    let first = t.first_abs_row();
    (from..end)
        .map(|abs| {
            let i = (abs - first) as usize;
            let cells = if i < t.history_len() { t.history_row(i) } else { t.row(i - t.history_len()) };
            cells.iter().map(|c| c.char().unwrap_or(' ')).collect::<String>().trim_end().to_string()
        })
        .collect()
}

#[test]
fn a_command_output_follows_its_text_through_a_resize_and_a_clear() {
    // Review: a new width lays lines out again and numbers rows anew; the rows of the output
    // go with their text, wider and narrower, while the command runs and after it ended. A
    // screen erased while it runs: what it prints after starts at the top.
    for (start, mid, after) in [(20, 60, 20), (60, 20, 60)] {
        let mut t = term_with_history(start, 6, 100);
        let long = "x".repeat(50);
        feed(&mut t, &format!("{A}$ {long}\r\n{C}out1\r\nout2\r\n"));
        t.resize(mid, 6, &mut NoScrollback);
        feed(&mut t, &format!("out3\r\n{}{A}$ ", d(0)));
        let (from, end) = t.last_output().unwrap();
        assert_eq!(rows_text(&t, from, end), ["out1", "out2", "out3"], "{start} → {mid}");
        // After it ended too.
        t.resize(after, 6, &mut NoScrollback);
        let (from, end) = t.last_output().unwrap();
        assert_eq!(rows_text(&t, from, end), ["out1", "out2", "out3"], "then → {after}");
    }
    let mut t = term_with_history(20, 6, 100);
    feed(&mut t, &format!("{A}$ x\r\n\r\n\r\n{C}before\r\n\x1b[H\x1b[2Jafter\r\nmore\r\n{}{A}$ ", d(0)));
    let (from, end) = t.last_output().unwrap();
    assert_eq!(rows_text(&t, from, end), ["after", "more"]);
}

#[test]
fn ctrl_l_and_a_clear_from_the_cursor_keep_the_right_rows() {
    // Review, round 2: Ctrl+L at the prompt (ED 2, the prompt redrawn without an A, as zsh's
    // integration does) then a command: its own rows, not the old ones; `\e[H\e[J` while a
    // command runs (the clear of scripts and tmux): its rows from the top.
    let mut t = term_with_history(20, 6, 100);
    feed(&mut t, &format!("{A}$ seq\r\n{C}1\r\n2\r\n{}{A}$ ", d(0)));
    // Ctrl+L: the screen erased, the prompt drawn again without its mark.
    feed(&mut t, "\x1b[H\x1b[2J$ echo hi\r\n");
    let (from, end) = t.last_output().unwrap();
    assert_eq!(end, from, "Ctrl+L: the old output is gone from the screen, nothing of it left");
    feed(&mut t, &format!("{C}hi\r\n{}{A}$ ", d(0)));
    let (from, end) = t.last_output().unwrap();
    assert_eq!(rows_text(&t, from, end), ["hi"]);
    // A clear from the cursor at the top while a command runs.
    feed(&mut t, &format!("\r\n{C}before\r\n\x1b[H\x1b[Jafter1\r\nafter2\r\n{}{A}$ ", d(0)));
    let (from, end) = t.last_output().unwrap();
    assert_eq!(rows_text(&t, from, end), ["after1", "after2"]);
}

#[test]
fn a_scroll_region_and_inserted_lines_keep_the_output_rows() {
    // FR-HIS-8: output that scrolls in a region (a progress line kept at the bottom, as apt
    // does) or that IL and DL move keeps its start with its text.
    let mut t = term_with_history(20, 7, 100);
    // A line on row 0, the prompt on row 1, the output from row 2; a region of rows 1..=5
    // (row 6 keeps a progress line; a region from row 0 scrolls into the history, FR-VT-17).
    // The output scrolls up past where it began: its start goes with it, then stays at the
    // region's top; the prompt and line1 scroll out of the region's top and are gone.
    feed(&mut t, &format!("before\r\n{A}$ apt\r\n{C}\x1b[2;6r\x1b[7;1Hprogress\x1b[3;1H"));
    feed(&mut t, "line1\r\nline2\r\nline3\r\nline4\r\nline5\r\nline6");
    feed(&mut t, &format!("\x1b[r\x1b[7;1H\r\n{}{A}$ ", d(0)));
    let (from, end) = t.last_output().unwrap();
    let rows = rows_text(&t, from, end);
    assert_eq!(rows.first().map(String::as_str), Some("line2"), "{rows:?}");
    assert!(rows.contains(&"line6".to_string()) && rows.contains(&"progress".to_string()), "{rows:?}");
    // DL of the row above the output pulls it up: the start goes with it; IL pushes it down.
    let mut u = term_with_history(20, 6, 100);
    feed(&mut u, &format!("{A}$ x\r\n{C}one\r\ntwo\r\n\x1b[1;1H\x1b[1M\x1b[3;1H{}{A}$ ", d(0)));
    let (from, end) = u.last_output().unwrap();
    assert_eq!(rows_text(&u, from, end), ["one", "two"], "DL above");
    let mut w = term_with_history(20, 6, 100);
    feed(&mut w, &format!("{A}$ x\r\n{C}one\r\ntwo\r\n\x1b[1;1H\x1b[2L\x1b[6;1H{}{A}$ ", d(0)));
    let (from, end) = w.last_output().unwrap();
    assert_eq!(rows_text(&w, from, end), ["one", "two"], "IL above");
    // Output scrolled wholly out of a region's top (one below row 0, FR-VT-17): nothing of
    // it is left to copy.
    let mut g = term_with_history(20, 6, 100);
    feed(&mut g, &format!("{A}$ x\r\n{C}one\r\ntwo\r\n{}{A}$ \x1b[2;4r\x1b[4;1H\n\n\n\n\x1b[r", d(0)));
    let (from, end) = g.last_output().unwrap();
    assert_eq!(from, end, "{:?}", rows_text(&g, from, end));
}

#[test]
fn rows_inserted_at_the_start_of_a_running_output_are_its_own() {
    // FR-HIS-8, review: a log above a status line (IL at the row the output began on, the
    // line, the status pushed down) kept only the status: the start went down with it.
    let mut t = term_with_history(30, 8, 100);
    feed(&mut t, &format!("{A}$ x\r\n{C}status"));
    feed(&mut t, "\r\x1b[Llog1\r\n\x1b[Llog2\r\n");
    feed(&mut t, &format!("\x1b[5;1H{}{A}$ ", d(0)));
    let (from, end) = t.last_output().unwrap();
    assert_eq!(rows_text(&t, from, end), ["log1", "log2", "status"]);
    // RI at the top of the screen after `clear` in the command: the line it opens is output.
    let mut u = term_with_history(30, 8, 100);
    feed(&mut u, &format!("{A}$ x\r\n{C}\x1b[H\x1b[2Jlast\x1b[H\x1bMfirst\x1b[3;1H{}{A}$ ", d(0)));
    let (from, end) = u.last_output().unwrap();
    assert_eq!(rows_text(&u, from, end), ["first", "last"]);
}

#[test]
fn scrolling_down_moves_the_output_too() {
    // FR-HIS-8, review: RI at a region's top and SD move an ended output down with its text;
    // rows pushed out of the region's bottom are gone.
    let ended = || {
        let mut t = term_with_history(20, 8, 100);
        feed(&mut t, &format!("{A}$ x\r\n{C}one\r\ntwo\r\n{}{A}$ ", d(0)));
        t
    };
    let mut t = ended();
    feed(&mut t, "\x1b[2;6r\x1b[2;1H\x1bM\x1b[r");
    let (from, end) = t.last_output().unwrap();
    assert_eq!(rows_text(&t, from, end), ["one", "two"], "RI");
    // SD 2 in rows 1..=3: "one" goes to the last row of the region, "two" out of it.
    let mut u = ended();
    feed(&mut u, "\x1b[2;4r\x1b[2T\x1b[r");
    let (from, end) = u.last_output().unwrap();
    assert_eq!(rows_text(&u, from, end), ["one"], "SD 2");
    // SD 3: all of it out.
    let mut w = ended();
    feed(&mut w, "\x1b[2;4r\x1b[3T\x1b[r");
    let (from, end) = w.last_output().unwrap();
    assert_eq!(from, end, "SD 3: {:?}", rows_text(&w, from, end));
}

#[test]
fn output_a_region_scrolls_into_the_history_is_all_copied() {
    // FR-VT-17, FR-HIS-8: apt's region from the first row to the one above its progress line:
    // the rows leaving its top go to the history and stay in the copy.
    let mut t = term_with_history(20, 6, 100);
    feed(&mut t, &format!("{A}$ apt\r\n{C}\x1b[1;5r\x1b[6;1Hprogress\x1b[2;1H"));
    let lines: Vec<String> = (1..=10).map(|i| format!("line{i}")).collect();
    feed(&mut t, &lines.join("\r\n"));
    feed(&mut t, &format!("\x1b[r\x1b[6;1H\r\n{}{A}$ ", d(0)));
    let (from, end) = t.last_output().unwrap();
    let mut want = lines.clone();
    want.push("progress".into());
    assert_eq!(rows_text(&t, from, end), want);
    // Review: an ended output below such a region stays with its text: rows 1..=2, a region
    // of rows 0..=1 scrolled once ("one" goes up, a new row opens above "two").
    let mut u = term_with_history(20, 6, 100);
    feed(&mut u, &format!("{A}$ x\r\n{C}one\r\ntwo\r\n{}{A}$ \x1b[1;2r\x1b[2;1H\n\x1b[r", d(0)));
    let (from, end) = u.last_output().unwrap();
    assert_eq!(rows_text(&u, from, end), ["one", "", "two"]);
}
