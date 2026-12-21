//! Frames drawn into memory and checked by their pixels (docs/architecture.md,
//! section 6.3). Pixels, not whole reference images: font smoothing differs a little
//! from one Mac to another, the places of things do not.

use ferma_render::{Renderer, Rgba, Underline, png};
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
    let with_b = r.cursor_picture(w, h, RED, Some(("b", 0, CLEAR))).expect("a picture");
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

const SHAPES: [Underline; 5] =
    [Underline::Single, Underline::Double, Underline::Curly, Underline::Dotted, Underline::Dashed];

/// FR-VT-3: the rows and columns of cells 1..4 of the middle row an underline puts ink on,
/// as one string a pixel row: '#' full, '+' part, '.' none. Nothing else of the frame is inked.
fn underlined(scale: f32, size: f32, shape: Underline) -> (Vec<String>, usize) {
    let mut r = Renderer::new("Menlo", size, scale).expect("a Metal device and the Menlo font");
    let (f, (cw, ch)) = frame(&mut r, 5, 3, |r| {
        for col in 1..4 {
            r.underline_cells(col, 1, 1, shape, WHITE);
        }
    });
    for y in 0..3 * ch {
        for x in 0..5 * cw {
            if !(cw..4 * cw).contains(&x) || !(ch..2 * ch).contains(&y) {
                assert_eq!(f.at(x, y), CLEAR.0, "{shape:?} at {scale}x: ({x}, {y}) is outside its cells");
            }
        }
    }
    let rows = (ch..2 * ch)
        .map(|y| {
            let mark = |x| match f.at(x, y) {
                p if p == WHITE.0 => '#',
                p if p == CLEAR.0 => '.',
                _ => '+',
            };
            (cw..4 * cw).map(mark).collect::<String>()
        })
        .filter(|row: &String| row.contains(['#', '+']))
        .collect();
    (rows, cw)
}

#[test]
fn every_underline_has_a_shape_of_its_own_that_goes_on_from_cell_to_cell() {
    // FR-VT-3: nvim and language servers mark errors with a wave, warnings with dots.
    for (scale, size) in [(1.0, 13.0), (2.0, 13.0), (1.0, 9.0), (2.0, 24.0)] {
        let all: Vec<(Vec<String>, usize)> = SHAPES.iter().map(|s| underlined(scale, size, *s)).collect();
        let at = format!("{scale}x, {size} pt");
        for (i, (rows, cw)) in all.iter().enumerate() {
            assert!(!rows.is_empty(), "{at}: {:?} draws something", SHAPES[i]);
            for row in rows {
                // The same in every cell: no seam between them.
                assert_eq!(row[..*cw], row[*cw..2 * cw], "{at}: {:?} {rows:#?}", SHAPES[i]);
                assert_eq!(row[..*cw], row[2 * cw..], "{at}: {:?} {rows:#?}", SHAPES[i]);
            }
            for (j, other) in all.iter().enumerate().take(i) {
                assert_ne!(rows, &other.0, "{at}: {:?} looks like {:?}", SHAPES[i], SHAPES[j]);
            }
        }
        let full = |row: &String| row.chars().all(|c| c == '#');
        let [single, double, curly, dotted, dashed] = [0, 1, 2, 3, 4].map(|i| &all[i].0);
        assert!(single.iter().all(full), "{at}: a straight line {single:#?}");
        assert!(double.len() > single.len() && double.iter().all(full), "{at}: two straight lines {double:#?}");
        // A wave: ink in every column, its height changes along the cell.
        let cw = all[2].1;
        let tops: Vec<usize> = (0..cw).filter_map(|x| curly.iter().position(|r| r.as_bytes()[x] != b'.')).collect();
        assert_eq!(tops.len(), cw, "{at}: the wave has no gaps {curly:#?}");
        assert!(tops.iter().any(|t| *t != tops[0]), "{at}: the wave goes up and down {curly:#?}");
        // Dots and dashes: gaps in every row; a dash is longer than a dot.
        let longest = |rows: &[String]| rows.iter().flat_map(|r| r.split('.')).map(str::len).max().unwrap_or(0);
        for rows in [dotted, dashed] {
            assert!(rows.iter().all(|r| r.contains('.')), "{at}: gaps {rows:#?}");
        }
        assert!(longest(dashed) > longest(dotted), "{at}: {dashed:#?} {dotted:#?}");
    }
}

#[test]
fn dots_are_whole_pixels_at_any_width_of_a_cell() {
    // FR-VT-3. Review: in a cell of 7 pixels (Menlo 11 at 1x) the dots fell between pixels and
    // ran into a grey line.
    for (scale, size) in [(1.0, 9.0), (1.0, 11.0), (1.0, 12.0), (1.0, 14.0), (1.0, 16.0), (2.0, 11.0), (2.0, 13.0)] {
        let (rows, cw) = underlined(scale, size, Underline::Dotted);
        for row in &rows {
            assert!(!row.contains('+'), "{size} pt at {scale}x, a cell of {cw}: {row}");
            let dots: Vec<usize> = row.split('.').filter(|d| !d.is_empty()).map(str::len).collect();
            let gaps: Vec<usize> = row.split('#').filter(|g| !g.is_empty()).map(str::len).collect();
            assert!(dots.iter().all(|d| *d == dots[0]), "dots of one size: {row}");
            assert!(gaps.iter().all(|g| *g >= dots[0]), "apart: {row}");
        }
    }
}

#[test]
fn the_two_lines_of_a_double_underline_stay_apart() {
    for scale in [1.0, 2.0] {
        let mut r = Renderer::new("Menlo", 13.0, scale).expect("a Metal device and the Menlo font");
        let (f, (_, ch)) = frame(&mut r, 1, 1, |r| r.underline_cells(0, 0, 1, Underline::Double, WHITE));
        let inked: Vec<bool> = (0..ch).map(|y| f.at(0, y) != CLEAR.0).collect();
        let lines = inked.iter().enumerate().filter(|(y, on)| **on && (*y == 0 || !inked[y - 1])).count();
        assert_eq!(lines, 2, "{scale}x: {inked:?}");
    }
}

#[test]
fn an_underline_over_two_cells_is_that_of_each_of_them() {
    // A wide character is underlined in one piece.
    for shape in SHAPES {
        let mut r = renderer();
        let (one, _) = frame(&mut r, 2, 1, |r| r.underline_cells(0, 0, 2, shape, WHITE));
        let (two, _) = frame(&mut r, 2, 1, |r| {
            r.underline_cells(0, 0, 1, shape, WHITE);
            r.underline_cells(1, 0, 1, shape, WHITE);
        });
        assert!(one.px == two.px, "{shape:?}");
    }
}
