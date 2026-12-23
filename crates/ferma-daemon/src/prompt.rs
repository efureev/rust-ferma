//! FR-AG-1, FR-AG-14: what stands in front of the user in the tab of an agent: its requests that
//! nobody answered, and a text at its prompt that was typed and not sent. The tab says that it asks
//! until the last request is answered, whatever else the agent does meanwhile. An answer from a
//! notification must not go to another request, nor a reply be joined to a draft (Claude Code
//! 2.1.355 sent both as one message).
//!
//! Neither is guessed by the keys alone. The agent tells of the end of what it asked (its hooks
//! PostToolBatch and Stop, with the number of the subagent) and of each message it takes (its hook
//! UserPromptSubmit): until then a request may be there, and so may a text. A key only settles what
//! it was seen to settle; the test compares this with the agent over every state it can reach.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use ferma_proto::{A_FORM, ALLOW, FORM};

/// The hook of a message comes this soon after its Enter.
const TAKEN: Duration = Duration::from_secs(5);

/// The hook of the end of calls runs in the background of the agent, and may come after the next
/// request of the same one: so soon after a request it does not tell which of the two is over.
const LATE: Duration = Duration::from_secs(2);

/// Requests told so soon after each other may have come in the other order: each hook is a program
/// of its own.
const TOGETHER: Duration = Duration::from_millis(200);

/// Calls that an agent made at once ask this soon after each other (70 to 150 ms in Claude Code
/// 2.1.355). Later than that the one before was answered, even when nothing told of it here.
const AT_ONCE: Duration = Duration::from_secs(1);

/// Requests kept: there are not more subagents. With so many no answer goes to any.
const ASKS: usize = 32;

/// The longest number of a subagent (Claude Code has 17 characters).
const NUMBER: usize = 64;

/// What is in front of the user in the tab.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Front {
    /// No known agent: a shell, or one in tmux or over ssh.
    None,
    /// A known agent, whose dialogs were not looked at.
    Other,
    /// Claude Code. `stands`: its title has the sign of rest. While a request is on the screen it
    /// has, and with the last one answered it tells of work, or a hook of the end of the turn.
    Claude { stands: bool },
}

/// A request the agent showed. It shows one at a time, in the order they came. An agent has several
/// when it was not allowed calls it made at once (two files to read).
#[derive(Clone, Debug)]
struct Ask {
    /// The number of the subagent that asks; empty: the agent itself.
    of: String,
    /// FR-AG-1: what it asks, in a line; empty when that was not told.
    what: String,
    /// Tells it from the others of the tab.
    n: u32,
    /// FR-AG-17: tells its wait from the others: the same as `n`, but among those that came together
    /// it goes by which is over first, not by whose hook came first.
    place: u32,
    /// "Allow …?": letters do nothing before a Tab ("tab to amend"), and a paste goes to the prompt
    /// behind it. Any other may have a field, which a text goes to.
    allow: bool,
    /// Choices to tick, the form of a server: of the keys only Esc is known to end it.
    ticks: bool,
    /// FR-AG-1: the answers it still takes. Not handed over: after an update the next one is the
    /// last.
    left: u8,
    /// Something came that may have answered it: a click, which may have missed.
    maybe: bool,
    /// Something told since that it was: the title, or a key that the form of a server took. The next
    /// request of this agent is not one of calls made at once with it, however soon it comes. Not
    /// handed over.
    past: bool,
    at: Instant,
}

#[derive(Clone, Debug, Default)]
pub struct Prompt {
    asks: VecDeque<Ask>,
    /// The number of the last one.
    last: u32,
    /// Of the first ones, which came together, so many were answered: which of them is not known.
    one_of: usize,
    /// So many of these answers may have missed: a click, or a key that the prompt may have taken.
    unsure: usize,
    /// Characters typed into the question and not erased (a digit after them answers nothing).
    typing: u16,
    /// Tab at "Allow …?": the text that follows goes with the answer.
    amends: bool,
    /// The agent's prompt may hold a text.
    draft: bool,
    /// Or it is empty: the text was erased, or typed at "Allow …?" that lets it fall, or an Esc may
    /// have brought one back. The keys that follow may answer a request.
    doubtful: bool,
    /// Typed with no agent in front: a line of the shell, or ahead for an agent that starts. An
    /// agent stopped by Ctrl+Z keeps its own text meanwhile.
    line: bool,
    /// The last key was an Enter, then.
    entered: Option<Instant>,
    /// A message was taken then, and nothing came of it yet: Esc and Ctrl+C bring it back.
    fresh: Option<Instant>,
}

impl Prompt {
    /// A text may lie there, not sent.
    pub fn held(&self) -> bool {
        self.draft || self.line
    }

    /// It may have been sent: an Enter was the last key, and the agent has not told of it yet.
    pub fn entered(&self) -> bool {
        self.entered.is_some()
    }

    /// Something may be there.
    fn hold(&mut self) {
        self.doubtful |= !self.draft;
        (self.draft, self.entered) = (true, None);
    }

    /// Whether a request is in front, for all that is known.
    pub fn open(&self) -> bool {
        self.asks.iter().any(|a| !a.maybe)
    }

    /// The request on the screen, unless it may be answered already.
    fn front(&self) -> Option<&Ask> {
        self.asks.iter().skip(self.one_of).find(|a| !a.maybe)
    }

    /// Its number.
    pub fn front_n(&self) -> Option<u32> {
        self.front().map(|a| a.n)
    }

    /// The request a reminder is of: the one on the screen, or, when all may be answered, the last:
    /// it waits for sure.
    fn reminded(&self) -> Option<usize> {
        let front = self.asks.iter().skip(self.one_of).position(|a| !a.maybe).map(|i| i + self.one_of);
        let last = || self.asks.iter().rposition(|a| a.of != A_FORM).or(self.asks.len().checked_sub(1));
        front.or_else(last)
    }

    /// FR-AG-17: its place, which a click that may have answered it does not change.
    pub fn place(&self) -> Option<u32> {
        self.reminded().map(|i| self.asks[i].place)
    }

    /// FR-AG-1: what the tab says of it: whether it is the form of a server, and the text.
    pub fn front_says(&self) -> Option<(bool, &str)> {
        self.front().map(|a| (a.of == A_FORM, a.what.as_str()))
    }

    /// The text of the first request, answered or not: something reminds that one is there.
    pub fn first_says(&self) -> &str {
        self.asks.front().map_or("", |a| &a.what)
    }

    /// The form of a server has ended, and nothing is known to be in front: what the last request asks
    /// that a click may have answered, and nothing has told since that it did.
    pub fn behind_a_form(&self) -> Option<&str> {
        let left = self.asks.iter().rfind(|a| a.of != A_FORM && !a.past);
        left.filter(|_| !self.open()).map(|a| a.what.as_str())
    }

    /// As if all of it was so much longer ago.
    #[cfg(test)]
    pub fn age(&mut self, by: Duration) {
        self.asks.iter_mut().for_each(|a| a.at -= by);
        let older = |t: &mut Option<Instant>| *t = t.map(|t| t - by);
        older(&mut self.entered);
        older(&mut self.fresh);
    }

    /// No request is left, not even one that may be answered.
    pub fn none_left(&self) -> bool {
        self.asks.is_empty()
    }

    /// FR-AG-14: a message typed now goes to the agent's prompt, and not to the form of a server,
    /// which may be there still.
    pub fn takes_a_message(&self) -> bool {
        !self.open() && self.asks.iter().all(|a| a.of != A_FORM)
    }

    /// How many are kept, answered or not.
    pub fn count(&self) -> usize {
        self.asks.len()
    }

    fn sole(&self) -> bool {
        self.asks.len() == 1
    }

    /// FR-AG-14: Esc refuses the request on the screen, and nothing else: it is the only one, and
    /// asks to be allowed.
    pub fn refusable(&self) -> bool {
        self.sole() && self.front().is_some_and(|a| a.allow && !a.what.is_empty())
    }

    /// A question of `parts` (`Msg::SetStatus`) by the subagent `of`. `what` is empty for a
    /// reminder, which is of one that is known, if there is any.
    pub fn asked(&mut self, of: &str, what: &str, parts: u8, now: Instant) {
        if let Some(i) = self.reminded().filter(|_| what.is_empty()) {
            // The agent reminds when no key came for a while: the click has missed.
            self.asks[i].maybe = false;
            return;
        }
        // FR-AG-1: one answer a part, and one more for the Submit of a question in parts.
        let left = if (2..ALLOW).contains(&parts) { parts + 1 } else { 1 };
        let of: String = of.chars().take(NUMBER).collect();
        self.fresh = self.fresh.filter(|_| !of.is_empty());
        let (allow, ticks) = (parts == ALLOW, parts == FORM);
        // It asks again once the one before is answered, but for calls it made at once.
        let last = self.asks.iter().rev().find(|a| a.of == of);
        let at_once = allow && last.is_some_and(|a| now.duration_since(a.at) < AT_ONCE);
        self.over(|a| a.of == of && !(at_once && a.allow && !a.past));
        if self.asks.len() < ASKS {
            self.last += 1;
            self.asks.push_back(Ask {
                of,
                what: what.to_string(),
                n: self.last,
                place: self.last,
                allow,
                ticks,
                left,
                maybe: false,
                past: false,
                at: now,
            });
        }
        if !self.sole() {
            self.text_went();
        }
    }

    /// The calls of the agent `of` have ended, so its request was answered. True when it had one.
    pub fn calls_ended(&mut self, of: &str, now: Instant) -> bool {
        self.fresh = self.fresh.filter(|&at| !of.is_empty() || now.duration_since(at) < LATE);
        let Some(i) = self.asks.iter().rposition(|a| a.of == of) else { return false };
        // A form has a hook of its own: it is not late, and what was typed is gone with the form.
        if of == A_FORM {
            self.typing *= u16::from(i != 0);
        } else if now.duration_since(self.asks[i].at) < LATE {
            // Of the calls before it, for no key answered it: it is there still.
            return true;
        }
        self.over(|a| a.of == of);
        true
    }

    /// The agent ended its turn, so its own request was answered. `living`: the subagents that
    /// still work, a space between them; None when that is not known.
    pub fn turn_ended(&mut self, living: Option<&str>) {
        self.fresh = None;
        self.over(|a| match (a.of.as_str(), living) {
            ("", _) | (_, Some("")) => true,
            (A_FORM, _) => false,
            (of, Some(living)) => living.split(' ').all(|id| id != of),
            (_, None) => false,
        });
        if living.is_none() {
            // Of the agent itself, or of a subagent: that is not told.
            self.asks.iter_mut().filter(|a| a.of == A_FORM).for_each(|a| a.maybe = true);
        }
    }

    /// What the agent itself asked is over, a script tells: it has no hook for the end of it.
    pub fn own_over(&mut self) {
        self.over(|a| a.of.is_empty());
    }

    /// The title of the agent: it works. Claude Code 2.1.355 has the sign of work there only when no
    /// request is on the screen, also none of a subagent. Whether an older one does is not known,
    /// so that of a subagent only may be over: the tab does not ask, and no notification answers.
    pub fn goes_on(&mut self) {
        self.own_over();
        if self.asks.front().is_some_and(|a| a.of == A_FORM && !a.maybe) {
            // What was typed is gone with the form: its own hook may come after the title.
            self.typing = 0;
        }
        let open = self.open();
        self.asks.iter_mut().for_each(|a| (a.maybe, a.past) = (true, true));
        if open && !self.open() {
            self.text_went();
        }
    }

    /// The agent tells that these requests are over.
    fn over(&mut self, over: impl Fn(&Ask) -> bool) {
        // The one that takes the keys, for all that is known.
        let front = |p: &Prompt| p.asks.iter().find(|a| !a.maybe).map(|a| (a.of.clone(), a.at));
        let was = front(self);
        // Of those that came together: the end of another tells nothing of how many were answered.
        let together = self.together();
        let gone = self.asks.iter().take(together).filter(|a| over(a)).count();
        if gone > 0 && together > 1 {
            // Their hooks may have come in another order than they are shown in: whichever ended first
            // was the first, and those that are left wait in the places behind it.
            let left = self.asks.range(gone..together).map(|a| a.place).collect::<Vec<_>>();
            let stay = self.asks.iter_mut().take(together).filter(|a| !over(a));
            stay.zip(left).for_each(|(a, place)| a.place = place);
        }
        self.asks.retain(|a| !over(a));
        self.one_of = if self.together() > 1 { self.one_of.saturating_sub(gone) } else { 0 };
        self.unsure = self.unsure.min(self.one_of);
        if was.is_none() || was != front(self) || !self.sole() {
            self.text_went();
        }
    }

    /// What was typed at a request and not sent may have gone to the prompt behind it.
    fn text_went(&mut self) {
        self.amends = false;
        if std::mem::take(&mut self.typing) > 0 {
            self.hold();
        }
    }

    /// How many of the first requests came together. A form is none of them: no key answers it, and
    /// its end is told.
    fn together(&self) -> usize {
        let form = |a: &Ask| a.of == A_FORM;
        let near = |(a, b): (&Ask, &Ask)| b.at.duration_since(a.at) < TOGETHER && !form(a) && !form(b);
        self.asks.iter().zip(self.asks.iter().skip(1)).take_while(|&p| near(p)).count() + 1
    }

    /// The agent tells that it took a message the user typed.
    pub fn taken(&mut self, now: Instant) {
        if self.entered.is_some_and(|at| now.duration_since(at) < TAKEN) {
            (self.draft, self.doubtful, self.line, self.entered) = (false, false, false, None);
            if self.front().is_none_or(|a| a.allow) {
                // There is no field at "Allow …?": what was typed went with the message.
                self.typing = 0;
            }
        }
        self.fresh = Some(now);
    }

    /// The agent has ended, and its prompt with it.
    pub fn ended(&mut self) {
        *self = Prompt { line: self.line, ..Prompt::default() };
    }

    /// Whether this is the request on the screen already: a script has no other way to remind.
    pub fn asks_this(&self, of: &str, what: &str) -> bool {
        self.front().is_some_and(|a| a.of == of && a.what == what)
    }

    /// Keys, or a piece of a paste, went to the program `front`. `asks`: the status of the tab says
    /// that it asks. True when they answer all of the question on the screen.
    pub fn keys(&mut self, keys: &[u8], paste: bool, front: Front, asks: bool, now: Instant) -> bool {
        let agent = front != Front::None;
        let stands = front == Front::Claude { stands: true };
        // Another terminal pastes through `fermactl attach` as one input.
        let paste = paste || keys.starts_with(b"\x1b[200~") && keys.ends_with(b"\x1b[201~");
        let (typed, open) = (self.typing > 0, self.open());
        // A text in the prompt has the keys, and the dialog above it says "Send or clear your
        // message to answer": but Esc refuses the request all the same, and leaves the text. After
        // a click that may have answered it, what is typed may go to the prompt.
        let at_dialog = agent && open && !self.held();
        let sole = self.asks.front().filter(|a| !a.allow && !a.maybe && self.sole());
        if at_dialog && sole.is_some_and(|a| a.of == A_FORM) {
            // The form of a server tells of its end itself.
            self.typing = self.typing.saturating_add(u16::from(paste || !types_nothing(keys)));
            return false;
        }
        // Not when the tab no longer says that it asks: it may be answered on a phone.
        let field = asks && sole.is_some();
        if agent && !paste && answers(keys) && self.front().is_some_and(|a| a.of == A_FORM) {
            // It answered what a click may have, or the form had it: that is over now.
            self.asks.iter_mut().filter(|a| a.maybe).for_each(|a| a.past = true);
        }
        let ctrl_c = matches!(front, Front::Claude { .. }) && matches!(keys, b"\x03" | b"\x1b[99;5u");
        if ctrl_c && !self.held() && self.sole() && !self.asks[0].allow {
            // The field of the question is empty, whether that was answered or not.
            self.typing = 0;
        }
        if ctrl_c && (asks || open) {
            // Claude Code 2.1.355: one alone empties the field and refuses nothing; two at once
            // end the turn, and its hook tells.
            if field {
                self.typing = 0;
            }
            if !at_dialog {
                self.typed(keys, now);
            } else if self.fresh.is_some() {
                // If the request is gone, it brings back the message just sent.
                self.hold();
            }
            return false;
        }
        // The prompt has them: no digit of that text is an answer, nor its Enter.
        let to_prompt = agent && self.draft && !self.doubtful && !gives_up(keys)
            || agent && paste && at_dialog && self.asks.iter().all(|a| a.allow);
        if paste && (asks || open) && !to_prompt {
            // Pasted text is text typed for the agent: a digit after it is part of it.
            self.typing = self.typing.saturating_add(keys.len().min(usize::from(u16::MAX)) as u16);
        }
        let done = (asks || open) && !paste && !to_prompt && self.answer(keys);
        let answered = asks && done;
        if !agent {
            if answered {
                // In tmux or over ssh: its hooks tell what it asks, and that it is there is not seen.
                self.front_answered(true, false);
            }
            // A shell, which tells of nothing, takes a line with its Enter.
            if paste || !types_nothing(keys) {
                self.line = paste || !enters(keys);
            }
            return answered;
        }
        if paste {
            if !at_dialog || !field {
                let doubtful = !to_prompt && self.asks.iter().any(|a| !a.allow);
                (self.draft, self.doubtful, self.entered) = (true, doubtful, None);
                if !doubtful {
                    self.typing = 0;
                }
            }
            return false;
        }
        if clicked(keys) {
            self.front_answered(false, stands);
            return answered;
        }
        let esc = matches!(keys, b"\x1b" | b"\x1b[27u" | b"\x1b[27;1u") || front == Front::Other && gives_up(keys);
        if self.doubtful && answers(keys) && !(done && esc) {
            self.front_answered(false, stands);
        }
        if done && (at_dialog || esc) {
            // A digit past the choices there are answers nothing: there are two at least.
            self.front_answered(esc || only_enter(keys) || matches!(keys, b"1" | b"2"), stands);
            if at_dialog {
                self.amends = false;
                if (typed || self.fresh.is_some()) && gives_up(keys) {
                    self.hold();
                }
                return answered;
            }
        }
        if !at_dialog {
            self.typed(keys, now);
        } else if !field {
            self.amends = (self.amends || keys == b"\t") && !enters(keys);
            if self.typing > 0 && !self.amends {
                // The dialog takes no letters: it may be gone, answered on a phone.
                self.hold();
            }
        }
        answered
    }

    /// Keys answered the request on the screen. `sure`: they can do nothing else. `stands`: the
    /// title will tell when they answered the last one.
    fn front_answered(&mut self, sure: bool, stands: bool) {
        let n = self.together();
        match self.asks.front() {
            Some(a) if !a.maybe && a.of == A_FORM => {}
            // The hooks of two that ask at once may come in the other order: their agents will
            // tell which one it was, if it was not the last of them.
            Some(a) if n > 1 && !a.maybe => {
                // Even a click answers no more than one: the others are there still.
                self.one_of += 1;
                self.unsure += usize::from(!sure);
                if self.one_of >= n && self.unsure > 0 && stands && self.asks.iter().skip(n).all(|a| a.maybe) {
                    // The title tells that one is there still: one that may have missed did.
                    let sure = self.one_of - self.unsure;
                    self.one_of = n - 1;
                    self.unsure = self.one_of.saturating_sub(sure);
                } else if self.one_of >= n {
                    if std::mem::take(&mut self.unsure) > 0 {
                        self.asks.iter_mut().take(n).for_each(|a| a.maybe = true);
                    } else {
                        self.asks.drain(..n);
                    }
                    self.one_of = 0;
                }
            }
            // The one in front of all is the one it went to, unless that may be answered already.
            Some(a) if sure && !a.maybe => {
                self.asks.pop_front();
            }
            _ => self.perhaps_answered(stands),
        }
    }

    fn perhaps_answered(&mut self, stands: bool) {
        let last = self.asks.iter().filter(|a| !a.maybe).count() == 1;
        if let Some(a) = self.asks.iter_mut().find(|a| !a.maybe) {
            // A click ticks a choice, or it is Submit: then the agent tells at once. So does the
            // title when the last request was answered: until then it is there.
            a.maybe = !a.ticks && !(stands && last);
        }
    }

    /// What a key does in the prompt is not guessed: an Enter may send, begin a new line after a
    /// `\`, take a file or an emoji from a list; an arrow brings a message of before, Esc or Ctrl+C
    /// the one just sent.
    fn typed(&mut self, keys: &[u8], now: Instant) {
        if types_nothing(keys) {
            self.doubtful |= self.draft && !looks_only(keys);
            return;
        }
        // They bring back a message nothing came of yet, and nothing older.
        if gives_up(keys) && self.fresh.is_none() && !self.held() {
            return;
        }
        if !only_enter(keys) {
            self.hold();
            if self.asks.is_empty() && keys.iter().all(|&b| b >= b' ' && b != 0x7f) {
                self.doubtful = false;
            }
        }
        self.entered = (self.held() && enters(keys)).then_some(now);
    }

    /// Keys came while the agent asks: true when they answer all of it. Esc and Ctrl+C give up
    /// on all. Once text is typed (for "no, and say why"), a digit is part of it: Enter sends it.
    fn answer(&mut self, keys: &[u8]) -> bool {
        let gives_up = gives_up(keys);
        let enter = keys.contains(&b'\r') || keys.contains(&b'\n') || keys.starts_with(b"\x1b[13");
        // Letters of any script, signs, a space; a digit only after them.
        let text = keys.first() != Some(&0x1b)
            && keys.iter().any(|&b| b >= 0x80 || b == b' ' || (b.is_ascii_graphic() && !b.is_ascii_digit()));
        // Backspace erases one, Ctrl+U all of it.
        let erased = keys.iter().filter(|&&b| b == 0x7f || b == 0x08).count();
        if keys == b"\x15" {
            self.typing = 0;
            return false;
        }
        if erased > 0 && !text {
            self.typing = self.typing.saturating_sub(erased as u16);
            return false;
        }
        if !gives_up && !enter && (text || self.typing > 0) {
            // Characters: a byte that starts one.
            let typed = keys.iter().filter(|&&b| b & 0xC0 != 0x80).count();
            self.typing = self.typing.saturating_add(typed as u16);
            return false;
        }
        if !gives_up && !answers(keys) {
            // Shift+Enter and the like: a new line of the text, no answer.
            return false;
        }
        self.typing = 0;
        let last = self.asks.len().saturating_sub(1);
        let i = self.asks.iter().position(|a| !a.maybe).unwrap_or(last);
        match self.asks.get_mut(i) {
            Some(a) if !gives_up => {
                a.left -= u8::from(!a.ticks && a.left > 0);
                a.left == 0
            }
            _ => true,
        }
    }

    /// For the next fermad: whether a text lies there, or may be brought back.
    pub fn text(&self) -> u8 {
        u8::from(self.held()) | u8::from(self.fresh.is_some()) << 1
    }

    /// What each request asks (hand-over format 7).
    pub fn texts(&self) -> impl ExactSizeIterator<Item = &str> {
        self.asks.iter().map(|a| a.what.as_str())
    }

    /// And whose each request is, and what it is.
    pub fn asks(&self) -> impl ExactSizeIterator<Item = (&str, u8)> {
        let bits = |a: &Ask| u8::from(a.maybe) | u8::from(a.allow) << 1 | u8::from(a.ticks) << 2;
        self.asks.iter().map(move |a| (a.of.as_str(), bits(a)))
    }

    /// From a hand-over.
    pub fn take_over(&mut self, text: u8, asks: impl Iterator<Item = (String, u8)>, now: Instant) {
        let ask = |(of, bits): (String, u8)| {
            let is = |bit: u8| bits & bit != 0;
            Ask {
                of,
                what: String::new(),
                n: 0,
                place: 0,
                maybe: is(1),
                allow: is(2),
                ticks: is(4),
                left: 1,
                past: false,
                at: now,
            }
        };
        self.asks = asks.take(ASKS).map(ask).collect();
        for a in &mut self.asks {
            self.last += 1;
            (a.n, a.place) = (self.last, self.last);
        }
        self.fresh = (text & 2 != 0).then_some(now);
        if text & 1 != 0 {
            self.hold();
        }
    }
}

impl Prompt {
    /// For the hand-over, format 9: how many of the first requests were answered, for how many of them
    /// that is not sure, and how many ms ago each came.
    pub fn hand_over_order(&self, now: Instant) -> ([u8; 2], impl Iterator<Item = u32>) {
        let ms = move |a: &Ask| u32::try_from(now.duration_since(a.at).as_millis()).unwrap_or(u32::MAX);
        ([self.one_of as u8, self.unsure as u8], self.asks.iter().map(ms))
    }

    /// The same in the next fermad: which came together, and how many of them were answered.
    pub fn take_over_order(&mut self, [answered, unsure]: [u8; 2], ages: &[u32], now: Instant) {
        for (a, &ms) in self.asks.iter_mut().zip(ages) {
            a.at = now.checked_sub(Duration::from_millis(ms.into())).unwrap_or(a.at);
        }
        // Not what a damaged file says: one of them is not answered.
        self.one_of = usize::from(answered).min(self.together() - 1);
        self.unsure = usize::from(unsure).min(self.one_of);
    }

    /// From a hand-over: what the requests ask, or (`told` is what the tab says) what only the last
    /// one does: a fermad before format 7 kept no more.
    pub fn take_over_texts(&mut self, texts: Option<Vec<String>>, told: &str) {
        match texts {
            Some(texts) => self.asks.iter_mut().zip(texts).for_each(|(a, what)| a.what = what),
            None => self.asks.iter_mut().next_back().into_iter().for_each(|a| a.what = told.to_string()),
        }
    }
}

fn only_enter(keys: &[u8]) -> bool {
    matches!(keys, b"\r" | b"\x1b[13u" | b"\x1b[13;1u")
}

/// An Enter is the last key. Option+Enter and Shift+Enter begin a new line.
fn enters(keys: &[u8]) -> bool {
    only_enter(keys) || keys.ends_with(b"\r") && keys != b"\x1b\r"
}

fn gives_up(keys: &[u8]) -> bool {
    matches!(keys, b"\x1b" | b"\x1b[27u" | b"\x1b[27;1u" | b"\x03" | b"\x1b[99;5u")
}

/// Whether keys answer a question of an agent (Claude Code's dialogs): Enter, the number of a
/// choice, Shift+Tab ("yes, to all"), Esc or Ctrl+C, as either key protocol writes them. An
/// arrow, the mouse, a report of focus and letters (typed into "no, and say why") do not.
fn answers(keys: &[u8]) -> bool {
    if let Some(key) = keys.strip_prefix(b"\x1b[").and_then(|k| k.strip_suffix(b"u")) {
        // kitty: code;modifiers, 1 or none for no modifier.
        let plain = key.strip_suffix(b";1").unwrap_or(key);
        return matches!(plain, b"13" | b"27" | b"99;5" | b"9;2");
    }
    matches!(keys, b"\x1b" | b"\x1b[Z")
        || (keys.first() != Some(&0x1b) && keys.iter().any(|b| matches!(b, b'\r' | b'\n' | 0x03 | b'0'..=b'9')))
}

/// Keys that put nothing into a prompt, whatever is there: the wheel and the page keys, the mouse
/// (the release of a click on "Yes" comes when it was answered), what erases, the mode (Shift+Tab),
/// the transcript (Ctrl+O), the tasks (Ctrl+T, Ctrl+B), a redraw (Ctrl+L), Ctrl+D, Ctrl+X that
/// begins a chord. Not Ctrl+C: one right after a message brings it back into the prompt.
fn types_nothing(keys: &[u8]) -> bool {
    const ERASE_AND_SHOW: &[u8] = b"\x02\x04\x08\x0b\x0c\x0f\x14\x15\x17\x18\x7f";
    if let Some(key) = keys.strip_prefix(b"\x1b[").and_then(|k| k.strip_suffix(b"u")) {
        // kitty: a letter with Ctrl, Backspace, Shift+Tab.
        return match key {
            b"127" | b"127;1" | b"9;2" => true,
            _ => key
                .strip_suffix(b";5")
                .and_then(|n| std::str::from_utf8(n).ok()?.parse::<u8>().ok())
                .is_some_and(|letter| letter.is_ascii_lowercase() && ERASE_AND_SHOW.contains(&(letter & 0x1f))),
        };
    }
    looks_only(keys)
        || matches!(keys, [0x1b, b'[', b'<' | b'M', ..] | b"\x1b[Z")
        || (!keys.is_empty() && keys.iter().all(|b| ERASE_AND_SHOW.contains(b)))
}

/// The wheel and the page keys: the user looks, nothing is typed or answered.
pub fn looks_only(keys: &[u8]) -> bool {
    match keys {
        b"\x1b[5~" | b"\x1b[6~" => true,
        [0x1b, b'[', b'M', b, _, _] => b.checked_sub(32).is_some_and(|b| b & 64 != 0),
        [0x1b, b'[', b'<', ..] => button(keys).is_some_and(|b| b & 64 != 0),
        _ => false,
    }
}

/// The left button was let go: a click on an answer, or beside it.
pub fn clicked(keys: &[u8]) -> bool {
    button(keys) == Some(0) && keys.ends_with(b"m")
}

/// The button of a report of the mouse (SGR).
fn button(keys: &[u8]) -> Option<u8> {
    let rest = keys.strip_prefix(b"\x1b[<")?;
    let digits = rest.iter().take_while(|b| b.is_ascii_digit()).count();
    std::str::from_utf8(&rest[..digits]).ok()?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    /// Its title has no sign, as when the user turned it off.
    const CLAUDE: Front = Front::Claude { stands: false };

    /// One key, or a paste, with an agent in front that asks nothing.
    fn typed(p: &mut Prompt, keys: &str, now: Instant) {
        p.keys(keys.as_bytes(), false, CLAUDE, false, now);
    }

    /// The prompt of an agent after these keys, each a message of its own.
    fn after(keys: &[&str], now: Instant) -> Prompt {
        let mut p = Prompt::default();
        keys.iter().for_each(|k| typed(&mut p, k, now));
        p
    }

    #[test]
    fn a_text_is_held_until_the_agent_takes_it() {
        // FR-AG-14.
        let now = Instant::now();
        let taken = |keys: &[&str], after_ms: u64| {
            let mut p = after(keys, now);
            assert!(p.held(), "{keys:?}");
            p.taken(now + Duration::from_millis(after_ms));
            !p.held()
        };
        assert!(!Prompt::default().held());
        assert!(taken(&["f", "i", "x", "\r"], 300));
        assert!(taken(&["fix\r"], 300), "as fermactl send types it");
        assert!(taken(&["f", "\x1b[13u"], 300), "Enter of the kitty protocol");
        assert!(taken(&["п", "\r", "\x0f", "\x1b[<65;10;5M"], 300), "looked around since");
        assert!(!taken(&["f", "i", "x"], 300), "of a message that was not this one");
        assert!(!taken(&["f", "i", "x", "\r"], 60_000), "a minute after an Enter that took a file");
        assert!(!taken(&["fix\rand"], 300) && !taken(&["fix", "\r", "a"], 300), "the next one is begun");
        assert!(!taken(&["a", "\x1b\r"], 300) && !taken(&["a", "\x1b[13;2u"], 300), "Option+Enter, Shift+Enter");
        // Review: each of these was taken for sent or emptied by a guess of what the key does.
        for keys in [
            &["m", "y", "\x03"][..],
            &["\x07"],
            &["\x12", "w", "\r"],
            &["o", " ", ":", "h", "e", "\r"],
            &["/", "c", "\x1b[B", "\r"],
            &["x", "\x7f", "@", "n", "\x1b[B", "\r"],
            &["a", "\\", "x", "\x7f", "\r"],
            &["\x1b[A"],
            &["a", "\x1b"],
        ] {
            assert!(after(keys, now).held(), "{keys:?}");
        }
        // Esc and Ctrl+C bring back the message just sent; without one they type nothing.
        for key in ["\x1b", "\x03", "\x1b[99;5u"] {
            let mut p = after(&["fix", "\r"], now);
            p.taken(now);
            typed(&mut p, key, now);
            assert!(p.held(), "{key:?}");
            p.taken(now);
            p.calls_ended("", now + LATE);
            typed(&mut p, key, now);
            assert!(!Prompt::default().held() && !after(&[key], now).held(), "{key:?}");
        }
    }

    #[test]
    fn keys_that_type_nothing_hold_nothing() {
        // FR-AG-14: a reply would come back for a draft that is not there.
        let now = Instant::now();
        for keys in [
            &["\x1b[<64;10;5M", "\x1b[<65;10;5M", "\x1b[5~", "\x1b[6~"][..],
            &["\x1b[<0;10;5M", "\x1b[<0;10;5m", "\x1b[M !!"],
            &["\x1b[Z", "\x0f", "\x14", "\x0c", "\x02", "\x7f", "\x15", "\x18", "\x0b"],
            &["\x1b[9;2u", "\x1b[111;5u", "\x1b[127u"],
            &["\r", "\x1b[13u"],
        ] {
            assert!(!after(keys, now).held(), "{keys:?}");
        }
        assert!(after(&["\x1b[103;5u"], now).held(), "Ctrl+G brings a text from the editor");
        let mut p = Prompt::default();
        p.keys(b"text", true, CLAUDE, false, now);
        assert!(p.held(), "a paste");
    }

    #[test]
    fn a_shell_takes_a_line_with_its_enter() {
        // FR-AG-14: `claude` typed in the shell is no draft of the agent it starts; what is typed
        // ahead is one. An agent stopped by Ctrl+Z keeps its text while the shell takes `fg`
        // (seen in Claude Code 2.1.355; review).
        let now = Instant::now();
        let shell = |p: &mut Prompt, keys: &str| p.keys(keys.as_bytes(), false, Front::None, false, now);
        let mut p = Prompt::default();
        for keys in ["claude", "\r"] {
            shell(&mut p, keys);
        }
        assert!(!p.held());
        shell(&mut p, "fix it");
        assert!(p.held(), "typed ahead");
        typed(&mut p, "\r", now);
        p.taken(now);
        assert!(!p.held());
        typed(&mut p, "a draft", now);
        typed(&mut p, "\x1a", now);
        for keys in ["f", "g", "\r"] {
            shell(&mut p, keys);
        }
        assert!(p.held(), "it is there again after fg");
        p.ended();
        assert!(!p.held());
    }

    #[test]
    fn the_wheel_is_told_from_a_click() {
        assert!(looks_only(b"\x1b[<64;1;1M") && looks_only(b"\x1b[<65;120;40M") && looks_only(b"\x1b[M`!!"));
        assert!(!looks_only(b"\x1b[<0;1;1M") && !looks_only(b"\x1b[<0;1;1m") && !looks_only(b"\x1b[M !!"));
        assert!(!looks_only(b"\x1b[<999;1;1M") && !looks_only(b"\x1b[<") && !looks_only(b"5"));
        assert!(clicked(b"\x1b[<0;1;1m") && !clicked(b"\x1b[<0;1;1M") && !clicked(b"\x1b[<65;1;1m"));
    }

    #[test]
    fn a_text_typed_at_a_question_is_its_answer() {
        // FR-AG-14: the field of a question takes letters and a paste (Claude Code 2.1.355): the
        // reply to the next notification must not come back for them.
        let now = Instant::now();
        for (keys, paste) in [("green tea", false), ("green tea", true)] {
            let mut p = Prompt::default();
            p.asked("", "Allow", 1, now);
            assert!(!p.keys(keys.as_bytes(), paste, CLAUDE, true, now));
            assert!(p.keys(b"\r", false, CLAUDE, true, now), "answered");
            assert!(!p.held() && !p.open());
            // Not sent: it may have gone to the prompt behind the question.
            p.asked("", "Allow", 1, now);
            p.keys(keys.as_bytes(), paste, CLAUDE, true, now);
            p.keys(b"\x1b", false, CLAUDE, true, now);
            assert!(p.held());
        }
    }

    #[test]
    fn a_request_is_over_when_its_agent_says_so() {
        // FR-AG-14.
        let (mut p, now) = (Prompt::default(), Instant::now());
        for of in ["s1", "s2", "s1"] {
            p.asked(of, "Allow", 1, now);
        }
        assert_eq!(p.asks().collect::<Vec<_>>(), [("s2", 0), ("s1", 0)], "one an agent");
        p.asked("", "", 1, now);
        assert_eq!(p.asks().len(), 2, "a reminder, of one that is known");
        assert!(!p.calls_ended("s3", now + LATE) && p.calls_ended("s2", now + LATE) && p.sole());
        // Stopped by the user (Ctrl+X Ctrl+K): only the list of those at work tells.
        p.turn_ended(None);
        assert!(p.open(), "not known who works");
        p.turn_ended(Some("s4 s1"));
        assert!(p.open());
        p.turn_ended(Some("s4"));
        assert!(!p.open());
        // More than there are subagents: none is told from the others, and nothing grows.
        for i in 0..100 {
            p.asked(&"x".repeat(i), "Allow", 1, now);
        }
        assert_eq!(p.asks().len(), ASKS);
        assert!(p.asks().all(|(of, _)| of.len() <= NUMBER));
        assert!(!p.sole());
    }

    #[test]
    fn the_next_request_of_an_agent_takes_the_place_of_one_answered_unseen() {
        // FR-AG-1, FR-AG-14, review: with no title nothing told of an answer on a phone. The tab
        // went on with that request, the next one made no notification, and with the next one
        // answered a Decline of it went to the call that was allowed.
        let now = Instant::now();
        for front in [Front::None, Front::Other, CLAUDE] {
            let mut p = Prompt::default();
            p.asked("s1", "Allow one", ALLOW, now);
            p.asked("s1", "Allow two", ALLOW, now + AT_ONCE);
            assert_eq!(p.front_says(), Some((false, "Allow two")));
            assert!(p.keys(b"1", false, front, true, now + AT_ONCE));
            assert!(p.front().is_none() && !p.refusable(), "{front:?}");
        }
        // Three at once stay, each asked soon after the one before.
        let mut p = Prompt::default();
        for i in 0..3 {
            p.asked("", "Allow", ALLOW, now + AT_ONCE * 2 / 3 * i);
        }
        assert_eq!(p.asks().len(), 3);
        // The title worked between them: they are not of one moment.
        p.goes_on();
        p.asked("", "Allow", ALLOW, now + AT_ONCE * 3 / 2);
        assert_eq!(p.asks().len(), 1);
    }

    #[test]
    fn a_question_is_answered_when_all_of_it_is() {
        // FR-AG-1, FR-AG-14: `1` ticks a choice of a question that takes several (Claude Code
        // 2.1.355): the "?" of the tab went with the first one. Enter there ticks one too, or sends.
        let now = Instant::now();
        let key = |p: &mut Prompt, keys: &str| p.keys(keys.as_bytes(), false, CLAUDE, true, now);
        let mut p = Prompt::default();
        p.asked("", "Allow", FORM, now);
        for keys in ["1", "3", "\r", "\x1b[B", "tea", "\r"] {
            assert!(!key(&mut p, keys) && p.open() && !p.held(), "{keys:?}");
        }
        assert!(key(&mut p, "\x1b") && !p.open(), "Esc gives up on it");
        // A request of a subagent behind a question of the agent takes none of its answers.
        p.asked("", "Allow", 2, now);
        p.asked("s1", "Allow", ALLOW, now + LATE);
        assert!(!key(&mut p, "1") && !key(&mut p, "2") && key(&mut p, "\r"));
        assert_eq!(p.asks().collect::<Vec<_>>(), [("s1", 2)]);
        // A digit past the choices of a dialog does nothing, and how many there are is not told.
        for (digit, sure) in [("1", true), ("2", true), ("4", false)] {
            let mut p = Prompt::default();
            p.asked("s1", "Allow", ALLOW, now);
            key(&mut p, digit);
            p.asked("s2", "Allow", ALLOW, now + LATE);
            assert_eq!(p.sole(), sure, "{digit}");
        }
        // The form of a server tells of its end itself, and takes what is typed meanwhile.
        let mut p = Prompt::default();
        p.asked(A_FORM, "Allow", FORM, now);
        for keys in ["Ann", "\r", "\t", "1", "x"] {
            p.keys(keys.as_bytes(), false, CLAUDE, false, now);
        }
        assert!(p.open() && !p.held());
        p.turn_ended(Some("s1"));
        assert!(p.open(), "it may be of a subagent");
        p.calls_ended(A_FORM, now);
        assert!(!p.open() && !p.held());
        for living in [Some(""), None] {
            p.asked(A_FORM, "Allow", FORM, now);
            p.turn_ended(living);
            assert!(!p.open(), "nobody is left whose it is: {living:?}");
        }
    }

    #[test]
    fn a_request_is_not_taken_for_answered_by_what_answers_nothing() {
        // FR-AG-1: each of these took the "?" away, or the one of the next request.
        let now = Instant::now();
        let key = |p: &mut Prompt, keys: &str| p.keys(keys.as_bytes(), false, CLAUDE, true, now);
        let front = |p: &Prompt| p.front().map(|a| a.of.clone());
        // A letter that "Allow …?" lets fall, and Esc: it refuses one request, not two.
        let mut p = Prompt::default();
        p.asked("s1", "Allow", ALLOW, now);
        p.asked("s2", "Allow", ALLOW, now + LATE);
        key(&mut p, "x");
        key(&mut p, "\x1b");
        assert_eq!(front(&p).as_deref(), Some("s2"));
        // A text lies in the prompt and has the keys: a question of two parts takes no answer.
        let mut p = after(&["x"], now);
        p.asked("", "Which?", 2, now);
        for keys in ["1", "\r", "2"] {
            assert!(!key(&mut p, keys) && p.open(), "{keys:?}");
            p.taken(now);
        }
        // A message pasted after a letter is sent past the request: then a digit answers it.
        let mut p = Prompt::default();
        p.asked("s1", "Allow", ALLOW, now);
        key(&mut p, "x");
        p.keys(b"do B", true, CLAUDE, true, now);
        key(&mut p, "\r");
        p.taken(now);
        assert!(p.open() && key(&mut p, "1") && !p.open() && !p.held());
        // A click ticks a choice.
        let mut p = Prompt::default();
        p.asked("", "Which?", FORM, now);
        key(&mut p, "\x1b[<0;5;9m");
        assert!(p.open());
        // What was typed at "Allow …?" went with the message: after the reminder a digit answers.
        let mut p = after(&["\x1b[A"], now);
        p.asked("s1", "Allow", ALLOW, now);
        key(&mut p, "x");
        key(&mut p, "1");
        // The tab says "working": it may be answered.
        p.keys(b"\r", false, CLAUDE, false, now);
        p.taken(now);
        p.asked("", "", 1, now);
        assert!(p.open() && key(&mut p, "1") && !p.open());
        // The agent asked twice at once: the hook that comes now may be of the calls before the
        // second.
        let mut p = Prompt::default();
        let second = now + AT_ONCE / 2;
        p.asked("s1", "Allow", ALLOW, now);
        p.asked("s1", "Allow", ALLOW, second);
        assert!(p.calls_ended("s1", now + LATE) && p.open());
        assert!(p.calls_ended("s1", second + LATE) && !p.open());
        // One beside the choices of "Allow …?" leaves a doubt, and the reminder ends it.
        let mut p = Prompt::default();
        p.asked("s1", "Allow", ALLOW, now);
        key(&mut p, "\x1b[<0;5;9m");
        assert!(!p.open());
        p.asked("", "", 1, now);
        assert_eq!(front(&p).as_deref(), Some("s1"));
    }

    #[test]
    fn the_next_fermad_knows_what_is_asked() {
        // FR-AG-14: an update between a request and its answer.
        let now = Instant::now();
        let mut p = after(&["fix", "\r"], now);
        p.taken(now);
        for (of, parts) in [("s1", ALLOW), ("s2", 1), ("s3", FORM)] {
            p.asked(of, "Allow", parts, now);
        }
        p.perhaps_answered(false);
        let mut next = Prompt::default();
        next.take_over(p.text(), p.asks().map(|(of, what)| (of.to_string(), what)), now);
        assert_eq!(next.asks().collect::<Vec<_>>(), [("s1", 3), ("s2", 0), ("s3", 4)]);
        assert!(!next.held());
        next.turn_ended(Some(""));
        assert!(!next.open());
        next.take_over(p.text(), std::iter::empty(), now);
        typed(&mut next, "\x1b", now);
        assert!(next.held(), "Esc brings back the message sent before the update");
    }

    /// Claude Code 2.1.355 as it was seen to behave: what is really in front, against which the
    /// guesses of `Prompt` are compared. It shows one dialog at a time, whosever they are.
    #[derive(Clone, PartialEq, Eq, Hash, Debug, Default)]
    struct Agent {
        /// The title has its signs: the user may have turned it off.
        titled: bool,
        /// The title tells of the end of a form before the hook does: they come together.
        title_first: bool,
        /// The dialogs, the first one on the screen: whose, and what.
        dialogs: Vec<(&'static str, u8)>,
        /// Answered, its calls not ended yet.
        running: Vec<&'static str>,
        /// The prompt has a text; it ends in a `\`.
        text: bool,
        slash: bool,
        /// The field of the question on the screen has a text.
        field: bool,
        /// The message just sent, that Esc and Ctrl+C bring back.
        fresh: bool,
        /// The tab shows "asks" (FR-AG-1, `Session::agent_told`, `Session::next_request`).
        asking: bool,
    }

    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    enum Step {
        Asks(&'static str),
        /// Two calls it made at once, each with a dialog; and one more, a while after the first.
        AsksTwo(&'static str),
        AsksMore(&'static str),
        /// Two subagents at once, their hooks in the other order.
        AskTogether,
        /// AskUserQuestion of the main agent: 1 with a choice, `FORM` with choices to tick.
        Question(u8),
        /// A server asks for a form, for a call of a subagent.
        Form,
        /// `permission_prompt`: the first dialog waits. Whose it is the hook does not tell.
        Reminds,
        /// The hook PostToolBatch: of a subagent whose request was answered, of the main agent
        /// also after calls nobody was asked about.
        Ended(&'static str),
        /// The same hook, of the calls before, after the agent has asked again.
        Late(&'static str),
        /// The hook Stop, with the subagents at work.
        TurnEnds,
        /// The title: it works. There is no such sign while a dialog is on the screen, whosever.
        Title,
        /// The report of a subagent begins a turn.
        Report,
        Letter,
        Slash,
        Paste,
        /// Ctrl+U.
        Erase,
        /// An arrow: another choice in a dialog, a message of before in the prompt.
        Up,
        Digit,
        Enter,
        /// Down to Submit or Accept, and Enter: of a question with choices to tick, of a form.
        Submit,
        /// Tab, a letter and Enter: "yes, and …".
        Amend,
        Esc,
        /// One empties the field of a dialog, and does nothing else there.
        CtrlC,
        /// Two at once end the turn (the hook Interrupt).
        CtrlCTwice,
        /// A click on "Yes", and one beside it.
        Click(bool),
        /// Answered on a phone. The title tells of the last one at once.
        Phone,
        /// Ctrl+X Ctrl+K twice: the subagents are stopped, and with no dialog left the title tells.
        Kill,
    }

    const STEPS: &[Step] = &[
        Step::Asks(""),
        Step::Asks("s1"),
        Step::Asks("s2"),
        Step::AsksTwo(""),
        Step::AsksTwo("s1"),
        Step::AsksMore("s1"),
        Step::AskTogether,
        Step::Question(1),
        Step::Question(FORM),
        Step::Form,
        Step::Reminds,
        Step::Ended(""),
        Step::Ended("s1"),
        Step::Ended("s2"),
        Step::Late(""),
        Step::Late("s1"),
        Step::Late("s2"),
        Step::TurnEnds,
        Step::Title,
        Step::Report,
        Step::Letter,
        Step::Slash,
        Step::Paste,
        Step::Erase,
        Step::Up,
        Step::Digit,
        Step::Enter,
        Step::Submit,
        Step::Amend,
        Step::Esc,
        Step::CtrlC,
        Step::CtrlCTwice,
        Step::Click(true),
        Step::Click(false),
        Step::Phone,
        Step::Kill,
    ];

    /// With the signs of the title, and without them.
    fn agents() -> [Agent; 3] {
        let of = |titled, title_first| Agent { titled, title_first, ..Agent::default() };
        [of(true, false), of(true, true), of(false, false)]
    }

    impl Agent {
        fn asks(&self, of: &str) -> bool {
            self.dialogs.iter().any(|d| d.0 == of)
        }

        /// Something came that may have answered a request: the tab goes on to the next one.
        /// `done`: with none left it shows none.
        fn next(&mut self, p: &Prompt, done: bool) {
            match p.front_says() {
                Some((form, _)) => self.asking = !form,
                None => self.asking &= !done,
            }
        }

        /// The first dialog is gone. A form has a hook of its own for that, and so has a "no" to the
        /// main agent (Interrupt), which ends its turn and all it asked.
        fn answered(&mut self, p: &mut Prompt, yes: bool, now: Instant) {
            if self.dialogs.is_empty() {
                return;
            }
            self.field = false;
            let (of, parts) = self.dialogs.remove(0);
            if of.is_empty() && !yes {
                self.dialogs.retain(|d| !d.0.is_empty());
                self.fresh = false;
                p.turn_ended(None);
                self.next(p, true);
            } else if of == A_FORM {
                if self.title_first {
                    self.title(p, true);
                }
                p.calls_ended(of, now);
                self.next(p, true);
            } else {
                self.running.push(of);
            }
            if of.is_empty() && yes && parts == FORM && !(self.titled && self.dialogs.is_empty()) {
                // The calls of a question end with it.
                self.running.retain(|r| !r.is_empty());
                self.fresh = false;
                let over = p.calls_ended(of, now + LATE * 100);
                self.next(p, over && p.none_left());
            }
            self.title(p, of == A_FORM);
        }

        /// With no dialog left the title tells at once that something works (FR-AG-2).
        fn title(&mut self, p: &mut Prompt, works: bool) {
            if self.titled && self.dialogs.is_empty() && (works || !self.running.is_empty()) {
                p.goes_on();
                self.next(p, true);
            }
        }

        fn shows(&mut self, p: &mut Prompt, of: &'static str, parts: u8, at: Instant) {
            self.running.retain(|r| *r != of);
            self.dialogs.push((of, parts));
            self.fresh &= !of.is_empty();
            p.asked(of, "Allow", parts, at);
            self.next(p, true);
        }

        /// What the step does to the agent and to `p`; false when it cannot come now.
        fn does(&mut self, p: &mut Prompt, step: Step, now: Instant) -> bool {
            // Requests come a while after each other, unless the step says otherwise.
            let at = p.asks.iter().map(|a| a.at + LATE).max().unwrap_or(now);
            // The dialog has the keys only when the prompt is empty.
            let dialog = self.dialogs.first().map(|d| d.1).filter(|_| !self.text);
            let main = self.asks("");
            let own = self.dialogs.first().is_some_and(|d| d.0.is_empty());
            let front = Front::Claude { stands: self.titled && (!self.dialogs.is_empty() || self.running.is_empty()) };
            let mut keys = |p: &mut Prompt, bytes: &[u8]| {
                let done = p.keys(bytes, false, front, self.asking, now);
                self.next(p, done);
            };
            match step {
                Step::Asks(of) => {
                    // One answered on a phone is not known to be over before its calls end. Of
                    // these there is one at most here: with more the walk would not end.
                    if self.asks(of) || p.asks.len() > self.dialogs.len() + 1 {
                        return false;
                    }
                    self.shows(p, of, ALLOW, at);
                }
                Step::AsksTwo(of) => {
                    // The hook of the end of the calls before comes first.
                    if self.asks(of) || p.asks.iter().any(|a| a.of == of) {
                        return false;
                    }
                    self.shows(p, of, ALLOW, at);
                    self.shows(p, of, ALLOW, at);
                }
                Step::AsksMore(of) => {
                    let last = p.asks.iter().map(|a| a.at).max();
                    let at = last.map_or(now, |last| last + AT_ONCE / 2);
                    let mut own = p.asks.iter().filter(|a| a.of == of).map(|a| a.at);
                    // Later than `AT_ONCE` it would take the place of the one before.
                    if !self.dialogs.contains(&(of, ALLOW)) || own.clone().count() > 1 || own.any(|a| Some(a) != last) {
                        return false;
                    }
                    self.shows(p, of, ALLOW, at);
                }
                Step::AskTogether => {
                    if self.asks("s1") || self.asks("s2") || p.asks.len() > self.dialogs.len() + 1 {
                        return false;
                    }
                    self.shows(p, "s1", ALLOW, at);
                    self.shows(p, "s2", ALLOW, at);
                    p.asks.retain(|a| a.of != "s1");
                    p.asked("s1", "Allow", ALLOW, at);
                }
                Step::Question(parts) => {
                    if main {
                        return false;
                    }
                    self.shows(p, "", parts, at);
                }
                Step::Form => {
                    if self.asks(A_FORM) {
                        return false;
                    }
                    self.shows(p, A_FORM, FORM, at);
                }
                Step::Reminds => {
                    if self.dialogs.first().is_none_or(|d| d.0 == A_FORM) {
                        return false;
                    }
                    p.asked("", "", 1, at);
                    self.asking = p.front_says().is_none_or(|(form, _)| !form);
                }
                Step::Ended(of) => {
                    if self.asks(of) || !self.running.contains(&of) && !of.is_empty() {
                        return false;
                    }
                    self.fresh &= !of.is_empty();
                    self.running.retain(|r| *r != of);
                    let over = p.calls_ended(of, at + LATE);
                    self.next(p, over && p.none_left());
                }
                Step::Late(of) => {
                    if !self.asks(of) {
                        return false;
                    }
                    let over = p.calls_ended(of, now);
                    self.next(p, over && p.none_left());
                }
                Step::TurnEnds => {
                    if main {
                        return false;
                    }
                    self.running.retain(|r| !r.is_empty());
                    let form = self.asks(A_FORM).then_some("s3");
                    let asking = self.dialogs.iter().map(|d| d.0).filter(|d| *d != A_FORM);
                    let living: Vec<_> = asking.chain(self.running.iter().copied()).chain(form).collect();
                    self.fresh = false;
                    p.turn_ended(Some(&living.join(" ")));
                    self.next(p, true);
                }
                Step::Title => {
                    if !self.titled || !self.dialogs.is_empty() {
                        return false;
                    }
                    p.goes_on();
                    self.next(p, true);
                }
                Step::Report => {
                    if main {
                        return false;
                    }
                    self.next(p, true);
                }
                Step::Letter | Step::Slash => {
                    keys(p, if step == Step::Slash { b"\\" } else { b"x" });
                    match dialog {
                        None => (self.text, self.slash) = (true, step == Step::Slash),
                        Some(ALLOW) => {}
                        Some(_) => self.field = true,
                    }
                }
                Step::Paste => {
                    p.keys(b"pasted", true, front, self.asking, now);
                    match dialog {
                        None | Some(ALLOW) => (self.text, self.slash) = (true, false),
                        Some(_) => self.field = true,
                    }
                }
                Step::Erase => {
                    keys(p, b"\x15");
                    match dialog {
                        Some(ALLOW) | None => (self.text, self.slash) = (false, false),
                        Some(_) => self.field = false,
                    }
                }
                Step::Up => {
                    keys(p, b"\x1b[A");
                    if dialog.is_none() {
                        (self.text, self.slash) = (true, false);
                    }
                }
                Step::Digit => {
                    keys(p, b"1");
                    match dialog {
                        None => (self.text, self.slash) = (true, false),
                        Some(FORM) => {}
                        Some(_) if self.field => {}
                        Some(_) => self.answered(p, true, now),
                    }
                }
                Step::Enter => {
                    keys(p, b"\r");
                    match dialog {
                        Some(FORM) => {}
                        Some(_) => self.answered(p, true, now),
                        None if self.slash => self.slash = false,
                        None if self.text => {
                            (self.text, self.fresh) = (false, true);
                            p.taken(now);
                            self.next(p, true);
                        }
                        None => {}
                    }
                }
                Step::Submit => {
                    if dialog != Some(FORM) {
                        return false;
                    }
                    keys(p, b"\x1b[B");
                    keys(p, b"\r");
                    self.answered(p, true, now);
                }
                Step::Amend => {
                    for key in [&b"\t"[..], b"x", b"\r"] {
                        keys(p, key);
                    }
                    match dialog {
                        Some(FORM) => self.field = true,
                        Some(_) => self.answered(p, true, now),
                        None => {
                            (self.text, self.slash, self.fresh) = (false, false, true);
                            p.taken(now);
                            self.next(p, true);
                        }
                    }
                }
                Step::Esc => {
                    keys(p, b"\x1b");
                    if !self.dialogs.is_empty() {
                        self.answered(p, false, now);
                    } else if std::mem::take(&mut self.fresh) {
                        self.text = true;
                    }
                }
                Step::CtrlC => {
                    keys(p, b"\x03");
                    if dialog.is_some() {
                        self.field = false;
                    } else if self.dialogs.is_empty() && std::mem::take(&mut self.fresh) {
                        self.text = true;
                    }
                }
                Step::CtrlCTwice => {
                    if dialog.is_none() || !own {
                        return false;
                    }
                    keys(p, b"\x03");
                    keys(p, b"\x03");
                    self.answered(p, false, now);
                }
                Step::Click(hits) => {
                    keys(p, b"\x1b[<0;5;9m");
                    if hits && self.dialogs.first().is_some_and(|d| d.1 != FORM) {
                        self.answered(p, true, now);
                    }
                }
                Step::Phone => {
                    self.answered(p, true, now);
                }
                Step::Kill => {
                    keys(p, b"\x18");
                    keys(p, b"\x0b");
                    self.dialogs.retain(|d| d.0.is_empty());
                    self.running.retain(|d| d.is_empty());
                    self.title(p, true);
                }
            }
            true
        }
    }

    /// Every state that `steps` lead to, and what `wrong` says of the first one it finds.
    fn walk(steps: &[Step], wrong: impl Fn(&Agent, &Prompt, Step) -> Option<&'static str>) -> usize {
        let now = Instant::now();
        let mut seen = HashSet::new();
        // How each state was come to: the one before it, and the step.
        let mut from: Vec<(usize, Option<Step>)> = vec![(0, None)];
        let path = |from: &[(usize, Option<Step>)], mut at: usize, last: Step| {
            let mut path = vec![last];
            while let (before, Some(step)) = from[at] {
                path.push(step);
                at = before;
            }
            path.reverse();
            path
        };
        let mut todo: VecDeque<_> = agents().into_iter().map(|a| (a, Prompt::default(), 0)).collect();
        while let Some((agent, prompt, here)) = todo.pop_front() {
            for &step in steps {
                // With no title nothing tells of these before the next hook of the agent. Left out
                // with them: until then the tab asks, and a Reply may join the message that an arrow
                // brought back, for the arrow is taken for one in the dialog.
                if matches!(step, Step::Phone | Step::Kill) && !agent.titled {
                    continue;
                }
                let (mut agent, mut prompt) = (agent.clone(), prompt.clone());
                if !agent.does(&mut prompt, step, now) {
                    continue;
                }
                if let Some(what) = wrong(&agent, &prompt, step) {
                    panic!("{what}: {:?}\n{agent:?}\n{prompt:?}", path(&from, here, step));
                }
                prompt.typing = prompt.typing.min(1);
                let p = &prompt;
                let key = (
                    p.asks
                        .iter()
                        .map(|a| (a.of.clone(), a.allow, a.ticks, a.left, a.maybe, a.past))
                        .collect::<Vec<_>>(),
                    (p.one_of, p.unsure),
                    p.asks.iter().zip(p.asks.iter().skip(1)).map(|(a, b)| a.at == b.at).collect::<Vec<_>>(),
                    p.typing,
                    p.amends,
                    p.draft,
                    p.doubtful,
                    p.entered.is_some(),
                    p.fresh.is_some(),
                );
                if seen.insert((agent.clone(), key)) {
                    assert!(seen.len() < 3_000_000, "it grows without end: {:?}\n{prompt:?}", path(&from, here, step));
                    from.push((here, Some(step)));
                    todo.push_back((agent, prompt, from.len() - 1));
                }
            }
        }
        seen.len()
    }

    /// Walks every state that `STEPS` but `out` lead to, and tells how many there are. FR-AG-14,
    /// review: three rounds found a Decline that refused another request and a reply that joined a
    /// draft, each after another chain of keys and hooks.
    fn answers_go_where_they_were_meant_to(out: &[&[Step]]) -> usize {
        // Decline is Esc, which goes to the first dialog.
        let declines = |agent: &Agent, p: &Prompt| {
            let of = p.front().filter(|_| p.refusable()).map(|a| a.of.as_str());
            let other = agent.dialogs.first().is_some_and(|d| of.is_some_and(|of| of != d.0));
            other.then_some("Decline refuses another request")
        };
        // Reply is offered when a turn has ended.
        let replies = |agent: &Agent, p: &Prompt, step| {
            // At "Allow …?" a pasted message is sent all the same, and the dialog stays.
            let taken = agent.text || agent.dialogs.first().is_some_and(|d| d.1 != ALLOW);
            (step == Step::TurnEnds && p.takes_a_message() && !p.held() && taken)
                .then_some("Reply does not go as a message")
        };
        let out = out.concat();
        let steps: Vec<_> = STEPS.iter().copied().filter(|s| !out.contains(s)).collect();
        walk(&steps, |a, p, step| {
            declines(a, p).or_else(|| replies(a, p, step)).or_else(|| tells_what_waits(false, &out, a, p))
        })
    }

    /// The one thing left out of every walk: a request that went with no word of it here (its agent
    /// was stopped behind another request) and then a digit or an arrow. Until the agent tells, they
    /// are for it.
    const NO_WORD: &[Step] = &[Step::Kill];
    const LONE_KEYS: &[Step] = &[Step::Digit, Step::Up];
    /// Two requests of one agent.
    const TWOS: &[Step] = &[Step::AsksTwo(""), Step::AsksTwo("s1"), Step::AsksMore("s1")];

    #[test]
    fn an_answer_goes_where_it_was_meant_to_in_every_state() {
        use Step::*;
        let questions = &[AskTogether, Question(1), Question(FORM), Form][..];
        let edits = &[Slash, Erase, Amend, CtrlC, CtrlCTwice, Late(""), Late("s1"), Late("s2"), Report][..];
        let second = &[AskTogether, Asks("s2"), Ended("s2"), Late("s2")][..];
        // All of them at once: `every_state_long`.
        let states: Vec<_> = [
            &[questions, second, TWOS, &[Slash, Reminds, Report, Late(""), Late("s1"), Click(false)]][..],
            &[edits, second, TWOS, &[Question(FORM), Click(false)]],
            &[edits, questions, TWOS, &[Asks(""), Paste]],
            &[edits, second, questions, &[Paste, Click(false)]],
        ]
        .iter()
        .flat_map(|&out| [LONE_KEYS, NO_WORD].map(|also| answers_go_where_they_were_meant_to(&[out, &[also]].concat())))
        .collect();
        assert!(states.iter().all(|&n| n > 1000), "{states:?}");
    }

    #[test]
    #[ignore = "5 million states: 30 s with --release"]
    fn every_state_long() {
        use Step::*;
        let lates = &[Late(""), Late("s1"), Late("s2")][..];
        let questions = &[AskTogether, Question(1), Question(FORM), Form][..];
        let edits = &[Slash, Erase, Amend, CtrlC, CtrlCTwice, Report, Paste][..];
        let second = &[AskTogether, Asks("s2"), Ended("s2"), Late("s2")][..];
        // All steps at once are too many: each pair of these groups is together in some walk.
        let walks = [
            [TWOS, questions, &[]],
            [questions, second, lates],
            [questions, edits, lates],
            [TWOS, second, &[]],
            [TWOS, edits, &[Question(1), Form, Late("s1"), Late("s2")]],
            [second, &[Question(1), Question(FORM)], &[]],
            [second, edits, &[Form]],
        ];
        std::thread::scope(|t| {
            for out in &walks {
                for also in [LONE_KEYS, NO_WORD] {
                    t.spawn(move || {
                        println!("{}", answers_go_where_they_were_meant_to(&[&out[..], &[also]].concat()));
                    });
                }
            }
        });
    }

    /// FR-AG-1: what the tab tells of the request on the screen. `plain`: with nothing done that
    /// leaves in doubt whether it was answered. `out`: the steps that do not come.
    fn tells_what_waits(plain: bool, out: &[Step], a: &Agent, p: &Prompt) -> Option<&'static str> {
        // An agent stopped behind the dialog of another: no hook tells, and its request is taken for
        // open until the title works or the next Stop names the agents at work.
        if !out.contains(&Step::Kill) {
            return None;
        }
        // Whose a form is, and so whether it ended with a turn, is not told; nor is which of two
        // that came together was answered, when a click was before.
        let sure = a.titled && p.asks.iter().all(|a| a.of != A_FORM) && out.contains(&Step::AskTogether);
        let shows = a.asking || p.front_says().is_some();
        match (a.dialogs.first(), p.front()) {
            (None, Some(_)) if a.titled || a.running.is_empty() => Some("it asks for what is over"),
            (Some(d), None) if sure && d.0 != A_FORM => Some("it does not ask, and nothing tells of an answer"),
            (Some(_), None) if p.none_left() => Some("it forgot what waits"),
            (Some(d), _) if plain && d.0 != A_FORM && !shows => Some("it does not ask"),
            (Some(d), Some(f)) if plain && f.of != d.0 => Some("it tells of another"),
            _ => None,
        }
    }

    fn the_tab_says_what_waits(plain: bool, out: &[Step]) -> usize {
        let steps: Vec<_> = STEPS.iter().copied().filter(|s| !out.contains(s)).collect();
        walk(&steps, |a, p, _| tells_what_waits(plain, out, a, p))
    }

    #[test]
    fn a_tab_says_what_waits_in_every_state() {
        // Its "?" went when the agent ended its turn or began another, though a subagent asked.
        use Step::*;
        // Whether a text is in the prompt and has the keys, whether a click hit, which of two that
        // came together is on the screen: not known.
        let texts = &[Letter, Slash, Erase, Up, Amend, Esc, CtrlC, CtrlCTwice][..];
        let doubts = [texts, &[AskTogether, Click(true), Click(false), Phone, Kill]].concat();
        let questions = &[Form, Question(1), Question(FORM)][..];
        for out in [
            &[questions, TWOS].concat()[..],
            &[&[Paste, Form], TWOS].concat(),
            &[&[Paste, Digit], TWOS].concat(),
            questions,
        ] {
            let states = the_tab_says_what_waits(true, &[&doubts, out].concat());
            assert!(states > 100, "{states}");
        }
        let short = &[Kill, Question(1), Question(FORM), AskTogether, Slash, Amend, Report, Asks("s2"), Late("s1")];
        assert!(the_tab_says_what_waits(false, &[short, TWOS].concat()) > 1000);
    }

    #[test]
    fn a_form_is_none_of_the_requests_that_came_together() {
        // FR-AG-1: its keys were taken for the answer to the second of two requests, and its end for
        // that of the first: the tab went on to say what was over.
        let (now, front) = (Instant::now(), Front::Claude { stands: false });
        let keys = |p: &mut Prompt, keys: &[u8]| p.keys(keys, false, front, true, now);
        let mut p = Prompt::default();
        p.asked("s1", "Allow", ALLOW, now);
        p.asked(A_FORM, "The key?", FORM, now + TOGETHER / 2);
        keys(&mut p, b"1");
        assert_eq!(p.front_says(), Some((true, "The key?")));
        keys(&mut p, b"\r");
        assert_eq!(p.front_says(), Some((true, "The key?")), "its end is told");
        assert!(p.calls_ended(A_FORM, now + LATE) && p.none_left());
        // Of two that did come together one is answered, and the server takes back what came later.
        for of in ["s1", "s2"] {
            p.asked(of, of, ALLOW, now);
        }
        p.asked(A_FORM, "The key?", FORM, now + LATE);
        keys(&mut p, b"1");
        assert_eq!(p.front_says(), Some((false, "s2")));
        p.calls_ended(A_FORM, now + LATE * 2);
        assert_eq!(p.front_says(), Some((false, "s2")), "one of two was answered still");
    }

    #[test]
    fn an_answer_is_possible_again_after_plain_use() {
        // FR-AG-14: a request or a draft that is only remembered would take Decline and Reply away.
        let now = Instant::now();
        let after = |steps: &[Step]| {
            let (mut a, mut p) = (Agent { titled: true, ..Agent::default() }, Prompt::default());
            for &s in steps {
                assert!(a.does(&mut p, s, now), "{s:?} of {steps:?}");
            }
            p
        };
        use Step::*;
        for steps in [
            &[Asks("s1"), Digit, Asks("s2")][..],
            &[Asks("s1"), Enter, Asks("s2")],
            &[Asks("s1"), Esc, Asks("")],
            &[Asks("s1"), Click(true), Ended("s1"), Asks("s2")],
            &[Asks("s1"), Phone, Ended("s1"), Asks("s2")],
            &[Asks("s1"), Phone, Asks("s1")],
            &[Asks(""), Click(true), Asks("")],
            &[Asks(""), Click(true), Title, Asks("s1")],
            &[Asks("s1"), Kill, Report, TurnEnds, Asks("s2")],
            &[Asks("s1"), TurnEnds, Digit, Asks("s2")],
            &[Asks("s1"), Paste, Enter, Esc, Asks("s2")],
            &[AskTogether, Digit, Ended("s1"), Digit, Ended("s2"), Asks("s1")],
            &[Question(1), Digit, Asks("s1")],
            &[Question(FORM), Digit, Submit, Asks("s1")],
            &[Form, Letter, Submit, Asks("s1")],
            &[Asks("s1"), Asks("s2"), Digit, Reminds, Digit, Asks("s1")],
        ] {
            assert!(after(steps).sole(), "Decline after {steps:?}");
        }
        for steps in [
            &[Letter, Enter, TurnEnds][..],
            &[Letter, Enter, Asks(""), Enter, TurnEnds],
            &[Letter, Enter, Asks(""), Click(true), TurnEnds],
            &[Letter, Enter, Asks(""), Amend, TurnEnds],
            &[Letter, Enter, Asks("s1"), Digit, TurnEnds],
            &[Letter, Enter, Asks("s1"), Click(true), TurnEnds],
            &[Letter, Enter, Asks("s1"), TurnEnds, Digit, Report, TurnEnds],
            &[Paste, Enter, Ended(""), Asks("s1"), Esc, Report, TurnEnds],
            &[Letter, Enter, Asks(""), Up, Enter, TurnEnds],
            &[Letter, Enter, TurnEnds, Asks("s1"), TurnEnds, Up, Enter, Ended("s1"), Report, TurnEnds],
            &[Letter, Enter, TurnEnds, Letter, Erase, Letter, Enter, TurnEnds],
            &[Letter, Enter, Question(1), Letter, Enter, TurnEnds],
            &[Letter, Enter, Question(FORM), Digit, Digit, Submit, TurnEnds],
            &[Letter, Enter, Form, Letter, Submit, TurnEnds],
            &[Letter, Enter, Ended(""), Esc, TurnEnds],
        ] {
            let p = after(steps);
            assert!(!p.open() && !p.held(), "Reply after {steps:?}");
        }
    }
}
