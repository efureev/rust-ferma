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

## Editor

Cmd+click on a path in the output (FR-IN-11) runs `editor`: a command line in which `{file}`, `{line}` and
`{column}` become the absolute path and the place the output gave (1 when it gave none); without `{file}` the path
goes last. A bare program name is found through the PATH of your login shell, as in a terminal; `~/` is the home
folder. Without the setting the file opens in the default text editor of macOS, at its start.

| Editor | `editor` |
|---|---|
| VS Code, Cursor | `code -g {file}:{line}:{column}`, `cursor -g {file}:{line}:{column}` |
| Zed | `zed {file}:{line}:{column}` |
| Sublime Text | `subl {file}:{line}:{column}` |
| JetBrains IDEs | `idea --line {line} --column {column} {file}` |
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
