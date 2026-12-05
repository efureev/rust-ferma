/// Character set designated into G0 or G1.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Charset {
    #[default]
    Ascii,
    DecSpecial,
}

impl Charset {
    pub(crate) fn from_final(byte: u8) -> Option<Charset> {
        match byte {
            b'0' => Some(Charset::DecSpecial),
            b'B' => Some(Charset::Ascii),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Charsets {
    pub g: [Charset; 2],
    /// Which of G0/G1 is invoked into GL (SI selects 0, SO selects 1).
    pub gl: usize,
}

impl Charsets {
    #[inline]
    pub(crate) fn map(&self, c: char) -> char {
        if self.g[self.gl] == Charset::DecSpecial { dec_special(c) } else { c }
    }
}

/// DEC Special Graphics (line drawing) for 0x5F-0x7E.
fn dec_special(c: char) -> char {
    match c {
        '_' => ' ',
        '`' => '◆',
        'a' => '▒',
        'b' => '␉',
        'c' => '␌',
        'd' => '␍',
        'e' => '␊',
        'f' => '°',
        'g' => '±',
        'h' => '␤',
        'i' => '␋',
        'j' => '┘',
        'k' => '┐',
        'l' => '┌',
        'm' => '└',
        'n' => '┼',
        'o' => '⎺',
        'p' => '⎻',
        'q' => '─',
        'r' => '⎼',
        's' => '⎽',
        't' => '├',
        'u' => '┤',
        'v' => '┴',
        'w' => '┬',
        'x' => '│',
        'y' => '≤',
        'z' => '≥',
        '{' => 'π',
        '|' => '≠',
        '}' => '£',
        '~' => '·',
        _ => c,
    }
}
