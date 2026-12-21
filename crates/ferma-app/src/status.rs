//! FR-WIN-6: the session line under the terminal: the folder and the git branch on the left,
//! the command running and the last one that ended on the right. Made into two pictures for
//! layers of their own (ADR-0018): this module only says what they hold, cell by cell, and
//! when the text changes next by itself (a running time).

use crate::draw::Tab;
use ferma_render::Rgba;
use std::time::{Duration, Instant};

/// Colours of the line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Colors {
    pub text: Rgba,
    pub dim: Rgba,
    pub hover: Rgba,
    pub run: Rgba,
    pub ok: Rgba,
    pub bad: Rgba,
    /// FR-AG-13: a share that fills up (context, limits from 70%).
    pub warn: Rgba,
}

/// One side of the line: a char a cell (NUL for the right half of a wide one).
pub type Cells = Vec<(char, Rgba)>;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Line {
    pub left: Cells,
    pub right: Cells,
    /// Cells of the folder in `left`: a click there shows it in Finder.
    pub path: Option<(usize, usize)>,
    /// When the text changes by itself next (the running time); None: only with news.
    pub tick: Option<Duration>,
}

/// Room between the two sides, in cells.
const GAP: usize = 3;
/// A running command shows its time from this on: a short one does not flicker.
const SHOW_TIME_AFTER: Duration = Duration::from_secs(3);
/// A running command shows at all from this on: one that ends at once (ls) does not flash a
/// mark for a frame between its start and its end.
const SHOW_RUN_AFTER: Duration = Duration::from_millis(300);

/// The line of `tab` in `cols` cells, `home` shown as ~.
pub fn line(tab: &Tab, home: &str, cols: usize, now: Instant, c: &Colors, hover: bool) -> Line {
    let path = shown_path(&tab.cwd, home);
    let running = tab.running.as_ref().map(|(name, t)| (name.as_str(), now.saturating_duration_since(*t)));
    let tick = running.map(|(_, d)| next_change(d));
    // From the fullest to the barest: each step gives up one thing (docs: ADR-0018).
    // (path, last command, name of the running one, name of the last one, branch)
    let steps: [(Fold, bool, bool, bool, bool); 7] = [
        (Fold::Full, true, true, true, true),
        (Fold::Full, true, true, false, true),
        (Fold::Middle, true, true, false, true),
        (Fold::Middle, false, true, false, true),
        (Fold::Middle, false, false, false, true),
        (Fold::Middle, false, false, false, false),
        (Fold::Last, false, false, false, false),
    ];
    let mut out = Line::default();
    for (i, &(fold, last, run_name, last_name, branch)) in steps.iter().enumerate() {
        out = Line { tick, ..Line::default() };
        let start = 1;
        push(&mut out.left, " ", c.dim);
        let p = fold.apply(&path);
        push_path(&mut out.left, &p, if hover { c.hover } else { c.text }, c.dim);
        out.path = Some((start, out.left.len()));
        if branch && !tab.branch.is_empty() {
            push(&mut out.left, "   ⎇ ", c.dim);
            push(&mut out.left, &tab.branch, c.text);
        }
        if let Some((name, d)) = running.filter(|r| r.1 >= SHOW_RUN_AFTER) {
            push(&mut out.right, "●", c.run);
            if run_name && !name.is_empty() {
                push(&mut out.right, " ", c.dim);
                push(&mut out.right, name, c.text);
            }
            if d >= SHOW_TIME_AFTER {
                push(&mut out.right, &format!(" {}", running_time(d)), c.dim);
            }
        }
        if let Some((name, code, ms)) = tab.last.as_ref().filter(|_| last) {
            if !out.right.is_empty() {
                push(&mut out.right, "   ", c.dim);
            }
            if *code == 0 {
                push(&mut out.right, "✓ ", c.ok);
            } else {
                push(&mut out.right, &format!("✗ {code} "), c.bad);
            }
            if last_name && !name.is_empty() {
                push(&mut out.right, name, c.text);
                push(&mut out.right, " ", c.dim);
            }
            push(&mut out.right, &took(*ms), c.dim);
        }
        if !out.right.is_empty() {
            push(&mut out.right, " ", c.dim);
        }
        let fits = out.left.len() + gap(&out.right) + out.right.len() <= cols;
        if fits || i == steps.len() - 1 {
            break;
        }
    }
    // Still too wide (a very narrow window): the right side goes, then the path is cut.
    if out.left.len() + gap(&out.right) + out.right.len() > cols {
        out.right.clear();
        out.left.truncate(cols);
        // Not half of a wide character: its right half (NUL) is gone with the cut.
        if out.left.len() == cols && cols > 0 && left_wide_at(&out.left, cols - 1) {
            out.left.pop();
        }
        out.path = out.path.map(|(a, b)| (a.min(cols), b.min(cols)));
    }
    out
}

/// FR-AG-13: what the agent of `tab` tells of itself after the folder and the branch — its model,
/// its effort, how full its context is — and the account's limits (`limits`: their texts and how
/// urgent they are) at the end of the right side, where there is room: the limits give way first,
/// then the effort, then the model. Nothing for a tab with no agent.
pub fn agent(line: &mut Line, tab: &Tab, limits: &[(String, crate::tabbar::Level)], cols: usize, c: &Colors) {
    use crate::tabbar::{Level, level};
    if tab.agent.is_none() {
        return;
    }
    let ink = |lv: Level, calm: Rgba| match lv {
        Level::Calm => calm,
        Level::Warn => c.warn,
        Level::Bad => c.bad,
    };
    for (with_limits, with_effort, with_model) in
        [(true, true, true), (false, true, true), (false, false, true), (false, false, false)]
    {
        let mut seg = Cells::new();
        let sep = |seg: &mut Cells| {
            if !seg.is_empty() {
                push(seg, " · ", c.dim);
            }
        };
        if with_model && !tab.model.is_empty() {
            push(&mut seg, &tab.model, c.text);
        }
        if with_effort && !tab.effort.is_empty() {
            sep(&mut seg);
            push(&mut seg, &tab.effort, c.dim);
        }
        if let Some(share) = tab.context {
            sep(&mut seg);
            push(&mut seg, "context ", c.dim);
            push(&mut seg, &format!("{share}%"), ink(level(share, crate::tabbar::CONTEXT_SHOWN), c.text));
        }
        let mut left = line.left.clone();
        if !seg.is_empty() {
            push(&mut left, "   ", c.dim);
            left.extend(seg);
        }
        let mut right = line.right.clone();
        if with_limits && !limits.is_empty() {
            let mut add = Cells::new();
            for (i, (text, lv)) in limits.iter().enumerate() {
                push(&mut add, if i == 0 { "" } else { "   " }, c.dim);
                push(&mut add, text, ink(*lv, c.dim));
            }
            if right.is_empty() {
                push(&mut right, " ", c.dim);
            } else {
                push(&mut right, "  ", c.dim);
            }
            right.extend(add);
            push(&mut right, " ", c.dim);
        }
        if left.len() + gap(&right) + right.len() <= cols {
            (line.left, line.right) = (left, right);
            return;
        }
    }
}

/// `word` in place of the right side for a moment (a copy, NFR-SEC-3): a mark, then the word.
/// The left side gives way as for the right one (`line`).
pub fn note(line: &mut Line, word: &str, cols: usize, c: &Colors) {
    line.right.clear();
    push(&mut line.right, "✓ ", c.ok);
    push(&mut line.right, word, c.text);
    push(&mut line.right, " ", c.dim);
    if line.left.len() + gap(&line.right) + line.right.len() > cols {
        let room = cols.saturating_sub(line.right.len() + GAP);
        line.left.truncate(room);
        if line.left.len() == room && room > 0 && left_wide_at(&line.left, room - 1) {
            line.left.pop();
        }
        line.path = line.path.map(|(a, b)| (a.min(room), b.min(room)));
        if line.right.len() > cols {
            line.right.truncate(cols);
        }
    }
}

/// Room between the sides: none when the right one is empty.
fn gap(right: &Cells) -> usize {
    if right.is_empty() { 0 } else { GAP }
}

/// The cell `i` holds the left half of a wide character whose right half was cut away.
fn left_wide_at(cells: &Cells, i: usize) -> bool {
    ferma_core::find::cells(cells[i].0) == 2
}

#[derive(Clone, Copy)]
enum Fold {
    Full,
    /// ~/projects/…/ferma-app
    Middle,
    /// ferma-app
    Last,
}

impl Fold {
    fn apply(self, path: &str) -> String {
        let parts: Vec<&str> = path.split('/').collect();
        match self {
            Fold::Full => path.to_string(),
            Fold::Middle if parts.len() > 3 => format!("{}/{}/…/{}", parts[0], parts[1], parts[parts.len() - 1]),
            Fold::Middle => path.to_string(),
            Fold::Last => {
                parts.iter().rev().find(|p| !p.is_empty()).map_or_else(|| path.to_string(), |p| p.to_string())
            }
        }
    }
}

/// The folder with the home folder as ~.
pub fn shown_path(cwd: &str, home: &str) -> String {
    if !home.is_empty() && home != "/" {
        if cwd == home {
            return "~".into();
        }
        if let Some(rest) = cwd.strip_prefix(home).filter(|r| r.starts_with('/')) {
            return format!("~{rest}");
        }
    }
    cwd.to_string()
}

fn push(out: &mut Cells, s: &str, color: Rgba) {
    for ch in s.chars() {
        let w = ferma_core::find::cells(ch);
        if w == 0 {
            continue;
        }
        out.push((ch, color));
        if w == 2 {
            out.push(('\0', color));
        }
    }
}

/// Names bright, slashes dim.
fn push_path(out: &mut Cells, path: &str, text: Rgba, dim: Rgba) {
    for (i, part) in path.split('/').enumerate() {
        if i > 0 {
            push(out, "/", dim);
        }
        push(out, part, if part == "…" { dim } else { text });
    }
}

/// How long a command took: "40 ms", "1.2 s", "41 s", "3 min", "1 h 05 min".
pub fn took(ms: u32) -> String {
    match ms {
        0..1000 => format!("{ms} ms"),
        // Up to where a tenth would round to 10.0: from there whole seconds.
        1000..9_950 => format!("{:.1} s", f64::from(ms) / 1000.0),
        // To the nearest second (9.96 s is 10 s), not cut down as a running time is.
        _ => running_time(Duration::from_millis(u64::from(ms) + 500)),
    }
}

/// A running time to the second for the first minute, then to the minute.
pub fn running_time(d: Duration) -> String {
    let s = d.as_secs();
    match s {
        0..60 => format!("{s} s"),
        60..3600 => format!("{} min", s / 60),
        _ => format!("{} h {:02} min", s / 3600, s / 60 % 60),
    }
}

/// When `running_time` of a command that has run `d` shows something else.
fn next_change(d: Duration) -> Duration {
    if d < SHOW_RUN_AFTER {
        return SHOW_RUN_AFTER - d;
    }
    let step = if d < Duration::from_secs(60) { 1000 } else { 60_000 };
    let ms = d.as_millis() as u64;
    let next = (ms / step + 1) * step;
    // Before SHOW_TIME_AFTER nothing shows: the first change is the first time shown.
    let next = next.max(SHOW_TIME_AFTER.as_millis() as u64);
    Duration::from_millis(next - ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    const C: Colors = Colors {
        text: Rgba::rgb(1, 1, 1),
        dim: Rgba::rgb(2, 2, 2),
        hover: Rgba::rgb(3, 3, 3),
        run: Rgba::rgb(4, 4, 4),
        ok: Rgba::rgb(5, 5, 5),
        bad: Rgba::rgb(6, 6, 6),
        warn: Rgba::rgb(7, 7, 7),
    };

    fn text(c: &Cells) -> String {
        c.iter().map(|x| x.0).filter(|&ch| ch != '\0').collect()
    }

    fn tab(cwd: &str) -> Tab {
        Tab { cwd: cwd.into(), branch: "main".into(), ..Tab::default() }
    }

    #[test]
    fn what_the_agent_tells_follows_the_branch_and_gives_way() {
        // FR-AG-13: model, effort, context after the branch; the limits at the end of the right side;
        // in a narrower window the limits go first, then the effort, then the model.
        use crate::tabbar::Level;
        let now = Instant::now();
        let agent = Tab {
            agent: Some(ferma_proto::Agent::Claude),
            model: "Opus 5.5".into(),
            effort: "xhigh".into(),
            context: Some(81),
            ..tab("/Users/me/projects/ferma")
        };
        let limits = [("5h 74% until 16:40".to_string(), Level::Warn), ("7d 31%".to_string(), Level::Calm)];
        let wide = |cols| {
            let mut l = line(&agent, "/Users/me", cols, now, &C, false);
            super::agent(&mut l, &agent, &limits, cols, &C);
            (text(&l.left), text(&l.right), l)
        };
        let (left, right, l) = wide(160);
        assert_eq!(left, " ~/projects/ferma   ⎇ main   Opus 5.5 · xhigh · context 81%");
        assert_eq!(right, " 5h 74% until 16:40   7d 31% ");
        assert!(l.left.iter().any(|&(ch, color)| ch == '8' && color == C.warn), "81% in the colour of a warning");
        assert!(l.right.iter().any(|&(ch, color)| ch == '5' && color == C.warn));
        let (left, right, _) = wide(70);
        assert_eq!(
            (left.as_str(), right.as_str()),
            (" ~/projects/ferma   ⎇ main   Opus 5.5 · xhigh · context 81%", "")
        );
        let (left, _, _) = wide(52);
        assert_eq!(left, " ~/projects/ferma   ⎇ main   Opus 5.5 · context 81%");
        // A shell tab: nothing of it.
        let shell = tab("/Users/me/projects/ferma");
        let mut l = line(&shell, "/Users/me", 160, now, &C, false);
        super::agent(&mut l, &shell, &limits, 160, &C);
        assert_eq!(text(&l.left), " ~/projects/ferma   ⎇ main");
    }

    #[test]
    fn the_whole_line_when_there_is_room() {
        let now = Instant::now();
        let mut t = tab("/Users/u/projects/ferma");
        t.running = Some(("cargo".into(), now - Duration::from_secs(84)));
        t.last = Some(("git".into(), 0, 1200));
        let l = line(&t, "/Users/u", 120, now, &C, false);
        assert_eq!(text(&l.left), " ~/projects/ferma   ⎇ main");
        assert_eq!(text(&l.right), "● cargo 1 min   ✓ git 1.2 s ");
        assert_eq!(l.path, Some((1, 17)), "the folder's cells");
        assert_eq!(l.tick, Some(Duration::from_secs(36)), "the next whole minute");
    }

    #[test]
    fn a_narrow_window_gives_up_names_then_the_middle_of_the_path_then_the_branch() {
        let now = Instant::now();
        let mut t = tab("/Users/u/projects/ferma/crates/ferma-app");
        t.running = Some(("cargo".into(), now - Duration::from_secs(5)));
        t.last = Some(("clippy".into(), 101, 12_000));
        let at = |cols| {
            let l = line(&t, "/Users/u", cols, now, &C, false);
            assert!(l.left.len() + l.right.len() <= cols, "{cols}: fits");
            (text(&l.left), text(&l.right))
        };
        assert_eq!(at(100).1, "● cargo 5 s   ✗ 101 clippy 12 s ");
        assert_eq!(at(71), (" ~/projects/ferma/crates/ferma-app   ⎇ main".into(), "● cargo 5 s   ✗ 101 12 s ".into()));
        assert_eq!(at(60), (" ~/projects/…/ferma-app   ⎇ main".into(), "● cargo 5 s   ✗ 101 12 s ".into()));
        assert_eq!(at(47), (" ~/projects/…/ferma-app   ⎇ main".into(), "● cargo 5 s ".into()));
        assert_eq!(at(41), (" ~/projects/…/ferma-app   ⎇ main".into(), "● 5 s ".into()));
        assert_eq!(at(34), (" ~/projects/…/ferma-app".into(), "● 5 s ".into()));
        assert_eq!(at(19), (" ferma-app".into(), "● 5 s ".into()));
        assert_eq!(at(16), (" ferma-app".into(), String::new()), "the folder before all else");
        assert_eq!(at(8).0, " ferma-a");
    }

    #[test]
    fn a_short_command_shows_no_time_and_the_line_changes_when_it_would() {
        let now = Instant::now();
        let mut t = tab("/tmp");
        t.running = Some(("make".into(), now - Duration::from_millis(100)));
        let l = line(&t, "/Users/u", 80, now, &C, false);
        assert_eq!(text(&l.right), "", "not for the first 0.3 s: ls would flash it");
        assert_eq!(l.tick, Some(Duration::from_millis(200)));
        t.running = Some(("make".into(), now - Duration::from_millis(1200)));
        let l = line(&t, "/Users/u", 80, now, &C, false);
        assert_eq!(text(&l.right), "● make ");
        assert_eq!(l.tick, Some(Duration::from_millis(1800)), "at 3 s the time shows");
        t.running = None;
        assert_eq!(line(&t, "/Users/u", 80, now, &C, false).tick, None, "nothing runs: no timer");
    }

    #[test]
    fn times_read_as_a_person_says_them() {
        assert_eq!(took(40), "40 ms");
        assert_eq!(took(1234), "1.2 s");
        assert_eq!(took(9960), "10 s", "not 10.0 s");
        assert_eq!(took(41_000), "41 s");
        assert_eq!(took(185_000), "3 min");
        assert_eq!(took(3_900_000), "1 h 05 min");
        assert_eq!(shown_path("/Users/u", "/Users/u"), "~");
        assert_eq!(shown_path("/Users/uu/x", "/Users/u"), "/Users/uu/x", "not a folder of home");
    }

    #[test]
    fn a_cut_never_leaves_half_a_wide_character() {
        let l = line(&tab("/tmp/世界世界世界"), "", 4, Instant::now(), &C, false);
        // " 世界世界世界" cut to 4 cells: " 世" and the left half of 界 would be 4; it goes.
        assert_eq!(l.left.len(), 3);
        assert_eq!(text(&l.left), " 世");
    }

    #[test]
    fn a_wide_character_takes_two_cells() {
        let l = line(&tab("/tmp/世界"), "", 80, Instant::now(), &C, false);
        assert_eq!(l.left.len(), " /tmp/".len() + 4 + "   ⎇ main".chars().count());
        assert_eq!(l.path, Some((1, 10)));
    }

    #[test]
    fn a_copy_takes_the_right_side_for_a_moment_and_the_left_gives_way() {
        // NFR-SEC-3: the quiet word of a copy.
        let mut l = line(&tab("/tmp/proj"), "", 80, Instant::now(), &C, false);
        note(&mut l, "Copied 3 lines", 80, &C);
        assert_eq!(text(&l.right), "✓ Copied 3 lines ");
        assert_eq!(l.right[0].1, C.ok);
        let mut l = line(&tab("/tmp/a-very-long-folder-name"), "", 30, Instant::now(), &C, false);
        note(&mut l, "Copied 3 lines", 30, &C);
        assert!(l.left.len() + GAP + l.right.len() <= 30, "{}|{}", text(&l.left), text(&l.right));
        assert_eq!(text(&l.right), "✓ Copied 3 lines ");
    }
}
