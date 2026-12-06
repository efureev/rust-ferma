# ADR-0005. No async runtime: one I/O thread on mio

[Русский](0005-no-async-runtime.ru.md) · **English**

Status: accepted, 2026-12-05.

## Context
All event sources are descriptors (PTY, sockets) and signals. Requirements: zero wakeups when idle,
zero allocations on the hot path, predictable fairness between sessions.

## Decision
In `fermad` one I/O thread on `mio` serves all PTYs and sockets, plus a history thread with a queue.
There are no timers, only deadlines in the `poll` timeout.

## Consequences
Processing order and read limits are visible in one loop (docs/architecture.md, section 4.2). The number of threads does not
grow with the number of sessions. Blocking disk operations live only in the history thread.

## Rejected alternatives
- tokio: extra allocations on tasks, its own timers and threads, harder to guarantee zero wakeups.
- A thread per session: simpler code, but threads and stacks grow with the number of sessions.
