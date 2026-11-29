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
pub const MAX_IDS: usize = 1 << 30;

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

/// The longest probe or run of occupied slots a table tolerates before it gives way to a sorted list. With a hash that is
/// unseeded (the core takes no host randomness) an adversary can build ids that collide; this bound keeps every build and
/// every lookup at O(n log n) and O(log n) in that case, as the ordered maps were.
const MAX_RUN: usize = 256;

/// Id to position for a list of ids, by hashing; by a sorted list when the hash is made to collide (see `MAX_RUN`). Which
/// position an id has when it occurs more than once is chosen when the index is built (`first` or `last`). The answers
/// never depend on which of the two is in use.
#[derive(Debug, Clone)]
pub struct IdIndex<'a> {
    ids: Vec<&'a str>,
    repr: Repr,
}

#[derive(Debug, Clone)]
enum Repr {
    /// `(upper half of the hash, position)`; `position == EMPTY` for a free slot. A power of two long, at least twice the
    /// number of ids.
    Hashed { slots: Vec<(u32, u32)>, mask: usize },
    /// Positions ordered by id, one for each distinct id (the first or the last of its repeats).
    Sorted(Vec<u32>),
}

impl Default for IdIndex<'_> {
    fn default() -> Self {
        Self::with_ids(Vec::new())
    }
}

/// Which of the positions of a repeated id a table keeps.
#[derive(Clone, Copy, PartialEq)]
enum Keep {
    First,
    Last,
}

impl<'a> IdIndex<'a> {
    /// Positions of `ids`, the first position of an id when it repeats. Panics with more than `MAX_IDS` ids (a graph is
    /// validated against that limit first).
    pub fn first<I: IntoIterator<Item = &'a str>>(ids: I) -> Self {
        Self::build(ids.into_iter().collect(), Keep::First).0
    }

    /// Positions of `ids`, the last position of an id when it repeats (what collecting into a map gives).
    pub fn last<I: IntoIterator<Item = &'a str>>(ids: I) -> Self {
        Self::build(ids.into_iter().collect(), Keep::Last).0
    }

    /// Positions of `ids`, or the position of the first id that repeats an earlier one.
    pub fn unique<I: IntoIterator<Item = &'a str>>(ids: I) -> Result<Self, usize> {
        match Self::build(ids.into_iter().collect(), Keep::First) {
            (index, None) => Ok(index),
            (_, Some(at)) => Err(at),
        }
    }

    /// The index, and the position of the first id that repeats an earlier one (if any id does).
    fn build(ids: Vec<&'a str>, keep: Keep) -> (Self, Option<usize>) {
        assert!(ids.len() <= MAX_IDS, "more ids than an index holds");
        let mut index = Self::with_ids(ids);
        let Repr::Hashed { slots, mask } = &mut index.repr else {
            unreachable!("a new index is hashed");
        };
        let mut repeat: Option<usize> = None;
        let mut flooded = false;
        for at in 0..index.ids.len() {
            match place(slots, *mask, &index.ids, at as u32, keep == Keep::Last) {
                Ok(None) => {}
                Ok(Some(_)) => repeat = repeat.or(Some(at)),
                Err(()) => {
                    flooded = true;
                    break;
                }
            }
        }
        // A cluster of occupied slots longer than the bound would make lookups of absent ids long.
        if !flooded && longest_run(slots) > MAX_RUN {
            flooded = true;
        }
        if flooded {
            let (sorted, first_repeat) = sort_positions(&index.ids, keep);
            index.repr = Repr::Sorted(sorted);
            return (index, first_repeat);
        }
        (index, repeat)
    }

    fn with_ids(ids: Vec<&'a str>) -> Self {
        // `MAX_IDS` keeps the table within `usize` on 32-bit hosts.
        let wanted = (ids.len().max(1) * 2).next_power_of_two();
        IdIndex {
            ids,
            repr: Repr::Hashed {
                slots: vec![(0, EMPTY); wanted],
                mask: wanted - 1,
            },
        }
    }

    /// The position of `id`.
    pub fn get(&self, id: &str) -> Option<usize> {
        match &self.repr {
            Repr::Hashed { slots, mask } => {
                let h = hash_id(id);
                let tag = (h >> 32) as u32;
                let mut at = (h as usize) & mask;
                loop {
                    let (t, p) = slots[at];
                    if p == EMPTY {
                        return None;
                    }
                    if t == tag && self.ids[p as usize] == id {
                        return Some(p as usize);
                    }
                    at = (at + 1) & mask;
                }
            }
            Repr::Sorted(order) => order
                .binary_search_by(|&p| self.ids[p as usize].cmp(id))
                .ok()
                .map(|k| order[k] as usize),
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

    /// Whether the index is a hash table (false: the ids collided and a sorted list stands in).
    pub fn is_hashed(&self) -> bool {
        matches!(self.repr, Repr::Hashed { .. })
    }
}

/// Puts `ids[position]` into the table unless an equal id sits in it (then keeps that one, or replaces it when `replace`).
/// `Ok(Some(p))`: the position of the equal id. `Err`: a probe went past `MAX_RUN`.
fn place(
    slots: &mut [(u32, u32)],
    mask: usize,
    ids: &[&str],
    position: u32,
    replace: bool,
) -> Result<Option<u32>, ()> {
    let id = ids[position as usize];
    let h = hash_id(id);
    let tag = (h >> 32) as u32;
    let mut at = (h as usize) & mask;
    for _ in 0..MAX_RUN {
        let (t, p) = slots[at];
        if p == EMPTY {
            slots[at] = (tag, position);
            return Ok(None);
        }
        if t == tag && ids[p as usize] == id {
            if replace {
                slots[at] = (tag, position);
            }
            return Ok(Some(p));
        }
        at = (at + 1) & mask;
    }
    Err(())
}

/// The longest run of occupied slots, the table taken as a ring.
fn longest_run(slots: &[(u32, u32)]) -> usize {
    let n = slots.len();
    let Some(start) = slots.iter().position(|s| s.1 == EMPTY) else {
        return n;
    };
    let (mut best, mut run) = (0, 0);
    for k in 1..=n {
        if slots[(start + k) % n].1 == EMPTY {
            run = 0;
        } else {
            run += 1;
            best = best.max(run);
        }
    }
    best
}

/// The positions ordered by id, one for each distinct id (its first or last position), and the position of the first id that
/// repeats an earlier one.
fn sort_positions(ids: &[&str], keep: Keep) -> (Vec<u32>, Option<usize>) {
    let mut order: Vec<u32> = (0..ids.len() as u32).collect();
    order.sort_unstable_by(|&a, &b| ids[a as usize].cmp(ids[b as usize]).then(a.cmp(&b)));
    let mut kept: Vec<u32> = Vec::with_capacity(order.len());
    let mut repeat: Option<usize> = None;
    for &p in &order {
        match kept.last_mut() {
            Some(q) if ids[*q as usize] == ids[p as usize] => {
                // Positions of one id come in ascending order, so every later one has an equal id before it.
                repeat = Some(repeat.map_or(p as usize, |r| r.min(p as usize)));
                if keep == Keep::Last {
                    *q = p;
                }
            }
            _ => kept.push(p),
        }
    }
    (kept, repeat)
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

    /// 16-byte ASCII ids with one hash (before the final avalanche, so with one `hash_id`): the hash is unseeded and its
    /// steps invertible. `target` is the state after the second word; each first word gives the second one that reaches it.
    fn colliding_ids(count: usize) -> Vec<String> {
        const K: u64 = 0x9e37_79b9_7f4a_7c15;
        let mut inverse: u64 = 1;
        for _ in 0..6 {
            inverse = inverse.wrapping_mul(2u64.wrapping_sub(K.wrapping_mul(inverse)));
        }
        assert_eq!(K.wrapping_mul(inverse), 1);
        let target: u64 = 0x0123_4567_89ab_cdef;
        let h0 = 16u64.wrapping_mul(K);
        let mut out = Vec::new();
        let mut c: u64 = 0;
        while out.len() < count {
            c += 1;
            let mut w1 = 0u64;
            for k in 0..8 {
                w1 |= ((c >> (7 * k)) & 0x7f) << (8 * k);
            }
            let h1 = (h0.rotate_left(5) ^ w1).wrapping_mul(K);
            let w2 = target.wrapping_mul(inverse) ^ h1.rotate_left(5);
            if w2.to_le_bytes().iter().all(|b| *b < 0x80) {
                let mut bytes = w1.to_le_bytes().to_vec();
                bytes.extend_from_slice(&w2.to_le_bytes());
                out.push(String::from_utf8(bytes).expect("ascii"));
            }
        }
        out
    }

    #[test]
    fn colliding_ids_stay_fast_and_correct() {
        let ids = colliding_ids(30_000);
        let h = hash_id(&ids[0]);
        assert!(ids.iter().all(|i| hash_id(i) == h), "the ids do collide");
        let mut refs: Vec<&str> = ids.iter().map(String::as_str).collect();
        // Repeats among them, to check the choice of position and the first repeat.
        refs.push(&ids[7]);
        refs.push(&ids[3]);
        let started = std::time::Instant::now();
        let first = IdIndex::first(refs.iter().copied());
        let last = IdIndex::last(refs.iter().copied());
        let unique = IdIndex::unique(refs.iter().copied());
        assert!(
            started.elapsed() < std::time::Duration::from_secs(5),
            "colliding ids took {:?}",
            started.elapsed()
        );
        assert!(!first.is_hashed() && !last.is_hashed());
        assert_eq!(unique.err(), Some(30_000));
        assert_eq!(first.get(&ids[7]), Some(7));
        assert_eq!(last.get(&ids[7]), Some(30_000));
        assert_eq!(last.get(&ids[3]), Some(30_001));
        assert_eq!(first.get(&ids[29_999]), Some(29_999));
        assert_eq!(first.get("absent"), None);
        // Without repeats: unique is fine and finds every id.
        let clean = IdIndex::unique(refs[..30_000].iter().copied()).unwrap();
        assert!(ids
            .iter()
            .enumerate()
            .all(|(i, id)| clean.get(id) == Some(i)));
    }

    #[test]
    fn default_index_finds_nothing() {
        let index = IdIndex::default();
        assert_eq!(index.get("a"), None);
        assert!(!index.contains(""));
        assert!(index.is_hashed());
    }

    #[test]
    fn a_normal_list_stays_a_table() {
        let ids = sample(5_000);
        let index = IdIndex::first(ids.iter().map(String::as_str));
        assert!(index.is_hashed());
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
