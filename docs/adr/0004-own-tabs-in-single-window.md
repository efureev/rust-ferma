# ADR-0004. Own tabs in a single window

[Русский](0004-own-tabs-in-single-window.ru.md) · **English**

Status: accepted, 2026-12-05.

## Context
The user keeps many sessions at once and needs tabs with agent statuses. Native macOS tabs
are a separate window per tab, each with its own Metal layer and its own frame buffers.

## Decision
The tab bar is drawn with our cell grid in a single window. A tab is a view of a session (one to one
in the first version). The client stores only the active tab's screen; `fermad` stores the tab state.

## Consequences
Client memory barely depends on the number of tabs (NFR-MEM-6). Dragging, tab bar scrolling and status
badges we build ourselves. Moving a tab to another window comes later (FR-WIN-4); done in ADR-0013.

## Rejected alternatives
- Native NSWindow tabs: a familiar look, but frame buffers for every tab and less control
  over status badges.
