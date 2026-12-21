//! Box drawing and block elements (U+2500–U+259F) drawn as rectangles, so that
//! lines join across cells without gaps whatever the font (FR-VT-15).

/// Weight of one arm from the cell centre: 0 none, 1 light, 2 heavy, 3 double.
type Arms = [u8; 4]; // up, right, down, left

fn arms(c: u32) -> Option<Arms> {
    const L: u8 = 1;
    const H: u8 = 2;
    const D: u8 = 3;
    Some(match c {
        0x2500 | 0x2504 | 0x2508 | 0x254C => [0, L, 0, L],
        0x2501 | 0x2505 | 0x2509 | 0x254D => [0, H, 0, H],
        0x2502 | 0x2506 | 0x250A | 0x254E => [L, 0, L, 0],
        0x2503 | 0x2507 | 0x250B | 0x254F => [H, 0, H, 0],
        0x250C => [0, L, L, 0],
        0x250D => [0, H, L, 0],
        0x250E => [0, L, H, 0],
        0x250F => [0, H, H, 0],
        0x2510 => [0, 0, L, L],
        0x2511 => [0, 0, L, H],
        0x2512 => [0, 0, H, L],
        0x2513 => [0, 0, H, H],
        0x2514 => [L, L, 0, 0],
        0x2515 => [L, H, 0, 0],
        0x2516 => [H, L, 0, 0],
        0x2517 => [H, H, 0, 0],
        0x2518 => [L, 0, 0, L],
        0x2519 => [L, 0, 0, H],
        0x251A => [H, 0, 0, L],
        0x251B => [H, 0, 0, H],
        0x251C => [L, L, L, 0],
        0x251D => [L, H, L, 0],
        0x2520 => [H, L, H, 0],
        0x2523 => [H, H, H, 0],
        0x2524 => [L, 0, L, L],
        0x2525 => [L, 0, L, H],
        0x2528 => [H, 0, H, L],
        0x252B => [H, 0, H, H],
        0x252C => [0, L, L, L],
        0x252F => [0, H, L, H],
        0x2530 => [0, L, H, L],
        0x2533 => [0, H, H, H],
        0x2534 => [L, L, 0, L],
        0x2537 => [L, H, 0, H],
        0x2538 => [H, L, 0, L],
        0x253B => [H, H, 0, H],
        0x253C => [L, L, L, L],
        0x253F => [L, H, L, H],
        0x2542 => [H, L, H, L],
        0x254B => [H, H, H, H],
        0x2550 => [0, D, 0, D],
        0x2551 => [D, 0, D, 0],
        0x2552 => [0, D, L, 0],
        0x2553 => [0, L, D, 0],
        0x2554 => [0, D, D, 0],
        0x2555 => [0, 0, L, D],
        0x2556 => [0, 0, D, L],
        0x2557 => [0, 0, D, D],
        0x2558 => [L, D, 0, 0],
        0x2559 => [D, L, 0, 0],
        0x255A => [D, D, 0, 0],
        0x255B => [L, 0, 0, D],
        0x255C => [D, 0, 0, L],
        0x255D => [D, 0, 0, D],
        0x255E => [L, D, L, 0],
        0x255F => [D, L, D, 0],
        0x2560 => [D, D, D, 0],
        0x2561 => [L, 0, L, D],
        0x2562 => [D, 0, D, L],
        0x2563 => [D, 0, D, D],
        0x2564 => [0, D, L, D],
        0x2565 => [0, L, D, L],
        0x2566 => [0, D, D, D],
        0x2567 => [L, D, 0, D],
        0x2568 => [D, L, 0, L],
        0x2569 => [D, D, 0, D],
        0x256A => [L, D, L, D],
        0x256B => [D, L, D, L],
        0x256C => [D, D, D, D],
        // Rounded corners as square ones: they join their lines exactly.
        0x256D => [0, L, L, 0],
        0x256E => [0, 0, L, L],
        0x256F => [L, 0, 0, L],
        0x2570 => [L, L, 0, 0],
        0x2574 => [0, 0, 0, L],
        0x2575 => [L, 0, 0, 0],
        0x2576 => [0, L, 0, 0],
        0x2577 => [0, 0, L, 0],
        0x2578 => [0, 0, 0, H],
        0x2579 => [H, 0, 0, 0],
        0x257A => [0, H, 0, 0],
        0x257B => [0, 0, H, 0],
        0x257C => [0, H, 0, L],
        0x257D => [L, 0, H, 0],
        0x257E => [0, L, 0, H],
        0x257F => [H, 0, L, 0],
        _ => return None,
    })
}

/// The rectangles of a character: two for each of its four arms at most (double lines). Not on the
/// heap: a frame of a program that draws boxes has thousands (invariant 1).
#[derive(Default)]
pub struct Shapes {
    n: usize,
    rects: [[f32; 5]; 8],
}

impl Shapes {
    fn push(&mut self, r: [f32; 5]) {
        self.rects[self.n] = r;
        self.n += 1;
    }
}

impl std::ops::Deref for Shapes {
    type Target = [[f32; 5]];

    fn deref(&self) -> &[[f32; 5]] {
        &self.rects[..self.n]
    }
}

/// Rectangles (x, y, w, h, alpha 0..=255) in a cell of `w` x `h` pixels, or None
/// when the character is not drawn here.
pub fn shapes(c: char, w: f32, h: f32, light: f32) -> Option<Shapes> {
    let cp = c as u32;
    let mut out = Shapes::default();
    if let Some(a) = arms(cp) {
        let heavy = (light * 2.0).round();
        let (cx, cy) = ((w / 2.0).floor(), (h / 2.0).floor());
        let thick = |k: u8| if k == 2 { heavy } else { light };
        // Vertical arms.
        for (k, from, to) in [(a[0], 0.0, cy), (a[2], cy, h)] {
            match k {
                0 => {}
                3 => {
                    out.push([cx - light * 1.5, from, light, to - from + if from == 0.0 { light } else { 0.0 }, 255.0]);
                    out.push([cx + light * 0.5, from, light, to - from + if from == 0.0 { light } else { 0.0 }, 255.0]);
                }
                k => {
                    let t = thick(k);
                    let extra = if from == 0.0 { t } else { 0.0 };
                    out.push([cx - (t / 2.0).floor(), from, t, to - from + extra, 255.0]);
                }
            }
        }
        // Horizontal arms.
        for (k, from, to) in [(a[3], 0.0, cx), (a[1], cx, w)] {
            match k {
                0 => {}
                3 => {
                    out.push([from, cy - light * 1.5, to - from + if from == 0.0 { light } else { 0.0 }, light, 255.0]);
                    out.push([from, cy + light * 0.5, to - from + if from == 0.0 { light } else { 0.0 }, light, 255.0]);
                }
                k => {
                    let t = thick(k);
                    let extra = if from == 0.0 { t } else { 0.0 };
                    out.push([from, cy - (t / 2.0).floor(), to - from + extra, t, 255.0]);
                }
            }
        }
        return Some(out);
    }
    let eighth_h = h / 8.0;
    let eighth_w = w / 8.0;
    match cp {
        0x2580 => out.push([0.0, 0.0, w, (h / 2.0).round(), 255.0]),
        0x2581..=0x2588 => {
            let n = (cp - 0x2580) as f32;
            let top = (h - n * eighth_h).round();
            out.push([0.0, top, w, h - top, 255.0]);
        }
        0x2589..=0x258F => {
            let n = (0x2590 - cp) as f32;
            out.push([0.0, 0.0, (n * eighth_w).round(), h, 255.0]);
        }
        0x2590 => {
            let half = (w / 2.0).round();
            out.push([half, 0.0, w - half, h, 255.0]);
        }
        0x2591 => out.push([0.0, 0.0, w, h, 64.0]),
        0x2592 => out.push([0.0, 0.0, w, h, 128.0]),
        0x2593 => out.push([0.0, 0.0, w, h, 192.0]),
        0x2594 => out.push([0.0, 0.0, w, eighth_h.round(), 255.0]),
        0x2595 => {
            let x = (w - eighth_w).round();
            out.push([x, 0.0, w - x, h, 255.0]);
        }
        0x2596..=0x259F => {
            // Quadrants: bits upper-left, upper-right, lower-left, lower-right.
            const Q: [u8; 10] = [0b0010, 0b0001, 0b1000, 0b1011, 0b1001, 0b1110, 0b1101, 0b0100, 0b0110, 0b0111];
            let q = Q[(cp - 0x2596) as usize];
            let (hw, hh) = ((w / 2.0).round(), (h / 2.0).round());
            if q & 0b1000 != 0 {
                out.push([0.0, 0.0, hw, hh, 255.0]);
            }
            if q & 0b0100 != 0 {
                out.push([hw, 0.0, w - hw, hh, 255.0]);
            }
            if q & 0b0010 != 0 {
                out.push([0.0, hh, hw, h - hh, 255.0]);
            }
            if q & 0b0001 != 0 {
                out.push([hw, hh, w - hw, h - hh, 255.0]);
            }
        }
        _ => return None,
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    // A cell where every rectangle falls on whole pixels: light lines 2 px, heavy 4 px.
    const W: usize = 10;
    const H: usize = 20;
    const LIGHT: f32 = 2.0;

    /// Alpha of each pixel, by whether its centre falls in a rectangle.
    fn paint(c: char) -> Option<Vec<u8>> {
        let rects = shapes(c, W as f32, H as f32, LIGHT)?;
        let mut px = vec![0u8; W * H];
        for &[x, y, w, h, a] in rects.iter() {
            for py in 0..H {
                for qx in 0..W {
                    let (cx, cy) = (qx as f32 + 0.5, py as f32 + 0.5);
                    if cx >= x && cx < x + w && cy >= y && cy < y + h {
                        px[py * W + qx] = px[py * W + qx].max(a as u8);
                    }
                }
            }
        }
        Some(px)
    }

    fn all() -> impl Iterator<Item = char> {
        (0x2500..=0x259F).filter_map(char::from_u32)
    }

    #[test]
    fn every_shape_stays_inside_its_cell() {
        for (w, h, light) in [(8.0, 16.0, 1.0), (9.0, 19.0, 1.0), (17.0, 34.0, 2.0), (W as f32, H as f32, LIGHT)] {
            for c in all() {
                for &[x, y, rw, rh, a] in shapes(c, w, h, light).unwrap_or_default().iter() {
                    let inside = x >= 0.0 && y >= 0.0 && rw >= 0.0 && rh >= 0.0 && x + rw <= w && y + rh <= h;
                    assert!(inside, "{c:?} in {w}x{h}: [{x}, {y}, {rw}, {rh}]");
                    assert!((0.0..=255.0).contains(&a));
                }
            }
        }
    }

    #[test]
    fn lines_reach_the_edges_they_point_to_and_no_others() {
        for c in all() {
            let Some(a) = arms(c as u32) else { continue };
            let px = paint(c).unwrap();
            let row = |y: usize| (0..W).any(|x| px[y * W + x] > 0);
            let col = |x: usize| (0..H).any(|y| px[y * W + x] > 0);
            let got = [row(0), col(W - 1), row(H - 1), col(0)];
            assert_eq!(got, a.map(|k| k > 0), "{c:?}: up, right, down, left");
        }
    }

    #[test]
    fn a_line_meets_the_same_line_in_the_next_cell() {
        // FR-VT-15: the pixels at the right edge of "─" are those at the left edge of "┤",
        // for every pair of arms of one weight, so lines join without steps or gaps.
        for weight in 1..=3u8 {
            let mut rows = Vec::new();
            let mut cols = Vec::new();
            for c in all() {
                let Some(a) = arms(c as u32) else { continue };
                let px = paint(c).unwrap();
                let at_col = |x: usize| (0..H).map(|y| px[y * W + x]).collect::<Vec<_>>();
                let at_row = |y: usize| px[y * W..(y + 1) * W].to_vec();
                if a[1] == weight {
                    rows.push((c, at_col(W - 1)));
                }
                if a[3] == weight {
                    rows.push((c, at_col(0)));
                }
                if a[0] == weight {
                    cols.push((c, at_row(0)));
                }
                if a[2] == weight {
                    cols.push((c, at_row(H - 1)));
                }
            }
            for set in [&rows, &cols] {
                let (first, edge) = &set[0];
                for (c, other) in set.iter() {
                    assert_eq!(other, edge, "weight {weight}: {c:?} does not meet {first:?}");
                }
            }
        }
    }

    #[test]
    fn blocks_fill_their_part_of_the_cell() {
        let count = |c: char| paint(c).unwrap().iter().filter(|&&a| a > 0).count();
        assert_eq!(count('█'), W * H);
        assert_eq!(count('▀'), W * H / 2);
        assert_eq!(count('▐'), W * H / 2);
        // Lower eighths grow from the bottom, left eighths from the left.
        let lower: Vec<usize> = ('▁'..='█').map(count).collect();
        assert!(lower.windows(2).all(|p| p[0] < p[1]), "{lower:?}");
        let px = paint('▄').unwrap();
        assert!((0..W).all(|x| px[(H - 1) * W + x] > 0 && px[x] == 0));
        let left: Vec<usize> = ('▉'..='▏').map(count).collect();
        assert!(left.windows(2).all(|p| p[0] > p[1]), "{left:?}");
        let px = paint('▌').unwrap();
        assert!((0..H).all(|y| px[y * W] > 0 && px[y * W + W - 1] == 0));
        // Shades: the whole cell, lighter to darker.
        let shade = |c| paint(c).unwrap();
        assert!(shade('░').iter().all(|&a| a == 64));
        assert!(shade('▒').iter().all(|&a| a == 128));
        assert!(shade('▓').iter().all(|&a| a == 192));
    }

    #[test]
    fn quadrants_are_the_ones_in_their_names() {
        // Upper left, upper right, lower left, lower right.
        let want = [
            ('▖', [0, 0, 1, 0]),
            ('▗', [0, 0, 0, 1]),
            ('▘', [1, 0, 0, 0]),
            ('▙', [1, 0, 1, 1]),
            ('▚', [1, 0, 0, 1]),
            ('▛', [1, 1, 1, 0]),
            ('▜', [1, 1, 0, 1]),
            ('▝', [0, 1, 0, 0]),
            ('▞', [0, 1, 1, 0]),
            ('▟', [0, 1, 1, 1]),
        ];
        for (c, q) in want {
            let px = paint(c).unwrap();
            let at = |x: usize, y: usize| u8::from(px[y * W + x] > 0);
            let got = [at(W / 4, H / 4), at(3 * W / 4, H / 4), at(W / 4, 3 * H / 4), at(3 * W / 4, 3 * H / 4)];
            assert_eq!(got, q, "{c:?}");
            let filled = px.iter().filter(|&&a| a > 0).count();
            assert_eq!(filled, q.iter().sum::<u8>() as usize * W * H / 4, "{c:?} fills whole quadrants");
        }
    }

    #[test]
    fn characters_without_a_shape_are_left_to_the_font() {
        for c in ['a', '╱', '╲', '╳', ' ', '\u{25A0}'] {
            assert!(shapes(c, 10.0, 20.0, 2.0).is_none(), "{c:?}");
        }
    }
}
