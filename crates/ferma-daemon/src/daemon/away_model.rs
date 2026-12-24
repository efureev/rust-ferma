//! FR-AG-17 over chains of what an agent, its subagents and its user do, in every order they can: the
//! command is told once of each thing the user is waited for, and of nothing else. Four reviews in a
//! row found an order nobody had thought of; here the machine thinks of them. FR-AG-14: an answer from
//! any notification that came goes to what it told of, or nowhere.
//!
//! The agent of the model is what Claude Code does as fermad sees it: its hooks (`SetStatus`,
//! `Doing`), its title and the keys that reach it. It knows what is on its screen; fermad guesses.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::Path;

use ferma_proto::{A_FORM, ALLOW, ASIDE, Agent, FORM};

use super::*;

pub(super) const AFTER: Duration = Duration::from_secs(60);
const SUBAGENTS: [&str; 2] = ["s1", "s2"];

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Allow,
    Question,
    Form,
}

/// Something on the screen that only the user can end.
#[derive(Clone, Copy, Debug)]
struct Open {
    n: u32,
    of: &'static str,
    kind: Kind,
}

struct World {
    dir: PathBuf,
    d: Daemon,
    id: u32,
    /// Its title has the signs.
    signs: bool,
    title: &'static str,
    /// The first is on the screen.
    open: Vec<Open>,
    /// Whose calls were allowed and run: the hook of their end will come.
    runs: Vec<&'static str>,
    alive: BTreeSet<&'static str>,
    /// The agent itself is at its prompt since the turn of this number.
    rests: Option<u32>,
    /// The number of the last wait, and those the command was told of.
    last: u32,
    told: HashSet<u32>,
    /// Answered, and fermad cannot know it yet.
    doubt: Option<Open>,
    /// Whose request was answered on a phone or by a click, and the calls run on: fermad keeps it, as an older
    /// agent may show it still, and of a key it is not sure then which one it answered.
    phoned: BTreeSet<&'static str>,
    /// The hooks of two requests came in the other order.
    swapped: bool,
    /// The command was told of something while in doubt: it may have been this one.
    perhaps: Option<u32>,
    /// The notifications that can be answered, by the number of the wait: the request each is of, 0 for
    /// a message.
    notes: BTreeMap<u64, u32>,
    chain: Vec<String>,
}

pub(super) struct Random(pub(super) u64);

impl Random {
    pub(super) fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
}

pub(super) fn claude_in(dir: &Path) -> PathBuf {
    let path = dir.join("claude");
    let mut cc = std::process::Command::new("cc");
    cc.args(["-x", "c", "-o"]).arg(&path).arg("-").stdin(std::process::Stdio::piped());
    let mut cc = cc.spawn().unwrap();
    cc.stdin.take().unwrap().write_all(b"#include <unistd.h>\nint main(void) { for (;;) pause(); }\n").unwrap();
    assert!(cc.wait().unwrap().success());
    path
}

/// A fermad, and a client that says things to it.
pub(super) fn fermad(dir: &Path) -> Daemon {
    let socket = dir.join("fermad.sock");
    let _ = std::fs::remove_file(&socket);
    let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    let mut settings = Settings { socket, history_root: None, pinned_root: None, ..Settings::default() };
    settings.config.notify_command = vec!["/usr/bin/true".into()];
    settings.config.notify_command_after = AFTER.as_secs_f64();
    settings.config.notify_question_after = 20.0;
    let mut d = Daemon::new(listener, settings).unwrap();
    let (ours, _) = std::os::unix::net::UnixStream::pair().unwrap();
    d.clients.push(Some(Client { kind: Some(ClientKind::Ctl), ..Client::new(UnixStream::from_std(ours)) }));
    d
}

impl World {
    fn new(dir: &Path) -> World {
        let mut d = fermad(dir);
        let claude = claude_in(dir).to_string_lossy().into_owned();
        let id = d.new_session(vec![claude], None, String::new(), 80, 24, None).unwrap();
        let end = Instant::now() + Duration::from_secs(10);
        while d.session(id).unwrap().seen.agent != Some(Agent::Claude) {
            assert!(Instant::now() < end, "the agent did not start");
            std::thread::sleep(Duration::from_millis(5));
            d.session(id).unwrap().look_in_front();
        }
        World {
            dir: dir.to_path_buf(),
            d,
            id,
            signs: false,
            title: "",
            open: Vec::new(),
            runs: Vec::new(),
            alive: BTreeSet::new(),
            rests: None,
            last: 0,
            told: HashSet::new(),
            doubt: None,
            phoned: BTreeSet::new(),
            swapped: false,
            perhaps: None,
            notes: BTreeMap::new(),
            chain: Vec::new(),
        }
    }

    fn handle(&mut self, m: Msg<'_>) {
        self.d.handle(0, m);
        let c = self.d.clients[0].as_mut().unwrap();
        assert!(!c.closing);
        c.out.clear();
    }

    fn hook(&mut self, status: Status, message: &str, parts: u8, who: &str, agents: &str) {
        self.handle(Msg::SetStatus { session: self.id, status, message, parts, who, agents });
    }

    fn doing(&mut self, step: DoingStep, text: &str) {
        self.handle(Msg::Doing { session: self.id, step, call: "", text });
    }

    fn keys(&mut self, keys: &str, told: bool) {
        let slot = self.d.slot_of(self.id).unwrap();
        assert!(self.d.type_in(slot, keys.as_bytes(), None, told));
        self.d.sessions[slot].as_mut().unwrap().writeq.clear();
    }

    fn passes(&mut self, by: Duration) {
        let s = self.d.session(self.id).unwrap();
        s.prompt.age(by);
        s.away.age(by);
    }

    /// FR-SES-10: the next fermad takes over all that this one tells it.
    fn updated(&mut self) {
        let file = self.dir.join("state");
        std::fs::write(&file, self.d.encode_state()).unwrap();
        // The terminal goes over as it is.
        let s = self.d.session(self.id).unwrap();
        let last = s.last_wait;
        std::mem::forget(std::mem::replace(&mut s.pty, ferma_pty::Pty::closed(0)));
        self.d.sessions.clear();
        self.d = fermad(&self.dir);
        self.d.resume(&file).unwrap();
        let s = self.d.session(self.id).unwrap();
        s.look_in_front();
        // It counts from the time, and hours lie between two updates.
        s.last_wait = s.last_wait.max(last + 1000);
    }

    /// The title follows what is on the screen (`read_sessions` does the same with it).
    fn titled(&mut self) {
        // FR-AG-16: the sign turns while subagents work, though the agent itself rests.
        let stands = !self.open.is_empty() || self.rests.is_some() && self.alive.is_empty();
        let title = if stands { "\u{2733} t" } else { "\u{25d0} t" };
        if !self.signs || std::mem::replace(&mut self.title, title) == title {
            return;
        }
        let now = Instant::now();
        let slot = self.d.slot_of(self.id).unwrap();
        let s = self.d.sessions[slot].as_mut().unwrap();
        let mut news = s.title_sign.starts(title);
        let ended = s.behind.title(s.title_sign.works, now);
        if news {
            let shown = s.prompt.front_n();
            s.prompt.goes_on();
            news = s.next_request(shown, s.status == Status::Asking || shown.is_some(), now);
        }
        news |= ended.is_some_and(|message| s.held_turn_ends(&message));
        if news {
            self.d.status_changed(self.id);
        }
        if self.open.is_empty() && !stands {
            self.doubt = None;
        }
    }

    fn begin(&mut self, signs: bool) {
        // `SessionEnd`: all of the conversation before is over.
        self.hook(Status::Idle, "", 1, "?", "");
        let s = self.d.session(self.id).unwrap();
        s.title_sign = Default::default();
        (self.signs, self.title) = (signs, "");
        self.open.clear();
        self.runs.clear();
        self.alive.clear();
        self.told.clear();
        self.phoned.clear();
        self.notes.clear();
        self.chain.clear();
        (self.rests, self.doubt, self.perhaps, self.swapped) = (None, None, None, false);
        self.hook(Status::Working, "", 1, "", "?");
        self.titled();
    }

    /// The agent `of` stands still, or its calls run.
    fn busy(&self, of: &str) -> bool {
        self.open.iter().any(|o| o.of == of) || self.runs.contains(&of)
    }

    fn next(&mut self) -> u32 {
        self.last += 1;
        self.last
    }

    fn asks(&mut self, of: &'static str, kind: Kind) {
        let n = self.next();
        self.open.push(Open { n, of, kind });
        match kind {
            Kind::Allow => self.hook(Status::Asking, "Allow Bash: ls", ALLOW, of, "?"),
            Kind::Question => self.hook(Status::Asking, "Tea or coffee?", 1, of, "?"),
            Kind::Form => self.hook(Status::Waiting, "The key?", FORM, "", "?"),
        }
    }

    /// One thing happens, if it can now. False when it cannot.
    fn happens(&mut self, r: &mut Random) -> bool {
        let known = self.doubt.is_none();
        let first = self.open.first().copied();
        let what = match r.below(27) {
            op @ 0..=2 => {
                let of = ["", "s1", "s2"][r.below(3)];
                let can = if of.is_empty() { self.rests.is_none() } else { self.alive.contains(of) };
                if !can || self.busy(of) {
                    return false;
                }
                if op == 2 {
                    // Two calls made at once.
                    self.asks(of, Kind::Allow);
                    self.passes(Duration::from_millis(100));
                    self.asks(of, Kind::Allow);
                    format!("{of:?} asks twice at once")
                } else {
                    let kind = if r.below(3) == 0 { Kind::Question } else { Kind::Allow };
                    self.asks(of, kind);
                    format!("{of:?} asks: {kind:?}")
                }
            }
            3 if self.rests.is_none() && !self.busy("") && !self.busy(A_FORM) => {
                self.asks(A_FORM, Kind::Form);
                "a server shows a form".into()
            }
            4 | 5 if known && first.is_some() => {
                let o = self.open.remove(0);
                match o.kind {
                    Kind::Form => {
                        // With a request kept beside it a letter may have gone to the prompt, for all
                        // that fermad knows (`Prompt::keys`): the tab asks then until the calls end.
                        if self.open.is_empty() && self.phoned.is_empty() {
                            self.keys("x", false);
                        }
                        self.keys("\r", false);
                        self.doing(DoingStep::Batch, A_FORM);
                    }
                    _ => {
                        self.keys("1", false);
                        self.runs.push(o.of);
                        self.doubt = (!self.phoned.is_empty()).then_some(o);
                    }
                }
                format!("the user answers {o:?}")
            }
            6 if known && first.is_some_and(|o| o.kind != Kind::Form) => {
                self.passes(Duration::from_secs(3));
                let o = self.open.remove(0);
                self.runs.push(o.of);
                self.doubt = Some(o);
                self.phoned.insert(o.of);
                format!("a phone answers {o:?}")
            }
            7 | 8 => {
                let Some(&of) = self.runs.first() else { return false };
                if self.open.iter().any(|o| o.of == of) {
                    return false;
                }
                self.runs.retain(|r| *r != of);
                self.phoned.remove(of);
                self.doing(DoingStep::Batch, of);
                self.doubt = self.doubt.filter(|o| o.of != of);
                format!("the calls of {of:?} end")
            }
            9 => {
                if first.is_some() {
                    self.hook(Status::Asking, "", 1, "", "?");
                } else if self.rests.is_some() && self.alive.is_empty() {
                    self.hook(Status::Waiting, "Claude is waiting for your input", 1, "", "?");
                } else {
                    return false;
                }
                "it reminds".into()
            }
            10 if self.rests.is_none() && !self.busy("") && !self.busy(A_FORM) => {
                self.rests = Some(self.next());
                let who = self.alive.iter().copied().collect::<Vec<_>>();
                let agents = who.iter().map(|id| format!("{id} builds")).collect::<Vec<_>>();
                self.hook(Status::TurnDone, "", 1, &who.join(" "), &agents.join("\n"));
                format!("the turn ends, {who:?} go on")
            }
            11 if known && self.rests.is_some() && first.is_none() => {
                self.keys("go on\r", false);
                self.rests = None;
                self.hook(Status::Working, "", 1, "", "?");
                self.called();
                "the user sends a message".into()
            }
            12 => {
                let of = SUBAGENTS[r.below(2)];
                if self.alive.contains(of) {
                    if self.busy(of) || first.is_some() {
                        return false;
                    }
                    self.alive.remove(of);
                    // Its report begins a turn, or comes in the middle of one.
                    self.rests = None;
                    self.hook(Status::Working, "", ASIDE, of, "?");
                    format!("{of:?} is done")
                } else if self.rests.is_none() && !self.busy("") {
                    self.alive.insert(of);
                    self.called();
                    format!("{of:?} starts")
                } else {
                    return false;
                }
            }
            // With no title it is the last of two that is taken to be there still.
            13 if known && self.open.len() == 1 && (self.signs || !self.swapped) => {
                self.keys("\x1b[<0;5;5M", false);
                self.keys("\x1b[<0;5;5m", false);
                // Without the title it may have been an answer, until the agent reminds: it does
                // when no key comes for a while.
                let late = r.below(2) == 0;
                if late {
                    self.minute();
                }
                if first.is_some_and(|o| o.kind != Kind::Form) {
                    self.hook(Status::Asking, "", 1, "", "?");
                }
                // Of two that came at once one was answered: with no title it is not known which.
                self.phoned.extend(first.map(|o| o.of).filter(|_| !self.signs && !self.runs.is_empty()));
                format!("a click beside, and it reminds{}", if late { " a minute later" } else { "" })
            }
            14 => {
                self.keys("\x1b[I", true);
                self.chain.push("a minute passes".into());
                self.minute();
                return true;
            }
            15 if r.below(4) == 0 => {
                self.updated();
                "Ferma is updated".into()
            }
            16 if known && first.is_some_and(|o| o.kind != Kind::Form) => {
                // fermad does not see what is under the pointer. Not sooner than `LATE`.
                self.passes(Duration::from_secs(3));
                self.keys("\x1b[<0;5;5M", false);
                self.keys("\x1b[<0;5;5m", false);
                let o = self.open.remove(0);
                self.runs.push(o.of);
                self.doubt = Some(o);
                self.phoned.insert(o.of);
                format!("a click answers {o:?}")
            }
            17 if known && self.busy(A_FORM) => {
                self.open.retain(|o| o.of != A_FORM);
                self.doing(DoingStep::Batch, A_FORM);
                "the server takes its form back".into()
            }
            18 if known && self.alive.len() == 2 && first.is_none() && !self.busy("s1") && !self.busy("s2") => {
                // Two processes tell of them at once: the hooks may come in the other order.
                let (a, b) = if r.below(2) == 0 { ("s1", "s2") } else { ("s2", "s1") };
                self.asks(a, Kind::Allow);
                self.passes(Duration::from_millis(50));
                self.asks(b, Kind::Allow);
                let up = r.below(2);
                self.open.swap(0, up);
                self.swapped |= up != 0;
                format!("{a:?} and {b:?} ask at once, {:?} is on the screen", self.open[0].of)
            }
            19 if known && first.is_some_and(|o| o.kind != Kind::Form) && self.phoned.is_empty() => {
                let o = self.open[0];
                if o.of.is_empty() && !self.alive.is_empty() {
                    // Whether they go on is not told.
                    return false;
                }
                self.keys("\x1b", false);
                self.refused();
                format!("Esc refuses {o:?}")
            }
            20 if first.is_none() && self.rests.is_none() && self.alive.is_empty() => {
                self.runs.clear();
                self.phoned.clear();
                self.doubt = None;
                self.rests = Some(self.next());
                self.doing(DoingStep::Stop, "API error: overloaded");
                "an API error ends the turn".into()
            }
            21 if first.is_none() && !self.runs.is_empty() => {
                let of = self.runs[0];
                if self.doubt.is_some_and(|o| o.of != of) {
                    return false;
                }
                self.passes(Duration::from_millis(1100));
                self.runs.retain(|r| *r != of);
                self.phoned.remove(of);
                self.doubt = None;
                self.asks(of, Kind::Allow);
                self.passes(Duration::from_millis(300));
                self.doing(DoingStep::Batch, of);
                format!("{of:?} asks again, and the hook of the end of its calls comes after that")
            }
            22 | 23 => {
                // Decline, of any of them.
                if self.notes.is_empty() || first.is_some_and(|o| o.of.is_empty()) && !self.alive.is_empty() {
                    return false;
                }
                let (&wait, &n) = self.notes.iter().nth(r.below(self.notes.len())).unwrap();
                if !self.answers(wait, None) {
                    return false;
                }
                let what = format!("Decline of {n}");
                match first {
                    Some(o) => {
                        assert_eq!(o.n, n, "it went to {o:?}\n  {}", self.chain.join("\n  "));
                        self.refused();
                    }
                    // An older agent may show it still, for all that fermad knows.
                    None => assert!(!known, "{what}, and nothing asks\n  {}", self.chain.join("\n  ")),
                }
                what
            }
            24 | 25 => {
                if self.notes.is_empty() {
                    return false;
                }
                let (&wait, &n) = self.notes.iter().nth(r.below(self.notes.len())).unwrap();
                if !self.answers(wait, Some("do it")) {
                    return false;
                }
                let what = format!("a reply to the notification of {n}");
                assert!(first.is_none(), "{what} went to {first:?}\n  {}", self.chain.join("\n  "));
                self.rests = None;
                self.hook(Status::Working, "", 1, "", "?");
                self.called();
                what
            }
            26 => {
                // Comes to the tab, or looks through it; or it flashes by, and nothing is seen.
                let (id, n) = (self.id, first.map(|o| o.n).or(self.rests.filter(|_| self.alive.is_empty())));
                let how = r.below(3);
                match how {
                    0 => self.d.looks_through(id),
                    _ => self.d.comes_to(id),
                }
                if how == 1 {
                    // Long enough to see it.
                    self.passes(Duration::from_secs(1));
                }
                if how == 2 {
                    self.d.comes_to(0);
                } else if known {
                    self.told.extend(n);
                } else {
                    // What fermad takes to be on the screen may be another.
                    self.perhaps = n;
                }
                ["the user looks through the tab", "the user opens the tab", "the tab flashes by"][how].into()
            }
            _ => return false,
        };
        self.chain.push(what);
        self.titled();
        let wait = self.d.session(self.id).unwrap().wait();
        if wait != 0 {
            let n = self.open.first().map_or(0, |o| o.n);
            self.notes.entry(wait).or_insert(n);
        }
        true
    }

    /// The agent made a call, and it ended: Esc brings the last message back no more.
    fn called(&mut self) {
        self.passes(Duration::from_secs(3));
        self.doing(DoingStep::Batch, "");
    }

    /// An answer from the notification of `wait`: whether fermad gave it to the agent.
    fn answers(&mut self, wait: u64, reply: Option<&str>) -> bool {
        let slot = self.d.slot_of(self.id).unwrap();
        // The agent takes a paste.
        self.d.sessions[slot].as_mut().unwrap().term.advance(b"\x1b[?2004h", &mut NoScrollback);
        let went = self.d.answer_agent(self.id, wait, reply).is_ok();
        self.d.sessions[slot].as_mut().unwrap().writeq.clear();
        went
    }

    /// An Esc came to the request on the screen: that of the agent itself ends its turn.
    fn refused(&mut self) {
        let o = self.open.remove(0);
        if o.of.is_empty() {
            self.open.retain(|x| !x.of.is_empty());
            self.runs.retain(|r| !r.is_empty());
            self.phoned.remove("");
            self.rests = Some(self.next());
            self.doing(DoingStep::Stop, "");
        } else {
            self.runs.push(o.of);
            self.doubt = (!self.phoned.is_empty()).then_some(o);
        }
    }

    /// Nobody touches the tab for as long as the command waits.
    fn minute(&mut self) {
        self.passes(AFTER + Duration::from_secs(1));
        let lines = self.d.away_lines(Instant::now());
        let waits = self.open.first().copied();
        let n = waits.map(|o| o.n).or(self.rests.filter(|_| self.alive.is_empty()));
        let said = lines.first().map_or("", |l| l.1.as_str());
        let chain = || format!("signs: {}\n  {}\n  now: {said}", self.signs, self.chain.join("\n  "));
        if let Some(o) = self.doubt {
            // For all that fermad knows it waits still.
            assert!(lines.len() <= 1, "{}", chain());
            if !lines.is_empty() {
                self.told.insert(o.n);
                self.perhaps = n;
            }
            self.chain.push(format!("  in doubt, told: {said}"));
            return;
        }
        if n.is_some() && self.perhaps.take() == n && lines.is_empty() {
            self.told.extend(n);
        }
        let want = usize::from(n.is_some_and(|n| !self.told.contains(&n)));
        assert_eq!(lines.len(), want, "waits for {waits:?}, turn {:?}, told {:?}\n{}", self.rests, self.told, chain());
        if want == 1 {
            let words = match waits.map(|o| o.kind) {
                Some(Kind::Allow) => "Allow Bash",
                Some(Kind::Question) => "needs your answer",
                Some(Kind::Form) => "waiting for input",
                None => "",
            };
            assert!(said.contains(words), "not {words:?}\n{}", chain());
            let status = match waits.map(|o| o.kind) {
                Some(Kind::Allow | Kind::Question) => "\"status\":\"asking\"",
                Some(Kind::Form) => "\"status\":\"waiting\"",
                None => "\"status\":\"turn-done\"",
            };
            assert!(said.contains(status), "not {status}\n{}", chain());
        }
        self.told.extend(n);
        self.chain.push(format!("  told: {}", if want == 1 { said } else { "nothing" }));
    }
}

/// A folder of its own for the test `of`, and a world in it.
fn world(of: &str) -> (PathBuf, World) {
    let dir = std::env::temp_dir().join(format!("ferma-{of}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    (dir.clone(), World::new(&dir))
}

fn gone(dir: &Path, mut w: World) {
    ferma_pty::signal_group(w.d.session(w.id).unwrap().pty.pid(), ferma_pty::Signal::Kill);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn two_requests_whose_hooks_came_in_the_other_order_are_told_once_each() {
    // FR-AG-17 (review): the call of s1 was allowed, and s2 was told of; the end of that call told of s2
    // once more. Or both waited, one was answered on a phone, and nobody was told of the other.
    let (dir, mut w) = world("swapped");
    for (signs, by_key) in [(false, false), (false, true), (true, false), (true, true)] {
        w.begin(signs);
        for of in SUBAGENTS {
            w.alive.insert(of);
        }
        w.called();
        w.asks("s2", Kind::Allow);
        w.passes(Duration::from_millis(50));
        w.asks("s1", Kind::Allow);
        w.open.swap(0, 1);
        w.titled();
        if by_key {
            w.keys("1", false);
        } else {
            w.minute();
        }
        w.runs.push(w.open.remove(0).of);
        w.titled();
        if by_key {
            w.minute();
        }
        w.passes(Duration::from_secs(3));
        w.doing(DoingStep::Batch, "s1");
        w.minute();
        w.minute();
        let told = w.chain.iter().filter(|c| c.contains("Allow Bash")).count();
        assert_eq!(told, 2 - usize::from(by_key), "{signs} {by_key}\n{}", w.chain.join("\n"));
    }
    gone(&dir, w);
}

#[test]
fn the_command_is_told_once_of_all_that_waits() {
    let (dir, mut w) = world("away");
    // More of them, and others: FERMA_CHAINS=300000 FERMA_SEED=7.
    let set = |name: &str| std::env::var(name).ok().and_then(|n| n.parse::<u64>().ok());
    let chains = set("FERMA_CHAINS").unwrap_or(10_000) as usize;
    let mut r = Random(0x9e37_79b9_7f4a_7c15 ^ set("FERMA_SEED").unwrap_or(0));
    // The short ones first: they are read more easily.
    for i in 0..chains {
        w.begin(r.below(2) == 0);
        let mut left = 2 + i * 14 / chains;
        while left > 0 {
            w.passes(Duration::from_secs([0, 3, 3, 8][r.below(4)]));
            left -= usize::from(w.happens(&mut r));
        }
        w.minute();
    }
    gone(&dir, w);
}
