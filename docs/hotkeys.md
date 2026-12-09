# Shortcuts

**English** · [Русский](hotkeys.ru.md)

Every shortcut and mouse action of Ferma. A key is the one in that place on a US keyboard, so shortcuts work in any
layout. A shortcut with an action in the "`[keys]` action" column can be reassigned or turned off in `config.toml`
([settings.md](settings.md), "Shortcuts").

## Windows and tabs

| Shortcut | What it does | `[keys]` action |
|---|---|---|
| Cmd+N | New window | `new_window` |
| Cmd+T | New tab | `new_tab` |
| Cmd+W | Close the tab; asks first when something runs in it | `close_tab` |
| Cmd+Shift+] (Cmd+}) | Next tab | `next_tab` |
| Cmd+Shift+[ (Cmd+{) | Previous tab | `previous_tab` |
| Cmd+1 … Cmd+8 | The tab with this number | `tab_1` … `tab_8` |
| Cmd+9 | The last tab | `tab_9` |
| Cmd+J | The next session waiting for input | `next_waiting` |
| — | Window → Move Tab to New Window | `move_tab_to_new_window` |
| — | Window → Merge All Windows | `merge_windows` |
| Cmd+Ctrl+F | Full screen and back | — |
| Cmd+, | Settings | `settings` |
| Cmd+H | Hide Ferma | — |
| Cmd+Q | Quit; asks first when something runs in the sessions | — |

## Screen and history

| Shortcut | What it does | `[keys]` action |
|---|---|---|
| Cmd+↑ | To the previous command: its prompt comes to the top row of the window (needs [command marks](settings.md#shell-integration)) | — |
| Cmd+↓ | To the next command; after the last one the view follows the output again | — |
| Shift+PageUp, Shift+PageDown | History a page up and down; in a full-screen program the keys go to it | — |
| Shift+Home, Shift+End | To the start of the history and back to the output; in a full-screen program the keys go to it | — |
| Cmd+PageUp, Cmd+PageDown | History a page up and down, always | — |
| Cmd+Home, Cmd+End | To the start of the history and back to the output, always | — |
| Wheel, trackpad | Scroll the history; a full-screen program without mouse support gets up and down arrows | — |
| Cmd+K | Clear the screen and the history | `clear_history` |
| Cmd+= | Bigger font | `bigger` |
| Cmd+- | Smaller font | `smaller` |
| Cmd+0 | The font size of the settings | `reset_font` |

## Editing

| Shortcut | What it does | `[keys]` action |
|---|---|---|
| Cmd+C | Copy the selection | `copy` |
| Cmd+V | Paste; a long paste goes to the program in pieces | `paste` |
| Cmd+A | Select all | `select_all` |
| Cmd+X, Cmd+Z, Cmd+Shift+Z | Cut, undo, redo — in the fields of the Settings window | — |

## Input to the program

| Shortcut | What it does |
|---|---|
| Option | The left Option works as Meta (`option_as_meta`: `left`, `right`, `both`, `none`); the other types special characters |
| Ctrl+letter | The control code in any layout: Ctrl+С on the Russian layout is Ctrl+C |
| Ctrl+C | Also stops a paste that has not finished |
| Any key | Closes a message at the bottom of the window, unless it has buttons |

## Mouse

| Action | What it does |
|---|---|
| Drag | Select text |
| Double click | Select a word |
| Triple click | Select a line |
| Option+drag | Select a rectangle |
| Shift+click, Shift+drag | Select even when the program reads the mouse |
| Cmd+click | Open a link or a path ([settings.md](settings.md), "Links and paths") |
| Pointer on a bar in the left padding | The exit code and the time of the command |

## Tab bar

| Action | What it does |
|---|---|
| Click a tab | Go to it |
| Drag a tab | Reorder |
| Double click a tab | Rename: Enter keeps, Esc cancels, an empty name brings back the old one |
| Double click an empty place | New tab |
| ✕ on a tab | Close |
| Click the "… in background" chip | The sessions of hidden windows; Open Here moves a session to this window |
