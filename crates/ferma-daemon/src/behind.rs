//! FR-AG-15: the agents (subagents, workflows) that go on when the agent of a tab has answered and
//! waits at its prompt. The tab works until the last of them is done. Each that ends reports, which
//! begins a turn of the agent by itself; who is left is told at the end of every turn (the hook Stop).

use std::time::Instant;

/// Agents kept, as many as `fermactl` sends.
const AGENTS: usize = 64;

/// The most of a number and of what an agent does that is kept, in characters.
const NUMBER: usize = 64;
const WHAT: usize = 80;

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
    /// A message of the user came in the middle of a turn: the agent takes it into that turn, or
    /// begins another with it at once, which no hook tells but by one more end.
    queued: bool,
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
        self.free = false;
        match reports {
            Some(done) => {
                self.agents.retain(|a| done.split(' ').all(|id| id != a.0));
                // One that comes in the middle of a turn of the user makes it no other.
                if self.turn == Turn::None {
                    (self.turn, self.queued) = (Turn::Report, false);
                }
            }
            None => {
                self.queued = self.turn != Turn::None;
                (self.turn, self.wait, self.tell) = (Turn::Own, 0, None);
            }
        }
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
        // Esc gives a message that waited back to the prompt.
        self.queued &= agents.is_some();
        // An end that no beginning was seen of is an answer too, but a second one only to a message
        // that waited.
        let answers = turn == Turn::Own || turn == Turn::None && (!self.free || std::mem::take(&mut self.queued));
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
        (self.turn, self.free, self.queued) = (Turn::None, !self.agents.is_empty(), false);
        (self.wait, self.tell) = (0, None);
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
    /// whether its answer is to be told; for how many ms they work, and who they are.
    pub fn hand_over(&self) -> (u8, u64, &[(String, String)]) {
        let ms = self.since.map_or(0, |t| u64::try_from(t.elapsed().as_millis()).unwrap_or(u64::MAX));
        let answered = self.tell.is_some_and(|n| n > 0);
        let flags = [self.free, self.turn == Turn::Report, answered];
        (flags.iter().rev().fold(0, |all, &f| all << 1 | u8::from(f)), ms, &self.agents)
    }

    pub fn take_over(flags: u8, ms: u64, mut agents: Vec<(String, String)>, now: Instant) -> Behind {
        agents.truncate(AGENTS);
        let known = !agents.is_empty() || ms > 0;
        Behind {
            free: flags & 1 != 0 && !agents.is_empty(),
            turn: if flags & 2 != 0 { Turn::Report } else { Turn::None },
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
    }
}
