# ADR-0024. A command of the user's tells of an agent that waits

[Русский](0024-command-for-an-agent-that-waits.ru.md) · **English**

Status: accepted, 2026-12-23. Adds to ADR-0009; leaves NFR-SEC-5 as it is.

## Context
An agent asks or ends its turn, and its owner is not at the Mac: the macOS notification is seen on the way back. A message to the
phone is needed, to Telegram first. The states of all agents come together in `fermad`, and the hard parts are solved there: the
queue of requests, subagents, reminders of the same thing. But Ferma has no plugins, and no network of its own beside updates (the
requirements, section 3; NFR-SEC-5).

## Decision
- **Ferma runs a command of the user's, and the network is the command's.** `notifications.command`, a line of JSON on stdin, no
  answer (FR-AG-17). What to do with it is up to the command: Telegram, mail, a lamp in the room. For Telegram there is
  `ferma-telegram` (FR-AG-18).
- **`fermad` decides, not the window.** The window may be closed, and its rule "say nothing of the tab on the screen" is wrong
  here: people walk away from a Mac with it on the screen. The rule is its own: the tab has waited for a minute, and nobody touched
  it for a minute.
- **The time is a deadline in the timeout of `poll`,** one a tab that waits; with no command set there is none. No polling.
- **It is started on a thread of its own,** which lives as long as the command: `posix_spawn` returns once macOS has checked the
  program, which may take seconds for a new one, and every tab would stand still meanwhile. The same thread waits for its end.
- **The words are those of the macOS notification.** The command of an agent may hold a secret (FR-AG-1), and there is less reason
  to trust it to a server of others than to the Notification Center.
- **`ferma-telegram` is a crate of this repository, and no part of `Ferma.app`.** Not everybody needs Telegram, and code that talks
  to a server of others in the bundle would break the promise of NFR-SEC-5. The network is the system's `curl`, as in `ferma-update`
  (ADR-0015); it gets the token through stdin: arguments are seen in the list of processes.

- **The same command is told what concerns all agents** (2026-12-24, FR-AG-19): none works any more, a limit is nearly used up, a limit
  has reset. There is no second setting and no second program for it: the line has `event`, and its `title` and `text` are always ready
  to show. One rule selects: a line of its own only for what brings one back to the Mac; all else is a field in the line of a wait.

## Consequences
Any agent that can tell Ferma its status has this for free; none needs a setup of its own. Outside Ferma there are no messages.
Whoever opened the tab or looked through it is not called to it any more (2026-12-24). Reading an answer in a tab that was in front
all along, without touching it for longer than the time, brings a message still: Ferma does not know of a look. An
update in the middle of a running command leaves an entry of it in the table of processes until `fermad` exits, and at the moment it
starts may lose it.

Answers from the phone are not covered: the line already has `session`, `run` and `wait`, by which `AnswerAgent` (FR-AG-14) tells
the question of now from one before. But they change another decision (an agent is not answered from a locked Mac) and need an ADR
of their own.

## Rejected alternatives
- Hooks of Claude Code that write to Telegram themselves: all that `fermad` knows of a wait would have to be done again, and anew
  for each agent.
- Telegram inside `fermad` or the window: network code, a token and a server of others in the process that holds every tab.
- A stream of events (`fermactl events`) and a program that always runs: it has nothing to do between waits, and it would take one
  more service to start it, watch it and connect it again. Answers will need it.
- Running the command from the window, by its notifications: see the second point of the decision.
