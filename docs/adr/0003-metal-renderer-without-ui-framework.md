# ADR-0003. Metal rendering without a UI framework

[Русский](0003-metal-renderer-without-ui-framework.ru.md) · **English**

Status: accepted, 2026-12-05.

## Context
We need low latency, high throughput and a small client footprint. UI frameworks (egui, iced)
add their own text layout, their own buffers and full redraws.

## Decision
Our own thin Metal renderer (`ferma-render`): a glyph atlas, cell instances, one pass per frame,
redrawing only changed rows. Rasterization is CoreText. The whole UI (tab bar, banners,
confirmations) is the same cell grid. No shaping and no ligatures.

## Consequences
One rendering pipeline, no extra libraries. Complex forms and input fields must be written ourselves, but there are almost none.
Linux will need a second implementation of the `Renderer` trait.

## Rejected alternatives
- `wgpu`: portable, but more constant memory and an abstraction layer.
- egui/iced: the UI is faster to build, but costlier in memory and frames.
- CPU rendering (`softbuffer`): simple, but on a 5K display it does not fit the frame budget.
