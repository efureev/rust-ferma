# Ferma — tests and measurements

[Русский](testing.ru.md) · **English**

Every non-functional requirement (docs/tz.md, section 6) is verified in the way described here.
A claim of "faster" or "less memory" without a before-and-after measurement is not accepted.

## 1. Test layers

| Layer | What it checks | Tool |
|---|---|---|
| Unit | Grid operations, styles, row encoding, protocol | `cargo test` |
| Screen snapshots | Bytes in → text snapshot of the screen, styles, links, wide characters and cursor | `tests/recordings.rs` |
| Recordings of real output | Raw bytes from Claude Code, vim, top, less, git, ls, cargo, tsc, pytest → snapshot; links found in them (`crates/ferma-app/tests/links.rs`) | `scripts/record.py`, files in `crates/ferma-core/tests/fixtures/` |
| Differential | The fast path and plain `vte` leave everything observable the same on random data in random chunks | `tests/fuzz.rs`, `fast_path_matches_the_parser` |
| Fuzzing | The core does not panic on any input, the screen stays consistent | `tests/fuzz.rs` (stable Rust) |
| Compatibility | xterm sequences | esctest (automated), vttest (manual, with snapshots) |
| Speed measurements | Core, frame encoding, history | `criterion` |
| Memory | Zero allocations, budgets, leaks | `dhat`, `footprint`, Instruments |
| Acceptance | AT-1…AT-10 | the `verify` skill (`.claude/skills/verify/`), `screencapture` snapshots from stage 3 |

Recordings of real output are the main safeguard of our own core's compatibility: every display bug found
is first turned into a recording and a snapshot, then fixed.

## 1.1 Recordings and snapshots

- `scripts/record.py` runs a program in a 100×30 pseudo-terminal (`TERM=xterm-256color`), presses
  the given keys with pauses and saves everything the program printed to `<name>.bytes`. It answers DA1 and
  DA2 queries the same way the core does; other queries go unanswered.
- `tests/recordings.rs` feeds each recording to the core whole and in chunks of 1, 3, 64 and 4096 bytes. The screen
  must match in all cases and match the snapshot `<name>.snap`.
- A snapshot is the expected behavior. A new or changed snapshot is written by a command with `FERMA_BLESS=1` and
  read line by line before the commit: text, cursor position, modes, colors, character width. It is checked
  against the recording's bytes themselves (`cat -v`) and against how the program looks in an ordinary terminal. A change to an
  existing snapshot is a separate commit with an explanation of what changed and why.
- Recordings contain no personal data: email addresses, tokens, contents of other people's files.
- There is no independent reference (tmux, xterm) on the machine yet; comparing against it is the next step if one
  is installed.

## 1.2 Fuzzing

`cargo fuzz` requires nightly, so the fuzzer is written in stable Rust (`tests/fuzz.rs`, no
dependencies). Inputs are recordings from `tests/fixtures/` with mutations (replace, insert, delete, repeat,
splicing in pieces of other recordings and of a dictionary of control sequences) and a random mix from the dictionary.
Each input is fed in chunks of random length into a terminal of random size with random
resizes. After each step it checks:

- the cursor is on the screen;
- every screen and history row has exactly `cols` cells;
- style, cluster and link indices in cells exist in the tables;
- a wide character has a tail, a tail has a wide character;
- core memory does not exceed the row rings and table budgets.

A short run (3000 cases, fixed seed) is part of `cargo test`. A long one prints the seed and on
failure saves the input to a temporary directory; the minimizer reduces it to a few bytes. A found
case is pinned by an ordinary test in `tests/screen.rs`. NFR-REL-3 (24 hours) is a long run with
`FERMA_FUZZ_SECS=86400`.

## 1.3 fermad

`crates/ferma-daemon/tests/daemon.rs` runs a real `fermad` on a temporary socket (`--foreground`,
`--stay`) and real shells in a PTY: output and input via the screen mirror, termination escalation, exit
codes, statuses, frame credits, the old protocol version message, tabs after reconnection,
confirmation of closing a busy tab. Each test has its own socket directory: named with a counter, not with
the time — two daemons on one socket shut each other down. `FERMA_TEST_LOG=1` shows the daemon log.

Acceptance runs (`#[ignore]`): AT-8 — 1000 "create and terminate" cycles: descriptors, child
processes and footprint before and after; AT-7 — 10 shells with no output: number of `fermad` wakeups during the run.

`crates/fermactl/tests/cli.rs` runs the `fermactl` binary itself against a `fermad` that its first command
starts, as for the user: commands without a daemon, the life of a session from `new` to `kill`, and `attach` in
a PTY, left with Ctrl+].

## 1.4 Window

- Key encoding, paste, theme, tab bar layout and selection are unit tests
  of `ferma-app` (without AppKit). So are the decisions of the window in `state.rs`: messages of `fermad`
  applied to the tabs, tab switching, notifications, the window that takes the tabs of a closing one.
- AppKit tests (`crates/ferma-app/tests/appkit.rs`) run the real window app against a temporary `fermad` and
  drive it through the calls the menu, the keyboard, the mouse and the settings window use: tabs, the close
  confirmation, windows, `[keys]`, settings, theme, cursor blinking, typing, selection and copy, paste, the tab bar,
  font size, closing and quitting (Cmd+W, `exit`, the close button and Cmd+Q with and without work, Keep in Background), Cmd+J, the wheel. Each scenario runs in a process of its own with its own
  `fermad` and settings file. Windows open on the screen of the Mac, so these tests run by hand and not in CI:
  `cargo test -p ferma-app --features appkit-tests --test appkit [name]`. Text reaches the window the way the input
  system hands it over (`insertText`): the input system reads made-up key presses of letters by the keyboard layout
  chosen on the Mac (with a Russian layout the key of "d" types something else). Special keys and shortcuts go
  through the key press path. A scenario has its own `HOME` (shell history, the `fermad` log), the runner builds
  `fermad` anew, puts the whole pasteboard back after each scenario, and ends what a run stopped with Ctrl+C left.
  Before the first step the runner brings the app to the front (a plain `activate()` waits for the app in front to yield
  on macOS 14 and later) and waits for its window to be seen: a window behind another one, or in Stage Manager's strip,
  draws nothing (NFR-IDLE-3). The keyboard goes to the windows of the run, so nothing is typed on the Mac meanwhile. Should
  another app come to the front midway, the window is not key: presses and clicks still go where AppKit takes them in a
  key window, past the window's own check for being key. Typing letters through `keyDown` and input methods stay manual
  checks.
- The renderer draws frames into memory, and `crates/ferma-render/tests/render.rs` checks their pixels: filled
  cells, a glyph in its cell, box lines that join, the cursor picture, a full glyph atlas. Places, not whole
  reference images: font smoothing differs a little between Macs.
- The whole frame is rendered into memory and saved as PNG: `cargo run -p ferma-app --example frame --
  <recording> <file.png>` (recording → core → protocol → mirror → frame). The snapshot is opened and
  inspected.
- Live window: `FERMA_DEBUG_SNAPSHOT=<file.png>` saves every displayed frame (and renders even
  an occluded window); `FERMA_DEBUG=1` prints the window number for `screencapture -l` if the terminal has
  screen recording permission. Input into a session — `fermactl send`.
- Bundle: `scripts/bundle.sh` builds `target/Ferma.app` (needed for notifications).
- Release for others: `SIGN_ID="Developer ID Application: …" NOTARY_PROFILE=<profile> scripts/bundle.sh` (a tree without
  changes; `ALLOW_DIRTY=1` for a trial of the update) signs with
  Apple's timestamp, has Apple notarize the app, staples the ticket and writes `target/Ferma-<version>.zip`; the home
  folder in the binaries becomes `~`. The profile is saved once by `xcrun notarytool store-credentials <profile>
  --apple-id <Apple ID> --team-id <team>` with an app-specific password from appleid.apple.com, in a terminal of its
  own (it asks for the password). Check: `spctl --assess --type execute -vv target/Ferma.app` says "Notarized
  Developer ID", and a copy unpacked from the zip with the quarantine attribute passes too.

## 1.5 Coverage

CI measures line coverage of `cargo test --workspace` with `cargo llvm-cov`, puts the table into the summary of
the run and keeps `lcov.info` as an artifact. Coverage is a map of untested code, not a goal. The AppKit layer of
the window (`crates/ferma-app/src/platform/`) is covered by the AppKit tests, which run by hand; with them the
whole project is measured by `cargo llvm-cov --workspace --features ferma-app/appkit-tests`.

## 2. How to measure

| Requirements | Method |
|---|---|
| NFR-MEM-1, -4, -5, -8 | `footprint -p <pid>` (phys_footprint field); peak — measurement once per second by a script during the scenario |
| NFR-MEM-2, -3, -6 | `fermactl stats` counters + a test in `ferma-history` |
| NFR-MEM-7 | Test with `dhat`: warm-up, then 32 MiB of output, number of allocations = 0 |
| NFR-MEM-9 | `memory_pressure -S -l warn` during the scenario, footprint before and after |
| NFR-PERF-1 | `criterion`: parsing ASCII text, text with colors, Claude Code output from a recording |
| NFR-PERF-2 | vtebench against Alacritty and Ghostty on the same machine |
| NFR-PERF-3, -9 | Timestamps in the client: key event → `present`; result in `fermactl stats` (p50, p99) |
| NFR-PERF-4 | [keylat](https://github.com/efureev/rust-keylat) against Alacritty: `cat` in the window, cursor blinking off, `keylat selftest` passed on the same Mac first |
| NFR-PERF-5, -6 | Scenario: a stream in one tab, automated input in another, timestamps |
| NFR-PERF-7 | Instruments → Metal System Trace |
| NFR-PERF-8 | `scripts/bench-terminals/startup.py`: from the start of the process to its window on the screen (by the window list) and, for Ferma, the `FERMA_DEBUG_TIMING` marks — the first frame, a new tab, the settings window, a new window; the terminals in turns, an empty AppKit window as the floor |
| NFR-PERF-11 | `hyperfine` |
| NFR-PERF-17, NFR-IDLE-6, NFR-MEM-11 | `scripts/bench-terminals/quick.py`: the marks of `FERMA_DEBUG_TIMING` from the shortcut to the keyboard, to the window with a fresh screen and to the window gone; frames and messages to the window while the quick terminal is hidden and five tabs in it print, wakeups without output; footprint at rest: off, on and never called, hidden, a second ordinary window |
| NFR-IDLE-1, -2 | `top -l 2 -s 60 -stats pid,command,cpu,idlew` for the `ferma` and `fermad` processes |
| NFR-IDLE-3, -4 | Frame and message counters in `fermactl stats` |
| Working agents (roadmap, section 2; NFR-IDLE-4) | `scripts/bench-agents/bench.py`: tabs of one window run a stand-in that replays a turn of a real Claude Code (`record.py`, made impersonal by `clean.py`) with its output, its hooks and its status line, started as Claude Code starts them; `proc_pid_rusage` of the window, `fermad` and the hooks' processes over a minute; the cases in turns |
| NFR-REL-4 | `lsof -p` (number of descriptors), `pgrep` (processes), footprint before and after 1000 cycles |

## 2.1 Measurements (2026-12-05, release, Apple Silicon)

| What | Result | Requirement |
|---|---|---|
| `fermad` with one session | footprint 2.3 MB | NFR-MEM-1 ≤ 8 MB — met |
| `fermad`, 10 shells with no output, 600 s | 0 wakeups | NFR-IDLE-1 — met |
| 1000 new/kill cycles | descriptors 13 → 13, processes 0 → 0 | NFR-REL-4 — met |
| Window 1920×1240 px, one tab | footprint 48 MB: 19 MB framebuffers (2 × BGRA), 12 MB heap (mostly AppKit), the rest small items; startup peak 148 MB — Metal graphics memory, freed after ~1 s | NFR-MEM-5 ≤ 40 MB — **not met**, analysis at stage 6; met since 2026-12-07 (below) |
| 390 MB stream (base64 of random bytes) without a window | ~95 MB/s (generator limit), `fermad` 17 MB footprint, warm tier 8 MB, cold 287 MB on disk | NFR-MEM-4, AT-3 (lightweight) |
| Bundle size | ferma 0.8 MB, fermad 0.76 MB, fermactl 0.65 MB | — |
| Window in focus, cursor blinking (2026-12-06; `FERMA_DEBUG_ACTIONS=key`, 30 s and three 12 s runs) | CPU 0.03 s per 30 s (~0.1%); footprint ~140 MB against ~50 MB without blinking: 89 MB of Metal graphics memory stays dirty instead of reclaimable | NFR-IDLE-2 ("cursor only") — **not met**; fixed below |
| The same after the cursor became a Core Animation layer (2026-12-06, same method) | CPU 0.01 s per 30 s, as without blinking; footprint 45 MB with and without blinking | NFR-IDLE-2 — met |
| Input latency (2026-12-06; [keylat](https://github.com/efureev/rust-keylat) 6c6fa36, self-test passed: a 50 ms bait delay measured as 48.6 ms; release build on its own socket, `cat`, cursor not blinking, window 960×652 pt on the external 6016×3384 display, refresh rate not determined; 200 presses) | min 5.3, p50 11.9, mean 13.1, p90 19.9, p99 23.9, max 24.1 ms; 0 lost. keylat's own bait window (plain AppKit drawing) on the same Mac: mean 12.6, p50 12.2, p99 21.9 ms | NFR-PERF-4 — not decided: Alacritty not measured yet; compared below |
| Input latency against Alacritty and iTerm2 (2026-12-06; keylat 0.1.1; built-in display, ProMotion; the three windows 960×652 pt at the same place, `cat`, cursor not blinking; 3 runs × 200 presses each, in rotating order) | p50 / mean / p90 / p99, ms: Ferma 9.7 / 10.3 / 14.5 / 22.1; Alacritty 0.17.0 11.1 / 11.5 / 16.3 / 22.1; iTerm2 3.7.9 11.8 / 11.9 / 16.5 / 23.9. Means per run: Ferma 10.2, 10.3, 10.3; Alacritty 11.0, 11.2, 12.1; iTerm2 12.1, 11.5, 12.2. No press lost | NFR-PERF-4 — met: Ferma's worst run is better than Alacritty's best |
| Throughput without a window (2026-12-06; `throughput` example, 120×40, the file fed in 64 KiB chunks as `cat` delivers it through the PTY, LF as CR LF; base64 of random bytes in 120-character lines, 1 GB, and log lines of about 85 characters, 775 MB; before = 188b43f) | Core alone: 267 → 2100 MB/s (base64), 250 → 1700 MB/s (log). Core with history: 179 → 850 MB/s, 150 → 520 MB/s. Peak footprint of the process with history: 23 and 29 → 15–31 MB, median 18 of 8 runs (base64; the spread is how far the history thread lags behind), 16 → 14 MB (log); 14 MB of it live | NFR-PERF-1 ≥ 1 GB/s — met |
| Where the time went, before (`sample`) | core: 85% in `vte`'s `print` per character → fast path (architecture.md, 7); history: encoding every cell the full way, a copy of every block sent to disk, a new zstd context per block | — |
| The kernel's ceiling: `cat` of 1 GB into a PTY, read and discarded (ad-hoc tool, not kept) | ~350 MB/s, about 1 KiB per read | — |
| 1 GB `cat` in the window, before and after in turns (2026-12-06; the setup of 2.2, two runs each) | 8.05 → 4.9 s; CPU time 9.0 → 4.8 s; `fermad` peak 20.5 → 15.0 MB; window and `fermad` 10 s after: 74 → 68 MB. The window's peak of ~150 MB is the Metal driver's graphics memory while it draws ("owned unmapped (graphics)" in `vmmap`); once drawing stops it is marked reclaimable and leaves the footprint | NFR-MEM-4 (`fermad` ≤ 2.3 + 8.4 + 8 = 18.7 MB) — met after, not before |
| Window idle, the setup run from Terminal, Stage Manager on: the window in the side strip (2026-12-07, a25a0ea, 10 runs) | CPU 0.000% in all 10 (`ps` counted not even 0.01 s in 24 s), memory 48–49 MB. 1 GB `cat` in turns a25a0ea / e2c6b03 (before section 1 of the roadmap) / ea4cfaa (the 4.9 s measurement), 4 runs each: 5.57 / 5.67 / 5.32 s, CPU time 5.50 / 5.57 / 5.54 s, peak 157 MB for all — within the spread of 4.5–6.7 s | NFR-IDLE-1, -3 — met; no regression |
| The window at rest (2026-12-07; NFR-MEM-5; 960×652 pt on the built-in Retina display, one tab, release build on its own socket; before = a25a0ea, in turns, 3 runs each) | The window alone, `footprint` 15 s after the start: 48–49 → 36–38 MB; 20 s after three rounds of output: 49–50 → 39–40 MB. Of the two drawables (9.5 MB each) one is left: 5 s after the last frame the layer's drawables shrink to a pixel, the pool frees the spare one and the layer keeps showing the last frame; the glyph atlases and the instance buffers become volatile (another 2 MB). What remains: a 16–17 MB heap (10 MB live, nearly all of it AppKit, LaunchServices and Metal; 6 MB the allocator keeps), ~4 MB of driver memory. The cost: the first frame after a rest makes a drawable again — `present` takes 0.66–1.04 ms against a median of 0.21 ms (the window itself, 9 frames after a rest against 95 others; a prototype gave `nextDrawable` 1.05 against 0.07 ms, and the GPU waking after a pause costs ~3 ms anyway). The window rests about 10 s after the output stops (5 s after it, the tab turns idle and its icon is drawn), so this is paid by a key after such a pause, outside the hot path of output; while the window draws after a rest the driver holds ~5 MB more (the window during `cat` 143 → 148 MB), and gives it back at the next rest. Marking only the spare drawable volatile was tried first and dropped: after a few rounds the pool made a third drawable and kept a spare in memory | NFR-MEM-5 ≤ 40 MB — met |
| The same with the setup of 2.2 and keylat, in turns (2026-12-07; 4 runs of the setup each, 1 GB and 10 GB; 3 runs of keylat each) | Window and `fermad` idle: 49.4 → 38.3 MB (the three runs of four with no frame during idle; in the fourth two frames were drawn from outside: 0.21% CPU, the driver's spike to 143 MB). 1 GB `cat` 4.47 → 4.44 s, CPU time 4.77 → 4.76 s; peak 156–157 → 157–163 MB (the driver's 5 MB above); 10 s after 66–67 → 55–56 MB. 10 GB `cat` (order: after, before, before, after, before, after, after, before) 44.1 → 45.3 s (+2.7%; the spread within a build 43.2–45.0 and 43.3–47.7 s), CPU time 47.3 → 48.0 s; 10 s after 69–70 → 59–72 MB: the window rests about 10 s after the output, so the sample at 10 s catches the rest or not. keylat p50 10.8 → 10.6 ms, mean 10.7 → 10.6 ms (keys come faster than the rest, so this is the path without it). Idle wakeups of the window over 30 s (`top`): 3 → 2 | no regression |
| Reflow of wrapped lines when the width changes (2026-12-07; FR-VT-13; before = 787ff47, in turns) | Recordings of `ls` (920 rows of history), `git log --graph` (84), the start of Claude Code and wide text, replayed at 100×30, then 61, 33 and 137 columns and back to 100: every cell, row flag and the cursor as before. A property over random output of a shell session (text, wide characters, clusters, colours, CR, BS, TAB, EL, ED, ECH, DCH, ICH, CHA) at a width and back: 1,000,000 cases in a release build — the rows before the cursor and the place of the next character as before (what follows a cursor moved up may be dropped when the narrower screen cannot hold it with the cursor on it). Live: the window 960 → 520 → 960 pt with `ls -la`, `git log --graph` and a line of 80 numbers — the screenshots before and after are the same byte for byte. 2000 hot rows of 200 columns reflow in 1.6–2.8 ms; across 200 → 80 → 200 columns hot history keeps all 2000 rows and its 3.4 MB. `throughput`, 1 GB, 3 runs each: core alone 2021 → 2018 MB/s, with history 817 → 833 MB/s, peak footprint 3.5 and 16–17.7 MB for both. `fuzz_long` (6.8 million cases with random resizes) and `differential_long` (168 thousand), 600 s each: no failure. Not reflowed: the alternate screen (its program redraws it) and rows already in the warm and cold tiers | FR-VT-13 — met; no regression |
| Scrolling inside a region (2026-12-07; DECSTBM, IL, DL; NFR-PERF-2; before = 17f202e, in turns) | Rows move by slot number instead of copying cells (memory-model.md, 4). Core alone, 1 MiB of `y\n` at 130×40: top region 253–256 → 12.9 ms, bottom 249–258 → 12.1, half-screen 134–138 → 12.0–12.4 (full-screen scroll 9.7–14.1 → 11.1–12.4). vtebench end to end (baseline.md): regions 86–158 → 15 ms (Ghostty 12, Alacritty 16–39). `cat` 1 GB in the window, two runs each in turns: 4.7, 4.7 → 4.5, 4.7 s, CPU 4.9, 5.0 → 4.8, 4.9 s, idle 44 → 43 MB, 10 s after 69–70 → 68–69 MB. `throughput` without a window, 7 runs each in turns: core alone 1984 → 1885 MB/s, with history 810 → 792 (the core's 3–5% stays in A/B builds without the slot lookup, so it is layout, not the extra load; the window's `cat` does not show it). `fuzz_long` 751 thousand cases, `differential_long` 253 thousand, `snapshot_long` 6.6 million, 600 s each, and the reflow property 1,000,000 cases: no failure. A unit test checks 20,000 random region scrolls against a plain model, across the ring seam | NFR-PERF-2 for regions — met; no regression of the five numbers |
| Plain scrolling of short lines (2026-12-07; NFR-PERF-2; before = c6f48bf, in turns) | Clearing a row that scrolls in and reading a row out into history now stop at the cells the row may hold (memory-model.md, 4) instead of going through all 130. `throughput`, 5 runs each: `y\n` 150 MB — core alone 135 → 180 MB/s, with history 44 → 136; base64 1 GB — 1908 → 1882 and 798 → 803 (within the spread). vtebench `scrolling` 40 → 13 ms (Ghostty 17, Alacritty 19), regions 15 → 12–13. `cat` 1 GB in the window, two runs each: 4.4 s, CPU 4.7 s, peak 164–165 MB in both. `fuzz_long` (a debug build: every clear checks the mark), `differential_long`, `snapshot_long` 600 s each, the reflow property 1,000,000 cases: no failure | NFR-PERF-2 for scrolling — met; no regression |
| Colourful output and Unicode (2026-12-07; NFR-PERF-1, NFR-PERF-2; before = 485491d, in turns) | The interning tables hash with a keyed multiply-fold hash instead of SipHash; an SGR that keeps the background skips the second lookup; non-ASCII text is checked as UTF-8 once and printed without the parser decoding it again (memory-model.md, 3; architecture.md, 7). Core alone at 130×40, 5 runs each, medians: every cell with its own colour in separate SGRs 304 → 365 MB/s, in one SGR (as vtebench `dense_cells`) 213 → 329, a colour every four cells 392 → 454, clusters, CJK and emoji 283 → 347, `y\n` as `cat` delivers it (CR LF, the `throughput` example) 186 → 183 and with history 137 → 136, base64 1 GB 1945 → 1947 and with history 762 → 806. vtebench: `dense_cells` 7 → 6 ms, `medium_cells` 5 → 4, `sync_medium_cells` 5 → 4, the rest the same. `cat` 1 GB in the window, three runs each: 4.4–4.9 → 4.6–4.7 s, median 4.7 both; idle 38–39 MB before in the first three runs, but the same "before" build gave 43–44 MB later beside the new one (44), so it was the machine, not the change. The differential run found that the parser executes C1 controls written in UTF-8 (U+008D is reverse index): a run with one goes to the parser, `c1_controls_in_utf8_go_to_the_parser` checks it. `fuzz_long`, `differential_long`, `snapshot_long` 600 s each: no failure | No regression; whole-screen updates a step closer to Ghostty |
| Reading the PTY under a flood (2026-12-08; NFR-PERF-1; tried, not taken) | Standalone, `cat` of 1 GB into a PTY: 1017 bytes per read at any line speed (9600–230400 baud); a mio loop with parsing 148–150 MB/s, blocking reads with parsing 178–202, a blocking reader thread handing buffers to a parser thread 180–186, QoS user-interactive no change. In `fermad` (a reader thread per session, buffers to the loop through its waker), `cat` 1 GB in the window, three runs each in turns: 4.5, 4.5, 4.7 → 6.1, 6.1, 6.2 s, CPU 4.8–4.9 → 8.3–8.4 s. Then, against the same "before" (4.3–4.7 s, CPU 4.7–5.0): the reader waiting in kevent and handing the loop batches of 32 KiB or 0.5 ms — 6.3–6.4 s, CPU 6.3; blocking reads into a shared buffer the loop takes on a wake-up or a 0.5 ms timer — 5.8–6.0 s, CPU 5.9–6.0. A profile of the batch variant: the reader waits in kevent 74% of the time and reads 24%. Priority (2026-12-08): `fermad` threads run at 31, Ghostty's busiest at 47; the main thread asking for QoS user-initiated or user-interactive — 4.5–4.6 and 4.4–4.7 s against 4.5–4.7, its priority stays 31 (the class is set, the daemon is capped); the process role of a foreground app (`setpriority(PRIO_DARWIN_ROLE)`) lifts it to 47 — 4.4–4.8 s against 4.3–4.7. Reverted (architecture.md, 7) | Not taken: a regression in all three; priority changes nothing |
| Start and response (2026-12-08; NFR-PERF-8; `startup.py`, before = 9901132 with the same marks, in turns, 8 rounds, medians, load average 2–3; the window at its saved frame, 1435×884 pt) | First frame from the start of the process, `fermad` running: 143 → 128 ms; without `fermad`: 159 → 131; the window on the screen 180 → 164 and 196 → 164. The settings window built 121 → 61 ms, on the screen 91 (marked when its Core Animation transaction is committed; before, only "built" was marked); a new tab 7 → 7, a new window 27 → 27. Where the time goes, after: AppKit's own start (`sharedApplication`) 55–65 ms, the first `NSWindow` 16–20, AppKit's run loop until the first frame 20, the frame 2.5; the window appears on the screen 30–40 ms after its first frame. What changed: the settings, the connection to `fermad` and a throwaway renderer (Metal and Core Text load once per process) on two threads while AppKit starts — the window's renderer 6–15 → 1 ms; the first window made at its saved frame instead of being laid out again when it is applied — 8 → 0.4 ms; the font list of the settings window from Core Text descriptors instead of an NSFont of every fixed-pitch face — 60–100 → 2–4 ms, the same five families on this Mac. The same Mac, window on the screen: an empty AppKit window of the same size 197 ms, Alacritty 0.17.0 239, Ghostty 1.4 248. The window idle, 15 s after the start, 3 runs each: 46 → 44–46 MB. The 100 ms of the former NFR-PERF-8 is less than AppKit alone takes before the first frame of any app, so the requirement now counts from the start of the process and against an empty window | NFR-PERF-8 (refined) — met |
| Orphans of the `fermad` tests (found 2026-12-08) | `Daemon::drop` in `crates/ferma-daemon/tests/daemon.rs` killed `fermad` 50 ms after `Shutdown`, before the escalation of FR-SES-4 reached SIGKILL, and a test session that ignores SIGHUP and SIGTERM outlived it. Every run of the suite left two processes: 130 shell loops starting `sleep` five times a second ran for up to 2.7 days, load average 9–15. The measurements of 2026-12-05 to 2026-12-08 ran on that load: the pairs taken in turns keep their differences, the absolute numbers of that time may be higher than on an idle Mac. The harness now waits for `fermad` to exit (up to 10 s); the suite takes 11.1 s as before and leaves nothing behind | — |
| History search (2026-12-09; FR-HIS-6, ADR-0017; `cargo run --release -p ferma-history --example search`: 1 GB of coloured log lines through the core at 120×40, 9.3 million rows, warm 8 MB, cold 146 MB on disk; one search thread, 3 runs each) | No match 0.66–0.69 s; a rare word ("needle-in-the-haystack", 10) 0.75–0.81; "warning" (1.16 million) 0.77–0.83; "загрузка" (1.16 million) 0.77–0.86; "café" 0.75–0.78; "é" 0.77–0.80; "e" (35.6 million) 1.10–1.12. Before the scan picked lines by the longest piece of the query its byte fold finds: 3.3, 3.9, 0.92, 3.3, —, 4.0, 4.2 s. Peak footprint of the process filling the history and searching it 17.5–18.1 MB against 16.0–17.7 MB filling alone (`/usr/bin/time -l`, 2 runs each); `fermad` adds the places of at most 100,000 matches (1.6 MB) per open search. The window's marks: 17–46 µs for a 200×60 screen (`ferma_app::find::visible`, release; 37–46 on a dense log screen), nothing while the bar is closed; `draw()` of that dense frame with the bar open 152–161 µs with 60 to 1380 marked spans against 149–157 with none (the marks were 173–359 before they were drawn as fills over the row's backgrounds) | FR-HIS-6: 1 GB in under 2 s — met |
| Session line (2026-12-09; FR-WIN-6, ADR-0018) | `draw()` of a dense 200×60 frame with the line and without it 149.6–151.3 µs both (the stand of the find bar, release, 3 runs each, in turn); `fermad` per prompt 23–32 µs (the repository looked for again, a component at a time: 32 µs three folders deep in one, 23 µs outside any; the folder of the shell 0.5 µs); a running time changes a layer: no frame between two of its seconds (AppKit `the_session_line_shows_the_folder_the_branch_and_the_commands`) | No frame and no wakeup in idle — met |
| The branch changed by another program (2026-12-24; FR-WIN-6, ADR-0018, NFR-IDLE-1; "before" = 9536c40, "per tab" = a watch for each tab, "now" = one a repository; three `fermad` in release at once, 10 and 50 tabs of one repository; the Mac busy, load average 11–28) | 12 s of idle, and 30 `git status` with 5 commits: 4–5 turns of the loop in all three, those of the questions, and 0.0 ms of CPU. A switch of the branch: two turns; per tab 1.05 ms of CPU with 10 tabs and 4.19 with 50, now 0.16 and 0.18 (before: not seen). With the path of HEAD checked anew before each reading (two `fermad` at once, 16 switches, the median): 0.15 → 0.23 with 10 tabs, 0.15 → 0.20 with 50, idle 0.000. Footprint with 10 tabs 3.79 MB before, 3.80 now; with 50 — 9.36 and 9.16. Tabs that fit a limit of 256 descriptors: 241 before, 121 per tab, 239 now. The look at a prompt, 5 runs in turns, the lowest of 40: 34.1, 35.0, 37.5, 45.5, 46.4 µs before, 36.2, 36.1, 36.5, 44.7, 52.1 now (about 1 µs more, within the spread). From the changed HEAD to the window 50–55 ms, the median 52 (20 changes) | No wakeup in idle: met |
| Messages as cards (2026-12-09; ADR-0019) | A card's picture 0.77–0.80 ms on its own thread (`notice_picture`, release, 380×116 pt at 2×; a spinner 6–7 µs); `draw()` of a dense 200×60 frame 150.3–158.2 µs before, 153.2–154.9 µs after (in turns; the frame draws no message now); a card comes, goes by itself, is closed by × with no frame of the terminal (AppKit `a_message_is_a_card_that_draws_no_frame_and_goes_by_itself`); `ferma` 1,590,584 → 1,671,912 bytes (+5.1%), the other programs unchanged | No frame and no main-thread drawing for a message — met |
| The tab bar in the title bar (2026-12-10; ADR-0020) | `draw()` of a dense 200×60 frame 150.2–154.3 µs before, 151.3–155.2 µs after (12 runs in turns); a tab's picture 73–109 µs on the bar's thread (`tab_picture`, release, 200×38 pt at 2×), an icon 15–21 µs, the chip's pill 45–60 µs; a window with one tab at rest (`footprint` of the AppKit test process, 4 runs each in turns) 36, 36, 45, 36 → 36, 36, 33, 36 MB; no frame for a hover or a change of tabs (AppKit `the_tab_bar_is_the_title_bar`); `ferma` 1,672,296 → 1,750,984 bytes (+4.7%), fermad and fermactl unchanged | No frame and no main-thread drawing for the bar — met |
| History search after review (2026-12-09; FR-HIS-6) | A frame with the find bar closed: the review measured `draw()` of a dense 200×60 frame at 147–151 µs before the search and 180–186 µs after it (a check of the marks on every cell); now rows without matches go through the code of before: 145.7–146.9 µs against 146.7–149.3 µs, 4 runs each in turns. The first count: `fermad` with 6 million rows, the only match in the newest — at the end of the scan before (412 ms with 24 million rows), 1 ms now; the whole scan 105–140 ms. 1 GB after the fixes (a newline between lines in the text of a block, every form of the first character), 2 × 3 runs: no match 0.68–0.71 s, a rare word 0.78–0.79, "e" 1.16–1.22 (+5%) | No regression of the frame; FR-HIS-6 |
| Output rows follow a scroll region (2026-12-14; FR-HIS-8; NFR-PERF-2; before = ba34009, in turns) | Where the last command's output begins and ends moves with its text when a region scrolls or IL/DL move rows (`output_moved`); the running command's start stays at the top of a region shifted down (a row inserted there is its output). A few compares a shift, the move itself out of line. `throughput` core alone at 130×40, 8 runs each in turns, medians: 32 MB of `y\n` scrolling in rows 2–30 with a command's output running 154 → 150 MB/s, IL and DL by turns 248 → 243, plain `y\n` 182 → 190 (not touched: whole-screen scrolling goes to the history; the difference is layout, as large as the cost). The first version, without the quick way out, cost 4–5%; with the call made empty the numbers were those before, so the compares are the cost. `fuzz_long` 8.6 million cases and `differential_long` 118 thousand, 600 s each, on the version before the review's change, and again on the final one: no failure | 2–2.6% on the worst input (each 2-byte line shifts the region); vtebench not run |
| A region from the first row scrolls into the history (2026-12-14; FR-VT-17; NFR-PERF-2; before = f0894e4, in turns) | The screen goes up a row as `push_line` does, and the rows below the region swap back down by slot number (`Grid::push_line_above`). The first version moved them with `region_down`, whose `rotate_left` of two slots made several `memmove` calls a line (`sample`: a fifth of the time): 143 → 105 MB/s. `throughput` core alone at 130×40, 8 runs each in turns, medians: 32 MB of `y\n` in a region of rows 1–39 155 → 178 MB/s, with history 154 → 136 (before, those rows were thrown away; now they are kept as the whole screen's are: plain `y\n` with history 149); a region from row 2 (not touched) 149.5 → 150 and 150.5 → 149.5; plain `y\n` 189 → 193 and 141 → 149. The review found a line wrapped at the region's bottom losing its wrap on the way to the history: the flags now stay, as `push_line` keeps them. The recording `apt-progress` (apt's sequences): history 0 → 23 rows. `fuzz_long` and `differential_long` 600 s each, `\x1b[1;5r` in the fuzz dictionary: no failure | NFR-PERF-2 — met; with history the region from the first row costs about what the whole screen does |
| A line wrapped at the bottom of a region keeps its wrap (2026-12-15; FR-VT-13; NFR-PERF-2; before = 1bc37cd, in turns) | `wrap_line` gives the row that went up its marks back when the region scrolls in place. `throughput` at 130×40, 8 runs each in turns, medians: 64 MB of 200-character lines in a region of rows 2–40 (every line wraps at its bottom) 1585 → 1571 MB/s, with history 1502 → 1488; the same on the whole screen 1772 → 1764 and 806 → 797; `y\n` 194 → 194, in the region 148 → 150. The recording `header-log` (a log under a pinned header): the five rows wrapped at the bottom join the next one again. Live: Copy Last Command Output of such a log, long lines whole. `fuzz_long` 9.0 million cases and `differential_long` 131 thousand, 600 s each: no failure | NFR-PERF-2 — met; under 1% where every line wraps, about 1% with history on the whole screen, within the spread |
| Pinned tabs (2026-12-16; FR-HIS-9, FR-SES-12, ADR-0021; NFR-PERF-12…16, NFR-MEM-10, NFR-IDLE-5; before = c54c8a6, in turns) | The release `fermad` over its protocol, load average 1.7–2.8. `cat` of 1 GB, 5 runs each in turns, medians: a log (15.2 million rows) before 247 MB/s, now in an ordinary tab 246, in a pinned one 246; base64 279, 277 and 276; every row is there; peak of `fermad` 14 and 7 MB (full blocks do not wait in memory). The same beside 36 processes of `yes` on 18 cores, 3 runs each: 78 and 77. A tab asleep with 20,000 rows and a command of its own: its history is on the screen after 1.7–1.9 ms, worst 2.4 (57 openings). Cmd+Q with 20 changed tabs: 188–191 ms, worst 195; before the review 115–118: now the segments of every tab are forced to disk before its state, not those of one (NFR-REL-8). First frame of the window, `fermad` started anew, 20 runs each in turns: 166.0 ms (121.0–193.3) with nothing pinned, 167.1 (129.2–190.4) with 20; in two other series 127.1 and 129.7, 159.4 and 161.4: the hour matters more than the tabs. Before and after with nothing pinned, 80 pairs in random order, both builds on one disk: 177.9 → 174.8 ms, the difference within the spread (a build on another volume starts 2–3 ms later). `fermad` to its first list of tabs: 4.9–6.6 ms without them (with a new shell), 3.5–4.1 with 20. A tab asleep is 0.81 KiB of live memory (`heap`, 200 tabs against none), the footprint of `fermad` goes from 2096 to 2208 KB with 20. At rest the counter of wakeups is the same after 2 and after 40 s. The ordinary path, `throughput` at 120×40, 6 runs each, medians: the log 1786 → 1786 MB/s, with history 560 → 570; base64 2029 → 2015 and 828 → 834; peak 3.5 and 14 MB. `fuzz_long` 839 thousand cases, `differential_long` 306 thousand, `snapshot_long` 7.1 million, 600 s each: no failure. AppKit scenarios: 114 of 114 | Targets met; ordinary tabs within 1%, less than the spread |
| Underlines in their own shape (2026-12-17; FR-VT-3, NFR-PERF-7; before = 24e7f44, in turns) | GPU time of a 5120×2880 frame (28 thousand glyphs of Menlo 13 at 2×), the median of 200 frames, the lowest of the runs (`underlines_on_the_gpu`): text without lines 0.235 ms before and after; with straight lines 0.32 before and after; with a wave in every cell 0.358 (+12%), dots 0.332. As many instances as before. A branch in the common shader was not taken: text without lines 0.271 |
| Colours on the screen (2026-12-17; FR-CFG-2; macOS 27.2, 24e7f44) | A window with rows of 24-bit colours, a `screencapture` of it brought to sRGB by its profile. The built-in display (P3): 255;0;0 → 255 0 0, 200;30;40 → 200 30 39, 97;175;239 → 97 175 238, 128;128;128 exactly; an external LG the same within 2; a capture of the screen instead of the window, the same numbers. Terminal next to it: 255 0 0, 200 30 39, 97 176 239. The ground of the tab (a layer) and of the terminal (Metal) are both 30 30 30. The `colorspace` of a new `CAMetalLayer` is sRGB, though the SDK header allows for `nil`; macOS 14–26 were not checked |
| The progress of a program (2026-12-17; FR-TAB-17, NFR-PERF-1, NFR-IDLE-1; before = 24e7f44, in turns) | The core, `throughput none 120x40`: 273 MB of text 2000–2016 MB/s before, 1988–2018 after; a stream of nothing but OSC 9;4 504–517 before (they were dropped), 454 after. A live window of 960×652 pt, release: a strip that stands costs the window and `fermad` 0 ms of CPU, footprint of the window 33 MB as without it; 20 messages a second: the window 18.8–20.0 ms/s before, 20.0–21.2 after, `fermad` 1.2 before and after; a flood: the window 40 before, 33 after. 20,000 messages in a row reach the window at most 10 times a second. A running piece (Core Animation, 30 Hz) cost Ferma 0, and no difference showed in WindowServer, which was busy with something else (435–462 ms/s without Ferma too), so it was not taken |
| Output that changes nothing on the screen (2026-12-17; NFR-IDLE-3; before = 0.1.28, in turns, 2 runs each) | A live window of 960×652 pt, release, 8 s. OSC 9;4 20 times a second: the window 15.0 and 28.8 ms/s before, 6.2 and 2.5 after; footprint 142–144 → 33–36 MB (the window gets to rest). A new title 10 times a second: 67.5 and 68.8 → 43.8 and 48.8 ms/s, 143–144 → 34–36 MB; what is left is the tab list, the title of the window and the picture of the tab. `fermad` 0–2.5 ms/s before and after |
| An even strip of progress (2026-12-17; FR-TAB-17; before = 0.1.28, in turns) | A film of the strip, 60 frames/s, 4 s. A step of 2% each 0.1 s: before it moved in 36 frames, by up to 10 pixels; after in 219 of 225, by up to 3. A step of 5% each 0.3 s: jumps 24 → 4. A progress told 10 times a second, 8 s, 3 runs each: the window 12.5 → 2.5–5.0 ms/s; WindowServer while the strip goes 348–395 before, 411–451 after (without the limit of 60 frames/s 409–466 against 291–346); WindowServer is busy without Ferma too, and unevenly. Standing, nothing moves |
| The sign of an agent (2026-12-18; FR-TAB-18, NFR-IDLE-1; before = 0.1.29, 2 runs each, the last ones 20 minutes later) | A live window, release, 30 tabs at a prompt and one program named `claude` whose title turns ◐ ◑ 10 times a second, 30 s (`ps`, steps of 10 ms): `fermad` 10.0 and 4.3 ms/s before, 1.3 and 1.0 after; the window 19.3 and 6.0 → 0 and 0: the turning sign sends no list of tabs any more. At rest 4 wakeups in 15 s before and after, the footprint of `fermad` 7.5–7.7 MB before and after. Telling a program: 0.2 µs for its name, 0.5 for its file, 5.8 for the words it was started with, once when it comes to the front |
| What the agent is doing (2026-12-21; FR-AG-12, NFR-PERF-11; load average 3.5) | `fermactl doing --hook` from the start to the exit, a PostToolUse on stdin, against a live `fermad`, 100 runs: median 3.48 ms, p90 3.74 (`fermactl status working` 3.44 and 3.57; an empty `/usr/bin/true` 1.58). The hooks of the calls run in the background: the agent waits for none of them. 1001 messages in a row reach the window at most 10 times a second, with no tab list |
| The cost of working agents (2026-12-21; roadmap, section 2; NFR-IDLE-4; release 0.1.31, `scripts/bench-agents`, a minute a case, 2–4 runs each in turns, load average 1.2–3.0) | A turn of Claude Code (haiku, 35 s: 18 tool calls, an answer of 400 words) writes 16 times a second, 5 KB/s, and Claude Code itself takes 70 ms of CPU a second. Eleven shells: the window 0.03 ms/s, `fermad` 0.01. One agent in front: the window 16.5–18.3 ms/s (11.7 frames/s, footprint 176–181 MB while it draws), `fermad` 2.0–2.1. One behind a shell: the window 0.24–0.87, `fermad` 1.0–1.6, 0 frames. Ten, one in front: the window 17.7–18.8 with the hooks of the statuses, 22.5–23.8 with all; `fermad` 7.0–7.4 and 9.3–9.7 — less than one in front and nine behind: 22 and 26 for the window, 13 and 16.5 for `fermad`. Ten behind a shell: 0 frames, the window 2.3–3.7 and 9.2–10.2 (55–56 MB), `fermad` 6.0–6.6 and 8.6–9.0. The hooks' processes: 0.6–0.7 ms/s an agent with the statuses, 17–19 with all (ten: 5–6 and 140–157) — the hooks of what the agent is doing (FR-AG-12, 1.4 calls a second) add 20–27% to what the agent itself takes. A call is `sh` and `fermactl`: 3.95 ms of CPU back to back (`sh` 1.4, `fermactl` 1.8, as much as `fermactl --version`), 17 ms one in 70 ms (a cold core); `exec fermactl` 3.4. One run of one agent behind a shell drew 3.9 frames/s (8.9 ms/s); the cause was not found, four other runs drew none |
| Cheaper hooks of what the agent is doing (2026-12-21; FR-AG-12; `scripts/bench-agents`, ten agents behind a shell, every hook, a minute, before = 0.1.31, in turns, load average 1.4–3.6) | The hooks' processes 142–150 → 88–92 ms/s; `fermad` 8.4–8.6 → 7.8–8.8. Each part on the new build: without `exec` 104 ms/s, with PostToolUse and PostToolUseFailure back 134, both 141. The window 8.6–9.2 → 15.1–16.0 ms/s: it shows calls 0.1.31 missed — with two hooks of an end, one often came before the start, and the call was not shown (PostToolUse back on the new build: 9.2). Window, `fermad` and hooks together 160 → 112 ms/s. After 120 s no call shown runs longer than any of the turn (4.5 s at most): no end stays lost at the end of a run (one
| Fixes of the review of the whole project (2026-12-22; FR-VT-9, FR-IN-3; NFR-PERF-1; "before" = ed6ceeb, in turns) | The core, `throughput 120x40`, 300 MB of coloured ASCII: 756–793 MB/s before, 762–797 after; with history 285–288 and 286–287. 200 MB of Cyrillic with a few signs: 221–241 and 229–233; rows with a flag or an emoji in a skin tone: 235–247 and 215–236 (they are joined now). A frame of 200×60 (`frame_time`): text 96–97 µs before, 92–94 after, boxes 166–171 and 125–126, clusters 63 and 61–62. Two checks for every cell, not for one row, made it 118–131 µs. After the second and third rounds, medians of 10 runs in turns, with history: ASCII 288 and 288, Cyrillic with a sign like ✅ or 👍🏽 in every row 147 and 143; a look at the end of every cluster in `encode_row` took 2% more and went to the rare branch |
look at the end; an end lost before it is covered by the next start) |
| The tab bar in one transaction (2026-12-21; FR-AG-12; `scripts/bench-agents`, every hook, a minute, before = b985e02, 2 runs each in turns, load average 1.9–7.3) | `sample` of the window with ten agents behind: of its busy time on the main thread most was `Bar::sync` committing a transaction a group of layers — every tab's, some forty messages to the render server for one new line. Now one transaction a sync, and a tab, a button or the bar whose place, state and colours stay is not touched (a digest of what its layers are set from). The window with ten behind 11.2 and 15.5 → 4.7 and 5.8 ms/s (with the hooks of the statuses only 2.3–3.7); with one of them in front 23.4 and 24.4 → 21.9 and 16.8. `fermad`, the hooks and the footprint as before |
| What the agent tells of itself (2026-12-21; FR-AG-13, ADR-0022; `scripts/bench-agents`, a new turn of haiku with its status line, 36 s: 27 runs of it, 0.75 a second; ten agents, a minute, every hook but the status line and all, 2 runs each in turns, load average 1.9–3.5) | The status line, `sh` alone writing a file: the hooks' processes 69–81 → 97–108 ms/s with ten agents, about 3 ms/s an agent. The window and `fermad` within their spread: with ten behind the window 4.3–4.6 and 4.1–4.5, `fermad` 6.4–7.4 and 5.7–6.4; with one in front the window 16.8–18.4 and 16.6–17.6. `fermad` reads a 1–3 KB file at most every 10 s a working agent, on a thread of its own. Claude Code itself took 62 ms/s in this turn |
| Hooks without Foundation (2026-12-21; FR-AG-12, NFR-PERF-11; `scripts/bench-agents`, the turn of haiku with its status line, ten agents behind a shell, a minute, the hooks but the status line and all of them, before = 0.1.33, 2 runs in turns, load average 1.5–3.6) | The hooks' processes but the status line 68–74 → 53–60 ms/s, all of them 98–109 → 87–92; `fermad` 6.8–7.0 → 6.2–6.4 MB; the CPU of the window and of `fermad` within the spread (4.3–4.6 and 6.0–7.2). One hook with its `sh` (`getrusage` of the children, 400 starts, in turns): 4.2 → 3.1 ms of CPU; of them `sh` (bash) 1.9, the start of a Rust program 0.9, the work of `fermactl` itself 0.25. Foundation and the Objective-C runtime came through `dispatch2` → `objc2` in `ferma-pty`; now three calls of libdispatch are declared there. Two runs at a load average up to 5.9 (a disk was being cleaned) are left out |
| The quick terminal (2026-12-22; FR-WIN-11, NFR-PERF-17, NFR-IDLE-6, NFR-MEM-11; `scripts/bench-terminals/quick.py`; the Mac busy with other work, load average 5–20) | **The first call** after the start, 15 times: the window has the keyboard in 11–31 ms, median 18 (the limit of 20 is not always met), the window with a fresh screen comes in 37–68 ms. **After that**, 12 times a run, 3 runs: the keyboard, median 2.5–3.8 ms, worst 19.5; the screen, median 8–13, worst 27; hiding, median 3–4, worst 9.6. **Hidden**, five tabs printing: 0 frames and 0 messages to the window; without output, 15 s: 0 wakeups of `ferma` and `fermad`. **Memory**, the footprint of 4 starts side by side: off 49.7–50.4 MB; on and never called 49.6–50.3; hidden 62.7–63.3; off with a second window of 960×620 pt 61.3–62.1. So at its default size the hidden one takes about 1 MB more than a second window, and NFR-MEM-11 is not met there. The difference is the size of the last frame: a quick terminal with a frame like that of the second window takes 60.8–61.4. WindowServer holds the frame; empty contents of the layer, a frame of one pixel and a new layer did not free it |

## 2.2 Against other terminals (2026-12-06; Ferma, Alacritty and Ghostty again on 2026-12-10)

The same Mac (Apple M5 Pro, macOS 27.2), each terminal started afresh with one window of 960×652 pt at the same
place on the built-in display, every setting at its default except a non-blinking cursor. In the window, a script
sleeps 40 s and then `cat`s a 1 GB file (base64 of random bytes, lines of 120 characters). Counted are the
terminal's own processes, not the `sh`, `cat` and `sleep` in the window; memory is `footprint`, CPU is the
processes' CPU time from `ps`; one run per terminal.

The setup is `scripts/bench-terminals/bench.py <ferma|alacritty|ghostty|iterm|terminal|warp> [--gb 10]`: it writes the test file
(`target/bench/big.txt`, once), starts the terminal with `in-window.sh` in its window, places the window, samples
memory and CPU every 0.7 s and prints the row of the tables below; the samples go to
`target/bench/<terminal>/result.json`. The terminal that runs it needs Accessibility (to place and close windows);
Alacritty, Ghostty, iTerm2 and Warp must not be running, Ferma comes from `scripts/bundle.sh` and gets a `fermad` of its
own. Measured terminals compete with everything else on the Mac: compare versions in turns, in the same hour.

| Terminal | CPU idle (last 25 s) | Memory idle | 1 GB `cat` | CPU time for it | Memory peak | Memory 10 s after |
|---|---|---|---|---|---|---|
| Ferma 0.1.17 (window + `fermad`) | < 0.1% | 40 MB | 3.8 s | 4.3 s | 180 MB | 62 MB |
| Alacritty 0.17.0 | < 0.1% | 86 MB | 6.1 s | 7.5 s | 289 MB | 138 MB |
| Ghostty 1.4.0 | 0.27% | 171 MB | 3.0 s | 7.1 s | 222 MB | 184 MB |
| iTerm2 3.7.9 (all its processes) | 0.86% | 220 MB | 9.4 s | 19.8 s | 283 MB | 278 MB |
| Terminal (macOS 27.2) | < 0.1% | 68 MB | 20.0 s | 20.9 s | 1225 MB | 1198 MB |
| Warp 0.2026.12.02 (window + its terminal server) | 0.52% | 387 MB | 18.8 s | 19.3 s | 410 MB | 386 MB |

- 2026-12-10: Ferma 0.1.17 (the release build, 58bdeb6), Alacritty and Ghostty again, in turns, two runs each, the
  setup run from iTerm2; the table has the means. Runs: Ferma `cat` 3.7, 3.9 s; CPU 4.2, 4.3 s; idle 40, 39 MB; peak
  175, 184 MB; 10 s after 63, 60 MB. Alacritty 6.0, 6.1 s; 7.4, 7.6 s; 83, 89 MB; 287, 290 MB; 138, 138 MB. Ghostty
  3.0, 3.0 s; 7.1, 7.1 s; 0.29%, 0.25% and 171, 170 MB; 222, 221 MB; 184, 184 MB. Ferma since 2026-12-06: `cat` 4.9 →
  3.8 s, CPU 4.8 → 4.3 s; its peak, mostly the Metal driver's memory while the window draws, 161 → 180 MB. Ghostty
  still prints fastest and spends 1.7 times Ferma's CPU on it; it holds 4.3 times Ferma's memory idle and 3 times 10 s
  after. The rows of iTerm2, Terminal and Warp are from 2026-12-06 and 2026-12-07; the two notes below on Ferma and
  Ghostty are about the earlier runs.
- Ferma: after the speed-up of 2026-12-06, the mean of two runs; before it, the same setup gave 8.2 s, 8.5 s, 166 MB and
  76 MB (2.1 has both, measured in turns). Most of its peak is the Metal driver's graphics memory while the window
  draws (2.1). The memory columns are from 2026-12-07, after the window's rest (NFR-MEM-5; idle: the mean of the three runs
  without frames during idle, peak and 10 s after: of four; before it 49, 156 and 66 MB in turns, 2.1); `cat` and CPU
  time are from 2026-12-06. The window rests about 10 s after the output, so "10 s after" may catch it or not.
- Ghostty (2026-12-07, its own settings file with defaults only, plus a non-blinking cursor and no restored
  windows): medians of three runs measured in turns with Ferma. Runs: `cat` 3.5, 3.4, 3.4 s; CPU 7.9, 7.5, 7.7 s; idle
  0.70%, 0.33%, < 0.1% and 177, 177, 89 MB; peak 223, 228, 227 MB; 10 s after 92, 190, 99 MB. Ferma in the same turns:
  4.8, 4.5, 4.6 s; 4.9, 4.7, 4.8 s; 144 (once, an outlier), 39, 39 MB; 166, 164, 164 MB; 61, 58, 57 MB. Ghostty prints
  fastest of all; it spends 1.6 times Ferma's CPU on it and holds more memory: 4.5 times idle, 1.4 times at the
  peak, 1.7 times 10 s after.
- Idle CPU below 0.1% is below what `ps` can tell (0.01 s per 25 s).
- Before 2026-12-07 the setup ended idle at the sample nearest to the start of the output and timed each sample
  before `footprint` (half a second) rather than at the CPU reading, so up to a second of output could count as idle.
  That is where Ferma's 2.3% and 157 MB, once listed as a Stage Manager debt, came from: the same samples read by
  the fixed rule give 0.041% and 50 MB. Now idle ends strictly before the output starts, and a sample's time is its
  CPU reading. Warp was measured again (two runs: 0.51% and 0.53%, 398 and 375 MB; the table has the means; its
  other columns are from before). iTerm2 was not: the development session ran in it, so its 0.86% and 220 MB may
  be overstated.
- History differs by default: Ferma keeps the whole output (warm tier in memory, cold tier on disk), Terminal keeps it
  all in memory, which is its 1.2 GB.
- GPU: without root only the whole device's utilisation is readable (`ioreg`, "Device Utilization %"). It stayed at
  42–52% in every run, as without any of them (43–54%):
  the other apps on screen hide the terminals' share. Per-process GPU time needs
  `sudo powermetrics --samplers gpu_power --show-process-gpu`.
- Input latency of Ferma, Alacritty and iTerm2: the last rows of 2.1. Terminal's is not measured yet: keylat refuses
  to measure the app it runs in, and it ran in Terminal.

### 10 GB (2026-12-06, after the speed-up; Ferma, Alacritty and Ghostty again on 2026-12-10)

The same setup, but the script `cat`s the same 1 GB file ten times in a row; one run per terminal, in the order
Ferma, Alacritty, iTerm2, Terminal, Warp (Ghostty on 2026-12-07). Idle does not depend on the amount of output and is
in the table above.

| Terminal | 10 GB `cat` | Per GB | CPU time for it | Memory peak | Memory 10 s after |
|---|---|---|---|---|---|
| Ferma 0.1.17 (window + `fermad`) | 37.2 s | 3.7 s | 42.1 s | 167 MB | 63 MB |
| Alacritty 0.17.0 | 59.6 s | 6.0 s | 76.2 s | 287 MB | 138 MB |
| Ghostty 1.4.0 | 29.9 s | 3.0 s | 70.5 s | 221 MB | 184 MB |
| iTerm2 3.7.9 (all its processes) | 95.5 s | 9.5 s | 199.9 s | 273 MB | 225 MB |
| Terminal (macOS 27.2) | 209.8 s | 21.0 s | 219.1 s | 11 GB | 11 GB |
| Warp 0.2026.12.02 | 188.5 s | 18.8 s | 191.2 s | 445 MB | 410 MB |

- Every terminal keeps its pace from 1 GB: the time grows ten times, memory of all but Terminal does not grow. Ferma
  keeps up to 1 GB of compressed history on disk (the cold budget; older rows go) and 8 MB in memory; `fermad` peaked at 19.7 MB.
- Ferma, Alacritty and Ghostty: 2026-12-10, one run each in turns (Ferma took 50.2 s on 2026-12-06).
- Ferma's row of 2026-12-06 was from before the window's rest (NFR-MEM-5). Measured again on 2026-12-07 in turns with the build
  before it (2.1): 44.1 → 45.3 s, peak 159–160 → 162–164 MB, 10 s after 69–70 → 59–72 MB (the rest comes about 10 s
  after the output, so this sample catches it or not).
- iTerm2: in the first run its window came out 960×488 pt; the run was repeated at 960×652 pt and is the one above.
  The first gave nearly the same: 95.4 s, CPU 201.2 s, peak 291 MB.
- Warp was measured last, once its own sessions had moved elsewhere: it was quit and started afresh, its restored
  window (a fresh shell) closed, and the script opened through a launch configuration. Its one process serves every
  window; the counted processes are it and its terminal server, not the shell. Its memory does not
  grow with the output either: 404 MB idle, 445 MB at most after 10 GB.
- Terminal was already open with other windows, so its figures include them (idle, they add little); its window
  snaps to whole cells, 958×619 pt. Its memory grows with the output: 1.2 GB per 1 GB.

## 3. Zero allocations

The test `crates/ferma-core/tests/zero_alloc.rs` installs `dhat` as the global allocator, warms up
the core on typical output (colors, wide and combining characters, wrapping, erasing, scrolling; the history ring
is filled to the limit), then feeds 32 MiB of the same output and checks that there were no new allocations.
The test is part of the regular `cargo test`. It has been verified to fail if an allocating operation gets into the stream
(window title).

## 4. Speed regressions

`criterion` results are saved as the baseline of the `main` branch. A regression of more than 5% on any measurement
is a check failure (NFR-MAINT-5). Measurements are run on the reference machine, not on an arbitrary one.

## 5. Stage 0: baseline

1. On the reference machine, measure Alacritty, Ghostty and iTerm2: idle footprint and footprint after `cat` of 1 GB,
   idle wakeups, vtebench, keylat.
2. Record the results and program versions in `docs/baseline.md`.
3. Refine the numbers in section 6 of the specification and state in the commit what changed and why.

## 6. Commands

| What | Command |
|---|---|
| All tests | `cargo test --workspace` |
| Linter | `cargo clippy --workspace --all-targets -- -D warnings` |
| Format | `cargo fmt --all --check` |
| AppKit tests (windows open on screen) | `cargo test -p ferma-app --features appkit-tests --test appkit [name]` |
| The window for text, the real program (windows open on screen) | `cargo test -p ferma-text --features window-tests --test window -- --test-threads 1` |
| Coverage | `cargo llvm-cov --workspace --summary-only` (once: `rustup component add llvm-tools`, `cargo install cargo-llvm-cov --locked`) |
| Record program output | `python3 scripts/record.py [name…]` |
| vtebench in each terminal ([baseline.md](baseline.md)) | `scripts/bench-terminals/vtebench.py --vtebench <a built clone> ferma ghostty warp terminal` (and `--iterm-running iterm`) |
| Rewrite snapshots (then read them!) | `FERMA_BLESS=1 cargo test -p ferma-core --test recordings` |
| Show a recording's screen | `cargo run -p ferma-core --example replay -- <file> [100x30]` |
| Long fuzzing | `FERMA_FUZZ_SECS=600 cargo test -p ferma-core --test fuzz fuzz_long -- --ignored --nocapture` |
| Long snapshot run (a restored terminal against the original) | `FERMA_FUZZ_SECS=600 cargo test --release -p ferma-core --lib snapshot_long -- --ignored --nocapture` |
| Every state of the agent's prompt (FR-AG-14, 20 s) | `cargo test --release -p ferma-daemon --bin fermad every_state_long -- --ignored` |
| Long differential run | `FERMA_FUZZ_SECS=600 cargo test --release -p ferma-core --test fuzz differential_long -- --ignored --nocapture` |
| A terminal against others, live (section 2.2) | `scripts/bench-terminals/bench.py <terminal> [--gb 10]` |
| Core and history throughput (NFR-PERF-1); peak memory with `/usr/bin/time -l` in front | `cargo run --release -p ferma-history --example throughput -- <file> [none\|history] [120x40]` (writes `<file>.crlf` next to the file once) |
| Time to build a frame in the window (letters, boxes, clusters) | `cargo run --release -p ferma-app --example frame_time` |
| Reproduce a failure | the same with `FERMA_FUZZ_SEED=<seed>` |
| AT-8 (leaks) | `cargo test -p ferma-daemon --release --test daemon thousand -- --ignored --nocapture` |
| AT-7 (idle, 10 minutes) | `FERMA_IDLE_SECS=600 cargo test -p ferma-daemon --release --test daemon idle -- --ignored --nocapture` |
| Reduce a failing input | `FERMA_FUZZ_MIN=<file> cargo test -p ferma-core --test fuzz minimize -- --ignored --nocapture` |

Property tests (`proptest`) print the minimal failing input. If it is not obvious, iterate over the split
points or reduce the input with a separate temporary test, and pin the found case with an ordinary test.
