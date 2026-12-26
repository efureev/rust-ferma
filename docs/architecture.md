# Ferma — architecture

[Русский](architecture.ru.md) · **English**

This document describes the design of the first version. Requirements — docs/tz.md, memory model — docs/memory-model.md,
decisions and their reasons — docs/adr/.

## 1. Principles

1. **Event-driven work only.** Threads sleep in the kernel while there is no data, signal or nearest deadline.
   There are no periodic timers.
2. **Memory under budget.** Everything that grows with output is bounded by a budget in bytes. Buffers on the hot
   path are fixed-size and reused.
3. **State in one place.** Screens, history and tabs live in `fermad`. The window is a thin client that
   holds only the screen of the active tab.
4. **Pure core.** `ferma-core` turns bytes into screen state and knows nothing about the PTY, sockets or the window.
5. **Platform behind traits.** PTY, event waiting, rendering and notifications are replaceable for the sake of Linux.

## 2. Processes

```
            ┌──────────────── Ferma.app ────────────────┐
 user ─────► ferma (window)                             │
            │     │  Unix socket, ferma-proto           │
            │     ▼                                     │
            │   fermad ──PTY──► zsh / claude / commands │
            │     ▲   │                                 │
            │     │   └─► ~/Library/Caches/Ferma/history │
            │  fermactl ◄── Claude Code hooks, scripts  │
            └───────────────────────────────────────────┘
ferma ──► macOS Notification Center, Dock icon
```

| Process | Responsible for | Lives |
|---|---|---|
| `fermad` | PTY and processes, output parsing, screens and history, window tabs, agent statuses | While there are sessions or clients (FR-SES-7) |
| `ferma` | Window, tab bar, rendering of the active session, input, selection, notifications, Dock | Until the user quits the application; there may be no window (FR-WIN-3) |
| `fermactl` | Commands for scripts and hooks | One command — one short run |
| `ferma-update` | The release check, the download and the swap of the app (FR-UPD-1, ADR-0015) | One command — one run, started by `ferma` |
| `ferma-text` | The window for a long text: header, text, buttons (FR-WIN-10). Whoever opens it says what it shows | While the window is open; `ferma` gone, it closes |
| `ferma-telegram` | A message in Telegram about an agent that waits (FR-AG-18, ADR-0024); not in `Ferma.app` | One message — one run, started by `fermad` as `notifications.command` |

**Starting `fermad`.** The client connects to the socket. If it cannot connect, it starts `fermad`
in a separate session (`setsid`), waits for the socket to be ready (up to 3 s) and connects again. Two simultaneous
starts are resolved by a lock file next to the socket: the second `fermad` sees the lock and exits.
One that is leaving (Cmd+Q a moment ago, its pinned tabs still being saved) closes the connection without an answer: the
client then starts another. One that is stopping (`Shutdown`, SIGTERM) still answers, so that the hooks of agents that end
get through, but starts no session: it would end with it. `New` gets no answer: `fermactl new` sees the connection close and
goes to the next one. A window's `Hello` gets `Error` with the text `STOPPING` at once: a Ferma that is starting waits until the
connection closes and starts another `fermad`, while New Window, which connects on the main thread, says why and does not
wait.
`fermad` accepts connections only from processes of the same user (`getpeereid`), even if the directory
permissions were changed. The window does this, and reads its settings, on a thread of its own while AppKit starts
(`sharedApplication`, about 60 ms); a second thread makes a renderer and drops it, so Metal and Core Text have
loaded their drivers and font tables when the window makes its own (NFR-PERF-8; testing.md, 2.1).

## 3. Crates

| Crate | Contents | Depends on |
|---|---|---|
| `ferma-core` | Parsing via `vte`, row ring, style, grapheme and link tables, modes, cursor, terminal replies as a byte queue | `vte` (without `std`), `unicode-width` |
| `ferma-history` | Warm and cold tiers, row encoding, compression, on-disk segments, budget accounting | `ferma-core`, `lz4_flex`, `zstd`, `crc32fast` |
| `ferma-proto` | Protocol messages, encoding and decoding without memory allocations, screen mirror for clients | `ferma-core` (cell format) |
| `ferma-client` | Connection to `fermad`: socket path, starting `fermad`, blocking send and receive; a reader of JSON that keeps scalars as written (`json`: the agent's settings, hooks and status line) | `ferma-proto`, `ferma-pty` |
| `ferma-pty` | PTY, starting and terminating processes, signals, macOS process information, terminal raw mode, memory pressure (libdispatch of libSystem, declared here: no Objective-C, so `fermactl`, which every hook of an agent starts, and `fermad` load no framework) | `libc` |
| `ferma-daemon` (`fermad`) | Event loop, sessions, tabs, statuses, clients, memory pressure | all of the above, `mio`, `signal-hook-mio` |
| `ferma-render` | Metal rendering, glyph atlas, CoreText rasterization | `objc2`, `objc2-metal`, `objc2-quartz-core`, `objc2-core-text` |
| `ferma-app` (`ferma`) | Window, tabs, input and IME, selection, clipboard, notifications, Dock | `ferma-render`, `ferma-client`, `ferma-config`, `objc2-app-kit`, `objc2-user-notifications`, `dispatch2` (ADR-0011) |
| `ferma-config` | Settings file | — |
| `fermactl` | Command line | `ferma-client`, `ferma-proto`, `signal-hook` (fast startup, small size) |
| `ferma-update` | Updates: GitHub release, checks, swap; reports as lines of JSON | — (`curl`, `codesign` and others of macOS) |
| `ferma-text` | Library: the contract of the window for text (`Say`, `Told`) and its markup, no I/O. Program: the window itself, a platform layer | `objc2-app-kit`, `dispatch2` in the versions of `ferma-app` |
| `ferma-telegram` | Telegram's bot API: connecting a bot, one message; not in the bundle | `ferma-client` (`json`), `ferma-config`; `curl` of macOS |

**Dependency direction:** `core → history → daemon`; `proto` and `client` are used by `daemon` (tests), `app`, `fermactl`;
`render` is used only by `app`. No crate depends on `ferma-daemon` or `ferma-app`.
Platform crates (`objc2-*`, `rustix`) do not get into `ferma-core`, `ferma-history` or `ferma-proto`.

## 4. fermad

### 4.1 Threads

| Thread | Work | When it wakes up |
|---|---|---|
| I/O (main) | `mio::Poll`: PTYs of all sessions, listening socket, client sockets, SIGCHLD, `Waker`, the HEAD files of the tabs' repositories (`FileWatch`, ADR-0018) | Data, connection, signal, a changed branch, nearest deadline |
| History | Recompressing blocks into zstd and appending to segment files, deleting files | A job in the bounded queue (32); reports completion via `mio::Waker` |
| Search (FR-HIS-6) | One per open search of a window: reads the history from the newest rows, hands matches over in batches (ADR-0017) | Lives from `Search` to its end or the next query; wakes the loop via `mio::Waker` at most every 50 ms |
| Agent info (FR-AG-13, ADR-0022) | Reads `agent-<run>-<tab>.json` that the status line of Claude Code writes beside the socket: a plain file of the user of at most 64 KB | Started at the first read; a read asked a second after a hook of a tab with an agent (a deadline), or while it prints, at most once in 10 s; wakes the loop via `mio::Waker` with what it read |
| Save (FR-HIS-7) | One per save of a window: writes the history as text from the oldest rows, block by block, into a temporary file renamed into place | Lives from `SaveHistory` to its end, or stops at the next block when the window goes; wakes the loop once, at the end |
| The command for an agent that waits (FR-AG-17, ADR-0024) | One per running `notifications.command`, 16 at most: starts it, gives it the line, waits for its end | Lives as long as the program does; does not wake the loop |

`fermad` has no other threads (a search or save thread exists only while a window searches or saves; the agent info thread once a tab with an agent was read). The memory pressure handler is called by libdispatch on its own thread: it only
sets a flag and wakes the loop via `Waker` (section 4.6). Process resource accounting (FR-SES-8) is not
`fermad`'s: the window samples the process trees itself (below, 6.8), so a walk of the process list never holds up
output.

### 4.2 Loop iteration

1. Accept connections, read client messages. Put input into the PTY write queues.
2. Write to the PTY what the kernel accepts (non-blocking write). Input is processed before output: Ctrl+C
   gets through even during a stream.
3. For each PTY with data, read **at most 64 KiB** and parse it into the session state. Sessions that
   hit the limit stay in the "more pending" list, and the next `poll` runs with a zero timeout. This way one
   noisy session does not delay others (NFR-PERF-6), and `mio` in edge-triggered mode does not lose data.
4. Send frames to clients that have credit (section 5.3).
5. Handle SIGCHLD: for each session, `waitid(WNOHANG | WNOWAIT)` on its process, mark the
   finished ones. The process stays a zombie until the session is forgotten, so its PID cannot go to a foreign
   process that `fermad` might send a signal to.
6. Compute the nearest deadline: termination signal escalation, the "idle" threshold, the synchronized
   output timeout. No deadlines — infinite wait.

### 4.3 Backpressure

The PTY read buffer is a fixed 64 KiB per I/O thread; data is parsed into the screen state immediately.
There are no intermediate output queues. If parsing cannot keep up, the PTY buffer in the kernel fills up, and
the command slows down on write. The client is sent not a stream of changes but the current state of the changed
rows (section 5.3), so memory for a slow client does not grow.

Session events (BEL, title, directory, notification, OSC 52) within one read pass are coalesced: of
each kind the last one is sent, so a stream of BELs costs one event per 64 KiB of output, not one per
byte. For notifications this is what FR-AG-5 asks anyway: one session gets at most one notification per
`notifications.min_interval`, and the last one of a pass carries the latest text. A window with more than 1 MiB in its queue is not sent such events at all: their outcome arrives with the
next `WindowState`. A client with more than 64 MiB in its queue is disconnected.

Terminal replies (DA, DSR, OSC 10/11) are added to the PTY write queue only while it holds less than 1 MiB:
a program that sends queries and does not read the replies does not grow `fermad` memory. Client input is limited to
128 MiB per session.

### 4.4 Processes

- PTY: `posix_openpt`, `grantpt`, `unlockpt`; the master is non-blocking, with `FD_CLOEXEC`.
- Spawning: `std::process::Command` with `pre_exec`: only async-signal-safe calls in the child process —
  resetting signal handlers and the signal mask (an ignored SIGHUP otherwise survives `execve`), `setsid`,
  `TIOCSCTTY`. The slave is opened with `O_NOCTTY`, `IUTF8` is enabled on it.
- The master gets `FD_CLOEXEC` right after `posix_openpt`, otherwise a process spawned at that moment from
  another thread inherits it and prevents the terminal from closing.
- The `confstr(_CS_DARWIN_USER_TEMP_DIR)` path is computed once before the first `fork`: a first call
  that coincides with a `fork` on another thread leads to SIGKILL of the just-spawned process.
- Environment: only `HOME`, `USER`, `LOGNAME`, `SHELL`, `PATH`, `TMPDIR`,
  `SSH_AUTH_SOCK`, `LANG`, `LC_*` are taken from the `fermad` environment, plus the FR-SES-3 variables; the rest is built by the login shell. A custom command
  (`fermactl new -- claude`) is run through it as well: `$SHELL -l -c 'exec "$@"'`, so that `PATH` is the same as
  in a regular terminal.
- Termination — FR-SES-4. Escalation deadlines live in the event loop.
- Working directory of the foreground process (for Cmd+T without OSC 7): `tcgetpgrp` of the master, then
  `proc_pidinfo(PROC_PIDVNODEPATHINFO)`.
- The folder of a new tab and a new window (FR-TAB-14) is chosen in `fermad` by `new_tab_dir` and `new_window_dir`.
  OSC 7 with a host that is not this Mac (not empty, not `localhost`, not `gethostname` with `.local` or without)
  marks the session's folder foreign: the session line shows it, but a new tab does not take it. Nor does it take a
  folder of OSC 7 that is not local all the way unless the process's folder is that one (`Session::new_tab_dir`): text
  in the output must not make a new tab look at a server. Whether a folder can
  be used (`folder::Folders`; a folder that may be entered, `access(X_OK)`): a path local all the way (`ferma_pty::local_path`) is looked at in place; any other by a
  thread the loop waits for 0.2 s at most. Yes comes only from a look made now (a disk may be gone since an older
  one, and a start in a folder there would hang `fermad`); a folder whose look is still out is no folder, without a
  wait (at most 16 looks out). A start that cannot enter the folder (removed after the look, no permission) is made
  again in the home folder. The window of the new tab hears of a folder of one's own that did not open by the event
  `Notice::FolderGone`, once until it next opens.

### 4.5 Panic isolation

Processing of each session (parsing, terminal replies, history) is wrapped in `catch_unwind`. After a panic the session
screen is reset to an empty state with a marker, the PTY and process keep running, other sessions are not
affected (NFR-REL-2, ADR-0007). The `fermad` profile is built with `panic = "unwind"`.

### 4.6 Memory pressure

`fermad` subscribes to system memory pressure notifications (dispatch source). The signal is passed to the
I/O thread via `Waker`, and the budget manager flushes warm blocks to disk
(docs/memory-model.md, section 6).

### 4.7 Agent statuses

State machine per session:

| Event | New status | Source |
|---|---|---|
| `fermactl status working` / UserPromptSubmit | working | explicit |
| `fermactl status asking` / PermissionRequest | needs an answer | explicit |
| Enter, a digit, Shift+Tab, Esc in a tab that needs an answer (to every part of the question; a digit after typed text is text); Ctrl+C when no known agent is in front | needs an answer to the next request, with none left working | heuristic |
| `fermactl status waiting` / Notification | waiting for input (`permission_prompt`: needs an answer; one that only tells of something, as `auth_success`: no change) | explicit |
| `fermactl status turn-done --hook` / Stop | turn done (and the agent's last answer, FR-HIS-8) | explicit |
| `fermactl status idle` / SessionEnd | idle | explicit |
| OSC 9, OSC 777, BEL | waiting for input | terminal |
| Output arrived, no explicit status | working | heuristic |
| Silence longer than the threshold, no explicit status | idle | heuristic |
| Process exited | finished (code N) | process |

A request that nobody answered outranks any other word of the agent (`Session::agent_told`, FR-AG-1): a hook changes what
is known of the requests (`prompt.rs`), and the tab tells of the one on the screen; the status of the hook is set when no
request is open. The windows get an event only when the status or the request changed, or when it has a new number
(FR-AG-14): each event of "needs an answer" makes a notification.

An explicit status holds until the next explicit one, until the process exits or until the agent that told it ends
(FR-AG-2; one stopped by Ctrl+Z has not). Terminal signals override the
heuristic until the user responds with input. Output within the first 150 ms after input is considered echo and does not set
the "working" status. The silence threshold (5 s by default) is counted by a loop deadline, not a timer.

`fermactl status` finds the session by `FERMA_SESSION`, connects to `FERMA_SOCKET`, sends one
message and exits. Without the variables it exits immediately with code 0 (FR-AG-4). With `--hook` it reads the JSON of the
event and tells the number of the conversation (`Conversation`, FR-AG-11) and the agent's answer (`TurnText`, FR-HIS-8) too.
Called by an agent with another agent above it in the chain of processes up to `fermad` (`claude -p` in a command of the
agent), it exits without a word: the tab is not its own. So it does when `FERMA_RUN` in its environment is not of the run of
`fermad` that answers (`Welcome`): an agent in tmux has outlived Ferma, and its number is another tab's now.

`fermactl hooks install` adds these hooks only for a Claude Code of 2.1.335 or later (the first line of `claude --version`
within 5 s: `FERMA_CLAUDE`, `PATH`, the places its installers use) and takes them out for one known to be older: it would
show a dialog about an unknown event at each start.
`fermactl doing --hook` (FR-AG-12) runs from the hooks of the agent's calls: PreToolUse, PermissionDenied and PostToolBatch
(an end for each call of the batch) in the background (`async`), Interrupt and StopFailure as usual (they end the turn as
well: `fermad` turns "working" into "turn done", with the API error of StopFailure as its message); PostToolUse and PostToolUseFailure of
0.1.31 are taken too, and Install takes them out: a process a call for an end the batch tells anyway. It makes the line of a call itself (the command of Bash, "Editing term.rs", a
subagent's type in front), sends a `Doing` (for a batch, one a call) and says nothing whatever happens. `fermad` keeps it apart from the status:
the line, the call's `tool_use_id`, when it started (again at the answer to a question), and the last 64 calls whose end
came first (a late start of one is dropped, also after the end of the turn; after SessionEnd no start is taken). The end of a turn, a new prompt, "waiting", "idle", the end of the session and the agent leaving the foreground
clear it. The window hears of it as of the progress of a program: `SessionEvent` `Doing` to the window of the tab only, at most
once in 100 ms, the last word always; the tab list carries `doing` and `doing_ms` too. The window draws it as a second line of
the tab's picture, with the time once a call has run a minute: one timer for all tabs, while the window can be seen.

A conversation (`talk.rs`, `daemon/talks.rs`) is a field of a session and of a tab asleep. A shell that starts under a saved
screen is given `claude --resume <number>` once it is at its prompt: the mark OSC 133;A has come (when the shell gives them), the
terminal gives keys and not lines (`tcgetattr` on the master, `ICANON`), and nobody else is in the group of the shell. The first
key of the user calls that off. It is looked at after output of the session itself and once more after 150 ms of silence,
while the command is due. While the process of the
agent lives (its pid and start time) and is not in the terminal session of the ended program of the tab, the conversation is
not offered.

The command for a wait (`daemon/away.rs`, FR-AG-17). Every status event (`status_changed`) says what the tab waits for: the
request on the screen, by its place (of those that came together it goes by which is over first), or the next message. Another
wait puts a deadline into the time-out of `poll`, the same one does not, so a reminder of the agent changes nothing. Input
puts the deadline off (`at_the_tab`); what shows that the user has seen the tab takes it away: scrolling, a search, copying
(`looks_through`), switching to it, and its window in front (`comes_to`: `TabActivate`, `Focus`, `WindowFront`). A tab left for
another within a second gets its deadline back: a click on a notification may bring the window before the tab. Focus and pointer
reports (`told_only`) do nothing. When it comes, the wait
is checked once more, with Mute Tab and the agent in front.

What concerns all agents (`away::Mac`, FR-AG-19) is looked at after every round of the loop (`mac_due`): whether one still works, the
limits their files told, and those a limit stopped: each of these knows the limit it stands at and when that resets
(`Session::limited`, `stands_at`). Each has a deadline of its own in the same time-out, which any touch of any tab
puts off; the one of "all have stopped" goes when the user looks at a tab. The reset of a limit is a time of the wall clock: the Mac
may sleep through it, and then the next event of any kind tells.

### 4.8 Updating without stopping sessions (FR-SES-10)

A newer `fermad` takes every session over from the running one; the programs never notice.

1. A client sends `Upgrade { path }`. It is accepted before `Hello` and never changes, so from protocol 8 on a client of
   any version can ask an older `fermad` to make way for its own (a `fermad` of protocol 7 does not know it: that one
   last update goes through NFR-REL-7). `fermactl upgrade` sends it with the `fermad` next to it and waits until
   `fermad` answers as that program: `Welcome` carries its release (`0.1.0+<build>`, the build number from
   `scripts/bundle.sh`) and the inode, modification time and size of its program file (`ferma_client::build_of`).
2. `fermad` asks the program for `--state-formats` and refuses one that does not read every format it writes (another
   program, an older `fermad`): the requester gets an error and nothing changes.
3. It lets every parser come to rest (`Terminal::at_rest`) and acts on what they produced (replies to the programs,
   titles, bells), waits for the history thread to finish its writes and deletions (`Worker::idle`, at most 2 s) and
   writes a state file next to the socket (0600). The file (format 12) starts with the id, PTY master and pid of every
   session, a part that never changes; then windows and the order of their tabs, and for each session its metadata, the screen
   snapshot (`Terminal::snapshot`), the history (`History::hand_over`) and the input not yet written; last, each
   session's arguments (format 3, for Restart Tab Command, FR-SES-5): formats 1 and 2 are read without them, and such
   a session is not restarted. After them format 4: Mute Tab and the pin of every session, the pinned tabs asleep and the
   places of windows (FR-TAB-15); then format 5: the conversations with agents (FR-AG-11); then format 6: for each
   session whether its agent may hold a draft, and the requests not answered yet (FR-AG-14); then format 7: what each of
   them asks (FR-AG-1), who works on behind the agent of each session, and whether a message waits for the end of its
   turn (FR-AG-15, FR-AG-16); then format 8: which group of tabs is that of the quick terminal (FR-TAB-19); then format 9: how
   long each tab has until `notifications.command` (FR-AG-17), when its requests came and how many of those that came together
   were answered; then format 10: what its agent left in the background, whether a limit stopped it, and what was told of all agents
   (FR-AG-19); then format 11: which limit that is for each, and the limits of the account (FR-AG-13); then
   format 12: the end of the turn each tab waits since (FR-AG-17). Files of older formats are read without it. Saves of a history (FR-HIS-7) stop first and take their temporary
   files away.
4. The lock, the listening socket and every PTY master are kept open across exec, and `fermad` execs the new
   program with `--resume <file> --lock-fd <n> --listener-fd <n>`. The process stays the same, so the programs stay
   its children, the lock is never released and the socket keeps accepting connections.
5. The new `fermad` rebuilds the sessions: `History::take_over` first, then `Terminal::restore` replays the screen
   with the history as the place for rows a smaller hot history does not hold. A session it cannot read goes on with a
   blank screen; a file it cannot read past the first part gives every session a blank screen; none is left without an
   owner, and a session in no window it read goes to the first one. Format 1 (fermad before that part existed) is
   still read. It collects programs that ended meanwhile (their SIGCHLD went to the old process), keeps the history folders
   and deletes the state file. Clients lose their connections and connect again.

The screens travel as terminal output (text, SGR, OSC 8, cursor moves) plus a short versioned header, so a newer core
reads them whatever its cells look like. If the exec fails, the descriptors close on exec again, the file goes, the
requester gets an error and the old `fermad` goes on. Lost on the way: a sequence half-read at that moment, the
link of an erased cell, and for the session line and ⇧⌘C the running command with its time, the outcome of the last one and
the marks of its output (the next command has them again), the agent's last answer.

The window asks for it itself, and only of an older `fermad`: at start it compares the release in `Welcome` with its
own and the build with the `fermad` in its bundle (`ferma_client::should_hand_over`); an older Ferma next to a newer
`fermad` uses it as it is. An open window that loses its connection connects again in the background for up to 10 s
and shows the same tab group by its number, which the hand-over keeps.

## 5. Protocol (ferma-proto)

### 5.1 Transport

Unix socket. Frame: `u32 length | u16 type | data`, little-endian. Encoding is hand-written, into
reusable buffers, without `serde` on the hot path. The first message is `Hello { version, client kind }`,
the reply is `Welcome`. `fermad` accepts only its own protocol version; to a client of another version it replies with
`Error` asking to restart Ferma, the client shows this message (NFR-REL-7), and the sessions keep
running. A change to a message format bumps the version. A frame larger than 16 MiB is not sent: `Error`
is sent instead, so that the receiver does not drop the connection.

### 5.2 Messages

| Client → fermad | Purpose |
|---|---|
| `Hello` | Version and client kind: window, fermactl, text (`fermactl attach`) |
| `WindowAttach { window, adopt, cols, rows }` | Show a window: a new one around tab `adopt`, else a window no client shows yet, else a new one (section 5.4) |
| `WindowBind { window }` | A hidden window binds its group again after a reconnect, without a screen: it is told its tabs, nothing is shown, activated, resized or marked seen, and new sessions do not go there (FR-TAB-13; protocol 12) |
| `Quick { on }` | Whether the quick terminal is on (FR-WIN-11), as an ordinary window says. On: the last session closed does not quit Ferma; off: the tabs of its group go to the group of this window (protocol 35) |
| `QuickAttach { adopt, cols, rows, hidden }` | The window of the quick terminal shows its group, the only marked one (FR-TAB-19): with the tab `adopt` in it; `hidden` only binds it, with no screen and no new shell. Who asked last has the group (protocol 35) |
| `TabNew`, `TabClose { force }`, `TabActivate`, `TabMove` | Tab management within the window; the name is set by `Rename` |
| `TabsAsked { n }` | FR-TAB-4: right after a request that may change the tabs of the window or the one in front (`TabActivate`, `TabNew`, `TabNewWith`, `TabReopen`, `TabClose`, `CloseOthers`, `TabRestart`, `TabContinue`, `TabToWindow`, `TabsFrom`, `TabMove`, `SetPinned`, `QuickAttach` with a tab): the `n`-th of the connection. Answered by a `WindowState`, also when nothing changed (protocol 37) |
| `TabNewWith { cols, rows, cwd, argv }` | A new tab running `argv` (through the login shell; empty: the shell) in `cwd` (empty: the folder of the tab in front), made active: the palette's New Claude Code Tab Here and New Tab in Folder… (FR-WIN-7). A `cwd` that is not a usable folder (looked at as in FR-TAB-14) opens nothing and is answered by `Error` |
| `CopyLastOutput { request, session }` | FR-HIS-8, Copy Last Command Output: the rows of the last command's output (from its OSC 133;C to its D, kept by `Terminal::last_output`, also when the prompt went to the warm tier) as text from every tier, through `copy_text`; answered by `Text` or by `Error` saying why there is none |
| `TurnText { session, text }` | FR-HIS-8: the agent's last answer, from its Stop hook (`fermactl status turn-done --hook` reads `last_assistant_message`); fermad keeps the last one a session (256 KB at most, control characters out, with `Terminal::command_starts` then) for `CopyLastOutput`, which gives it while no command started after it (a count, not a row: a reflow renumbers rows) |
| `Doing { session, step, call, text }` | FR-AG-12: a hook of the agent tells of one of its calls: `Start` with its line, `End` (PostToolBatch, a call at a time; PermissionDenied; PostToolUse and PostToolUseFailure of 0.1.31), `Stop` (Interrupt; StopFailure with its error in `text`: the turn is done), `Batch` (PostToolBatch once, the number of the subagent in `text`: nothing of it asks any more, FR-AG-14; protocol 33); `call` is its `tool_use_id`. Answered by `Done` (protocol 31) |
| `TabReopen { cols, rows }` | FR-TAB-3, Reopen Closed Tab: the newest tab the user closed in this window (fermad keeps at most 10 and 64 KB, in memory) comes back in its place, its arguments in its folder, with its name and Mute Tab; nothing kept or its folder gone: `Error` |
| `CloseOthers { session, force, asked }` | FR-TAB-3, Close Other Tabs: every tab of the session's window but this one closes; without `force`, work in any of them is answered by `ConfirmOthers { session, what, asked }` (one string a session, and the ids asked about) and nothing closes; with it, only the tabs `asked` names (a tab that came while the question was open stays) |
| `TabRestart { session, cols, rows }` | FR-SES-5, Restart Tab Command: an ended session's arguments again (kept by fermad, handed over in format 3) in its folder, in its tab's place and with its name; the ended session goes. A session still running, or handed over without its arguments, is answered by `Error` |
| `SaveHistory { session, path }` | The whole history of the session as text into the file at `path` (FR-HIS-7), on a thread; answered by `HistorySaved { session, lines, lost, path, error }` (lines written and blocks lost, or why there is no file) |
| `WindowAttachIn { window, adopt, cols, rows, cwd }` | As `WindowAttach`, and a new window's first tab starts in `cwd` instead of the folder of the settings (New Tab in Folder… with Option); a folder that is not usable: the settings' folder, and `Error` |
| `SetMuted { session, muted }` | The tab posts no notifications and is not counted on the Dock, or does again (FR-AG-10); fermad keeps the flag and every window hears it as bit 2 of the flags of `SessionInfo` |
| `AnswerAgent { session, wait, reply }` | FR-AG-14: an answer from a notification to what the agent waited for (`wait`, from the status event): a text, or none to decline its request. Answered by `AgentAnswered` (protocol 33) |
| `SetPinned { session, pinned }` | Pin the tab or make it an ordinary one again (FR-TAB-15); answered by `Done`, or `Error` saying why not; windows hear of the pin and of sleep as bits 3 and 4 of the flags of `SessionInfo` (protocol 26) |
| `Conversation { session, agent, id, pid, started }` | The agent named its conversation in a hook (FR-AG-11); an empty `id` ends it. Answered by `Done`; anything but a UUID of an agent we know is dropped. One tab has a conversation: the last one that named it (protocol 27) |
| `TabContinue { session, cols, rows }` | FR-AG-11, Continue Conversation: a shell gets the command on its line, a command of the tab's own runs with `--resume`; `Error` says why not. `SessionInfo` has the number, and bit 5 of its flags when it can go on now |
| `WindowFrame { frame }` | Where the window is on the screen, once it has come to rest: one with pinned tabs opens there again |
| `TabToWindow { session, window, index }`, `WindowClose { into }`, `TabsFrom { window }` | Move a tab into another window; close this window, its tabs going to window `into`; the same asked by the window they go to: all tabs of `window` come into this one, unless they have already (FR-TAB-4; protocol 38) |
| `End { all, how }` | End the tabs of this window (close button) or every session (Cmd+Q): `Ask` only when none has work, `Force` all, `KeepBusy` all but those with work (FR-WIN-3), `Unsaved` all, even when pinned ones could not be saved |
| `Input { session, bytes }` | Keyboard input |
| `Paste { session, bytes }` | Paste chunk of up to 64 KiB; the next one — after `PasteTaken` (FR-IN-6) |
| `Resize { session, cols, rows }` | View size |
| `Viewport { session, offset }` | Scrolling: how many rows the view is raised above the bottom (0 — follow output) |
| `FrameReady` | Frame credit |
| `Copy { request, session, span }` | Get the selection text: absolute rows and columns, rectangular or not |
| `ReloadSettings` | The settings file changed: read it again (section 6.7) |
| `WindowFront` | The window came to the front: a new window takes the folder of the tab in front there, and `fermactl new` puts its tab there (FR-TAB-14) |
| `RetryDisk` | After a disk failure the user asks to write history to disk again (NFR-REL-5) |
| `Appearance { dark }` | The system appearance, for `theme = "system"` (section 6.7) |
| `Upgrade { path }` | Hand every session over to the `fermad` at `path`; accepted before `Hello` (section 4.8) |
| `PromptJump { session, up }` | Cmd+↑/↓: the view goes to the previous or next prompt row of any tier; past the last one it follows the output (FR-HIS-8, ADR-0016; protocol 13) |
| `Search { session, id, query }` | Cmd+F: search the whole history of `session` for `query`, in place of the window's last search; an empty query ends it (FR-HIS-6, ADR-0017; protocol 14) |
| `SearchStep { session, id, up }` | The next match older (`up`) or newer than the current one (than the view before any); the view moves to it; `id` is the window's number of the query, which every answer carries |
| `CommandInfo { request, session, row }` | The exit code and duration of the command after the prompt at absolute row `row`, for the tooltip of its mark |
| `New`, `Kill`, `Rename`, `SetStatus`, `Focus`, `Attach`, `Detach`, `ClearHistory`, `List`, `Stats`, `Shutdown` | Other, including `fermactl` commands |

| fermad → client | Purpose |
|---|---|
| `Welcome` | Protocol and `fermad` versions |
| `WindowState { window, active, unclaimed, asked, tabs }` | Tabs of this window: id, title, status, activity and attention marks; for the session line their folder, git branch, the command running and the last one ended (FR-WIN-6, ADR-0018; protocol 15); the agent in the foreground (FR-TAB-18, `agent.rs`; protocol 30); how many windows wait to be opened; `asked`: the last request of the window that is done (`TabsAsked`, protocol 37) |
| `SessionEvent { session, event }` | Title, directory, status, BEL, notification, clipboard, exit, close, focus, notice (history could not go to disk, the disk is full, the oldest history was dropped, a disk failure was answered), the progress of a program (FR-TAB-17: only to the window of its tab, at most once in 100 ms, the last value always comes), what the agent is doing (FR-AG-12: `Doing { text, running_ms }`, the same way), what it tells of itself (FR-AG-13: `Agent { model, effort, context }` to the window of its tab, `Limits { limits, as_of }` of the account to every window, when they change or grow old; `as_of`: when they were told, if that is a while ago, protocol 36) |
| `Screen` | Screen update: whole screen or changed rows, new table entries, cursor, modes, scroll position |
| `Text { request, utf8 }` | Reply to `Copy` |
| `AgentAnswered { session, wait, refused }` | FR-AG-14: the answer went to the agent, or why not: it waits for something else, its prompt may hold a draft, no agent is in front, it takes no text (protocol 33) |
| `PasteTaken { session }` | Paste chunk went to the program (or the session no longer exists) |
| `WindowPlaces { own, others }` | After `WindowAttach`, when a place is known: where this window was and where those nobody shows were, with their numbers (FR-TAB-15; protocol 26) |
| `ConfirmClose { session, what, pinned, lines }` | Closing the tab requires confirmation: something is running in it (`what`), or it is pinned and `lines` lines of history go with it (FR-TAB-15) |
| `ConfirmEnd { all, what, pinned }`, `Ended { all, kept }` | Answers to `End`: where work runs (nothing ended; `pinned` of them are pinned), or done (`kept`: work went on in the background) |
| `ConfirmUnsaved { all, tabs, error }` | Answer to `End`: so many pinned tabs could not be saved and nothing ended; `End` with `Unsaved` goes on (FR-HIS-9) |
| `NoSessions` | The user closed the last session: the window quits the application (FR-WIN-3) |
| `TabsRefused { n }` | FR-TAB-4: the request before `TabsAsked { n }` was not done: the `Error` or the question sent before this says why. What was typed for the tab it would have brought is let go (protocol 38) |
| `QuickGone` | The group of the quick terminal is not this window's any more: another connection asked for it, or the quick terminal is off. The window closes, the tabs go on (protocol 35) |
| `SearchFound { session, id, total, done }` | Matches of the window's search so far (at most every 100 ms), and whether it reached the oldest row |
| `SearchHit { session, id, row, col, len, index, total }` | The match a step went to: row, cells, its number from the newest (0: none that way) |
| `CommandIs { request, exit, millis }` | Reply to `CommandInfo`; a running command has `i32::MIN` and the time so far; `u32::MAX` when unknown (not started, or its prompt left hot history) |
| `Sessions`, `Counters`, `Created`, `Done`, `Error` | Replies to commands |

Rows are transmitted in the `ferma-core` cell format (8 bytes) with styles bound to the session, each with its flag
byte; rows of history carry its command marks (FR-HIS-8) and the wraps (a link or a match over the edge of the window is one). Grapheme clusters
and links go as separate tables in the same message.

### 5.3 Credit-based frames

1. After presenting a frame, the client sends `FrameReady`.
2. When the client has credit and the visible session has changed rows, `fermad` sends one
   `Screen` update with **all** rows changed since the previous frame and clears the marks.
   Output that changes nothing on the screen (a title, a progress, a colour for the text to come) gives no update: no rows,
   and the cursor, the modes and the place in the history as in the last one. The credit stays.
3. While there is no credit, `fermad` only accumulates changed-row marks (a bitset).

This way, under any output stream there are no more frames than the display refresh rate, and memory per client is constant.
While synchronized output (mode 2026) is enabled, frames are not sent; the safeguard is 150 ms.
A program that begins the next frame without a pause after the last keeps the mode on for longer, and from then on some
of its frames may show in parts; one that waits even 1 ms between frames does not meet this.

### 5.4 Tabs

The window state (tab list, order, names, active tab) is stored in `fermad`, as one tab group per window of the app
(FR-WIN-4, ADR-0013). Every window has its own connection; `TabNew`, `TabActivate` and `TabMove` act on the group of
that connection, and `WindowState` carries only its tabs. For background tabs only `SessionEvent` arrives; the client
neither holds nor receives their screens (NFR-IDLE-4, NFR-MEM-6).

- **Groups outlive windows.** A window that disconnects (the app quits) leaves its group; `WindowState.unclaimed` tells
  the first window of the next start how many more to open, and each `WindowAttach { window: 0 }` takes the next such
  group (FR-TAB-9). An empty group without a window is dropped.
- **Moving.** `TabToWindow` takes a tab out of its group (the group shows its next tab) and puts it into another at an
  index, in front. `WindowAttach { adopt }` makes a new group around a tab: "Move Tab to New Window" and a tab let go
  outside every window.
- **Closing and quitting** (FR-WIN-3). The close button sends `End { all: false }`, Cmd+Q and the Dock's Quit
  `End { all: true }` (`applicationShouldTerminate` cancels the quit and waits for the answer; a logout, whose Apple
  event names a `kAEQuitReason`, goes through at once). `fermad` looks for work (`Session::busy_with`: a foreground
  program, other processes of the session except prompt helpers such as `gitstatusd`, a tab's own command) and
  answers `ConfirmEnd` with the list, or ends the sessions and answers `Ended`. A window left without tabs closes for
  good when another one is shown, and hides otherwise. When `close_session` leaves no live session, `fermad` sends
  `NoSessions` to every window and the application quits; `fermad` goes on its own once the sessions are gone and no
  client is left (FR-SES-7). `Shutdown` sets `quit` first and sends no `NoSessions`: the window stays and says
  `fermad` stopped. `WindowClose { into }` ("Merge All Windows", moving tabs) appends the tabs to group `into`.
- **Pinned tabs** (FR-TAB-15, ADR-0021; `daemon/pins.rs`). They are always first in their group: `settle_tabs` after every change
  of the list. A tab is a session with its program, a session without one (`Session::rests`) or an `Asleep` entry; `wake` reads
  it from the disk when it is shown (`activate`, `WindowAttach`, `Attach`), `unload` makes it an entry again when nobody sees it
  and it is saved. The program of a pinned tab ends apart from it: the PTY goes into a session without a tab (`rest`) and is
  ended as any other (FR-SES-4). `End` has two steps: save the pinned tabs, wait for the history thread, end; the pinned tabs of
  a window closed beside a shown one move there. `NoSessions` goes out when neither a live session nor a tab to show is left. At
  the start `load_pins` makes the windows of the last run without clients, and the app takes them as after its own restart.
- **Which window.** `fermactl new` adds the tab to the window used last (the shown window that came to the front last,
  `WindowFront`, or opened a tab), unless it is hidden (Keep in Background): a
  window that hides (`Detach`) hands "used last" to a shown window; a hidden window's group only changes its active
  tab, nothing is shown to it nor marked seen; `Focus` (`fermactl focus`, a notification click)
  is sent only to the window that has the tab, and a tab in a group no window shows moves into a shown window first.
- **The group of the quick terminal** (FR-TAB-19, ADR-0023; `daemon/quick.rs`). One per `fermad`, marked. `WindowAttach` never
  gives it out, `unclaimed` does not count it, `WindowPlaces.quick` says whether it has tabs; `last_window` stays an ordinary
  window, and `fermactl new` lands in it only while it is on the screen and was used last (`quick_last`). The mark is kept in
  `tabs.state` and over a handover. While the quick terminal is on (`Quick`), no `NoSessions` goes out.

## 6. ferma client

### 6.1 Threads

| Thread | Work |
|---|---|
| Main | AppKit event loop (ADR-0011): input, layout, rendering, socket writes |
| Network | Blocking socket reads, applying screen updates to the mirror under a mutex, waking the main thread via the GCD main queue (one wakeup per batch of messages) |

### 6.2 Window model

```
Window
├── TabStrip: [Tab { id, session, title, status, activity, attention }]
├── SessionView (active tab only): rows, styles, cursor, selection
└── Overlays: IME composition string, warning banners, confirmations
```

Switching tabs: the client discards `SessionView`, sends `TabActivate` and receives a full
`Screen` update of the new session (NFR-PERF-9). Presses may come faster than the answer (FR-TAB-4).
`App::send` numbers the requests that may change the tabs or the one in front, whoever sends them. The commands about the tab in
front, from the keyboard, the menu and the command palette, take it from `App::front`: the one the window asked for last, until
`WindowState::asked` has come to that request. While only fermad knows it (a new tab, the one after a tab that closes), the step,
the number and Cmd+J wait in `App::later`, and the others do nothing. The window a tab comes to asks for it itself
(`tab_comes`, for all tabs of a window `TabsFrom`), and a tab that a window not yet there will take is no longer the one in front
(`tab_leaves`): the answer to the other window says nothing here. What one key puts off is done before the next (`before_a_key`):
AppKit hands on the presses that wait before it runs the main queue.

Typing, Cmd+V, Cmd+F, Cmd+A and the jumps between prompts need the screen of the tab too: its modes say how its program takes a
key. Until it is here they wait in the same queue (`app/later.rs`), and while anything waits, every key and every message that
changes the tabs waits behind it. A key waits as the `NSEvent` it came as, and `replay` hands it to AppKit from the run loop,
outside the borrow of the windows: menu, `[keys]`, input method and find bar take it as if it had come then. A covered window
draws nothing and so owes `fermad` a `FrameReady`; when keys wait it pays at once (`want_screen`), or their screen would not come.
For the same reason `fermad` keeps back the screen of a tab as long as the list that names it (a window more than 1 MiB behind).
An answer counts once `on_network` has acted on it (`App::heard`): the network thread puts it down earlier, and the run loop hands
on keys before the main queue. Whether the tab has come, `fermad` says (`TabsRefused`) and the tab in front (`answered`); an `Error`
or a question alone does not, for it may be about something else. If it has not come, keys pressed before that moment go too, by
`NSEvent.timestamp`, or the end of a line would run without its beginning.
The folder of the session line goes by `App::active`, the tab `fermad` has named and the line shows.

**Several windows** (FR-WIN-4, ADR-0013). Every window is a `Window` above with its own `fermad` connection, network
thread, renderer and Metal layer; the main thread keeps them in a list by window number, and AppKit callbacks name
the window they are for. Settings, the theme and the Dock badge (waiting tabs of every window) are shared; a closed
window drops its connection, and its thread ends. Shell → New Window (Cmd+N), Window → Move Tab to New Window,
Window → Merge All Windows. A new window cascades from the one in front; only the first keeps its place across starts. A tab dragged out of the tab bar goes into the topmost window it is let go over, or a new
one unless it is its window's only tab. With the last window hidden, Cmd+N shows it again instead of a new one. A question (`NSAlert`) and a menu run an event loop
of their own while they are open; they open from the run loop (`from_run_loop`), not from a block of the main queue: inside
a block the nested loop runs no other block of it, and no window would draw. Questions come one at a time.

**The quick terminal** (FR-WIN-11, ADR-0023, [design/quick-terminal.md](design/quick-terminal.md)) is the same `App` with a field
`quick`. `platform/app/quick.rs`: showing, hiding, place, size; `quick.rs`: the rules without AppKit; `platform/hotkey.rs`: the
shortcut through Carbon; `platform/key_field.rs`: the field of the settings that takes it. Its window is an `NSPanel` that does not
bring Ferma forward, made at the first call. Showing: the panel becomes key while still transparent (`Phase::Waiting`),
`QuickAttach` asks for the screen, what is typed waits in `Typed`; the screen came: a frame, `wait_scheduled`, and the layer slides
in (`Phase::Shown`); it did not in 100 ms: without it. Hiding: `orderOut`, `Detach`, the mirror dropped. Questions in it are
sheets: `runModal` would stop the shortcut too. Where an ordinary window is needed, `pick(To::Ordinary)` and `ordinary()` choose it.

### 6.3 Rendering (ferma-render)

- `CAMetalLayer` with `maximumDrawableCount = 2` and `framebufferOnly = true`.
- Rest (NFR-MEM-5): 5 s after the last frame the layer's drawable size becomes one pixel, so the pool frees the
  spare drawable while the layer keeps showing the last frame; the next frame takes the size back (making a drawable
  again costs about 1 ms, outside the hot path: only the first frame after a pause). The glyph atlases and the
  instance buffers become volatile until the next frame; if the system took an atlas, its glyphs are rasterized
  again. One check per 5 s while frames go on, none in idle.
- One render pass per frame: backgrounds (runs of cells of the same color), glyphs (instances from the atlas),
  decorations (underline, strikethrough, selection, cursor). Double, curly, dotted and dashed underlines
  (FR-VT-3) are one instance a cell too, drawn by a shader and a pipeline of their own, made with the first of
  them: one more branch in the common shader made every frame 15% dearer on the GPU.
- The instance buffer lives across frames (`MTLStorageModeShared`). The frame is rebuilt entirely: on a
  screen of up to 1000×500 cells this is cheaper than tracking changed rows. Changed-row marks from `Screen`
  are used only by `fermactl attach`.
- Cursor blinking (FR-VT-11, off by default; only while the window is focused and visible, otherwise there is no
  timer) draws no frames (NFR-IDLE-2): while it blinks, the frame is drawn without the cursor and the cursor is a
  Core Animation sublayer of the Metal layer, a picture made by `Renderer::cursor_picture` (a block of the cursor
  colour with the character under it in the background colour, as the frame would draw it; a bar or an underline).
  A blink only hides or shows that layer, without implicit animations. The picture is made again only when the
  character, the shape, the size or the colours change (`draw::cursor_spot`). Composed text of an input method keeps
  the cursor in the frame. A program that asks for a steady cursor (DECSCUSR 2/4/6, `ESC[?12l`, mode bit
  `CURSOR_STEADY`) gets one. Measured (docs/testing.md): a blinking window keeps ~45 MB footprint, as a still one;
  when the frame itself blinked it kept ~140 MB, since Metal frees its graphics memory only about a second after the
  last frame.
- Confirmations are drawn with the same cell grid in the same font (ADR-0003, ADR-0004). The tab bar is in the title
  bar's place, layers of its own with pictures drawn off the main thread in the system font (ADR-0020); messages are
  cards on layers of their own (ADR-0019).
- A frame is drawn only on change. If the window is minimized or covered (`Occluded`), there are no frames
  (NFR-IDLE-3).

### 6.4 Fonts

- CoreText rasterization (`CTFontDrawGlyphs` into a `CGBitmapContext`), bold, italic, bold italic variants. A family
  without a bold face (Monaco) gets bold drawn with a stroke of a sixteenth of the size, as heavy as a real bold of Menlo.
  The pen starts on a whole pixel; coverage becomes alpha to the power 1/1.4, so edges are as sharp as in Terminal and
  iTerm2, which draw with font smoothing (off for apps since macOS 10.14).
- The cell is the advance of M rounded up: rounded down, wide letters ran into each other (Monaco 12 on Retina:
  14.4 px into 14).
- Fallback font lookup for missing characters (`CTFontCreateForString`) with a cache.
- R8 text atlas: initial size 512×512, doubles up to 4096×4096. The BGRA8 color emoji atlas is
  separate. On overflow the atlas is cleared and filled with the glyphs of the visible screen.
- No shaping: one glyph per cell, a grapheme cluster is one glyph (ADR-0003).

### 6.5 Input

- Key presses are encoded in the client (xterm and the kitty protocol according to the current session modes from `Screen`)
  and go out in `Input`.
- Shortcuts of `[keys]` (FR-CFG-5): the view checks them in `performKeyEquivalent:` of the key window, before the
  menu, and again in `keyDown:` (keys without Cmd usually come only there). A shortcut is the modifiers plus the key at that place on a US keyboard
  (`keys::qwerty`), so it works in any layout; `none` takes the key away, `text:` sends bytes to the program.
- IME: the view has its own `NSTextInputClient`; the composition string is drawn over the cursor, the candidate window
  is placed by the cursor rectangle.
- Paste: text is stripped of ESC in mode 2004 (FR-IN-5) and sent in `Paste` chunks of 64 KiB;
  the next chunk goes out after `PasteTaken`, that is, when the previous one is already with the program. Ctrl+C
  discards the remainder; if a paste in mode 2004 is interrupted, `ESC[201~` is sent before Ctrl+C so that
  the program leaves paste mode. A paste goes to the tab where it started.
- Selection is stored in absolute row numbers. The text for Cmd+C is assembled by `fermad` (`Copy`), because the
  selection may extend into history that the client does not have.
- Command marks (FR-HIS-8, ADR-0016): a bar in the left padding beside each prompt row whose command runs or has
  ended, from its flags in the mirror; Cmd+↑/↓ send `PromptJump`. The pointer resting on a mark asks `CommandInfo` once for that row, and the
  answer becomes the view's tooltip; nothing is asked while the pointer is elsewhere.
- Find bar (FR-HIS-6, ADR-0017): drawn in the frame at the right of the top row; while it has the focus, typing, Cmd+V
  and IME go into its query, which goes to `fermad` as `Search`; Enter and Cmd+G send `SearchStep`. The window marks
  the matches on the rows of its mirror itself (`find.rs`, the rules of `ferma_core::find`), only while the bar is open.
- Links (FR-IN-10, FR-IN-11) are looked for only while Cmd is held: on mouse moves and in `flagsChanged:`. The window
  takes the logical line under the pointer from the mirror (rows joined by soft wraps), `links.rs` finds a URL or a
  path with a place in the file in it, and the path is checked on disk from the folders of the program in front and of
  the shell (`proc_pidinfo` by the session's pid) and from the folders above them. The path is walked one name at a
  time (`lstat`, symbolic links followed by hand) and the walk stops at the first folder on a file system that is not
  on this Mac (a mount without `MNT_LOCAL` in `getfsstat`: network shares and the folders autofs mounts on first
  access). A mount point is known by its name before it is looked at, since its own `lstat` already asks the server:
  in a folder that holds one, a name must be one of the folder's entries exactly. So text on the screen, however it
  spells the path, never makes the window wait for a host; relative paths are not looked for from `/` itself. What is
  found is underlined in the frame; the same cell is not checked again until new output comes. A Cmd+click on a link
  does not go to the program, even one that reads the mouse: `open` opens a URL, the default app of a file (at its
  line in a known editor; LaunchServices) or else the `editor` command a file, Finder a folder.

### 6.6 Notifications and Dock

Messages in the window (NFR-REL-5, NFR-REL-7) take the bottom row: what happened, in the system's words where it has
any, and buttons for what to do — "Start fermad" when fermad is gone and did not come back within 10 s, "Try the disk
again" and "Storage…" for history the disk did not take, "Open the file" for a settings file with a problem, and ×.
A message without a button closes with any key; one with a button stays until it is used or closed, and a later
message on another topic waits behind it instead of replacing it (a copy to the clipboard does not push "the disk is
full" away, and is told after it). fermad keeps a disk failure of a session until the user asks to try again (or the settings turn the disk off) and
tells it to every window that attaches, or takes the tab from another window, after its tab list: the failure may
come while no window is open. A failure is told once, not once for every block queued before it, and goes away with its tab. A file whose
default app is Xcode opens through `xed` only when `xcode-select` names an Xcode; with the Command Line Tools it goes
to the `editor` setting. A fermad that answers with another protocol version is named as such — its sessions keep running, Ferma
has to be opened again — not reported as stopped. The row under a message is not drawn.

Notifications are sent by the client via `UNUserNotificationCenter` on `SessionEvent` (FR-AG-5); for this
the application is built as the Ferma.app bundle with an identifier. The Dock badge is `NSApp.dockTile` (FR-AG-6).

An answer from a notification (FR-AG-14) is checked in `fermad`, not in the window: only it sees every key of every
client and what is in front at that moment. A session numbers what its agent waits for: each request anew, a turn that
ended once, with its reminders; any key but the wheel and the page keys ends the number. The status event carries it
(`wait`), the window puts it into the identifier of the notification, and `AnswerAgent` brings it back. It is 0, and the
notification only opens the tab, when no known agent is in front, when the status is not of its telling, and while an
answer could go elsewhere. Numbers start from the clock in milliseconds, so a `fermad` after an update never gives an
earlier one again though the run stays the same.

What stands in front of the user there is kept by `prompt.rs`, with no input or output of its own: the requests not
answered yet, in the order the agent shows them, and whether its prompt may hold a text. The hooks settle both: a
request is over when its agent asks again (a second "Allow …" within a second is of a call begun at once with the first,
and both wait), ends a batch of calls (`Doing` with `Batch`; one within 2 seconds after the request is of the calls
before, as this hook runs in the background: the request stays, its number does not), or is not among the subagents at
work that Stop names (`who` of `SetStatus`); the form of a server is over by its own notice (`Batch` with `A_FORM`); a
text is sent when UserPromptSubmit comes within 5 seconds after an Enter and is not the report of a subagent (`parts` =
`ASIDE`). What a request is and its text come with it and stay with it (`parts`: `ALLOW`, `FORM` or the parts of a
question; up to 32 requests of 512 characters a session); a reminder has no text. The sign of work in the title means
that no request is on the screen: those of others are then "perhaps answered", its own are over. Requests that came
within 200 ms may have come in the other order: which of them a key answered only their agents tell. A key settles a
request only when it can be nothing else; a click, or a key after letters that the dialog may have dropped, leaves it
"perhaps answered": Reply is offered then, Decline is not. But while the sign in the title of Claude Code stands, the
last open one is not marked so: it is on the screen still. A "waiting for input" that comes behind an open request is
not kept: after the answer the tab says "working" until the agent's next word. An agent stopped behind the request of
another has no hook for it: its request is taken for open until the title works or the next Stop names those at work.
The rules are checked against a model of the agent over every state it can reach
(`an_answer_goes_where_it_was_meant_to_in_every_state`, `a_tab_says_what_waits_in_every_state`, all of it at once in
`every_state_long`): a new observation of the agent goes into the model first.

The draft and the requests are handed over; after a `fermad` older than format 6 there is a draft. The window keeps the
text of a reply until `AgentAnswered` and gives it back when it did not go, also when the connection is lost.

Who works on once the agent has answered (FR-AG-15) is kept by `behind.rs`, with no input or output either: up to 64
subagents and workflows, the number and up to 80 characters of the description of each. The whole list comes with the end
of a turn (`agents` of `SetStatus`, a line for each; `?` when it is not told, and those known stay), and a report names
those that have ended (`who` with "working" and `parts` = `ASIDE`). An agent that is free while its subagents work is the
status "working" told by a hook, with the line of them in `Doing`, which their calls (`Doing` with `StartAside`) do not
take. It waits for the same as after its answer, so the number (`wait`) outlives the turns of the reports and is good
during them. What the user is to be told is settled in `fermad`: the field `agents` of the status event is there only for an
answer (how many work on) and for the end of the last one (0), and the window makes its notification of it; while a request
stands in front, it waits. There too the end of a turn in which a message came waits for the title (FR-AG-16): until "✳" or
another sign the status stays "working"; there is no timer, the time of the next title settles it.

What goes on beyond the window in front (`platform::overview`) is counted when tabs, statuses or windows change, never
on a timer. A shown window with hidden windows beside it gets a chip at the right end of its tab bar (FR-TAB-13): a
Core Animation layer of its own, like the blinking cursor, whose picture (a pill: round ends clear in the picture, no
mask) is made only when its text or colours change; the frame only leaves it its place, and its change draws no frame
unless its width moves the tabs. A click opens an `NSMenu` of those sessions after the mouse event, outside the app's
borrow (its tracking loop). The Dock menu (`applicationDockMenu:`) and the optional menu bar item (`NSStatusItem`,
`menu_bar_icon`) list sessions working or waiting in every window (FR-AG-9); their menus are built when they open.
A hidden window keeps hearing its tabs: after a reconnect it binds its group again with `WindowBind`, and a window
that hides (`Detach`) stops being the one new sessions of `fermactl new` go to. A window without fermad is not
counted; when one window connects again the others that gave up connect too, and a hidden one whose group the new
fermad does not have (sessions lost) gets an empty tab list for `WindowBind` and closes.

A window draws a frame on a message of fermad only when something it shows changed: its screen, a link under the
pointer. Its tab bar is layers of its own (ADR-0020): a change of tabs puts them right with no frame (a hash of what
it shows, nothing done when it is the same). A status or a notification of a
session in another window draws nothing: with a session of a hidden window going between working and idle every
second, a shown window drew 11–13 frames in 10 s and now draws none.

### 6.7 Settings and About

The settings file is the only source of truth (FR-CFG-1, ADR-0012); `ferma` and `fermad` each read it.

- **Settings window** (FR-CFG-6): Ferma → Settings… (Cmd+,), AppKit controls in six panes: Appearance (theme,
  font, size, cursor blinking), Colors (text, background, cursor, selection, 16 palette colors, back to the theme's),
  Keyboard (Option as Meta), Shell (command of new tabs, folder of new tabs and windows, editor for paths, closing timeout, idle threshold), History (all budgets and
  disk), Notifications (the bell sound, updates, the menu bar item). The window is created when opened and released when closed.
- **Writing.** A changed control: the window reads all controls, checks numbers with the same rules as the
  file (`ferma_config::with_value`; a value out of range beeps and goes back; a comma before exactly three digits,
  "10,240", is not taken), and `ferma_config::save` rewrites only the keys that differ from what the window showed, so an
  edit made meanwhile in an editor stays: in place, keeping a comment on the same line; a missing key goes to the end of
  its section, or next to dotted keys of that section at the top. The file is replaced whole (a temporary file and
  `rename`; the temporary file is created with the target's permissions, never over an existing file); a symlink,
  even one whose target is not there yet, is written where it points. Smaller limits for all tabs are confirmed first
  in a sheet on the settings window (not a modal loop): they delete history of open tabs at once.
- **Applying** (FR-CFG-3). After a save, and when Ferma comes to the front with a changed file (modification time and
  length), the window reads the file again: theme, colors, font and size, blinking, Option as Meta and notifications
  apply at once, and `ReloadSettings` goes to `fermad`; the window also sends it once at start, since `fermad` may have
  outlived an edit made while Ferma was closed. `fermad` reads the file too: colors for programs (OSC 10/11/12)
  of running sessions too, the closing timeout and the idle threshold at once, the budgets for all sessions at once;
  the command, the folder of new tabs and windows, hot rows, the budgets of one session and the disk choice apply to
  sessions started afterwards. A key
  with a wrong value keeps the value in force (`ferma_config::load_over`) and the window shows a warning; while the file
  has any warning, limits for all tabs do not get smaller.
  `--idle-after` and `--kill-grace` on the command line win over the file.
- **Themes** (FR-CFG-2): the gallery and the reading of `.itermcolors` files and Alacritty themes from the `themes`
  folder next to the settings file are `ferma_config::themes`, shared by the window and `fermad`;
  `Config::theme_colors` puts `[colors]` over the theme. The window derives the tab bar colours from the theme's
  background. "Import Theme…" is an `NSOpenPanel` sheet over the settings window: a file that reads as a theme is
  copied into the folder and becomes the theme in force. When Ferma comes to the front the window compares the folder
with what it last read, as it does the settings file: a theme file added, edited or removed applies.
- **Theme after the system** (FR-CFG-4): `theme = "system"` is resolved to `dark_theme` or `light_theme` by the window from
  `NSApp.effectiveAppearance`, again on `viewDidChangeEffectiveAppearance`. `fermad` cannot see the appearance: the
  window sends `Appearance { dark }` at start and on every change, and `fermad` recomputes the colours it reports to
  programs (OSC 10/11/12), running sessions included. Until a window tells it, `fermad` takes dark.
- **About Ferma** (FR-WIN-5): the standard `orderFrontStandardAboutPanelWithOptions:` panel. The version comes from
  `Cargo.toml`, the commit in parentheses from `FermaCommit` in `Info.plist`, which `scripts/bundle.sh` writes (with `+`
  for changes not committed); `CFBundleVersion` is the number of commits, as Apple wants a number. The credits carry
  the site from `repository` in `Cargo.toml` as a link and the license.

### 6.8 Command palette (FR-WIN-7)

- **Model** (`palette.rs`, plain functions): the commands are the `[keys]` actions with the names of their menu items,
  a few commands of their own (New Claude Code Tab Here, Install Agent Hooks…, Rename Tab, Mute Tab or Unmute Tab, New Tab in Folder…, Restart Tab Command, Close Other Tabs, Keep Tab in Background, Save History to File…, Check for Updates…, the folder in Finder, its
  path, the folder in the editor, the panes of Settings) and the tabs of every window. An action's shortcut is the one `[keys]` binds to it, else
  the menu's unless `[keys]` gives that one away. An empty field shows the commands without a shortcut, the settings in
  one row and the tabs (those waiting first), the ones run last on top; a query keeps the commands whose name, detail
  or aliases hold every word, the whole query in the name first. 203 commands: 0.1 ms a query (release).
- **Ferma from Finder** (FR-WIN-8): Info.plist declares two services (`NSServices`: `newTabHere`, `newWindowHere`,
  any Finder item) and folders as a document type of rank Alternate (a drop on the Dock icon, Open With; Finder stays
  the folders' app). `view::Services`, the app's services provider, and the delegate's `application:openURLs:` call
  `app::from_finder`: the URL says whether the item is a folder (Finder's end in "/"; one without is looked at), a
  package (`NSURLIsPackageKey`, only for a name with an extension) counts as a file; the looks run on a thread (a
  network disk). Then the path of New Tab in Folder… opens a tab in the window in front on the screen
  (`orderedWindows`) or a new window, and Ferma comes forward. No process of its own.
- **New Tab in Folder…** (FR-WIN-7): a second step in the same panel (`Mode::Folders`; the commands wait in a stash
  for ⌫). It opens at once with home and Choose in Finder…; the folders of every window's tabs (gathered by
  `later_global`) and the recent ones are looked at on a thread (`ferma-folders`: only folders local all the way, by
  `ferma_pty::resolve` with `not_local` taken once; a path a program named never has a network disk looked at) and
  come back by `folders_found`, dropped when a newer opening or another list came meanwhile. The recent ones come
  from `tabs_changed` of every window (`remember_folder`: a folder already known moves nothing, at most 16 and 4 KB,
  in memory). Enter sends `TabNewWith { cwd }`, Cmd+Enter the same with `claude`, Option+Enter opens a window whose
  App carries the folder into `WindowAttachIn`. Choose in Finder… is an `NSOpenPanel` sheet: no modal loop inside the
  app's borrow.
- **The list of tabs** (FR-TAB-12, FR-SES-8; `Mode::Tabs`, Cmd+P): the same panel with a row of two lines a tab
  (`TabItem`: what the window's copy of the tab knows, `tabbar::going_on` for what goes on in it; `TabRow` in the
  picture) and the CPU and memory of its process tree. `ferma_pty::tree_usage` walks the process list
  once for all sessions (`proc_listallpids`, the parent of each, `proc_pid_rusage` of the tree: own and reaped
  children's CPU time, phys footprint; 2.0 ms a walk of 987 processes, release, measured 2026-12-14) on a short-lived thread; the answer comes back
  to the main thread, which only fills the rows. A chain of samples every 2 s, named by a generation, runs only while
  the list is open and the window seen; leaving the list, hiding or covering the window ends it, seeing it
  again starts a new one. The second sample comes after 0.5 s: CPU is the difference of two samples over the time
  between them. A sample brings the rows anew, of every window's tabs; opening waits for none (request to picture with
  20 tabs: 8.9 ms, 9.3 ms before the rows had this; release, median of 12, 2026-12-22).
- **Picture** (`ferma_render::palette`): drawn whole with Core Graphics and Core Text, as the notices, on a serial
  dispatch queue of its own, into an IOSurface: Core Animation shows a surface as it is, while a CGImage on a layer is
  copied, and malloc kept those copies after the palette closed (11.7 MB). The layer casts the shadow from its path.
  A picture asked for before the newest one is skipped there. Measured (release, 10 opens with typing, then idle): the
  window 37–38 MB against 31 MB never opened, of which ~1 MB live objects (Core Text, the recent list); open to picture
  on screen 8–11 ms. The main thread only takes
  the key, filters (microseconds) and, when the picture comes, puts it on the palette's layer in a transaction without
  actions. Typing draws no frame of the terminal (AppKit scenario `the_palette_finds_and_runs_without_a_terminal_frame`);
  the caret does not blink. The layer is made when the palette opens and goes when it closes; a closed palette holds
  nothing and wakes nothing.
- **Input**: while it is open, `key_down` gives the keys to the palette; letters go through the input method
  (`insert_text`, composing shown underlined); Cmd shortcuts other than its own close it and go on. The pointer: a
  press on a row runs it, outside closes it, the wheel steps through the rows. VoiceOver is told the chosen row by an
  announcement. Losing the focus closes it.

### 6.9 Updates (FR-UPD-1, FR-UPD-2, ADR-0015)

The window has no network code: `ferma-update` next to it does the work and writes one line of JSON per report to
stdout (`ferma_update::Report`: `newer`, `current`, `unsigned`, `progress`, `ready`, `error`). `platform::update`
starts it through `taskpolicy -b` on a thread of its own and hands each report to the main thread.

- **When.** 10 s after the start, and on `applicationDidBecomeActive` when the last check is an hour old; no timer.
  `update.rs` keeps `updates.check` of the settings in force itself: windows busy at that moment would not say, and the check
  or its answer would be lost.
  `updates.check = false` or no `ferma-update` in the bundle: nothing. An error of the check says nothing.
- **Asked for** (FR-UPD-2, `check_now`). Ferma → Check for Updates…: the same `check` at the normal priority, also
  with `updates.check = false`; a check that runs already answers for it. Its outcome is always told on the topic
  `Update`: the offer (a skipped version too), "is the latest version" (goes by itself, not told in a window opened
  later), or why it failed. During an install it shows the install's step again. The answer goes in front
  (`Banners::answer`), and a window hidden, in the Dock or behind Settings comes in front for it (`show_some_window`).
  An offer asked for (`by_hand`) outlives Ferma's own checks and `updates.check = false` until × or Skip This Version,
  or until a check finds the release taken back.
- **Offer.** A newer version that is not the skipped one: the message of topic `Update` in every window with Update
  and Skip This Version; no notification of macOS. The skipped version and the time of the last check are in
  `~/Library/Application Support/Ferma/update-state`.
- **Update.** `install` downloads and checks (sum, team of the signature, Gatekeeper, bundle id, version) and puts the
  app next to the old one as `.Ferma-X.Y.Z.app` (one left by an install that never came to the swap goes); its steps
  show in the message, at the normal priority: the user asked for it. A check meanwhile leaves it alone. On `ready`
  the window starts `swap --staged … --wait-pid <its pid>` with a pipe for stdin whose end it keeps, and quits as
  after a crash: no `End`, the sessions stay in `fermad`. `swap` waits for the end of that pipe (the system closes
  it with the process), renames the apps, moves the old one to the Trash and starts the new one, which takes the
  sessions over (4.8). An error of `install` leaves the old app and shows the message with Release Page; one of
  `swap` writes `update-failed` next to `update-state`, which the next start shows.
- **Outcome.** Every run of `ferma-update` ends on an outcome: one that ends without it (killed after a step) is
  an error, so the window never waits for good. × during an install keeps its next steps quiet; its outcome shows.
- **Windows.** What the message says is kept: a window opened later shows it too; × closes it in every window. A
  check that finds nothing newer and `updates.check = false` written in the file (read when Ferma comes to the front,
  before the hourly check; Settings has no box for it) take down an offer nobody asked for; the message of an install (its steps, its
  error) stays until it is closed, whatever a check finds meanwhile.
- **What's New** (FR-UPD-3, `whats_new`). Opens the window for text (6.10) with "Loading…" and runs `ferma-update notes --from
  <this one> --to <the one offered> --lang ru|en`: the CHANGELOG at the tag of the new version, cut out and without the numbers
  of requirements, comes as the report `notes`. An error gives Try Again in the same window; a file without these versions, a
  link to the release page. Update in the window is the same `install`. The loads are numbered: a late answer of an earlier one leaves the window alone. The offer gone (Skip, a release taken
  back, the check turned off) or an install begun, the window closes. In a narrow window of Ferma, where three buttons do not
  fit, What's New gives its room to Skip This Version. Nothing is downloaded before the button is pressed.
- **Tests.** `FERMA_UPDATER` names another program, `FERMA_UPDATE_API` another release address, `FERMA_UPDATE_NOTES` the CHANGELOG,
  `FERMA_UPDATE_NO_LAUNCH` leaves the new app not started; `FERMA_UPDATE_TEAM` (the expected team, `adhoc` for an ad
  hoc signature; skips Gatekeeper) works in a debug build only. Downloads go over https, or http to this machine.

### 6.10 The window for text (FR-WIN-10, design/whats-new.md)

`ferma-text` is a program of its own: a long text takes neither memory nor frames of the window of `ferma`, and closed, it leaves
nothing behind. It knows nothing of versions or the network. The contract is lines (`ferma_text::Say` on stdin, `Told` from
stdout), the text by its length. A line over 4 KB and an unknown one are passed over, of a text over 1 MB the beginning is shown,
links are `https` only.

On the side of `ferma` it is `platform::text_window`: `open(purpose, …)`, `say`, `close`. One purpose, one window. The pipes
are written and read on threads of their own: a text is larger than a pipe takes at once. The colours are of Ferma's theme
(`theme::text_window`): every new window gets them, and those open when the theme changes; small text and links read on the
ground of any theme (4.5:1). Closing the window is a closed stdin, which happens by itself when `ferma` is gone. In the bundle
the program is in `Contents/Helpers`: beside `ferma`, macOS would take it for a second Ferma with the same identifier. The
window comes to the front by itself, and closed, gives the focus back to Ferma. To bring an open one forward (`front`), Ferma
gives way to it first (`yieldActivationToApplication`): macOS 14 and later may refuse otherwise. Lines about the bottom are
gathered for 50 ms and laid out together; buttons are not made anew unless they changed, and take no press for 500 ms in a new
place. `FERMA_TEXT` names another program; `FERMA_TEXT_SNAPSHOT=x.png` writes a picture of the window in a debug build.

## 7. Output pipeline

```
PTY ─► 64 KiB buffer ─► scanner ─┬─► fast path: printable ASCII in a batch into cells
                                 └─► vte::Parser ─► Perform ─► screen operations
                                                     └─► terminal replies ─► PTY write queue
screen ─► changed-row marks ─► frame on credit
evicted rows ─► warm tier ─► cold tier
```

**Parsing the main state.** `vte` 0.15 searches for ESC via SIMD (`memchr`) and validates UTF-8 in a batch, and
then calls `print` for each character. Measured, that path gave 260 MB/s against the 1 GB/s of NFR-PERF-1 (85% of
the time in `print`), so `Terminal` has its own fast path. While the parser is known to be in its ground state,
printable ASCII goes into the cells a row segment at a time (`State::print_ascii`: the pen and link once, one store
per cell; insert mode, autowrap off, the DEC charset and a pending ZWJ fall back to `print` per character), and C0
controls are executed directly, as the parser would. Other text without ESC and controls is checked as UTF-8 once and printed a character at a time,
without the parser decoding it again; a C1 control written in UTF-8 (U+0080..U+009F) is executed by the parser, so
a run with one goes to it. ESC, invalid UTF-8 and anything uncertain go to `vte`:
`advance_until_terminated` runs it until a sequence ends with the parser back in ground —
`csi_dispatch`, `esc_dispatch` and a BEL-terminated `osc_dispatch` always leave it there. A string ended by
`ESC \` (OSC, DCS) ends in `esc_dispatch` and counts too. CAN and SUB are not marked, and the text after them
stays on the parser path until the next marked ending: an error
there costs speed, not correctness. Result: 2.1 GB/s on lines of base64 and 1.7 GB/s on log lines, fed as `cat`
delivers them (CR LF); with history, 850 and 520 MB/s (testing.md, 2.1). The differential test `fast_path_matches_the_parser`
(tests/fuzz.rs) feeds random input in random chunks with resizes to a terminal with the fast path and to one
without it and compares everything observable after every chunk.

**Reading the PTY: one thread, no reader of its own** (2026-12-08). Under a flood the macOS kernel hands a PTY over
1017 bytes at a time whatever the line speed in termios (tried 9600–230400 baud), one read per wake-up: `cat` of
1 GB is about a million round trips of `cat` writing and `fermad` reading. A thread per session with blocking reads,
handing buffers to the loop, was tried in `fermad`: `cat` of 1 GB in the window went from 4.5 to 6.1 s and its CPU
time from 4.8 to 8.4 s — handing every kilobyte to another thread costs more than the system calls it saves. A
standalone setup outside the window showed the opposite (+25%), so such changes are measured in the window
(testing.md, 2.1). The thread's QoS class made no difference.

How Ghostty 1.4 reads (`sample` during `cat` of 1 GB, 2026-12-08): a thread `io-gather` only reads — 73% of its
time in `read`, 26% in `poll`, so several reads per `poll` — and wakes the parsing thread `io-reader` through a
futex (`__ulock_wake`, about 1% of the samples); the parser is busy 40% of the time and waits the other 60%. Neither
thread is an event loop: handing data over costs one futex wake, and only while the parser waits. The prototype
above woke `fermad`'s whole loop (kevent, then frames, clients, upkeep) for every kilobyte; that, not the thread, is
what a next try seemed to have to avoid. It was tried (testing.md, 2.1): batches of 32 KiB or 0.5 ms through kevent
gave 6.3 s, blocking reads into a shared buffer taken on a wake-up or a 0.5 ms timer 5.8–6.0 s, against 4.3–4.7 s
for the loop as it is. A reader that only reads sleeps between kilobytes and waits for `cat` to be woken; the loop that
parses between reads gives `cat` that time to refill the queue. The loop stays as it is. Priority is not it either: lifted to Ghostty's 47, `fermad` reads no faster. What still
sets Ghostty apart was not found.

**UTF-8 split at a read boundary.** `vte` 0.15 loses bytes when it completes a character split between
calls and more characters follow it in the same chunk (`advance_partial_utf8` returns
`valid_bytes - old_bytes`). Therefore `Terminal::advance` itself holds back an incomplete sequence
at the end of a chunk (up to 3 bytes) and hands it to the parser whole together with the start of the next chunk. Verification —
tests `utf8_split_across_reads_keeps_every_character` and `chunked_feeding_matches_whole`.

## 8. Storage

| What | Where |
|---|---|
| Socket and lock | `<DARWIN_USER_TEMP_DIR>/ferma/` (directory 0700); the path is obtained via `confstr`, not from `TMPDIR` |
| History | `~/Library/Caches/Ferma/history/<socket path hash>/<fermad pid>-<session>/`: temporary data, not included in Time Machine; deletion of files from outside is survived (NFR-REL-6) |
| Pinned tabs | `~/Library/Application Support/Ferma/pinned/<socket path hash>/` (0700, out of Time Machine): `tabs.state` with the windows, order, names, folders, commands; a folder a tab with `screen.state` (screen, hot history, the block being filled), `seg*.fz` and `seg*.ix` (memory-model.md, 6.4). Files of a newer Ferma are left alone |
| Settings | `~/.config/ferma/config.toml` (`$FERMA_CONFIG` overrides); the settings window writes it (section 6.7) |
| Logs | `~/Library/Logs/Ferma/fermad.log`; at startup a file larger than 1 MB is renamed to `fermad.log.1` |

## 9. Logs and counters

- The `fermad` log — timestamped lines in stderr, which after detaching from the terminal is redirected to a
  file (section 8). Only rare events are written: session start and exit, panics, client disconnects.
  There is no logging on the hot path.
- Counters (bytes per tier, throughput, frames, wakeups, input latencies) — plain
  fields on the I/O thread, read via `fermactl stats` (FR-CLI-5).

## 10. Platform layer

| Trait | macOS | Linux (later) |
|---|---|---|
| `Pty` | `posix_openpt` | same |
| `ProcessInfo` | `proc_pidinfo`, `proc_pid_rusage` | `/proc` |
| `MemoryPressure` | dispatch source | PSI (`/proc/pressure/memory`) |
| `Renderer` | Metal | Vulkan or OpenGL |
| `Notifier` | `UNUserNotificationCenter` | D-Bus |
