# ADR-0014. Closing and quitting end sessions; work stays when the user chooses

[Русский](0014-closing-ends-sessions.ru.md) · **English**

Status: accepted, 2026-12-08. Reverses "the last window only hides" and "closing a window moves its tabs into
another" of ADR-0013.

## Context
The close button and Cmd+Q left every session in `fermad`: the last window hid, Cmd+Q quit only the window client. A
user expects of them what other macOS apps and Terminal do: that everything ends. Instead idle shells piled up in the
background, and Cmd+W on the last tab left a hidden empty window that later opened with a new shell. Keeping sessions
alive matters only where work runs: a build, a server, an agent.

## Decision
Closing ends what is closed: Cmd+W a tab, the close button the window's tabs, Cmd+Q every session. Nothing cuts work
(a program in the foreground, other processes of the session, a tab with a command of its own) short without a
question: the window asks to end it, keep it in the background, or cancel. Keep in Background hides the windows,
closes the tabs with nothing running, and the work goes on in `fermad`; the app stays in the Dock for notifications
and the badge. `fermad` decides: the message `End { all, how }`, the answers `ConfirmEnd` and `Ended`. When the
user closed the last session, `fermad` sends the windows `NoSessions` and the app quits; `fermad` itself goes by
FR-SES-7. A logout asks nothing. Protocol version 11.

## Consequences
No empty window and no idle shell stays in the background, and Ferma behaves as a macOS app. Sessions without work no
longer survive Cmd+Q: their history goes with them. Jobs of the shell in the background count as work, so closing a
tab with `cmd &` now asks; the prompt helper `gitstatusd` does not count. A crash of the window still ends nothing
(FR-SES-6). A tab kept in the background stays after its work is over, until it is closed or Ferma is quit.

## Rejected options
- Keep things as they were and only show what runs in the background: empty windows and shells would still pile up.
- Quit on Cmd+Q without a question, as hiding did before: an agent or a build would stop silently.
- Decide in the window from its own tab list: a window does not see the tabs of other windows and of groups without a
  window, and jobs of the shell are visible only to `fermad`.
