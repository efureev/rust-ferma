//! Wire protocol of Ferma (docs/architecture.md, section 5): frames, messages and
//! screen updates. No I/O: the connection lives in `ferma-client`.

pub mod msg;
pub mod screen;
pub mod wire;

pub use msg::{
    A_FORM, ALLOW, ASIDE, Agent, ClientKind, DoingStep, EndHow, Event, FORM, Frame, Limits, List, ListBuf, Msg, Notice,
    Progress, Refused, STOPPING, SessionInfo, Span, Status, VERSION, request_outside,
};
pub use screen::{Mirror, ScreenUpdate, TableMark, ViewInfo, encode_screen, view_row};
pub use wire::{FrameReader, ProtoError};

#[cfg(test)]
mod tests {
    use super::*;
    use ferma_core::{Config, NoScrollback, Terminal};

    fn roundtrip(m: &Msg<'_>) -> Vec<u8> {
        let mut out = Vec::new();
        m.encode(&mut out);
        let mut r = FrameReader::default();
        r.read_from(&mut &out[..]).unwrap();
        let (t, p) = r.next_frame().unwrap().unwrap();
        let back = Msg::decode(t, p).unwrap();
        let mut again = Vec::new();
        back.encode(&mut again);
        assert_eq!(out, again, "{m:?}");
        out
    }

    #[test]
    fn messages_roundtrip() {
        let mut argv = ListBuf::default();
        argv.push_str("claude");
        argv.push_str("--resume");
        let mut sessions = ListBuf::default();
        sessions.push_session(&SessionInfo {
            id: 3, name: "агент", status: Status::Waiting, ..SessionInfo::default()
        });
        // FR-WIN-6: the branch, a command running and the one before it.
        sessions.push_session(&SessionInfo {
            id: 4,
            branch: "feat/строка",
            running: "cargo",
            running_ms: Some(12_000),
            last: "git",
            last_exit: -1,
            last_ms: Some(0),
            conversation: "3f2a9c1e-5b7d-4e21-9a60-8c4f1d2b7e55",
            resumable: true,
            ..SessionInfo::default()
        });
        let none = ListBuf::default();
        let mut frames = ListBuf::default();
        let place = Frame { x: -1200, y: 40, w: 960, h: 620 };
        frames.push_frame(3, &place);
        frames.push_frame(9, &Frame::default());
        let msgs = [
            Msg::Hello { version: VERSION, kind: ClientKind::Ctl },
            Msg::List,
            Msg::New { cwd: "/tmp", name: "x", argv: argv.as_list(), cols: 80, rows: 24 },
            Msg::Kill { session: 7 },
            Msg::SetStatus {
                session: 1,
                status: Status::TurnDone,
                message: "готово",
                parts: 1,
                who: "?",
                agents: "a1 Fix\na2",
            },
            Msg::SetStatus {
                session: 1,
                status: Status::Asking,
                message: "A? (and 2 more)",
                parts: 3,
                who: "a24",
                agents: "?",
            },
            Msg::Input { session: 2, bytes: b"\x1b[A" },
            Msg::Paste { session: 2, bytes: b"text" },
            Msg::PasteTaken { session: 2 },
            Msg::ReloadSettings,
            Msg::WindowFront,
            Msg::SetMuted { session: 4, muted: true },
            Msg::AnswerAgent { session: 4, wait: 1 << 40, reply: Some("почини тесты\nи отправь") },
            Msg::AnswerAgent { session: 4, wait: 1 << 40, reply: Some("") },
            Msg::AnswerAgent { session: 4, wait: 7, reply: None },
            Msg::AgentAnswered { session: 4, wait: 7, refused: None },
            Msg::AgentAnswered { session: 4, wait: 7, refused: Some(Refused::Old) },
            Msg::AgentAnswered { session: 4, wait: 7, refused: Some(Refused::Draft) },
            Msg::AgentAnswered { session: 4, wait: 7, refused: Some(Refused::Gone) },
            Msg::AgentAnswered { session: 4, wait: 7, refused: Some(Refused::Busy) },
            Msg::SessionEvent {
                session: 1,
                event: Event::Status {
                    status: Status::Asking,
                    message: "Allow Bash: ls",
                    wait: u64::MAX,
                    agents: None,
                },
            },
            Msg::SetMuted { session: 4, muted: false },
            Msg::TabNewWith { cols: 80, rows: 24, cwd: "", argv: argv.as_list() },
            Msg::TabNewWith { cols: 80, rows: 24, cwd: "/tmp/a b", argv: none.as_list() },
            Msg::WindowAttachIn { window: 0, adopt: 0, cols: 80, rows: 24, cwd: "/tmp" },
            Msg::SaveHistory { session: 3, path: "/tmp/история.txt" },
            Msg::TabRestart { session: 5, cols: 120, rows: 40 },
            Msg::Welcome { version: VERSION, daemon: "0.1.24+1", build: "1-2-3", run: "5f3c" },
            Msg::Conversation {
                session: 5,
                agent: "claude",
                id: "3f2a9c1e-5b7d-4e21-9a60-8c4f1d2b7e55",
                pid: 4711,
                started: 1_797_364_440_123_456,
            },
            Msg::Conversation { session: 5, agent: "claude", id: "", pid: 0, started: 0 },
            Msg::TabContinue { session: 5, cols: 120, rows: 40 },
            Msg::Doing { session: 5, step: DoingStep::Start, call: "toolu_01", text: "Editing term.rs" },
            Msg::Doing { session: 5, step: DoingStep::End, call: "toolu_01", text: "" },
            Msg::Doing { session: 5, step: DoingStep::Stop, call: "", text: "" },
            Msg::Doing { session: 5, step: DoingStep::Batch, call: "", text: "a24" },
            Msg::Doing { session: 5, step: DoingStep::StartAside, call: "toolu_02", text: "Explore: ls" },
            Msg::TabReopen { cols: 120, rows: 40 },
            Msg::CopyLastOutput { request: 9, session: 2 },
            Msg::TurnText { session: 2, text: "Готово 😀\n```rust\nfn main() {}\n```" },
            Msg::CloseOthers { session: 5, force: false, asked: none.as_list() },
            Msg::CloseOthers { session: 5, force: true, asked: argv.as_list() },
            Msg::ConfirmOthers { session: 5, what: argv.as_list(), asked: argv.as_list() },
            Msg::HistorySaved { session: 3, lines: 1 << 40, lost: 2, path: "/tmp/h.txt", error: "" },
            Msg::HistorySaved { session: 3, lines: 0, lost: 0, path: "/tmp/h.txt", error: "disk full" },
            Msg::Appearance { dark: true },
            Msg::Appearance { dark: false },
            Msg::Copy {
                request: 1,
                session: 2,
                span: Span { from_row: 5, from_col: 1, to_row: 9, to_col: 3, rect: true },
            },
            Msg::Sessions(sessions.as_list()),
            Msg::SessionEvent { session: 1, event: Event::Notification { title: "t", body: "b" } },
            Msg::SessionEvent { session: 1, event: Event::Exited(-1) },
            Msg::WindowState { window: 2, active: 3, unclaimed: 1, asked: 70_000, tabs: sessions.as_list() },
            Msg::TabsAsked { n: 70_000 },
            Msg::WindowAttach { window: 0, adopt: 7, cols: 80, rows: 24 },
            Msg::WindowBind { window: 3 },
            Msg::Quick { on: true },
            Msg::QuickAttach { adopt: 7, cols: 80, rows: 24, hidden: true },
            Msg::QuickGone,
            Msg::PromptJump { session: 2, up: true },
            Msg::PromptJump { session: 2, up: false },
            Msg::CommandInfo { request: 4, session: 2, row: 1 << 40 },
            Msg::CommandIs { request: 4, exit: -2, millis: 1234 },
            Msg::CommandIs { request: 5, exit: i32::MIN, millis: u32::MAX },
            Msg::Search { session: 2, id: 7, query: "ошибка ERROR" },
            Msg::Search { session: 2, id: 8, query: "" },
            Msg::SearchStep { session: 2, id: 7, up: true },
            Msg::SearchStep { session: 2, id: 7, up: false },
            Msg::SearchFound { session: 2, id: 7, total: 35_631_818, done: false },
            Msg::SearchFound { session: 2, id: 9, total: 0, done: true },
            Msg::SearchHit { session: 2, id: 7, row: 1 << 40, col: 117, len: 12, index: 3, total: 120 },
            Msg::SearchHit { session: 2, id: 7, row: 0, col: 0, len: 0, index: 0, total: 0 },
            Msg::TabToWindow { session: 7, window: 2, index: 1 },
            Msg::WindowClose { into: 1 },
            Msg::TabsFrom { window: 7 },
            Msg::End { all: false, how: EndHow::Ask },
            Msg::End { all: true, how: EndHow::KeepBusy },
            Msg::End { all: true, how: EndHow::Force },
            Msg::End { all: true, how: EndHow::Unsaved },
            Msg::ConfirmEnd { all: true, what: argv.as_list(), pinned: 1 },
            Msg::ConfirmUnsaved { all: true, tabs: 2, error: "No space left on device" },
            Msg::ConfirmClose { session: 4, what: "vim", pinned: false, lines: 0 },
            Msg::ConfirmClose { session: 4, what: "", pinned: true, lines: 1 << 40 },
            Msg::SetPinned { session: 4, pinned: true },
            Msg::SetPinned { session: 4, pinned: false },
            Msg::WindowFrame { frame: Frame { x: -1200, y: 40, w: 960, h: 620 } },
            Msg::WindowPlaces { own: Frame::default(), others: frames.as_list(), quick: true },
            Msg::Ended { all: false, kept: true },
            Msg::NoSessions,
            Msg::TabsRefused { n: 7 },
            Msg::Error { text: "нет такой сессии" },
        ];
        for m in &msgs {
            roundtrip(m);
        }
        let list = sessions.as_list();
        let s = list.sessions().next().unwrap().unwrap();
        assert_eq!((s.id, s.name, s.status), (3, "агент", Status::Waiting));
        let back: Vec<(u32, Frame)> = frames.as_list().frames().map(|f| f.unwrap()).collect();
        assert_eq!(back, [(3, place), (9, Frame::default())]);
        assert!(place.is_known() && !Frame::default().is_known());
    }

    #[test]
    fn the_flags_of_a_session_do_not_mix() {
        // FR-TAB-15: one byte holds them.
        for i in 0..5 {
            let on = |k: usize| k == i;
            let s = SessionInfo {
                activity: on(0),
                attention: on(1),
                muted: on(2),
                pinned: on(3),
                asleep: on(4),
                ..SessionInfo::default()
            };
            let mut l = ListBuf::default();
            l.push_session(&s);
            assert_eq!(l.as_list().sessions().next().unwrap().unwrap(), s);
        }
    }

    #[test]
    fn the_progress_of_a_session_roundtrips() {
        // FR-TAB-17.
        for progress in [
            Progress::None,
            Progress::Share(0),
            Progress::Share(100),
            Progress::Error(40),
            Progress::Busy,
            Progress::Paused(7),
        ] {
            let s = SessionInfo { id: 5, conversation: "x", progress, ..SessionInfo::default() };
            let mut l = ListBuf::default();
            l.push_session(&s);
            assert_eq!(l.as_list().sessions().next().unwrap().unwrap(), s);
            roundtrip(&Msg::SessionEvent { session: 5, event: Event::Progress(progress) });
        }
        // A share over 100 is no share.
        let mut l = ListBuf::default();
        l.push_session(&SessionInfo { progress: Progress::Share(101), ..SessionInfo::default() });
        assert!(l.as_list().sessions().next().unwrap().is_err());
    }

    #[test]
    fn what_the_agent_is_doing_roundtrips() {
        // FR-AG-12.
        for (doing, doing_ms) in
            [("", None), ("cargo test", Some(0)), ("Explore: ls -1 /tmp", Some(125_000)), ("x", None)]
        {
            let s = SessionInfo { id: 5, doing, doing_ms, ..SessionInfo::default() };
            let mut l = ListBuf::default();
            l.push_session(&s);
            assert_eq!(l.as_list().sessions().next().unwrap().unwrap(), s);
            roundtrip(&Msg::SessionEvent { session: 5, event: Event::Doing { text: doing, running_ms: doing_ms } });
        }
    }

    #[test]
    fn the_agent_of_a_session_roundtrips() {
        // FR-TAB-18.
        for agent in Agent::ALL.iter().copied().map(Some).chain([None]) {
            let s = SessionInfo { id: 5, agent, ..SessionInfo::default() };
            let mut l = ListBuf::default();
            l.push_session(&s);
            assert_eq!(l.as_list().sessions().next().unwrap().unwrap(), s);
        }
        // One this version does not know: its byte comes before what the agent is doing.
        let mut bytes = Vec::new();
        SessionInfo::default().encode(&mut bytes);
        let mut doing = Vec::new();
        crate::wire::put_str(&mut doing, "");
        crate::wire::put_u32(&mut doing, u32::MAX);
        let at = bytes.len() - doing.len() - 1;
        bytes[at] = 200;
        assert!(List { count: 1, data: &bytes }.sessions().next().unwrap().is_err());
    }

    #[test]
    fn the_title_of_an_agent_loses_the_sign_it_begins_with() {
        // FR-TAB-18: the titles of the recording claude-paths; the tab has its own sign.
        for (told, want) in [
            ("✳ Claude Code", "Claude Code"),
            ("◐ Location of fn add definition", "Location of fn add definition"),
            ("◑ Location of fn add definition", "Location of fn add definition"),
            ("⠂ Claude Code", "Claude Code"),
            ("Claude Code", "Claude Code"),
            // No sign in front: a word, or a title that is nothing else.
            ("✳one", "✳one"),
            ("✳", "✳"),
            ("🚀 launch", "🚀 launch"),
            ("", ""),
        ] {
            assert_eq!(Agent::Claude.bare_title(told), want, "{told}");
        }
        // The titles of others, as their programs send them.
        for (agent, told, want) in [
            (Agent::Gemini, "◇  Ready (work)                                ", "Ready (work)"),
            (Agent::Gemini, "✋  Action Required (work)", "Action Required (work)"),
            (Agent::Qwen, "Qwen - work                                     ", "Qwen - work"),
            (Agent::OpenCode, "OC | Fix the build", "Fix the build"),
            (Agent::Copilot, "GitHub Copilot", "GitHub Copilot"),
            (Agent::Codex, "⠋ work", "work"),
        ] {
            assert_eq!(agent.bare_title(told), want, "{told}");
        }
    }

    #[test]
    fn notices_and_a_retry_roundtrip() {
        // NFR-REL-5: what fermad tells the window, and the window's answer.
        for kind in [
            Notice::HistoryDiskFailed,
            Notice::HistoryDiskFull,
            Notice::HistoryDropped,
            Notice::HistoryNearLimit,
            Notice::PinnedNearLimit,
        ] {
            roundtrip(&Msg::SessionEvent {
                session: 4,
                event: Event::Notice { kind, detail: "No space left on device" },
            });
        }
        roundtrip(&Msg::RetryDisk);
        // The byte that tells two kinds apart, set to a kind that does not exist.
        let (mut a, mut bad) = (Vec::new(), Vec::new());
        Msg::SessionEvent { session: 4, event: Event::Notice { kind: Notice::HistoryDiskFull, detail: "" } }
            .encode(&mut a);
        Msg::SessionEvent { session: 4, event: Event::Notice { kind: Notice::HistoryDropped, detail: "" } }
            .encode(&mut bad);
        let at = (0..a.len()).find(|&i| a[i] != bad[i]).unwrap();
        bad[at] = 9;
        let mut r = FrameReader::default();
        r.read_from(&mut &bad[..]).unwrap();
        let (t, p) = r.next_frame().unwrap().unwrap();
        assert!(Msg::decode(t, p).is_err(), "an unknown notice is refused");
    }

    #[test]
    fn a_retried_disk_notice_roundtrips() {
        roundtrip(&Msg::SessionEvent {
            session: 4,
            event: Event::Notice { kind: Notice::HistoryDiskRetried, detail: "" },
        });
    }

    #[test]
    fn a_message_over_the_frame_limit_becomes_an_error() {
        // Review: the receiver refuses frames over MAX_FRAME and drops the connection.
        let big = "x".repeat(wire::MAX_FRAME + 1);
        let mut out = Vec::new();
        Msg::Kill { session: 1 }.encode(&mut out);
        Msg::Text { request: 1, utf8: &big }.encode(&mut out);
        let mut r = FrameReader::default();
        r.read_from(&mut &out[..]).unwrap();
        let (t, p) = r.next_frame().unwrap().unwrap();
        assert!(matches!(Msg::decode(t, p).unwrap(), Msg::Kill { session: 1 }));
        let (t, p) = r.next_frame().unwrap().unwrap();
        assert!(matches!(Msg::decode(t, p).unwrap(), Msg::Error { .. }));
    }

    #[test]
    fn frames_split_anywhere_are_reassembled() {
        let mut out = Vec::new();
        for i in 0..50u32 {
            Msg::Kill { session: i }.encode(&mut out);
        }
        let mut r = FrameReader::default();
        let mut got = Vec::new();
        for chunk in out.chunks(7) {
            r.read_from(&mut &chunk[..]).unwrap();
            while let Some((t, p)) = r.next_frame().unwrap() {
                if let Msg::Kill { session } = Msg::decode(t, p).unwrap() {
                    got.push(session);
                }
            }
        }
        assert_eq!(got, (0..50).collect::<Vec<_>>());
    }

    #[test]
    fn a_huge_length_header_does_not_allocate() {
        // A hostile client announces a 1 GiB frame: the reader must not grow to it.
        let mut r = FrameReader::default();
        let mut data = vec![0u8; 64 * 1024];
        data[..4].copy_from_slice(&(1u32 << 30).to_le_bytes());
        r.read_from(&mut &data[..]).unwrap();
        r.read_from(&mut &data[..]).unwrap();
        assert!(r.capacity() <= 256 * 1024, "buffer grew to {}", r.capacity());
        assert!(r.next_frame().is_err());
    }

    #[test]
    fn oversized_screen_is_rejected() {
        let mut t = Terminal::new(10, 2, Config::default());
        t.advance(b"x", &mut NoScrollback);
        let mut out = Vec::new();
        encode_screen(&mut out, 1, &t, 0, ViewInfo::hot(&t, 0), 0..0, true, &mut TableMark::default());
        // Patch cols (payload offset 4 session + 1 flags) to 65535.
        out[6 + 5..6 + 7].copy_from_slice(&u16::MAX.to_le_bytes());
        let mut r = FrameReader::default();
        r.read_from(&mut &out[..]).unwrap();
        let (ty, p) = r.next_frame().unwrap().unwrap();
        assert!(Msg::decode(ty, p).is_err());
    }

    #[test]
    fn oversized_frame_is_an_error() {
        let mut r = FrameReader::default();
        r.read_from(&mut &[0xff, 0xff, 0xff, 0x7f, 1, 0][..]).unwrap();
        assert!(r.next_frame().is_err());
    }

    fn mirror_of(t: &Terminal, mark: &mut TableMark, m: &mut Mirror, full: bool, rows: &[usize]) {
        let mut out = Vec::new();
        encode_screen(&mut out, 9, t, 0, ViewInfo::hot(t, 0), rows.iter().copied(), full, mark);
        let mut r = FrameReader::default();
        r.read_from(&mut &out[..]).unwrap();
        let (ty, p) = r.next_frame().unwrap().unwrap();
        let Msg::Screen(u) = Msg::decode(ty, p).unwrap() else { panic!() };
        m.apply(&u).unwrap();
    }

    #[test]
    fn mirror_follows_full_and_diff_updates() {
        let mut t = Terminal::new(20, 4, Config::default());
        let (mut mark, mut m) = (TableMark::default(), Mirror::default());
        t.advance(
            "\x1b[31mred\x1b[0m e\u{301} 漢\r\n\x1b]8;;https://e.x\x1b\\link\x1b]8;;\x1b\\".as_bytes(),
            &mut NoScrollback,
        );
        mirror_of(&t, &mut mark, &mut m, true, &[]);
        assert_eq!(m.row_text(0), "red e\u{301} 漢");
        assert_eq!(m.row_text(1), "link");
        assert_eq!(m.style(m.row(0)[0]).fg, ferma_core::Color::indexed(1));
        assert_eq!(m.link(m.row(1)[0]).unwrap().uri.as_ref(), "https://e.x");
        assert_eq!((m.cursor.x, m.cursor.y), (4, 1));

        t.clear_dirty();
        t.advance(b"\r\n\x1b[1;32mgreen", &mut NoScrollback);
        let dirty: Vec<usize> = t.dirty_rows().collect();
        mirror_of(&t, &mut mark, &mut m, false, &dirty);
        assert_eq!(m.row_text(2), "green");
        assert!(m.style(m.row(2)[0]).attrs.contains(ferma_core::Attrs::BOLD));
        assert_eq!(m.row_text(0), "red e\u{301} 漢", "untouched rows stay");
        for y in 0..4 {
            assert_eq!(m.row(y), t.row(y), "row {y}");
        }
    }
}
