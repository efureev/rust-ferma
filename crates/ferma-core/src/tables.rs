use std::collections::HashMap;

use crate::hash::Keyed;

use crate::cell::{Cell, CellKind};

/// Longest cluster kept in one cell; further combining marks are dropped.
pub(crate) const MAX_CLUSTER_BYTES: usize = 64;
/// Longest hyperlink URI and id accepted from OSC 8.
pub(crate) const MAX_URI_BYTES: usize = 2048;
pub(crate) const MAX_LINK_ID_BYTES: usize = 256;
/// Byte budgets of the tables (each string is held twice: list and index).
const MAX_GRAPHEME_BYTES: usize = 256 * 1024;
const MAX_LINK_BYTES: usize = 256 * 1024;
const MAX_GRAPHEMES: usize = 1 << 16;
const INITIAL_LINK_CAP: usize = 256;
const MAX_LINKS: usize = u16::MAX as usize;

/// Multi-codepoint clusters (emoji sequences, combining marks) referenced by cells.
#[derive(Default)]
pub struct GraphemeTable {
    items: Vec<Box<str>>,
    index: HashMap<Box<str>, u32, Keyed>,
    bytes: usize,
}

impl GraphemeTable {
    #[inline]
    pub fn get(&self, index: u32) -> &str {
        &self.items[index as usize]
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Bytes of cluster text held (list and index).
    pub fn heap_bytes(&self) -> usize {
        self.bytes * 2
    }

    /// More than three quarters of the budget is used.
    pub(crate) fn crowded(&self) -> bool {
        self.bytes * 4 > MAX_GRAPHEME_BYTES * 3 || self.items.len() * 4 > MAX_GRAPHEMES * 3
    }

    pub(crate) fn intern(&mut self, s: &str) -> Option<u32> {
        if let Some(&i) = self.index.get(s) {
            return Some(i);
        }
        if self.items.len() >= MAX_GRAPHEMES || self.bytes + s.len() > MAX_GRAPHEME_BYTES {
            return None;
        }
        let i = self.items.len() as u32;
        self.items.push(s.into());
        self.index.insert(s.into(), i);
        self.bytes += s.len();
        Some(i)
    }

    pub(crate) fn compact(&mut self, used: &[bool]) -> Vec<u32> {
        let mut remap = vec![0u32; self.items.len()];
        let old = std::mem::take(&mut self.items);
        self.index.clear();
        self.bytes = 0;
        for (i, s) in old.into_iter().enumerate() {
            if used[i] {
                let id = self.items.len() as u32;
                self.bytes += s.len();
                self.index.insert(s.clone(), id);
                self.items.push(s);
                remap[i] = id;
            }
        }
        remap
    }
}

/// An OSC 8 hyperlink target.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Link {
    pub id: Option<Box<str>>,
    pub uri: Box<str>,
}

/// Hyperlinks referenced by cells. Id 0 means "no link".
pub struct LinkTable {
    items: Vec<Link>,
    index: HashMap<Link, u16, Keyed>,
    cap: usize,
    bytes: usize,
}

fn link_bytes(l: &Link) -> usize {
    l.uri.len() + l.id.as_ref().map_or(0, |i| i.len())
}

impl Default for LinkTable {
    fn default() -> Self {
        Self {
            items: vec![Link { id: None, uri: "".into() }],
            index: HashMap::default(),
            cap: INITIAL_LINK_CAP,
            bytes: 0,
        }
    }
}

impl LinkTable {
    pub fn get(&self, id: u16) -> Option<&Link> {
        if id == 0 { None } else { self.items.get(id as usize) }
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.len() <= 1
    }

    /// Bytes of URIs and ids held (list and index).
    pub fn heap_bytes(&self) -> usize {
        self.bytes * 2
    }

    /// At its largest size or byte budget and more than three quarters full.
    pub(crate) fn crowded(&self) -> bool {
        self.bytes * 4 > MAX_LINK_BYTES * 3 || (self.cap == MAX_LINKS && self.items.len() * 4 > self.cap * 3)
    }

    pub(crate) fn intern(&mut self, link: Link) -> Option<u16> {
        if let Some(&i) = self.index.get(&link) {
            return Some(i);
        }
        let size = link_bytes(&link);
        if self.items.len() >= self.cap || self.bytes + size > MAX_LINK_BYTES {
            return None;
        }
        let i = self.items.len() as u16;
        self.bytes += size;
        self.index.insert(link.clone(), i);
        self.items.push(link);
        Some(i)
    }

    pub(crate) fn compact(&mut self, used: &[bool]) -> Vec<u16> {
        let mut remap = vec![0u16; self.items.len()];
        let mut old = std::mem::take(&mut self.items).into_iter().enumerate();
        self.index.clear();
        self.bytes = 0;
        if let Some((_, placeholder)) = old.next() {
            self.items.push(placeholder);
        }
        for (i, l) in old {
            if used[i] {
                let id = self.items.len() as u16;
                self.bytes += link_bytes(&l);
                self.index.insert(l.clone(), id);
                self.items.push(l);
                remap[i] = id;
            }
        }
        if self.items.len() * 4 > self.cap * 3 {
            self.cap = (self.cap * 2).min(MAX_LINKS);
        }
        remap
    }
}

/// Appends the text of `cells` to `out`: empty cells become spaces, wide tails are skipped.
pub fn cells_to_text(cells: &[Cell], graphemes: &GraphemeTable, out: &mut String) {
    for &c in cells {
        if c.kind() == CellKind::WideTail {
            continue;
        }
        match c.grapheme_index() {
            Some(g) => out.push_str(graphemes.get(g)),
            None => out.push(c.char().unwrap_or(' ')),
        }
    }
}
