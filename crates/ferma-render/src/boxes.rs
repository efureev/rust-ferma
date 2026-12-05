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

/// Rectangles (x, y, w, h, alpha 0..=255) in a cell of `w` x `h` pixels, or None
/// when the character is not drawn here.
pub fn shapes(c: char, w: f32, h: f32, light: f32) -> Option<Vec<[f32; 5]>> {
    let cp = c as u32;
    let mut out = Vec::new();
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
