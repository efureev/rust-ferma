# Roadmap

**English** · [Русский](roadmap.ru.md)

Where to grow after the first release (0.1.0, stages 1–6 of [tz.md](tz.md)). The order follows the value for
the main use: long-running commands and AI agents on a Mac, all day. Every item names a requirement of the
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
strip keeps redrawing (2.3% CPU and 157 MB idle); updating Ferma ends every session; stage 0 (Ghostty,
vtebench) is not done.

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

## 2. An agent control centre (what sets Ferma apart)

No terminal shows ten agents as one picture. This is the main reason to choose Ferma.

| What | Requirement | Done when |
|---|---|---|
| Overview panel: every session with status, folder, duration, CPU and memory of its processes | FR-TAB-12, FR-SES-8 | Opens within a frame; updates once a second, only while seen |
| Soft session limits: priority, QoS class, memory limit | FR-SES-9 | A build in one tab does not slow typing in another (NFR-PERF-6) |
| A new session in its own git worktree with one command | FR-AG-8 | `fermactl new --worktree <branch> -- claude`; closing offers to remove the worktree |
| Detaching a tab and bringing it back from a list | FR-TAB-10 | The session lives without a window; `fermactl list` and the overview panel see it |
| Notifications with actions: "open the tab", "reply" | FR-AG-5, extended | The reply goes to the session without opening a window |

## 3. Looks

Ferma should look as tidy as it works: no tricks that cost frames.

| What | Done when |
|---|---|
| A theme gallery: a dozen tuned light and dark themes, import of `.itermcolors` and Alacritty themes | A theme changes without a restart, within a frame; text contrast at least WCAG AA |
| Text drawn as well as Terminal: checked against snapshots of Terminal and iTerm2 for Monaco, Menlo, SF Mono, JetBrains Mono on Retina and on a 1× display | A picture test: edges have no more mid-tones than Terminal's |
| Padding, line height, cursor shape (block, bar, underline) in the settings | Values in `config.toml` and the settings window; zero frames when idle |
| A tab bar in the macOS 26 style: status icons, command progress from OSC 9;4, blur only where the system has it on | The bar is a Core Animation layer and does not redraw the text |
| Smooth pixel scrolling with a trackpad | Frames only while the finger moves; 120 Hz on ProMotion |
| A quick terminal: a window from the top of the screen on a global shortcut | Shows in under 100 ms; zero frames while hidden |

## 4. Release and trust

| What | Done when |
|---|---|
| Stage 0: Ghostty, vtebench, a summary in `docs/baseline.md`; the numbers of section 6 of the specification refined | A table from one machine and one macOS version |
| Measurements in CI: `criterion` against the `main` baseline, a nightly setup on a Mac | A regression over 5% fails the check (NFR-MAINT-5) |
| A Homebrew cask and a DMG; the signed and notarized zip is there already (`scripts/bundle.sh`) | `brew install --cask ferma` installs the latest version |
| Updates: a check for a new version only if the user wants it, no telemetry | One request at start, when turned on |
| A project page: what it is, the table of measurements, a short video of agent statuses | The README and the page show the same numbers, linked to the method |

## 5. Later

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
