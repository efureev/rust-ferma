//! Properties over generated terminal input.

mod common;

use common::term;
use ferma_core::NoScrollback;
use proptest::prelude::*;

/// Mixes escape-sequence fragments, text, controls and raw bytes, so that the
/// parser goes through all its states.
fn input() -> impl Strategy<Value = Vec<u8>> {
    let fragment = prop_oneof![
        Just(b"\x1b[".to_vec()),
        Just(b"\x1b]".to_vec()),
        Just(b"\x1b".to_vec()),
        Just(b";".to_vec()),
        Just(b"?".to_vec()),
        Just(b"\r\n".to_vec()),
        Just(b"\x07".to_vec()),
        Just("漢字".as_bytes().to_vec()),
        Just("e\u{301}".as_bytes().to_vec()),
        Just("👩\u{200D}💻".as_bytes().to_vec()),
        (0u16..3000).prop_map(|n| n.to_string().into_bytes()),
        prop::sample::select(b"ABCDEFGHJKLMPSTXZ@bdfghlmnqrsu`".to_vec()).prop_map(|b| vec![b]),
        "[a-z ]{1,12}".prop_map(String::into_bytes),
        prop::collection::vec(any::<u8>(), 1..6),
    ];
    prop::collection::vec(fragment, 0..200).prop_map(|v| v.concat())
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 300, ..ProptestConfig::default() })]

    /// Splitting the stream at arbitrary points gives the same screen (partial UTF-8
    /// and partial escape sequences survive read boundaries).
    #[test]
    fn chunked_feeding_matches_whole(data in input(), cuts in prop::collection::vec(any::<prop::sample::Index>(), 0..8)) {
        let mut whole = term(13, 5);
        whole.advance(&data, &mut NoScrollback);

        let mut points: Vec<usize> = cuts.iter().map(|i| i.index(data.len() + 1)).collect();
        points.sort_unstable();
        let mut chunked = term(13, 5);
        let mut prev = 0;
        for p in points.into_iter().chain([data.len()]) {
            chunked.advance(&data[prev..p], &mut NoScrollback);
            prev = p;
        }
        prop_assert_eq!(whole.visible_text(), chunked.visible_text());
        prop_assert_eq!(whole.cursor(), chunked.cursor());
        prop_assert_eq!(whole.responses(), chunked.responses());
    }

    /// Any input leaves the cursor on the screen and keeps resizing safe.
    #[test]
    fn cursor_stays_on_screen(data in input(), cols in 1usize..30, rows in 1usize..10) {
        let mut t = term(cols, rows);
        t.advance(&data, &mut NoScrollback);
        let c = t.cursor();
        prop_assert!(c.x < cols && c.y < rows, "cursor {:?} outside {}x{}", c, cols, rows);
        t.resize(rows + 3, cols / 2 + 1, &mut NoScrollback);
        t.advance(&data, &mut NoScrollback);
        let c = t.cursor();
        prop_assert!(c.x < t.cols() && c.y < t.rows());
    }
}
