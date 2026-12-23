//! `ferma-telegram`: a program for `notifications.command` of Ferma's settings (FR-AG-17). It takes
//! the line about an agent that waits and sends a message to its user in Telegram (FR-AG-18, ADR-0024).
//!
//!     ferma-telegram          the line on stdin, as fermad gives it
//!     ferma-telegram setup    the token of the bot on stdin; finds the chat to write to
//!     ferma-telegram test     a message to try it
//!
//! It runs once a message and is not a part of Ferma.app. The network is the system's curl; the
//! token goes to it through stdin, as arguments are seen in the list of processes.

use std::io::{self, IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ferma_client::json::{Value, decode, field, parse, quote};

const USAGE: &str = "usage: ferma-telegram          tell of an agent that waits (Ferma runs it: notifications.command)
       ferma-telegram setup    connect a bot: its token on stdin, or typed when asked for
       ferma-telegram test     send a message to try it";

const API: &str = "https://api.telegram.org";
/// One request, in seconds; `setup` asks for news that may take `LISTEN` to come.
const REQUEST: u64 = 8;
const LISTEN: u64 = 25;
/// Between the tries of a message: with the requests themselves about a minute.
const PAUSES: [Duration; 3] = [Duration::from_secs(2), Duration::from_secs(8), Duration::from_secs(20)];
/// The longest wait Telegram may ask for: a later message is of no use.
const FLOOD: Duration = Duration::from_secs(300);
/// How long `setup` waits for the user to open the link.
const SETUP: Duration = Duration::from_secs(300);
/// The line of fermad is a few KB at most.
const MAX_LINE: u64 = 64 << 10;

type Object = Vec<(String, Value)>;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let done = match args[..] {
        [] if io::stdin().is_terminal() => Err(USAGE.to_string()),
        [] => tell(),
        ["setup"] => setup(),
        ["test"] => test(),
        _ => Err(USAGE.to_string()),
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            // Into the log of fermad, when it runs this.
            eprintln!("ferma-telegram: {e}");
            ExitCode::FAILURE
        }
    }
}

// ---- the commands ----

fn tell() -> Result<(), String> {
    let mut line = String::new();
    io::stdin().take(MAX_LINE).read_to_string(&mut line).map_err(|e| format!("stdin: {e}"))?;
    let line = object(&line)?;
    let get = |key: &str| string(&line, key).ok_or_else(|| format!("no \"{key}\" in the line on stdin"));
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let cwd = string(&line, "cwd").unwrap_or_default();
    // A Ferma from before some of these has none in the line.
    let count = |key: &str| number(&line, key).unwrap_or(0);
    let news = News {
        event: string(&line, "event").unwrap_or_else(|| "wait".into()),
        status: string(&line, "status").unwrap_or_default(),
        text: get("text")?,
        title: get("title")?,
        folder: folder(Path::new(&cwd), &home),
        agent: string(&line, "agent"),
        background: count("background"),
        figures: figures(&line),
        working: count("working"),
        waiting: count("waiting"),
        prefix: string(&line, "prefix").unwrap_or_default(),
    };
    Account::load()?.send(&news.message())
}

fn test() -> Result<(), String> {
    Account::load()?.send(&hello("A message to try it"))?;
    println!("Sent.");
    Ok(())
}

fn setup() -> Result<(), String> {
    let token = read_token()?;
    let me = call(&token, "getMe", "{}", REQUEST)?;
    let bot = result(&me).and_then(|r| string(r, "username")).ok_or("Telegram did not name the bot")?;
    // The name of a bot is public: whoever writes to it first is not yet its user.
    let code = code()?;
    println!("Open this link where you have Telegram, and press Start:\n\n    https://t.me/{bot}?start={code}\n");
    println!("Waiting for it, five minutes at most…");
    let _ = io::stdout().flush();
    let chat = find_chat(&token, &format!("/start {code}"))?;
    let account = Account { token, chat };
    account.send(&hello("Will write here when an agent waits for you"))?;
    account.save()?;
    let program = std::env::current_exe().map_err(|e| e.to_string())?;
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| "/".into());
    println!("\nDone. Now let Ferma run it: this line goes into {},", ferma_config::path().display());
    println!("above the first [section]:\n");
    println!("    notifications.command = [{}]", quote(&ferma_config::tilde_path(&program, &home)));
    Ok(())
}

// ---- what the user reads ----

/// A text with its marks, as the bot API takes them.
#[derive(Default)]
struct Message {
    text: String,
    marks: String,
    /// It comes without a sound: nobody waits for an answer.
    silent: bool,
}

impl Message {
    /// One more line, all of it in `style` (`bold`, `italic`; "" for none).
    fn line(&mut self, style: &str, line: &str) {
        if !self.text.is_empty() {
            self.text.push('\n');
        }
        if !style.is_empty() {
            // Telegram counts in units of UTF-16.
            let (at, length) = (self.text.encode_utf16().count(), line.encode_utf16().count());
            let comma = if self.marks.is_empty() { "" } else { "," };
            self.marks += &format!("{comma}{{\"type\":\"{style}\",\"offset\":{at},\"length\":{length}}}");
        }
        self.text.push_str(line);
    }

    /// The line everything begins with: a sign that tells the kind at a glance, which Mac when the
    /// settings give it a name (`notifications.prefix`), and whose message it is.
    fn head(sign: &str, prefix: &str, name: &str) -> Message {
        let mut m = Message::default();
        let dot = if prefix.is_empty() { "" } else { " \u{b7} " };
        m.line("bold", &format!("{sign} {prefix}{dot}{name}"));
        m
    }
}

/// A message that is of no agent.
fn hello(text: &str) -> Message {
    let mut m = Message::head("👋", &ferma_config::load().0.notify_prefix, "Ferma");
    m.line("", text);
    m
}

/// The line of FR-AG-17 and FR-AG-19: an agent that waits, or what concerns all of them.
struct News {
    event: String,
    status: String,
    text: String,
    title: String,
    folder: String,
    /// None for a script that tells its status itself.
    agent: Option<String>,
    background: i64,
    /// How full the agent is and how much of the limits is used, where that is much.
    figures: String,
    /// Tabs with agents; of an agent that waits, the others.
    working: i64,
    waiting: i64,
    prefix: String,
}

impl News {
    fn message(&self) -> Message {
        // What Ferma says itself; anything else is in the words of the agent or the script.
        let plain = match self.text.as_str() {
            "needs your answer" => Some("Needs your answer"),
            "waiting for input" => Some("Waiting for input"),
            "finished its turn" => Some("Finished its turn"),
            _ => None,
        };
        let wait = self.event == "wait";
        let sign = match (self.event.as_str(), self.status.as_str()) {
            ("wait", "asking") => "❓",
            // An agent has words of its own for the end of a turn when an error broke it off.
            ("wait", "turn-done") if plain.is_none() && self.agent.is_some() => "⚠️",
            ("wait", "turn-done") => "✅",
            ("wait", _) => "💬",
            ("limit", _) => "📊",
            ("limit-reset", _) => "🔄",
            _ => "😴",
        };
        let mut m = Message::head(sign, &self.prefix, &self.title);
        m.silent = !matches!(sign, "❓" | "💬");
        if !self.text.is_empty() {
            m.line("", plain.unwrap_or(&self.text));
        }
        match self.background {
            ..=0 => {}
            1 => m.line("", "⏳ 1 background task still running"),
            n => m.line("", &format!("⏳ {n} background tasks still running")),
        }
        if wait && !self.figures.is_empty() {
            m.line("", &self.figures);
        }
        if wait || self.event == "limit" {
            let working = (self.working > 0).then(|| format!("{} working", self.working));
            let more = if wait { "more " } else { "" };
            let waiting = (self.waiting > 0).then(|| format!("{} {more}waiting", self.waiting));
            match (working, waiting) {
                (None, None) => {}
                (None, Some(waiting)) => m.line("", &format!("😴 No agent is working, {waiting}")),
                (Some(working), None) => m.line("", &working),
                (Some(working), Some(waiting)) => m.line("", &format!("{working}, {waiting}")),
            }
        }
        // What the name of the tab does not tell: without one of its own it is "folder — agent".
        let folder = Some(self.folder.as_str()).filter(|f| !f.is_empty() && !self.title.contains(f));
        let agent = self.agent.as_deref().filter(|a| !self.title.ends_with(&format!("\u{2014} {a}")));
        let foot: Vec<&str> = folder.into_iter().chain(agent).collect();
        if !foot.is_empty() {
            m.line("italic", &foot.join(" \u{b7} "));
        }
        m
    }
}

/// From this share on, in percent, a figure is worth a place in the message; a tab of Ferma shows its
/// context from there on too.
const MUCH: i64 = 70;

/// "Context 91% · week 74%, resets 27 Dec 15:00": what there is much of.
fn figures(line: &Object) -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let mut all = Vec::new();
    if let Some(c) = number(line, "context").filter(|&c| c >= MUCH) {
        all.push(format!("context {c}%"));
    }
    for (key, name) in [("five_hour", "5h"), ("seven_day", "week")] {
        let Some(limit) = inner(line, "limits").and_then(|l| inner(l, key)) else { continue };
        let Some(used) = number(limit, "used").filter(|&u| u >= MUCH) else { continue };
        let resets = number(limit, "resets").and_then(|t| u64::try_from(t).ok()).filter(|&t| t > now);
        let resets = resets.map_or(String::new(), |t| format!(", resets {}", ferma_pty::when(t, now)));
        all.push(format!("{name} {used}%{resets}"));
    }
    let mut text = all.join(" \u{b7} ");
    if let Some(first) = text.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    text
}

/// The name of the folder; none for the home folder, which has the name of the user.
fn folder(cwd: &Path, home: &Path) -> String {
    cwd.file_name().filter(|_| cwd != home).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

// ---- the bot and its chat ----

struct Account {
    token: String,
    chat: i64,
}

impl Account {
    /// Beside the settings of Ferma.
    fn file() -> PathBuf {
        ferma_config::path().with_file_name("telegram.json")
    }

    fn load() -> Result<Account, String> {
        let file = Account::file();
        let text = match std::fs::read_to_string(&file) {
            Ok(t) => t,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                return Err("no bot is connected: run ferma-telegram setup".into());
            }
            Err(e) => return Err(format!("{}: {e}", file.display())),
        };
        let read = || {
            let o = object(&text).ok()?;
            let token = string(&o, "token").filter(|t| is_token(t))?;
            Some(Account { token, chat: number(&o, "chat")? })
        };
        read().ok_or_else(|| format!("{} cannot be read: run ferma-telegram setup", file.display()))
    }

    /// For the user alone, and whole or not at all.
    fn save(&self) -> Result<(), String> {
        use std::os::unix::fs::OpenOptionsExt;
        let file = Account::file();
        let new = file.with_extension("json.new");
        let write = || {
            std::fs::create_dir_all(file.parent().unwrap_or(Path::new("/")))?;
            let _ = std::fs::remove_file(&new);
            let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&new)?;
            writeln!(f, "{{\"token\":{},\"chat\":{}}}", quote(&self.token), self.chat)?;
            f.sync_all()?;
            std::fs::rename(&new, &file)
        };
        write().map_err(|e: io::Error| format!("{}: {e}", file.display()))
    }

    /// Sends the message; tries again when the network fails.
    fn send(&self, m: &Message) -> Result<(), String> {
        // No preview: Telegram would open an address in a title.
        let body = format!(
            "{{\"chat_id\":{},\"text\":{},\"entities\":[{}],\"link_preview_options\":{{\"is_disabled\":true}},\
             \"disable_notification\":{}}}",
            self.chat,
            quote(&m.text),
            m.marks,
            m.silent
        );
        let mut pauses = PAUSES.into_iter();
        loop {
            let failed = match call(&self.token, "sendMessage", &body, REQUEST) {
                Ok(_) => return Ok(()),
                Err(f) => f,
            };
            let pause = pauses.next().filter(|_| failed.again).map(|p| failed.wait.unwrap_or(p));
            let Some(pause) = pause.filter(|&p| p <= FLOOD) else { return Err(failed.why) };
            std::thread::sleep(pause);
        }
    }
}

/// As BotFather gives it. Nothing else goes into an address.
fn is_token(t: &str) -> bool {
    let word = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    t.split_once(':').is_some_and(|(id, key)| id.bytes().all(|b| b.is_ascii_digit()) && !id.is_empty() && word(key))
}

/// From stdin; typed into a terminal it is not shown: the history of the tab would keep it.
fn read_token() -> Result<String, String> {
    let typed = io::stdin().is_terminal();
    let echo = |on: &str| typed.then(|| Command::new("/bin/stty").arg(on).status());
    if typed {
        print!("The token of the bot, from @BotFather (it is not shown): ");
        let _ = io::stdout().flush();
    }
    echo("-echo");
    let mut line = String::new();
    let read = io::stdin().read_line(&mut line);
    echo("echo");
    if typed {
        println!();
    }
    read.map_err(|e| format!("stdin: {e}"))?;
    let token = line.trim();
    is_token(token).then(|| token.to_string()).ok_or_else(|| "this is not the token of a bot (123456:ABC…)".into())
}

/// For the link: nobody guesses it in five minutes.
fn code() -> Result<String, String> {
    let mut b = [0u8; 12];
    let read = std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b));
    read.map_err(|e| format!("/dev/urandom: {e}"))?;
    Ok(b.iter().map(|b| format!("{b:02x}")).collect())
}

/// The private chat that `said` came from.
fn find_chat(token: &str, said: &str) -> Result<i64, String> {
    let (end, mut offset) = (Instant::now() + SETUP, 0);
    while Instant::now() < end {
        // No filter: Telegram would keep it for the next program that reads this bot and names none.
        let body = format!("{{\"offset\":{offset},\"timeout\":{LISTEN}}}");
        let news = match call(token, "getUpdates", &body, LISTEN + REQUEST) {
            Ok(n) => n,
            Err(f) if f.again => {
                std::thread::sleep(PAUSES[0]);
                continue;
            }
            Err(f) if f.code == 409 => {
                return Err(format!(
                    "another program reads the messages of this bot; stop it for a minute ({})",
                    f.why
                ));
            }
            Err(f) => return Err(f.why),
        };
        let Some(Value::Array(all)) = field(&news, "result") else { continue };
        for one in all.iter().filter_map(as_object) {
            offset = offset.max(number(one, "update_id").unwrap_or(0) + 1);
            let Some(m) = inner(one, "message") else { continue };
            let Some(chat) = inner(m, "chat") else { continue };
            if string(m, "text").as_deref() == Some(said) && string(chat, "type").as_deref() == Some("private") {
                return number(chat, "id").ok_or_else(|| "Telegram did not number the chat".into());
            }
        }
    }
    Err("nobody opened the link; run setup again".into())
}

// ---- the API ----

/// Why a request did not go.
struct Failed {
    why: String,
    /// The error of Telegram, 0 for the network.
    code: i64,
    /// It may go the next time; in so long, when Telegram says.
    again: bool,
    wait: Option<Duration>,
}

impl From<Failed> for String {
    fn from(f: Failed) -> String {
        f.why
    }
}

/// One request to the bot API: the answer, when it is a yes.
fn call(token: &str, method: &str, body: &str, seconds: u64) -> Result<Object, Failed> {
    let api = std::env::var("FERMA_TELEGRAM_API").unwrap_or_else(|_| API.into());
    // Without TLS to this Mac alone, for the tests: the token is in the address.
    let proto = if api.starts_with("http://127.0.0.1:") { "=http" } else { "=https" };
    let quoted = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
    let config = format!(
        "url = \"{}/bot{token}/{method}\"\nheader = \"Content-Type: application/json\"\ndata-raw = \"{}\"\n",
        quoted(&api),
        quoted(body)
    );
    // No word of an error shows the token.
    let network = |why: &str| Failed {
        why: format!("Telegram: {}", why.trim().replace(token, "…")),
        code: 0,
        again: true,
        wait: None,
    };
    let run = || {
        // -q first: no ~/.curlrc of the user.
        let mut c = Command::new("/usr/bin/curl")
            .args(["-q", "-g", "-sS", "--config", "-", "--connect-timeout", "5", "--proto", proto, "--max-time"])
            .arg(seconds.to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        if let Some(mut stdin) = c.stdin.take() {
            stdin.write_all(config.as_bytes())?;
        }
        c.wait_with_output()
    };
    let out = run().map_err(|e| network(&format!("curl: {e}")))?;
    if !out.status.success() {
        return Err(network(&String::from_utf8_lossy(&out.stderr)));
    }
    let answer = object(&String::from_utf8_lossy(&out.stdout)).map_err(|_| network("the answer is not its own"))?;
    if matches!(field(&answer, "ok"), Some(Value::Raw(raw)) if raw == "true") {
        return Ok(answer);
    }
    let code = number(&answer, "error_code").unwrap_or(0);
    let wait = inner(&answer, "parameters").and_then(|p| number(p, "retry_after"));
    Err(Failed {
        code,
        again: code == 429 || code >= 500,
        wait: wait.and_then(|s| u64::try_from(s).ok()).map(Duration::from_secs),
        ..network(&string(&answer, "description").unwrap_or_else(|| "it said no".into()))
    })
}

// ---- JSON ----

fn object(text: &str) -> Result<Object, String> {
    match parse(text)? {
        Value::Object(o) => Ok(o),
        _ => Err("not an object of JSON".into()),
    }
}

fn as_object(v: &Value) -> Option<&Object> {
    if let Value::Object(o) = v { Some(o) } else { None }
}

fn inner<'a>(o: &'a Object, key: &str) -> Option<&'a Object> {
    field(o, key).and_then(as_object)
}

fn result(o: &Object) -> Option<&Object> {
    inner(o, "result")
}

fn string(o: &Object, key: &str) -> Option<String> {
    match field(o, key)? {
        Value::Raw(raw) if raw.starts_with('"') => Some(decode(raw)),
        _ => None,
    }
}

fn number(o: &Object, key: &str) -> Option<i64> {
    if let Value::Raw(raw) = field(o, key)? { raw.parse().ok() } else { None }
}
