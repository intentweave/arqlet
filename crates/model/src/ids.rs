//! Provisional (ADR 0019 decision 4, #262): ids interned for one pass over a graph.
//!
//! `IdIndex` gives every id of a list a dense `u32` index (its position) and finds it again by hashing, in place of a
//! `BTreeMap<&str, usize>` whose every lookup compares long, similar ids (paths of a code index share most of their bytes).
//! It borrows the ids (no copy of a string) and keeps 8 bytes a slot plus one fat pointer a id; it is built for one pass and
//! dropped. The hash only decides where a probe starts: answers never depend on it or on the order of the table, so every
//! result stays what the ordered map gave.
//!
//! Limits: positions are `u32` (`MAX_IDS`), so 32-bit WASM and 64-bit hosts index the same way. Hashes are computed in
//! `u64` with wrapping arithmetic and fixed byte order, the same on every platform.

/// The most ids one index holds. A graph with more is rejected by `validate` before an index is built.
pub const MAX_IDS: usize = u32::MAX as usize - 1;

const EMPTY: u32 = u32::MAX;

/// The hash of an id (provisional): eight bytes at a time, little-endian, mixed by multiplication and a final avalanche.
/// Deterministic on every platform (no `usize` arithmetic, no random seed).
pub fn hash_id(id: &str) -> u64 {
    const K: u64 = 0x9e37_79b9_7f4a_7c15;
    let bytes = id.as_bytes();
    let mut h: u64 = (bytes.len() as u64).wrapping_mul(K);
    let mut chunks = bytes.chunks_exact(8);
    for chunk in &mut chunks {
        let word = u64::from_le_bytes(chunk.try_into().expect("a chunk of eight bytes"));
        h = (h.rotate_left(5) ^ word).wrapping_mul(K);
    }
    let rest = chunks.remainder();
    if !rest.is_empty() {
        let mut word = 0u64;
        for (k, b) in rest.iter().enumerate() {
            word |= (*b as u64) << (8 * k);
        }
        h = (h.rotate_left(5) ^ word).wrapping_mul(K);
    }
    // Avalanche (the finalizer of MurmurHash3), so that the low bits the table uses depend on every byte.
    h ^= h >> 33;
    h = h.wrapping_mul(0xff51_afd7_ed55_8ccd);
    h ^= h >> 33;
    h = h.wrapping_mul(0xc4ce_b9fe_1a85_ec53);
    h ^ (h >> 33)
}

/// Id to position for a list of ids, by hashing. Which position an id has when it occurs more than once is chosen when
/// the index is built (`first` or `last`).
#[derive(Debug, Clone, Default)]
pub struct IdIndex<'a> {
    ids: Vec<&'a str>,
    /// `(upper half of the hash, position)`; `position == EMPTY` for a free slot. A power of two long, at least twice the
    /// number of distinct ids.
    slots: Vec<(u32, u32)>,
    mask: usize,
}

impl<'a> IdIndex<'a> {
    /// Positions of `ids`, the first position of an id when it repeats. Panics with more than `MAX_IDS` ids (a graph is
    /// validated against that limit first).
    pub fn first<I: IntoIterator<Item = &'a str>>(ids: I) -> Self {
        Self::build(ids, false)
    }

    /// Positions of `ids`, the last position of an id when it repeats (what collecting into a map gives).
    pub fn last<I: IntoIterator<Item = &'a str>>(ids: I) -> Self {
        Self::build(ids, true)
    }

    /// Positions of `ids`, or the position of the first id that repeats an earlier one.
    pub fn unique<I: IntoIterator<Item = &'a str>>(ids: I) -> Result<Self, usize> {
        let ids: Vec<&'a str> = ids.into_iter().collect();
        let mut index = Self::with_ids(ids);
        for at in 0..index.ids.len() {
            let id = index.ids[at];
            if index.place(id, at as u32, false).is_some() {
                return Err(at);
            }
        }
        Ok(index)
    }

    fn build<I: IntoIterator<Item = &'a str>>(ids: I, last: bool) -> Self {
        let mut index = Self::with_ids(ids.into_iter().collect());
        for at in 0..index.ids.len() {
            let id = index.ids[at];
            index.place(id, at as u32, last);
        }
        index
    }

    fn with_ids(ids: Vec<&'a str>) -> Self {
        assert!(ids.len() <= MAX_IDS, "more ids than an index holds");
        let wanted = (ids.len().max(1) * 2).next_power_of_two();
        IdIndex {
            ids,
            slots: vec![(0, EMPTY); wanted],
            mask: wanted - 1,
        }
    }

    /// Puts `id` at `position` unless an equal id sits in the table (then keeps it, or replaces it when `replace`).
    /// Returns the position of the equal id, if there is one.
    fn place(&mut self, id: &str, position: u32, replace: bool) -> Option<u32> {
        let h = hash_id(id);
        let tag = (h >> 32) as u32;
        let mut at = (h as usize) & self.mask;
        loop {
            let (t, p) = self.slots[at];
            if p == EMPTY {
                self.slots[at] = (tag, position);
                return None;
            }
            if t == tag && self.ids[p as usize] == id {
                if replace {
                    self.slots[at] = (tag, position);
                }
                return Some(p);
            }
            at = (at + 1) & self.mask;
        }
    }

    /// The position of `id`.
    pub fn get(&self, id: &str) -> Option<usize> {
        let h = hash_id(id);
        let tag = (h >> 32) as u32;
        let mut at = (h as usize) & self.mask;
        loop {
            let (t, p) = self.slots[at];
            if p == EMPTY {
                return None;
            }
            if t == tag && self.ids[p as usize] == id {
                return Some(p as usize);
            }
            at = (at + 1) & self.mask;
        }
    }

    pub fn contains(&self, id: &str) -> bool {
        self.get(id).is_some()
    }

    /// The number of ids the index was built from (repeats included).
    pub fn len(&self) -> usize {
        self.ids.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn sample(n: usize) -> Vec<String> {
        // Ids with long shared prefixes and repeats, like a code index's paths.
        (0..n)
            .map(|i| format!("dir{}/dir{}/file{}/symbol{}", i % 7, i % 13, i % 101, i / 3))
            .collect()
    }

    #[test]
    fn first_and_last_match_the_ordered_maps() {
        let ids = sample(5_000);
        let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
        let mut first: BTreeMap<&str, usize> = BTreeMap::new();
        let mut last: BTreeMap<&str, usize> = BTreeMap::new();
        for (i, id) in refs.iter().enumerate() {
            first.entry(id).or_insert(i);
            last.insert(id, i);
        }
        let a = IdIndex::first(refs.iter().copied());
        let b = IdIndex::last(refs.iter().copied());
        for id in &refs {
            assert_eq!(a.get(id), first.get(id).copied());
            assert_eq!(b.get(id), last.get(id).copied());
        }
        for missing in [
            "",
            "dir0",
            "dir0/dir0/file0/symbol",
            "dir0/dir0/file0/symbol0x",
        ] {
            assert_eq!(a.get(missing), first.get(missing).copied());
        }
        assert_eq!(a.len(), refs.len());
    }

    #[test]
    fn unique_reports_the_first_repeat() {
        let ok = IdIndex::unique(["a", "b", "c"]).unwrap();
        assert_eq!(ok.get("b"), Some(1));
        assert_eq!(IdIndex::unique(["a", "b", "a", "b"]).err(), Some(2));
        assert_eq!(IdIndex::unique(["", ""]).err(), Some(1));
        assert!(IdIndex::unique(std::iter::empty()).unwrap().is_empty());
    }

    #[test]
    fn empty_index_finds_nothing() {
        let index = IdIndex::first(std::iter::empty());
        assert_eq!(index.get("x"), None);
        assert!(!index.contains(""));
    }

    #[test]
    fn hash_is_pinned() {
        // The hash only places probes, but a build on another platform must place them the same way.
        assert_eq!(hash_id("d1/f2/s3"), 11921063203610312592);
        assert_ne!(hash_id("a"), hash_id("b"));
        assert_ne!(hash_id("abcdefgh"), hash_id("abcdefgi"));
        assert_ne!(hash_id("abcdefgh1"), hash_id("abcdefgh2"));
    }
}
