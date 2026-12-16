//! FR-AG-11: which tab has which conversation, and how it goes on there.

use std::time::Instant;

use ferma_core::Modes;

use super::Daemon;
use super::bytes::{In, Out};
use crate::session::Session;
use crate::talk::{AGENT, Offer, Talk, command, is_id, is_shell, takes_a_line};

impl Session {
    /// The shell waits for a line, and nothing runs in front of it.
    fn at_its_line(&self) -> bool {
        let pid = self.pty.pid();
        self.exit_code.is_none()
            && self.pty.foreground_group() == Some(pid)
            // Not a program its start-up files put in its place (`exec tmux`).
            && ferma_pty::process_name(pid).is_some_and(|n| is_shell(&n))
            && !self.term.modes().contains(Modes::ALT_SCREEN)
    }

    /// The command is typed as soon as the shell takes a line: it has just turned the paste mode
    /// on. Nobody presses Enter for the user.
    pub(super) fn make_offer(&mut self, now: Instant) {
        if self.offer != Offer::Due || !self.term.modes().contains(Modes::BRACKETED_PASTE) || !self.at_its_line() {
            return;
        }
        self.type_command(now);
    }

    fn type_command(&mut self, now: Instant) {
        let Some(t) = &self.talk else { return };
        self.writeq.extend(command(&t.id).as_bytes());
        self.offer = Offer::Made;
        // What the shell draws of it is no work.
        self.last_input = now;
    }

    /// Under the line "saved": the shell that starts now will be given the conversation, or it is
    /// told here (`takes_a_line`).
    pub(super) fn offer(&mut self, program_is_shell: bool) {
        let Some(t) = self.talk.as_ref().filter(|t| !t.declined) else { return };
        if program_is_shell && takes_a_line(&ferma_pty::user_shell()) {
            self.offer = Offer::Due;
        } else {
            let text = format!("\x1b[0;2mTo continue:\x1b[0m {}\r\n", command(&t.id));
            self.offer = Offer::Edited;
            self.say(&text);
        }
    }
}

impl Daemon {
    /// The agent of tab `id` named its conversation; "" is the end of it.
    pub(super) fn set_talk(&mut self, id: u32, talk: &str) {
        // What an agent says as it is ended is said of a tab that keeps the conversation.
        let Some(s) = self.session(id).filter(|s| s.kill.is_none() && s.exit_code.is_none()) else { return };
        let new = (!talk.is_empty()).then(|| Talk::new(talk));
        s.offer = Offer::None;
        if s.talk == new {
            return;
        }
        let moved = new.is_some() && s.talk.as_ref().is_none_or(|t| t.id != talk);
        s.talk = new;
        if moved {
            // Two programs in one conversation lose messages: it is of the last one only.
            let of = |t: &Option<Talk>| t.as_ref().is_some_and(|t| t.id == talk);
            for s in self.sessions.iter_mut().flatten().filter(|s| s.id != id && of(&s.talk)) {
                (s.talk, s.offer) = (None, Offer::None);
            }
            self.pins.asleep.iter_mut().filter(|a| of(&a.meta.talk)).for_each(|a| a.meta.talk = None);
        }
        self.window_state_dirty = true;
        self.list_soon();
    }

    /// The user typed into the shell that was given the conversation.
    pub(super) fn heard(&mut self, slot: usize, bytes: &[u8], paste: bool) {
        let Some(s) = self.sessions[slot].as_mut().filter(|s| s.offer != Offer::None) else { return };
        let Some(t) = s.talk.as_mut() else { return };
        if paste || !bytes.contains(&b'\r') {
            s.offer = Offer::Edited;
            return;
        }
        // Enter on the line as it was typed, or another command in its place.
        if s.offer == Offer::Made && bytes == b"\r" {
            t.trying = true;
        } else {
            t.declined = true;
        }
        s.offer = Offer::None;
        self.list_soon();
    }

    /// Continue Conversation. The error is for the user.
    pub(super) fn go_on(&mut self, id: u32, cols: u16, rows: u16) -> Result<(), String> {
        let size = Some((cols, rows));
        let pinned = self.pinned(id).ok_or("Can't continue: no such tab")?;
        if let Some(a) = self.asleep(id)
            && let Some(t) = a.meta.talk.as_mut()
        {
            t.declined = false;
        }
        // FR-SES-12: one nobody has looked at yet gets its line with the time first; a shell
        // starts with it.
        if pinned {
            self.wake(id, size);
        }
        let now = Instant::now();
        let Some(slot) = self.slot_of(id) else { return Err("Can't continue: no such tab".into()) };
        let Some(s) = self.sessions[slot].as_mut() else { return Err("Can't continue: no such tab".into()) };
        let Some(t) = s.talk.as_mut() else {
            return Err("Can't continue: no conversation was cut short in this tab".into());
        };
        t.declined = false;
        if !s.default_shell && s.continues().is_none() {
            return Err("Can't continue: this tab runs another command".into());
        }
        if s.exit_code.is_some() {
            if !pinned {
                return self.restart(id, cols, rows, true);
            }
            self.resize_session(id, cols, rows);
            self.start_program(id, true)?;
            self.touched(id);
            if let Some(s) = self.session(id).filter(|s| s.default_shell) {
                // One that does not say when it takes a line reads what was typed before.
                s.offer = Offer::Due;
                if !takes_a_line(&ferma_pty::user_shell()) {
                    s.type_command(now);
                    self.pty_write(slot);
                }
            }
            return Ok(());
        }
        if s.offer == Offer::Due {
            return Ok(());
        }
        if !s.default_shell || !s.at_its_line() {
            return Err("Can't continue: a program runs in this tab".into());
        }
        if s.offer != Offer::Made {
            if s.typed {
                // Ctrl+U: the line is the command, not the end of another one.
                s.writeq.push_back(0x15);
            }
            s.type_command(now);
            self.pty_write(slot);
        }
        self.list_soon();
        Ok(())
    }

    // ---- the hand-over (FR-SES-10) ----

    /// Format 5: the conversations of the sessions and of the tabs asleep.
    pub(super) fn encode_talks(&self, o: &mut Out) {
        let sessions = self.sessions.iter().flatten().filter_map(|s| Some((s.id, s.talk.as_ref()?)));
        let asleep = self.pins.asleep.iter().filter_map(|a| Some((a.id, a.meta.talk.as_ref()?)));
        let all: Vec<(u32, &Talk)> = sessions.chain(asleep).collect();
        o.u32(all.len() as u32);
        for (id, t) in all {
            o.u32(id);
            encode(Some(t), o);
            o.u8(u8::from(t.trying));
        }
    }

    pub(super) fn decode_talks(&mut self, r: &mut In<'_>) -> Option<()> {
        for _ in 0..r.u32()? {
            let id = r.u32()?;
            let talk = decode(r)?;
            let trying = r.u8()? != 0;
            let talk = talk.map(|t| Talk { trying, ..t });
            if let Some(s) = self.session(id) {
                s.talk = talk;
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
    }
}

/// The outer None is for bytes cut short; one of an agent not known here is none.
pub(super) fn decode(r: &mut In<'_>) -> Option<Option<Talk>> {
    let agent = r.str()?;
    if agent.is_empty() {
        return Some(None);
    }
    let (id, declined) = (r.str()?, r.u8()? != 0);
    Some((agent == AGENT && is_id(&id)).then(|| Talk { declined, ..Talk::new(&id) }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_conversation_reads_as_it_was_written() {
        let t = Talk { declined: true, ..Talk::new("3f2a9c1e-5b7d-4e21-9a60-8c4f1d2b7e55") };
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
        assert_eq!(decode(&mut In(&o.0)), Some(None));
    }
}
