# Roadmap

**English** · [Русский](roadmap.ru.md)

Where to grow after the first release (0.1.0, stages 1–6 of [tz.md](tz.md)). The order follows the value for
the main use: long-running commands and AI agents (Claude Code first of all) on a Mac, all day. Every item names a requirement of the
specification; a new one is added to the specification before the work starts.

## Where Ferma stands (2026-12-07)

| What | Ferma | Best of the others | Source |
|---|---|---|---|
| 1 GB `cat` | 4.9 s | Alacritty 6.8 s | [testing.md](testing.md), 2.2 |
| CPU time for it | 4.8 s | Alacritty 7.7 s | same |
| Idle memory | 50 MB | Terminal 68 MB | same |
| Memory after 10 GB | 73 MB, history on disk | Alacritty 141 MB | same |
| Input latency, p50 | 9.7 ms | Alacritty 11.1 ms | same, 2.1 |

Known debts: the window takes about 50 MB against a target of 40 (NFR-MEM-5); a window in the Stage Manager
strip keeps redrawing (2.3% CPU and 157 MB idle); stage 0 (Ghostty, vtebench) is not done. Updating Ferma no
longer ends sessions (FR-SES-10, done on 2026-12-07).

## Rules for every item

Speed, memory and zero cost when idle are what sets Ferma apart; a new feature does not spend them.

- Numbers before and after by [testing.md](testing.md): the `scripts/bench-terminals` setup, the
  `throughput` example, keylat. A regression over 5% in any of the five numbers above means the item is not done.
- Nothing wakes up without an event (invariant 2): animations, timers, polling run only while seen, at a
  capped frame rate.
- Whatever grows with output or with the number of sessions has a budget in bytes (invariant 4).
- Looks are drawn by the GPU and once: pictures, glyphs, shadows go into an atlas or a layer, not into every frame.

## 1. Every day without fear (next)

Ferma becomes the terminal it is developed in.

| What | Requirement | Done when |
|---|---|---|
| Update without losing sessions. First a new window with the old `fermad` at the same protocol version, then handing the PTYs and screens to a new `fermad` | FR-SES-10 | Reinstalling while `claude` runs in two tabs: both go on, history in place |
| No redrawing in the Stage Manager strip and in thumbnails | NFR-IDLE-1, -3 | The setup run from Terminal: idle < 0.1% CPU and ~50 MB in 10 runs out of 10 |
| The window within 40 MB: frame buffers sized to the window, a purgeable atlas, less of AppKit's heap | NFR-MEM-5 | `footprint` of a 960×652 pt window ≤ 40 MB |
| History search with Cmd+F, the cold tier included, with highlights | FR-HIS-6 | 1 GB of history searched in under 2 s, the window does not freeze, memory within budget |
| Rewrapping lines when the width changes | FR-VT-13 | Recordings of `ls`, `git log`, Claude Code look the same after a resize there and back |
| OSC 133 prompt marks: jumping between commands, exit code and duration of each | FR-HIS-8 | Cmd+↑/↓ walks the commands; marks cost no memory beyond the history budget |

## 2. Claude Code and other agents — the main thing

Ferma exists to keep a dozen agents open and lose none of them. The AI stays outside (the specification,
section 3): Ferma does not call models; it reads what the agent reports itself — hooks, the status line, the
output, OSC sequences — and sends nothing anywhere.

**There already:** statuses "working", "waiting for input", "turn done", "idle", "exited" from the UserPromptSubmit, Notification, Stop and
SessionEnd hooks (`fermactl hooks print`) and from an output heuristic; macOS notifications and OSC 9/777; the
Dock badge; Cmd+J to the next waiting tab; `fermactl new -- claude`, `list`, `attach`, `send`; Shift+Enter,
Ctrl+V and synchronized output, which keeps Claude Code's screen from flickering.

| What | Requirement | Done when |
|---|---|---|
| `fermactl hooks install`: hooks into `~/.claude/settings.json` with one command, showing the change and asking; `hooks uninstall` | FR-AG-3, extended | The user's own hooks stay; a second run changes nothing |
| A status of its own for "waiting for permission": which tool and which command; such tabs come first for Cmd+J | FR-AG-1, FR-AG-7, extended | A permission request in Claude Code changes the icon within a frame; the notification names the command |
| What the agent is doing now: the tool and file from the PreToolUse and PostToolUse hooks under the tab title ("editing term.rs", "cargo test, 2 min") | new | The caption changes on the hook event, no polling; zero frames for a tab not seen |
| The status line: `fermactl statusline` as Claude Code's `statusLine` prints the line and passes `fermad` the model, context use, cost and changed lines | new | The same data shows in the tab and in the overview panel; local only |
| An agent overview panel: status, folder, branch, model, context, cost, duration, CPU and memory of the processes | FR-TAB-12, FR-SES-8 | Opens within a frame; waiting agents on top; updates only while seen |
| Turn marks: where each `UserPromptSubmit` is in the history, to jump between one's requests to the agent as between shell prompts | FR-HIS-8, extended | Cmd+↑/↓ walks the requests, in the warm and cold tiers too |
| Resuming: a tab remembers Claude Code's `session_id` and folder; after closing or a reboot, "Continue" runs `claude --resume` there | FR-SES-11, extended | After a Mac reboot the agent tabs come back with their conversations |
| Agents in parallel: a new session in its own git worktree with one command; closing offers to remove the worktree | FR-AG-8 | `fermactl new --worktree <branch> -- claude` |
| OSC 9;4 progress in the tab bar | new | The progress strip is a layer and does not redraw text |
| Actions in a notification: "open the tab", "reply"; the reply goes to the session | FR-AG-5, extended | The reply arrives without opening a window |
| Input for agents: pasting a picture from the clipboard, dropping files as paths, Shift+Enter, Option as Meta — an AppKit scenario for each | FR-IN-*, AT-5 | The scenarios pass; a recording of real Claude Code output in `tests/fixtures/` |
| The cost of a dozen agents: 10 Claude Code tabs, all working; background tabs are not drawn | NFR-IDLE-4, a new NFR | CPU of the window and `fermad` with 10 working agents in testing.md; no more than one agent's × 10 |
| Soft session limits: priority and QoS class for an agent's builds | FR-SES-9 | A build in one tab does not slow typing in another (NFR-PERF-6) |
| Detaching an agent's tab and bringing it back from a list | FR-TAB-10 | The agent works without a window; the overview panel and `fermactl list` see it |

## 3. Pleasant to use

A terminal stays open all day; pleasure comes from small things that never get in the way and never lose
anything. Each one works from the keyboard and with the mouse, the macOS way, at no cost when idle.

**There already:** sessions live in `fermad`, so Cmd+Q and a closed window do not end the agents; a
confirmation when closing a tab with a running program; word and line selection with double and triple clicks,
rectangles with Option; opening links; dragging and renaming tabs; settings without a restart.

| What | Done when |
|---|---|
| First start: one card over the tab — Cmd+T, Cmd+J, where the settings are, a "Connect the agent hooks" button | Shown once, closed with Esc, costs nothing afterwards |
| Bringing back a closed tab: Cmd+Shift+T while the session is still ending (`kill_grace`) cancels the close; later, a new tab in the same folder with the same command | An accidental Cmd+W loses nothing |
| Paths in the output: Cmd+click on `src/term.rs:120:5` opens the file in the chosen editor at that line; with Cmd held the path is underlined | Works on the output of cargo, rustc, tsc, pytest and Claude Code; zero cost without Cmd |
| Copying the last answer: Cmd+Shift+C copies the output of the last command or the agent's last turn (OSC 133 and hook marks) | No trailing spaces, no control sequences |
| Scrolling: a thin marker of the place in the history while scrolling; a "new output below ↓" chip when scrolled up | The marker fades after a second; frames only while scrolling |
| Quick switching: Cmd+P finds a tab by name, folder, status | Opens within a frame, all from the keyboard |
| Clear messages: `fermad` unreachable, disk full, history kept in memory only — a banner in the window with an action, not a log line | Each message says what happened and what to do |
| Quiet: "do not disturb" for a tab (no notifications, no badge count); macOS Focus is respected | Toggled from the tab's menu |
| The bell: the tab icon flashes instead of a sound; sound is a setting | Zero frames while the tab is not seen |
| Context menus for tabs and text: copy, paste, open link, find the selection, rename, close others | Every item also has a shortcut |
| Responsiveness: a window in 100 ms, a new tab in 50 ms, the settings in 100 ms; resizing without flicker | Measured in testing.md (NFR-PERF-8) |
| System accessibility settings: large text, "Increase contrast", "Reduce motion" (no scrolling animations) | Checked with each turned on |

## 4. Looks

Ferma should look as tidy as it works: no tricks that cost frames.

| What | Done when |
|---|---|
| A theme gallery: a dozen tuned light and dark themes, import of `.itermcolors` and Alacritty themes | A theme changes without a restart, within a frame; text contrast at least WCAG AA |
| Text drawn as well as Terminal: checked against snapshots of Terminal and iTerm2 for Monaco, Menlo, SF Mono, JetBrains Mono on Retina and on a 1× display | A picture test: edges have no more mid-tones than Terminal's |
| Padding, line height, cursor shape (block, bar, underline) in the settings | Values in `config.toml` and the settings window; zero frames when idle |
| A tab bar in the macOS 26 style: status icons, command progress from OSC 9;4, blur only where the system has it on | The bar is a Core Animation layer and does not redraw the text |
| Smooth pixel scrolling with a trackpad | Frames only while the finger moves; 120 Hz on ProMotion |
| A quick terminal: a window from the top of the screen on a global shortcut | Shows in under 100 ms; zero frames while hidden |

## 5. Release and trust

| What | Done when |
|---|---|
| Stage 0: Ghostty, vtebench, a summary in `docs/baseline.md`; the numbers of section 6 of the specification refined | A table from one machine and one macOS version |
| Measurements in CI: `criterion` against the `main` baseline, a nightly setup on a Mac | A regression over 5% fails the check (NFR-MAINT-5) |
| A Homebrew cask and a DMG; the signed and notarized zip is there already (`scripts/bundle.sh`) | `brew install --cask ferma` installs the latest version |
| Updates: a check for a new version only if the user wants it, no telemetry | One request at start, when turned on |
| A project page: what it is, the table of measurements, a short video of agent statuses | The README and the page show the same numbers, linked to the method |

## 6. Later

| What | Requirement | Note |
|---|---|---|
| Panes within a tab | FR-TAB-11 | Each pane keeps a screen in the client only while seen (invariant 5) |
| Pictures: the kitty protocol | FR-VT-16 | A memory budget of their own; old pictures go to disk |
| Tabs and history after a reboot | FR-SES-11 | The cold tier is on disk already; the list of tabs and folders is needed |
| Exporting history to a file | FR-HIS-7 | Streamed from every tier, never loaded into memory |
| Linux | — | Once the macOS version is stable; `fermad` and the core carry over, the window is new |

## Not doing

As in [tz.md](tz.md), section 3: a built-in AI and calls to model APIs, a built-in SSH client, telemetry,
plugins and a scripting language, ligatures, Windows. Ferma attracts with speed, lightness and order among a
dozen agents, not with the number of features.
