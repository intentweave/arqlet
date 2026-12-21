//! Provisional (#513, #489): a result cache for identical overview requests of one session.
//!
//! What it holds is the result of the layout phase (`lay_out`: the answer's `Overview` before its version is set, and the places
//! of a cut answer), under a key that names everything that phase reads: the request as the layout sees it (its start places
//! included, so the state a request continues from is part of the key), the groups of the lens in full, the hierarchy key, and the
//! shape of the hierarchy. A hit answers byte for byte what recomputing gives, because the layout is a pure function of these
//! (deterministic, the same for any thread count); the session's state after a hit is the one after a miss, because everything
//! the session keeps is set by the code after the layout.
//!
//! The cache belongs to the session's graph: a session given another graph (a new source revision for a lens view), a restore and
//! `release` drop it. It is bounded by a number of entries and by bytes (least recently used goes first) and its estimate is
//! part of the session's memory. It never serves a refused request: the layout-version check runs before it is asked.
use arqlet_model::Overview;
use arqlet_model::StableSort;
use serde_json::Value;
use std::sync::Arc;

/// The most results a session keeps.
pub(super) const MAX_ENTRIES: usize = 4;
/// The most bytes (estimated) the results of one session may take together; a result larger than that is not kept. 256 MiB holds
/// the whole overview of a million nodes (the estimate is 112 to 117 bytes a node at 40k and 200k, so about 130 to 150 MB at 1.15
/// million); 128 MiB did not (measured, `benchmarks/results/overview-floor-20261209.md`).
pub(super) const MAX_BYTES: usize = 256 << 20;

/// A 128-bit digest (two independent 64-bit lanes), so that a collision is not a practical concern. Deterministic on every
/// platform: it works on `u64` only.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Key(u64, u64);

impl Key {
    pub(super) fn parts(self) -> (u64, u64) {
        (self.0, self.1)
    }

    pub(super) fn from_parts(a: u64, b: u64) -> Key {
        Key(a, b)
    }
}

pub(super) struct Hasher {
    a: u64,
    b: u64,
}

impl Hasher {
    pub(super) fn new() -> Self {
        Hasher {
            a: 0xcbf2_9ce4_8422_2325,
            b: 0x9e37_79b9_7f4a_7c15,
        }
    }

    fn byte(&mut self, x: u8) {
        self.a = (self.a ^ x as u64).wrapping_mul(0x0000_0100_0000_01b3);
        self.b = (self.b.rotate_left(7) ^ x as u64).wrapping_mul(0xff51_afd7_ed55_8ccd);
    }

    pub(super) fn u64(&mut self, x: u64) {
        for b in x.to_le_bytes() {
            self.byte(b);
        }
    }

    pub(super) fn text(&mut self, s: &str) {
        self.bytes(s.as_bytes());
    }

    fn bytes(&mut self, s: &[u8]) {
        self.u64(s.len() as u64);
        for &b in s {
            self.byte(b);
        }
    }

    /// A JSON value, in a form that tells two different values apart; the keys of an object come in the map's order (sorted).
    /// `skip` names top-level keys that are left out (only at the top level).
    pub(super) fn value(&mut self, v: &Value) {
        match v {
            Value::Null => self.byte(0),
            Value::Bool(b) => {
                self.byte(1);
                self.byte(*b as u8);
            }
            Value::Number(n) => {
                if let Some(i) = n.as_i64() {
                    self.byte(2);
                    self.u64(i as u64);
                } else if let Some(u) = n.as_u64() {
                    self.byte(3);
                    self.u64(u);
                } else {
                    self.byte(4);
                    self.u64(n.as_f64().unwrap_or(f64::NAN).to_bits());
                }
            }
            Value::String(s) => {
                self.byte(5);
                self.bytes(s.as_bytes());
            }
            Value::Array(items) => {
                self.byte(6);
                self.u64(items.len() as u64);
                for item in items {
                    self.value(item);
                }
            }
            Value::Object(map) => {
                self.byte(7);
                self.u64(map.len() as u64);
                for (k, x) in map {
                    self.bytes(k.as_bytes());
                    self.value(x);
                }
            }
        }
    }

    /// `v` as an object without the named top-level fields.
    pub(super) fn object_without(&mut self, v: &Value, skip: &[&str]) {
        match v.as_object() {
            Some(map) => {
                self.byte(7);
                self.u64(
                    map.iter()
                        .filter(|(k, _)| !skip.contains(&k.as_str()))
                        .count() as u64,
                );
                for (k, x) in map.iter().filter(|(k, _)| !skip.contains(&k.as_str())) {
                    self.bytes(k.as_bytes());
                    self.value(x);
                }
            }
            None => self.value(v),
        }
    }

    pub(super) fn finish(&self) -> Key {
        Key(self.a, self.b)
    }
}

/// The estimated heap of an overview answer (its lists, strings and the optional parts by their sizes).
pub(super) fn overview_bytes(o: &Overview) -> usize {
    use std::mem::size_of;
    let strings = |v: &Vec<String>| {
        v.capacity() * size_of::<String>() + v.iter().map(|s| s.capacity()).sum::<usize>()
    };
    let numbers = |n: usize, size: usize| n * size;
    strings(&o.ids)
        + strings(&o.labels)
        + strings(&o.kinds)
        + numbers(o.parent.capacity(), 8)
        + numbers(o.x.capacity() + o.y.capacity() + o.r.capacity(), 8)
        + numbers(o.kind.capacity() + o.edges.capacity(), 4)
        + numbers(o.links.capacity(), 8)
        + o.edge_kinds.as_ref().map_or(0, strings)
        + o.edge_kind.as_ref().map_or(0, |v| numbers(v.capacity(), 4))
        + o.edge_weight.as_ref().map_or(0, |v| numbers(v.capacity(), 4))
        + o.edge_ids.as_ref().map_or(0, strings)
        + o.ports.as_ref().map_or(0, |p| {
            strings(&p.ids) + p.ids.len() * (4 + 1 + 8 + 8) + (p.edge_source.len() + p.edge_target.len()) * 4
        })
        + o.rows.as_ref().map_or(0, |r| strings(&r.ids) + strings(&r.label) + r.ids.len() * (4 + 4 * 8))
        + o.shown_by.as_ref().map_or(0, |v| numbers(v.capacity(), 4))
        // The parts a request adds on top (stats of containers, the cut, bus lines, the continuation) by what they hold
        // as numbers: counted as one number per node and edge each, a rough upper figure.
        + o.container_stats.as_ref().map_or(0, |_| numbers(o.ids.len(), 7 * 8))
        + o.bus_lines.capacity() * 96
        + 1024
}

struct Entry<P> {
    key: Key,
    overview: Arc<Overview>,
    places: Arc<P>,
    bytes: usize,
    used: u64,
}

/// The least-recently-used results of a session. `P` is what a cut answer keeps beside the overview (the places of every node).
pub(super) struct Cache<P> {
    entries: Vec<Entry<P>>,
    /// Counts the uses (a deterministic clock for the LRU order, never a time).
    tick: u64,
    hits: u64,
    misses: u64,
}

impl<P> Default for Cache<P> {
    fn default() -> Self {
        Cache {
            entries: Vec::new(),
            tick: 0,
            hits: 0,
            misses: 0,
        }
    }
}

impl<P: Clone> Cache<P> {
    /// The result under `key`, as the layout would give it again, and marks it as the latest used.
    /// Handed out as `Arc`s: the copy a caller makes of them is made outside any lock the cache sits behind.
    pub(super) fn get(&mut self, key: Key) -> Option<(Arc<Overview>, Arc<P>)> {
        self.tick += 1;
        match self.entries.iter_mut().find(|e| e.key == key) {
            Some(e) => {
                e.used = self.tick;
                self.hits += 1;
                Some((e.overview.clone(), e.places.clone()))
            }
            None => {
                self.misses += 1;
                None
            }
        }
    }

    /// Whether a result of `bytes` would be kept at all.
    pub(super) fn admits(bytes: usize) -> bool {
        bytes <= MAX_BYTES
    }

    /// Keeps a result of `bytes` (estimated) under `key`, dropping the least recently used until the bounds hold.
    pub(super) fn put(&mut self, key: Key, overview: Overview, places: P, bytes: usize) {
        if !Self::admits(bytes) {
            return;
        }
        self.entries.retain(|e| e.key != key);
        self.tick += 1;
        self.entries.push(Entry {
            key,
            overview: Arc::new(overview),
            places: Arc::new(places),
            bytes,
            used: self.tick,
        });
        while self.entries.len() > MAX_ENTRIES || self.heap_bytes() > MAX_BYTES {
            let oldest = self
                .entries
                .iter()
                .enumerate()
                .min_by_key(|(_, e)| e.used)
                .map(|(i, _)| i)
                .expect("an entry to drop");
            self.entries.remove(oldest);
        }
    }

    /// The kept results, least recently used first (what a snapshot may carry): key, overview, what a cut answer keeps beside it.
    pub(super) fn entries(&self) -> Vec<(Key, Arc<Overview>, Arc<P>)> {
        let mut all: Vec<&Entry<P>> = self.entries.iter().collect();
        all.stable_sort_by_key(|e| e.used);
        all.into_iter()
            .map(|e| (e.key, e.overview.clone(), e.places.clone()))
            .collect()
    }

    pub(super) fn clear(&mut self) {
        self.entries.clear();
    }

    pub(super) fn len(&self) -> usize {
        self.entries.len()
    }

    /// The estimated bytes of all results (the places of a cut answer are counted by the caller in `bytes`).
    pub(super) fn heap_bytes(&self) -> usize {
        self.entries.iter().map(|e| e.bytes).sum()
    }

    /// (hits, misses) since the session began; counts of lookups, for the measurement and the tests.
    pub(super) fn counts(&self) -> (u64, u64) {
        (self.hits, self.misses)
    }
}
