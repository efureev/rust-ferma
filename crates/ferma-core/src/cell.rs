use std::fmt;

use crate::style::StyleId;

const CP_MASK: u64 = (1 << 21) - 1;
const STYLE_SHIFT: u32 = 21;
const STYLE_MASK: u64 = 0xFFFF << STYLE_SHIFT;
const KIND_SHIFT: u32 = 37;
const KIND_MASK: u64 = 0b11 << KIND_SHIFT;
const GRAPHEME_BIT: u64 = 1 << 39;
const LINK_SHIFT: u32 = 40;
const LINK_MASK: u64 = 0xFFFF << LINK_SHIFT;

/// How a cell takes part in a character that may span two columns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CellKind {
    /// A single-column character or an empty cell.
    Narrow,
    /// First column of a two-column character.
    Wide,
    /// Second column of a two-column character; carries no text.
    WideTail,
}

/// One grid position packed into 8 bytes.
///
/// Layout (docs/memory-model.md, section 2):
/// bits 0-20 codepoint or grapheme index, 21-36 style id, 37-38 kind,
/// 39 grapheme flag, 40-55 hyperlink id, 56-63 reserved.
#[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
#[repr(transparent)]
pub struct Cell(u64);

const _: () = assert!(std::mem::size_of::<Cell>() == 8);

impl Cell {
    /// An empty cell with the default style.
    pub const EMPTY: Cell = Cell(0);

    #[inline]
    pub const fn new(c: char, style: StyleId) -> Cell {
        Cell(c as u64 | ((style.0 as u64) << STYLE_SHIFT))
    }

    /// An empty cell that keeps a style (used for erasing with a background colour).
    #[inline]
    pub const fn blank(style: StyleId) -> Cell {
        Cell((style.0 as u64) << STYLE_SHIFT)
    }

    #[inline]
    pub const fn raw(self) -> u64 {
        self.0
    }

    #[inline]
    pub const fn from_raw(raw: u64) -> Cell {
        Cell(raw)
    }

    /// True when the cell holds no text.
    #[inline]
    pub const fn is_empty(self) -> bool {
        self.0 & (CP_MASK | GRAPHEME_BIT) == 0
    }

    /// The character of a plain cell. `None` for empty cells and grapheme clusters.
    #[inline]
    pub fn char(self) -> Option<char> {
        if self.0 & GRAPHEME_BIT != 0 {
            return None;
        }
        match (self.0 & CP_MASK) as u32 {
            0 => None,
            cp => char::from_u32(cp),
        }
    }

    /// Whether its character may go into the cell before: a letter of a flag, a skin tone or
    /// anything above them, and a cluster, which may begin with one. One comparison, for loops over
    /// cells; `find::joins` decides.
    #[inline]
    pub fn may_join(self) -> bool {
        self.0 & (GRAPHEME_BIT | CP_MASK) >= 0x1F1E6
    }

    /// Index into the grapheme table when the cell holds a multi-codepoint cluster.
    #[inline]
    pub const fn grapheme_index(self) -> Option<u32> {
        if self.0 & GRAPHEME_BIT != 0 { Some((self.0 & CP_MASK) as u32) } else { None }
    }

    #[inline]
    pub const fn style(self) -> StyleId {
        StyleId(((self.0 & STYLE_MASK) >> STYLE_SHIFT) as u16)
    }

    #[inline]
    pub const fn kind(self) -> CellKind {
        match (self.0 & KIND_MASK) >> KIND_SHIFT {
            1 => CellKind::Wide,
            2 => CellKind::WideTail,
            _ => CellKind::Narrow,
        }
    }

    /// Hyperlink id; 0 means no link.
    #[inline]
    pub const fn link(self) -> u16 {
        ((self.0 & LINK_MASK) >> LINK_SHIFT) as u16
    }

    #[inline]
    #[must_use]
    pub const fn with_style(self, style: StyleId) -> Cell {
        Cell((self.0 & !STYLE_MASK) | ((style.0 as u64) << STYLE_SHIFT))
    }

    #[inline]
    #[must_use]
    pub const fn with_kind(self, kind: CellKind) -> Cell {
        let k = match kind {
            CellKind::Narrow => 0,
            CellKind::Wide => 1,
            CellKind::WideTail => 2,
        };
        Cell((self.0 & !KIND_MASK) | (k << KIND_SHIFT))
    }

    #[inline]
    #[must_use]
    pub const fn with_link(self, link: u16) -> Cell {
        Cell((self.0 & !LINK_MASK) | ((link as u64) << LINK_SHIFT))
    }

    /// Replaces the text with a grapheme-table index.
    #[inline]
    #[must_use]
    pub const fn with_grapheme(self, index: u32) -> Cell {
        Cell((self.0 & !CP_MASK) | (index as u64 & CP_MASK) | GRAPHEME_BIT)
    }
}

impl fmt::Debug for Cell {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Cell")
            .field("char", &self.char())
            .field("grapheme", &self.grapheme_index())
            .field("style", &self.style().0)
            .field("kind", &self.kind())
            .field("link", &self.link())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fields_round_trip() {
        let c = Cell::new('Ж', StyleId(0xBEEF)).with_kind(CellKind::Wide).with_link(0x1234);
        assert_eq!(c.char(), Some('Ж'));
        assert_eq!(c.style(), StyleId(0xBEEF));
        assert_eq!(c.kind(), CellKind::Wide);
        assert_eq!(c.link(), 0x1234);
        assert_eq!(c.grapheme_index(), None);
        let g = c.with_grapheme(77);
        assert_eq!(g.grapheme_index(), Some(77));
        assert_eq!(g.char(), None);
        assert_eq!(g.style(), StyleId(0xBEEF));
        assert!(!g.is_empty());
    }

    #[test]
    fn max_codepoint_fits() {
        let c = Cell::new(char::MAX, StyleId(u16::MAX));
        assert_eq!(c.char(), Some(char::MAX));
        assert_eq!(c.style(), StyleId(u16::MAX));
    }

    #[test]
    fn blank_keeps_style_and_is_empty() {
        let c = Cell::blank(StyleId(5));
        assert!(c.is_empty());
        assert_eq!(c.style(), StyleId(5));
        assert!(Cell::EMPTY.is_empty());
    }
}
