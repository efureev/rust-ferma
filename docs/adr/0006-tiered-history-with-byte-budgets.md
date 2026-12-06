# ADR-0006. Three-tier history with a byte budget

[Русский](0006-tiered-history-with-byte-budgets.ru.md) · **English**

Status: accepted, 2026-12-05.

## Context
Long-running commands produce gigabytes of output. A limit in rows does not bound memory: rows vary in length.

## Decision
Hot tier (cells), warm (compact rows, lz4, memory), cold (zstd, disk). Byte budgets per
session and for all sessions, eviction by how recently a session was viewed, flush to disk on memory pressure
(docs/memory-model.md).

## Consequences
Memory is bounded for any volume of output. Scrolling far back loads blocks from disk in milliseconds.
History files contain command output, so permissions are 0600 and they are deleted together with the session.

## Rejected alternatives
- Memory only with a limit in rows: memory is not bounded, old output is lost.
- Writing raw output to a file: TUIs with redraws leave garbage in history instead of text.
