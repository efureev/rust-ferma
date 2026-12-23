# Ferma

**English** · [Русский](README.ru.md)

![Ferma: a terminal for long-running commands and AI agents. A window with a pinned tab, tabs with agent statuses and command results, command marks, the session line](docs/img/hero.png)

A terminal emulator for macOS written in Rust, built for long-running console commands and AI agents (Claude Code).
The focus: a small memory footprint, high speed and zero cost when idle. Sessions run in the background
process `fermad`, so they survive closing the window.

**Status:** stage 6, compatibility and release. The core, the background process, the tabbed window with pinned tabs,
agent statuses, notifications, three-tier history with search, command marks, the command palette, the quick terminal
and updates work; measurement results are in [docs/testing.md](docs/testing.md).

## Benchmarks

The same Mac (Apple M5 Pro, macOS 27.2), each terminal started afresh with one 960×652 pt window, a script in it
`cat`s a 1 GB file (base64 of random bytes in lines of 120 characters). Counted are the terminal's own processes; memory
is `footprint`, CPU is CPU time. Method and every run: [docs/testing.md](docs/testing.md), section 2.2; the setup is
`scripts/bench-terminals/bench.py`. Ferma, Alacritty and Ghostty were measured on 2026-12-10, the others on 2026-12-06.

| Terminal | 1 GB `cat` | CPU time for it | Idle memory | Memory peak | Memory 10 s after | Idle CPU |
|---|---|---|---|---|---|---|
| **Ferma** 0.1.17 | 3.8 s | **4.3 s** | **40 MB** | **180 MB** | **62 MB** | < 0.1% |
| Alacritty 0.17.0 | 6.1 s | 7.5 s | 86 MB | 289 MB | 138 MB | < 0.1% |
| Ghostty 1.4.0 | **3.0 s** | 7.1 s | 171 MB | 222 MB | 184 MB | 0.27% |
| iTerm2 3.7.9 | 9.4 s | 19.8 s | 220 MB | 283 MB | 278 MB | 0.86% |
| Warp 0.2026.12.02 | 18.8 s | 19.3 s | 387 MB | 410 MB | 386 MB | 0.52% |
| Terminal (macOS 27.2) | 20.0 s | 20.9 s | 68 MB | 1225 MB | 1198 MB | < 0.1% |

10 GB in a row: Ferma 37.2 s (peak 167 MB), Ghostty 29.9 s (221 MB), Alacritty 59.6 s (287 MB), iTerm2 95.5 s (273 MB), Warp 188.5 s (445 MB),
Terminal 209.8 s (11 GB, it keeps all of the output in memory). Ferma keeps the history too: 8 MB of it in memory, up
to 1 GB compressed on disk.

Input latency, key press to image ([keylat](https://github.com/efureev/rust-keylat), 3 × 200 presses): p50 9.7 ms,
p99 22.1 ms for Ferma; 11.1 and 22.1 ms for Alacritty; 11.8 and 23.9 ms for iTerm2.

## What it looks like

| ![Tabs with four agents: one runs cargo test, one asks to allow a command, one waits for two agents of its own; the model, context and limits in the session line](docs/img/readme-doing.png) | ![The quick terminal at the top edge of the screen, over another program](docs/img/readme-quick.png) |
|---|---|
| The tab of an agent tells what it does, what it asks and how full its context is; the right end of the bar, how much of the account's limit is used ([Agents](#agents)) | The quick terminal comes on a shortcut over any program, a full-screen one too, and hides on the same one. Its tabs go on while it is hidden ([quick terminal](docs/settings.md#quick-terminal)) |
| ![The list of tabs: what the agent in each does or asks, its model and context, CPU and memory](docs/img/readme-agents.png) | ![A pinned tab after a restart: its history and the command that continues the conversation](docs/img/readme-resume.png) |
| Cmd+P: who works, who waits for an answer, how much memory each takes. Enter goes to the tab, Cmd+J to the next one waiting ([Agents](#agents)) | A pinned tab (Ctrl+Cmd+P) comes back with its history. Where Claude Code was cut short, the command that goes on is already on the line ([Agents](#agents)) |
| ![The find bar over a log of 400,000 lines: match 5 of 702](docs/img/readme-search.png) | ![Green and red marks beside the commands, the result of the last one in the session line](docs/img/readme-marks.png) |
| Cmd+F searches as you type, up to 1 GB of history per tab on disk included ([find bar](docs/hotkeys.md#find-bar)) | Point at a mark for the exit code and the time of the command; Cmd+↑ and Cmd+↓ go from one to the next ([command marks](docs/settings.md#shell-integration)) |
| ![The offer of a new version over a tab with a running server](docs/img/readme-updates.png) | ![The command palette](docs/img/readme-palette.png) |
| Ferma offers a new version and installs it only after Update; the server in this tab runs on ([Installation](#installation)) | Cmd+/ finds any command, tab or pane of the settings, with its shortcut beside it ([command palette](docs/hotkeys.md#command-palette)) |

![The twelve built-in themes: Ferma Dark and Light, Tokyo Night, Catppuccin Mocha and Latte, Solarized Dark and Light, Dracula, Nord, Gruvbox Dark and Light, Classic](docs/img/readme-themes.png)

Choosing a theme, following the appearance of macOS, importing your own: [Themes](docs/settings.md#themes).

## Installation

Ferma runs on Macs with Apple Silicon and macOS 14 or newer.

1. Download `Ferma-<version>.zip` from the [latest release](https://github.com/efureev/rust-ferma/releases/latest).
2. Unzip it, move `Ferma.app` to Applications and open it. The app is signed with a Developer ID and notarized by
   Apple: macOS asks once whether to open an app downloaded from the internet, with no warning about an unknown
   developer. To check the archive, put the `.sha256` file of the release next to it and run
   `shasum -a 256 -c Ferma-<version>.zip.sha256`.
3. `fermactl` (sessions from the command line, agent hooks, the bash line of command marks) is inside the app. In the
   tabs of Ferma it is found by name (versions after 0.1.9). To call it from other terminals, or in 0.1.9, add this
   line to `~/.zshrc` (for bash, to `~/.bash_profile`: bash on macOS opens as a login shell and reads it, not
   `~/.bashrc`):

   ```sh
   export PATH="$PATH:/Applications/Ferma.app/Contents/MacOS"
   ```

Updates come by themselves: 10 s after the start, and then once an hour when it comes to the front, Ferma looks for a new
release and offers it at the bottom of the
window, Update or Skip This Version; nothing is installed without Update, and the tabs and their programs go on
through it. Ferma → Check for Updates… looks at once. Building from source: [docs/building.md](docs/building.md).

## Closing and quitting

Work is what closing would cut short: a program in the foreground (a build, `less`, an agent), a job of the shell in
the background or stopped (`npm run dev &`, Ctrl+Z), a tab with a command of its own (`fermactl new -- claude`). A
shell waiting for input is not work.

| Action | No work | Work |
|---|---|---|
| Cmd+W or ✕ on a tab | The tab closes | A question: Close / Cancel |
| The window's close button | The window closes with its tabs | A question: End and Close / Keep in Background / Cancel |
| Cmd+Q or Quit in the Dock | Ferma quits | A question: End and Quit / Keep in Background / Cancel |
| `exit` or Ctrl+D in the shell | The tab closes | — |

- When the last session is closed, in any of these ways or with `fermactl kill`, Ferma quits and `fermad` goes on its own: no empty window and
  no shell is left in the background.
- Keep in Background: the windows hide, the work goes on in `fermad`, tabs with nothing running close. Ferma stays in
  the Dock with agent notifications and the icon badge. A click on the icon or Cmd+N brings the window back with these
  tabs.
- The close button, with other windows open, closes only its window with its tabs.
- A pinned tab (right click → Pin Tab, or ⌃⌘P) comes back at the next start after any of these, with its whole history.
  After `exit` it stays and waits for Enter. Cmd+W on it asks first: its history is deleted with it.
- While the quick terminal is on, Ferma stays in the Dock after its last window closes, or the shortcut would stop working;
  Cmd+Q quits it.
- A logout, restart or shut down asks nothing.
- If Ferma crashes, the sessions go on in `fermad` and come back at the next start.
- What runs in the background: `fermactl list`; to view a session from another terminal: `fermactl attach N`.

## Agents

What Ferma tells about an agent in a tab:

- **Which one it is:** the logo before the title. Claude Code, Codex, OpenCode, GitHub Copilot, Gemini CLI, Antigravity,
  Cursor, Qwen Code, Kimi Code and Grok.
- **What it does,** on the second line of the tab: the command it runs, the file it reads or edits. The tab works while the
  subagents do ("2 agents"), and says ✓ when all is done.
- **What it asks:** an orange question mark and "Allow Bash: make" until you answer. Cmd+J goes to such tabs first.
- **What it has left:** the model, the effort, the context and the limits of the account in the session line; from 70% the
  context shows on the tab, from 50% the limit at the right end of the tab bar.
- **A notification** when it asks or has finished. Reply sends your answer and Decline refuses, without opening Ferma.
- **A message on the phone** when you have not answered for a minute, when all agents have stopped, when a limit runs out:
  Ferma runs a program of yours, and for Telegram there is one ready ([docs/telegram.md](docs/telegram.md)).

The logo needs no setup; the rest comes from the hooks of Claude Code, below.

Sessions that work or wait for input are listed in the Dock menu (a right click on the icon; also in the menu bar
with `menu_bar_icon = true`); a window kept in the background is told at the right end of the tab bar of the window
in front. Session statuses come from the agent's hooks. Install Agent Hooks… in the palette (Cmd+/), or `fermactl hooks
install`, adds them to `~/.claude/settings.json` after showing the change (your own hooks stay; `fermactl hooks
uninstall` takes them out); `fermactl hooks print` prints the snippet (UserPromptSubmit, PermissionRequest, Notification, Stop,
SessionEnd; and for what the agent is doing, under the title of its tab: PreToolUse, PermissionDenied, PostToolBatch,
Interrupt, StopFailure, which need Claude Code 2.1.335 or later — Install adds them only then; and a status line,
`statusLine`, which starts no program and gives Ferma the model, the context and the limits of the account — your own
status line stays, and these data need it gone). Its commands call `fermactl` by name (Installation, step 3), and only in Ferma's tabs: in other terminals
the hooks do nothing and exit with code 0.

A conversation with Claude Code that a quit or a restart cut short is offered again by a pinned tab: in a shell `claude
--resume …` is already on the line, a tab opened with `claude` waits for Enter. Nothing starts by itself. Continue
Conversation is in the menu of a tab as well.

```sh
fermactl new --name review -- claude        # a new tab with an agent
fermactl list                               # sessions and their statuses
fermactl attach 2                           # view a session from another terminal (Ctrl+] detaches)
```

## Settings

Ferma → Settings… (Cmd+,), or `~/.config/ferma/config.toml` by hand; changes apply without a restart. Every key, the themes
(Classic for mc, import of iTerm2 and Alacritty themes), the shortcuts of `[keys]` and which paths and URLs in the output open with Cmd+click:
[docs/settings.md](docs/settings.md).

## Documentation

Every document has a Russian copy next to it (`*.ru.md`).

| Document | Contents |
|---|---|
| [docs/tz.md](docs/tz.md) | Specification: functional and non-functional requirements, acceptance, stages |
| [docs/roadmap.md](docs/roadmap.md) | Where Ferma grows next, with the performance rules every item keeps |
| [docs/architecture.md](docs/architecture.md) | Processes, threads, crates, protocol, rendering, tabs, agent statuses |
| [docs/memory-model.md](docs/memory-model.md) | Cells, pages, styles, three history tiers, budgets |
| [CHANGELOG.md](CHANGELOG.md) | What changed in each version |
| [docs/settings.md](docs/settings.md) | Every setting and how to reassign keys |
| [docs/telegram.md](docs/telegram.md) | Messages on the phone: how to connect Telegram, what each one means, a program of your own |
| [docs/hotkeys.md](docs/hotkeys.md) | Every shortcut and mouse action |
| [docs/building.md](docs/building.md) | Building from source, signing and notarizing a release, the icon |
| [docs/testing.md](docs/testing.md) | Test layers and the measurement method for every non-functional requirement |
| [docs/adr/](docs/adr/) | Accepted architecture decisions |
| [docs/baseline.md](docs/baseline.md) | Other terminals on the same Mac: vtebench and where the other measurements are |
| [docs/glossary.md](docs/glossary.md) | Terms |
| [docs/checklist.md](docs/checklist.md) | Checks before "done", by the area a change touches (in Russian) |
| [REVIEW.md](REVIEW.md) | What the reviewer looks at (in Russian) |

## Components

| Program | Role |
|---|---|
| `ferma` | The AppKit and Metal window: tabs, rendering, input, notifications |
| `fermad` | The background process: PTYs, screen state, history, statuses |
| `fermactl` | Command line: session management, statuses from agent hooks |
| `ferma-update` | Looks for a new release at start and once an hour, and installs it when you press Update ([ADR-0015](docs/adr/0015-own-updater.md)) |
| `ferma-text` | The window for a long text: the changes of a new version, with the button What's New. Runs while the window is open |
