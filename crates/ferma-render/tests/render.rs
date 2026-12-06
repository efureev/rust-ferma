//! Frames drawn into memory and checked by their pixels (docs/architecture.md,
//! section 6.3). Pixels, not whole reference images: font smoothing differs a little
//! from one Mac to another, the places of things do not.

use ferma_render::{Renderer, Rgba, png};
use objc2_core_graphics::{CGDataProvider, CGImage};

const CLEAR: Rgba = Rgba([10, 20, 30, 255]);
const RED: Rgba = Rgba([200, 30, 40, 255]);
const WHITE: Rgba = Rgba([255, 255, 255, 255]);

/// A renderer at scale 1, so cells are whole pixels to reason about.
fn renderer() -> Renderer {
    Renderer::new("Menlo", 13.0, 1.0).expect("a Metal device and the Menlo font")
}

struct Frame {
    w: usize,
    px: Vec<u8>,
}

impl Frame {
    fn at(&self, x: usize, y: usize) -> [u8; 4] {
        let i = (y * self.w + x) * 4;
        [self.px[i], self.px[i + 1], self.px[i + 2], self.px[i + 3]]
    }
}

/// Renders whatever `draw` adds to a frame of `cols` x `rows` cells.
fn frame(r: &mut Renderer, cols: usize, rows: usize, draw: impl FnOnce(&mut Renderer)) -> (Frame, (usize, usize)) {
    let (cw, ch) = r.cell_size();
    let (cw, ch) = (cw.round() as usize, ch.round() as usize);
    let (w, h) = (cols * cw, rows * ch);
    r.begin(w as f32, h as f32, CLEAR);
    draw(r);
    let px = r.render_to_rgba().expect("a frame in memory");
    assert_eq!(px.len(), w * h * 4);
    (Frame { w, px }, (cw, ch))
}

fn cell_pixels(f: &Frame, (cw, ch): (usize, usize), col: usize, row: usize) -> Vec<[u8; 4]> {
    (row * ch..(row + 1) * ch)
        .flat_map(|y| (col * cw..(col + 1) * cw).map(move |x| (x, y)))
        .map(|(x, y)| f.at(x, y))
        .collect()
}

#[test]
fn a_filled_run_of_cells_covers_exactly_those_cells() {
    let mut r = renderer();
    let (f, cell) = frame(&mut r, 6, 3, |r| r.fill_cells(2, 1, 3, RED));
    for col in 2..5 {
        assert!(cell_pixels(&f, cell, col, 1).iter().all(|p| *p == RED.0), "cell {col} is filled");
    }
    for (col, row) in [(1, 1), (5, 1), (2, 0), (2, 2)] {
        assert!(cell_pixels(&f, cell, col, row).iter().all(|p| *p == CLEAR.0), "cell ({col}, {row}) stays clear");
    }
}

#[test]
fn a_glyph_stays_in_its_cell_but_for_smoothing_at_the_edge() {
    let mut r = renderer();
    let (f, cell) = frame(&mut r, 4, 1, |r| r.text(1, 0, "M", 0, WHITE));
    let bright = |p: &[u8; 4]| p[0] > 200 && p[1] > 200 && p[2] > 200;
    assert!(cell_pixels(&f, cell, 1, 0).iter().filter(|p| bright(p)).count() > 10, "M is drawn");
    // A stroke may overhang its cell by a fraction of a pixel (Menlo's M does, by its
    // own design), so smoothing can tint the one column next to the cell; nothing more.
    let (cw, ch) = cell;
    for x in (0..f.w).filter(|&x| x + 1 < cw || x > 2 * cw) {
        for y in 0..ch {
            assert_eq!(f.at(x, y), CLEAR.0, "pixel ({x}, {y}) is outside the M and its edge");
        }
    }
}

#[test]
fn box_lines_cross_the_whole_cell_so_neighbours_join() {
    // Box drawing is drawn as rectangles, not font glyphs: a gap at the cell edge
    // would break a line of "─" into dashes.
    let mut r = renderer();
    let (f, (cw, ch)) = frame(&mut r, 3, 1, |r| {
        for col in 0..3 {
            r.text(col, 0, "─", 0, WHITE);
        }
    });
    let full = (0..ch).any(|y| (0..3 * cw).all(|x| f.at(x, y) == WHITE.0));
    assert!(full, "one pixel row is white from the first cell to the last");
}

#[test]
fn the_cursor_picture_is_the_block_with_the_character_in_the_background_colour() {
    // FR-VT-11, NFR-IDLE-2: the picture of the cursor layer.
    let r = renderer();
    let (cw, ch) = r.cell_size();
    let (w, h) = (cw.round() as usize, ch.round() as usize);
    let pixels = |img: &CGImage| -> (usize, Vec<u8>) {
        let data = CGImage::data_provider(Some(img)).and_then(|p| CGDataProvider::data(Some(&p))).expect("pixels");
        (CGImage::bytes_per_row(Some(img)), data.to_vec())
    };
    let plain = r.cursor_picture(w, h, RED, None).expect("a picture");
    assert_eq!((CGImage::width(Some(&plain)), CGImage::height(Some(&plain))), (w, h));
    let (stride, px) = pixels(&plain);
    // Premultiplied BGRA: every pixel is the cursor colour.
    let red_bgra = [RED.0[2], RED.0[1], RED.0[0], 255];
    assert!((0..h).all(|y| (0..w).all(|x| px[y * stride + x * 4..][..4] == red_bgra)));
    let with_b = r.cursor_picture(w, h, RED, Some(("b", CLEAR))).expect("a picture");
    let (stride, px) = pixels(&with_b);
    let dark = (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).filter(|&(x, y)| {
        let p = &px[y * stride + x * 4..][..4];
        p[2] < 60 && p[1] < 60
    });
    assert!(dark.count() > 10, "the b is drawn in the background colour over the block");
    assert_eq!(&px[..4], &red_bgra, "the corner stays the cursor colour");
}

#[test]
fn png_has_the_signature_and_the_size() {
    let out = png::encode_rgba(3, 2, &[255; 3 * 2 * 4]);
    assert_eq!(&out[..8], b"\x89PNG\r\n\x1a\n");
    assert_eq!(&out[12..16], b"IHDR");
    assert_eq!(u32::from_be_bytes(out[16..20].try_into().unwrap()), 3);
    assert_eq!(u32::from_be_bytes(out[20..24].try_into().unwrap()), 2);
}

#[test]
fn a_full_glyph_atlas_starts_over_and_the_next_frame_is_right() {
    // Thousands of different glyphs fill the atlas; it starts over and says so, and the
    // caller draws the frame once more with fresh places.
    let mut r = renderer();
    let mut reset = false;
    for chunk in ('\u{4E00}'..'\u{9FFF}').collect::<Vec<_>>().chunks(400).take(40) {
        let (cw, ch) = r.cell_size();
        r.begin(cw * 40.0, ch * 10.0, CLEAR);
        for (i, c) in chunk.iter().enumerate() {
            let mut b = [0u8; 4];
            r.text(i % 40, i / 40, c.encode_utf8(&mut b), 0, WHITE);
        }
        reset |= r.take_atlas_reset();
        if reset {
            break;
        }
    }
    assert!(reset, "the atlas filled up");
    let (f, cell) = frame(&mut r, 4, 1, |r| r.text(1, 0, "M", 0, WHITE));
    assert!(cell_pixels(&f, cell, 1, 0).iter().any(|p| p[0] > 200), "glyphs draw after the reset");
}
