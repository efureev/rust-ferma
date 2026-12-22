//! FR-AG-15: the agents (subagents, workflows) that go on when the agent of a tab has answered and
//! waits at its prompt. The tab works until the last of them is done. Each that ends reports, which
//! begins a turn of the agent by itself; who is left is told at the end of every turn (the hook Stop).
//! FR-AG-16: a message that came in the middle of a turn may begin another at the end of that one, of
//! which no hook tells: the sign in the title does.

use std::time::{Duration, Instant};

/// Agents kept, as many as `fermactl` sends.
const AGENTS: usize = 64;

/// The most of a number and of what an agent does that is kept, in characters.
const NUMBER: usize = 64;
const WHAT: usize = 80;

/// The title stands 20–40 ms after the hook of the end (Claude Code 2.1.355), and its sign turns
/// about once a second: later than this it stands for something of the next turn.
const STANDS: Duration = Duration::from_millis(500);

/// FR-AG-16: a turn that ended with a message waiting, until the title tells whether it was the last.
#[derive(Debug)]
struct Held {
    /// What the end tells (an error of the API).
    message: String,
    at: Instant,
    /// A sign of work came since.
    works: bool,
}

/// The turn of the agent itself.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
enum Turn {
    #[default]
    None,
    /// Of a message of the user: its end is an answer to them.
    Own,
    /// Of the report of an agent.
    Report,
}

#[derive(Default, Debug)]
pub struct Behind {
    /// The number of each and what it does ("" when that was not told).
    agents: Vec<(String, String)>,
    /// Since when some are at work; kept until the turn ends that leaves none.
    since: Option<Instant>,
    turn: Turn,
    /// The turn has ended, and they work on.
    free: bool,
    /// What came in the middle of a turn: the agent takes it into that turn, or begins another with
    /// it at the end, which no hook tells but by one more end.
    queued: Turn,
    held: Option<Held>,
    /// FR-AG-14: the number of what the agent waits for meanwhile; the notification that has it
    /// stands through the turns that reports begin. 0: none.
    pub wait: u64,
    /// For the windows (`Event::Status::agents`): 0 when the last is done, else the agent answered.
    /// It waits while a request stands in front, through the turns of reports too.
    tell: Option<u16>,
}

impl Behind {
    /// The agent waits at its prompt, and others work.
    pub fn free(&self) -> bool {
        self.free
    }

    /// A report is being taken, and others work.
    pub fn reported(&self) -> bool {
        self.turn == Turn::Report && !self.agents.is_empty()
    }

    /// A report is being taken, of the last of them maybe: a message goes to the agent as well, as
    /// one typed then does.
    pub fn takes_report(&self) -> bool {
        self.turn == Turn::Report
    }

    /// A turn begins: of a message of the user, or with the reports of these agents (their numbers,
    /// a space between them).
    pub fn turn_begins(&mut self, reports: Option<&str>) {
        (self.free, self.held) = (false, None);
        let begins = if reports.is_some() { Turn::Report } else { Turn::Own };
        // A report that comes in the middle of a turn of the user makes it no other.
        self.queued = match self.turn {
            Turn::None => Turn::None,
            _ if self.queued == Turn::Own => Turn::Own,
            _ => begins,
        };
        match reports {
            Some(done) => {
                self.agents.retain(|a| done.split(' ').all(|id| id != a.0));
                if self.turn == Turn::None {
                    self.turn = begins;
                }
            }
            None => (self.turn, self.wait, self.tell) = (begins, 0, None),
        }
    }

    /// FR-AG-16: the turn ended (as for `turn_ends`) while the title has a sign of work: true when a
    /// message waited for that and nobody else is at work. Then the title tells (`title`): it stands
    /// at once when the message was taken into the turn, and goes on turning with the next one.
    pub fn holds(&mut self, agents: Option<&str>, message: &str, now: Instant) -> bool {
        let alone = agents.map_or(self.agents.is_empty(), str::is_empty);
        if self.queued == Turn::None || !alone {
            return false;
        }
        self.agents.clear();
        (self.turn, self.free) = (Turn::Own, false);
        self.held = Some(Held { message: message.to_string(), at: now, works: false });
        true
    }

    /// A sign of the title: of work, or that it stands. When the turn that was held was the last:
    /// what its end tells.
    pub fn title(&mut self, works: bool, now: Instant) -> Option<String> {
        if works {
            self.held.as_mut()?.works = true;
            return None;
        }
        // It stands for a request of the next turn as well: that is after a sign of work.
        let held = self.held.take()?;
        let last = !held.works || now.saturating_duration_since(held.at) < STANDS;
        last.then(|| {
            self.queued = Turn::None;
            held.message
        })
    }

    /// The agent began a call, or asks: the next turn runs.
    pub fn goes_on(&mut self) {
        self.held = None;
    }

    /// The turn ended. `agents`: who works on, as `Msg::SetStatus` has it, made plain; None when that
    /// is not told (Esc, an error of the API): those that are known do. `error`: it is told even
    /// when a report began the turn.
    pub fn turn_ends(&mut self, agents: Option<&str>, error: bool, now: Instant) {
        if let Some(agents) = agents {
            self.agents.clear();
            self.agents.extend(agents.lines().filter(|l| !l.is_empty()).take(AGENTS).map(|l| {
                let (id, what) = l.split_once(' ').unwrap_or((l, ""));
                (id.chars().take(NUMBER).collect(), what.chars().take(WHAT).collect())
            }));
        }
        let left = self.agents.len() as u16;
        let turn = std::mem::take(&mut self.turn);
        // An end that no beginning was seen of is an answer too, but a second one only to a message
        // that waited: with others at work the title does not tell.
        let second = turn == Turn::None && self.free;
        let answers = turn == Turn::Own || !second && turn == Turn::None || second && self.queued == Turn::Own;
        if second {
            self.queued = Turn::None;
        }
        self.free = left > 0;
        self.tell = if left > 0 {
            self.since.get_or_insert(now);
            (answers || error || self.tell.is_some()).then_some(left)
        } else {
            self.wait = 0;
            self.since.take().map(|_| 0)
        };
    }

    /// The conversation ended and another begins (`/clear`): that is no answer to anybody, and they
    /// work on; their reports come in the new one.
    pub fn talk_cleared(&mut self) {
        (self.turn, self.queued, self.held) = (Turn::None, Turn::None, None);
        (self.free, self.wait, self.tell) = (!self.agents.is_empty(), 0, None);
    }

    /// The line under the title, and since when it holds.
    pub fn line(&self) -> Option<(String, Instant)> {
        let line = match self.agents.as_slice() {
            [] => return None,
            [(_, what)] if !what.is_empty() => what.clone(),
            [_] => "1 agent".to_string(),
            all => format!("{} agents", all.len()),
        };
        Some((line, self.since?))
    }

    /// There is something to tell the windows of, once nothing stands in front of it.
    pub fn tells(&self) -> bool {
        self.tell.is_some() && self.turn == Turn::None
    }

    /// What to tell them, once.
    pub fn take_tell(&mut self) -> Option<u16> {
        if self.tells() { self.tell.take() } else { None }
    }

    /// For the hand-over (FR-SES-10): whether the agent is free, whether the turn is of a report,
    /// whether its answer is to be told; whether the turn is of the user, whether a message waits
    /// for its end, and whether that end was held; for how many ms they work, and who they are.
    pub fn hand_over(&self) -> (u8, u64, &[(String, String)]) {
        let ms = self.since.map_or(0, |t| u64::try_from(t.elapsed().as_millis()).unwrap_or(u64::MAX));
        let answered = self.tell.is_some_and(|n| n > 0);
        let turn = |of: Turn| self.turn == of;
        let waits = self.queued != Turn::None;
        let flags = [self.free, turn(Turn::Report), answered, turn(Turn::Own), waits, self.held.is_some()];
        (flags.iter().rev().fold(0, |all, &f| all << 1 | u8::from(f)), ms, &self.agents)
    }

    pub fn take_over(flags: u8, ms: u64, mut agents: Vec<(String, String)>, now: Instant) -> Behind {
        agents.truncate(AGENTS);
        let known = !agents.is_empty() || ms > 0;
        Behind {
            free: flags & 1 != 0 && !agents.is_empty(),
            turn: match flags & 10 {
                0 => Turn::None,
                2 => Turn::Report,
                _ => Turn::Own,
            },
            queued: if flags & 16 != 0 { Turn::Own } else { Turn::None },
            held: (flags & 32 != 0).then(|| Held { message: String::new(), at: now, works: false }),
            tell: (flags & 4 != 0 && !agents.is_empty()).then_some(agents.len() as u16),
            since: known.then(|| now.checked_sub(std::time::Duration::from_millis(ms)).unwrap_or(now)),
            agents,
            ..Behind::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOTH: Option<&str> = Some("a1 Fix the tests\na2 Read the docs");
    const ONE: Option<&str> = Some("a2 Read the docs");

    fn line(b: &Behind) -> String {
        b.line().map(|l| l.0).unwrap_or_default()
    }

    #[test]
    fn an_answer_and_the_last_end_are_told_and_the_reports_between_are_not() {
        // FR-AG-15, as Claude Code 2.1.355 told it in the journal.
        let (mut b, now) = (Behind::default(), Instant::now());
        b.turn_begins(None);
        b.turn_ends(BOTH, false, now);
        assert_eq!((b.free(), line(&b).as_str(), b.take_tell()), (true, "2 agents", Some(2)));
        b.turn_begins(Some("a1"));
        assert_eq!((b.free(), b.reported(), line(&b).as_str()), (false, true, "Read the docs"));
        b.turn_ends(ONE, false, now);
        assert_eq!((b.free(), line(&b).as_str(), b.take_tell()), (true, "Read the docs", None));
        b.turn_begins(Some("a2"));
        assert_eq!((b.reported(), line(&b).as_str()), (false, ""));
        b.turn_ends(Some(""), false, now);
        assert_eq!((b.free(), b.take_tell()), (false, Some(0)));
        // The report of another that ended meanwhile: a turn more, and nothing new.
        b.turn_begins(Some("a3"));
        b.turn_ends(Some(""), false, now);
        assert_eq!((b.free(), b.take_tell()), (false, None));
    }

    #[test]
    fn a_report_in_the_middle_of_a_turn_of_the_user_leaves_the_answer_theirs() {
        // FR-AG-15: two reports came in one turn in the journal, so one may come in any.
        let (mut b, now) = (Behind::default(), Instant::now());
        b.turn_begins(None);
        b.turn_ends(BOTH, false, now);
        b.turn_begins(None);
        b.turn_begins(Some("a1"));
        assert!(!b.reported(), "the line is of what the agent does itself");
        b.turn_ends(ONE, false, now);
        assert_eq!(b.take_tell(), Some(1));
    }

    #[test]
    fn an_answer_behind_a_request_is_told_after_it() {
        // FR-AG-15, review: nobody was told of it for as long as the agents worked.
        let (mut b, now) = (Behind::default(), Instant::now());
        b.turn_begins(None);
        b.turn_ends(BOTH, false, now);
        // The request stands in front, and the report of the other begins a turn.
        b.turn_begins(Some("a1"));
        assert_eq!((b.tells(), b.take_tell()), (false, None), "not in the middle of a turn");
        b.turn_ends(ONE, false, now);
        assert_eq!((b.tells(), b.take_tell()), (true, Some(1)), "with those that work now");
        assert_eq!(b.take_tell(), None, "once");
        // A message of the user: they have seen it.
        b.turn_begins(None);
        b.turn_ends(BOTH, false, now);
        b.turn_begins(None);
        b.turn_begins(Some("a1"));
        b.turn_ends(None, false, now);
        b.take_tell();
        b.turn_begins(Some("a2"));
        b.turn_ends(ONE, false, now);
        assert_eq!(b.take_tell(), None);
    }

    #[test]
    fn a_message_that_waited_for_the_end_of_a_turn_has_an_end_of_its_own() {
        // FR-AG-15: seen in Claude Code 2.1.355: a message in the middle of the turn of a report, the
        // end of that turn, and one more end with the answer, which no hook began.
        let (mut b, now) = (Behind::default(), Instant::now());
        b.turn_begins(None);
        b.turn_ends(BOTH, false, now);
        b.turn_begins(Some("a1"));
        b.turn_begins(None);
        b.turn_ends(ONE, false, now);
        assert_eq!(b.take_tell(), Some(1), "the agent may have taken it into this one");
        b.turn_ends(ONE, false, now);
        assert_eq!(b.take_tell(), Some(1));
        b.turn_ends(ONE, false, now);
        assert_eq!(b.take_tell(), None);
        // Taken into the turn: the next report is no answer to it.
        b.turn_begins(None);
        b.turn_begins(None);
        b.turn_ends(BOTH, false, now);
        b.take_tell();
        b.turn_begins(Some("a1"));
        b.turn_ends(ONE, false, now);
        assert_eq!(b.take_tell(), None);
    }

    #[test]
    fn the_title_tells_whether_a_turn_with_a_message_in_it_was_the_last() {
        // FR-AG-16: as Claude Code 2.1.355 did, the times of its journal.
        let (start, ms) = (Instant::now(), Duration::from_millis);
        let waits = || {
            let mut b = Behind::default();
            b.turn_begins(None);
            assert!(!b.holds(Some(""), "", start), "no message waits");
            b.turn_begins(None);
            assert!(b.holds(Some(""), "an error", start));
            b
        };
        let last = Some("an error".to_string());
        assert_eq!(waits().title(false, start + ms(35)), last);
        assert_eq!(waits().title(false, start + ms(3000)), last, "a slow Mac, and no sign between");
        let mut b = waits();
        assert_eq!(b.title(true, start + ms(20)), None);
        assert_eq!(b.title(false, start + ms(40)), last, "the sign turned in between");
        assert_eq!((b.title(false, start + ms(50)), b.holds(None, "", start)), (None, false), "once");
        // The next turn, and its request a second after the end.
        let mut b = waits();
        assert_eq!((b.title(true, start + ms(90)), b.title(false, start + ms(1070))), (None, None));
        assert!(b.holds(None, "", start), "more than one may wait: each end asks the title");
        assert_eq!(b.title(true, start + ms(960)), None);
        assert_eq!(b.title(false, start + ms(970)), None);
        for next in [Behind::goes_on, |b: &mut Behind| b.turn_begins(None), Behind::talk_cleared] {
            let mut b = waits();
            next(&mut b);
            assert_eq!(b.title(false, start + ms(35)), None);
        }
        // Others work: the tab does too, whatever the title says.
        let mut b = Behind::default();
        b.turn_begins(None);
        b.turn_begins(Some("m1"));
        assert!(!b.holds(BOTH, "", start) && b.holds(Some(""), "", start), "a report may wait as well");
    }

    #[test]
    fn esc_and_an_error_leave_the_agents_that_are_known() {
        // FR-AG-15: Interrupt and StopFailure do not tell who works on.
        let (mut b, now) = (Behind::default(), Instant::now());
        b.turn_begins(None);
        b.turn_ends(BOTH, false, now);
        b.turn_begins(None);
        b.turn_ends(None, false, now);
        assert_eq!((b.free(), line(&b).as_str()), (true, "2 agents"));
        // The limit of the account: every agent fails, and so does each turn that a report begins.
        b.take_tell();
        for (id, left) in [("a1", Some(1)), ("a2", Some(0))] {
            b.turn_begins(Some(id));
            b.turn_ends(None, true, now);
            assert_eq!(b.take_tell(), left, "{id}");
        }
        assert!(!b.free(), "nobody is left who would end it");
    }

    #[test]
    fn what_comes_from_outside_is_bounded() {
        let (mut b, now) = (Behind::default(), Instant::now());
        let many: Vec<String> = (0..1000).map(|i| format!("a{i} {}", "x".repeat(5000))).collect();
        b.turn_ends(Some(&many.join("\n")), false, now);
        assert_eq!((b.agents.len(), b.agents[0].1.len()), (AGENTS, WHAT));
        b.turn_ends(Some("a1"), false, now);
        assert_eq!(line(&b), "1 agent", "what it does was not told");
    }

    #[test]
    fn a_new_fermad_knows_them_too() {
        // FR-SES-10.
        let (mut b, now) = (Behind::default(), Instant::now());
        b.turn_ends(BOTH, false, now);
        b.take_tell();
        b.turn_begins(Some("a1"));
        let (flags, _, agents) = b.hand_over();
        let mut next = Behind::take_over(flags, 90_000, agents.to_vec(), now);
        assert!(next.reported() && !next.free());
        assert!(
            next.line().is_some_and(|(l, t)| l == "Read the docs" && now - t >= std::time::Duration::from_secs(90))
        );
        next.turn_ends(ONE, false, now);
        assert_eq!((next.free(), next.take_tell()), (true, None), "a report is no answer there either");
        next.turn_begins(Some("a2"));
        next.turn_ends(Some(""), false, now);
        assert_eq!(next.take_tell(), Some(0));
        // An answer behind a request is still to be told.
        next.turn_begins(None);
        next.turn_ends(BOTH, false, now);
        let (flags, ms, agents) = next.hand_over();
        assert_eq!(Behind::take_over(flags, ms, agents.to_vec(), now).take_tell(), Some(2));
        // FR-AG-16: a message that waits, before the end of the turn and right after it.
        let mut b = Behind::default();
        b.turn_begins(None);
        b.turn_begins(None);
        let over = |b: &Behind| Behind::take_over(b.hand_over().0, 0, Vec::new(), now);
        assert!(over(&b).holds(Some(""), "", now));
        b.holds(Some(""), "", now);
        assert_eq!(over(&b).title(false, now), Some(String::new()));
    }
}
