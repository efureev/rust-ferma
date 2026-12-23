# Settings

**English** · [Русский](settings.ru.md)

Ferma → Settings… (Cmd+,) groups the settings in panes (all but a few that are in the file only; see the
table "Settings items and file keys"): Appearance, Colors, Keyboard, Shell, History and
Notifications (with the menu bar item). Changes apply without a restart and go to `~/.config/ferma/config.toml`, where only the changed
lines are rewritten; comments stay. An edit of the file by hand applies when Ferma comes to the front.

The file, every key is optional:

```toml
font = "Monaco"             # a monospaced font installed in macOS
font_size = 12              # point size, 6 to 72; Cmd+= and Cmd+- change it in one window only, until Cmd+0
theme = "dark"              # a theme below, or "system" to follow macOS
dark_theme = "dark"         # the themes "system" takes in the dark and in the light appearance
light_theme = "light"
option_as_meta = "left"     # which Option acts as Meta (Alt): "left", "right", "both", "none";
                            # the other one types special characters (Option+E)
command = []                # command for new tabs, the login shell by default
new_tab_dir = "current"     # where new tabs open: "current" is the folder of the current tab, "home", or a path ("~/work")
new_window_dir = "home"     # the same for new windows (see "Folder of new tabs and windows")
editor = ""                 # Cmd+click on a path whose default app would not just show it; empty: the default text editor
cursor_blink = false        # cursor blinking, only while the window has focus
status_line = true          # the session line under the terminal: folder, git branch, commands (FR-WIN-6)
bell_sound = false          # BEL plays the alert sound too (the tab flashes either way), once a second at most
clipboard_notice = "unexpected"  # a program's copy (OSC 52): right after your key or click a word in the session
                            # line, otherwise a card naming the program and the tab; "always": a card, "never": nothing
notifications.enabled = true      # macOS notifications when an agent waits for input or has finished
notifications.min_interval = 30   # seconds between notifications of one tab
notifications.command = []        # a program run when an agent has waited for you, e.g. ["~/.cargo/bin/ferma-telegram"]
                                  # (see "A message away from the Mac")
notifications.command_after = 60  # after so many seconds without an answer, 0.1–86400
notifications.prefix = ""         # which Mac calls, before the name of the tab, e.g. "Home"; 24 characters at most
updates.check = true        # look for a new Ferma once an hour and offer it; nothing is installed without Update.
                            # In this file only (no box in Settings): false leaves only Check for Updates… in the menu
menu_bar_icon = false       # working and waiting sessions also in the menu bar (the Dock menu lists them always)
shell_integration = true    # zsh of new tabs marks its commands for Cmd+↑/↓ (see Shell integration)

[history]
hot_rows = 2000             # rows above the screen kept in memory; cells capped at 16 MiB
warm_mb = 8                 # warm tier per session
warm_total_mb = 64          # warm tier, all sessions together
cold_mb = 1024              # on disk, per session
cold_total_mb = 10240       # on disk, all sessions
disk = true                 # keep older history on disk; false: in memory only

[session]
kill_grace = 3              # seconds between SIGHUP, SIGTERM and SIGKILL
idle_after = 5              # silence after which a session counts as idle

[quick_terminal]            # a window at an edge of the screen on a shortcut from any program (see "Quick terminal")
enabled = false
shortcut = "alt+below_esc"  # written as in [keys]; below_esc is the key under Esc
edge = "top"                # "top", "bottom", "left", "right"
length = 80                 # % along the edge, 20–100
depth = 45                  # % into the screen, 20–100
screen = "pointer"          # "pointer": the one with the pointer, "keyboard": the one with the keyboard
keep_open = false           # true: do not hide when the keyboard goes to another window

[colors]
background = "#1e1e1e"      # foreground, cursor, selection, color0…color15
```

## Settings items and file keys

| Pane | Settings item | File key | Values |
|---|---|---|---|
| Appearance | Theme | `theme` | a theme from the list; Match System is `"system"` |
| Appearance | Import Theme… | `theme` | the file is copied into `themes/` and becomes the theme (see Themes) |
| Appearance | Font | `font` | |
| Appearance | Size | `font_size` | 6–72 |
| Appearance | Cursor: Blink while the window is focused | `cursor_blink` | `true`, `false` |
| Appearance | Session line | `status_line` | `true`, `false` |
| Colors | Text, Background, Cursor, Selection | `colors.foreground`, `colors.background`, `colors.cursor`, `colors.selection` | `"#rrggbb"` |
| Colors | Normal colors 0–7, Bright colors 8–15 | `colors.color0` … `colors.color15` | `"#rrggbb"` |
| Colors | Use Theme Colors | the `[colors]` section | removes all your own colours |
| Keyboard | Option key acts as Meta | `option_as_meta` | Left Option is `"left"`, Right Option `"right"`, Both `"both"`, None `"none"` |
| Keyboard | Quick Terminal: Open from any app with a shortcut | `quick_terminal.enabled` | `true`, `false` |
| Keyboard | Shortcut | `quick_terminal.shortcut` | click the field, press the keys; Esc cancels |
| Keyboard | Opens from | `quick_terminal.edge` | Top edge `"top"`, Bottom edge `"bottom"`, Left edge `"left"`, Right edge `"right"` |
| Keyboard | Width, Height | `quick_terminal.length`, `quick_terminal.depth` | %, 20–100; at the left and right edges they change places |
| Keyboard | Opens on | `quick_terminal.screen` | Screen with the pointer `"pointer"`, Screen with the keyboard `"keyboard"` |
| Keyboard | Keep open when it loses the keyboard | `quick_terminal.keep_open` | `true`, `false` |
| Shell | Command for new tabs | `command` | empty: the login shell |
| Shell | New tabs open in | `new_tab_dir` | Same as Current Tab is `"current"`, Home Folder `"home"`, a folder its path |
| Shell | New windows open in | `new_window_dir` | the same |
| Shell | Editor for paths | `editor` | a command with `{file}`, `{line}`, `{column}` |
| Shell | Closing a tab waits | `session.kill_grace` | seconds, 0.1–60 |
| Shell | A tab is idle after | `session.idle_after` | seconds, 0.5–3600 |
| Shell | Shell integration | `shell_integration` | `true`, `false` |
| History | In memory | `history.hot_rows` | rows, 100–100,000 |
| History | Compressed, per tab | `history.warm_mb` | MB, 1–4096 |
| History | Compressed, all tabs | `history.warm_total_mb` | MB, 1–16,384 |
| History | Disk | `history.disk` | `true`, `false` |
| History | On disk, per tab | `history.cold_mb` | MB, 0–1,048,576 |
| History | On disk, all tabs | `history.cold_total_mb` | MB, 0–16,777,216 |
| Notifications | Notifications | `notifications.enabled` | `true`, `false` |
| Notifications | At most one per tab every | `notifications.min_interval` | seconds, 0–3600 |
| Notifications | Bell: Play the alert sound | `bell_sound` | `true`, `false` |
| Notifications | A program copies | `clipboard_notice` | Card when I did not ask is `"unexpected"`, Card every time `"always"`, Say nothing `"never"` |
| Notifications | Menu bar | `menu_bar_icon` | `true`, `false` |
| — | file only | `dark_theme`, `light_theme` | the themes Match System takes |
| — | file only | `updates.check` | `true`, `false` |
| — | file only | `notifications.command`, `notifications.command_after`, `notifications.prefix` | a program with its arguments; seconds; up to 24 characters (see A message away from the Mac) |
| — | file only | the `[keys]` section | your own shortcuts (see Shortcuts) |

## A message away from the Mac

A macOS notification is seen at the Mac alone. `notifications.command` is a program Ferma runs when an agent has waited for you
for `notifications.command_after` seconds: it asks, waits for input or has finished, and you did not touch its tab. A key, a
paste, scrolling, a search, copying and switching to the tab begin the count anew; whether the tab is on the screen does not matter. Each wait is told
once. A tab with Mute Tab tells nothing, and `notifications.enabled` changes nothing here (FR-AG-17).

For Telegram there is a program ready: [telegram.md](telegram.md). A program of your own gets a line of JSON on its stdin:

```json
{"status":"asking","text":"Allow Bash","title":"Fix the build","cwd":"/Users/me/work/site","agent":"claude","session":3,"run":"66352754ab08f-3c49","wait":7,"background":1,"prefix":"Home"}
```

- `status`: `asking` (it needs an answer), `waiting` (waits for input), `turn-done`.
- `text`: the words of the macOS notification. The command the agent asks for, its question and the text of a terminal signal (OSC 9)
  are not there: they may hold a secret.
- `title`: your name for the tab, or the title the agent set; without them the folder and the agent (`site — codex`). A title of
  the shell is not used: it may have your user name or the line you typed.
- `agent`: `null` for a script that tells its status itself (`fermactl status`).
- `background`: how many tasks the agent left running when its turn ended ("1 shell" at the prompt of Claude Code), 0 when there are none
  or the agent does not tell. It goes on by itself when one of them ends. Subagents are not counted: while they work the tab does not
  wait for you.
- `prefix`: `notifications.prefix`, empty when it is not set. With Ferma on several Macs give each its own, and the messages tell
  which of them calls. Ferma never takes the name of the computer itself: it often has yours in it. A settings file that is the same
  on all your Macs gives them one prefix.

It runs without a shell; for one write it out: `["/bin/sh", "-c", "…"]`. What it prints to stderr, and its end with an error, go to
`~/Library/Logs/Ferma/fermad.log`.

## Themes

Settings → Appearance → Theme, or `theme =` in the file. The change applies at once, without a restart.

| `theme =` | Name | |
|---|---|---|
| `dark` | Ferma Dark | Soft colours for text on a dark background; the default |
| `light` | Ferma Light | The same on a light background |
| `classic` | Classic | The colours of xterm on black: mc, dialog and other programs that paint backgrounds with the basic colours look as they were made to |
| `solarized-dark`, `solarized-light` | Solarized Dark, Solarized Light | The light one takes base01 for text: base00 falls short of the contrast below |
| `dracula` | Dracula | |
| `nord` | Nord | |
| `gruvbox-dark`, `gruvbox-light` | Gruvbox Dark, Gruvbox Light | |
| `tokyo-night` | Tokyo Night | |
| `catppuccin-mocha`, `catppuccin-latte` | Catppuccin Mocha, Catppuccin Latte | |

Text on the background of every built-in theme keeps WCAG AA contrast (4.5:1). The 16 colours are each theme's own: a
theme that makes them soft colours for text (Ferma Dark, Gruvbox Light) shows programs that paint backgrounds with them,
such as mc, otherwise than a terminal with the colours of xterm. For those programs take Classic.

**Your own themes.** Settings → Appearance → Import Theme… takes an iTerm2 colour preset (`.itermcolors`) or an
Alacritty theme (`.toml`) and makes it the theme in force. The file is copied into `~/.config/ferma/themes/` (next to the
settings file) and is named after it: `theme = "Night Owl"` for `Night Owl.toml`. A file put there by hand joins the list
too; a file there that does not read as a theme is not listed. A name a built-in theme already has (letter case aside),
"system" or "Match System" gets " (imported)", and a file with such a name put there by hand is not listed. Importing a
theme of a name already there (letter case aside) replaces it, also in the other format, and applies at once. A theme
file added, edited or put back in the folder by hand applies when Ferma comes to the front or Settings opens, as an edit
of the settings file does.

A theme the settings name that no file has (it went, no longer reads, or the name is misspelt) keeps its name: the
window warns, draws Ferma Dark, and Settings shows it as "(not found)" until another theme is chosen or the file is back.
The same goes for `dark_theme` and `light_theme`.

Ferma reads from a theme file the 16 colours, text, background, cursor and selection; a bright colour left out is the
normal one, a missing cursor is the text colour. Display P3 colours of an `.itermcolors` file are converted to sRGB,
other colour spaces taken as sRGB; a preset with only "(Dark)" and "(Light)" colours gives its dark ones. Alacritty
tables may be written as `[colors.primary]`, `primary.background =` or `primary = { … }`.

**Colours over a theme.** `[colors]` sets single colours over any theme: `background`, `foreground`, `cursor`,
`selection`, `color0` … `color15` (Settings → Colors; Use Theme Colors brings the theme's back).

## Folder of new tabs and windows

Settings → Shell → New tabs open in and New windows open in, or `new_tab_dir` and `new_window_dir` in the file
(FR-TAB-14):

| Value | In Settings | Opens in |
|---|---|---|
| `"current"` | Same as Current Tab | The folder of the tab in front: the one its shell tells (OSC 7), otherwise the folder of the program running in the tab now. A folder not on a local disk (a network disk, /net) is taken from OSC 7 only when the program is in it too |
| `"home"` | Home Folder | The home folder |
| `"~/work"`, `"/srv/app"` | the path, Choose Folder… | That folder; the path is absolute or starts with `~` |

By default new tabs open in the folder of the current one, new windows in the home folder. The setting applies to Cmd+T,
the + button, Shell → New Tab, Cmd+N and the menu items at + and in the Dock. `fermactl new` opens in the folder it is
called from, or in `--cwd`.

For a new window, the current tab is the one in front in the frontmost window; with no window, the tab shown last. A
folder a shell named on another computer (ssh) is not taken here: the tab opens where `ssh` runs. A folder that is
gone, is a file, or may not be entered gives the home folder. For a folder of your own (not "current") the window says
so in a message with a Settings… button, once, until the folder opens again. A network disk that does not answer holds a new
tab up for 0.2 s at most, and only the first one: while it stays silent, the next ones open in the home folder at
once. A disk that answers, but slower than that, holds each new tab up for 0.2 s and still gives the home folder.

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

**What opens.** A file — in its default app, the one Finder would open it with, when that app is known to only show
files: an editor or IDE of the table below (the file opens at its line and column through the app's own command), or a
viewer — Preview, TextEdit, QuickTime Player, Console, Pages, Numbers, Keynote, Nova, BBEdit, CotEditor (`open -a`) —
and when its signature holds: the whole app intact, resources and nested frameworks included, and signed for its
bundle id: by Apple for Apple's own apps, by JetBrains or Microsoft for their IDEs and VS Code (their team ids are
checked), by a developer Apple knows (the App Store or a Developer ID) for the others. The check runs off the main
thread and takes up to a second for a large IDE. A file whose default app is Xcode opens through the system's `xed`,
which starts the Xcode chosen with `xcode-select`. Any other default app might run the file rather than show it (a
terminal runs a `.command`, Python Launcher a script, a browser the scripts of a page), and a program can print the
path of any file it wrote: then, as for a file without a default app, one that runs itself (an executable, `.command`,
`.jar`, `.pkg`, `.webloc` and the like) or a project an IDE would open whole with its tasks (`.code-workspace`,
`.iml`, `.sublime-project`, `.sln`, `.csproj`, `Package.swift`, `pom.xml`, `build.gradle`, `Cargo.toml`,
`CMakeLists.txt` and the like), the file opens in the editor of the `editor` setting (below). A folder is shown in
Finder (opening could start it: an `.app` is a folder); a URL opens in the browser for `http`, `https` and `mailto`; a
`file://` link is shown in Finder.

### Editor

A file without a default app that shows it opens with `editor`: a command line in which `{file}`, `{line}` and
`{column}` become the absolute path and the place the output gave (1 when it gave none); without `{file}` the path
goes last. A bare program name is found through the PATH of your login shell, as in a terminal; `~/` at the start is
the home folder. Without the setting the file opens in the default text editor of macOS, at its start.

The command of an editor goes on PATH when you install its command-line launcher (VS Code: "Shell Command: Install
'code' command in PATH"; JetBrains: Toolbox → Settings → Tools → Shell scripts). Without it, write the program inside
the app instead. Apps installed by JetBrains Toolbox live in `~/Applications`: `~/Applications/WebStorm.app/…`.

When one of these apps is the default app of a file, Ferma uses the program inside the app by itself.

| Editor | Command on PATH | Program inside the app |
|---|---|---|
| VS Code | `code -g {file}:{line}:{column}` | `"/Applications/Visual Studio Code.app/Contents/Resources/app/bin/code" -g {file}:{line}:{column}` |
| Cursor | `cursor -g {file}:{line}:{column}` | `/Applications/Cursor.app/Contents/Resources/app/bin/cursor -g {file}:{line}:{column}` |
| Zed | `zed {file}:{line}:{column}` | `/Applications/Zed.app/Contents/MacOS/cli {file}:{line}:{column}` |
| Sublime Text | `subl {file}:{line}:{column}` | `"/Applications/Sublime Text.app/Contents/SharedSupport/bin/subl" {file}:{line}:{column}` |
| IntelliJ IDEA | `idea --line {line} --column {column} {file}` | `"/Applications/IntelliJ IDEA.app/Contents/MacOS/idea" --line {line} --column {column} {file}` |
| IntelliJ IDEA Community | `idea --line {line} --column {column} {file}` | `"/Applications/IntelliJ IDEA CE.app/Contents/MacOS/idea" --line {line} --column {column} {file}` |
| WebStorm | `webstorm --line {line} --column {column} {file}` | `/Applications/WebStorm.app/Contents/MacOS/webstorm --line {line} --column {column} {file}` |
| GoLand | `goland --line {line} --column {column} {file}` | `/Applications/GoLand.app/Contents/MacOS/goland --line {line} --column {column} {file}` |
| PyCharm | `pycharm --line {line} --column {column} {file}` | `/Applications/PyCharm.app/Contents/MacOS/pycharm --line {line} --column {column} {file}` |
| RustRover | `rustrover --line {line} --column {column} {file}` | `/Applications/RustRover.app/Contents/MacOS/rustrover --line {line} --column {column} {file}` |
| CLion | `clion --line {line} --column {column} {file}` | `/Applications/CLion.app/Contents/MacOS/clion --line {line} --column {column} {file}` |
| PhpStorm | `phpstorm --line {line} --column {column} {file}` | `/Applications/PhpStorm.app/Contents/MacOS/phpstorm --line {line} --column {column} {file}` |
| RubyMine | `rubymine --line {line} --column {column} {file}` | `/Applications/RubyMine.app/Contents/MacOS/rubymine --line {line} --column {column} {file}` |
| Android Studio | `studio --line {line} --column {column} {file}` | `"/Applications/Android Studio.app/Contents/MacOS/studio" --line {line} --column {column} {file}` |
| Xcode | `xed -l {line} {file}` | `/usr/bin/xed -l {line} {file}` |
| TextMate | `mate -l {line}:{column} {file}` | `/Applications/TextMate.app/Contents/MacOS/mate -l {line}:{column} {file}` |
| BBEdit | `bbedit +{line} {file}` | — |

A path with spaces goes in quotes, as typed in Settings → Shell → "Editor for paths":
`"/Applications/Visual Studio Code.app/Contents/Resources/app/bin/code" -g {file}:{line}:{column}`. In
`config.toml` the inner quotes are escaped:

```toml
editor = "\"/Applications/Visual Studio Code.app/Contents/Resources/app/bin/code\" -g {file}:{line}:{column}"
```

Terminal editors (vim, Neovim, Helix) need a terminal to run in and cannot be the `editor` yet.

## Quick terminal

A window at an edge of the screen that a shortcut calls from any program, a full-screen one too, and hides again (FR-WIN-11,
FR-TAB-19). Off until you turn it on in Settings → Keyboard: the shortcut works in every program. By default it is ⌥ and the
key under Esc: ⌥§ on European keyboards, ⌥` on American ones.

![Settings → Keyboard: Quick Terminal on, its shortcut ⌥§, the edge, the size, the screen and Keep open](img/settings-quick.png)

- **One per Mac, with tabs of its own.** They go on while it is hidden. Move Tab to Quick Terminal and Move Tab to New Window
  take a tab there and back without interrupting its program.
- **It hides** when you press the shortcut again, and when the keyboard goes to another window. The Keep Open pin in its bar
  turns the second off.
- **Its size** is a percentage of the free part of the screen. Drag its edges to change it, or set it in Settings.
- **Ferma stays without windows** while it is on, or the shortcut would stop working. Cmd+Q quits.
- **Turned off,** it gives its tabs to the ordinary window used last. A typo in the file does not turn it off while Ferma works.
- **The shortcut** needs Cmd, Ctrl or Option (F1–F12 do without) and must not be taken by Ferma's menu, `[keys]` or macOS: the
  field says what has it. macOS does not say whether another program uses it. On a Japanese keyboard there is no key under
  Esc: set another shortcut.

## Pinned tabs

A pinned tab (right click → Pin Tab, ⌃⌘P) comes back after a quit with its history. It has no settings of its own: the limits
of `[history]` hold.

- **How much is kept.** No time limit; `cold_mb` a tab and `cold_total_mb` for all. Beyond a limit the oldest lines go, for the
  limit of all tabs those of ordinary tabs first. A tab says once that it is 90% full. Settings → History, Pinned tabs, shows
  the room taken.
- **Where.** `~/Library/Application Support/Ferma/pinned`. The files are readable by you only, not in Time Machine, and not
  encrypted by Ferma.
- **How to delete it.** Close the tab (Cmd+W asks), or erase the history and keep the tab: Cmd+K or `clear`. Unpin Tab keeps the
  history until the tab closes. With Ferma removed from the Mac, delete the folder yourself.
- **`disk = false`** is stronger than a pin: from then on no history of a tab goes to disk. What was saved before stays until
  the tab is closed or cleared; a tab pinned while it is `false` comes back without its history.
- **Programs do not come back.** An ordinary tab gets a new shell, a tab with a command of its own waits for Enter. A
  full-screen program (vim, an agent) leaves its last frame.

## Shell integration

A shell that prints OSC 133 marks lets Ferma tell its commands apart (FR-HIS-8, ADR-0016): Cmd+↑ and Cmd+↓ go to the
previous and next prompt, in the whole history; a bar in the left padding beside each prompt is grey while the
command runs, green when it ended well, red when it failed, and the pointer on it shows the exit code and how long the
command ran.

zsh of a new tab gets the marks by itself and reads your own `.zshenv`, `.zprofile`, `.zshrc` and `.zlogin` as always
(Ferma's own start for zsh is in `~/Library/Application Support/Ferma/shell-<version>`).
`shell_integration = false` (Settings → Shell) turns that off. fish 4 marks by itself: nothing to add. For bash, for
fish 3 (or fish 4.0.6 and later with `no-mark-prompt`), or for a shell on another machine (ssh) with `fermactl` on its PATH, add one
line to its startup file. The check for `fermactl` before it is for other terminals, where it is not on the PATH:

```sh
command -v fermactl >/dev/null && eval "$(fermactl shell-integration bash)"   # at the end of ~/.bashrc
command -v fermactl >/dev/null && eval "$(fermactl shell-integration zsh)"    # ~/.zshrc, when shell_integration = false
type -q fermactl; and fermactl shell-integration fish | source              # ~/.config/fish/config.fish; does nothing in fish 4 without no-mark-prompt
```

bash on macOS opens as a login shell and reads `~/.bash_profile`, not `~/.bashrc`: if `~/.bash_profile` does not
source `~/.bashrc`, put the line at the end of `~/.bash_profile`. The line makes an exported `PROMPT_COMMAND` not
exported: shells started from the tab would get our commands without our functions.

The integration also binds Option+← and Option+→ (FR-IN-12), which Ferma sends as Meta+B and Meta+F (`ESC b`,
`ESC f`), and Alt+← and Alt+→ that tmux and other full-screen programs hand on: the cursor goes to the start of the
word on its left and to the end of the word on its right. The emacs keymap only: in vi mode Option+← is Esc and then
B, as in vi. In zsh only spaces part words, so `~/projects/ferma` is one word; bash 4 and later go by the words of
the shell (spaces and `|`, `;`, `&`, `<`, `>`, brackets); bash 3.2 of macOS by those of readline, which stop at
`/` and `.` too. Meta+B and Meta+F typed with the left Option go the same way. A key you bound yourself stays
yours: the integration takes these keys only where nothing or a plain word motion is bound to them (bash 3.2 does
not show a `bind -x` of yours, and replaces it). Without the integration, and in fish, Python and other line
editors, Meta+B and Meta+F are their own word motions. Cmd+← and Cmd+→ need no integration: they are Ctrl+A and
Ctrl+E, the start and the end of the line.

The tooltip of a bar: "Done · 0.4 s", "Exit code 2 · 12.3 s", for a running command "Running · 1 min 01 s", how long
it has run so far. Under a minute the time is in seconds with tenths, then "2 min 05 s", past an hour "1 h 03 min".
The tooltip shows only over the bar and goes when the row moves from under the pointer. The code and the time do not
pass to a new `fermad` (`fermactl upgrade`): the bars of older commands keep their colour, and the tooltip is shorter,
"Done" or "Failed". The colours of the bars do not depend on the theme.

There is no bar beside a prompt still waiting for a command, nor after Enter on an empty line or Ctrl+C at the prompt:
such prompts ran nothing. `clear` and Ctrl+L erase the rows together with their marks. vim, htop, less and other
full-screen programs print no marks themselves, so their screen has no bars; the prompt the program was started from
stays grey and gets its result when the program exits. The mark is on the first row of the prompt: on the top one of a
two-line prompt. At the oldest command Cmd+↑ no longer moves the view; Cmd+↓ after the last one brings back the live
screen.

Limits (in detail: [ADR-0016](adr/0016-shell-integration.md)):

- a command that printed so much that its prompt went to the warm history while it ran stays grey and gets no result;
- in bash with a DEBUG trap of another program or of your own (`trap … DEBUG`) only prompts are marked, except with
  programs that wrap our trap, already there, into their own (starship in bash 3.2 loaded after the integration line). Such a trap also goes off on our commands
  at the end of `PROMPT_COMMAND`: a trap that writes `$BASH_COMMAND` into the title shows `_ferma_pass` at the prompt,
  and a command timer counts the time at the prompt; skipping our commands in the trap itself helps —
  `trap '[[ $BASH_COMMAND == _ferma_* ]] || timer_start' DEBUG`;
- in bash with `set -T` and starship 1.27 or older loaded after the integration line, empty lines and Ctrl+C get the
  result of the last command: starship runs our prompt commands inside a function of its own (the integration line
  at the very end of the file helps); `set -x` at the prompt prints the trace of our functions too, at every prompt
  and command;
- in bash in a session sent through `tee`: when only stdout goes through it (`exec > >(tee log)`), the result of a
  command now and then lands on the next row; when everything does (`exec > >(tee log) 2>&1`), a command with
  `> >(…) 2>&1` or `2> >(…)` gets the mark of the command start in its own pipe;
- in bash a command in a subshell, `( … )`, a compound command in the background (`{ …; } > f &`, `coproc`) and a function defined at the command line (`f() { …; }`) get no bar; a
  signal trap of the user (`trap … WINCH`, `USR1`) that goes off at the prompt makes the next empty line a "command
  that went well", and so does `${ …; }` or `${| …; }` in PS1 in bash 5.3; in bash 3.2 the DEBUG trap spoils `PIPESTATUS` (as bash-preexec's does): after `false | true` it is
  `[0]`, not `[1 0]`; prompt commands after our line (the pipestatus module of starship and the like) see, in any bash,
  the `PIPESTATUS` of our line, not of the typed command: we hand `$?` on, but `PIPESTATUS` cannot be handed on; after a
  file that loads bash-preexec is sourced again, bash-preexec itself stops working, and where it works through the DEBUG
  trap (bash before 5.3, or bash-preexec 0.6 and older) only prompts stay marked; `PROMPT_COMMAND` set anew at the command line takes our commands out: that command gets no result, and only
  prompts are marked after it, or none at all if the new command sets PS1 itself (`__git_ps1` with two arguments)
  (sourcing the file with the integration line again helps); a `PROMPT_COMMAND` made read-only (`readonly`, as audit
  settings have it) before the integration line is left alone: only prompts are marked, and none at all if `PS1` is read-only too; in bash 3.2 a key bound with
  `bind -x` looks like a command to the trap: the empty line after it gets "Done";
- in bash with starship or another command that sets PS1 after ours, one prompt can stay unmarked: the one where
  bash-preexec installs itself or a prompt command was added after the integration line; the next ones are marked.
  When the startup file adds a prompt command after the integration line (direnv does, and so does the
  common `PROMPT_COMMAND="history -a; $PROMPT_COMMAND"`), that is the first
  prompt of every new tab: the first command there gets no result;
- a zsh theme that empties `precmd_functions` takes the marks away too; a `ZDOTDIR` set in `/etc/zshenv` turns off
  Ferma's marks for zsh. Either way the zsh line at the end of your own `.zshrc` helps.

## Shortcuts

Every shortcut and mouse action: [hotkeys.md](hotkeys.md).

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
`paste`, `select_all`, `bigger`, `smaller`, `reset_font`, `settings`, `move_tab_to_new_window`, `merge_windows`, `reopen_closed_tab`, `pin_tab`, `copy_last_output`, `find`,
`find_next`, `find_previous`, `command_palette`, `quick_open`, `none`,
`text:…`.
