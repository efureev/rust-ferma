//! Renders a test frame offscreen and writes it as PNG: cargo run -p ferma-render --example snapshot -- out.png
use ferma_render::{BOLD, ITALIC, Renderer, Rgba, png};

fn main() {
    let path = std::env::args().nth(1).unwrap_or_else(|| "snapshot.png".into());
    let mut r = Renderer::new("Menlo", 14.0, 2.0).expect("renderer");
    let (cw, ch) = r.cell_size();
    let (cols, rows) = (60usize, 12usize);
    let (w, h) = (cols as f32 * cw + 20.0, rows as f32 * ch + 20.0);
    r.begin(w, h, Rgba::rgb(0x1e, 0x1e, 0x1e));
    r.set_origin(10.0, 10.0);
    let fg = Rgba::rgb(0xd8, 0xd8, 0xd8);
    let lines: [(&str, u8, Rgba); 6] = [
        ("Ferma — терминал для агентов", 0, fg),
        ("bold text, italic text, bold italic", BOLD, Rgba::rgb(0x8a, 0xe2, 0x34)),
        ("italic: fn main() { println!(\"hi\") }", ITALIC, Rgba::rgb(0x72, 0x9f, 0xcf)),
        ("bold italic 0123456789 !@#$%^&*()", BOLD | ITALIC, Rgba::rgb(0xfc, 0xe9, 0x4f)),
        ("┌──────┐ ░▒▓█ ├─┼─┤ └──────┘", 0, fg),
        ("wide: 漢字かな  emoji:", 0, fg),
    ];
    for (row, (text, v, c)) in lines.iter().enumerate() {
        for (col, ch) in text.chars().enumerate() {
            let mut b = [0u8; 4];
            r.text(col, row, ch.encode_utf8(&mut b), *v, *c);
        }
    }
    // Wide characters take two cells.
    let mut col = 6;
    for s in ["漢", "字", "か", "な"] {
        r.text(col, 6, s, 0, fg);
        col += 2;
    }
    for (i, e) in ["👩‍💻", "🇺🇦", "e\u{301}", "👍🏽"].iter().enumerate() {
        r.text(20 + i * 3, 6, e, 0, fg);
    }
    r.fill_cells(0, 8, 12, Rgba::rgb(0x34, 0x65, 0xa4));
    for (i, c) in "selected bg".chars().enumerate() {
        let mut b = [0u8; 4];
        r.text(i, 8, c.encode_utf8(&mut b), 0, Rgba::rgb(255, 255, 255));
    }
    for (i, c) in "underline strike".chars().enumerate() {
        let mut b = [0u8; 4];
        r.text(14 + i, 8, c.encode_utf8(&mut b), 0, fg);
    }
    r.line_cells(14, 8, 9, false, fg);
    r.line_cells(24, 8, 6, true, Rgba::rgb(0xef, 0x29, 0x29));
    // Cursor block at (2, 10).
    r.fill_cells(0, 10, 2, Rgba::rgb(0x55, 0x55, 0x55));
    let (x, y) = (10.0 + 2.0 * cw, 10.0 + 10.0 * ch);
    r.overlay_px(x, y, cw, ch, Rgba([0xd8, 0xd8, 0xd8, 0xc0]));
    let rgba = r.render_to_rgba().expect("render");
    std::fs::write(&path, png::encode_rgba(w as usize, h as usize, &rgba)).unwrap();
    println!("{path}: {}x{} cell {cw}x{ch}, atlas {} KiB", w as usize, h as usize, r.atlas_bytes() / 1024);
}
