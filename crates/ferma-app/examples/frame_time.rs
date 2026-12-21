//! How long the window takes to put a full screen into quads (`draw::draw`), without a window:
//! letters, box characters, clusters. Compare two builds in turns (docs/testing.md, 2.1):
//!
//!     cargo run --release -p ferma-app --example frame_time

use ferma_app::draw::{self, Frame, Layout};
use ferma_app::theme::Theme;
use ferma_core::{Config, NoScrollback, Terminal};
use ferma_proto::{FrameReader, Mirror, Msg, TableMark, ViewInfo, encode_screen};
use ferma_render::Renderer;
fn mirror(bytes: &[u8], cols: usize, rows: usize) -> Mirror {
    let mut t = Terminal::new(cols, rows, Config::default());
    t.advance(bytes, &mut NoScrollback);
    let mut out = Vec::new();
    encode_screen(&mut out, 1, &t, 0, ViewInfo::hot(&t, 0), 0..0, true, &mut TableMark::default());
    let mut reader = FrameReader::default();
    let mut left = &out[..];
    while !left.is_empty() {
        reader.read_from(&mut left).unwrap();
    }
    let (kind, payload) = reader.next_frame().unwrap().unwrap();
    let Msg::Screen(u) = Msg::decode(kind, payload).unwrap() else { panic!() };
    let mut m = Mirror::default();
    m.apply(&u).unwrap();
    m
}
fn main() {
    let mut r = Renderer::new("Menlo", 13.0, 2.0).unwrap();
    let theme = Theme::from_config(&ferma_config::Config::default());
    let (w, h) = r.cell_size();
    let layout = Layout::new((200.0 * w + 20.0).ceil(), (60.0 * h + 80.0).ceil(), (w, h), 2.0);
    for (name, row) in [
        ("letters", "\x1b[1;32mfn \x1b[0mmain() { let x = compute(value); } // \x1b[33mnote"),
        ("boxes", "│ ─────┬──── ║ ═══ █▀▄ │ text ├──┤ "),
        ("clusters", "é ü ñ 👍 你好 á ö "),
    ] {
        let mut text = String::new();
        for _ in 0..60 {
            let mut n = 0;
            while n < 190 {
                text.push_str(row);
                n += 45;
            }
            text.push_str("\x1b[0m\r\n");
        }
        let m = mirror(text.as_bytes(), 200, 60);
        let f = Frame {
            mirror: &m,
            theme: &theme,
            layout,
            selection: None,
            focused: true,
            cursor_on: true,
            marked: "",
            link: None,
            find: None,
        };
        for _ in 0..20 {
            draw::draw(&mut r, &f);
            r.take_atlas_reset();
        }
        let mut best = f64::MAX;
        for _ in 0..8 {
            let t = std::time::Instant::now();
            for _ in 0..200 {
                draw::draw(&mut r, &f);
            }
            best = best.min(t.elapsed().as_secs_f64() / 200.0 * 1e6);
        }
        print!("{name} {best:.0} us  ");
    }
    println!();
}
