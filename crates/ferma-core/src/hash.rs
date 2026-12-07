//! The hash of the interning tables (styles, clusters, links).
//!
//! Every cell whose style or link changes looks its value up in a table, so the hash runs
//! per cell on colourful output: the standard SipHash took a fifth of the core's time there.
//! This one folds each word into the state with one 64×64→128-bit multiply, as foldhash
//! does. Its state starts from a key drawn once per table from the standard `RandomState`,
//! so output written to collide (a hostile file shown with `cat`) cannot aim at buckets it
//! does not know; the tables are bounded anyway (memory-model.md, 3).

use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};

const K: u64 = 0x9e37_79b9_7f4a_7c15;

#[inline]
fn fold(a: u64, b: u64) -> u64 {
    let p = u128::from(a).wrapping_mul(u128::from(b));
    (p as u64) ^ ((p >> 64) as u64)
}

/// Builds hashers keyed for one table.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Keyed(u64);

impl Default for Keyed {
    fn default() -> Self {
        Keyed(RandomState::new().hash_one(K))
    }
}

impl BuildHasher for Keyed {
    type Hasher = Fold;

    #[inline]
    fn build_hasher(&self) -> Fold {
        Fold(self.0)
    }
}

pub(crate) struct Fold(u64);

impl Fold {
    #[inline]
    fn word(&mut self, v: u64) {
        self.0 = fold(self.0 ^ v, K);
    }
}

impl Hasher for Fold {
    #[inline]
    fn finish(&self) -> u64 {
        fold(self.0, K ^ 0x2d35_8dcc_aa6c_78a5)
    }

    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        let (words, rest) = bytes.as_chunks::<8>();
        for w in words {
            self.word(u64::from_le_bytes(*w));
        }
        if !rest.is_empty() {
            let mut b = [0u8; 8];
            b[..rest.len()].copy_from_slice(rest);
            self.word(u64::from_le_bytes(b));
        }
        // The length as a word of its own keeps "a" and "a\0" apart; a tag inside the last
        // word could be written by the data itself.
        self.word(bytes.len() as u64);
    }

    #[inline]
    fn write_u8(&mut self, v: u8) {
        self.word(u64::from(v));
    }

    #[inline]
    fn write_u16(&mut self, v: u16) {
        self.word(u64::from(v));
    }

    #[inline]
    fn write_u32(&mut self, v: u32) {
        self.word(u64::from(v));
    }

    #[inline]
    fn write_u64(&mut self, v: u64) {
        self.word(v);
    }

    #[inline]
    fn write_usize(&mut self, v: usize) {
        self.word(v as u64);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::hash::Hash;

    fn h<T: Hash>(k: Keyed, v: &T) -> u64 {
        k.hash_one(v)
    }

    #[test]
    fn equal_values_hash_alike_and_near_ones_apart() {
        let k = Keyed::default();
        assert_eq!(h(k, &"ab"), h(k, &String::from("ab")));
        let mut seen = std::collections::HashSet::new();
        for s in ["", "a", "a\0", "ab", "ba", "abcdefg", "abcdefg8", "abcdefgh", "abcdefgh\0", "é", "e\u{301}"] {
            assert!(seen.insert(h(k, &s)), "{s:?} collides");
        }
        // Low bits pick the bucket: neighbouring keys must spread over them.
        let buckets: std::collections::HashSet<u64> = (0u32..4096).map(|i| h(k, &i) & 4095).collect();
        assert!(buckets.len() > 2000, "{} buckets of 4096", buckets.len());
    }

    #[test]
    fn tables_are_keyed_apart() {
        assert_ne!(h(Keyed::default(), &42u32), h(Keyed::default(), &42u32));
    }
}
