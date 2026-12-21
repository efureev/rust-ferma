//! Text search over terminal lines (FR-HIS-6): one set of rules for the history fermad
//! searches and for the rows a window highlights.
//!
//! The query is plain text. Without capital letters it matches any case (Cyrillic too);
//! with one, it matches as typed. A line is the text of rows joined where one wrapped into
//! the next, so a word broken by the edge of the window is found. Positions are in cells:
//! a wide character takes two.

/// Cells a printed character takes, as the terminal prints it: 0 for a combining mark.
#[inline]
pub fn cells(c: char) -> u8 {
    if (c as u32) < 0x7f {
        return 1;
    }
    unicode_width::UnicodeWidthChar::width(c).unwrap_or(0).min(2) as u8
}

fn is_flag_letter(c: char) -> bool {
    ('\u{1F1E6}'..='\u{1F1FF}').contains(&c)
}

/// FR-VT-9: whether `c` goes into the cell before it, which begins with `first` (`alone`: and
/// holds nothing else): the second letter of a flag, a skin tone after what can have one. Some(true)
/// when that cell took one column and takes two then.
pub fn joins(first: char, alone: bool, c: char) -> Option<bool> {
    if is_flag_letter(c) {
        return (alone && is_flag_letter(first)).then_some(true);
    }
    if !('\u{1F3FB}'..='\u{1F3FF}').contains(&c) {
        return None;
    }
    match first {
        '☝' | '⛹' | '✌' | '✍' | '\u{1F3CB}' | '\u{1F3CC}' | '\u{1F574}' | '\u{1F575}' | '\u{1F590}' => {
            Some(true)
        }
        '\u{270A}' | '\u{270B}' | '\u{1F385}'..='\u{1F3FA}' | '\u{1F400}'..='\u{1FAFF}' => Some(false),
        _ => None,
    }
}

/// Characters one after another, as the terminal puts them into cells: a combining mark, one after
/// a zero-width joiner (a family is one cell of two columns), a skin tone and the second letter of
/// a flag go into the cell before.
#[derive(Clone, Copy, Default)]
struct Cluster {
    /// The first character of the last cell, its width, and whether it has others.
    first: Option<char>,
    width: u8,
    more: bool,
    join: bool,
}

/// What a character does to the cells of its line.
enum Put {
    /// A cell of its own, of so many columns (0: a mark with nothing before it).
    Cell(u8),
    /// Into the cell before.
    Into,
    /// The same, and that cell takes two columns now instead of one.
    Widens,
}

impl Cluster {
    fn put(&mut self, c: char) -> Put {
        let w = cells(c);
        let join = std::mem::replace(&mut self.join, c == '\u{200D}');
        let into = self.first.and_then(|f| if join { Some(false) } else { joins(f, !self.more, c) });
        if let Some(widens) = into.filter(|_| w > 0) {
            self.more = true;
            if widens && self.width == 1 {
                self.width = 2;
                return Put::Widens;
            }
            return Put::Into;
        }
        if w == 0 {
            self.more = true;
            return if self.first.is_some() { Put::Into } else { Put::Cell(0) };
        }
        (self.first, self.width, self.more) = (Some(c), w, false);
        Put::Cell(w)
    }
}

/// Cells a run of text takes as the terminal prints it.
pub fn text_cells(s: &str) -> u32 {
    let mut cluster = Cluster::default();
    s.chars()
        .map(|c| match cluster.put(c) {
            Put::Cell(w) => u32::from(w),
            Put::Into => 0,
            Put::Widens => 1,
        })
        .sum()
}

/// Every character whose lower case begins with `q` (ß and ẞ, å and the Ångström sign), in
/// UTF-8, added to `out`: a pass over the code points that have case.
fn forms_of(q: char, out: &mut Vec<Vec<u8>>) {
    for c in (0u32..=0x1_e943).filter_map(char::from_u32) {
        if c.to_lowercase().next() == Some(q) {
            let mut b = [0u8; 4];
            let s = c.encode_utf8(&mut b).as_bytes().to_vec();
            if !out.contains(&s) {
                out.push(s);
            }
        }
    }
}

/// The cell a match starts at, after `prefix` (the text before it in its row) and starting with
/// `first`: the cell of the character a first character of no width joins, as `Needle::find`
/// places it.
pub fn place(prefix: &str, first: char) -> u32 {
    let (mut at, mut base, mut cluster) = (0u32, 0u32, Cluster::default());
    for c in prefix.chars() {
        match cluster.put(c) {
            Put::Cell(w) => {
                if w > 0 {
                    base = at;
                }
                at += u32::from(w);
            }
            Put::Into => {}
            Put::Widens => at += 1,
        }
    }
    if matches!(cluster.put(first), Put::Cell(1..)) { at } else { base }
}

/// A query ready to match.
#[derive(Clone, Debug)]
pub struct Needle {
    chars: Vec<char>,
    fold: bool,
    firsts: Vec<Vec<u8>>,
}

impl Needle {
    /// None for an empty query.
    pub fn new(query: &str) -> Option<Needle> {
        // One line of text: control characters (a newline pasted in) are no part of it.
        let query: String = query.chars().filter(|c| !c.is_control()).collect();
        let query = query.as_str();
        if query.is_empty() {
            return None;
        }
        let fold = !query.chars().any(|c| c.is_uppercase());
        let chars: Vec<char> =
            if fold { query.chars().flat_map(char::to_lowercase).collect() } else { query.chars().collect() };
        // The first character of the query in every case a line can hold it in: a fast scan
        // for these bytes picks the lines worth matching.
        let first = query.chars().next()?;
        let mut firsts: Vec<Vec<u8>> = Vec::new();
        let mut add = |c: char| {
            let mut b = [0u8; 4];
            let s = c.encode_utf8(&mut b).as_bytes().to_vec();
            if !firsts.contains(&s) {
                firsts.push(s);
            }
        };
        add(first);
        if fold {
            for c in first.to_lowercase().chain(first.to_uppercase()) {
                add(c);
            }
            // A title-case or other form whose lower case is this character (Σ, ς).
            if let Some(&l) = chars.first() {
                add(l);
                l.to_uppercase().for_each(&mut add);
            }
        }
        Some(Needle { chars, fold, firsts })
    }

    /// Whether case is ignored (no capital letter in the query).
    pub fn folds(&self) -> bool {
        self.fold
    }

    /// UTF-8 of the first character in each of its cases: a line without any of them
    /// holds no match.
    pub fn firsts(&self) -> &[Vec<u8>] {
        &self.firsts
    }

    /// Whether [`Needle::piece`] is the whole query: then a byte match of it in folded text is
    /// a match, with no characters to compare.
    pub fn piece_is_all(&self) -> bool {
        self.piece().len() == self.chars.iter().map(|c| c.len_utf8()).sum::<usize>()
    }

    /// Every character a line can hold the query's first one as: the first character
    /// itself, and when case is ignored every character whose lower case begins with its
    /// lower case (ß and ẞ, å and the Ångström sign Å). Worked out on demand: a pass over the
    /// code points that have case.
    pub fn first_forms(&self) -> Vec<Vec<u8>> {
        let mut out = self.firsts.clone();
        if let (true, Some(&q)) = (self.fold, self.chars.first()) {
            forms_of(q, &mut out);
        }
        out
    }

    /// When the piece (`Needle::piece`) is not the whole query: every form of the first
    /// character it leaves out (é of "ms é"), in UTF-8. A line without one of them holds no
    /// match, however common the piece is. Empty when the piece is the whole query.
    pub fn rare_forms(&self) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        if self.piece_is_all() {
            return out;
        }
        let safe = self.piece();
        let left_out = self.chars.iter().find(|c| {
            let mut b = [0u8; 4];
            !self.fold || !safe.windows(c.len_utf8()).any(|w| w == c.encode_utf8(&mut b).as_bytes())
        });
        if let Some(&c) = left_out {
            let mut b = [0u8; 4];
            out.push(c.encode_utf8(&mut b).as_bytes().to_vec());
            if self.fold {
                forms_of(c, &mut out);
            }
        }
        out
    }

    /// The query as compared: lower case when case is ignored.
    pub fn chars(&self) -> &[char] {
        &self.chars
    }

    /// The longest piece of the query a byte scan can look for, as UTF-8: text where
    /// [`fold_bytes`] gives the same as Unicode lower case (ASCII, the basic Cyrillic letters,
    /// characters without case). A line without it holds no match; empty when there is none.
    pub fn piece(&self) -> Vec<u8> {
        let safe = |c: char| {
            !self.fold
                || c.is_ascii()
                || ('а'..='я').contains(&c)
                || c == 'ё'
                || (c.to_lowercase().eq(std::iter::once(c)) && c.to_uppercase().eq(std::iter::once(c)))
        };
        let (mut best, mut at, mut len) = ((0, 0), 0, 0);
        for (i, &c) in self.chars.iter().enumerate() {
            if safe(c) {
                if len == 0 {
                    at = i;
                }
                len += 1;
                if len > best.1 {
                    best = (at, len);
                }
            } else {
                len = 0;
            }
        }
        self.chars[best.0..best.0 + best.1].iter().collect::<String>().into_bytes()
    }

    /// Matches in a line of characters with their cells, left to right and not
    /// overlapping: `hit(start, len)` in cells from the start of the line.
    pub fn find(&self, line: &[(char, u8)], folded: &mut Vec<(char, u32, u32)>, mut hit: impl FnMut(u32, u32)) {
        // The line as compared: each character (folded when case is ignored) with the cell
        // where its source character starts; one past the end closes the last.
        folded.clear();
        // A character of no width (a combining mark, one joined after a zero-width joiner) is
        // placed on the cell of the character it joins: a match of it marks that cell.
        // Each with the cells it covers: its own, or those of the character it joins.
        let (mut at, mut base) = (0u32, (0u32, 0u32));
        for &(c, w) in line {
            if w > 0 {
                base = (at, at + w as u32);
            }
            let (from, to) = if w == 0 { base } else { (at, at + w as u32) };
            if self.fold && !c.is_lowercase() && c.is_alphabetic() {
                for l in c.to_lowercase() {
                    folded.push((l, from, to));
                }
            } else {
                folded.push((c, from, to));
            }
            at += w as u32;
        }
        let n = self.chars.len();
        if n == 0 || folded.len() < n {
            return;
        }
        let mut i = 0;
        while i + n <= folded.len() {
            if folded[i].0 == self.chars[0] && folded[i..i + n].iter().zip(&self.chars).all(|(a, b)| a.0 == *b) {
                let start = folded[i].1;
                // To the end of the last cell any matched character covers.
                let stop = folded[i..i + n].iter().map(|x| x.2).max().unwrap_or(start + 1);
                hit(start, stop.max(start + 1) - start);
                i += n;
            } else {
                i += 1;
            }
        }
    }
}

/// Appends the text of an encoded row without its escape sequences; with `fold`, ASCII and
/// basic Cyrillic capitals in lower case (the same length in bytes, so offsets keep).
pub fn fold_bytes(bytes: &[u8], fold: bool, out: &mut Vec<u8>) {
    let mut i = 0;
    let n = bytes.len();
    while i < n {
        // Up to the next escape: copied (folded) in one go.
        let end = memchr::memchr(0x1b, &bytes[i..]).map_or(n, |k| i + k);
        if fold {
            // ASCII in lower case in one pass the compiler vectorises; Cyrillic capitals (a
            // 0xd0 lead byte) one by one.
            let mut k = i;
            while k < end {
                let stop = memchr::memchr(0xd0, &bytes[k..end]).map_or(end, |j| k + j);
                out.extend(bytes[k..stop].iter().map(u8::to_ascii_lowercase));
                k = stop;
                if k < end {
                    match bytes.get(k + 1).copied().filter(|_| k + 1 < end) {
                        Some(c @ 0x90..=0x9f) => out.extend_from_slice(&[0xd0, c + 0x20]),
                        Some(c @ 0xa0..=0xaf) => out.extend_from_slice(&[0xd1, c - 0x20]),
                        Some(0x81) => out.extend_from_slice(&[0xd1, 0x91]),
                        Some(c) => out.extend_from_slice(&[0xd0, c]),
                        None => out.push(0xd0),
                    }
                    k += if k + 1 < end { 2 } else { 1 };
                }
            }
        } else {
            out.extend_from_slice(&bytes[i..end]);
        }
        i = end;
        if i < n {
            // The escape sequence, skipped as row_chars skips it.
            match bytes.get(i + 1) {
                Some(b'[') => {
                    i += 2;
                    while i < n && !(0x40..=0x7e).contains(&bytes[i]) {
                        i += 1;
                    }
                    i += 1;
                }
                Some(b']') => {
                    i += 2;
                    while i < n && !(bytes[i] == 0x1b || bytes[i] == 0x07) {
                        i += 1;
                    }
                    i += if bytes.get(i) == Some(&0x1b) { 2 } else { 1 };
                }
                _ => i += 2,
            }
        }
    }
}

/// Characters of an encoded row (UTF-8 with SGR and OSC 8 between cells, as the history and
/// a frame hold rows) with their cells, appended to `out`.
pub fn row_chars(bytes: &[u8], out: &mut Vec<(char, u8)>) {
    let mut i = 0;
    let mut cluster = Cluster::default();
    // Where the last cell begins in `out`.
    let mut last = None;
    while i < bytes.len() {
        let b = bytes[i];
        if b == 0x1b && i + 1 < bytes.len() {
            match bytes[i + 1] {
                b'[' => {
                    i += 2;
                    while i < bytes.len() && !(0x40..=0x7e).contains(&bytes[i]) {
                        i += 1;
                    }
                    i += 1;
                    // As in the terminal: nothing after it joins the cell before.
                    cluster = Cluster::default();
                }
                b']' => {
                    i += 2;
                    while i < bytes.len() && !(bytes[i] == 0x1b || bytes[i] == 0x07) {
                        i += 1;
                    }
                    i += if bytes.get(i) == Some(&0x1b) { 2 } else { 1 };
                }
                _ => i += 2,
            }
            continue;
        }
        let len = match b {
            0x00..=0x7f => 1,
            0xc0..=0xdf => 2,
            0xe0..=0xef => 3,
            0xf0..=0xf7 => 4,
            _ => {
                i += 1;
                continue;
            }
        };
        let c = bytes.get(i..i + len).and_then(|s| std::str::from_utf8(s).ok()).and_then(|s| s.chars().next());
        match c {
            Some(c) => {
                let w = match cluster.put(c) {
                    Put::Cell(w) => {
                        last = Some(out.len());
                        w
                    }
                    Put::Into => 0,
                    Put::Widens => {
                        if let Some(head) = last.and_then(|k: usize| out.get_mut(k)) {
                            head.1 = 2;
                        }
                        0
                    }
                };
                out.push((c, w));
            }
            None => {
                i += 1;
                continue;
            }
        }
        i += len;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hits(q: &str, text: &str) -> Vec<(u32, u32)> {
        let n = Needle::new(q).unwrap();
        let line: Vec<(char, u8)> = text.chars().map(|c| (c, cells(c))).collect();
        let mut out = Vec::new();
        n.find(&line, &mut Vec::new(), |s, l| out.push((s, l)));
        out
    }

    #[test]
    fn case_is_ignored_without_a_capital_letter() {
        assert_eq!(hits("error", "Error: ERROR and error"), [(0, 5), (7, 5), (17, 5)]);
        assert_eq!(hits("Error", "Error: ERROR and error"), [(0, 5)]);
    }

    #[test]
    fn cyrillic_folds_too() {
        assert_eq!(hits("ошибка", "Ошибка и ОШИБКА"), [(0, 6), (9, 6)]);
    }

    #[test]
    fn wide_characters_take_two_cells() {
        assert_eq!(hits("界", "世界 界"), [(2, 2), (5, 2)]);
        assert_eq!(hits("b", "世界b"), [(4, 1)]);
    }

    #[test]
    fn a_character_joined_into_a_cell_matches_on_that_cell() {
        let line: Vec<(char, u8)> = {
            let mut v = Vec::new();
            row_chars("a👨\u{200D}👩 e\u{301}".as_bytes(), &mut v);
            v
        };
        let find = |q: &str| {
            let mut out = Vec::new();
            Needle::new(q).unwrap().find(&line, &mut Vec::new(), |s, l| out.push((s, l)));
            out
        };
        assert_eq!(find("👩"), [(1, 2)], "the family's cell");
        assert_eq!(find("\u{301}"), [(4, 1)], "the cell of e");
        assert_eq!(place("a👨\u{200D}", '👩'), 1);
        assert_eq!(place("a👨\u{200D}👩 e", '\u{301}'), 4);
        assert_eq!(place("a", 'b'), 1);
    }

    #[test]
    fn matches_do_not_overlap() {
        assert_eq!(hits("aa", "aaaa"), [(0, 2), (2, 2)]);
    }

    #[test]
    fn the_first_character_in_every_case_is_a_prefilter() {
        let n = Needle::new("ёж").unwrap();
        assert!(n.firsts().contains(&"ё".as_bytes().to_vec()) && n.firsts().contains(&"Ё".as_bytes().to_vec()));
        assert!(Needle::new("").is_none());
    }

    #[test]
    fn the_piece_is_what_a_byte_scan_can_find() {
        assert_eq!(Needle::new("needle-in").unwrap().piece(), b"needle-in");
        assert_eq!(Needle::new("Ошибка").unwrap().piece(), "Ошибка".as_bytes());
        // é has a capital the byte fold does not know: the longest piece around it.
        assert_eq!(Needle::new("café au lait").unwrap().piece(), b" au lait");
        let mut out = Vec::new();
        fold_bytes("ПРИВЕТ Ёлка \x1b[31mWORLD\x1b[0m".as_bytes(), true, &mut out);
        assert_eq!(String::from_utf8(out).unwrap(), "привет ёлка world");
    }

    #[test]
    fn every_case_of_the_first_character_is_looked_for() {
        let forms = Needle::new("ß").unwrap().first_forms();
        assert!(forms.contains(&"ẞ".as_bytes().to_vec()), "the capital sharp s");
        let forms = Needle::new("å").unwrap().first_forms();
        assert!(forms.contains(&"\u{212B}".as_bytes().to_vec()), "the Ångström sign");
        assert!(Needle::new("a\nb").unwrap().chars() == ['a', 'b'], "no newline in a query");
    }

    #[test]
    fn a_letter_the_piece_leaves_out_is_looked_for_in_every_form() {
        let forms = Needle::new("ms é").unwrap().rare_forms();
        assert!(forms.contains(&"é".as_bytes().to_vec()) && forms.contains(&"É".as_bytes().to_vec()));
        assert!(Needle::new("needle").unwrap().rare_forms().is_empty(), "the piece is the whole query");
    }

    #[test]
    fn a_joined_emoji_takes_the_cells_of_its_first_character() {
        let mut out = Vec::new();
        row_chars("a👨\u{200D}👩\u{200D}👧b".as_bytes(), &mut out);
        let cells: u32 = out.iter().map(|c| c.1 as u32).sum();
        assert_eq!(cells, 4, "a, the family in two cells, b");
        assert_eq!(text_cells("a👨\u{200D}👩\u{200D}👧b"), 4, "the same counted over a text");
    }

    #[test]
    fn escape_sequences_are_not_text() {
        let mut out = Vec::new();
        row_chars(b"\x1b[31mer\x1b[0mror \x1b]8;;http://x\x1b\\link\x1b]8;;\x1b\\", &mut out);
        let s: String = out.iter().map(|c| c.0).collect();
        assert_eq!(s, "error link");
    }
}
