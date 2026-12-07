# Settings

**English** · [Русский](settings.ru.md)

Ferma → Settings… (Cmd+,) groups every setting in panes: Appearance, Colors, Keyboard, Shell, History and
Notifications. Changes apply without a restart and go to `~/.config/ferma/config.toml`, where only the changed
lines are rewritten; comments stay. An edit of the file by hand applies when Ferma comes to the front.

The file, every key is optional:

```toml
font = "Monaco"
font_size = 12
theme = "dark"              # "light", or "system" to follow macOS
option_as_meta = "left"     # "right", "both", "none"
command = []                # command for new tabs, the login shell by default
editor = ""                 # opens a path from the output on Cmd+click; the default text editor when empty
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

## Links and paths

While Cmd is held, the link under the pointer is underlined and the pointer turns into a hand; Cmd+click opens it
(FR-IN-10, FR-IN-11). Without Cmd nothing is looked for. A Cmd+click on a link stays with Ferma even when the program
reads the mouse (Claude Code, vim with `mouse=a`); a Cmd+drag still selects.

**Hyperlinks (OSC 8).** Text a program marks as a link is always underlined; Cmd+click opens its address.

**URLs in the text.** Text starting with `https://`, `http://`, `file://` or `mailto:` — not glued to a letter or
digit before it (`xhttps://` is no URL). The URL runs to a space, a control character, one of `< > " ' \` { } | \ ^`,
or a box-drawing character (frames of programs like Claude Code). Then come off its end:

- the punctuation of the sentence around it: `.` `,` `:` `;` `!` `?`;
- closing brackets it did not open: `(see https://example.com/a)` gives `https://example.com/a`, while
  `https://en.wikipedia.org/wiki/Rust_(language)` keeps its bracket.

A URL that carries another one inside — an archive (`https://web.archive.org/web/2020/https://example.com/`) or a
redirect (`…?next=https://…`) — is one link, the whole outer URL, wherever the pointer is on it.

**Paths.** A word made of letters, digits and `_ - . / ~ + @ % :` is a path when it has a `/`, a dot after its first
character (`Cargo.toml`) or a line number after it — and when the file or folder exists. The place
in the file that follows it is part of the link:

| Output | Example | Opens at |
|---|---|---|
| rustc, cargo, Go, grep `-n`, tsc `--pretty` | `src/term.rs:120:5` | line 120, column 5 |
| pytest, make, compilers without a column | `tests/test_x.py:42: AssertionError` | line 42 |
| tsc without `--pretty` | `src/app.ts(12,5)`, `src/app.ts(12)` | line 12, column 5 |
| Python tracebacks | `File "/work/app/main.py", line 7` | line 7 |
| pytest test ids | `FAILED test_calc.py::test_add` | the file |
| git diff | `--- a/src/math.rs`, `+++ b/src/math.rs` | the file `src/math.rs` |
| Claude Code and other tools | `⏺ Update(src/term.rs)`, `src/math.rs:1` | the file, line 1 |

What is not part of the link: the end of a sentence (`see ./README.md.`), an ellipsis (`Checking src/lib.rs...`),
colons before the path, and whatever follows the place in the file (`src/lib.rs:3:fn main()` underlines
`src/lib.rs:3`). The dots of `..` stay: `src/..` is a folder.

**Where a path is looked for.** An absolute path as it is; `~/` from the home folder; a relative one from the folder
of the program in front in the tab, of its shell and the one the shell reported last (OSC 7), and from up to seven
folders above each — cargo prints paths from the root of the workspace, which may be above the folder it ran in —
but not from `/` itself (`usr/lib` in some text is no link). git's `a/` and `b/` may be dropped. A path that
exists nowhere there is no link. Nothing is looked up on a file system that is not on this Mac — network shares and
folders macOS mounts on first access (`/Volumes/<share>`, `/net`, `/home`): a path printed there is no link, so
text on the screen never makes Ferma wait for a server.

**Lines cut by the edge of the window.** A path or URL that wraps onto the next row is one link, both parts
underlined. Rows scrolled up into the history are taken one by one.

**What opens.** A file — in the editor of the `editor` setting (below) at its line and column; a folder — shown in
Finder (opening could start it: an `.app` is a folder); a URL — in the browser for `http`, `https` and `mailto`;
a `file://` link is shown in Finder.

### Editor

Cmd+click on a path in the output runs `editor`: a command line in which `{file}`, `{line}` and
`{column}` become the absolute path and the place the output gave (1 when it gave none); without `{file}` the path
goes last. A bare program name is found through the PATH of your login shell, as in a terminal; `~/` is the home
folder. Without the setting the file opens in the default text editor of macOS, at its start.

| Editor | `editor` |
|---|---|
| VS Code, Cursor | `code -g {file}:{line}:{column}`, `cursor -g {file}:{line}:{column}` |
| Zed | `zed {file}:{line}:{column}` |
| Sublime Text | `subl {file}:{line}:{column}` |
| JetBrains IDEs | `idea --line {line} --column {column} {file}`; without the command-line launcher, the program inside the app: `/Applications/WebStorm.app/Contents/MacOS/webstorm --line {line} --column {column} {file}` |
| Xcode | `xed -l {line} {file}` |

## Shortcuts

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
