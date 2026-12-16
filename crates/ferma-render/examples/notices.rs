//! Draws every kind of in-window notice (ADR-0019) on a dark and a light ground, to look at:
//! cargo run -p ferma-render --example notices -- <out.png>

use ferma_render::Rgba;
use ferma_render::notice::{NoticeIcon, NoticeSpec, notice_picture, rgba_over};

fn main() {
    let out = std::env::args().nth(1).expect("out.png");
    let kinds: [(NoticeIcon, Rgba, &str, &str, &[&str]); 8] = [
        (NoticeIcon::Progress, Rgba::rgb(0x0a, 0x84, 0xff), "Downloading Ferma 0.1.13…", "", &[]),
        (
            NoticeIcon::Done,
            Rgba::rgb(0x30, 0xd1, 0x58),
            "Connected to fermad again",
            "The tabs and their programs went on.",
            &[],
        ),
        (
            NoticeIcon::Info,
            Rgba::rgb(0x98, 0x98, 0x9d),
            "Tab 3: the disk is too slow",
            "The oldest history of this tab was dropped.",
            &[],
        ),
        (
            NoticeIcon::Warning,
            Rgba::rgb(0xff, 0x9f, 0x0a),
            "The disk is full",
            "Tab 2 (cargo test): history stays in memory (up to 8 MB, oldest rows dropped). Free some space, then try again.",
            &["Try the disk again", "Storage…"],
        ),
        (
            NoticeIcon::Error,
            Rgba::rgb(0xff, 0x45, 0x3a),
            "fermad has stopped",
            "Its sessions have ended. Start it again to go on.",
            &["Start fermad"],
        ),
        (
            NoticeIcon::Offer,
            Rgba::rgb(0x0a, 0x84, 0xff),
            "Ferma 0.1.13 is out",
            "This is 0.1.12. The tabs and their programs go on through the update.",
            &["Update", "Skip This Version"],
        ),
        (
            NoticeIcon::Shield,
            Rgba::rgb(0xff, 0xd6, 0x0a),
            "A program copied to the clipboard",
            "The program in tab 2 copied 312 bytes. Paste them only if you expect them.",
            &[],
        ),
        (
            NoticeIcon::Warning,
            Rgba::rgb(0xff, 0x9f, 0x0a),
            "Some settings are not used",
            "Lines of the settings file that cannot be used: font_size = 300 (6–72); theme = \"nope\" (no theme of that name).",
            &["Open the file"],
        ),
    ];
    // Two columns: dark ground and cards, light ground and cards.
    let grounds = [[30u8, 30, 30], [242, 242, 242]];
    let (pad, gap) = (40usize, 48usize);
    let cols: Vec<Vec<(usize, usize, Vec<u8>)>> = [true, false]
        .iter()
        .zip(grounds)
        .map(|(&dark, ground)| {
            kinds
                .iter()
                .map(|(icon, status, title, body, buttons)| {
                    let p = notice_picture(&NoticeSpec {
                        title: title.to_string(),
                        body: body.to_string(),
                        icon: *icon,
                        status: *status,
                        dark,
                        card: if dark { Rgba::rgb(0x31, 0x31, 0x31) } else { Rgba::rgb(0xfd, 0xfd, 0xfd) },
                        title_color: if dark { Rgba::rgb(0xd8, 0xd8, 0xd8) } else { Rgba::rgb(0x38, 0x3a, 0x42) },
                        text_color: if dark { Rgba::rgb(0xa6, 0xa6, 0xa6) } else { Rgba::rgb(0x73, 0x75, 0x7a) },
                        buttons: buttons.iter().map(|b| b.to_string()).collect(),
                        primary: true,
                        spare: None,
                        close: true,
                        width: 380.0,
                        scale: 2.0,
                    })
                    .expect("a card");
                    rgba_over(&p.image, ground).expect("pixels")
                })
                .collect()
        })
        .collect();
    let col_w = 760 + 2 * pad;
    let col_h = |c: &Vec<(usize, usize, Vec<u8>)>| c.iter().map(|x| x.1 + gap).sum::<usize>() + gap;
    let (w, h) = (2 * col_w, col_h(&cols[0]).max(col_h(&cols[1])));
    let mut img = vec![0u8; w * h * 4];
    for (i, ground) in grounds.iter().enumerate() {
        for y in 0..h {
            for x in i * col_w..(i + 1) * col_w {
                img[(y * w + x) * 4..][..4].copy_from_slice(&[ground[0], ground[1], ground[2], 255]);
            }
        }
        let mut top = gap;
        for (cw, ch, px) in &cols[i] {
            for y in 0..*ch {
                let dst = ((top + y) * w + i * col_w + pad) * 4;
                img[dst..dst + cw * 4].copy_from_slice(&px[y * cw * 4..(y + 1) * cw * 4]);
            }
            top += ch + gap;
        }
    }
    std::fs::write(&out, ferma_render::png::encode_rgba(w, h, &img)).unwrap();
    eprintln!("{w}x{h}");
}
