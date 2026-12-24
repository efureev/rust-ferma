# ADR-0022. What an agent tells of itself: a file its shell writes, read off the loop

[Русский](0022-agent-info-through-a-file.ru.md) · **English**

Status: accepted, 2026-12-21. Refines ADR-0009 for FR-AG-13.

## Context
FR-AG-13 shows the model of an agent, how full its context is and the limits of its account. Claude Code gives these
to the command of its status line (`statusLine`), as one line of JSON on stdin, after each of its messages: 0.6–0.75
times a second in a busy turn (`scripts/bench-agents`). The hooks of ADR-0009 start `fermactl` and talk to `fermad` over its
socket; a call costs `sh` and `fermactl` (4 ms of CPU back to back, 8–17 ms one at a time, half of it the start of
`fermactl` itself), and wakes `fermad`. The data are of no hurry: the owner asked for no polling and nothing at rest.

## Decision
- **The agent writes, nobody waits.** The status line that Install Agent Hooks… sets is `sh` alone: its `read` takes the
  line, its `printf` writes it to `agent-<run>-<tab>.json` beside the socket of `fermad` (a folder of the user, 0700), and
  it exits; outside Ferma, or with the socket in a folder that is not the user's (`-O`), it does nothing. The run
  (`FERMA_RUN`) keeps an agent of an earlier run of Ferma, in tmux, out of the tab that has its number now. No program is
  started, `fermad` is not woken.
- **`fermad` reads when it is awake anyway.** A second after a hook of the tab that starts or ends a turn: the agent runs
  its status line 300 ms after its message, so after the hook; hooks a moment apart put the read off, up to 3 s after the
  first (a deadline in the timeout of `poll`, not a timer). At a call, and while the tab prints, at most once in 10 s. The read is a job for a thread of its own, started at the
  first one; the result comes back through the `Waker`. A tab at rest asks for nothing.
- **Only a tab with an agent, each agent by its source.** The source goes by the agent Ferma knows in the tab (FR-TAB-18):
  Claude Code's is this file; another agent gets its own (Codex: its session files) when there is one.
- **Trust.** The file is the user's, like the socket: a plain file of this user of at most 64 KB, opened with no link
  followed and without waiting (a FIFO in its place would hold the thread), checked on what was opened; of the
  conversation the tab's hooks named (`session_id`), and not of one that ended there, else not read. What is kept is
  short text and numbers. A conversation that ends (SessionEnd: `/clear` starts another) or another agent in the tab
  takes what it told with it; a prompt in the same conversation (`--resume`, `/resume`, `fg`: its hook names it as a
  turn starts) brings it back, a hook of it late after its end (a reminder) does not. When it starts, not at a hand-over, `fermad` takes away the files of runs whose `fermad` has gone (the process is in
  the number of the run): a `fermad` of another socket in the same folder lives on, and so do its files.
- **The windows** get an event when what is shown changes: the agent's to the window of its tab, the account's limits to
  every window, and to a window as it connects.
- **The limits have an age** (2026-12-24, protocol 36). Claude Code knows them only after its first answer of the API, so a new
  agent tells none, and the figure stays the one told before. The owner saw 91% in red an hour and a half after the limit had
  been reset early. After 15 minutes with no new limits `fermad` tells the windows once when they were told (`as_of`), and the
  window shows that time in place of the alarm. The figure is not hidden: within a week it mostly only grows. New are limits
  the agent had an answer before (`cost.total_api_duration_ms` grew): it runs its status line when its mode changes too.

## Consequences
A status line run costs one `sh`, nothing else; `fermad` reads a 1–3 KB file at most every 10 s a working agent. The data
are up to 10 s old while an agent works, exact a second after the start and end of a turn. A user who has a status line of their own
keeps it and does not get these data (Install says so). The reader of JSON is shared now: `ferma-client::json`.

## Rejected alternatives
- `fermactl statusline` from the status line: one more process a message (+5–6 ms/s an agent) and a wake-up of `fermad`
  for each.
- Polling the agents' files on a timer: work at rest (invariant 2).
- Reading Claude Code's transcript: no limits in it, and its format is not documented.
- The limits before the first answer from Claude Code's own store (`~/.claude.json`): its format is not documented, data of the
  account lie beside them, and it is not refreshed as an agent starts (on the owner's Mac it was two days old).
- Asking the server for the limits: it takes the key of the account, and Ferma goes to the network for updates only (NFR-SEC-5).
