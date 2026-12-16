//! FR-AG-11: which tab has which conversation, and how it goes on there.

use std::time::{Duration, Instant};

use ferma_core::Modes;

use super::Daemon;
use super::bytes::{In, Out};
use crate::session::Session;
use crate::talk::{AGENT, Offer, Talk, command, has_editor, is_id, is_shell, takes_a_line};

/// Within this long a shell has answered Ctrl+C, whatever it printed, and a job it has just put in
/// the background has let the terminal go.
const ANSWER: Duration = Duration::from_millis(150);

/// The command is not typed this soon after Enter.
const HAND: Duration = Duration::from_millis(500);

fn answer() -> Duration {
    super::pins::test_ms("FERMA_TEST_ANSWER_MS", ANSWER)
}

impl Session {
    /// The shell waits for a line: nothing runs in front of it, and it reads keys with the editor
    /// of its line. `asked`: the user sees that it does.
    fn takes_a_line(&self, asked: bool) -> bool {
        let pid = self.pty.pid();
        if self.exit_code.is_some()
            || self.pty.foreground_group() != Some(pid)
            || self.term.modes().contains(Modes::ALT_SCREEN)
        {
            return false;
        }
        // Not a program its start-up files put in its place (`exec tmux`).
        let Some(name) = ferma_pty::process_name(pid).filter(|n| is_shell(n)) else { return false };
        // `read` of a shell takes lines, as does a shell with no editor: then only the user knows.
        if !self.pty.takes_keys() && (has_editor(&name) || !asked) {
            return false;
        }
        if self.prompted {
            // Its marks tell it: no command has started since the last prompt.
            return self.line.running.is_none() || asked && self.between_commands();
        }
        // zsh that has not come to its first prompt runs its start-up files: what reads there is
        // not its line.
        (asked || !self.marks || name != "zsh") && self.alone_in_front(pid)
    }

    /// No other program in the group of the shell: one of its start-up files runs there. What they
    /// left in the background has no input.
    fn alone_in_front(&self, shell: i32) -> bool {
        let others =
            ferma_pty::session_members(shell).into_iter().filter(|&(pid, group)| group == shell && pid != shell);
        others
            .filter(|&(pid, _)| !ferma_pty::has_no_input(pid))
            .filter_map(|(pid, _)| ferma_pty::process_name(pid))
            .all(|n| crate::session::prompt_helper(&n))
    }

    /// The command is typed as soon as the shell takes a line. Nobody presses Enter for the user.
    /// Looked at after each output of the shell while it is due: it draws its prompt with the
    /// editor on. `late`: it has printed nothing more since.
    pub(super) fn make_offer(&mut self, now: Instant, late: bool) {
        // Enter pressed again and again would run the command before anybody has seen it.
        let hand = self.entered.map(|t| t + super::pins::test_ms("FERMA_TEST_HAND_MS", HAND)).filter(|&t| now < t);
        if hand.is_some() && matches!(self.offer, Offer::Due | Offer::Asked) {
            self.look_again = hand;
            return;
        }
        let ready = match self.offer {
            Offer::Due => self.takes_a_line(false),
            Offer::Asked => self.takes_a_line(true),
            // What comes first may be of the last keys, not the answer to Ctrl+C.
            Offer::Again => late && self.takes_a_line(true),
            _ => return,
        };
        if ready {
            self.type_command(now);
        } else if !late && self.offer != Offer::Again && self.pty.takes_keys() {
            self.look_again = Some(now + answer());
        }
    }

    fn type_command(&mut self, now: Instant) {
        let Some(t) = &self.talk else { return };
        self.writeq.extend(command(&t.id).as_bytes());
        (self.offer, self.look_again) = (Offer::Made, None);
        // What the shell draws of it is no work.
        self.last_input = now;
    }

    /// Under the line "saved": the shell that starts now will be given the conversation, or it is
    /// told here.
    pub(super) fn offer(&mut self, program_is_shell: bool) {
        let Some(t) = self.talk.as_ref().filter(|t| !t.declined) else { return };
        if t.lives() {
            self.say("\x1b[0;2mThe agent of this tab still runs outside Ferma.\x1b[0m\r\n");
        } else if program_is_shell && takes_a_line(&ferma_pty::user_shell()) {
            self.offer = Offer::Due;
        } else {
            let text = format!("\x1b[0;2mTo continue:\x1b[0m {}\r\n", command(&t.id));
            self.offer = Offer::Shown;
            self.say(&text);
        }
    }
}

impl Daemon {
    /// The agent of tab `id` named its conversation, or has ended it.
    pub(super) fn set_talk(&mut self, id: u32, new: Option<Talk>) {
        // What an agent says as it is ended is said of a tab that keeps the conversation.
        let Some(s) = self.session(id).filter(|s| s.kill.is_none() && s.exit_code.is_none()) else { return };
        s.offer = Offer::None;
        if s.talk == new {
            return;
        }
        s.talk = new.clone();
        if let Some(new) = new {
            // Two programs in one conversation lose messages: it is of the last one only.
            let of = |t: &Option<Talk>| t.as_ref().is_some_and(|t| t.id == new.id);
            for s in self.sessions.iter_mut().flatten().filter(|s| s.id != id && of(&s.talk)) {
                (s.talk, s.offer) = (None, Offer::None);
                // What Enter does there is another thing now.
                s.hint_again();
            }
            self.pins.asleep.iter_mut().filter(|a| of(&a.meta.talk)).for_each(|a| a.meta.talk = None);
        }
        self.window_state_dirty = true;
        self.list_soon();
    }

    /// The user typed into a session that was given its conversation.
    pub(super) fn heard(&mut self, slot: usize, bytes: &[u8], paste: bool) {
        let Some(s) = self.sessions[slot].as_mut() else { return };
        let enter = !paste && bytes.contains(&b'\r');
        // What came after the last Enter is on a line.
        s.touched = !enter || bytes.last() != Some(&b'\r');
        // On which one is not known: a shell takes a moment to start what Enter gave it, and the
        // next prompt has what was typed meanwhile. Taken for one to come, unless a program in
        // front has the keys or Ctrl+C has dropped the line: at worst the command comes behind an
        // empty prompt, and not behind somebody's text.
        let read = s.line.running.is_some() && s.pty.takes_keys() && !s.ahead;
        s.ahead = s.touched && !read && bytes.last() != Some(&0x03);
        let Some(t) = s.talk.as_mut().filter(|_| s.offer != Offer::None) else { return };
        let empty = !paste && bytes.iter().all(|&b| b == b'\r');
        match s.offer {
            // Enter on the line as it was typed.
            Offer::Made if empty => (t.trying, s.offer) = (true, Offer::None),
            // An empty line is no other command.
            Offer::Due | Offer::Asked | Offer::Again | Offer::Shown if empty => {
                s.entered = Some(Instant::now());
                return;
            }
            _ if enter => (t.declined, s.offer) = (true, Offer::None),
            _ => s.offer = Offer::Edited,
        }
        self.list_soon();
    }

    /// Continue Conversation. The error is for the user.
    pub(super) fn go_on(&mut self, id: u32, cols: u16, rows: u16) -> Result<(), String> {
        let none = || "Can't continue: no such tab".to_string();
        let pinned = self.pinned(id).ok_or_else(none)?;
        if let Some(t) = self.asleep(id).and_then(|a| a.meta.talk.as_mut()) {
            t.declined = false;
        }
        // FR-SES-12: one nobody has looked at yet gets its line with the time first; a shell
        // starts with it.
        let rests = self.session(id).is_none_or(|s| s.rests());
        if pinned {
            self.wake(id, Some((cols, rows)));
        }
        let shell_is_shell = self.settings.default_command.is_empty();
        let slot = self.slot_of(id).ok_or_else(none)?;
        let s = self.sessions[slot].as_mut().ok_or_else(none)?;
        let Some(t) = s.talk.as_mut() else {
            return Err("Can't continue: no conversation was cut short in this tab".into());
        };
        if t.lives() {
            return Err("Can't continue: the agent of this tab still runs".into());
        }
        t.declined = false;
        if !s.default_shell && s.continues().is_none() {
            return Err("Can't continue: this tab runs another command".into());
        }
        if s.exit_code.is_some() {
            if s.default_shell && !shell_is_shell {
                return Err("Can't continue: new shells start with a command of yours (Settings → Shell)".into());
            }
            if !pinned {
                return self.restart(id, cols, rows, true);
            }
            self.resize_session(id, cols, rows);
            self.start_program(id, true)?;
            self.touched(id);
            if let Some(s) = self.session(id).filter(|s| s.default_shell) {
                s.offer = Offer::Asked;
            }
            return Ok(());
        }
        let now = Instant::now();
        match s.offer {
            // It may wait at its prompt already, and print nothing more.
            Offer::Due | Offer::Asked => {
                if s.takes_a_line(true) {
                    s.type_command(now);
                } else if s.look_again.is_none() && s.pty.takes_keys() && (s.prompted || !s.marks) {
                    // Something reads keys there, and it is not known to be the prompt. A shell that
                    // will tell of its prompt is still starting: the command waits for that.
                    return Err("Can't continue: a program runs in this tab".into());
                } else {
                    s.offer = Offer::Asked;
                }
            }
            Offer::Made | Offer::Again => {}
            // Its shell has just started.
            _ if rests && s.default_shell => s.offer = Offer::Asked,
            _ if !s.default_shell || !s.takes_a_line(true) => {
                return Err("Can't continue: a program runs in this tab".into());
            }
            _ if s.typed || s.touched => {
                // Ctrl+C: whatever is on the line, in any mode of its editor, goes as it does under
                // the user's own fingers. The command comes after the shell has answered: some
                // read what follows a signal before the signal.
                s.writeq.push_back(0x03);
                (s.offer, s.look_again) = (Offer::Again, Some(now + answer()));
            }
            _ => s.type_command(now),
        }
        self.pty_write(slot);
        self.list_soon();
        Ok(())
    }

    /// One more look at shells that have printed nothing more.
    pub(super) fn look_again(&mut self, now: Instant) {
        for slot in 0..self.sessions.len() {
            let Some(s) = self.sessions[slot].as_mut().filter(|s| s.look_again.is_some_and(|t| now >= t)) else {
                continue;
            };
            s.look_again = None;
            s.make_offer(now, true);
            // Still busy with Ctrl+C: the command comes with its next prompt.
            if s.offer == Offer::Again {
                s.offer = Offer::Asked;
            }
            self.pty_write(slot);
        }
    }

    // ---- the hand-over (FR-SES-10) ----

    /// Format 5: this run, the conversations of the sessions and of the tabs asleep.
    pub(super) fn encode_talks(&self, o: &mut Out) {
        o.str(&self.run_id);
        let sessions = self.sessions.iter().flatten().filter_map(|s| Some((s.id, s.talk.as_ref()?, s.offer)));
        let asleep = self.pins.asleep.iter().filter_map(|a| Some((a.id, a.meta.talk.as_ref()?, Offer::None)));
        let all: Vec<(u32, &Talk, Offer)> = sessions.chain(asleep).collect();
        o.u32(all.len() as u32);
        for (id, t, offer) in all {
            o.u32(id);
            encode(Some(t), o);
            o.u8(u8::from(t.trying));
            o.u8(offer.byte());
        }
    }

    pub(super) fn decode_talks(&mut self, r: &mut In<'_>) -> Option<()> {
        self.run_id = r.str()?;
        for _ in 0..r.u32()? {
            let id = r.u32()?;
            let talk = decode(r)?;
            let (trying, offer) = (r.u8()? != 0, Offer::of(r.u8()?));
            let talk = talk.map(|t| Talk { trying, ..t });
            if let Some(s) = self.session(id) {
                (s.talk, s.offer) = (talk, offer);
            } else if let Some(a) = self.asleep(id) {
                a.meta.talk = talk;
            }
        }
        Some(())
    }
}

/// On disk and in a hand-over: the agent, the number, whether it was declined. None is an empty
/// agent.
pub(super) fn encode(t: Option<&Talk>, o: &mut Out) {
    o.str(if t.is_some() { AGENT } else { "" });
    if let Some(t) = t {
        o.str(&t.id);
        o.u8(u8::from(t.declined));
        o.i32(t.pid);
        o.u64(t.started);
    }
}

/// The outer None is for bytes cut short; one of an agent not known here is none.
pub(super) fn decode(r: &mut In<'_>) -> Option<Option<Talk>> {
    let agent = r.str()?;
    if agent.is_empty() {
        return Some(None);
    }
    let t = Talk { id: r.str()?, declined: r.u8()? != 0, pid: r.i32()?, started: r.u64()?, trying: false };
    Some((agent == AGENT && is_id(&t.id)).then_some(t))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_conversation_reads_as_it_was_written() {
        let id = "3f2a9c1e-5b7d-4e21-9a60-8c4f1d2b7e55".into();
        let t = Talk { id, declined: true, pid: 4711, started: 1_797_364_440_123_456, trying: false };
        for t in [None, Some(t)] {
            let mut o = Out(Vec::new());
            encode(t.as_ref(), &mut o);
            assert_eq!(decode(&mut In(&o.0)), Some(t.clone()));
            for n in 0..o.0.len() {
                assert_eq!(decode(&mut In(&o.0[..n])), None, "cut at {n}");
            }
        }
        // A file changed by hand: nothing but a number gets onto a line.
        let mut o = Out(Vec::new());
        o.str(AGENT);
        o.str("; rm -rf ~ #");
        o.u8(0);
        o.i32(0);
        o.u64(0);
        assert_eq!(decode(&mut In(&o.0)), Some(None));
    }
}
