//! ferma-telegram as a user and fermad run it, against a server that stands in for Telegram.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use ferma_client::json::{Value, decode, field, parse};

const TOKEN: &str = "123456:AAsecret_token-x";

/// What a request asked for: the method of the bot API and its body.
struct Asked {
    path: String,
    body: String,
    /// The arguments of every program that ran at that moment.
    programs: String,
}

struct Telegram {
    api: String,
    asked: Receiver<Asked>,
    dir: PathBuf,
}

/// A server that gives `answer` the number of the request and what it asks; None closes the
/// connection without a word.
fn telegram(answer: impl Fn(usize, &Asked) -> Option<String> + Send + 'static) -> Telegram {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("ferma-telegram-test-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let api = format!("http://{}", listener.local_addr().unwrap());
    let (tx, asked) = channel();
    std::thread::spawn(move || {
        for (i, stream) in listener.incoming().enumerate() {
            let mut stream = stream.unwrap();
            let Some(a) = request(&stream) else { continue };
            if let Some(json) = answer(i, &a) {
                let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", json.len());
                let _ = stream.write_all((head + &json).as_bytes());
            }
            if tx.send(a).is_err() {
                return;
            }
        }
    });
    Telegram { api, asked, dir }
}

fn request(stream: &TcpStream) -> Option<Asked> {
    let mut r = BufReader::new(stream);
    let mut first = String::new();
    r.read_line(&mut first).ok()?;
    let mut length = 0;
    loop {
        let mut line = String::new();
        r.read_line(&mut line).ok()?;
        if let Some(n) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            length = n.trim().parse().unwrap();
        }
        if line.trim().is_empty() {
            break;
        }
    }
    let mut body = vec![0; length];
    r.read_exact(&mut body).ok()?;
    let ps = Command::new("ps").args(["-Axww", "-o", "args"]).output().unwrap();
    Some(Asked {
        path: first.split(' ').nth(1)?.to_string(),
        body: String::from_utf8(body).unwrap(),
        programs: String::from_utf8_lossy(&ps.stdout).into_owned(),
    })
}

impl Telegram {
    /// Runs the program with these arguments and `input` on its stdin.
    fn run(&self, args: &[&str], input: &str) -> Output {
        let mut child = Command::new(env!("CARGO_BIN_EXE_ferma-telegram"))
            .args(args)
            .env("FERMA_TELEGRAM_API", &self.api)
            .env("FERMA_CONFIG", self.dir.join("config.toml"))
            .env("HOME", "/Users/somebody")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        // One that says no before it reads has closed it.
        let _ = child.stdin.take().unwrap().write_all(input.as_bytes());
        child.wait_with_output().unwrap()
    }

    fn file(&self) -> PathBuf {
        self.dir.join("telegram.json")
    }

    fn is_set_up(&self) {
        std::fs::write(self.file(), format!("{{\"token\":\"{TOKEN}\",\"chat\":42}}")).unwrap();
    }

    fn next(&self) -> Asked {
        self.asked.recv_timeout(Duration::from_secs(5)).expect("no request came")
    }
}

impl Drop for Telegram {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn object(text: &str) -> Vec<(String, Value)> {
    let Value::Object(o) = parse(text).unwrap_or_else(|e| panic!("{e}: {text}")) else { panic!("no object: {text}") };
    o
}

fn said(o: &[(String, Value)], key: &str) -> String {
    match field(o, key) {
        Some(Value::Raw(raw)) if raw.starts_with('"') => decode(raw),
        Some(Value::Raw(raw)) => raw.clone(),
        other => panic!("{key}: {other:?}"),
    }
}

fn err(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

const OK: &str = r#"{"ok":true,"result":{}}"#;

/// A line of FR-AG-17.
fn line(title: &str, text: &str, cwd: &str) -> String {
    use ferma_client::json::quote;
    format!(
        "{{\"status\":\"asking\",\"text\":{},\"title\":{},\"cwd\":{},\"agent\":\"claude\",\"session\":3,\"run\":\"r1\",\"wait\":7}}\n",
        quote(text),
        quote(title),
        quote(cwd)
    )
}

#[test]
fn an_agent_that_waits_is_a_message() {
    // FR-AG-18: the name of the tab, the words, the name of the folder, and nothing else of the line.
    let t = telegram(|_, _| Some(OK.into()));
    t.is_set_up();
    let title = "Правка \"a\\b\" 🚜 \u{7}$(x) http://evil.example";
    let out = t.run(&[], &line(title, "Allow Bash", "/Users/somebody/work/Notes"));
    assert!(out.status.success(), "{}", err(&out));
    let a = t.next();
    assert_eq!(a.path, format!("/bot{TOKEN}/sendMessage"));
    let body = object(&a.body);
    assert_eq!(said(&body, "chat_id"), "42");
    assert_eq!(said(&body, "text"), format!("❓ {title}\nAllow Bash\nNotes · claude"));
    assert!(!a.body.contains("somebody") && !a.body.contains("r1"), "{}", a.body);
    // Telegram would open the address to show what is there.
    assert!(a.body.contains("\"is_disabled\":true"), "{}", a.body);
    assert!(!a.programs.contains("AAsecret"), "the token is in the list of processes");
    assert!(a.programs.contains("curl"), "{}", a.programs);
}

#[test]
fn the_mac_a_message_came_from_is_its_first_word() {
    // FR-AG-18: two Macs write to one chat. The line has the prefix of the settings of that Ferma.
    let t = telegram(|_, _| Some(OK.into()));
    t.is_set_up();
    let from = |prefix: &str, title: &str, cwd: &str| {
        let line = line(title, "Allow Bash", cwd).replace("\"wait\":7", &format!("\"wait\":7,\"prefix\":\"{prefix}\""));
        let out = t.run(&[], &line);
        assert!(out.status.success(), "{}", err(&out));
        let body = object(&t.next().body);
        let Some(Value::Array(bold)) = field(&body, "entities") else { panic!("nothing is bold") };
        let Value::Object(bold) = &bold[0] else { panic!("nothing is bold") };
        (said(&body, "text"), said(bold, "length").parse::<usize>().unwrap())
    };
    let first = "❓ 🏠 Дом · Notes";
    assert_eq!(
        from("🏠 Дом", "Notes", "/w/Notes"),
        (format!("{first}\nAllow Bash\nclaude"), first.encode_utf16().count()),
        "the whole first line is bold"
    );
    // The folder is left out for the name of the tab, not for that of the Mac.
    assert_eq!(from("Work", "Fix the build", "/w/Work").0, "❓ Work · Fix the build\nAllow Bash\nWork · claude");
    assert_eq!(from("", "Notes", "/w/Notes").0, "❓ Notes\nAllow Bash\nclaude");
    // `test` shows what the messages will look like.
    std::fs::write(t.dir.join("config.toml"), "notifications.prefix = \"Дом\"\n").unwrap();
    assert!(t.run(&["test"], "").status.success());
    assert!(said(&object(&t.next().body), "text").starts_with("👋 Дом · Ferma\n"));
}

/// The parts of the text that Telegram marks, each with how.
fn marked(body: &[(String, Value)]) -> Vec<(String, String)> {
    let text: Vec<u16> = said(body, "text").encode_utf16().collect();
    let Some(Value::Array(marks)) = field(body, "entities") else { panic!("nothing is marked") };
    let part = |m: &Value| {
        let Value::Object(m) = m else { panic!("no object") };
        let at = |key: &str| said(m, key).parse::<usize>().unwrap();
        let part = &text[at("offset")..at("offset") + at("length")];
        (said(m, "type"), String::from_utf16(part).unwrap())
    };
    marks.iter().map(part).collect()
}

#[test]
fn a_message_tells_at_a_glance_what_it_is_of() {
    // FR-AG-18, the owner: a sign for each kind, the name in bold, what is less needed below in italics.
    let t = telegram(|_, _| Some(OK.into()));
    t.is_set_up();
    let send = |status: &str, text: &str, title: &str, agent: &str, more: &str| {
        let line = format!(
            "{{\"status\":\"{status}\",\"text\":\"{text}\",\"title\":\"{title}\",\"cwd\":\"/w/site\",\"agent\":{agent},\"session\":3,\"run\":\"r\",\"wait\":7{more}}}\n"
        );
        let out = t.run(&[], &line);
        assert!(out.status.success(), "{}", err(&out));
        let body = object(&t.next().body);
        (said(&body, "text"), marked(&body))
    };
    let claude = "\"claude\"";
    let (text, marks) =
        send("turn-done", "finished its turn", "Fix 🚜", claude, ",\"background\":1,\"prefix\":\"Дом\"");
    assert_eq!(text, "✅ Дом · Fix 🚜\nFinished its turn\n⏳ 1 background task still running\nsite · claude");
    let mark = |kind: &str, part: &str| (kind.to_string(), part.to_string());
    assert_eq!(marks, [mark("bold", "✅ Дом · Fix 🚜"), mark("italic", "site · claude")]);
    let text =
        |status: &str, text: &str, title: &str, agent: &str, more: &str| send(status, text, title, agent, more).0;
    assert_eq!(text("asking", "Allow Bash", "Fix", claude, ""), "❓ Fix\nAllow Bash\nsite · claude");
    assert_eq!(text("waiting", "waiting for input", "Fix", claude, ""), "💬 Fix\nWaiting for input\nsite · claude");
    let two = text("turn-done", "finished its turn", "Fix", claude, ",\"background\":2");
    assert_eq!(two, "✅ Fix\nFinished its turn\n⏳ 2 background tasks still running\nsite · claude");
    // An agent has words of its own for the end of a turn only when an error broke it off.
    let error = text("turn-done", "API error: rate_limit", "Fix", claude, ",\"background\":0");
    assert_eq!(error, "⚠️ Fix\nAPI error: rate_limit\nsite · claude");
    // The words of a script are its own, and it is no agent.
    assert_eq!(text("turn-done", "npm is done", "Fix", "null", ""), "✅ Fix\nnpm is done\nsite");
    // Nothing is said twice.
    let (text, marks) = send("turn-done", "finished its turn", "site — codex", "\"codex\"", "");
    assert_eq!((text.as_str(), marks.len()), ("✅ site — codex\nFinished its turn", 1));
}

#[test]
fn a_message_tells_what_helps_to_decide_and_only_a_question_rings() {
    // FR-AG-17 to 19, the owner: how full, how much of the limits is used, who else works; a sound for
    // what needs an answer alone.
    let t = telegram(|_, _| Some(OK.into()));
    t.is_set_up();
    let send = |line: &str| {
        let out = t.run(&[], line);
        assert!(out.status.success(), "{}", err(&out));
        let body = object(&t.next().body);
        (said(&body, "text"), said(&body, "disable_notification") == "true", marked(&body))
    };
    // The end of 2099, as the clock on this wall has it.
    let resets = 4_102_444_800;
    let date = ferma_pty::when(resets, 0);
    let wait = |status: &str, text: &str, more: &str| {
        format!(
            "{{\"event\":\"wait\",\"status\":\"{status}\",\"text\":\"{text}\",\"title\":\"Fix\",\"cwd\":\"/w/site\",\"agent\":\"claude\",\"session\":3,\"run\":\"r\",\"wait\":7,{more},\"prefix\":\"\"}}\n"
        )
    };
    let limits = |five: u8, seven: u8| {
        format!(
            "\"limits\":{{\"five_hour\":{{\"used\":{five},\"resets\":0}},\"seven_day\":{{\"used\":{seven},\"resets\":{resets}}}}}"
        )
    };
    let full = format!("\"background\":1,\"context\":91,{},\"working\":2,\"waiting\":1", limits(69, 74));
    let (text, silent, _) = send(&wait("turn-done", "finished its turn", &full));
    let want = format!(
        "✅ Fix\nFinished its turn\n⏳ 1 background task still running\nContext 91% · week 74%, resets {date}\n2 working, 1 more waiting\nsite · claude"
    );
    assert_eq!((text, silent), (want, true));
    // From 70% on, each by itself; the first word begins the line.
    let some = format!("\"context\":69,{},\"working\":0,\"waiting\":2", limits(70, 71));
    let (text, silent, _) = send(&wait("asking", "Allow Bash", &some));
    let want = format!(
        "❓ Fix\nAllow Bash\n5h 70% · week 71%, resets {date}\n😴 No agent is working, 2 more waiting\nsite · claude"
    );
    assert_eq!((text, silent), (want, false));
    let none = "\"context\":null,\"limits\":{},\"working\":1,\"waiting\":0";
    let (text, silent, _) = send(&wait("waiting", "waiting for input", none));
    assert_eq!((text.as_str(), silent), ("💬 Fix\nWaiting for input\n1 working\nsite · claude", false));
    let (text, silent, _) = send(&wait("turn-done", "API error: x", "\"working\":0,\"waiting\":0"));
    assert_eq!((text.as_str(), silent), ("⚠️ Fix\nAPI error: x\nsite · claude", true));
    // What is of no tab.
    let of_all = |event: &str, title: &str, text: &str, more: &str| {
        send(&format!(
            "{{\"event\":\"{event}\",\"title\":\"{title}\",\"text\":\"{text}\",{more},\"prefix\":\"Дом\"}}\n"
        ))
    };
    let (text, silent, marks) = of_all(
        "all-stopped",
        "All agents have stopped",
        "2 waiting for you",
        "\"working\":0,\"waiting\":2,\"background\":3",
    );
    assert_eq!(text, "😴 Дом · All agents have stopped\n2 waiting for you\n⏳ 3 background tasks still running");
    assert!(silent && marks == [("bold".to_string(), "😴 Дом · All agents have stopped".to_string())], "{marks:?}");
    let week = limits(10, 91);
    let (text, silent, _) =
        of_all("limit", "Week limit is at 91%", "Resets 27 Dec 15:00", &format!("\"working\":2,\"waiting\":1,{week}"));
    assert_eq!(text, "📊 Дом · Week limit is at 91%\nResets 27 Dec 15:00\n2 working, 1 waiting", "not said twice");
    assert!(silent);
    let (text, silent, _) = of_all("limit", "5-hour limit is at 92%", "", "\"working\":0,\"waiting\":0");
    assert_eq!((text.as_str(), silent), ("📊 Дом · 5-hour limit is at 92%", true));
    let more = "\"stopped\":1,\"working\":0,\"waiting\":1";
    let (text, silent, _) = of_all("limit-reset", "Week limit has reset", "1 agent stopped because of it", more);
    assert_eq!((text.as_str(), silent), ("🔄 Дом · Week limit has reset\n1 agent stopped because of it", true));
}

#[test]
fn a_folder_that_tells_nothing_new_is_left_out() {
    // FR-AG-18: the home folder has the name of the user.
    let t = telegram(|_, _| Some(OK.into()));
    t.is_set_up();
    for cwd in ["/Users/somebody", "/w/Notes", "/", ""] {
        assert!(t.run(&[], &line("Notes", "finished its turn", cwd)).status.success());
        assert_eq!(said(&object(&t.next().body), "text"), "❓ Notes\nFinished its turn\nclaude", "{cwd}");
    }
}

#[test]
fn a_lost_connection_is_tried_again_and_a_refusal_is_not() {
    // FR-AG-18.
    let t = telegram(|i, _| (i > 0).then(|| OK.into()));
    t.is_set_up();
    let out = t.run(&[], &line("a", "b", "/w/c"));
    assert!(out.status.success(), "{}", err(&out));
    t.next();
    t.next();
    let no = r#"{"ok":false,"error_code":403,"description":"Forbidden: bot was blocked by the user"}"#;
    let t = telegram(move |_, _| Some(no.into()));
    t.is_set_up();
    let started = Instant::now();
    let out = t.run(&[], &line("a", "b", "/w/c"));
    assert!(!out.status.success());
    assert!(started.elapsed() < Duration::from_millis(1900), "a refusal is told at once");
    assert!(err(&out).contains("bot was blocked by the user"), "{}", err(&out));
    assert!(!err(&out).contains("AAsecret"), "{}", err(&out));
}

#[test]
fn a_flood_is_waited_out() {
    // FR-AG-18: ten agents end at once; Telegram says how long to wait.
    let wait = r#"{"ok":false,"error_code":429,"description":"Too Many Requests","parameters":{"retry_after":1}}"#;
    let t = telegram(move |i, _| Some(if i == 0 { wait } else { OK }.into()));
    t.is_set_up();
    let started = Instant::now();
    assert!(t.run(&[], &line("a", "b", "/w/c")).status.success());
    assert!(started.elapsed() >= Duration::from_secs(1));
    // Nobody needs the message an hour later (review: it asked again before the time, in vain).
    let long = r#"{"ok":false,"error_code":429,"description":"Too Many Requests: retry after 3600","parameters":{"retry_after":3600}}"#;
    let t = telegram(move |_, _| Some(long.into()));
    t.is_set_up();
    let out = t.run(&[], &line("a", "b", "/w/c"));
    assert!(!out.status.success() && err(&out).contains("retry after 3600"), "{}", err(&out));
    t.next();
    assert!(t.asked.try_recv().is_err(), "asked once");
}

#[test]
fn what_it_cannot_do_it_says() {
    // FR-AG-18: these lines come into the log of fermad.
    let t = telegram(|_, _| Some(OK.into()));
    let out = t.run(&[], &line("a", "b", "/w/c"));
    assert!(!out.status.success() && err(&out).contains("ferma-telegram setup"), "{}", err(&out));
    t.is_set_up();
    for bad in ["", "no json", "[]", "{\"title\":\"a\"}"] {
        assert!(!t.run(&[], bad).status.success(), "{bad}");
    }
    let out = t.run(&["sing"], "");
    assert!(!out.status.success() && err(&out).contains("usage"), "{}", err(&out));
    assert!(t.asked.try_recv().is_err(), "nothing was sent");
    std::fs::write(t.file(), "{").unwrap();
    assert!(err(&t.run(&["test"], "")).contains("telegram.json"));
}

/// The code in the link setup prints, taken from the message it waits for.
fn start(update: i64, user: i64, kind: &str, text: &str) -> String {
    format!(
        "{{\"update_id\":{update},\"message\":{{\"message_id\":1,\"from\":{{\"id\":{user}}},\"chat\":{{\"id\":{user},\"type\":\"{kind}\"}},\"text\":\"{text}\"}}}}"
    )
}

#[test]
fn setup_takes_the_chat_the_code_came_from() {
    // FR-AG-18: the name of a bot is public, and a stranger may have written to it first. Another
    // reader of the link (a group) is not taken either.
    let code = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    let known = code.clone();
    let t = telegram(move |_, a| {
        let method = a.path.rsplit('/').next().unwrap();
        Some(match method {
            "getMe" => r#"{"ok":true,"result":{"id":1,"username":"my_bot"}}"#.into(),
            // Telegram keeps the filter for whoever asks next with none: a program that shares the bot
            // got no presses of its buttons after a setup (review).
            "getUpdates" if a.body.contains("allowed_updates") => {
                r#"{"ok":false,"error_code":400,"description":"the filter of another program"}"#.into()
            }
            "getUpdates" if said(&object(&a.body), "offset") == "0" => {
                format!("{{\"ok\":true,\"result\":[{}]}}", start(7, 666, "private", "/start"))
            }
            "getUpdates" => {
                assert_eq!(said(&object(&a.body), "offset"), "8", "the one before is done with");
                // The code is printed before the first question.
                let code = loop {
                    let c = known.lock().unwrap().clone();
                    if !c.is_empty() {
                        break c;
                    }
                    std::thread::sleep(Duration::from_millis(10));
                };
                let text = format!("/start {code}");
                let (group, mine) = (start(8, 13, "group", &text), start(9, 42, "private", &text));
                format!("{{\"ok\":true,\"result\":[{group},{mine}]}}")
            }
            _ => OK.into(),
        })
    });
    let mut child = Command::new(env!("CARGO_BIN_EXE_ferma-telegram"))
        .arg("setup")
        .env("FERMA_TELEGRAM_API", &t.api)
        .env("FERMA_CONFIG", t.dir.join("config.toml"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(format!("{TOKEN}\n").as_bytes()).unwrap();
    let mut out = BufReader::new(child.stdout.take().unwrap());
    let mut printed = String::new();
    while !printed.contains("https://t.me/my_bot?start=") {
        assert_ne!(out.read_line(&mut printed).unwrap(), 0, "{printed}");
    }
    let c: String =
        printed.split("?start=").nth(1).unwrap().chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
    assert!(c.len() >= 16, "{c}");
    *code.lock().unwrap() = c;
    out.read_to_string(&mut printed).unwrap();
    assert!(child.wait().unwrap().success(), "{printed}");
    assert!(printed.contains("notifications.command = [\""), "{printed}");
    assert!(!printed.contains("AAsecret"), "{printed}");
    let saved = object(&std::fs::read_to_string(t.file()).unwrap());
    assert_eq!((said(&saved, "token"), said(&saved, "chat")), (TOKEN.into(), "42".into()));
    assert_eq!(std::fs::metadata(t.file()).unwrap().permissions().mode() & 0o777, 0o600);
    // The chat hears of it, and a message to try it goes there too.
    let sent = std::iter::from_fn(|| t.asked.try_recv().ok()).filter(|a| a.path.ends_with("/sendMessage")).count();
    assert_eq!(sent, 1);
    assert!(t.run(&["test"], "").status.success());
    assert_eq!(said(&object(&t.next().body), "chat_id"), "42");
}

#[test]
fn setup_changes_nothing_when_it_fails() {
    // FR-AG-18: no token of a bot, one Telegram does not know, and a bot another program reads.
    let no = r#"{"ok":false,"error_code":401,"description":"Unauthorized"}"#;
    let t = telegram(move |_, _| Some(no.into()));
    t.is_set_up();
    let before = std::fs::read(t.file()).unwrap();
    for bad in ["", "hello\n", "1:a\" \nurl=x\n"] {
        assert!(!t.run(&["setup"], bad).status.success(), "{bad}");
    }
    assert!(t.asked.try_recv().is_err(), "no token, no question");
    let out = t.run(&["setup"], TOKEN);
    assert!(!out.status.success() && err(&out).contains("Unauthorized"), "{}", err(&out));
    assert_eq!(std::fs::read(t.file()).unwrap(), before);
    let busy = r#"{"ok":false,"error_code":409,"description":"Conflict: terminated by other getUpdates request"}"#;
    let me = r#"{"ok":true,"result":{"id":1,"username":"my_bot"}}"#;
    let t = telegram(move |_, a| Some(if a.path.ends_with("getMe") { me } else { busy }.into()));
    let out = t.run(&["setup"], TOKEN);
    assert!(!out.status.success() && err(&out).contains("another program"), "{}", err(&out));
    assert!(!t.file().exists());
}
