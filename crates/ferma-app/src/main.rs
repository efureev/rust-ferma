//! ferma: the window client (docs/architecture.md, section 6). The code lives in the
//! library, so that the AppKit tests (`tests/appkit.rs`) drive the same app.

fn main() {
    ferma_app::platform::start::main();
}
