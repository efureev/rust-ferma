# ADR-0011. Window on AppKit via objc2, without winit

[Русский](0011-appkit-without-winit.ru.md) · **English**

Status: accepted, 2026-12-05. Refines ADR-0003.

## Context
The window needs: input with raw key codes and left/right Option (FR-IN-2), a full `NSTextInputClient`
for input methods (FR-IN-3), a menu, a Dock icon, notifications, window occlusion (NFR-IDLE-3) and a Metal layer.
`winit` 0.30 pulls in a second version of `objc2` (0.5) next to 0.6, which is needed for Metal and CoreText, and 0.31
is still in beta.

## Decision
`ferma` is written directly on AppKit via `objc2` 0.6 and `objc2-app-kit`: our own `NSView` with a `CAMetalLayer`,
window and application delegates, a menu. The network thread wakes the main thread via the GCD main queue (`dispatch2`).
Platform-independent code (key encoding, theme, frame assembly) lives in the crate's library and
is verified by tests and rendering to memory.

## Consequences
One version of `objc2`, no extra abstraction layer and its input bugs. More code in the platform layer
(`unsafe` with `SAFETY:` comments is allowed in the `ferma` binary). Porting to Linux will require its own
window; it would have required a different renderer anyway.

## Rejected alternatives
- `winit` 0.30: two versions of `objc2`, limited access to `NSTextInputClient` and raw key flags.
- `winit` 0.31 (beta): unstable API.
