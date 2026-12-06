# Ferma

**English** · [Русский](README.ru.md)

![Ferma: tabs with sessions and agent statuses, fermactl list and fermactl stats](docs/img/hero.png)

A terminal emulator for macOS written in Rust, built for long-running console commands and AI agents (Claude Code).
The focus: a small memory footprint, high speed and zero cost when idle. Sessions run in the background
process `fermad`, so they survive closing the window.

**Status:** stage 6, compatibility and release. The core, the background process, the tabbed window, agent
statuses, notifications and three-tier history work; measurement results are in [docs/testing.md](docs/testing.md).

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

## Agents

Session statuses come from the agent's hooks. `fermactl hooks print` prints a hook settings snippet
(UserPromptSubmit, Notification, Stop, SessionEnd) to add to the agent's settings. Outside Ferma,
`fermactl status` does nothing and exits with code 0.

```sh
fermactl new --name review -- claude        # a new tab with an agent
fermactl list                               # sessions and their statuses
fermactl attach 2                           # view a session from another terminal (Ctrl+] detaches)
```

## Settings

Ferma → Settings… (Cmd+,) groups every setting in panes: Appearance, Colors, Keyboard, Shell, History and
Notifications. Changes apply without a restart and go to `~/.config/ferma/config.toml`, where only the changed
lines are rewritten; comments stay. An edit of the file by hand applies when Ferma comes to the front.

The file, every key is optional:

```toml
font = "Menlo"
font_size = 13
theme = "dark"              # "light", or "system" to follow macOS
option_as_meta = "left"     # "right", "both", "none"
command = []                # command for new tabs, the login shell by default
cursor_blink = false        # cursor blinking, only while the window has focus
notifications.enabled = true
notifications.min_interval = 30   # seconds between notifications of one tab

[history]
hot_rows = 2000             # rows above the screen kept in memory; cells capped at 16 MiB
warm_mb = 8                 # warm tier per session
warm_total_mb = 64
cold_mb = 1024              # on disk, per session
cold_total_mb = 10240       # on disk, all sessions
disk = true

[session]
kill_grace = 3              # seconds between SIGHUP, SIGTERM and SIGKILL
idle_after = 5              # silence after which a session counts as idle

[colors]
background = "#1e1e1e"      # foreground, cursor, selection, color0…color15
```

### Shortcuts

`[keys]` binds a shortcut to an action (FR-CFG-5); a binding comes before the menu, so it can replace a menu shortcut.
The key is the one at that place on a US keyboard, so shortcuts work in any layout.

```toml
[keys]
"cmd+shift+d" = "new_window"
"cmd+k" = "none"                     # the shortcut does nothing
"ctrl+alt+enter" = "text:\e[13;7u"   # these bytes go to the program; \e is Escape
```

A symbol typed with Shift means Shift and its key: `"cmd++"` is `"cmd+shift+="`. The menu keeps showing its own
shortcut. `alt` is either Option key, also the one that types special characters when `option_as_meta` is `left` or
`right`. Modifiers: `cmd`, `ctrl`, `alt` (`opt`), `shift`. Keys: a character, `enter`, `tab`, `space`, `escape`, `backspace`,
`delete`, `home`, `end`, `pageup`, `pagedown`, arrows `left` `right` `up` `down`, `f1`…`f12`. Actions: `new_window`,
`new_tab`, `close_tab`, `next_tab`, `previous_tab`, `next_waiting`, `tab_1`…`tab_9` (9 — the last), `clear_history`, `copy`,
`paste`, `select_all`, `bigger`, `smaller`, `reset_font`, `settings`, `move_tab_to_new_window`, `merge_windows`, `none`,
`text:…`.

## Documentation

Every document has a Russian copy next to it (`*.ru.md`).

| Document | Contents |
|---|---|
| [docs/tz.md](docs/tz.md) | Specification: functional and non-functional requirements, acceptance, stages |
| [docs/architecture.md](docs/architecture.md) | Processes, threads, crates, protocol, rendering, tabs, agent statuses |
| [docs/memory-model.md](docs/memory-model.md) | Cells, pages, styles, three history tiers, budgets |
| [docs/testing.md](docs/testing.md) | Test layers and the measurement method for every non-functional requirement |
| [docs/adr/](docs/adr/) | Accepted architecture decisions |
| [docs/glossary.md](docs/glossary.md) | Terms |
| [docs/checklist.md](docs/checklist.md) | Checks before "done", by the area a change touches (in Russian) |
| [REVIEW.md](REVIEW.md) | What the reviewer looks at (in Russian) |

## Components

| Program | Role |
|---|---|
| `ferma` | The AppKit and Metal window: tabs, rendering, input, notifications |
| `fermad` | The background process: PTYs, screen state, history, statuses |
| `fermactl` | Command line: session management, statuses from agent hooks |
