# ADR-0010. macOS first

[Русский](0010-macos-first.ru.md) · **English**

Status: accepted, 2026-12-05.

## Context
Development and use happen on macOS. The best paths for speed and memory are the native ones: Metal, CoreText,
`proc_pidinfo`, notifications.

## Decision
The first version is for macOS 14+ on Apple Silicon only. Everything platform-specific is hidden behind traits
(docs/architecture.md, section 10).

## Consequences
Linux is a separate stage with implementations of `Renderer`, `Notifier`, `ProcessInfo`, `MemoryPressure`.

## Rejected alternatives
- A cross-platform stack from day one: costlier in memory and time, with no benefit now.
