# The quick terminal — specification

**English** · [Русский](quick-terminal.ru.md)

Status: approved by the owner on 2026-12-22, with all the decisions of section 14. The requirements are in docs/tz.md (section 11
says which). Code comes after the acceptance tests of section 12.

## 1. What the user gets

Press `⌥` and the key under Esc in any program: a terminal window appears at the edge of the screen. Press again: it hides, and
you are where you were. The programs in it go on.

![The quick terminal over another program](../img/quick-terminal.png)

### In short: questions and answers

| Question | Answer | More |
|---|---|---|
| Is it a program of its own? | No, one more window of Ferma. There is no second icon in the Dock | 6.1 |
| Does it have tabs? | Yes, its own and as many as you like, with everything ordinary ones can do | 5.4 |
| Ferma has no windows: what appears? | Only the quick terminal, over the desktop or another program. No ordinary window opens | 5.7 |
| Where does it slide from? | The top, the bottom, the left or the right: a setting | 4.1 |
| How is history kept? | As for ordinary tabs: written while the window is hidden too, gone with the tab | 5.5 |
| Can a tab be pinned? | Yes. After a quit and a restart of the Mac it comes back here with its history | 5.6 |
| Is it the same one for every window and screen? | Yes, one for the whole Mac: the same tabs wherever you call it | 5.8 |

## 2. What was checked

### 2.1 How others do it

| | Ghostty | iTerm2 | Ferma |
|---|---|---|---|
| How many | One | One per profile | One |
| Tabs | [None](https://github.com/ghostty-org/ghostty/discussions/7331): they are the system's and need a title bar | As in an ordinary window | Yes: the tab bar is our own (ADR-0020) |
| Edge | [Top, bottom, left, right, center](https://man.archlinux.org/man/ghostty.5.en.txt); a change needs a restart | [Any edge, size in percent](https://iterm2.com/documentation-preferences-profiles-window.html) | Four edges; a change works at once |
| Key | None by default; needs [Accessibility](https://ghostty.org/docs/config/keybind) | The user chooses | `⌥` + under Esc, no permissions |
| Stay when the keyboard goes | A setting | [A setting and a menu item](https://iterm2.com/documentation-hotkey.html) | A setting and a pin in the window itself |

### 2.2 A probe on AppKit

A draft program, macOS 27.2.1, one screen, 2026-12-22. A panel that does not activate (`NSPanel`, `nonactivatingPanel`) of an
ordinary program with an icon in the Dock:

| Question | Answer |
|---|---|
| Does it take the keyboard over another program | Yes, in 1 ms (9 ms with Ferma hidden); the other program stays in front, the menu bar is its |
| Do typing and shortcuts of Ferma's menu (Cmd+V) arrive | Yes |
| How soon an empty panel is on the screen | 34 and 42 ms |
| Does it appear when Ferma is hidden with Cmd+H | Yes, and the other windows stay hidden |
| What happens once it is gone | Ferma is not active, the program before is in front; nothing had to be switched |
| Can `NSApp.isActive` be trusted | No: it says yes while the panel has the keyboard, though another program is in front |

**Not checked:** over a program in full screen, on two screens, in Stage Manager, a sheet with a question on such a panel, whether
the key arrives while Ferma waits for the answer to a question. For the first, iTerm2 and Ghostty use the same panel. This is the
first step of the work (section 13): if it does not hold, the specification changes before the main code.

## 3. Scenarios

| ID | Scenario | What happens |
|---|---|---|
| Q-1 | Reading a document, one command needed | Key, command, key: the document is in its place, its cursor too |
| Q-2 | Claude fills an ordinary window of Ferma on the whole screen | The key shows the quick terminal over it; after the second press the same tab with Claude is there |
| Q-3 | Started a build and hid the window | The build goes on; the next call shows all it printed |
| Q-4 | An agent in the hidden window asks a question | A notification, as from any tab (FR-AG-5); a click shows the quick terminal with this tab |
| Q-5 | The work takes longer | Move Tab to New Window: the tab goes to an ordinary window with its program |
| Q-6 | The same tabs are needed every day | Pin Tab: after a restart of the Mac they are in the quick terminal, with their history |
| Q-7 | Copying commands from a browser by hand | The Keep Open pin: the window stays while you type in another program |

## 4. Look

### 4.1 Place and size

![The four edges](../img/quick-edges.png)

- **Edge** — the top (the default), the bottom, the left, the right. The window is against the edge, in the middle of that side.
- **Size — in percent of the free part of the screen,** without the menu bar and the Dock: 80% along the edge and 45% deep. So it
  looks the same on a large and a small screen. The smallest size is that of an ordinary window (320 × 160 pt).
- **With the mouse:** the side away from the wall changes the depth, the two others the length, both at once, so that the window
  stays in the middle. Let go, and the size is written to the settings. It is kept nowhere else: `fermad` is not told the frame of
  this window.
- The window neither covers nor hides the menu bar and the Dock. In a full-screen program, which has neither, it starts at the edge
  of the screen, and on a MacBook with a notch below the notch. Kept open, it takes the place anew when the user goes from such a
  program to the desktop or back.
- The corners at the wall are square, the others round (12 pt); at a length of 100% all are square.
- Dragging the tab bar does not move the window, it does not go into the Dock or to full screen; there are no window buttons. Nor is
  there room for them at the left: the tabs start at the edge.

### 4.2 Appearing

- It slides from its edge in 140 ms. With Reduce Motion it is in its place at once.
- **It hides at once, without motion.** The program before has the keyboard right away, and what is typed next goes there and not
  into the shell.
- The motion does not leave its screen: a second display may stand above, and the window must not flash there. Nor does it show
  through under the menu bar. For this the window itself stands still, and the layer with its content moves inside it.
- **The first thing seen is the current screen.** The frame is drawn before the window appears: old content does not flash. If
  `fermad` has not sent the screen within 100 ms, the window appears with the background of the theme and the tab bar, and the
  screen follows as it comes.

### 4.3 The tab bar and the session line

Those of an ordinary window. At the right, before the button of all sessions, is the **Keep Open** pin, with its words while there is
room. Pressed, the window does not hide when it loses the keyboard; the state is kept in the settings. The quick terminal has no chip
of background sessions (FR-TAB-13).

## 5. Behaviour

### 5.1 The key

| The window now | Pressed |
|---|---|
| Hidden | Appears, with the keyboard |
| On the screen, with the keyboard | Hides |
| On the screen (Keep Open, or a sheet with a question is open), the keyboard is with another program or another window of Ferma | Gets the keyboard; if the screen it belongs on (5.8) is another, it moves there first |
| Still sliding in | Hides. The outcome follows the number of presses |
| First press, the shell is still starting | Hides; the tab stays, there will be no second one |

- The window has the keyboard at once, before its first frame. What is typed before that goes to the active tab: to a new one as soon
  as there is one.
  - A tab that waits for Enter to start its command (FR-SES-12) gets nothing typed blind: `ls⏎` must not start somebody's
    `deploy.sh`.
  - No more than 4 KiB waits for a tab to open; what is over is dropped, and so is all of it when the window was hidden, the shell did
    not start or the connection broke.
- Holding the key down is one press.
- The same action without the key: Window → Quick Terminal and a command of the palette. They are there while the quick terminal is
  on.

### 5.2 What else hides it

| Event | Keep Open off | On |
|---|---|---|
| The keyboard went to another program or another window of Ferma | Hides | Stays |
| Another desktop (Space) was chosen | Hides | Stays and is seen there too |
| Cmd+H while it has the keyboard | Only it hides | The same |
| Its last tab was closed | Hides; the next call opens a new shell | The same |
| Esc | Goes to the program: agents and vim need it | The same |
| A question about closing, a save sheet, a menu, the window of an input method or of emoji | Stays: they are parts of it. With a sheet it stays even if you go to another program | The same |
| Cmd+Q, Keep in Background | Hides with all windows; tabs with work stay in it | The same |

A file is dragged into it from Finder with Keep Open on: a click in Finder takes the keyboard.

While the window is coming (240 ms) it may lose the keyboard without the user: with a second screen macOS gives it late to the window
of Ferma that was active there. The window undoes such a loss once and does not hide. After a click on a notification this lasts a
second: macOS itself brings Ferma to the front, with another of its windows, and may change the desktop.

### 5.3 Where the keyboard goes back

Where it was: to the other program, or to the window and tab of Ferma that were in front. Ferma does not come to the front when the
quick terminal is shown, so there is nothing to give back.

The exception is a click on a notification: macOS itself brings Ferma to the front. If ordinary windows of Ferma are on the screen,
the keyboard is theirs after hiding. If not, Ferma gives way (`NSApp.hide`), and the program before comes to the front.

The quick terminal never shows itself: neither the output of a program, nor a question of an agent, nor BEL calls it. Only the key,
the menu, the palette, a click on a notification, its tab chosen in the list of sessions, and `fermactl focus`.

### 5.4 Tabs

Everything the tabs of an ordinary window have works here too: Cmd+T, Cmd+1…9, Cmd+J, search, the palette, the menu of a tab, the
statuses of agents. The differences:

| What | How |
|---|---|
| The folder of the first tab | As for a new window (New windows open in, FR-TAB-14); of the next ones as for new tabs |
| Move Tab to New Window; a tab pulled out with the mouse | Into an ordinary window, the program is not interrupted. Here this works with the only tab too: the quick terminal then hides |
| Move Tab to Quick Terminal; a tab dropped on its bar with the mouse | An item of the menu of a tab of an ordinary window and of the palette, while the quick terminal is on. The tab moves, the quick terminal appears with it. The only tab of an ordinary window is moved by the menu item alone; the emptied window closes by the usual rules |
| Merge All Windows | Does not concern it: neither its tabs, nor into it. Called from it, the command gathers into the ordinary window used last |
| Keep Tab in Background | As in an ordinary window: the tab goes to the background, into a hidden ordinary window |
| Go to Tab… (Cmd+P), the button of all sessions | Its tabs are marked “in quick terminal”; Enter shows the quick terminal with this tab and does not move it |
| The Dock icon, the menus of the Dock and the menu bar | Count and show its sessions, as all others |
| The chip of background sessions (FR-TAB-13) | Does not count it: it is hidden almost always, and the chip would be lit for no reason |
| Cmd+N in it | An ordinary window; Ferma comes to the front, the quick terminal hides |
| `fermactl new`; the folder “same as current” | In it and from it, if it is on the screen and was used last. Otherwise the ordinary window used last: calling the quick terminal does not change which one that is |
| Finder → New Ferma Tab Here, a folder on the Dock icon | Always an ordinary window (FR-WIN-8) |

### 5.5 History

| What was done | The history of the tab |
|---|---|
| Hid the window, called it again | In its place; all that was printed meanwhile is written |
| Cmd+W, `exit`, closed the tab | Deleted with it, as for an ordinary one (FR-HIS-5) |
| Cmd+Q, log out, restart of the Mac | Deleted; pinned tabs keep it (5.6) |
| An update of Ferma | Stays, the programs go on (FR-SES-10); the window is hidden after the update |
| Moved the tab to an ordinary window or back | Goes with it |

The limits and the storage are the common ones, section `[history]`. The quick terminal has no history files of its own.

### 5.6 Pinned tabs

- Pin Tab works as in an ordinary window (FR-TAB-15): at the left, a pin in place of the close button, Cmd+W asks.
- After Cmd+Q, a restart of the Mac or a crash a pinned tab comes back **to the quick terminal**. It does not appear by itself at
  start, and the shell of the tab starts when the tab is shown (FR-SES-12).
- Pinned tabs of an ordinary window that closes do not move here: they go to another ordinary window or wait in their own (5.7).
- The quick terminal was turned off in the settings: its tabs, pinned or not, go to an ordinary window (5.9).

### 5.7 With no ordinary windows

Only a running Ferma hears the key, and today it quits with its last session (FR-WIN-3). So with the quick terminal on the rule is
another: **only Cmd+Q quits Ferma** (and Quit in the Dock, and logging out).

| What was done | Quick terminal off (as now) | On |
|---|---|---|
| Closed the last tab, or the last ordinary window with the red button | Ferma quits | No window, Ferma is in the Dock; the tabs of the quick terminal are untouched |
| Closed the last tab of the quick terminal, no ordinary windows | — | It hides, Ferma is in the Dock |
| Clicked the Dock icon or pressed Cmd+N, no ordinary windows on the screen | The window left in the background comes back | The same, and if there is none, a new window. This does not call the quick terminal |
| Cmd+Q | Ends all sessions; asks if work runs in them | The same, the sessions of the quick terminal count with all others |
| Started Ferma, only the quick terminal has pinned tabs | — | An ordinary window opens with a new shell; the quick terminal waits for the key |

The quick terminal does not count as a second window: next to it an ordinary window is still the last one. The pinned tabs of an
ordinary window closed this way stay in it, sleep and come back with it on a click in the Dock or Cmd+N.

While Ferma is not running, the key does nothing. Starting at login is a task of its own (section 15).

### 5.8 Screens, desktops, full screen

- **Which screen.** The one with the pointer (the default) or the one with the keyboard: the Opens on setting.
- **One for all.** On another screen, another desktop or over a full-screen program the same window appears with the same tabs. On a
  screen of another size the text is laid out again (FR-VT-13), and the program learns the new size, as when a window is resized.
- Over a full-screen program the window appears in that program's own desktop, without going to another.
- The screen it is on was disconnected: the window hides; the next call shows it on one that is left.
- It is not in Cmd+` nor in the list of windows of the Window menu.

### 5.9 Settings

![Settings → Keyboard](../img/quick-settings.png)

```toml
[quick_terminal]
enabled = false             # the key works in every program, so the user turns it on
shortcut = "alt+below_esc"  # written as in [keys]; below_esc is the key under Esc
edge = "top"                # "top", "bottom", "left", "right"
length = 80                 # % along the edge, 20–100
depth = 45                  # % into the screen, 20–100
screen = "pointer"          # "pointer": where the pointer is, "keyboard": where the keyboard is
keep_open = false           # true: do not hide when the keyboard goes to another window
```

- In Settings `length` and `depth` are called Width and Height; for the left and the right edge they change places.
- Everything works at once (FR-CFG-3): a window on the screen moves to its new edge.
- **Turned off.** The key goes back to the system. The tabs of the quick terminal, all together, go to the ordinary window used last;
  if no ordinary window is on the screen, it is shown, from the Dock too. The keyboard stays with Settings. The programs are not
  interrupted. Turning it off does not itself quit Ferma.
- **A typo in the file turns nothing off while Ferma runs.** An `enabled` that was read always counts, whatever other mistakes the
  file has. The value before stays if the value is wrong, if there is no file, or if the key is not in the file and there are
  warnings: the mistake may be in its name or in the name of the section (the limits of history are protected the same way). The
  other keys follow FR-CFG-1.
- **A typo at start** — the quick terminal is off, its pinned tabs are in an ordinary window, a warning names the line of the file.
  Once it is corrected, Move Tab to Quick Terminal brings the tabs back.

### 5.10 The default key and changing it

`⌥` + the key under Esc: `⌥§` on European keyboards, `` ⌥` `` on American ones. It is chosen by place, so it does not depend on the
layout.

| Why not another | |
|---|---|
| `` ⌃` `` | Opens the terminal of VS Code |
| `⌥Space` | Types a no-break space; often taken by launchers |
| `⌃Space`, `⌘Space`, `` ⌘` `` | The system's: input source, Spotlight, next window |
| Ctrl or Cmd pressed twice | Needs to listen to the whole keyboard, and that needs a permission |

**The price:** on an American keyboard `` ⌥` `` puts an accent on a letter (à, è). One more reason not to turn the key on unasked.

- **Changing it:** a click in the field in Settings, then the new keys. Esc cancels. While the field waits, the key before does not
  act.
- **Not accepted:** keys without Cmd, Ctrl and Option (except F1–F12); taken by Ferma's menu or `[keys]`; taken by a macOS shortcut
  that is on. The field says by what: “⌘T is New Tab in Ferma”, “⌃Space is used by macOS”.
- **Whether another program has it** macOS does not say. In a probe any combination could be registered, even `` ⌘` ``.
- **macOS refused** (in 15.0–15.1 combinations with Option alone were
  [forbidden](https://developer.apple.com/forums/thread/763878), since 15.2 they are allowed again): the reason is under the field, and
  at start on a card with a Settings… button. The menu and the palette work without the key.
- **The kind of keyboard does not matter.** The key under Esc has two codes: 10 on European keyboards and 50 on American ones.
  `below_esc` takes both, so it works on any that is connected, and there is no need to watch them change. The price: on a European
  keyboard code 50 is the key to the right of the left Shift, and `⌥` with it calls the quick terminal too. Whoever minds changes the
  keys. The field in Settings shows the sign of the keyboard typed on last.
- **Japanese (JIS):** there is no key in this place. When turned on, the field waits for keys at once.
- Ferma gets only its own combination from macOS. It sees no other presses in other programs and asks for no permissions.

### 5.11 Messages

| When | What |
|---|---|
| First shown, once per user | A card: “Press ⌥§ again to hide this window. Programs in it go on.” Goes by itself |
| `fermad` does not run | It is started, as when Ferma starts |
| `fermad` does not answer, the shell did not start | The window appears all the same, stays on the screen and shows the usual card about it: silence after the key is worse than an error |
| macOS did not give the key | A card with a Settings… button (5.10) |

## 6. Construction

### 6.1 The ways there were

| Way | For | Against |
|---|---|---|
| **A. One more window of `ferma` with its own tab group (chosen)** | Almost all of it exists: a tab group per window (ADR-0013), a hidden window without frames (FR-TAB-13), moving tabs | Ferma has to stay running |
| B. A program of its own next to `ferma` | Works without Ferma too | A second client with its own memory and settings; a tab cannot be dragged between programs |
| C. The key shows an ordinary window of Ferma | Almost no code | Moves and raises the windows of the work; an ordinary window cannot be shown over a full-screen program |

### 6.2 The window (`ferma-app`)

- **Panel:** an `NSPanel` without a title, `nonactivatingPanel`; `hidesOnDeactivate` and `canHide` are off, or it would be hidden with
  Ferma. Level `floating`: above windows, below the window of an input method and the menu bar. `canJoinAllSpaces`,
  `fullScreenAuxiliary`, `ignoresCycle`.
- **Key:** `RegisterEventHotKey` of Carbon, declared in the platform layer; no new crates. Registered after the first frame of an
  ordinary window, so it does not slow the start down.
- **When it is made.** At the first call or when a tab is moved there; hidden, if `fermad` already has tabs of the quick terminal
  (after an update, after a start with pinned ones): otherwise nobody would show their notifications. Until then a quick terminal that
  is on has no window, no thread and no connection.
- **It lives** until Ferma quits or the setting is turned off. It hides with `Detach`, as a window in the background.
- **Ferma being active.** An ordinary window activates Ferma when shown, the quick terminal does not. `NSApp.isActive` cannot decide
  this (2.2). What Ferma does on coming to the front — reading the settings file again, the hourly check for updates (FR-UPD-1) — is
  done when the quick terminal is shown too.
- **There is always at least one ordinary window,** maybe empty and hidden: today too the last window is not destroyed but hidden. It
  owns Settings and the messages for which no window is on the screen. The quick terminal owns nothing of the kind, so it can be taken
  away at any moment.
- **Questions.** Today a question of Ferma is a window of its own that stops all others (`runModal`). In the quick terminal questions
  and file pickers are sheets on the window itself: a separate window would open in the wrong desktop.
  - A sheet is used only while the quick terminal has the keyboard. Other questions are as now: they stop all windows of Ferma, the
    quick terminal too. The key then brings the question itself to the front.
  - **The sheet is cancelled,** as with its Cancel button, if the window was hidden or another question came: Cmd+Q, a tab closed in
    an ordinary window. So a question is never out of sight and never holds up the others. If the keyboard is not with the quick
    terminal then and Keep Open is off, it hides. A sheet does not stand in the way of logging out or an update
    (`preventsApplicationTerminationWhenModal` is off).

### 6.3 `fermad` and the protocol

- **A tab group is marked** as the quick terminal, one per `fermad`.
- **Whether it is on is decided by `ferma`, once for all.** `fermad` does not read this key from the file: two readers of one file
  would come apart after a crash, and tabs would be left without a window. Only ordinary windows tell the value, `Quick { on }`: at
  start before they bind to a group, after a broken connection after that, and when the setting changes, the window used last. Until one
  of them has spoken, `QuickAttach` turns it on.
  - `on: true` — `NoSessions` is not sent (5.7).
  - `on: false` — one step: the tabs of the marked group go to the group of this connection, the mark is taken off, the lists are sent.
    If the connection has no group yet (at start), only the mark is taken off, and the group opens as an ordinary window with the rest.
  - An ordinary window that was hidden and got tabs is shown after this and over the same connection: otherwise it would find an empty
    group and start a shell too many.
- **Protocol 35.**
  - `QuickAttach { adopt, cols, rows, hidden }`: show the group of the quick terminal, or make it if there is none; `adopt` takes a tab;
    `hidden` only binds, without frames and without a new shell. After a broken connection the window binds with it too, not by number.
  - `QuickGone`: this window has no group any more, and it closes; the tabs are whole, the next call makes the window again. It comes
    when another connection asked for the group (the last to ask gets it, so after a broken connection there is no need to wait until
    `fermad` notices that the old one is dead), when the quick terminal was turned off, and in answer to a `QuickAttach` that came late,
    when it is already off.
  - `WindowPlaces` tells the first window that the group has tabs. It is not in the list of windows to open nor in `unclaimed`.
  - `WindowBind` with a number `fermad` does not have, or one already taken, binds the window to a new empty group. After a broken
    connection every hidden ordinary window sends it, an empty one too. Otherwise a tab from `fermactl new` would be in a group without
    a window, and nobody would show its notifications. Ferma used to quit in this state. Empty windows too many close by themselves, as
    now.
- **The last window.** `last_window` is always an ordinary one. That the quick terminal was used last is remembered by a flag of its
  own; hiding, a broken connection and an ordinary window coming to the front clear it.
- **Hand-over at an update,** format FRMD 8: the mark of the group.
- **`tabs.state`:** the number of the marked window is added at the end, as the conversations of agents are (FR-AG-11). An older Ferma
  does not read it and shows these tabs in an ordinary window; nothing is lost. It does erase the mark: after the next update they stay
  there.

### 6.4 Where the quick terminal must not be taken for an ordinary window

In the code a hidden window means “left in the background” today, and a shown one “tabs can go here”. So `ferma-app` goes through
windows and `fermad` through groups by a selection “ordinary only”. All of them directly are gone through only where the quick terminal
counts like the rest: the Dock icon, the menus of the Dock and the menu bar, the lists of sessions, settings, themes, Cmd+Q.

**`ferma-app`**

| Place | The quick terminal |
|---|---|
| `show_hidden`, `show_some_window`, `show_ferma`, Cmd+N (`open_window_with`) | Does not come back in place of an ordinary window; a new window does not cascade from it |
| `applicationShouldHandleReopen` | `hasVisibleWindows` is not trusted: only ordinary ones count |
| `set_badge`, `background_tabs`, `show_background` | Not background: neither in the chip nor in Show Background Windows |
| `pick(To::Front)`, `To::Settings` | Only if it has the keyboard. The fallback “a shown one, else any” is among ordinary ones; Settings always belong to an ordinary one |
| `from_finder` | Skipped, with Keep Open too |
| `bring_or_focus`, `focus_session`, `show_window` | Shown in its place, the tab is not moved, Ferma is not activated |
| `items().hidden` | “in quick terminal”, not “in background” |
| `keep_in_background` | Does not receive |
| `close_target`, `merge_all` | Neither receives nor gives |
| `drop_tab`, `tab_drag`, `move_tab_to_new_window`, `state::tab_menu` | Gives its only tab too; the rule for ordinary windows is as before (ADR-0020) |
| `tabs_changed` → `close_now` | Hides when the list *became* empty: there were tabs after the answer to `QuickAttach`. An empty list before that or after a failed start does not hide the window; after `adopt` it does: the tab ended on the way |
| `ask_quit` | Asks the window with the keyboard, else as now |
| `Ended { all, kept }` | Hides with all |
| `reconnected` | `QuickAttach` instead of `WindowAttach` and `WindowBind` |
| `tell_frame` | Silent |

**`fermad`**

| Place | The marked group |
|---|---|
| `attach_window` with `window: 0`, `WindowPlaces.others`, `unclaimed` | Not given out |
| `new_session`, `current_tab`, `window_hides`, `WindowFront` | Never becomes `last_window`; a new session goes into it only if the flag is set; with no ordinary one there is a new ordinary one |
| `Focus` | Its tabs do not move out, nor others into it. If it has no window, the tab only becomes the active one |
| `pins_go_to`, `close_window` | Does not receive |
| `nothing_left` | `NoSessions` is not sent with `on: true` |
| `finish_one` | The same when a window closes (`all: false`). Cmd+Q unbinds the windows and sends `NoSessions`, as now: otherwise a Ferma opened right after would find the groups taken |
| `load_pins`: tabs that are not in the list; the list after a hand-over | The first go to an ordinary group, or to a new one if there is none. Those in the list go by the mark: its own to the marked one, the rest to an ordinary one |
| `resume` | Sessions without a window go to an ordinary group |

## 7. Requirements for speed and memory

| ID | Requirement | Target |
|---|---|---|
| NFR-PERF-17 | From the press until the quick terminal is on the screen with its current content, the first time too | ≤ 100 ms with `fermad` running; the window has the keyboard within 20 ms, and on hiding the program before has it within the same time |
| NFR-IDLE-6 | The quick terminal is hidden, 5 tabs with output in it | 0 frames; without output 0 wakeups/s of `ferma` and `fermad` |
| NFR-MEM-11 | The quick terminal in `ferma` | On, not called and without tabs: no difference from off; hidden: no more than a second ordinary window at rest, next to it in the same measurement |

AppKit itself takes 34–42 ms of the hundred (2.2). A first call without `fermad` takes its start on top, 20 ms at most (NFR-PERF-8).
Ferma starts within NFR-PERF-8 with the quick terminal on.

## 8. Edge cases

| Case | Behaviour |
|---|---|
| Ten quick presses | An even number: hidden; an odd one: shown; one tab |
| The key while a sheet with a question is open and has the keyboard | The window hides, the question is cancelled: nothing was closed or ended |
| Cmd+Q, and the work is in the hidden quick terminal | A question, as now, in a window of its own; the quick terminal does not appear |
| The key while an ordinary window waits for the answer to a question | The question comes to the front; the quick terminal with the next press after the answer |
| A program ended while the window was hidden | As in an ordinary window: a shell with code 0 closes the tab, otherwise the tab waits with the exit code |
| Settings opened from it | Ferma comes to the front, the quick terminal hides |
| The key during a full-screen game or a slide show | Appears over it: for Ferma this is a program like any other |
| The Mac is locked | The key does nothing |
| The connection to `fermad` broke and came back | The window is at the marked group again: a hidden one without frames, a shown one with its screen |
| `kill -9` of `ferma` | The sessions live (NFR-REL-1); after a start the tabs are in the quick terminal again, hidden |
| Going back to an older Ferma | The pinned tabs are in an ordinary window; about the `[quick_terminal]` section there is a warning, “unknown key” |
| Two Fermas run with one `fermad` | The group is shown by the one called or started last; the window of the other closes until its next call. Which of them macOS gives the key is not defined: two copies are a developer's case |

## 9. Security

- Ferma does not see presses in other programs and asks for no permissions (5.10).
- A program in a tab cannot call the window over other work with its output (5.3). `fermactl focus` can: it is a command in the name of
  the user, as it is now.
- There are no new files and no network requests. On the screen everybody sees the window, as any other: when a screen is shared, the
  viewers see it too.

## 10. What changes in the accepted rules

- **FR-WIN-3, ADR-0014** (“the last session was closed: Ferma quits”): does not apply while the quick terminal is on.
- **FR-TAB-10, FR-TAB-13:** a hidden quick terminal is not background.
- **FR-WIN-4:** there are still as many windows as you like, but one of them is special.
- **FR-TAB-15** (“the red button of one of several windows moves pinned tabs with their programs”): the quick terminal does not count as
  the second window (5.7).
- **ADR-0020** (“the only tab of a window stands still”): it can be taken out of the quick terminal; in ordinary windows the rule is as
  before, except for the item Move Tab to Quick Terminal.
- **A new ADR-0023:** a panel that does not activate, the key through Carbon, the mark of a group, Ferma without windows.
- Documents in the same commits as the code: hotkeys, settings, architecture (5.4 and section 6), roadmap (section 4), glossary (“Quick
  terminal”), CHANGELOG, in both languages.

## 11. Requirements for docs/tz

- **FR-WIN-11 (S).** The quick terminal: one window of Ferma per Mac, which a global key shows at an edge of the screen over any
  program, a full-screen one too, without bringing Ferma to the front, and hides, giving the keyboard back to where it was. Off until
  the user turns it on. Sections 4, 5.1–5.3, 5.8–5.11.
- **FR-TAB-19 (S).** The tabs of the quick terminal: a group of their own, moving to an ordinary window and back, pinning with a return
  to the same place, their place in the lists of sessions. Sections 5.4–5.6.
- **FR-WIN-3, addition.** With the quick terminal on, closing the last session does not quit Ferma; Cmd+Q does. Section 5.7.
- **NFR-PERF-17, NFR-IDLE-6, NFR-MEM-11** — section 7. **AT-13** — section 12.

## 12. Acceptance (AT-13)

The acceptance tests are written before the code and fail at first. “Window” is an AppKit scenario, “fermad” a test of `fermad`. The
scenarios call the handler of the global key instead of the real one: registering it would disturb the owner and other copies of Ferma.

| No. | Test | Where |
|---|---|---|
| 1 | A press shows the window at the edge with a shell, a second hides it, a third shows the same tab with the output printed while the window was hidden | window |
| 2 | Another program is in front: it still is after showing and hiding. With an ordinary window of Ferma: it has the keyboard again, on the same tab | window |
| 3 | What is typed right after the first press arrives whole in the new tab, and right after the second in the window before. What is typed before the first frame does not start a tab that waits for Enter | window |
| 4 | Ten presses in a row: hidden, one tab | window |
| 5 | Losing the keyboard hides the window, a sheet and a menu do not; with Keep Open it does not hide, and the key brings the keyboard back | window |
| 6 | Every edge at 20%, 45% and 100%: the window does not cross the menu bar, the Dock and the next screen; a size set with the mouse is in the file | window |
| 7 | No ordinary windows: the key shows only the quick terminal; closing the last tab does not quit Ferma; Cmd+Q does. Off: it quits, as before | window, fermad |
| 8 | Every row of the tables in 6.4; after calling and hiding, `fermactl new` puts the tab into the same ordinary window as before | window, fermad |
| 9 | A pinned tab of the quick terminal comes back to it after a quit and after `kill -9 fermad`, and to an ordinary window when it is off; the file was read by the version before: the tab is whole | fermad |
| 10 | An update and a restart of `fermad` in the middle of a program: the group is the same, the program goes on, the notification of a hidden tab comes | fermad, window |
| 11 | Moving there and back, the only tab too: the program, the history and the pin are the same | fermad, window |
| 12 | The setting turned off with a program running, also with no ordinary windows on the screen: the tab is in an ordinary window, the program goes on, there is no shell too many, Settings are open. A typo in the file while Ferma runs changes nothing, after a restart of `fermad` too; an unknown key elsewhere does not keep the checkbox from turning it on and off; `ferma` started again with a typo: the tabs are in an ordinary window, the programs go on | window, fermad |
| 13 | Keys without Cmd, Ctrl and Option, or taken by Ferma or macOS, are not accepted, and the reason is told; `below_esc` on ISO, ANSI and JIS | unit |
| 14 | A sheet is open: the key, Cmd+Q, closing a tab in an ordinary window: the sheet is cancelled, the new question is asked, the next Cmd+Q asks again. A question of an ordinary window is open: the key shows it | window |
| 15 | `fermad` does not run: it is started; it does not answer or the shell did not start: the window is on the screen with a card. A second connection takes the group, the tabs are the same. `fermad` restarted while no ordinary window is on the screen, and the quick terminal bound first: the notification of a tab from `fermactl new` comes. The checkbox was cleared without a connection: after it the tabs are in an ordinary window | window, fermad |
| 16 | Hidden: no frame with output in the tabs; the numbers of section 7 are in docs/testing.md | window, measurement |

**By hand, the owner:** the real key in the Russian and the English layout, on two keyboards, changing it and turning it off (the keys
before belong to other programs again); over a full-screen program; Stage Manager; changing the desktop with Keep Open and without; a
second screen, also one standing above, disconnecting it, and Opens on for the keyboard; dictation and the emoji window; a click on the
notification of a tab of the hidden window, with the ordinary window on another desktop and with it behind another program on the
same one; turning it off with the ordinary window in the Dock (Stage Manager off): the window is back, Settings keep the keyboard.

## 13. Order of work

1. **A probe, before the main code:** the panel over a full-screen program, on two screens and in Stage Manager; a sheet on it without
   activating Ferma; whether the key arrives with a `runModal` open. The owner looks.
2. The acceptance tests of section 12.
3. `fermad`: the mark of the group, `Quick`, `QuickAttach`, `NoSessions`, `WindowBind`, `tabs.state`, the hand-over.
4. The window: the panel, showing and hiding, the keyboard, the places of the tables in 6.4.
5. The key, the settings, the edges and the size, Keep Open, the card.
6. Measurements, documents in both languages, ADR-0023, a review, a check with the `verify` skill.

It is released whole: without step 4 the quick terminal breaks closing and background tabs.

## 14. Decisions

The proposed option holds unless the owner chooses another.

| No. | Question | Proposed | What else was considered |
|---|---|---|---|
| D-1 | The key | `⌥` + under Esc | `` ⌃` ``, `⌥Space`: taken (5.10) |
| D-2 | On from the start? | No, with a checkbox: the key acts in every program | Yes: everybody would notice, but someone would lose keys they need |
| D-3 | Size | 80% × 45% | The whole width: longer lines, but what is under the window is not seen |
| D-4 | Edge | The top; the other three by a setting | Only the top |
| D-5 | How many quick terminals | One | One per screen or profile: each with its own key and tabs, and one has to remember what is where |
| D-6 | Hide when the keyboard goes | Yes, the Keep Open pin turns it off | Do not hide: the window would cover other work |
| D-7 | Ferma without windows | Stays in the Dock until Cmd+Q | Quits: the key stops working once the last window is closed |
| D-8 | Screen | The one with the pointer | The one with the keyboard: by a setting |
| D-9 | How it hides | At once | Slides away in 140 ms, as in the first mock-up: the keyboard would come back later, or a second window with a picture would be needed |
| D-10 | Tabs that are not pinned after Cmd+Q | Do not come back, as in an ordinary window | Bring them back: a rule of its own for one window |

## 15. Not now

Starting Ferma at login (an item for the roadmap: without it Ferma has to be opened by hand after a restart of the Mac); several quick
terminals; a window in the middle of the screen; Ctrl or Cmd pressed twice; the folder of the program in front; transparency and blur; a
`fermactl` command to show it.
