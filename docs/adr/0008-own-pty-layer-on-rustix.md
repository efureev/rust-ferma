# ADR-0008. Own PTY wrapper on rustix

[Русский](0008-own-pty-layer-on-rustix.ru.md) · **English**

Status: accepted, 2026-12-05.

## Context
We need a non-blocking master in `mio`, process group control, precise signal escalation and macOS process
information. `portable-pty` hides these details behind its own interface and pulls in extras for Windows.

## Decision
`ferma-pty` on `libc`: `posix_openpt`, spawning via `std::process::Command` with `pre_exec` (`setsid`,
`TIOCSCTTY`, signal reset), signals to groups, `proc_pidinfo`.

Clarification during implementation (stage 2): `rustix` turned out to be unnecessary: the needed calls are either missing from it
(`TIOCPTYGNAME`, `proc_pidinfo`) or no shorter than direct `libc` calls. `Command` takes care of
preparing argv and the environment and closing descriptors; our own `fork` is not needed.

## Consequences
A little `unsafe` in one crate, behind the `Pty` trait. The Linux implementation almost matches macOS.

## Rejected alternatives
- `portable-pty`: quicker to start, less control over descriptors and processes.
