# ADR-0002. Background process fermad from the first version

[Русский](0002-daemon-from-day-one.ru.md) · **English**

Status: accepted, 2026-12-05.

## Context
Commands and agents run for hours. Closing a window or a UI crash must not kill them. Retrofitting
a client/server split into a finished application is expensive.

## Decision
Sessions, screens, history and tabs live in `fermad`. The `ferma` window and `fermactl` are clients over a Unix socket
(docs/architecture.md, section 5).

## Consequences
A versioned protocol is needed. The visible screen is stored twice (kilobytes). A closed window costs nothing.
A crash of `fermad` ends all sessions, so panic isolation (ADR-0007) and fuzzing are needed.

## Rejected alternatives
- Everything in one process: simpler, but sessions die together with the window.
- Run sessions inside tmux: output is parsed twice and there is an extra process.
