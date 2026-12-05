use std::collections::HashMap;

use crate::cell::{Cell, CellKind};

const MAX_GRAPHEMES: usize = 1 << 21;
const INITIAL_LINK_CAP: usize = 256;
const MAX_LINKS: usize = u16::MAX as usize;

/// Multi-codepoint clusters (emoji sequences, combining marks) referenced by cells.
#[derive(Default)]
pub struct GraphemeTable {
    items: Vec<Box<str>>,
    index: HashMap<Box<str>, u32>,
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

    pub(crate) fn intern(&mut self, s: &str) -> Option<u32> {
        if let Some(&i) = self.index.get(s) {
            return Some(i);
        }
        if self.items.len() >= MAX_GRAPHEMES {
            return None;
        }
        let i = self.items.len() as u32;
        self.items.push(s.into());
        self.index.insert(s.into(), i);
        Some(i)
    }

    pub(crate) fn compact(&mut self, used: &[bool]) -> Vec<u32> {
        let mut remap = vec![0u32; self.items.len()];
        let old = std::mem::take(&mut self.items);
        self.index.clear();
        for (i, s) in old.into_iter().enumerate() {
            if used[i] {
                let id = self.items.len() as u32;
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
    index: HashMap<Link, u16>,
    cap: usize,
}

impl Default for LinkTable {
    fn default() -> Self {
        Self { items: vec![Link { id: None, uri: "".into() }], index: HashMap::new(), cap: INITIAL_LINK_CAP }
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

    pub(crate) fn intern(&mut self, link: Link) -> Option<u16> {
        if let Some(&i) = self.index.get(&link) {
            return Some(i);
        }
        if self.items.len() >= self.cap {
            return None;
        }
        let i = self.items.len() as u16;
        self.index.insert(link.clone(), i);
        self.items.push(link);
        Some(i)
    }

    pub(crate) fn compact(&mut self, used: &[bool]) -> Vec<u16> {
        let mut remap = vec![0u16; self.items.len()];
        let mut old = std::mem::take(&mut self.items).into_iter().enumerate();
        self.index.clear();
        if let Some((_, placeholder)) = old.next() {
            self.items.push(placeholder);
        }
        for (i, l) in old {
            if used[i] {
                let id = self.items.len() as u16;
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
