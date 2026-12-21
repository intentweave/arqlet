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
/// A slot whose id left the list (a patch removed its node): probes go on past it, nothing is found in it.
const GONE: u32 = u32::MAX - 1;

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
    table: Table,
}

/// The table of an `IdIndex` without the ids (provisional, #262): positions found by hash, the ids themselves read through
/// a function from a position to its id (a graph's own node list), so a structure can keep it beside the graph it
/// describes with no copy of the ids. It answers only for the list it was built from.
#[derive(Debug, Clone)]
pub struct Table {
    repr: std::sync::Arc<Repr>,
    /// Ids added after the table was built (a patch that only adds): `(first position, table of those ids with positions
    /// counted from it)`. The base is shared between the tables of successive patches, not copied.
    tail: Option<(usize, std::sync::Arc<Repr>)>,
}

#[derive(Debug, Clone)]
enum Repr {
    /// `slots[i]` is a position (`EMPTY` for a free slot, `GONE` for a removed one) and `tags[i]` the top byte of the id's hash
    /// (5 bytes a slot, #583). The slot an id starts at is `start(hash, slots.len())`. At least twice the number of ids for a
    /// table that is patched, 1.7 times for a dense one (`Table::first_dense`).
    Hashed { slots: Vec<u32>, tags: Vec<u8> },
    /// Positions ordered by id, one for each distinct id (the first or the last of its repeats).
    Sorted(Vec<u32>),
}

impl Default for Table {
    fn default() -> Self {
        Table {
            repr: std::sync::Arc::new(empty_slots(0, false)),
            tail: None,
        }
    }
}

impl Default for IdIndex<'_> {
    fn default() -> Self {
        IdIndex {
            ids: Vec::new(),
            table: Table::default(),
        }
    }
}

/// Which of the positions of a repeated id a table keeps.
#[derive(Clone, Copy, PartialEq)]
enum Keep {
    First,
    Last,
}

fn empty_slots(len: usize, dense: bool) -> Repr {
    // `MAX_IDS` keeps the table within `usize` on 32-bit hosts (and the product below within `u64`).
    let wanted = if dense {
        len.max(1) * 17 / 10 + 8
    } else {
        (len.max(1) * 2).next_power_of_two()
    };
    Repr::Hashed {
        slots: vec![EMPTY; wanted],
        tags: vec![0; wanted],
    }
}

/// The slot a probe for hash `h` starts at in a table of `n` slots (`n` below 2^32): the low half of the hash scaled to `0..n`.
fn start(h: u64, n: usize) -> usize {
    (((h & 0xffff_ffff) * n as u64) >> 32) as usize
}

fn next(at: usize, n: usize) -> usize {
    if at + 1 == n {
        0
    } else {
        at + 1
    }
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

    fn build(ids: Vec<&'a str>, keep: Keep) -> (Self, Option<usize>) {
        let (table, repeat) = Table::build_keep(ids.len(), |i| ids[i], keep);
        (IdIndex { ids, table }, repeat)
    }

    /// The position of `id`.
    pub fn get(&self, id: &str) -> Option<usize> {
        self.table.get(id, |p| self.ids[p])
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
        self.table.is_hashed()
    }

    /// The table without the ids, for a list that keeps its ids itself.
    pub fn into_table(self) -> Table {
        self.table
    }
}

impl Table {
    /// The table of `len` ids, `id_of(position)` reading them; the first position of an id that repeats wins. Also the
    /// position of the first id that repeats an earlier one (if any does).
    pub fn first<S: std::ops::Deref<Target = str>>(
        len: usize,
        id_of: impl Fn(usize) -> S,
    ) -> (Table, Option<usize>) {
        Self::build_keep(len, id_of, Keep::First)
    }

    /// `first`, but the last position of an id that repeats wins (what collecting into a map gives).
    pub fn last<S: std::ops::Deref<Target = str>>(
        len: usize,
        id_of: impl Fn(usize) -> S,
    ) -> (Table, Option<usize>) {
        Self::build_keep(len, id_of, Keep::Last)
    }

    fn build_keep<S: std::ops::Deref<Target = str>>(
        len: usize,
        id_of: impl Fn(usize) -> S,
        keep: Keep,
    ) -> (Table, Option<usize>) {
        Self::build_keep_live(len, id_of, keep, |_| true, false)
    }

    /// `first`, in a table of 1.7 slots an id and 5 bytes a slot (about 8.5 bytes an id; `first` takes at least 10) for a list that
    /// is not patched: there is no room for `renumbered` (a patch builds the table anew). Tags (one byte of the hash) keep a probe
    /// from reading the ids of other slots, which for a compact list is a decode each.
    pub fn first_dense<S: std::ops::Deref<Target = str>>(
        len: usize,
        id_of: impl Fn(usize) -> S,
    ) -> (Table, Option<usize>) {
        Self::build_keep_live(len, id_of, Keep::First, |_| true, true)
    }

    /// `last`, dense as `first_dense`.
    pub fn last_dense<S: std::ops::Deref<Target = str>>(
        len: usize,
        id_of: impl Fn(usize) -> S,
    ) -> (Table, Option<usize>) {
        Self::build_keep_live(len, id_of, Keep::Last, |_| true, true)
    }

    /// `build_keep` over the positions for which `live` holds (#778: a tombstone holds no id).
    /// `first` over the positions for which `live` holds (a chunked source with tombstones, #778).
    pub fn first_live<S: std::ops::Deref<Target = str>>(
        len: usize,
        id_of: impl Fn(usize) -> S,
        live: impl Fn(usize) -> bool,
    ) -> Table {
        Self::build_keep_live(len, id_of, Keep::First, live, false).0
    }

    fn build_keep_live<S: std::ops::Deref<Target = str>>(
        len: usize,
        id_of: impl Fn(usize) -> S,
        keep: Keep,
        live: impl Fn(usize) -> bool,
        dense: bool,
    ) -> (Table, Option<usize>) {
        assert!(len <= MAX_IDS, "more ids than an index holds");
        let mut repr = empty_slots(len, dense);
        let Repr::Hashed { slots, tags } = &mut repr else {
            unreachable!("a new table is hashed");
        };
        let mut repeat: Option<usize> = None;
        let mut flooded = false;
        for at in 0..len {
            if !live(at) {
                continue;
            }
            match place(slots, tags, &id_of, at as u32, keep == Keep::Last) {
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
            let (sorted, first_repeat) = sort_positions(len, &id_of, keep, &live);
            return (
                Table {
                    repr: std::sync::Arc::new(Repr::Sorted(sorted)),
                    tail: None,
                },
                first_repeat,
            );
        }
        (
            Table {
                repr: std::sync::Arc::new(repr),
                tail: None,
            },
            repeat,
        )
    }

    /// The table of the same list with ids added after its end (`len` ids now, the first `from` as before), the first
    /// position of an id kept. The base is shared, not copied: the new ids get a small table of their own (the tail), unless
    /// they would outnumber a quarter of the base, when everything is built anew.
    pub fn extended<S: std::ops::Deref<Target = str>>(
        &self,
        len: usize,
        from: usize,
        id_of: impl Fn(usize) -> S,
    ) -> Table {
        self.extended_live(len, from, id_of, |_| true)
    }

    /// `extended` for a list with tombstones (#778): the positions for which `live` is false hold no id, in the tail and in a table
    /// built anew. (The base keeps pointing at a tombstone; `get_live` passes it by.)
    pub fn extended_live<S: std::ops::Deref<Target = str>>(
        &self,
        len: usize,
        from: usize,
        id_of: impl Fn(usize) -> S,
        live: impl Fn(usize) -> bool,
    ) -> Table {
        assert!(len <= MAX_IDS, "more ids than an index holds");
        debug_assert!(from <= len);
        let covered = self.tail.as_ref().map_or(from, |(f, _)| *f);
        if covered > 0
            && (len - covered) * 4 <= covered
            && matches!(*self.repr, Repr::Hashed { .. })
        {
            let (tail, _) = Self::build_keep_live(
                len - covered,
                |i| id_of(covered + i),
                Keep::First,
                |i| live(covered + i),
                false,
            );
            if matches!(*tail.repr, Repr::Hashed { .. }) {
                return Table {
                    repr: self.repr.clone(),
                    tail: Some((covered, tail.repr)),
                };
            }
        }
        Self::build_keep_live(len, id_of, Keep::First, live, false).0
    }

    /// The table of a list derived from the one this table was built from by dropping nodes and renumbering the rest
    /// (`remap`: the new position of an old position, `None` for one that goes), with the ids from `fresh_from` on added.
    /// The slots keep their place (it depends on the id only), so no id is hashed but the new ones: a slot is renumbered or
    /// marked gone. Built anew when the table has no room, its probes grow too long, or it is not a plain hash table.
    pub fn renumbered<S: std::ops::Deref<Target = str>>(
        &self,
        len: usize,
        fresh_from: usize,
        remap: impl Fn(usize) -> Option<usize>,
        id_of: impl Fn(usize) -> S,
    ) -> Table {
        assert!(len <= MAX_IDS, "more ids than an index holds");
        if let (Repr::Hashed { slots, tags }, None) = (&*self.repr, &self.tail) {
            let mut slots = slots.clone();
            let mut tags = tags.clone();
            let mut used = 0usize;
            for slot in slots.iter_mut() {
                if *slot == EMPTY {
                    continue;
                }
                if *slot != GONE {
                    *slot = match remap(*slot as usize) {
                        Some(p) => p as u32,
                        None => GONE,
                    };
                }
                used += 1;
            }
            if (used + len.saturating_sub(fresh_from)) * 2 <= slots.len() {
                let mut ok = true;
                for at in fresh_from..len {
                    if place(&mut slots, &mut tags, &id_of, at as u32, false).is_err() {
                        ok = false;
                        break;
                    }
                }
                if ok && longest_run(&slots) <= MAX_RUN {
                    return Table {
                        repr: std::sync::Arc::new(Repr::Hashed { slots, tags }),
                        tail: None,
                    };
                }
            }
        }
        Self::build_keep(len, id_of, Keep::First).0
    }

    /// Provisional (#1046): the table of the list after the positions in `removed` (ascending, each once) left it and the others moved
    /// down in their order, edited where it stands: no id is hashed and, when nothing else holds the slots, nothing is allocated (a
    /// shared table is copied first). A slot is renumbered or marked gone, as `renumbered` does, so its probes keep their places
    /// (a slot that is gone stays occupied for them). The tail of a table that was extended keeps its place after the positions
    /// that left before it. The ids are the same as in a table built anew; only the layout of the slots differs.
    pub fn renumber_removed(&mut self, removed: &[usize]) {
        let Some(&first) = removed.first() else {
            return;
        };
        debug_assert!(removed.windows(2).all(|w| w[0] < w[1]));
        let below = |p: usize| removed.partition_point(|&r| r < p);
        let covered = self.tail.as_ref().map_or(0, |(from, _)| *from);
        renumber_repr(
            std::sync::Arc::make_mut(&mut self.repr),
            0,
            0,
            removed,
            first,
        );
        if let Some((from, tail)) = self.tail.as_mut() {
            let moved = *from - below(*from);
            renumber_repr(
                std::sync::Arc::make_mut(tail),
                covered,
                moved,
                removed,
                first,
            );
            *from = moved;
        }
    }

    /// The position of `id` in the list `id_of` reads.
    pub fn get<S: std::ops::Deref<Target = str>>(
        &self,
        id: &str,
        id_of: impl Fn(usize) -> S,
    ) -> Option<usize> {
        self.get_live(id, id_of, |_| true)
    }

    /// `get`, where a position for which `live` is false (a tombstone, #778) does not hold its id: the probe goes on past it, and the
    /// ids added after the table was built (the tail) are asked next, so an id removed and added again is found at its new position.
    pub fn get_live<S: std::ops::Deref<Target = str>>(
        &self,
        id: &str,
        id_of: impl Fn(usize) -> S,
        live: impl Fn(usize) -> bool,
    ) -> Option<usize> {
        if let Some(p) = repr_get(&self.repr, id, &id_of, &live) {
            return Some(p);
        }
        let (from, tail) = self.tail.as_ref()?;
        repr_get(tail, id, &|i| id_of(from + i), &|i| live(from + i)).map(|p| from + p)
    }

    /// Whether the table is a hash table (false: the ids collided and a sorted list stands in).
    pub fn is_hashed(&self) -> bool {
        matches!(*self.repr, Repr::Hashed { .. })
    }

    /// The heap the table takes, in bytes (a base shared with another table is counted in each).
    pub fn heap_bytes(&self) -> usize {
        let of = |r: &Repr| match r {
            Repr::Hashed { slots, tags } => slots.capacity() * 4 + tags.capacity(),
            Repr::Sorted(order) => order.capacity() * std::mem::size_of::<u32>(),
        };
        of(&self.repr) + self.tail.as_ref().map_or(0, |(_, t)| of(t))
    }

    /// The heap of the table without its tail (the ids a patch added after it was built). A table that was extended in place and one
    /// built anew for the same list differ only by it, so an estimate that wants the two alike counts this.
    pub fn base_heap_bytes(&self) -> usize {
        match &*self.repr {
            Repr::Hashed { slots, tags } => slots.capacity() * 4 + tags.capacity(),
            Repr::Sorted(order) => order.capacity() * std::mem::size_of::<u32>(),
        }
    }

    /// How many ids the table holds (slots in use, the tail's included, those marked gone not counted); for tests and checks.
    pub fn live(&self) -> usize {
        let of = |r: &Repr| match r {
            Repr::Hashed { slots, .. } => {
                slots.iter().filter(|&&s| s != EMPTY && s != GONE).count()
            }
            Repr::Sorted(order) => order.len(),
        };
        of(&self.repr) + self.tail.as_ref().map_or(0, |(_, t)| of(t))
    }

    /// The positions of the distinct ids (the first of each) ordered by id; for a caller that needs the order of ids.
    pub fn positions_by_id<S: std::ops::Deref<Target = str>>(
        &self,
        len: usize,
        id_of: impl Fn(usize) -> S,
    ) -> Vec<usize> {
        let (sorted, _) = sort_positions(len, &id_of, Keep::First, &|_| true);
        sorted.into_iter().map(|p| p as usize).collect()
    }
}

/// `Table::renumber_removed` for one representation whose positions count from `base` (the old absolute position of its first
/// entry) and from `moved` after (the new one).
fn renumber_repr(repr: &mut Repr, base: usize, moved: usize, removed: &[usize], first: usize) {
    // `Ok`: the position left; `Err(k)`: `k` positions below it left.
    let remap = |p: u32| -> Option<u32> {
        let at = base + p as usize;
        if at < first {
            return Some((at - moved) as u32);
        }
        match removed.binary_search(&at) {
            Ok(_) => None,
            Err(k) => Some((at - k - moved) as u32),
        }
    };
    match repr {
        Repr::Hashed { slots, .. } => {
            for slot in slots.iter_mut() {
                if *slot == EMPTY || *slot == GONE {
                    continue;
                }
                *slot = remap(*slot).unwrap_or(GONE);
            }
        }
        Repr::Sorted(order) => {
            order.retain_mut(|p| match remap(*p) {
                Some(q) => {
                    *p = q;
                    true
                }
                None => false,
            });
        }
    }
}

fn repr_get<S: std::ops::Deref<Target = str>>(
    repr: &Repr,
    id: &str,
    id_of: &impl Fn(usize) -> S,
    live: &impl Fn(usize) -> bool,
) -> Option<usize> {
    match repr {
        Repr::Hashed { slots, tags } => {
            let h = hash_id(id);
            let tag = (h >> 56) as u8;
            let n = slots.len();
            let mut at = start(h, n);
            loop {
                let p = slots[at];
                if p == EMPTY {
                    return None;
                }
                if p != GONE && tags[at] == tag && *id_of(p as usize) == *id && live(p as usize) {
                    return Some(p as usize);
                }
                at = next(at, n);
            }
        }
        Repr::Sorted(order) => order
            .binary_search_by(|&p| (*id_of(p as usize)).cmp(id))
            .ok()
            .map(|k| order[k] as usize)
            .filter(|&p| live(p)),
    }
}

/// Puts position `position` into the table unless an equal id sits in it (then keeps that one, or replaces it when `replace`).
/// `Ok(Some(p))`: the position of the equal id. `Err`: a probe went past `MAX_RUN`.
fn place<S: std::ops::Deref<Target = str>>(
    slots: &mut [u32],
    tags: &mut [u8],
    id_of: &impl Fn(usize) -> S,
    position: u32,
    replace: bool,
) -> Result<Option<u32>, ()> {
    let id = id_of(position as usize);
    let h = hash_id(&id);
    let tag = (h >> 56) as u8;
    let n = slots.len();
    let mut at = start(h, n);
    for _ in 0..MAX_RUN {
        let p = slots[at];
        if p == EMPTY {
            slots[at] = position;
            tags[at] = tag;
            return Ok(None);
        }
        if p != GONE && tags[at] == tag && *id_of(p as usize) == *id {
            if replace {
                slots[at] = position;
                tags[at] = tag;
            }
            return Ok(Some(p));
        }
        at = next(at, n);
    }
    Err(())
}

/// The longest run of occupied slots, the table taken as a ring.
fn longest_run(slots: &[u32]) -> usize {
    let n = slots.len();
    let Some(start) = slots.iter().position(|&s| s == EMPTY) else {
        return n;
    };
    let (mut best, mut run) = (0, 0);
    for k in 1..=n {
        if slots[(start + k) % n] == EMPTY {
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
fn sort_positions<S: std::ops::Deref<Target = str>>(
    len: usize,
    id_of: &impl Fn(usize) -> S,
    keep: Keep,
    live: &impl Fn(usize) -> bool,
) -> (Vec<u32>, Option<usize>) {
    let mut order: Vec<u32> = (0..len as u32).filter(|&p| live(p as usize)).collect();
    order.sort_unstable_by(|&a, &b| {
        (*id_of(a as usize))
            .cmp(&*id_of(b as usize))
            .then(a.cmp(&b))
    });
    let mut kept: Vec<u32> = Vec::with_capacity(order.len());
    let mut repeat: Option<usize> = None;
    for &p in &order {
        match kept.last_mut() {
            Some(q) if *id_of(*q as usize) == *id_of(p as usize) => {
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
    fn a_dense_table_answers_as_a_normal_one_in_less_room() {
        let ids: Vec<String> = (0..50_000)
            .map(|i| format!("src::node:dir{}/dir{}/n{}", i % 7, i % 13, i))
            .collect();
        let mut more: Vec<&str> = ids.iter().map(String::as_str).collect();
        more.push(&ids[11]); // a repeat: first keeps 11, last keeps the new one
        let (normal, _) = Table::first(more.len(), |p| more[p]);
        let (dense, repeat) = Table::first_dense(more.len(), |p| more[p]);
        let (dense_last, _) = Table::last_dense(more.len(), |p| more[p]);
        assert_eq!(repeat, Some(50_000));
        assert!(dense.is_hashed() && dense_last.is_hashed());
        for (i, id) in more.iter().enumerate() {
            assert_eq!(dense.get(id, |p| more[p]), normal.get(id, |p| more[p]));
            let want = if i == 11 || i == 50_000 { 50_000 } else { i };
            assert_eq!(dense_last.get(id, |p| more[p]), Some(want));
        }
        assert_eq!(dense.get("absent", |p| more[p]), None);
        // 5 bytes a slot at 1.7 slots an id, against 5 bytes at 2 to 4.
        assert!(dense.heap_bytes() * 10 <= more.len() * 5 * 17 + 1_000);
        assert!(dense.heap_bytes() < normal.heap_bytes());
        // A patch of a dense table builds it anew and still answers.
        let kept: Vec<&str> = more[..more.len() - 1]
            .iter()
            .copied()
            .filter(|i| *i != ids[3])
            .collect();
        let patched = dense.renumbered(
            kept.len(),
            kept.len(),
            |o| match o {
                3 => None,
                o if o > 3 => Some(o - 1),
                o => Some(o),
            },
            |p| kept[p],
        );
        for (i, id) in kept.iter().enumerate() {
            assert_eq!(patched.get(id, |p| kept[p]), Some(i));
        }
        assert_eq!(patched.get(&ids[3], |p| kept[p]), None);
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
    fn an_extended_table_equals_a_new_one() {
        let ids = sample(2_000);
        let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
        let (old, _) = Table::first(1_000, |p| refs[p]);
        // The new ids repeat some old ones (the old position stays) and one another.
        let mut more = refs.clone();
        more.push(refs[5]);
        more.push("fresh");
        more.push("fresh");
        let len = more.len();
        let extended = old.extended(len, 1_000, |p| more[p]);
        let (built, _) = Table::first(len, |p| more[p]);
        for id in more.iter().chain(["", "absent"].iter()) {
            assert_eq!(
                extended.get(id, |p| more[p]),
                built.get(id, |p| more[p]),
                "{id}"
            );
        }
        // More ids than the old table has room for: a new build.
        let many: Vec<String> = (0..9_000).map(|i| format!("n{i}")).collect();
        let many: Vec<&str> = many.iter().map(String::as_str).collect();
        let (small, _) = Table::first(10, |p| many[p]);
        let grown = small.extended(many.len(), 10, |p| many[p]);
        assert!(many
            .iter()
            .enumerate()
            .all(|(i, id)| grown.get(id, |p| many[p]) == Some(i)));
    }

    #[test]
    fn colliding_ids_added_later_give_way_to_a_sorted_list() {
        let base: Vec<String> = (0..2_000).map(|i| format!("n{i}")).collect();
        let bad = colliding_ids(2_000);
        let all: Vec<&str> = base.iter().chain(bad.iter()).map(String::as_str).collect();
        let (old, _) = Table::first(2_000, |p| all[p]);
        let started = std::time::Instant::now();
        let extended = old.extended(all.len(), 2_000, |p| all[p]);
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
        assert!(all
            .iter()
            .enumerate()
            .all(|(i, id)| extended.get(id, |p| all[p]) == Some(i)));
        assert_eq!(extended.get("absent", |p| all[p]), None);
        // And by renumbering: a node goes, the colliding ones come.
        let remap = |o: usize| (o != 3).then(|| if o > 3 { o - 1 } else { o });
        let list: Vec<&str> = all
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != 3)
            .map(|(_, id)| *id)
            .collect();
        let renumbered = old.renumbered(list.len(), 1_999, remap, |p| list[p]);
        assert!(list
            .iter()
            .enumerate()
            .all(|(i, id)| renumbered.get(id, |p| list[p]) == Some(i)));
        assert_eq!(renumbered.get("n3", |p| list[p]), None);
    }

    #[test]
    fn a_table_renumbered_in_place_equals_a_new_one() {
        let ids = sample(3_000);
        let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
        // Distinct ids (a table keeps the first of a repeat): the list as it was, with a tail of ids added after the table.
        let all: Vec<String> = (0..3_000).map(|i| format!("id{i}")).collect();
        let all: Vec<&str> = all.iter().map(String::as_str).collect();
        let _ = refs;
        for with_tail in [false, true] {
            let (base, _) = Table::first(2_000, |p| all[p]);
            let old = if with_tail {
                base.extended(2_200, 2_000, |p| all[p])
            } else {
                base
            };
            let len = if with_tail { 2_200 } else { 2_000 };
            for removed in [
                vec![0usize],
                vec![5, 6, 1_999],
                vec![1_000, 2_000, 2_001, 2_199],
                (0..len).step_by(7).collect(),
                (0..len).collect(),
            ] {
                if !with_tail && removed.iter().any(|&r| r >= len) {
                    continue;
                }
                let mut table = old.clone();
                table.renumber_removed(&removed);
                let list: Vec<&str> = (0..len)
                    .filter(|p| removed.binary_search(p).is_err())
                    .map(|p| all[p])
                    .collect();
                for (i, id) in list.iter().enumerate() {
                    assert_eq!(table.get(id, |p| list[p]), Some(i), "{id}");
                }
                for &r in &removed {
                    assert_eq!(table.get(all[r], |p| list[p]), None, "{}", all[r]);
                }
                assert_eq!(table.get("absent", |p| list[p]), None);
                assert_eq!(table.live(), list.len());
                // The old table is a clone: its slots were copied, it still answers for the old list.
                assert_eq!(old.get(all[removed[0]], |p| all[p]), Some(removed[0]));
                // An id added after the removal is found next to the others (the tail follows the new end).
                let mut more = list.clone();
                more.push("later");
                let extended = table.extended(more.len(), list.len(), |p| more[p]);
                assert_eq!(extended.get("later", |p| more[p]), Some(list.len()));
                if let Some(id) = list.first() {
                    assert_eq!(extended.get(id, |p| more[p]), Some(0));
                }
            }
        }
        // A table that gave way to a sorted list is renumbered too.
        let bad = colliding_ids(2_000);
        let all: Vec<&str> = bad.iter().map(String::as_str).collect();
        let (mut sorted, _) = Table::first(all.len(), |p| all[p]);
        assert!(!sorted.is_hashed());
        sorted.renumber_removed(&[3, 100]);
        let list: Vec<&str> = (0..all.len())
            .filter(|p| *p != 3 && *p != 100)
            .map(|p| all[p])
            .collect();
        assert!(list
            .iter()
            .enumerate()
            .all(|(i, id)| sorted.get(id, |p| list[p]) == Some(i)));
        assert_eq!(sorted.get(all[3], |p| list[p]), None);
    }

    #[test]
    fn a_renumbered_table_equals_a_new_one() {
        let ids = sample(3_000);
        let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
        let (old, _) = Table::first(2_000, |p| refs[p]);
        // Every 7th node goes, the rest move up, and the last 1000 are new (some repeat an id that stays, some one that goes).
        let gone = |o: usize| o % 7 == 3;
        let mut next = 0;
        let mut at = vec![None; 2_000];
        let mut list: Vec<&str> = Vec::new();
        for o in 0..2_000 {
            if !gone(o) {
                at[o] = Some(next);
                next += 1;
                list.push(refs[o]);
            }
        }
        let fresh_from = list.len();
        list.extend(refs[2_000..].iter().copied());
        list.push(refs[3]);
        list.push("brand-new");
        let made = old.renumbered(list.len(), fresh_from, |o| at[o], |p| list[p]);
        let (built, _) = Table::first(list.len(), |p| list[p]);
        for id in list.iter().chain(["", "absent"].iter()) {
            assert_eq!(
                made.get(id, |p| list[p]),
                built.get(id, |p| list[p]),
                "{id}"
            );
        }
        // A table extended twice shares its base and still answers as a new one.
        let more: Vec<&str> = list.iter().copied().chain(["x1", "x2"]).collect();
        let (base, _) = Table::first(list.len(), |p| list[p]);
        let once = base.extended(list.len() + 1, list.len(), |p| more[p]);
        let twice = once.extended(more.len(), list.len() + 1, |p| more[p]);
        let (full, _) = Table::first(more.len(), |p| more[p]);
        for id in more.iter() {
            assert_eq!(
                twice.get(id, |p| more[p]),
                full.get(id, |p| more[p]),
                "{id}"
            );
        }
    }

    #[test]
    fn hash_is_pinned() {
        // The hash only places probes, but a build on another platform must place them the same way.
        assert_eq!(hash_id("d1/f2/s3"), 11921063203610312592);
        assert_ne!(hash_id("a"), hash_id("b"));
        assert_ne!(hash_id("abcdefgh"), hash_id("abcdefgi"));
        assert_ne!(hash_id("abcdefgh1"), hash_id("abcdefgh2"));
    }

    /// Tombstones (#778): an id at a position that is not live is not found, the id added again after it is (in the tail, or in a
    /// table built anew), also when the table was built over a list that has dead positions.
    #[test]
    fn a_dead_position_holds_no_id_and_the_id_added_again_is_found() {
        let mut ids: Vec<String> = (0..20).map(|i| format!("id{i}")).collect();
        let mut dead: Vec<usize> = Vec::new();
        let (table, _) = Table::first(ids.len(), |i| ids[i].clone().into_boxed_str());
        // Remove id3 and id4.
        dead.extend([3, 4]);
        let live = |d: &Vec<usize>| {
            let d = d.clone();
            move |p: usize| !d.contains(&p)
        };
        for gone in ["id3", "id4"] {
            let at = table.get(gone, |i| ids[i].clone().into_boxed_str());
            assert!(at.is_some());
            assert_eq!(
                table.get_live(gone, |i| ids[i].clone().into_boxed_str(), live(&dead)),
                None
            );
        }
        // id3 is added again at the end, then removed, then added again.
        ids.push("id3".into());
        let t2 = table.extended_live(
            ids.len(),
            20,
            |i| ids[i].clone().into_boxed_str(),
            live(&dead),
        );
        assert_eq!(
            t2.get_live("id3", |i| ids[i].clone().into_boxed_str(), live(&dead)),
            Some(20)
        );
        assert_eq!(
            t2.get_live("id4", |i| ids[i].clone().into_boxed_str(), live(&dead)),
            None
        );
        dead.push(20);
        ids.push("id3".into());
        let t3 = t2.extended_live(
            ids.len(),
            21,
            |i| ids[i].clone().into_boxed_str(),
            live(&dead),
        );
        assert_eq!(
            t3.get_live("id3", |i| ids[i].clone().into_boxed_str(), live(&dead)),
            Some(21)
        );
        // A table built anew over the list with dead positions skips them.
        let t4 = Table::first_live(ids.len(), |i| ids[i].clone().into_boxed_str(), live(&dead));
        assert_eq!(
            t4.get_live("id3", |i| ids[i].clone().into_boxed_str(), live(&dead)),
            Some(21)
        );
        assert_eq!(
            t4.get_live("id4", |i| ids[i].clone().into_boxed_str(), live(&dead)),
            None
        );
        assert_eq!(
            t4.get_live("id5", |i| ids[i].clone().into_boxed_str(), live(&dead)),
            Some(5)
        );
    }
}
