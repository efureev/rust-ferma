use std::collections::HashMap;

use crate::hash::Keyed;

/// A colour: terminal default, palette index or 24-bit RGB, packed into 4 bytes.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Color(u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorKind {
    Default,
    Indexed(u8),
    Rgb(u8, u8, u8),
}

impl Color {
    pub const DEFAULT: Color = Color(0);

    #[inline]
    pub const fn indexed(i: u8) -> Color {
        Color(0x0100_0000 | i as u32)
    }

    #[inline]
    pub const fn rgb(r: u8, g: u8, b: u8) -> Color {
        Color(0x0200_0000 | (r as u32) << 16 | (g as u32) << 8 | b as u32)
    }

    /// Packed form for the wire protocol.
    #[inline]
    pub const fn raw(self) -> u32 {
        self.0
    }

    #[inline]
    pub const fn from_raw(raw: u32) -> Color {
        Color(raw)
    }

    pub const fn kind(self) -> ColorKind {
        match self.0 >> 24 {
            1 => ColorKind::Indexed(self.0 as u8),
            2 => ColorKind::Rgb((self.0 >> 16) as u8, (self.0 >> 8) as u8, self.0 as u8),
            _ => ColorKind::Default,
        }
    }
}

impl std::fmt::Debug for Color {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.kind().fmt(f)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnderlineStyle {
    None,
    Single,
    Double,
    Curly,
    Dotted,
    Dashed,
}

/// Text attributes. Bits 0-6 are flags, bits 8-10 the underline style.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub struct Attrs(u16);

impl Attrs {
    pub const BOLD: Attrs = Attrs(1 << 0);
    pub const DIM: Attrs = Attrs(1 << 1);
    pub const ITALIC: Attrs = Attrs(1 << 2);
    pub const BLINK: Attrs = Attrs(1 << 3);
    pub const INVERSE: Attrs = Attrs(1 << 4);
    pub const HIDDEN: Attrs = Attrs(1 << 5);
    pub const STRIKE: Attrs = Attrs(1 << 6);
    const UNDERLINE_SHIFT: u16 = 8;
    const UNDERLINE_MASK: u16 = 0b111 << Self::UNDERLINE_SHIFT;

    #[inline]
    pub const fn raw(self) -> u16 {
        self.0
    }

    #[inline]
    pub const fn from_raw(raw: u16) -> Attrs {
        Attrs(raw)
    }

    #[inline]
    pub const fn contains(self, other: Attrs) -> bool {
        self.0 & other.0 == other.0
    }

    #[inline]
    pub fn insert(&mut self, other: Attrs) {
        self.0 |= other.0;
    }

    #[inline]
    pub fn remove(&mut self, other: Attrs) {
        self.0 &= !other.0;
    }

    pub const fn underline(self) -> UnderlineStyle {
        match (self.0 & Self::UNDERLINE_MASK) >> Self::UNDERLINE_SHIFT {
            1 => UnderlineStyle::Single,
            2 => UnderlineStyle::Double,
            3 => UnderlineStyle::Curly,
            4 => UnderlineStyle::Dotted,
            5 => UnderlineStyle::Dashed,
            _ => UnderlineStyle::None,
        }
    }

    pub fn set_underline(&mut self, u: UnderlineStyle) {
        let v = match u {
            UnderlineStyle::None => 0,
            UnderlineStyle::Single => 1,
            UnderlineStyle::Double => 2,
            UnderlineStyle::Curly => 3,
            UnderlineStyle::Dotted => 4,
            UnderlineStyle::Dashed => 5,
        };
        self.0 = (self.0 & !Self::UNDERLINE_MASK) | (v << Self::UNDERLINE_SHIFT);
    }
}

/// Colours and attributes of text. 16 bytes; stored once per screen in a [`StyleTable`].
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub struct Style {
    pub fg: Color,
    pub bg: Color,
    pub underline_color: Color,
    pub attrs: Attrs,
}

const _: () = assert!(std::mem::size_of::<Style>() == 16);

impl std::hash::Hash for Style {
    /// Two words instead of four fields: the hash runs for every cell whose style changes.
    #[inline]
    fn hash<H: std::hash::Hasher>(&self, h: &mut H) {
        h.write_u64(u64::from(self.fg.raw()) | u64::from(self.bg.raw()) << 32);
        h.write_u64(u64::from(self.underline_color.raw()) | u64::from(self.attrs.raw()) << 32);
    }
}

/// Index into a [`StyleTable`]. 0 is the default style.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub struct StyleId(pub u16);

impl StyleId {
    pub const DEFAULT: StyleId = StyleId(0);
}

const INITIAL_STYLE_CAP: usize = 1024;
/// 16 Ki styles: 256 KiB of styles plus the index at most (memory budget).
const MAX_STYLE_CAP: usize = 16 * 1024;

/// Deduplicated styles of one terminal. Grows up to a cap; when full the owner
/// compacts it (drops styles no cell uses) and the cap doubles if it stays crowded.
pub struct StyleTable {
    styles: Vec<Style>,
    index: HashMap<Style, u16, Keyed>,
    cap: usize,
}

impl Default for StyleTable {
    fn default() -> Self {
        Self::new()
    }
}

impl StyleTable {
    pub fn new() -> Self {
        let mut index = HashMap::default();
        index.insert(Style::default(), 0);
        Self { styles: vec![Style::default()], index, cap: INITIAL_STYLE_CAP }
    }

    #[inline]
    pub fn get(&self, id: StyleId) -> &Style {
        &self.styles[id.0 as usize]
    }

    pub fn len(&self) -> usize {
        self.styles.len()
    }

    pub fn is_empty(&self) -> bool {
        self.styles.is_empty()
    }

    /// At its largest size and still mostly full after compaction: the cells that are
    /// alive use too many distinct styles.
    pub(crate) fn crowded(&self) -> bool {
        self.cap == MAX_STYLE_CAP && self.styles.len() * 4 > self.cap * 3
    }

    /// Returns the id of `style`, adding it if new. `None` when the table is full.
    pub(crate) fn intern(&mut self, style: Style) -> Option<StyleId> {
        if let Some(&id) = self.index.get(&style) {
            return Some(StyleId(id));
        }
        if self.styles.len() >= self.cap {
            return None;
        }
        let id = self.styles.len() as u16;
        self.styles.push(style);
        self.index.insert(style, id);
        Some(StyleId(id))
    }

    /// Keeps the default style and every style marked in `used`; returns old id -> new id.
    pub(crate) fn compact(&mut self, used: &[bool]) -> Vec<u16> {
        let mut remap = vec![0u16; self.styles.len()];
        let old = std::mem::take(&mut self.styles);
        self.index.clear();
        for (i, s) in old.into_iter().enumerate() {
            if i == 0 || used[i] {
                let id = self.styles.len() as u16;
                self.styles.push(s);
                self.index.insert(s, id);
                remap[i] = id;
            }
        }
        if self.styles.len() * 4 > self.cap * 3 {
            self.cap = (self.cap * 2).min(MAX_STYLE_CAP);
        }
        self.styles.shrink_to(self.cap);
        remap
    }
}
