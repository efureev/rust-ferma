# ADR-0022. What an agent tells of itself: a file its shell writes, read off the loop

[Русский](0022-agent-info-through-a-file.ru.md) · **English**

Status: accepted, 2026-12-21. Refines ADR-0009 for FR-AG-13.

## Context
FR-AG-13 shows the model of an agent, how full its context is and the limits of its account. Claude Code gives these
to the command of its status line (`statusLine`), as one line of JSON on stdin, after each of its messages: 0.58 times
a second in a busy turn (`scripts/bench-agents`). The hooks of ADR-0009 start `fermactl` and talk to `fermad` over its
socket; a call costs `sh` and `fermactl` (4 ms of CPU back to back, 8–17 ms one at a time, half of it the start of
`fermactl` itself), and wakes `fermad`. The data are of no hurry: the owner asked for no polling and nothing at rest.

## Decision
- **The agent writes, nobody waits.** The status line that Install Agent Hooks… sets is `sh` alone: its `read` takes the
  line, its `printf` writes it to `agent-<tab>.json` beside the socket of `fermad` (a folder of the user, 0700), and it
  exits; outside Ferma it does nothing. No program is started, `fermad` is not woken.
- **`fermad` reads when it is awake anyway.** At a hook of the tab (a turn starts or ends: at once; a call: at most once
  in 10 s) and while the tab prints (at most once in 10 s). The read is a job for a thread of its own, started at the
  first one; the result comes back through the `Waker`. A tab at rest asks for nothing.
- **Only a tab with an agent, each agent by its source.** The source goes by the agent Ferma knows in the tab (FR-TAB-18):
  Claude Code's is this file; another agent gets its own (Codex: its session files) when there is one.
- **Trust.** The file is the user's, like the socket: a plain file of at most 64 KB, no link, of the conversation the
  tab's hooks named (`session_id`), else not read. What is kept is short text and numbers.
- **The windows** get an event when what is shown changes: the agent's to the window of its tab, the account's limits to
  every window.

## Consequences
A status line run costs one `sh`, nothing else; `fermad` reads a 1–3 KB file at most every 10 s a working agent. The data
are up to 10 s old while an agent works, exact at the start and end of a turn. A user who has a status line of their own
keeps it and does not get these data (Install says so). The reader of JSON is shared now: `ferma-client::json`.

## Rejected alternatives
- `fermactl statusline` from the status line: one more process a message (+5–6 ms/s an agent) and a wake-up of `fermad`
  for each.
- Polling the agents' files on a timer: work at rest (invariant 2).
- Reading Claude Code's transcript: no limits in it, and its format is not documented.
