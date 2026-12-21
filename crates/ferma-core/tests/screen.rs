//! Bytes in, screen out. Each test names the requirement it covers (docs/tz.md).

mod common;

use common::{Collect, feed, screen, term, term_with_history};
use ferma_core::{
    Attrs, CellKind, Color, Config, CursorShape, Event, Modes, NoScrollback, Progress, RowFlags, Terminal,
    UnderlineStyle,
};

#[test]
fn prints_text_and_crlf() {
    let mut t = term(10, 3);
    feed(&mut t, "hello\r\nworld");
    assert_eq!(screen(&t), "hello\nworld");
    assert_eq!((t.cursor().x, t.cursor().y), (5, 1));
}

#[test]
fn pending_wrap_waits_for_next_printable() {
    // FR-VT-2: writing the last column does not wrap until another character arrives.
    let mut t = term(5, 3);
    feed(&mut t, "abcde");
    assert_eq!((t.cursor().x, t.cursor().y), (4, 0));
    feed(&mut t, "\r\n");
    assert_eq!(screen(&t), "abcde");
    feed(&mut t, "12345f");
    assert_eq!(screen(&t), "abcde\n12345\nf");
    assert!(t.row_flags(1).contains(RowFlags::WRAPPED));
    assert!(!t.row_flags(0).contains(RowFlags::WRAPPED));
}

#[test]
fn autowrap_off_overwrites_last_column() {
    let mut t = term(5, 2);
    feed(&mut t, "\x1b[?7labcdefg");
    assert_eq!(screen(&t), "abcdg");
}

#[test]
fn cursor_addressing_and_erase() {
    let mut t = term(6, 3);
    feed(&mut t, "aaaaaa\r\nbbbbbb\r\ncccccc");
    feed(&mut t, "\x1b[2;3H\x1b[K");
    assert_eq!(screen(&t), "aaaaaa\nbb\ncccccc");
    feed(&mut t, "\x1b[1J");
    assert_eq!(screen(&t), "\n\ncccccc");
    feed(&mut t, "\x1b[2J");
    assert_eq!(screen(&t), "");
}

#[test]
fn erase_uses_background_colour() {
    // BCE: erased cells keep the current background.
    let mut t = term(4, 1);
    feed(&mut t, "\x1b[44m\x1b[2K");
    let style = t.styles().get(t.row(0)[0].style());
    assert_eq!(style.bg, Color::indexed(4));
}

#[test]
fn sgr_colours_and_attributes() {
    // FR-VT-3
    let mut t = term(10, 1);
    feed(&mut t, "\x1b[1;3;4:3;38;5;200;48;2;1;2;3;58:2::9:8:7mX\x1b[0mY\x1b[38:2:10:20:30;91mZ");
    let s = *t.styles().get(t.row(0)[0].style());
    assert!(s.attrs.contains(Attrs::BOLD) && s.attrs.contains(Attrs::ITALIC));
    assert_eq!(s.attrs.underline(), UnderlineStyle::Curly);
    assert_eq!(s.fg, Color::indexed(200));
    assert_eq!(s.bg, Color::rgb(1, 2, 3));
    assert_eq!(s.underline_color, Color::rgb(9, 8, 7));
    assert_eq!(t.row(0)[1].style().0, 0, "reset gives the default style");
    let z = *t.styles().get(t.row(0)[2].style());
    assert_eq!(z.fg, Color::indexed(9), "the later colour wins");
}

#[test]
fn identical_styles_share_one_id() {
    let mut t = term(4, 1);
    feed(&mut t, "\x1b[31ma\x1b[0m\x1b[31mb");
    assert_eq!(t.row(0)[0].style(), t.row(0)[1].style());
    assert_eq!(t.styles().len(), 2);
}

#[test]
fn style_table_stays_bounded_with_many_colours() {
    // NFR-MEM-2: a truecolor gradient does not grow the style table without bound;
    // history rows that hold too many distinct styles move to the scrollback sink.
    let mut t = term(80, 24);
    let mut sink = Collect::default();
    let mut s = String::new();
    for i in 0..200_000u32 {
        s.push_str(&format!("\x1b[38;2;{};{};{}m#", i % 256, (i / 256) % 256, i / 65536));
    }
    t.advance(s.as_bytes(), &mut sink);
    assert!(t.styles().len() <= 16 * 1024, "styles: {}", t.styles().len());
    assert!(!sink.0.is_empty(), "crowded history was moved out");
    // The visible cells still decode to the colours that were printed last.
    let last = t.cursor();
    let cell = t.row(last.y)[last.x];
    let i = 199_999u32;
    assert_eq!(
        t.styles().get(cell.style()).fg,
        Color::rgb((i % 256) as u8, ((i / 256) % 256) as u8, (i / 65536) as u8)
    );
}

#[test]
fn scrolling_fills_history_then_evicts_oldest() {
    // FR-HIS-2: rows leaving hot history go to the scrollback sink in order.
    let mut t = term_with_history(10, 3, 5);
    let mut sink = Collect::default();
    for i in 0..20 {
        t.advance(format!("line{i}\r\n").as_bytes(), &mut sink);
    }
    assert_eq!(t.history_len(), 5);
    let evicted: Vec<_> = sink.0.iter().map(|(_, s)| s.as_str()).collect();
    assert_eq!(evicted, (0..13).map(|i| format!("line{i}")).collect::<Vec<_>>());
    assert_eq!(sink.0[12].0, 12, "absolute row numbers");
    let hist: Vec<String> = (0..5)
        .map(|i| t.history_row(i).iter().map(|c| c.char().unwrap_or(' ')).collect::<String>().trim_end().to_string())
        .collect();
    assert_eq!(hist, ["line13", "line14", "line15", "line16", "line17"]);
    assert_eq!(screen(&t), "line18\nline19");
    assert_eq!(t.first_abs_row(), 13);
}

#[test]
fn scroll_region_keeps_rows_outside() {
    let mut t = term(5, 4);
    feed(&mut t, "top\r\na\r\nb\r\nbot");
    feed(&mut t, "\x1b[2;3r\x1b[3;1H\nc");
    assert_eq!(screen(&t), "top\nb\nc\nbot");
    assert_eq!(t.history_len(), 0, "region scrolls do not feed history");
}

#[test]
fn a_region_from_the_first_row_scrolls_into_history() {
    // FR-VT-17: as apt keeps its progress on the last row; Alacritty and Ghostty do so.
    let hist = |t: &ferma_core::Terminal| -> Vec<String> {
        (0..t.history_len())
            .map(|i| {
                t.history_row(i).iter().map(|c| c.char().unwrap_or(' ')).collect::<String>().trim_end().to_string()
            })
            .collect()
    };
    let mut t = term_with_history(8, 5, 100);
    feed(&mut t, "a\r\nb\r\nc\r\nd\x1b[5;1Hbar\x1b[1;4r\x1b[4;1H");
    feed(&mut t, "\ne\r\nf");
    assert_eq!(hist(&t), ["a", "b"], "LF at the region's bottom");
    assert_eq!(screen(&t), "c\nd\ne\nf\nbar", "the row below stays");
    // SU 2, and IND and NEL: the same.
    feed(&mut t, "\x1b[2S\x1bD\x1bE");
    assert_eq!(hist(&t), ["a", "b", "c", "d", "e", "f"]);
    assert_eq!(screen(&t), "\n\n\n\nbar");
    // SU larger than the region: the region's rows, no more.
    let mut big = term_with_history(8, 5, 100);
    feed(&mut big, "a\r\nb\r\nc\r\nd\r\nbar\x1b[1;3r\x1b[9S");
    assert_eq!(hist(&big), ["a", "b", "c"]);
    assert_eq!(screen(&big), "\n\n\nd\nbar");

    // DL at the first row moves rows in place; a region below the first row scrolls in place;
    // so does any region on the alternate screen.
    let mut dl = term_with_history(8, 5, 100);
    feed(&mut dl, "a\r\nb\r\nc\x1b[1;4r\x1b[1;1H\x1b[M");
    assert_eq!((dl.history_len(), screen(&dl)), (0, "b\nc".to_string()));
    let mut below = term_with_history(8, 5, 100);
    feed(&mut below, "a\r\nb\r\nc\x1b[2;4r\x1b[4;1H\n\n");
    assert_eq!(below.history_len(), 0);
    let mut alt = term_with_history(8, 5, 100);
    feed(&mut alt, "\x1b[?1049ha\r\nb\x1b[1;4r\x1b[4;1H\n\n\n");
    assert_eq!(alt.history_len(), 0);
    feed(&mut alt, "\x1b[r\x1b[?1049l");
    assert_eq!(alt.history_len(), 0, "nothing of the alternate screen after it");

    // Review: a line wrapped at the region's bottom stays one line in the history (FR-VT-13).
    let mut w = term_with_history(8, 5, 100);
    feed(&mut w, "\x1b[5;1Hbar\x1b[1;4r\x1b[4;1H0123456789ab\r\n\n\n\n");
    let h = w.history_len();
    assert_eq!(hist(&w)[h - 2..], ["01234567", "89ab"]);
    assert!(w.history_row_flags(h - 2).contains(RowFlags::WRAPPED), "the wrap kept");
    assert!(!w.history_row_flags(h - 1).contains(RowFlags::WRAPPED));

    // Without history kept, the rows go as the whole screen's do.
    let mut none = term_with_history(8, 5, 0);
    feed(&mut none, "a\r\nb\r\nc\r\nd\x1b[5;1Hbar\x1b[1;4r\x1b[4;1H\n\n");
    assert_eq!((none.history_len(), screen(&none)), (0, "c\nd\n\n\nbar".to_string()));
}

#[test]
fn insert_and_delete_lines() {
    let mut t = term(3, 4);
    feed(&mut t, "1\r\n2\r\n3\r\n4\x1b[2;1H\x1b[L");
    assert_eq!(screen(&t), "1\n\n2\n3");
    feed(&mut t, "\x1b[2M");
    assert_eq!(screen(&t), "1\n3");
}

#[test]
fn insert_delete_erase_chars() {
    let mut t = term(6, 1);
    feed(&mut t, "abcdef\x1b[1;2H\x1b[2@");
    assert_eq!(screen(&t), "a  bcd");
    feed(&mut t, "\x1b[3P");
    assert_eq!(screen(&t), "acd");
    feed(&mut t, "\x1b[1;1H\x1b[2X");
    assert_eq!(screen(&t), "  d");
}

#[test]
fn insert_mode_shifts_text() {
    let mut t = term(6, 1);
    feed(&mut t, "abc\x1b[1;1H\x1b[4hX\x1b[4lY");
    assert_eq!(screen(&t), "XYbc");
}

#[test]
fn alternate_screen_preserves_primary() {
    // FR-VT-4, AT-5: the alternate screen does not touch primary content or history.
    let mut t = term_with_history(8, 3, 10);
    feed(&mut t, "shell$ \x1b[?1049h\x1b[Hvim here");
    assert!(t.modes().contains(Modes::ALT_SCREEN));
    assert_eq!(screen(&t), "vim here");
    for _ in 0..10 {
        feed(&mut t, "\r\n");
    }
    assert_eq!(t.history_len(), 0);
    feed(&mut t, "\x1b[?1049l");
    assert_eq!(screen(&t), "shell$");
    assert_eq!((t.cursor().x, t.cursor().y), (7, 0));
}

#[test]
fn wide_characters_take_two_cells_and_wrap_whole() {
    // FR-VT-9
    let mut t = term(5, 2);
    feed(&mut t, "ab漢字");
    assert_eq!(t.row(0)[2].kind(), CellKind::Wide);
    assert_eq!(t.row(0)[3].kind(), CellKind::WideTail);
    assert_eq!(screen(&t), "ab漢\n字");
    // Overwriting half of a wide character clears the other half.
    feed(&mut t, "\x1b[1;4Hx");
    assert_eq!(screen(&t), "ab x\n字");
}

#[test]
fn combining_marks_and_zwj_sequences_join_one_cell() {
    // FR-VT-9
    let mut t = term(10, 1);
    feed(&mut t, "e\u{301}x👩\u{200D}💻y");
    assert_eq!(screen(&t), "e\u{301}x👩\u{200D}💻y");
    assert!(t.row(0)[0].grapheme_index().is_some());
    assert_eq!(t.row(0)[2].kind(), CellKind::Wide);
    assert_eq!(t.row(0)[4].char(), Some('y'));
}

#[test]
fn tabs() {
    let mut t = term(20, 1);
    feed(&mut t, "a\tb\x1b[3g\x1b[1;4H\x1bH\r\tc");
    assert_eq!(screen(&t), "a  c    b");
}

#[test]
fn dec_special_graphics() {
    // FR-VT-5
    let mut t = term(6, 1);
    feed(&mut t, "\x1b(0lqqk\x1b(Bq");
    assert_eq!(screen(&t), "┌──┐q");
}

#[test]
fn invalid_utf8_becomes_replacement() {
    let mut t = term(6, 1);
    t.advance(b"a\xffb", &mut NoScrollback);
    assert_eq!(screen(&t), "a\u{FFFD}b");
}

#[test]
fn utf8_split_across_reads_keeps_every_character() {
    // A PTY read can end inside a multibyte character; nothing may be lost.
    let data = "ae\u{301}e\u{301}x漢字y".as_bytes();
    let mut whole = term(20, 1);
    whole.advance(data, &mut NoScrollback);
    for cut in 0..=data.len() {
        for cut2 in cut..=data.len() {
            let mut t = term(20, 1);
            t.advance(&data[..cut], &mut NoScrollback);
            t.advance(&data[cut..cut2], &mut NoScrollback);
            t.advance(&data[cut2..], &mut NoScrollback);
            assert_eq!(t.visible_text(), whole.visible_text(), "cuts at {cut} and {cut2}");
        }
    }
    assert_eq!(screen(&whole), "ae\u{301}e\u{301}x漢字y");
}

#[test]
fn repeat_last_character() {
    let mut t = term(10, 1);
    feed(&mut t, "x\x1b[4b");
    assert_eq!(screen(&t), "xxxxx");
}

#[test]
fn device_reports() {
    // FR-VT-6
    let mut t = term(10, 5);
    feed(&mut t, "\x1b[3;4H\x1b[6n\x1b[5n\x1b[c\x1b[>c\x1b[>q");
    let r = String::from_utf8(t.responses().to_vec()).unwrap();
    assert_eq!(r, format!("\x1b[3;4R\x1b[0n\x1b[?62;22c\x1b[>1;10;0c\x1bP>|Ferma {}\x1b\\", env!("CARGO_PKG_VERSION")));
    t.clear_responses();
    assert!(t.responses().is_empty());
}

#[test]
fn mode_reports() {
    // FR-VT-6, FR-VT-4: programs detect synchronized output through DECRQM.
    let mut t = term(10, 5);
    feed(&mut t, "\x1b[?2026$p\x1b[?2026h\x1b[?2026$p\x1b[?9999$p\x1b[4$p");
    let r = String::from_utf8(t.responses().to_vec()).unwrap();
    assert_eq!(r, "\x1b[?2026;2$y\x1b[?2026;1$y\x1b[?9999;0$y\x1b[4;2$y");
    assert!(t.modes().contains(Modes::SYNC_OUTPUT));
}

#[test]
fn colour_queries_echo_terminator() {
    let mut t = term(10, 5);
    feed(&mut t, "\x1b]11;?\x07\x1b]10;?\x1b\\");
    let r = String::from_utf8(t.responses().to_vec()).unwrap();
    assert_eq!(r, "\x1b]11;rgb:1e1e/1e1e/1e1e\x07\x1b]10;rgb:d8d8/d8d8/d8d8\x1b\\");
}

#[test]
fn kitty_keyboard_stack() {
    // FR-VT-8: Shift+Enter needs the "disambiguate" flag.
    let mut t = term(10, 5);
    feed(&mut t, "\x1b[>1u");
    assert_eq!(t.kitty_keyboard_flags(), 1);
    feed(&mut t, "\x1b[>3u\x1b[?u");
    assert_eq!(t.kitty_keyboard_flags(), 3);
    feed(&mut t, "\x1b[<u");
    assert_eq!(t.kitty_keyboard_flags(), 1);
    feed(&mut t, "\x1b[=4;2u");
    assert_eq!(t.kitty_keyboard_flags(), 5);
    feed(&mut t, "\x1b[<5u");
    assert_eq!(t.kitty_keyboard_flags(), 0);
    assert_eq!(String::from_utf8(t.responses().to_vec()).unwrap(), "\x1b[?3u");
    // The alternate screen has its own stack.
    feed(&mut t, "\x1b[>1u\x1b[?1049h");
    assert_eq!(t.kitty_keyboard_flags(), 0);
    feed(&mut t, "\x1b[?1049l");
    assert_eq!(t.kitty_keyboard_flags(), 1);
}

#[test]
fn osc_events() {
    // FR-VT-7
    let mut t = term(10, 5);
    feed(
        &mut t,
        "\x1b]0;my; title\x07\x1b]7;file://host/tmp/a%20b\x1b\\\x1b]9;done\x07\x1b]9;4;1;50\x07\x1b]777;notify;Agent;needs input\x07\x1b]52;c;aGVsbG8=\x07\x1b]52;c;?\x07\x07",
    );
    let ev: Vec<_> = t.drain_events().collect();
    assert_eq!(
        ev,
        vec![
            Event::Title("my; title".into()),
            Event::WorkingDirectory { path: "/tmp/a b".into(), host: "host".into() },
            Event::Notification { title: String::new(), body: "done".into() },
            Event::Progress(Progress::Share(50)),
            Event::Notification { title: "Agent".into(), body: "needs input".into() },
            Event::ClipboardWrite(b"hello".to_vec()),
            Event::Bell,
        ]
    );
}

#[test]
fn progress_of_a_program() {
    // FR-TAB-17: OSC 9;4;state;share, as ConEmu and Windows Terminal read it.
    let seen = |s: &str| -> Vec<Event> {
        let mut t = term(10, 5);
        feed(&mut t, s);
        t.drain_events().collect()
    };
    for (osc, want) in [
        ("4;0", Progress::None),
        ("4;0;", Progress::None),
        ("4;0;70", Progress::None),
        ("4;1;0", Progress::Share(0)),
        ("4;1;42", Progress::Share(42)),
        ("4;1;100", Progress::Share(100)),
        ("4;1;250", Progress::Share(100)),
        ("4;1", Progress::Share(0)),
        ("4;2", Progress::Error(None)),
        ("4;2;", Progress::Error(None)),
        ("4;2;30", Progress::Error(Some(30))),
        ("4;3", Progress::Busy),
        ("4;3;0", Progress::Busy),
        ("4;4", Progress::Paused(None)),
        ("4;4;30", Progress::Paused(Some(30))),
    ] {
        assert_eq!(seen(&format!("\x1b]9;{osc}\x07")), [Event::Progress(want)], "{osc} ended by BEL");
        assert_eq!(seen(&format!("\x1b]9;{osc}\x1b\\")), [Event::Progress(want)], "{osc} ended by ST");
    }
    // A run of them leaves the last: a flood fills no queue. One that keeps the share before it
    // leaves that one too.
    assert_eq!(
        seen(&(0..=90).map(|i| format!("\x1b]9;4;1;{i}\x07")).collect::<String>()),
        [Event::Progress(Progress::Share(90))]
    );
    assert_eq!(
        seen("\x1b]9;4;1;20\x07\x1b]9;4;1;30\x07\x1b]9;4;2\x07"),
        [Event::Progress(Progress::Share(30)), Event::Progress(Progress::Error(None))]
    );
    assert_eq!(seen("\x1b]9;4;2\x07\x1b]9;4;0\x07"), [Event::Progress(Progress::None)]);
    // Whatever the flood is made of, two are left at most.
    assert_eq!(
        seen(&"\x1b]9;4;1;20\x07\x1b]9;4;2\x07\x1b]9;4;4\x07".repeat(50)),
        [Event::Progress(Progress::Share(20)), Event::Progress(Progress::Paused(None))]
    );
    // Neither a progress nor a notification.
    for osc in ["4", "4;", "4;5", "4;x", "4;1;x", "4;1;-1", "4;1;4 5", "4;99999999999999999999"] {
        assert_eq!(seen(&format!("\x1b]9;{osc}\x07")), [], "{osc}");
    }
    // A share too long for a number is still over 100.
    assert_eq!(seen("\x1b]9;4;1;99999999999999999999\x07"), [Event::Progress(Progress::Share(100))]);
    // A message that begins with a 4 is a message.
    assert_eq!(
        seen("\x1b]9;4 tests failed\x07"),
        [Event::Notification { title: String::new(), body: "4 tests failed".into() }]
    );
    // `reset` after a program that was killed: nothing is under way any more.
    assert_eq!(seen("\x1bc"), [Event::Progress(Progress::None)]);
}

#[test]
fn oversized_osc_is_ignored() {
    // Memory budget: an OSC longer than the parser buffer is dropped, not stored.
    let mut t = term(10, 2);
    let big = "A".repeat(ferma_core::OSC_BUFFER * 2);
    feed(&mut t, &format!("\x1b]52;c;{big}\x07ok"));
    assert_eq!(t.drain_events().count(), 0);
    assert_eq!(screen(&t), "ok");
}

#[test]
fn runaway_combining_marks_are_capped() {
    // Security review: one cell cannot grow a cluster without bound.
    let mut t = term(10, 1);
    feed(&mut t, &format!("e{}", "\u{301}".repeat(100_000)));
    let g = t.row(0)[0].grapheme_index().unwrap();
    assert!(t.graphemes().get(g).len() <= 64);
    assert!(t.graphemes().heap_bytes() < 4096);
}

#[test]
fn many_unique_clusters_stay_within_budget() {
    let mut t = term_with_history(80, 24, 2000);
    let marks = ['\u{300}', '\u{301}', '\u{302}', '\u{303}', '\u{304}', '\u{306}', '\u{307}', '\u{308}'];
    let mut s = String::new();
    for i in 0..200_000u32 {
        s.push('a');
        for k in 0..6 {
            s.push(marks[((i >> (3 * k)) & 7) as usize]);
        }
        s.push(' ');
    }
    let mut sink = Collect::default();
    t.advance(s.as_bytes(), &mut sink);
    assert!(t.graphemes().heap_bytes() <= 512 * 1024, "{}", t.graphemes().heap_bytes());
    // The last printed cluster is intact.
    let c = t.cursor();
    let cell = *t.row(c.y).iter().rev().find(|c| c.grapheme_index().is_some()).unwrap();
    let i = 199_999u32;
    let expect: String = std::iter::once('a').chain((0..6).map(|k| marks[((i >> (3 * k)) & 7) as usize])).collect();
    assert_eq!(t.graphemes().get(cell.grapheme_index().unwrap()), expect);
}

#[test]
fn hyperlink_table_stays_within_budget() {
    // Security review: unique OSC 8 links cannot grow the table without bound.
    let mut t = term_with_history(80, 24, 2000);
    let mut s = String::new();
    for i in 0..50_000 {
        s.push_str(&format!("\x1b]8;;https://example.com/{i:0>64}\x1b\\x\x1b]8;;\x1b\\ "));
    }
    let mut sink = Collect::default();
    t.advance(s.as_bytes(), &mut sink);
    assert!(t.links().heap_bytes() <= 512 * 1024, "{}", t.links().heap_bytes());
    let c = t.cursor();
    let id = t.row(c.y).iter().rev().find(|c| c.link() != 0).unwrap().link();
    assert_eq!(&*t.links().get(id).unwrap().uri, format!("https://example.com/{:0>64}", 49_999));
}

#[test]
fn oversized_hyperlink_is_dropped() {
    let mut t = term(10, 1);
    feed(&mut t, &format!("\x1b]8;;https://e.com/{}\x07x", "a".repeat(5000)));
    assert_eq!(t.row(0)[0].link(), 0);
    assert_eq!(screen(&t), "x");
}

#[test]
fn hyperlinks() {
    // FR-VT-7, FR-IN-10
    let mut t = term(20, 1);
    feed(&mut t, "\x1b]8;id=x;https://e.com/a;b\x1b\\link\x1b]8;;\x1b\\ no");
    let id = t.row(0)[0].link();
    assert_ne!(id, 0);
    let link = t.links().get(id).unwrap();
    assert_eq!(&*link.uri, "https://e.com/a;b");
    assert_eq!(link.id.as_deref(), Some("x"));
    assert_eq!(t.row(0)[3].link(), id);
    assert_eq!(t.row(0)[5].link(), 0);
}

#[test]
fn cursor_shape() {
    // FR-VT-11
    let mut t = term(4, 1);
    feed(&mut t, "\x1b[6 q");
    assert_eq!(t.cursor().shape, CursorShape::Bar);
    assert!(!t.cursor().blinking);
    feed(&mut t, "\x1b[?25l");
    assert!(!t.cursor().visible);
}

#[test]
fn resize_shrink_keeps_cursor_row_visible() {
    // FR-VT-10: without reflow; rows above the cursor go to history.
    let mut t = term_with_history(10, 5, 100);
    feed(&mut t, "1\r\n2\r\n3\r\n4");
    t.resize(10, 2, &mut NoScrollback);
    assert_eq!(screen(&t), "3\n4");
    assert_eq!(t.cursor().y, 1);
    assert_eq!(t.history_len(), 2);
    t.resize(4, 4, &mut NoScrollback);
    assert_eq!(screen(&t), "1\n2\n3\n4", "growing pulls rows back from history");
    assert_eq!(t.cursor().y, 3);
}

#[test]
fn resize_shrink_drops_blank_rows_below_cursor_first() {
    let mut t = term(10, 5);
    feed(&mut t, "a\r\nb");
    t.resize(10, 3, &mut NoScrollback);
    assert_eq!(screen(&t), "a\nb");
    assert_eq!(t.history_len(), 0);
}

#[test]
fn clear_scrollback() {
    // ED 3 drops hot history and tells the host to drop warm and cold tiers.
    let mut t = term_with_history(10, 2, 100);
    for _ in 0..50 {
        feed(&mut t, "x\r\n");
    }
    assert!(t.history_len() > 0);
    feed(&mut t, "\x1b[3J");
    assert_eq!(t.history_len(), 0);
    assert_eq!(t.drain_events().collect::<Vec<_>>(), vec![Event::ScrollbackCleared]);
}

#[test]
fn origin_mode_addresses_relative_to_region() {
    let mut t = term(5, 5);
    feed(&mut t, "\x1b[2;4r\x1b[?6h\x1b[1;1HX\x1b[9;1HY\x1b[6n");
    assert_eq!(screen(&t), "\nX\n\nY");
    assert_eq!(String::from_utf8(t.responses().to_vec()).unwrap(), "\x1b[3;2R");
}

#[test]
fn save_and_restore_cursor_with_style() {
    let mut t = term(10, 3);
    feed(&mut t, "\x1b[2;3H\x1b[31m\x1b7\x1b[0m\x1b[H\x1b8Z");
    assert_eq!((t.cursor().x, t.cursor().y), (3, 1));
    assert_eq!(t.styles().get(t.row(1)[2].style()).fg, Color::indexed(1));
}

#[test]
fn full_reset() {
    let mut t = term(5, 2);
    feed(&mut t, "abc\x1b[?1049h\x1b[31mxyz\x1bc");
    assert_eq!(screen(&t), "");
    assert!(!t.modes().contains(Modes::ALT_SCREEN));
    assert_eq!((t.cursor().x, t.cursor().y), (0, 0));
}

#[test]
fn dirty_rows_track_changes() {
    let mut t = term(5, 4);
    t.clear_dirty();
    feed(&mut t, "\x1b[3;1Hx");
    assert_eq!(t.dirty_rows().collect::<Vec<_>>(), vec![2]);
    t.clear_dirty();
    feed(&mut t, "\x1b[4;1H\n");
    assert_eq!(t.dirty_rows().count(), 4, "a full scroll moves every row");
}

#[test]
fn insert_on_wide_tail_clears_both_halves() {
    // FR-VT-2: IRM insertion that lands on the right half of a wide character
    // removes the whole character; no half is left on the line (found by fuzzing).
    let mut t = term(8, 2);
    feed(&mut t, "漢x\x1b[1;2H\x1b[4hu");
    let kinds: Vec<CellKind> = t.row(0).iter().map(|c| c.kind()).collect();
    assert!(!kinds.contains(&CellKind::Wide) && !kinds.contains(&CellKind::WideTail), "{kinds:?}");
    assert_eq!(screen(&t), " u x");
}

#[test]
fn insert_chars_on_wide_tail_clears_both_halves() {
    // FR-VT-2: ICH at the right half of a wide character.
    let mut t = term(8, 2);
    feed(&mut t, "漢x\x1b[1;2H\x1b[2@");
    let kinds: Vec<CellKind> = t.row(0).iter().map(|c| c.kind()).collect();
    assert!(!kinds.contains(&CellKind::Wide) && !kinds.contains(&CellKind::WideTail), "{kinds:?}");
    assert_eq!(screen(&t), "    x");
}

#[test]
fn restored_cursor_stays_inside_margins_in_origin_mode() {
    // FR-VT-2: DECRC with origin mode after DECSTBM moved the margins below the
    // saved row; the cursor is clamped into the region, as in xterm (found by fuzzing).
    let mut t = term(2, 5);
    feed(&mut t, "\x1b[?6h\x1b7\x1b[3r\x1b8\x1b[6n");
    assert_eq!(t.responses(), b"\x1b[1;1R");
    assert_eq!(t.cursor().y, 2);
}

#[test]
fn hot_history_of_a_wide_screen_stays_within_its_byte_bound() {
    // Invariant 4, ADR-0006: hot rows are limited in bytes too, whatever history.hot_rows says.
    let mut t = ferma_core::Terminal::new(1000, 10, ferma_core::Config { max_history: 100_000, ..Default::default() });
    let mut sink = Collect::default();
    for i in 0..5000 {
        t.advance(format!("{i}\r\n").as_bytes(), &mut sink);
    }
    assert!(t.heap_bytes() <= (16 << 20) + (1 << 20), "hot tier {} bytes", t.heap_bytes());
    assert!(t.history_len() >= 2000, "the default 2000 rows still fit: {}", t.history_len());
    // A narrow screen keeps the rows asked for.
    let mut n = ferma_core::Terminal::new(20, 10, ferma_core::Config { max_history: 5000, ..Default::default() });
    for i in 0..6000 {
        n.advance(format!("{i}\r\n").as_bytes(), &mut sink);
    }
    assert_eq!(n.history_len(), 5000);
}

#[test]
fn ed3_clears_only_rows_evicted_before_it() {
    // Review: output after ESC[3J in the same read must stay in the history.
    #[derive(Default)]
    struct Rows(Vec<u64>);
    impl ferma_core::Scrollback for Rows {
        fn evict(&mut self, row: ferma_core::EvictedRow<'_>) {
            self.0.push(row.abs);
        }
        fn clear_history(&mut self) {
            self.0.clear();
        }
    }
    let mut t = ferma_core::Terminal::new(10, 2, ferma_core::Config { max_history: 1, ..Default::default() });
    let mut sink = Rows::default();
    let mut out = String::new();
    for i in 0..5 {
        out.push_str(&format!("old {i}\r\n"));
    }
    out.push_str("\x1b[3J");
    for i in 0..5 {
        out.push_str(&format!("new {i}\r\n"));
    }
    t.advance(out.as_bytes(), &mut sink);
    assert!(!sink.0.is_empty(), "rows after ED 3 reached the history");
    // Rows 0..=3 were history when ED 3 came; row 4 was on the screen, which ED 3 keeps.
    assert!(sink.0.iter().all(|&abs| abs >= 4), "rows from before ED 3 came back: {:?}", sink.0);
    assert!(sink.0.contains(&5), "rows printed after ED 3 are kept: {:?}", sink.0);
}

#[test]
fn a_program_asks_for_a_steady_or_blinking_cursor() {
    // FR-VT-11: DECSCUSR and mode 12 tell the window whether to blink.
    let mut t = term(10, 3);
    let steady = |t: &ferma_core::Terminal| t.modes().contains(Modes::CURSOR_STEADY);
    assert!(!steady(&t), "nothing asked: the user's choice");
    feed(&mut t, "\x1b[2 q");
    assert!(steady(&t));
    assert_eq!(t.cursor().shape, CursorShape::Block);
    feed(&mut t, "\x1b[5 q");
    assert!(!steady(&t) && t.cursor().blinking);
    assert_eq!(t.cursor().shape, CursorShape::Bar);
    feed(&mut t, "\x1b[?12l");
    assert!(steady(&t) && !t.cursor().blinking);
    feed(&mut t, "\x1b[0 q");
    assert!(!steady(&t) && !t.cursor().blinking, "0 gives the choice back to the user");
}

/// Non-ASCII text skips the parser's second decoding, but a C1 control written in UTF-8
/// (U+0080..U+009F) is executed by the parser, not printed: the shortcut must leave it to
/// the parser (NFR-PERF-2, found by the differential run).
#[test]
fn c1_controls_in_utf8_go_to_the_parser() {
    for input in
        ["ab\r\ncd\u{8d}é", "x\u{85}y\u{2026}z", "\u{2026}\u{9b}31mq\u{1F600}", "e\u{301}\u{200d}\u{8e}w\u{4e2d}"]
    {
        let mut fast = term(8, 3);
        let mut slow = term(8, 3);
        slow.disable_fast_path();
        feed(&mut fast, input);
        feed(&mut slow, input);
        assert_eq!(screen(&fast), screen(&slow), "{input:?}");
        assert_eq!((fast.cursor().x, fast.cursor().y), (slow.cursor().x, slow.cursor().y), "{input:?}");
        for y in 0..3 {
            assert_eq!(fast.row(y), slow.row(y), "{input:?} row {y}");
        }
    }
}

// ---- review of the whole project, 2026-12-22 ----

#[test]
fn a_flag_and_a_skin_tone_are_one_position() {
    // FR-VT-9: a cluster takes one position. A flag was two letters, a thumb in a skin tone four
    // columns: a program that counts them as two drew the rest of its row two columns off.
    let kinds = |t: &ferma_core::Terminal, n: usize| t.row(0)[..n].iter().map(|c| c.kind()).collect::<Vec<_>>();
    for one in ["🇺🇸", "👍🏽", "✌🏽", "👩🏽‍💻", "✋🏿"] {
        let mut t = term(10, 2);
        feed(&mut t, &format!("{one}|"));
        assert_eq!(screen(&t), format!("{one}|"));
        assert_eq!(kinds(&t, 3), [CellKind::Wide, CellKind::WideTail, CellKind::Narrow], "{one}");
        assert_eq!(ferma_core::find::text_cells(one), 2, "{one}");
    }
    // Two flags, and a letter without its second.
    let mut t = term(10, 2);
    feed(&mut t, "🇺🇸🇩🇪🇫|");
    assert_eq!(t.cursor().x, 6);
    // Not after a letter or a cell the cursor came back to; not where the row has no room.
    let mut t = term(10, 2);
    feed(&mut t, "a🏽|");
    assert_eq!(t.cursor().x, 4);
    let mut t = term(3, 3);
    feed(&mut t, "ab🇺🇸");
    assert_eq!(screen(&t), "ab🇺\n🇸");
    // The last two columns: the next character wraps.
    let mut t = term(4, 3);
    feed(&mut t, "ab🇺🇸c");
    assert_eq!(screen(&t), "ab🇺🇸\nc");
    // Found where it stands (FR-HIS-6).
    let mut line = Vec::new();
    ferma_core::find::row_chars("🇺🇸x👍🏽y".as_bytes(), &mut line);
    let needle = ferma_core::find::Needle::new("y").unwrap();
    let mut at = Vec::new();
    needle.find(&line, &mut Vec::new(), |from, n| at.push((from, n)));
    assert_eq!(at, [(5, 1)]);
}

#[test]
fn a_snapshot_keeps_apart_what_stands_apart() {
    // FR-SES-10, FR-VT-9, review: a hand's tone put into a cell of its own by a cursor move went
    // into the hand's when the tab was handed over, and the rest of the row moved.
    for text in ["👍x\x1b[1;3H🏽|end", "🇺x\x1b[1;2H🇸|end", "👍🏽🏽|", "🇺🇸🇩🇪|"] {
        let mut a = term(20, 3);
        feed(&mut a, text);
        let b = Terminal::restore(Config::default(), &a.snapshot(), &mut NoScrollback).unwrap();
        let bar = |t: &Terminal| t.row(0).iter().position(|c| c.char() == Some('|'));
        assert_eq!((bar(&b), screen(&b)), (bar(&a), screen(&a)), "{text:?}");
    }
}

#[test]
fn a_joiner_with_nothing_before_it_takes_no_character_away() {
    let mut t = term(10, 3);
    feed(&mut t, "\u{200D}Hello\r\n\u{200D}you\x1b[m\u{200D}!");
    assert_eq!(screen(&t), "Hello\nyou!");
}

#[test]
fn a_byte_that_is_no_utf8_is_not_a_control() {
    // FR-VT-1: 0x84, 0x85 and 0x8D of a file in CP866 moved the cursor, 0x80 went without a trace.
    let mut t = term(10, 3);
    t.advance(b"a\x80b\x84c\x85d\x8de", &mut NoScrollback);
    assert_eq!(screen(&t), "a\u{FFFD}b\u{FFFD}c\u{FFFD}d\u{FFFD}e");
}

#[test]
fn a_c1_control_in_utf8_controls_nothing() {
    // FR-VT-1: the same characters as valid UTF-8 (U+0084, U+0085, U+008D, U+009B).
    let mut t = term(12, 3);
    feed(&mut t, "a\u{84}b\u{85}c\u{8D}d\u{9B}2Je");
    assert_eq!(screen(&t), "a\u{FFFD}b\u{FFFD}c\u{FFFD}d\u{FFFD}2Je");
}

#[test]
fn a_repeat_fills_a_screen_at_most() {
    // Eight bytes of output are not to scroll the history away, nor to hold fermad.
    let mut t = term_with_history(10, 4, 1000);
    feed(&mut t, "x\x1b[65535b");
    assert!(t.history_len() <= 1, "{} rows", t.history_len());
}

#[test]
fn a_row_written_anew_does_not_go_on_into_the_next() {
    // FR-VT-13: a status line over a long one stayed joined to the row below: copied, or in a
    // wider window, the two were one.
    let mut t = term(10, 4);
    feed(&mut t, "0123456789abc\x1b[1;1HSTATUSLINE\x1b[2;1Hnext\x1b[K");
    assert!(!t.row_flags(0).contains(RowFlags::WRAPPED));
    t.resize(20, 4, &mut NoScrollback);
    assert_eq!(screen(&t), "STATUSLINE\nnext");
    // On the last row, below a region that scrolls, there is no next one.
    let mut t = term(10, 4);
    feed(&mut t, "\x1b[1;2r\x1b[4;1H0123456789abc");
    assert!(!t.row_flags(3).contains(RowFlags::WRAPPED));
}

#[test]
fn a_row_drawn_again_still_goes_on_into_the_next() {
    // FR-VT-13, review: after an edit in a long command fish draws the rows anew, then the first one
    // once more, to its last column, and goes back; copied, the command was cut there.
    let text = "0123456789abcdefghijXY";
    let whole = |t: &Terminal| (0..3).map(|y| t.row_flags(y).contains(RowFlags::WRAPPED)).collect::<Vec<_>>();
    let mut t = term(10, 4);
    feed(&mut t, text);
    feed(&mut t, "\r\x1b[A\x1b[A0123456789\r\x1b[C");
    assert_eq!(whole(&t), [true, true, false]);
    // Its cursor keys and End go down with line feeds.
    feed(&mut t, "\r\n\r\n\x1b[2CZ");
    assert_eq!(whole(&t), [true, true, false]);
    // Text of its own on the next row, a wide sign first or not.
    for next in ["next", "你好"] {
        let mut t = term(10, 4);
        feed(&mut t, text);
        feed(&mut t, &format!("\x1b[1;1HSTATUSLINE\r\n{next}"));
        assert_eq!(whole(&t), [false, true, false], "{next}");
    }
}

#[test]
fn a_lower_window_keeps_the_text_below_the_cursor() {
    // FR-VT-10: a menu under a shell's line went from the screen and from the history when only
    // the height changed; with the width it stayed.
    let mut t = term_with_history(20, 6, 100);
    feed(&mut t, "one\r\ntwo\r\n$ ls\r\nhint below it\x1b[3;5H");
    t.resize(20, 3, &mut NoScrollback);
    assert_eq!(screen(&t), "two\n$ ls\nhint below it");
    assert_eq!((t.cursor().x, t.cursor().y), (4, 1));
    t.resize(20, 1, &mut NoScrollback);
    assert_eq!((screen(&t), t.cursor().y), ("$ ls".to_string(), 0), "the cursor's row above all");
}

#[test]
fn a_link_the_parser_cut_is_no_link() {
    // OSC 8: the parser keeps sixteen parts between ";" and drops the rest without a word.
    let mut t = term(40, 2);
    let uri = |n: usize| (0..n).map(|i| format!("k{i}=v")).collect::<Vec<_>>().join(";");
    feed(&mut t, &format!("\x1b]8;;https://x.y/?{}\x1b\\short\x1b]8;;\x1b\\", uri(5)));
    assert!(t.links().get(t.row(0)[0].link()).is_some_and(|l| l.uri.ends_with("k4=v")));
    feed(&mut t, &format!("\r\n\x1b]8;;https://x.y/?{}\x1b\\long\x1b]8;;\x1b\\", uri(20)));
    assert_eq!((t.row(1)[0].char(), t.row(1)[0].link()), (Some('l'), 0));
}

#[test]
fn colours_asked_for_in_one_request_are_all_told() {
    let mut t = term(10, 2);
    feed(&mut t, "\x1b]10;?;?\x07");
    let told = String::from_utf8(t.responses().to_vec()).unwrap();
    assert!(told.starts_with("\x1b]10;rgb:") && told.contains("\x07\x1b]11;rgb:") && told.matches('\x07').count() == 2);
}
