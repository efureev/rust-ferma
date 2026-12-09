//! Renders a recorded byte stream as the window would show it:
//! cargo run -p ferma-app --example frame -- <recording> <out.png> [COLSxROWS]
//! FERMA_FRAME_FIND=<query>: with the find bar open (FR-HIS-6), its first match current.
use ferma_app::draw::{Frame, Layout, SelectMode, Selection, Tab, draw};
// FERMA_FRAME_FIND uses ferma_app::find and ferma_core::find by path.
use ferma_app::theme::Theme;
use ferma_core::{Config, NoScrollback, Terminal};
use ferma_proto::{FrameReader, Mirror, Msg, Status, TableMark, ViewInfo, encode_screen};
use ferma_render::{Renderer, png};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let bytes = std::fs::read(&args[1]).expect("recording");
    let (cols, rows) = args
        .get(3)
        .and_then(|s| s.split_once('x').and_then(|(c, r)| Some((c.parse().ok()?, r.parse().ok()?))))
        .unwrap_or((100usize, 30usize));
    let mut term = Terminal::new(cols, rows, Config::default());
    term.advance(&bytes, &mut NoScrollback);
    let mut out = Vec::new();
    encode_screen(&mut out, 1, &term, 0, ViewInfo::hot(&term, 0), 0..0, true, &mut TableMark::default());
    let mut reader = FrameReader::default();
    reader.read_from(&mut &out[..]).unwrap();
    let (t, p) = reader.next_frame().unwrap().unwrap();
    let Msg::Screen(u) = Msg::decode(t, p).unwrap() else { panic!() };
    let mut mirror = Mirror::default();
    mirror.apply(&u).unwrap();

    let scale = 2.0;
    let config = ferma_config::Config::default();
    let theme = Theme::from_config(&config);
    let mut r = Renderer::new(&config.font, config.font_size, scale).expect("renderer");
    let cell = r.cell_size();
    let probe = Layout::new(10_000.0, 10_000.0, cell, scale);
    let width = cols as f32 * cell.0 + 2.0 * probe.pad;
    let height = rows as f32 * cell.1 + probe.bar_h + 2.0 * probe.pad;
    let layout = Layout::new(width, height, cell, scale);
    let tabs = vec![
        Tab { id: 1, title: "vim — grid.rs".into(), status: Status::Working, ..Tab::default() },
        Tab { id: 2, title: "claude".into(), status: Status::Waiting, attention: true, ..Tab::default() },
        Tab { id: 3, title: "~/projects — zsh".into(), status: Status::Idle, activity: true, ..Tab::default() },
        Tab { id: 4, title: "cargo test".into(), status: Status::Exited, exit_code: 101, ..Tab::default() },
    ];
    let sel = Selection {
        anchor: (mirror.abs_row(2), 4),
        head: (mirror.abs_row(3), 20),
        rect: false,
        mode: SelectMode::Char,
    };
    // FR-HIS-6: the find bar and its marks, the first match the current one.
    let query = std::env::var("FERMA_FRAME_FIND").ok();
    let needle = query.as_deref().and_then(ferma_core::find::Needle::new);
    let mut spans = Vec::new();
    if let Some(n) = &needle {
        let mut s = ferma_app::find::Scratch::default();
        ferma_app::find::visible(&mirror, n, None, &mut s, &mut spans);
        if let Some(first) = spans.first().copied() {
            let current =
                ferma_app::find::Current { row: mirror.abs_row(first.y), col: first.from as u16, len: 0, index: 1 };
            ferma_app::find::visible(&mirror, n, Some(current), &mut s, &mut spans);
        }
    }
    let label = format!("1 of {}", spans.len());
    let frame = Frame {
        mirror: &mirror,
        theme: &theme,
        layout,
        tabs: &tabs,
        active: 1,
        hover_tab: Some(3),
        selection: if query.is_some() { None } else { Some(sel) },
        focused: true,
        cursor_on: true,
        marked: "",
        banner: None,
        renaming: None,
        link: None,
        flash: &[],
        chip_cells: 0,
        find: query.as_deref().map(|q| ferma_app::draw::FindBar {
            text: q,
            marked: "",
            focused: true,
            label: &label,
            spans: &spans,
        }),
    };
    draw(&mut r, &frame, &mut Vec::new());
    let rgba = r.render_to_rgba().unwrap();
    std::fs::write(&args[2], png::encode_rgba(width as usize, height as usize, &rgba)).unwrap();
    println!("{}x{} px, grid {}x{}", width, height, layout.cols, layout.rows);
}
