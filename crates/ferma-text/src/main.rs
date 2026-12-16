//! `ferma-text`: the window for a long text (FR-WIN-10). What it shows comes as lines on stdin, the
//! buttons pressed go out on stdout; see the library for both. It uses no network and reads no files.
//! stdin closed: whoever opened it is gone, and so is the window.

mod window;

use std::io::Write;

use ferma_text::Told;

fn tell(t: &Told) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{}", t.to_line()).and_then(|()| out.flush());
}

fn main() {
    let Some(mtm) = objc2::MainThreadMarker::new() else { return };
    window::start(mtm);
    let spawned = std::thread::Builder::new().name("stdin".into()).spawn(|| {
        let _ = ferma_text::read(std::io::stdin().lock(), |s| {
            dispatch2::DispatchQueue::main().exec_async(move || window::heard(s));
        });
        // What was said last is shown first: the end comes after it on the same queue.
        dispatch2::DispatchQueue::main().exec_async(|| std::process::exit(0));
    });
    if spawned.is_ok() {
        window::run(mtm);
    }
}
