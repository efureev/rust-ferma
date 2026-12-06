# ADR-0007. Panics in fermad are isolated per session

[Русский](0007-panic-isolation-in-daemon.ru.md) · **English**

Status: accepted, 2026-12-05.

## Context
`panic = "abort"` gives slightly smaller and faster code, but a panic while parsing one session would end `fermad` and with
it all of the user's commands.

## Decision
`fermad` is built with `panic = "unwind"`, and the processing of each session is wrapped in `catch_unwind`. After a panic
the session's screen is reset, and the process in it keeps running.

Clarification (stage 2): Cargo cannot set the panic strategy for an individual package, so the
`release` profile of the whole workspace is built with `panic = "unwind"`, including the clients. For them this only means
a slightly larger size.

## Consequences
A small cost in `fermad` size. Session state after a panic is considered corrupted and is reset rather than
used further.

## Rejected alternatives
- `panic = "abort"` everywhere: one parsing bug kills all sessions.
