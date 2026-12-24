//! FR-AG-19 over chains of what happens to the limits of an account, to two agents that use them and to
//! their user: that a limit has reset is told once of each agent it stopped, and never while it is used
//! up again; that one is nearly used up, once until it resets. Two reviews in a row found an order in
//! which the rule was wrong; here the machine looks for them (as in `away_model`).
//!
//! The model knows what the limits are; fermad knows what the files of the agents tell, a moment later.

use std::path::Path;

use super::away_model::{AFTER, Random, claude_in, fermad};
use super::*;

/// How long each limit lasts, in seconds, and its name in the line of the command.
const LASTS: [u64; 2] = [5 * 3600, 7 * 24 * 3600];
const NAMES: [&str; 2] = ["five_hour", "seven_day"];

#[derive(Clone, Copy, PartialEq, Debug)]
enum Is {
    Working,
    Rests,
    /// A limit stopped it: which one it stands at, and when that resets; whether the reset was told.
    Stopped(usize, u64, bool),
}

struct World {
    dir: PathBuf,
    d: Daemon,
    ids: [u32; 2],
    is: [Is; 2],
    wall: u64,
    /// Of each limit: the share used, and when it resets.
    used: [(u8, u64); 2],
    /// Until when it is told that a limit is nearly used up: by a line of its own, or by the end of the turn
    /// of an agent it stopped.
    said: [u64; 2],
    /// Until when an agent stands or stood at it. The user may have ended the agent before that was told.
    stood: [u64; 2],
    /// How long nobody has touched anything.
    alone: Duration,
    chain: Vec<String>,
}

impl World {
    fn new(dir: &Path) -> World {
        let mut d = fermad(dir);
        let claude = claude_in(dir).to_string_lossy().into_owned();
        let ids = [0; 2].map(|_| d.new_session(vec![claude.clone()], None, String::new(), 80, 24, None).unwrap());
        for id in ids {
            let end = Instant::now() + Duration::from_secs(10);
            while d.session(id).unwrap().seen.agent != Some(Agent::Claude) {
                assert!(Instant::now() < end, "the agent did not start");
                std::thread::sleep(Duration::from_millis(5));
                d.session(id).unwrap().look_in_front();
            }
        }
        World {
            dir: dir.to_path_buf(),
            d,
            ids,
            is: [Is::Rests; 2],
            wall: 0,
            used: [(0, 0); 2],
            said: [0; 2],
            stood: [0; 2],
            alone: Duration::ZERO,
            chain: Vec::new(),
        }
    }

    fn begin(&mut self, r: &mut Random) {
        self.wall = 1_800_000_000;
        for (i, lasts) in LASTS.into_iter().enumerate() {
            self.used[i] = (r.below(90) as u8, self.wall + 1 + r.below(lasts as usize) as u64);
        }
        (self.is, self.said, self.stood, self.alone) = ([Is::Rests; 2], [0; 2], [0; 2], Duration::ZERO);
        self.chain.clear();
        for i in 0..2 {
            self.hook(i, Status::Idle, "");
        }
        self.d.mac = Mac::default();
        // Half of the chains begin with both at work: what is rare needs two that are stopped.
        if r.below(2) == 0 {
            (0..2).for_each(|i| self.hook(i, Status::Working, "?"));
            self.is = [Is::Working; 2];
            self.chain.push("both work".into());
        }
        self.figures();
        self.pass();
    }

    fn handle(&mut self, m: Msg<'_>) {
        self.d.handle(0, m);
        let c = self.d.clients[0].as_mut().unwrap();
        assert!(!c.closing);
        c.out.clear();
    }

    fn hook(&mut self, i: usize, status: Status, agents: &str) {
        self.handle(Msg::SetStatus { session: self.ids[i], status, message: "", parts: 1, who: "", agents });
    }

    /// The files of the agents tell the limits as they are.
    fn figures(&mut self) {
        self.d.limits = Limits { five_hours: Some(self.used[0]), seven_days: Some(self.used[1]) };
    }

    /// What a stopped agent stands at once another limit is used up, or the same one anew.
    fn stands(&mut self) {
        let used = self.used;
        for is in &mut self.is {
            let Is::Stopped(at, until, told @ false) = *is else { continue };
            let new = (0..2).filter(|&l| used[l].0 == 100 || l == at && used[l].0 >= 95 && used[l].1 != until);
            if let Some(l) = new.max_by_key(|&l| used[l]) {
                *is = Is::Stopped(l, used[l].1, told);
                self.stood[l] = used[l].1;
            }
        }
    }

    /// One round of the loop of fermad: what it tells is right.
    fn pass(&mut self) {
        let _ = self.d.away_lines(Instant::now());
        let lines = self.d.mac_lines(Instant::now(), self.wall);
        for (_, line) in lines {
            let chain =
                || format!("{line}\n{:?} {:?} at {}\n  {}", self.is, self.used, self.wall, self.chain.join("\n  "));
            let Some(l) = (0..2).find(|&l| line.contains(&format!("\"limit\":\"{}\"", NAMES[l]))) else {
                assert!(line.contains("\"all-stopped\""), "{}", chain());
                continue;
            };
            assert!(self.alone + Duration::from_secs(1) >= AFTER, "the user is there: {}", chain());
            let (share, resets) = self.used[l];
            if line.contains("\"event\":\"limit\"") {
                assert!(share >= 90 && self.said[l] != resets, "{}", chain());
                let stands = |is: &Is| matches!(is, Is::Stopped(at, until, _) if (*at, *until) == (l, resets));
                assert!(!self.is.iter().any(stands), "the end of its turn tells it: {}", chain());
                self.said[l] = resets;
                continue;
            }
            assert!(share < 95, "it is used up: {}", chain());
            let mut stopped = 0;
            for is in &mut self.is {
                if let Is::Stopped(at, until, told @ false) = is
                    && *at == l
                    && *until <= self.wall
                {
                    (*told, stopped) = (true, stopped + 1);
                }
            }
            let said = format!("\"stopped\":{stopped},");
            assert!(stopped > 0 && line.contains(&said), "{stopped} of {line}\n  {}", self.chain.join("\n  "));
        }
    }

    /// Time goes by, and nobody touches anything; fermad wakes when it means to.
    fn passes(&mut self, by: Duration) {
        let mut left = by.as_secs();
        while left > 0 {
            let now = Instant::now();
            let waits = self.d.sessions.iter().flatten().filter_map(|s| s.away.due());
            let due = waits.chain(self.d.mac.due_at(now, self.wall)).min();
            let due = due.map_or(u64::MAX, |t| t.saturating_duration_since(now).as_secs_f64().ceil().max(1.0) as u64);
            let step = left.min(due);
            left -= step;
            self.wall += step;
            self.alone += Duration::from_secs(step);
            self.d.mac.age(Duration::from_secs(step));
            self.d.sessions.iter_mut().flatten().for_each(|s| s.away.age(Duration::from_secs(step)));
            self.resets();
            self.pass();
            self.in_time();
        }
        for (l, (share, resets)) in self.used.into_iter().enumerate() {
            let told = share < 90 || [self.said[l], self.stood[l]].contains(&resets);
            assert!(told || by < AFTER * 2, "{} is not told at {}\n  {}", NAMES[l], self.wall, self.chain.join("\n  "));
            if share >= 90 && by >= AFTER * 2 {
                self.said[l] = resets;
            }
        }
    }

    /// What had to be told by now was.
    fn in_time(&self) {
        let since = self.wall.saturating_sub(AFTER.as_secs() + 5);
        for is in self.is.iter().filter(|_| self.alone >= AFTER + Duration::from_secs(5)) {
            if let Is::Stopped(_, until, told) = *is {
                assert!(told || until > since, "not told: {is:?} at {}\n  {}", self.wall, self.chain.join("\n  "));
            }
        }
    }

    fn resets(&mut self) {
        for (used, lasts) in self.used.iter_mut().zip(LASTS) {
            while used.1 <= self.wall {
                *used = (0, used.1 + lasts);
            }
        }
    }

    fn touched(&mut self) {
        self.alone = Duration::ZERO;
    }

    /// A limit stops agent `i`: which one. `late`: the last figures come after the end of the turn.
    fn stopped(&mut self, i: usize, late: bool) -> usize {
        let mut l = (0..2).max_by_key(|&l| self.used[l]).unwrap();
        if late {
            let old = Some((94, self.used[l].1));
            let limits = &mut self.d.limits;
            *if l == 0 { &mut limits.five_hours } else { &mut limits.seven_days } = old;
        }
        let text = "You've hit your limit \u{b7} resets 3pm";
        self.handle(Msg::Doing { session: self.ids[i], step: DoingStep::Stop, call: "", text });
        // Of two that are at 96 % nobody can say which it was: the one known then.
        if late && self.used[l].0 < 100 && self.used[1 - l].0 >= 95 {
            l = 1 - l;
        }
        self.is[i] = Is::Stopped(l, self.used[l].1, false);
        self.stood[l] = self.used[l].1;
        if late {
            self.pass();
            self.figures();
        }
        l
    }

    fn happens(&mut self, r: &mut Random) -> bool {
        let i = r.below(2);
        // At 96 % one agent may work on while another is stopped already.
        let (full, stops) = (self.used.iter().any(|u| u.0 == 100), self.used.iter().any(|u| u.0 >= 95));
        let what = match r.below(15) {
            0 | 1 if self.is[i] != Is::Working => {
                self.d.at_the_tab(self.ids[i]);
                self.touched();
                self.hook(i, Status::Working, "?");
                self.is[i] = Is::Working;
                format!("the user sends a message to {i}")
            }
            // Its use of the limits, told at once by its file.
            2..=4 if self.is[i] == Is::Working && !full => {
                let l = r.below(2);
                // The last figure told before the stop may be short of the whole.
                let most = [100, 96][r.below(2)];
                self.used[l].0 = (self.used[l].0 + [3, 20, 100, 100][r.below(4)]).min(most);
                self.figures();
                self.stands();
                format!("{i} uses {} up to {}", NAMES[l], self.used[l].0)
            }
            5 | 6 if self.is[i] == Is::Working && stops => {
                // The last figures may come after the end of the turn.
                let late = r.below(3) == 0;
                let l = self.stopped(i, late);
                format!("{} stops {i}{}", NAMES[l], if late { ", and is told so late" } else { "" })
            }
            7 if self.is[i] == Is::Working => {
                self.hook(i, Status::TurnDone, "");
                self.is[i] = Is::Rests;
                format!("the turn of {i} ends")
            }
            7 if self.is[i] != Is::Rests => {
                self.d.at_the_tab(self.ids[i]);
                self.touched();
                self.hook(i, Status::Idle, "");
                self.is[i] = Is::Rests;
                format!("the user ends agent {i}")
            }
            8 | 9 => {
                let by = [20, 90, 1800, 6 * 3600, 30 * 3600][r.below(5)];
                self.chain.push(format!("{by} s pass"));
                self.passes(Duration::from_secs(by));
                return true;
            }
            10 => {
                self.touched();
                if r.below(2) == 0 {
                    self.d.at_the_tab(self.ids[i]);
                    format!("the user types in {i}")
                } else {
                    self.d.comes_to(self.ids[i]);
                    format!("the user looks at {i}")
                }
            }
            11 => {
                self.updated();
                "Ferma is updated".into()
            }
            // Every key puts off what is to be told.
            12 | 13 => {
                self.wall = self.used[r.below(2)].1.min(self.wall + 6 * 3600) + r.below(20) as u64;
                self.resets();
                self.d.at_the_tab(self.ids[i]);
                self.touched();
                format!("the user works in {i} until {}", self.wall)
            }
            14 if self.is == [Is::Working; 2] && !stops => {
                for (i, l) in [(i, 0), (1 - i, 1)] {
                    self.used[l].0 = 96;
                    self.figures();
                    self.stopped(i, false);
                    self.pass();
                }
                format!("five_hour stops {i}, then seven_day the other")
            }
            _ => return false,
        };
        self.chain.push(what);
        self.pass();
        true
    }

    /// FR-SES-10: the next fermad takes over all that this one tells it.
    fn updated(&mut self) {
        let file = self.dir.join("state");
        std::fs::write(&file, self.d.encode_state()).unwrap();
        for id in self.ids {
            let s = self.d.session(id).unwrap();
            std::mem::forget(std::mem::replace(&mut s.pty, ferma_pty::Pty::closed(0)));
        }
        self.d.sessions.clear();
        self.d = fermad(&self.dir);
        self.d.resume(&file).unwrap();
        for id in self.ids {
            self.d.session(id).unwrap().look_in_front();
        }
        // The deadlines begin anew.
        self.touched();
    }
}

#[test]
fn a_reset_is_told_once_of_each_agent_the_limit_stopped() {
    let dir = std::env::temp_dir().join(format!("ferma-limits-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut w = World::new(&dir);
    // More of them, and others: FERMA_CHAINS=300000 FERMA_SEED=7.
    let set = |name: &str| std::env::var(name).ok().and_then(|n| n.parse::<u64>().ok());
    let chains = set("FERMA_CHAINS").unwrap_or(2_000) as usize;
    let mut r = Random(0x9e37_79b9_7f4a_7c15 ^ set("FERMA_SEED").unwrap_or(0));
    // The short ones first: they are read more easily.
    for i in 0..chains {
        w.begin(&mut r);
        let mut left = 3 + i * 20 / chains;
        while left > 0 {
            left -= usize::from(w.happens(&mut r));
        }
        w.chain.push("nobody comes for long".into());
        w.passes(Duration::from_secs(8 * 24 * 3600));
    }
    for id in w.ids {
        ferma_pty::signal_group(w.d.session(id).unwrap().pty.pid(), ferma_pty::Signal::Kill);
    }
    let _ = std::fs::remove_dir_all(dir);
}
