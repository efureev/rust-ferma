# Ferma

**English** · [Русский](README.ru.md)

![Ferma: tabs with sessions and agent statuses, fermactl list and fermactl stats](docs/img/hero.png)

A terminal emulator for macOS written in Rust, built for long-running console commands and AI agents (Claude Code).
The focus: a small memory footprint, high speed and zero cost when idle. Sessions run in the background
process `fermad`, so they survive closing the window.

**Status:** stage 6, compatibility and release. The core, the background process, the tabbed window, agent
statuses, notifications and three-tier history work; measurement results are in [docs/testing.md](docs/testing.md).

## Benchmarks

The same Mac (Apple M5 Pro, macOS 27.2), each terminal started afresh with one 960×652 pt window, a script in it
`cat`s a 1 GB file (base64 of random bytes in lines of 120 characters). Counted are the terminal's own processes; memory
is `footprint`, CPU is CPU time. Method and every run: [docs/testing.md](docs/testing.md), section 2.2; the setup is
`scripts/bench-terminals/bench.py`.

| Terminal | 1 GB `cat` | CPU time for it | Idle memory | Memory peak | Memory 10 s after | Idle CPU |
|---|---|---|---|---|---|---|
| **Ferma** 0.1.3 | **4.9 s** | **4.8 s** | **38 MB** | **161 MB** | **56 MB** | < 0.1% |
| Alacritty 0.17.0 | 6.8 s | 7.7 s | 84 MB | 295 MB | 135 MB | < 0.1% |
| Ghostty 1.4.0 | 3.4 s | 7.7 s | 177 MB | 227 MB | 99 MB | 0.33% |
| iTerm2 3.7.9 | 9.4 s | 19.8 s | 220 MB | 283 MB | 278 MB | 0.86% |
| Warp 0.2026.12.02 | 18.8 s | 19.3 s | 387 MB | 410 MB | 386 MB | 0.52% |
| Terminal (macOS 27.2) | 20.0 s | 20.9 s | 68 MB | 1225 MB | 1198 MB | < 0.1% |

10 GB in a row: Ferma 50.2 s (peak 163 MB), Ghostty 34.0 s (223 MB), Alacritty 68.5 s (300 MB), iTerm2 95.5 s (273 MB), Warp 188.5 s (445 MB),
Terminal 209.8 s (11 GB, it keeps all of the output in memory). Ferma keeps the history too: 8 MB of it in memory, up
to 1 GB compressed on disk.

Input latency, key press to image ([keylat](https://github.com/efureev/rust-keylat), 3 × 200 presses): p50 9.7 ms,
p99 22.1 ms for Ferma; 11.1 and 22.1 ms for Alacritty; 11.8 and 23.9 ms for iTerm2.

## Build and run

Requires Rust 1.100+ and the Xcode Command Line Tools (the Metal compiler for the prebuilt shader).

```sh
scripts/bundle.sh            # target/Ferma.app: the window, fermad and fermactl, ad-hoc signed
open target/Ferma.app
```

A signed and notarized `target/Ferma-<version>.zip` for other Macs: `SIGN_ID="Developer ID Application: …"
NOTARY_PROFILE=<profile> scripts/bundle.sh` ([docs/testing.md](docs/testing.md), section 1.4).

For development: `cargo run -p ferma-app --bin ferma` (macOS notifications need the app bundle).

The app icon is drawn by `scripts/icon.py` (Python with Pillow) into `assets/icon/`: the layers of the Icon Composer icon
`Ferma.icon` and a flat `Ferma.icns`. With Xcode, `scripts/bundle.sh` compiles the layered icon (`actool`), so macOS draws
the glass and the clear and tinted looks; with the Command Line Tools only it takes the flat one. Building needs no
Python.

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
- A logout, restart or shut down asks nothing.
- If Ferma crashes, the sessions go on in `fermad` and come back at the next start.
- What runs in the background: `fermactl list`; to view a session from another terminal: `fermactl attach N`.

## Agents

Sessions that work or wait for input are listed in the Dock menu (a right click on the icon; also in the menu bar
with `menu_bar_icon = true`); a window kept in the background is told at the right end of the tab bar of the window
in front. Session statuses come from the agent's hooks. `fermactl hooks print` prints a hook settings snippet
(UserPromptSubmit, Notification, Stop, SessionEnd) to add to the agent's settings. Outside Ferma,
`fermactl status` does nothing and exits with code 0.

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
| [docs/hotkeys.md](docs/hotkeys.md) | Every shortcut and mouse action |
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
| `ferma-update` | Looks for a new release at start and once a day, and installs it when you press Update ([ADR-0015](docs/adr/0015-own-updater.md)) |
