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
| Cmd+W | Close the tab; asks first when something runs in it, and always for a pinned one: its history is deleted with it | `close_tab` |
| Shift+Cmd+T | Reopen the last tab closed in this window: its command in its folder, in its place (Shell → Reopen Closed Tab) | `reopen_closed_tab` |
| Ctrl+Cmd+P | Pin the tab, or unpin it: a pinned one comes back with its history after a quit (Shell → Pin Tab) | `pin_tab` |
| Cmd+Option+→, Cmd+Shift+] (Cmd+}) | Next tab, to the right; after the last one the first | `next_tab` |
| Cmd+Option+←, Cmd+Shift+[ (Cmd+{) | Previous tab, to the left; before the first one the last | `previous_tab` |
| Cmd+1 … Cmd+8 | The tab with this number | `tab_1` … `tab_8` |
| Cmd+9 | The last tab | `tab_9` |
| Cmd+J | The next session that needs an answer, then one waiting for input | `next_waiting` |
| Cmd+/ | The command palette ([below](#command-palette)); again closes it | `command_palette` |
| Cmd+P | The tabs of every window: what each does, where, the agent's model and context, CPU and memory; Enter goes there | `quick_open` |
| — | Window → Move Tab to New Window | `move_tab_to_new_window` |
| — | Window → Merge All Windows | `merge_windows` |
| ⌥ + the key under Esc (⌥§ or ⌥`), in any program | Show the quick terminal; again hides it. When it is on the screen without the keyboard, it takes the keyboard. Turned on and changed in Settings → Keyboard; the same as Window → Quick Terminal (FR-WIN-11) | — |
| Cmd+Ctrl+F | Full screen and back | — |
| — | Ferma → Check for Updates… | — |
| Cmd+, | Settings | `settings` |
| Esc, in the Settings window | Closes it, as Cmd+W does; a list, a question and the field that waits for a shortcut close first | — |
| Cmd+H | Hide Ferma; while the quick terminal has the keyboard, only that | — |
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
| Cmd+F | Find in the whole history ([the find bar](#find-bar)); again: back into the bar | `find` |
| Cmd+G | To the next match, older | `find_next` |
| Cmd+Shift+G | To the previous match, newer | `find_previous` |
| Cmd+K | Clear the screen and the history | `clear_history` |
| Cmd+= | Bigger font | `bigger` |
| Cmd+- | Smaller font | `smaller` |
| Cmd+0 | The font size of the settings | `reset_font` |

## Editing

| Shortcut | What it does | `[keys]` action |
|---|---|---|
| Cmd+C | Copy the selection | `copy` |
| Shift+Cmd+C | Copy the output of the last command that ended (OSC 133 marks), or the agent's last answer when that came later (Edit → Copy Last Command Output) | `copy_last_output` |
| Cmd+V | Paste; a long paste goes to the program in pieces | `paste` |
| Cmd+A | Select all | `select_all` |
| Cmd+X, Cmd+Z, Cmd+Shift+Z | Cut, undo, redo — in the fields of the Settings window | — |

## Command palette

Cmd+/ opens it over the terminal, Cmd+P at the list of tabs; also Window → Commands… and the first item of the menu
beside "+" (FR-WIN-7). An empty field lists the commands without a shortcut of their own, the settings in one row and
the tabs of every window; typing finds every command, with its shortcut beside it.

| Key or action | What it does |
|---|---|
| Typing, Cmd+V | The query: the list follows it, the best match first |
| ↑, ↓, Ctrl+P, Ctrl+N | Choose a row |
| Tab | The chosen row's name into the field ("Settings: …" opens into the panes) |
| Enter, a click on a row | Run the chosen row; the palette closes (Go to Tab… opens the list of tabs in it instead). A session in the background comes into this window |
| Option+Enter, Cmd+Enter | New Tab in Folder…: a window in the folder chosen; Claude Code in it |
| Backspace, Option+Backspace | Erase a character, a word; in the empty field of the list of tabs or New Tab in Folder… opened from the commands, back to them |
| Cmd+Backspace | Clear the query |
| Esc, a click outside | Close the palette |
| Cmd+/ | Close the list of commands; over the tabs (Cmd+P), switch to the commands |
| Cmd+P | Close the list of tabs; over the commands, switch to the tabs |
| Another Cmd shortcut | Close the palette and do what the shortcut does |
| The wheel over it | Choose a row up or down |

## Find bar

Cmd+F opens it at the right of the top row; it searches the whole history of the tab, the cold tier included
(FR-HIS-6). Without a capital letter the case does not matter; with one it matches as typed.

| Key or action | What it does |
|---|---|
| Typing, Cmd+V | The query: the search runs as you type, the view goes to the nearest match, the bar says "3 of 120" |
| Enter, Cmd+G | The next match, older |
| Shift+Enter, Cmd+Shift+G | The previous match, newer |
| Backspace, Option+Backspace | Erase a character, a word |
| Cmd+Backspace | Clear the query |
| Esc | Close the bar, its marks go; Cmd+F opens it again with the last query |
| Click ↑, ↓ | The older, the newer match |
| Click × | Close the bar |
| Click in the terminal | Typing goes to the program again, the marks stay; Cmd+F or a click on the bar brings it back |

## Input to the program

| Shortcut | What it does |
|---|---|
| Option | The left Option works as Meta (`option_as_meta`: `left`, `right`, `both`, `none`); the other types special characters |
| Cmd+←, Cmd+→ | To the start and the end of the line typed (Ctrl+A, Ctrl+E); Home and End in vim, less and other full-screen programs |
| Option+←, Option+→ | A word left and right, either Option (Meta+B, Meta+F); in zsh words parted by spaces ([shell integration](settings.md#shell-integration)); Alt+arrows in full-screen programs |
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
| Right click, Ctrl+click | A menu: Copy, Paste, the link or the path under the pointer, Find, Copy Last Command Output, Select All, Commands…; with nothing selected it takes the word under the pointer. When the program reads the mouse: Shift+right click |
| Pointer on a bar in the left padding | The exit code and the time of the command |
| A folder dropped on the Dock icon | A tab in it, in the window in front (Open With → Ferma too) |
| Finder: right click → Services → New Ferma Tab Here / New Ferma Window Here | A tab or a window in that folder (a file: its folder); a shortcut for it in System Settings → Keyboard → Keyboard Shortcuts → Services |

## Messages

| Action | What it does |
|---|---|
| Cmd+. | Close the message in front (not "fermad has stopped") |
| Click its ×, its button | Close it, do what the button says |

## Window for text (What's New)

| Shortcut | What it does |
|---|---|
| Esc, Cmd+W, Cmd+Q | Close this window; Ferma goes on |
| Enter | The main button (Update; Try Again after an error) |
| Cmd+C, Cmd+A | Copy the selection, select all the text |

## Session line

| Action | What it does |
|---|---|
| Click the folder | Show it in Finder |
| Right click | Copy Path, Show in Finder |

## Tab bar

| Action | What it does |
|---|---|
| Click a tab | Go to it |
| Drag a tab | Reorder: the tab is lifted and follows the pointer (the window's only tab stays) |
| Drag a tab out of the window | Its copy follows the pointer; let go over another window, it goes there, elsewhere a new window (not for the window's only tab) |
| Right click, Ctrl+click a tab | The menu of that tab: Pin Tab, Rename…, Mute Tab, Continue Conversation, Save History to File… and more; it does not switch to the tab |
| Click the pin of a pinned tab | Unpin it (the message offers Pin Again) |
| Double click a tab | Rename: Enter keeps, Esc cancels, an empty name brings back the old one |
| Click + | New tab |
| Click the chevron beside + | New Tab, New Window |
| Click the button of all sessions (left of the tabs) | Every session of every window; a choice shows it |
| Click +N (tabs that do not fit) | The window's tabs; a choice shows it |
| Drag the empty bar | Move the window |
| Double click the empty bar | What System Settings say of a title bar: zoom, minimize or nothing |
| ✕ on a tab | Close |
| Click the Keep Open pin on the right (quick terminal) | Do not hide it when the keyboard goes to another window; again: hide it as before |
| Drag the edge of the quick terminal opposite the wall, or a side one | Change its size: it is written to the settings |
| Click the "… in background" chip | The sessions of hidden windows; Open Here moves a session to this window |
| Click the mark of the account's limit ("5h 74%") | The list of tabs, as Cmd+P: the limits, and the model and context of each agent (FR-AG-13) |
| Reply, Decline, Open Tab in a macOS notification of an agent | A text to the agent after its turn; Esc to its request; its tab, as a click on the notification does (FR-AG-14) |
