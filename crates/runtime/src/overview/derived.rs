//! Provisional (#513, ADR 0034 section 12): the data derived from one revision of the canonical graph that the overview reuses: the hierarchy
//! index (per lens: the graph with its groups, the base hierarchy, the hierarchies of the cluster options asked) and the result cache
//! of the layout phase.
//!
//! One `RevisionDerived` belongs to one graph (one `Arc<Graph>` of a source's revision, or the graph an overview session was given): another graph
//! is another object, so nothing in it can be served for a graph it was not made on. It is shared by `Arc` (a source holds the one of its
//! current graph, its lens views clone it), it is a separate type from `Graph` (layout never changes the canonical graph), and each of its
//! parts has a lock of its own that is held for a lookup or an insert only, never across a build or a layout: readers do not wait for a
//! build, and two readers that want the same entry may both build it (the build is a pure function of its key, so the results are equal; the
//! first insert wins).
use super::{cache, Base, Places};
use arqlet_layout::overview::Hierarchy;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// The most lenses (bases) and the most hierarchies of cluster options (fresh) the index keeps; the least recently used goes first.
pub(super) const MAX_BASES: usize = 4;
pub(super) const MAX_FRESH: usize = 8;

struct Fresh {
    key: String,
    /// The key of the base it was made on.
    base: String,
    h: Arc<Hierarchy>,
    /// The clustering work that built it (charged again when a request with a work budget takes it).
    clustering: u64,
    used: u64,
}

struct BaseEntry {
    key: String,
    base: Arc<Base>,
    used: u64,
}

#[derive(Default)]
struct Index {
    bases: Vec<BaseEntry>,
    fresh: Vec<Fresh>,
    tick: u64,
    /// Lookups that found / did not find what they asked for, bases and fresh together (tests and measurements).
    hits: u64,
    misses: u64,
}

/// What the overview derives from a revision of the graph and keeps for the next request, of any view of it.
#[derive(Default)]
pub struct RevisionDerived {
    index: Mutex<Index>,
    results: Mutex<cache::Cache<Option<Places>>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    // Held for a lookup or an insert: a poisoned lock is taken over (nothing in it is half-written across a panic).
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl RevisionDerived {
    pub(super) fn base(&self, key: &str) -> Option<Arc<Base>> {
        let mut index = lock(&self.index);
        index.tick += 1;
        let tick = index.tick;
        match index.bases.iter_mut().find(|b| b.key == key) {
            Some(b) => {
                b.used = tick;
                let base = b.base.clone();
                index.hits += 1;
                Some(base)
            }
            None => {
                index.misses += 1;
                None
            }
        }
    }

    /// Keeps `base` under `key` unless an entry exists: the first insert wins, and the entry kept is returned (the one to use).
    pub(super) fn put_base(&self, key: String, base: Arc<Base>) -> Arc<Base> {
        let mut index = lock(&self.index);
        index.tick += 1;
        let used = index.tick;
        if let Some(b) = index.bases.iter_mut().find(|b| b.key == key) {
            b.used = used;
            return b.base.clone();
        }
        index.bases.push(BaseEntry {
            key,
            base: base.clone(),
            used,
        });
        while index.bases.len() > MAX_BASES {
            let oldest = index
                .bases
                .iter()
                .enumerate()
                .min_by_key(|(_, b)| b.used)
                .map(|(i, _)| i)
                .expect("a base to drop");
            index.bases.remove(oldest);
        }
        base
    }

    pub(super) fn fresh(&self, key: &str) -> Option<(Arc<Hierarchy>, u64)> {
        let mut index = lock(&self.index);
        index.tick += 1;
        let tick = index.tick;
        match index.fresh.iter_mut().find(|f| f.key == key) {
            Some(f) => {
                f.used = tick;
                let found = (f.h.clone(), f.clustering);
                index.hits += 1;
                Some(found)
            }
            None => {
                index.misses += 1;
                None
            }
        }
    }

    /// Keeps `h` under `key` unless an entry exists: the first insert wins, and the hierarchy kept is returned (the one to use).
    pub(super) fn put_fresh(
        &self,
        key: String,
        base: String,
        h: Arc<Hierarchy>,
        clustering: u64,
    ) -> Arc<Hierarchy> {
        let mut index = lock(&self.index);
        index.tick += 1;
        let used = index.tick;
        if let Some(f) = index.fresh.iter_mut().find(|f| f.key == key) {
            f.used = used;
            return f.h.clone();
        }
        index.fresh.push(Fresh {
            key,
            base,
            h: h.clone(),
            clustering,
            used,
        });
        while index.fresh.len() > MAX_FRESH {
            let oldest = index
                .fresh
                .iter()
                .enumerate()
                .min_by_key(|(_, f)| f.used)
                .map(|(i, _)| i)
                .expect("a hierarchy to drop");
            index.fresh.remove(oldest);
        }
        h
    }

    /// The result of the layout phase under `key`, as the layout would give it again.
    pub(super) fn result(
        &self,
        key: cache::Key,
    ) -> Option<(Arc<arqlet_model::Overview>, Arc<Option<Places>>)> {
        lock(&self.results).get(key)
    }

    pub(super) fn put_result(
        &self,
        key: cache::Key,
        overview: arqlet_model::Overview,
        places: Option<Places>,
        bytes: usize,
    ) {
        lock(&self.results).put(key, overview, places, bytes);
    }

    /// Drops the kept results (the revision moved); the index stays: it depends on the graph alone.
    pub fn clear_results(&self) {
        lock(&self.results).clear();
    }

    /// Drops the index (tests and a host that wants the memory back).
    pub fn clear_index(&self) {
        let mut index = lock(&self.index);
        index.bases.clear();
        index.fresh.clear();
    }

    /// The estimated bytes of the derived data (index and results), counted once for every holder.
    pub fn heap_bytes(&self) -> usize {
        self.results_bytes() + self.index_bytes()
    }

    /// (entries, hits, misses) of the result cache.
    pub fn result_stats(&self) -> (usize, u64, u64) {
        let results = lock(&self.results);
        let (hits, misses) = results.counts();
        (results.len(), hits, misses)
    }

    /// (bases, hierarchies of options, hits, misses) of the index.
    pub fn index_stats(&self) -> (usize, usize, u64, u64) {
        let index = lock(&self.index);
        (
            index.bases.len(),
            index.fresh.len(),
            index.hits,
            index.misses,
        )
    }

    /// The estimated bytes of the results kept.
    pub fn results_bytes(&self) -> usize {
        lock(&self.results).heap_bytes()
    }

    /// The estimated bytes of the index: each object once, however many entries and sessions hold it (the shared graph is the source's).
    pub fn index_bytes(&self) -> usize {
        let index = lock(&self.index);
        let mut seen: Vec<*const Hierarchy> = Vec::new();
        let mut total = 0;
        for b in &index.bases {
            total += b.base.grouped.heap_bytes();
            let p = Arc::as_ptr(&b.base.h);
            if !seen.contains(&p) {
                seen.push(p);
                total += crate::memory::hierarchy(&b.base.h);
            }
        }
        for f in &index.fresh {
            let p = Arc::as_ptr(&f.h);
            if !seen.contains(&p) {
                seen.push(p);
                total += crate::memory::hierarchy(&f.h);
            }
        }
        total
    }

    /// The bases of the index, owned when nothing else holds the derived data (the last holder gives them up without a copy).
    pub(super) fn into_bases(self: Arc<Self>) -> Vec<(String, Arc<Base>)> {
        match Arc::try_unwrap(self) {
            Ok(d) => d
                .index
                .into_inner()
                .unwrap_or_else(PoisonError::into_inner)
                .bases
                .into_iter()
                .map(|b| (b.key, b.base))
                .collect(),
            Err(shared) => shared.bases(),
        }
    }

    pub(super) fn bases(&self) -> Vec<(String, Arc<Base>)> {
        lock(&self.index)
            .bases
            .iter()
            .map(|b| (b.key.clone(), b.base.clone()))
            .collect()
    }

    pub(super) fn all_fresh(&self) -> Vec<(String, String, Arc<Hierarchy>, u64)> {
        lock(&self.index)
            .fresh
            .iter()
            .map(|f| (f.key.clone(), f.base.clone(), f.h.clone(), f.clustering))
            .collect()
    }
}

impl RevisionDerived {
    /// The kept results as a snapshot may carry them (see `export`).
    pub(super) fn with_results<R>(&self, f: impl FnOnce(&cache::Cache<Option<Places>>) -> R) -> R {
        f(&lock(&self.results))
    }
}
