# ADR-0009. Agent statuses via hooks and fermactl

[Русский](0009-agent-status-via-hooks.ru.md) · **English**

Status: accepted, 2026-12-05.

## Context
Guessing from output whether an agent is waiting for input is unreliable. Claude Code can run commands on events (hooks).

## Decision
Hooks call `fermactl status` with an explicit status; the session is identified by `FERMA_SESSION`. Terminal signals
(OSC 9/777, BEL) and an output heuristic are fallback sources with lower precedence
(docs/architecture.md, section 4.7).

## Consequences
Exact status for Claude Code with hooks configured, a reasonable status without them. `fermactl` must start
in milliseconds and exit silently outside Ferma.

## Rejected alternatives
- Heuristic only: false "waiting for input".
- Build agent launching into Ferma via the SDK: that is no longer a terminal, and other agents and commands are not supported.
