//! Provisional (#521, ADR 0041 addendum "Structural sharing"): a vector in fixed-size chunks, each behind an `Arc`, so that two revisions
//! of a list share every chunk that the write between them did not touch. Not wired into `Graph` yet: this is the container of step
//! (d1) of the plan, with the tests of the properties the design relies on (sharing, copy on write, byte-identical serialization) and
//! the measurements of `crates/runtime/examples/chunked_cost.rs`.
//!
//! Append-and-modify, with two ways to remove: `take_sorted` renumbers the entries behind a removal (O(N) at the worst, ADR 0041
//! decision C), and `kill` marks entries dead (tombstones, ADR 0053 slice 5, #778): positions stay where they are, a write costs the
//! chunks of the bits it sets, and the passes (`iter`, `iter_from`, `to_vec`, serialization, equality) skip the dead. `len` is the
//! number of positions (live and dead); `live_len` the number of live entries. `get` of a dead position is `None`.
//!
//! Shape: a spine (`Arc<Vec<Arc<Vec<T>>>>`) of chunks of exactly `K` entries (the last may hold fewer). `K` is a power of two, so a
//! position `i` is chunk `i >> SHIFT`, offset `i & (K - 1)`. Cloning is one count. A write copies the spine (one pointer per `K`
//! entries) when another revision holds it and the touched chunk when another revision holds that, and nothing else.
//!
//! Positions are `usize` here for the API, but a list is limited to `MAX_IDS` entries (2^30, the bound of the id tables, which hold `u32`), so no
//! arithmetic here can overflow a 32-bit `usize` (WASM): `len <= MAX_IDS` is enforced by `push`.
use crate::ids::MAX_IDS;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::sync::Arc;

/// The default chunk length: 1 024 entries (a node chunk is about 130 KB, an edge chunk about 140 KB; the spine of 1M nodes is 7.8 KB).
pub const CHUNK: usize = 1024;

/// Provisional (ADR 0053, owner decision 2026-12-14; `benchmarks/results/chunk-size-sweep-20261214.md`): the chunk length of the node
/// list of a `SourceGraph` (1 024) and of its edge list (2 048). A type-level choice: the serialized form does not depend on it.
pub const NODE_CHUNK: usize = 1024;
pub const EDGE_CHUNK: usize = 2048;

/// A list in chunks of `K` entries (a power of two), append-and-modify only (no `remove`), shared between its clones until a write touches a chunk.
pub struct ChunkedVec<T, const K: usize = CHUNK> {
    spine: Arc<Vec<Arc<Vec<T>>>>,
    len: usize,
    /// Tombstones (#778): per chunk, the bits of its dead offsets (`None`: none dead there). Shared between clones like the chunks.
    dead: Option<Arc<Vec<Option<Arc<Vec<u64>>>>>>,
    dead_n: usize,
}

/// Provisional (ADR 0054, S1): the chunks of a list and their tombstone bits at one moment, held weakly (`ChunkedVec::marks`).
pub struct ChunkMarks<T> {
    chunks: Vec<std::sync::Weak<Vec<T>>>,
    dead: Vec<Option<std::sync::Weak<Vec<u64>>>>,
}

/// The passes over a list of chunks: the live entries from a position on, with their positions (`positions`) or without.
pub struct Iter<'a, T, const K: usize> {
    chunks: std::slice::Iter<'a, Arc<Vec<T>>>,
    current: std::slice::Iter<'a, T>,
    /// The position of the next entry of `current`.
    at: usize,
    dead: Option<&'a Vec<Option<Arc<Vec<u64>>>>>,
}

impl<'a, T, const K: usize> Iter<'a, T, K> {
    #[inline]
    fn is_dead(&self, at: usize) -> bool {
        match self.dead {
            None => false,
            Some(d) => dead_bit(d, at, K),
        }
    }
    /// The next live entry with its position.
    #[inline]
    pub fn next_at(&mut self) -> Option<(usize, &'a T)> {
        loop {
            match self.current.next() {
                Some(x) => {
                    let at = self.at;
                    self.at += 1;
                    if !self.is_dead(at) {
                        return Some((at, x));
                    }
                }
                None => {
                    let chunk = self.chunks.next()?;
                    self.current = chunk.iter();
                    // Every chunk before the last is full, so the position of its first entry is a multiple of `K`.
                    self.at = self.at.div_ceil(K) * K;
                }
            }
        }
    }
}

impl<'a, T, const K: usize> Iterator for Iter<'a, T, K> {
    type Item = &'a T;
    #[inline]
    fn next(&mut self) -> Option<&'a T> {
        self.next_at().map(|(_, x)| x)
    }
}

#[inline]
fn dead_bit(dead: &[Option<Arc<Vec<u64>>>], at: usize, k: usize) -> bool {
    match dead.get(at / k) {
        Some(Some(bits)) => {
            let within = at % k;
            bits[within >> 6] >> (within & 63) & 1 == 1
        }
        _ => false,
    }
}

impl<T, const K: usize> ChunkedVec<T, K> {
    const SHIFT: u32 = {
        assert!(K.is_power_of_two() && K >= 2, "K must be a power of two");
        K.trailing_zeros()
    };

    pub fn new() -> Self {
        let _ = Self::SHIFT;
        ChunkedVec {
            spine: Arc::new(Vec::new()),
            len: 0,
            dead: None,
            dead_n: 0,
        }
    }

    /// The number of positions, dead ones included (see `live_len`).
    pub fn len(&self) -> usize {
        self.len
    }

    /// The number of live entries.
    pub fn live_len(&self) -> usize {
        self.len - self.dead_n
    }

    /// The number of dead positions (tombstones).
    pub fn dead_len(&self) -> usize {
        self.dead_n
    }

    pub fn has_dead(&self) -> bool {
        self.dead_n > 0
    }

    /// Whether the position holds a tombstone.
    #[inline]
    pub fn is_dead(&self, at: usize) -> bool {
        self.dead.as_ref().is_some_and(|d| dead_bit(d, at, K))
    }

    /// The dead positions, ascending.
    pub fn dead_positions(&self) -> Vec<usize> {
        let mut out = Vec::with_capacity(self.dead_n);
        if let Some(d) = &self.dead {
            for (c, bits) in d.iter().enumerate() {
                let Some(bits) = bits else { continue };
                for (w, &word) in bits.iter().enumerate() {
                    let mut word = word;
                    while word != 0 {
                        let b = word.trailing_zeros() as usize;
                        out.push(c * K + w * 64 + b);
                        word &= word - 1;
                    }
                }
            }
        }
        out
    }

    /// The bytes of the tombstone bits (their spine and the chunks that hold any).
    pub fn dead_bytes(&self) -> usize {
        self.dead.as_ref().map_or(0, |d| {
            d.capacity() * std::mem::size_of::<Option<Arc<Vec<u64>>>>()
                + d.iter()
                    .flatten()
                    .map(|b| b.capacity() * std::mem::size_of::<u64>())
                    .sum::<usize>()
        })
    }

    /// Marks the entries at `positions` dead (each live and in range; a position twice is an error). O(positions): the spine of the
    /// bits and the bit chunks it touches are copied where another revision holds them; the entries stay where they are.
    pub fn kill(&mut self, positions: &[usize]) {
        if positions.is_empty() {
            return;
        }
        let words = K.div_ceil(64);
        let chunks = self.spine.len();
        let dead = Arc::make_mut(
            self.dead
                .get_or_insert_with(|| Arc::new(vec![None; chunks])),
        );
        if dead.len() < chunks {
            dead.resize(chunks, None);
        }
        for &at in positions {
            assert!(at < self.len, "a position in range");
            let bits = Arc::make_mut(
                dead[at >> Self::SHIFT].get_or_insert_with(|| Arc::new(vec![0u64; words])),
            );
            let within = at & (K - 1);
            let (w, b) = (within >> 6, within & 63);
            assert!(bits[w] >> b & 1 == 0, "a live position");
            bits[w] |= 1 << b;
            self.dead_n += 1;
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The entry at `at`. No separate check against `len`: every chunk but the last holds exactly `K` entries and the last holds the
    /// rest, so the chunk's own length bounds the offset.
    #[inline]
    pub fn get(&self, at: usize) -> Option<&T> {
        let found = self.spine.get(at >> Self::SHIFT)?.get(at & (K - 1));
        debug_assert_eq!(
            found.is_some(),
            at < self.len,
            "chunks are full but the last"
        );
        if self.dead.is_some() && self.is_dead(at) {
            return None;
        }
        found
    }

    /// The entry at `at` whether it is live or a tombstone (its text is still there; for a reader of ids that asks `is_dead` itself).
    #[inline]
    pub fn raw(&self, at: usize) -> &T {
        &self.spine[at >> Self::SHIFT][at & (K - 1)]
    }

    /// The chunks in order, as slices (the way a whole-list pass reads: no division per entry). Raw: the dead entries are in them
    /// (`is_dead`); `iter` skips them.
    pub fn chunks(&self) -> impl Iterator<Item = &[T]> {
        self.spine.iter().map(|c| c.as_slice())
    }

    /// The live entries in order.
    pub fn iter(&self) -> Iter<'_, T, K> {
        self.iter_from(0)
    }

    /// The live entries from position `from` on (`from` at most the length): O(1) to start, then one chunk slice after the other.
    pub fn iter_from(&self, from: usize) -> Iter<'_, T, K> {
        let (chunk, within) = (from >> Self::SHIFT, from & (K - 1));
        let rest = self.spine.get(chunk..).unwrap_or(&[]);
        let (current, others, at) = match rest.split_first() {
            Some((first, others)) => (first[within.min(first.len())..].iter(), others.iter(), from),
            None => ([].iter(), [].iter(), from),
        };
        Iter {
            chunks: others,
            current,
            at,
            dead: self.dead.as_deref(),
        }
    }

    /// Whether both lists hold the same spine (nothing written to either since one was cloned from the other).
    pub fn ptr_eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.spine, &other.spine)
    }

    /// How many chunks `self` and `other` hold in common (the same allocation at the same place). For tests and measurements.
    pub fn shared_chunks(&self, other: &Self) -> usize {
        self.spine
            .iter()
            .zip(other.spine.iter())
            .filter(|(a, b)| Arc::ptr_eq(a, b))
            .count()
    }

    /// Provisional (ADR 0054, S0): the chunks themselves, in order (their addresses tell what another revision shares).
    pub fn chunk_arcs(&self) -> &[Arc<Vec<T>>] {
        &self.spine
    }

    /// Provisional (ADR 0054, S0): whether both lists hold the same spine allocation.
    pub fn spine_shared(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.spine, &other.spine)
    }

    pub fn chunk_count(&self) -> usize {
        self.spine.len()
    }

    /// Provisional (ADR 0054, S1): the chunks and the tombstone bits of each as they are now, held weakly (they keep their addresses
    /// from being reused and do not keep the entries alive); `touched_since` says how many differ later.
    pub fn marks(&self) -> ChunkMarks<T> {
        ChunkMarks {
            chunks: self.spine.iter().map(Arc::downgrade).collect(),
            dead: (0..self.spine.len())
                .map(|c| {
                    self.dead
                        .as_ref()
                        .and_then(|d| d.get(c))
                        .and_then(|b| b.as_ref())
                        .map(Arc::downgrade)
                })
                .collect(),
        }
    }

    /// Provisional (ADR 0054, S1): how many chunks are those of `marks` (the same allocation at the same place), whatever their bits.
    pub fn kept_chunks(&self, marks: &ChunkMarks<T>) -> usize {
        self.spine
            .iter()
            .enumerate()
            .filter(|(c, a)| {
                marks
                    .chunks
                    .get(*c)
                    .is_some_and(|w| std::ptr::eq(w.as_ptr(), Arc::as_ptr(a)))
            })
            .count()
    }

    /// Provisional (ADR 0054, S1): the chunks that are not those of `marks` (a new chunk, a chunk a write copied) or whose tombstone
    /// bits are not (a removal set one): the chunks the writes since `marks` touched.
    pub fn touched_since(&self, marks: &ChunkMarks<T>) -> usize {
        self.touched_chunks_since(marks)
            .into_iter()
            .filter(|&touched| touched)
            .count()
    }

    /// Provisional (#550): `touched_since` per chunk, in the order of the spine.
    pub fn touched_chunks_since(&self, marks: &ChunkMarks<T>) -> Vec<bool> {
        (0..self.spine.len())
            .map(|c| {
                let same_chunk = marks
                    .chunks
                    .get(c)
                    .is_some_and(|w| std::ptr::eq(w.as_ptr(), Arc::as_ptr(&self.spine[c])));
                let bits = self
                    .dead
                    .as_ref()
                    .and_then(|d| d.get(c))
                    .and_then(|b| b.as_ref())
                    .map(Arc::as_ptr);
                let same_bits = match (marks.dead.get(c), bits) {
                    (Some(None), None) => true,
                    (Some(Some(w)), Some(p)) => std::ptr::eq(w.as_ptr(), p),
                    _ => false,
                };
                !(same_chunk && same_bits)
            })
            .collect()
    }

    /// The bytes of the spine alone (what a write copies besides the chunks it touches).
    pub fn spine_bytes(&self) -> usize {
        self.spine.len() * std::mem::size_of::<Arc<Vec<T>>>()
    }
}

impl<T: Clone, const K: usize> ChunkedVec<T, K> {
    pub fn from_vec(list: Vec<T>) -> Self {
        assert!(list.len() <= u32::MAX as usize, "list too long");
        let len = list.len();
        let mut spine = Vec::with_capacity(len.div_ceil(K));
        let mut rest = list.into_iter();
        loop {
            let mut chunk = Vec::with_capacity(K);
            chunk.extend(rest.by_ref().take(K));
            if chunk.is_empty() {
                break;
            }
            spine.push(Arc::new(chunk));
        }
        ChunkedVec {
            spine: Arc::new(spine),
            len,
            dead: None,
            dead_n: 0,
        }
    }

    /// The live entries, in order (a list with tombstones gives its compact form).
    pub fn to_vec(&self) -> Vec<T> {
        let mut out = Vec::with_capacity(self.live_len());
        if self.dead_n == 0 {
            for c in self.chunks() {
                out.extend_from_slice(c);
            }
        } else {
            out.extend(self.iter().cloned());
        }
        out
    }

    /// The live entries as one list that shares what they own with the chunks (`SharedVec::linked`): a copy of the entry headers,
    /// not of the strings behind them.
    pub fn to_shared(&self) -> crate::SharedVec<T>
    where
        T: crate::Shareable,
    {
        crate::SharedVec::linked(self.spine.as_ref().clone(), &self.dead_positions())
    }

    /// Drops the tombstones: the live entries move down and are numbered from 0 (the chunks before the first dead position stay
    /// as they are, shared). O(entries behind the first dead position). Returns the dead positions it removed, ascending.
    pub fn compact(&mut self) -> Vec<usize> {
        let positions = self.dead_positions();
        self.dead = None;
        self.dead_n = 0;
        self.take_sorted(&positions);
        positions
    }

    /// Appends `value`. Copies the spine if another list holds it, and the last chunk if another holds that; a full last chunk is
    /// left alone (shared) and a new one starts.
    pub fn push(&mut self, value: T) {
        assert!(self.len < MAX_IDS, "list too long");
        let spine = Arc::make_mut(&mut self.spine);
        if self.len & (K - 1) == 0 {
            let mut chunk = Vec::with_capacity(K);
            chunk.push(value);
            spine.push(Arc::new(chunk));
        } else {
            let last = spine.last_mut().expect("a chunk");
            let chunk = Arc::make_mut(last);
            if chunk.capacity() < K {
                // A chunk copied by `make_mut` has the room of its length only.
                chunk.reserve_exact(K - chunk.len());
            }
            chunk.push(value);
        }
        self.len += 1;
    }

    /// Takes the entries at `positions` (ascending, each in range) out of the list and returns them with their positions. The
    /// chunks before the first position stay as they are (shared); every chunk from there on is rebuilt, because the entries behind
    /// a removal move down: O(entries behind the first removal), moved out of the chunks that nothing else holds and cloned out of
    /// those another revision holds (ADR 0041 decision C: removals renumber in O(N) for now).
    pub fn take_sorted(&mut self, positions: &[usize]) -> Vec<(usize, T)> {
        let Some(&first) = positions.first() else {
            return Vec::new();
        };
        assert!(self.dead_n == 0, "compact the tombstones first");
        assert!(positions.windows(2).all(|w| w[0] < w[1]));
        assert!(positions[positions.len() - 1] < self.len);
        let spine = Arc::make_mut(&mut self.spine);
        let from = first >> Self::SHIFT;
        let tail: Vec<Arc<Vec<T>>> = spine.drain(from..).collect();
        let mut out = Vec::with_capacity(positions.len());
        let mut next = positions.iter().copied().peekable();
        let mut current: Vec<T> = Vec::with_capacity(K);
        let mut at = from << Self::SHIFT;
        for chunk in tail {
            let items = Arc::try_unwrap(chunk).unwrap_or_else(|shared| (*shared).clone());
            for item in items {
                if next.peek() == Some(&at) {
                    next.next();
                    out.push((at, item));
                } else {
                    current.push(item);
                    if current.len() == K {
                        spine.push(Arc::new(std::mem::replace(
                            &mut current,
                            Vec::with_capacity(K),
                        )));
                    }
                }
                at += 1;
            }
        }
        if !current.is_empty() {
            spine.push(Arc::new(current));
        }
        self.len -= positions.len();
        out
    }

    /// The entry at `at`, to change: copies the spine and the chunk of `at` where another list holds them.
    pub fn get_mut(&mut self, at: usize) -> Option<&mut T> {
        if at >= self.len || self.is_dead(at) {
            return None;
        }
        let spine = Arc::make_mut(&mut self.spine);
        let chunk = Arc::make_mut(&mut spine[at >> Self::SHIFT]);
        Some(&mut chunk[at & (K - 1)])
    }
}

impl<T, const K: usize> Clone for ChunkedVec<T, K> {
    fn clone(&self) -> Self {
        ChunkedVec {
            spine: Arc::clone(&self.spine),
            len: self.len,
            dead: self.dead.clone(),
            dead_n: self.dead_n,
        }
    }
}

impl<T, const K: usize> Default for ChunkedVec<T, K> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T, const K: usize> std::ops::Index<usize> for ChunkedVec<T, K> {
    type Output = T;
    fn index(&self, at: usize) -> &T {
        self.get(at).expect("position in range")
    }
}

impl<T: std::fmt::Debug, const K: usize> std::fmt::Debug for ChunkedVec<T, K> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list().entries(self.iter()).finish()
    }
}

impl<T: PartialEq, const K: usize> PartialEq for ChunkedVec<T, K> {
    fn eq(&self, other: &Self) -> bool {
        self.live_len() == other.live_len() && self.iter().zip(other.iter()).all(|(a, b)| a == b)
    }
}

/// Serialized as a plain list, so documents do not change.
impl<T: Serialize, const K: usize> Serialize for ChunkedVec<T, K> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.iter())
    }
}

impl<'de, T: Deserialize<'de> + Clone, const K: usize> Deserialize<'de> for ChunkedVec<T, K> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Vec::<T>::deserialize(deserializer).map(Self::from_vec)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type C = ChunkedVec<String, 4>;

    #[test]
    fn take_sorted_removes_the_first_and_the_last_position_in_one_call() {
        for n in [2, 3, 4, 5, 8, 9, 13] {
            let list = strings(n);
            let mut c = C::from_vec(list.clone());
            let kept = c.clone();
            let taken = c.take_sorted(&[0, n - 1]);
            assert_eq!(
                taken,
                vec![(0, list[0].clone()), (n - 1, list[n - 1].clone())]
            );
            assert_eq!(c.len(), n - 2);
            assert_eq!(c.to_vec(), list[1..n - 1].to_vec(), "n = {n}");
            // The clone made before is untouched.
            assert_eq!(kept.to_vec(), list);
        }
    }

    fn strings(n: usize) -> Vec<String> {
        (0..n).map(|i| format!("v{i}")).collect()
    }

    #[test]
    fn reads_like_a_vec() {
        for n in [0, 1, 3, 4, 5, 8, 9, 23] {
            let list = strings(n);
            let c = C::from_vec(list.clone());
            assert_eq!(c.len(), n);
            assert_eq!(c.to_vec(), list);
            assert_eq!(c.iter().cloned().collect::<Vec<_>>(), list);
            assert_eq!(c.chunk_count(), n.div_ceil(4));
            for (i, v) in list.iter().enumerate() {
                assert_eq!(&c[i], v);
            }
            assert!(c.get(n).is_none());
        }
    }

    /// Whole-list passes (#550): `iter`, `iter_from`, `chunks` and `get` yield exactly the entries in order across chunk boundaries
    /// at the default chunk length, and `get` is `None` from the length on.
    #[test]
    fn whole_passes_yield_every_entry_in_order_across_chunk_boundaries() {
        for n in [0usize, 1, 1023, 1024, 1025, 2049] {
            let list: Vec<u32> = (0..n as u32).collect();
            let c = ChunkedVec::<u32, CHUNK>::from_vec(list.clone());
            assert_eq!(c.iter().copied().collect::<Vec<_>>(), list, "n = {n}");
            assert_eq!(c.chunks().flatten().copied().collect::<Vec<_>>(), list);
            assert_eq!(c.chunks().map(<[u32]>::len).sum::<usize>(), n);
            assert!(c
                .chunks()
                .take(c.chunk_count().saturating_sub(1))
                .all(|s| s.len() == CHUNK));
            for from in [0, 1, 1023, 1024, 1025, 2048, n.saturating_sub(1), n] {
                if from <= n {
                    assert_eq!(
                        c.iter_from(from).copied().collect::<Vec<_>>(),
                        list[from..],
                        "n = {n}, from = {from}"
                    );
                }
            }
            for at in [
                0,
                1,
                1022,
                1023,
                1024,
                1025,
                2047,
                2048,
                n.saturating_sub(1),
                n,
                n + 1,
            ] {
                assert_eq!(c.get(at), list.get(at), "n = {n}, at = {at}");
            }
        }
    }

    #[test]
    fn serializes_as_a_plain_list() {
        let list = strings(11);
        let c = C::from_vec(list.clone());
        assert_eq!(
            serde_json::to_string(&c).unwrap(),
            serde_json::to_string(&list).unwrap()
        );
        let back: C = serde_json::from_str(&serde_json::to_string(&list).unwrap()).unwrap();
        assert_eq!(back, c);
    }

    #[test]
    fn a_clone_is_a_count_and_an_append_touches_the_tail_only() {
        let before = C::from_vec(strings(10)); // chunks of 4, 4, 2
        let mut after = before.clone();
        assert!(after.ptr_eq(&before));
        after.push("x".into());
        assert_eq!(after.len(), 11);
        assert_eq!(before.len(), 10);
        assert_eq!(
            after.shared_chunks(&before),
            2,
            "the two full chunks stay shared"
        );
        // The old revision is unchanged.
        assert_eq!(before.to_vec(), strings(10));
        // Filling the chunk and starting another shares everything before.
        after.push("y".into());
        after.push("z".into());
        assert_eq!(after.chunk_count(), 4);
        assert_eq!(after.shared_chunks(&before), 2);
    }

    #[test]
    fn a_push_onto_a_held_clone_with_a_full_last_chunk_starts_a_new_chunk() {
        let before = C::from_vec(strings(8)); // chunks of 4, 4: the last is exactly full
        let mut after = before.clone();
        after.push("x".into());
        assert_eq!(after.len(), 9);
        assert_eq!(after.chunk_count(), 3);
        assert_eq!(after.shared_chunks(&before), 2, "no full chunk is copied");
        assert_eq!(before.to_vec(), strings(8));
        assert_eq!(after.get(8).map(String::as_str), Some("x"));
    }

    #[test]
    fn an_empty_list_has_nothing_to_get_and_takes_a_push() {
        let mut list = C::new();
        assert!(list.is_empty());
        assert_eq!(list.get(0), None);
        assert_eq!(list.get_mut(0), None);
        list.push("a".into());
        assert_eq!(list.len(), 1);
        assert_eq!(list.get(0).map(String::as_str), Some("a"));
        assert_eq!(list.get(1), None);
    }

    #[test]
    fn a_change_copies_one_chunk() {
        let before = C::from_vec(strings(20));
        let mut after = before.clone();
        *after.get_mut(9).unwrap() = "changed".into();
        assert_eq!(
            after.shared_chunks(&before),
            4,
            "5 chunks, the one of position 9 copied"
        );
        assert_eq!(before[9], "v9");
        assert_eq!(after[9], "changed");
        // A sole owner writes in place: no copy at all.
        let mut alone = C::from_vec(strings(20));
        let first = alone.chunks().next().unwrap().as_ptr();
        *alone.get_mut(1).unwrap() = "c".into();
        assert_eq!(alone.chunks().next().unwrap().as_ptr(), first);
    }

    #[test]
    fn pushes_after_a_copy_do_not_reallocate_each_time() {
        let before = C::from_vec(strings(6)); // the last chunk holds 2
        let mut after = before.clone();
        after.push("a".into()); // copies the last chunk, with room for 4
        let at = after.chunks().last().unwrap().as_ptr();
        after.push("b".into());
        assert_eq!(after.chunks().last().unwrap().as_ptr(), at);
    }

    #[test]
    fn the_spine_is_what_every_write_copies() {
        let list = ChunkedVec::<u64, CHUNK>::from_vec((0..1_000_000u64).collect());
        assert_eq!(list.chunk_count(), 977);
        assert_eq!(list.spine_bytes(), 977 * std::mem::size_of::<usize>());
    }

    /// `take_sorted` takes the named entries out in order, leaves the rest in order, shares the chunks before the first removal with
    /// the list it was cloned from, and does not change that list (d1).
    #[test]
    fn taking_entries_out_renumbers_the_rest_and_shares_the_front() {
        for positions in [
            vec![],
            vec![0],
            vec![9],
            vec![3],
            vec![2, 5],
            vec![0, 1, 2, 3, 4],
            vec![4, 5, 8, 9],
            vec![1, 2, 3, 4, 5, 6, 7, 8],
            (0..10).collect(),
        ] {
            let all = strings(10);
            let original = C::from_vec(all.clone());
            let mut list = original.clone();
            let out = list.take_sorted(&positions);
            assert_eq!(out.iter().map(|(at, _)| *at).collect::<Vec<_>>(), positions);
            assert!(out.iter().all(|(at, v)| *v == all[*at]));
            let kept: Vec<String> = all
                .iter()
                .enumerate()
                .filter(|(i, _)| !positions.contains(i))
                .map(|(_, v)| v.clone())
                .collect();
            assert_eq!(list.to_vec(), kept, "{positions:?}");
            assert_eq!(list.len(), kept.len());
            assert_eq!(original.to_vec(), all, "the other revision is unchanged");
            if let Some(first) = positions.first() {
                assert!(list.shared_chunks(&original) >= first / 4);
            }
            // The list keeps working: a push after the removals lands behind the kept entries.
            list.push("tail".into());
            assert_eq!(list.get(kept.len()).map(String::as_str), Some("tail"));
        }
    }

    /// Tombstones (#778): `kill` marks positions dead without moving anything; the passes skip them, `get` is `None`, `len` still counts
    /// the positions, another revision keeps its own bits, and `compact` numbers the live entries from 0 again.
    #[test]
    fn dead_entries_are_skipped_by_every_pass_and_compact_drops_them() {
        for dead in [
            vec![],
            vec![0],
            vec![9],
            vec![3, 4, 5],
            vec![0, 4, 8],
            vec![2, 5, 9],
            (0..10).collect::<Vec<_>>(),
        ] {
            let all = strings(10);
            let before = C::from_vec(all.clone());
            let mut list = before.clone();
            list.kill(&dead);
            let live: Vec<String> = all
                .iter()
                .enumerate()
                .filter(|(i, _)| !dead.contains(i))
                .map(|(_, v)| v.clone())
                .collect();
            assert_eq!(list.len(), 10);
            assert_eq!(list.live_len(), live.len());
            assert_eq!(list.dead_len(), dead.len());
            assert_eq!(list.dead_positions(), dead);
            assert_eq!(list.to_vec(), live, "{dead:?}");
            assert_eq!(list.iter().cloned().collect::<Vec<_>>(), live);
            for at in 0..10 {
                assert_eq!(list.is_dead(at), dead.contains(&at));
                assert_eq!(list.get(at).is_none(), dead.contains(&at));
                assert_eq!(list.raw(at), &all[at]);
            }
            for from in 0..=10 {
                let want: Vec<&String> = all
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| *i >= from && !dead.contains(i))
                    .map(|(_, v)| v)
                    .collect();
                assert_eq!(
                    list.iter_from(from).collect::<Vec<_>>(),
                    want,
                    "from {from}"
                );
            }
            let mut positions = Vec::new();
            let mut it = list.iter();
            while let Some((at, _)) = it.next_at() {
                positions.push(at);
            }
            assert_eq!(
                positions,
                (0..10).filter(|i| !dead.contains(i)).collect::<Vec<_>>()
            );
            // The revision the list was cloned from has no tombstones, and equality is by the live entries.
            assert_eq!(before.dead_len(), 0);
            assert_eq!(before.to_vec(), all);
            assert_eq!(list == C::from_vec(live.clone()), true);
            // An append lands at the end of the positions.
            list.push("tail".into());
            assert_eq!(list.get(10).map(String::as_str), Some("tail"));
            assert_eq!(list.live_len(), live.len() + 1);
            // Compacting numbers the live entries from 0 and says which positions went.
            let mut compact = list.clone();
            assert_eq!(compact.compact(), dead);
            let mut want = live.clone();
            want.push("tail".into());
            assert_eq!(compact.to_vec(), want);
            assert_eq!(compact.len(), want.len());
            assert_eq!(compact.dead_len(), 0);
            assert_eq!(
                list.dead_len(),
                dead.len(),
                "the list it was cloned from keeps its bits"
            );
        }
    }

    #[test]
    fn killing_copies_the_bits_of_the_touched_chunks_only() {
        let before = C::from_vec(strings(40));
        let mut a = before.clone();
        a.kill(&[1]);
        let mut b = a.clone();
        b.kill(&[2, 33]);
        assert_eq!(a.dead_positions(), vec![1]);
        assert_eq!(b.dead_positions(), vec![1, 2, 33]);
        assert!(
            a.shared_chunks(&before) == 10 && b.shared_chunks(&before) == 10,
            "no chunk of entries is copied"
        );
        assert!(b.dead_bytes() > a.dead_bytes());
        assert_eq!(before.dead_bytes(), 0);
    }
}
