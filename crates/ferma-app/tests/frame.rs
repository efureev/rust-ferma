//! A frame's pixels, without a window: what the screen shows where (docs/tz.md).
#![allow(unsafe_code)]

use std::alloc::{GlobalAlloc, Layout as Block, System};
use std::cell::Cell;

use ferma_app::draw::{self, FindBar, Frame, Layout};
use ferma_app::theme::Theme;
use ferma_core::{Config, NoScrollback, Terminal};
use ferma_proto::{FrameReader, Mirror, Msg, TableMark, ViewInfo, encode_screen};
use ferma_render::Renderer;

thread_local! {
    static TAKEN: Cell<usize> = const { Cell::new(0) };
}

/// Counts what this thread takes from the heap.
struct Count;

// SAFETY: every call goes to the system's allocator as it came; the counter is a plain cell.
unsafe impl GlobalAlloc for Count {
    unsafe fn alloc(&self, b: Block) -> *mut u8 {
        let _ = TAKEN.try_with(|n| n.set(n.get() + 1));
        // SAFETY: as the caller promises.
        unsafe { System.alloc(b) }
    }
    unsafe fn dealloc(&self, p: *mut u8, b: Block) {
        // SAFETY: as the caller promises.
        unsafe { System.dealloc(p, b) }
    }
    unsafe fn realloc(&self, p: *mut u8, b: Block, n: usize) -> *mut u8 {
        let _ = TAKEN.try_with(|n| n.set(n.get() + 1));
        // SAFETY: as the caller promises.
        unsafe { System.realloc(p, b, n) }
    }
}

#[global_allocator]
static HEAP: Count = Count;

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

struct Picture {
    px: Vec<u8>,
    layout: Layout,
}

impl Picture {
    /// The pixels of a cell, row by row.
    fn cell(&self, col: usize, row: usize) -> Vec<[u8; 3]> {
        let (l, stride) = (&self.layout, self.layout.width as usize);
        let (ox, oy) = l.grid_origin();
        let (w, h) = (l.cell_w as usize, l.cell_h as usize);
        let (x0, y0) = (ox as usize + col * w, oy as usize + row * h);
        let at = |x: usize, y: usize| ((y0 + y) * stride + x0 + x) * 4;
        (0..h)
            .flat_map(|y| (0..w).map(move |x| at(x, y)))
            .map(|i| [self.px[i], self.px[i + 1], self.px[i + 2]])
            .collect()
    }
}

fn frame<'a>(m: &'a Mirror, theme: &'a Theme, layout: Layout) -> Frame<'a> {
    Frame {
        mirror: m,
        theme,
        layout,
        selection: None,
        focused: true,
        cursor_on: false,
        marked: "",
        link: None,
        find: None,
    }
}

fn paint(r: &mut Renderer, m: &Mirror, with: impl Fn(&mut Frame<'_>)) -> Picture {
    let theme = Theme::from_config(&ferma_config::Config::default());
    let layout = Layout::new(700.0, 300.0, r.cell_size(), 2.0);
    let mut f = frame(m, &theme, layout);
    with(&mut f);
    draw::paint(r, &f);
    Picture { px: r.render_to_rgba().unwrap(), layout }
}

fn renderer() -> Renderer {
    Renderer::new("Menlo", 13.0, 2.0).unwrap()
}

#[test]
fn a_composition_stands_in_place_of_the_text_there() {
    // FR-IN-3, review: in the middle of a line both showed at once.
    let mut r = renderer();
    let over = mirror(b"MMMMMM\x1b[1;3H", 20, 3);
    let alone = mirror(b"MM\x1b[1;5HMM\x1b[1;3H", 20, 3);
    let (a, b) = (paint(&mut r, &over, |f| f.marked = "ie"), paint(&mut r, &alone, |f| f.marked = "ie"));
    for col in 0..6 {
        assert_eq!(a.cell(col, 0), b.cell(col, 0), "column {col}");
    }
}

#[test]
fn a_composition_at_the_right_edge_shows() {
    // FR-IN-3, review: nothing of it was drawn; one longer than the row shows its end.
    let mut r = renderer();
    let m = mirror("a".repeat(39).as_bytes(), 40, 3);
    let plain = paint(&mut r, &m, |_| {});
    let with = paint(&mut r, &m, |f| f.marked = "かな");
    let cols = with.layout.cols.min(40);
    assert!((cols - 4..cols).all(|x| with.cell(x, 0) != plain.cell(x, 0)));
    assert_eq!(with.cell(cols - 5, 0), plain.cell(cols - 5, 0));
    let _ = paint(&mut r, &m, |f| {
        f.marked = "かかかかかかかかかかかかかかかかかかかかかかかかかかかかかかかかかかかかかかかかかかかか"
    });
}

#[test]
fn the_block_cursor_covers_a_bold_letter_of_its_own_colour() {
    // Review: the letter stood out around the one in the colour of the ground.
    let mut r = renderer();
    let m = mirror(b"\x1b[1;31mM\x1b[0m\x1b[1;1H", 20, 3);
    let red = |p: &Picture| p.cell(0, 0).iter().filter(|c| i32::from(c[0]) - i32::from(c[1]) > 40).count();
    assert!(red(&paint(&mut r, &m, |_| {})) > 20, "the letter is red");
    assert_eq!(red(&paint(&mut r, &m, |f| f.cursor_on = true)), 0);
}

#[test]
fn a_line_stands_at_the_left_of_the_find_bar() {
    // FR-HIS-6, review: it was drawn at the top of the window, under the tab bar.
    let mut r = renderer();
    let m = mirror(b"", 60, 5);
    let bar = FindBar { text: "x", marked: "", focused: false, label: "", spans: &[] };
    let p = paint(&mut r, &m, |f| f.find = Some(bar));
    let theme = Theme::from_config(&ferma_config::Config::default());
    let at = draw::find_layout(p.layout.cols).unwrap();
    assert_eq!(p.cell(at.x0, 0)[0][..], theme.bar_dim.0[..3]);
}

#[test]
fn box_characters_take_nothing_from_the_heap() {
    // Invariant 1, review: each took a list of its rectangles in every frame.
    let mut r = renderer();
    let theme = Theme::from_config(&ferma_config::Config::default());
    let layout = Layout::new(700.0, 300.0, r.cell_size(), 2.0);
    let mut taken = |text: &str| {
        let m = mirror(text.repeat(4).as_bytes(), 40, 5);
        let f = frame(&m, &theme, layout);
        (0..3).for_each(|_| draw::paint(&mut r, &f));
        let before = TAKEN.get();
        draw::paint(&mut r, &f);
        TAKEN.get() - before
    };
    let (letters, boxes) = (taken("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\r\n"), taken("─│┌█▀▄═║╬╋─│┌█▀▄═║╬╋─│┌█▀▄═║╬╋\r\n"));
    assert!(boxes <= letters + 1, "{boxes} for a frame of boxes, {letters} for one of letters");
}

#[test]
fn a_screen_of_more_clusters_than_the_cache_keeps_is_drawn_right() {
    // Review: the cache started over in the middle of a frame, twice, and glyphs came from places
    // of others; every frame made all of them anew.
    let mut r = Renderer::new("Menlo", 6.0, 1.0).unwrap();
    let marks: Vec<char> = (0x300u32..0x345).filter_map(char::from_u32).collect();
    let text: String =
        marks.iter().flat_map(|a| marks.iter().map(move |b| ['o', *a, *b])).take(4500).flatten().collect();
    let m = mirror(text.as_bytes(), 200, 30);
    let theme = Theme::from_config(&ferma_config::Config::default());
    let (w, h) = r.cell_size();
    let layout = Layout::new((200.0 * w + 20.0).ceil(), (30.0 * h + 80.0).ceil(), (w, h), 1.0);
    let f = frame(&m, &theme, layout);
    draw::paint(&mut r, &f);
    let first = r.render_to_rgba().unwrap();
    for _ in 0..3 {
        draw::draw(&mut r, &f);
        assert!(!r.take_atlas_reset(), "kept from frame to frame");
        assert!(r.render_to_rgba().unwrap() == first);
    }
}
