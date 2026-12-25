//! Provisional (#1134): the parent rows of a registered lens (#908) as the registry keeps them: sorted by id, in small chunks
//! behind `Arc`s, so that a `parentsDelta` rebuilds the chunks it touches and shares the others with the definition it changed
//! (which open views may still hold). With the rows go the number of rows below each container and a sum of the rows' hashes, so
//! that a delta is checked and keyed by what it changes, not by all rows.

use arqlet_model::ids::hash_id;
use arqlet_model::{LensParents, LensParentsDelta};
use serde::ser::{SerializeMap, SerializeSeq};
use serde::{Serialize, Serializer};
use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

/// The rows of a chunk when it is made; a chunk is split when it grows beyond twice this.
const CHUNK: usize = 64;

/// What the rows of an id hold beside the id.
pub(crate) trait RowValue: Clone {
    /// The heap of the value's strings.
    fn bytes(&self) -> usize;
}

impl RowValue for String {
    fn bytes(&self) -> usize {
        self.len()
    }
}

impl RowValue for (Option<String>, String) {
    fn bytes(&self) -> usize {
        self.0.as_ref().map_or(0, String::len) + self.1.len()
    }
}

impl RowValue for u32 {
    fn bytes(&self) -> usize {
        0
    }
}

/// Rows sorted by id, one for each id.
#[derive(Debug, Clone)]
pub(crate) struct SortedRows<V> {
    /// None of them empty.
    chunks: Vec<Arc<Vec<(String, V)>>>,
    len: usize,
    /// The heap of the ids and the values' strings.
    strings: usize,
}

impl<V> Default for SortedRows<V> {
    fn default() -> Self {
        SortedRows {
            chunks: Vec::new(),
            len: 0,
            strings: 0,
        }
    }
}

impl<V: RowValue> SortedRows<V> {
    /// Rows that are sorted by id and hold each id once.
    fn new(rows: impl Iterator<Item = (String, V)>) -> Self {
        let mut out = SortedRows::default();
        let mut chunk = Vec::new();
        for row in rows {
            out.len += 1;
            out.strings += row.0.len() + row.1.bytes();
            chunk.push(row);
            if chunk.len() == CHUNK {
                out.chunks.push(Arc::new(std::mem::take(&mut chunk)));
            }
        }
        if !chunk.is_empty() {
            chunk.shrink_to_fit();
            out.chunks.push(Arc::new(chunk));
        }
        out
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = &(String, V)> {
        self.chunks.iter().flat_map(|c| c.iter())
    }

    pub(crate) fn len(&self) -> usize {
        self.len
    }

    /// The chunk an id belongs to: the last one whose first id is not after it (the first chunk for an id before all).
    fn chunk_of(&self, id: &str) -> usize {
        self.chunks
            .partition_point(|c| c[0].0.as_str() <= id)
            .saturating_sub(1)
    }

    pub(crate) fn get(&self, id: &str) -> Option<&V> {
        let chunk = self.chunks.get(self.chunk_of(id))?;
        let at = chunk.binary_search_by(|r| r.0.as_str().cmp(id)).ok()?;
        Some(&chunk[at].1)
    }

    /// The rows with `changes` made (`None`: the id has no row afterwards). Chunks without a change are shared.
    fn changed(&self, changes: &BTreeMap<&str, Option<V>>) -> Self {
        let mut out = SortedRows {
            chunks: Vec::with_capacity(self.chunks.len() + 1),
            len: self.len,
            strings: self.strings,
        };
        let mut changes = changes.iter().peekable();
        let mut done = 0;
        while let Some((first, _)) = changes.peek() {
            let at = self.chunk_of(first).max(done);
            out.chunks.extend_from_slice(&self.chunks[done..at]);
            let old: &[(String, V)] = self.chunks.get(at).map_or(&[], |c| c.as_slice());
            // The changes of this chunk: those before the next chunk's first id.
            let next = self.chunks.get(at + 1).map(|c| c[0].0.as_str());
            let mut rows = Vec::with_capacity(old.len() + 1);
            let mut old = old.iter().peekable();
            while let Some((id, value)) =
                changes.next_if(|(id, _)| next.is_none_or(|next| **id < next))
            {
                while let Some(row) = old.next_if(|r| r.0.as_str() < *id) {
                    rows.push(row.clone());
                }
                if let Some(gone) = old.next_if(|r| r.0.as_str() == *id) {
                    out.len -= 1;
                    out.strings -= gone.0.len() + gone.1.bytes();
                }
                if let Some(value) = value {
                    out.len += 1;
                    out.strings += id.len() + value.bytes();
                    rows.push((id.to_string(), value.clone()));
                }
            }
            rows.extend(old.cloned());
            out.push_chunk(rows);
            done = (at + 1).min(self.chunks.len());
        }
        out.chunks.extend_from_slice(&self.chunks[done..]);
        out
    }

    /// Adds a rebuilt chunk: split when too long, joined to the one before when both are short.
    fn push_chunk(&mut self, mut rows: Vec<(String, V)>) {
        if rows.len() > 2 * CHUNK {
            while !rows.is_empty() {
                let rest = rows.split_off(rows.len().min(CHUNK));
                self.chunks.push(Arc::new(rows));
                rows = rest;
            }
            return;
        }
        if rows.is_empty() {
            return;
        }
        if let Some(last) = self.chunks.last_mut() {
            if rows.len() < CHUNK / 4 && last.len() + rows.len() <= CHUNK {
                let mut joined = Vec::with_capacity(last.len() + rows.len());
                joined.extend_from_slice(last);
                joined.append(&mut rows);
                *last = Arc::new(joined);
                return;
            }
        }
        self.chunks.push(Arc::new(rows));
    }

    fn heap_bytes(&self) -> usize {
        self.strings
            + self.len * std::mem::size_of::<(String, V)>()
            + self.chunks.capacity() * std::mem::size_of::<Arc<Vec<(String, V)>>>()
            + self.chunks.len() * std::mem::size_of::<Vec<(String, V)>>()
    }
}

type Container = (Option<String>, String);

fn node_hash(id: &str, parent: &str) -> u64 {
    hash_id(&serde_json::to_string(&(id, parent)).unwrap_or_default())
}

fn container_hash(id: &str, row: &Container) -> u64 {
    hash_id(&serde_json::to_string(&(id, &row.0, &row.1)).unwrap_or_default())
}

/// The parent rows of one definition. A node row of no parent is no row.
#[derive(Debug, Clone, Default)]
pub(crate) struct LensRows {
    pub(crate) nodes: SortedRows<String>,
    pub(crate) containers: SortedRows<Container>,
    /// The number of rows (of nodes and containers) whose parent is the id.
    below: SortedRows<u32>,
    /// The sums of the rows' hashes: a key that does not depend on the order or the way the rows were given.
    node_sum: u64,
    container_sum: u64,
}

impl LensRows {
    /// The rows of `lens_parents::normalized`: sorted by id, each id once, no node row of no parent.
    pub(crate) fn new(rows: LensParents) -> Self {
        let mut below: BTreeMap<String, u32> = BTreeMap::new();
        let (mut node_sum, mut container_sum) = (0u64, 0u64);
        for (id, parent) in &rows.nodes {
            if let Some(parent) = parent {
                *below.entry(parent.clone()).or_default() += 1;
                node_sum = node_sum.wrapping_add(node_hash(id, parent));
            }
        }
        for (id, parent, label) in &rows.containers {
            if let Some(parent) = parent {
                *below.entry(parent.clone()).or_default() += 1;
            }
            container_sum =
                container_sum.wrapping_add(container_hash(id, &(parent.clone(), label.clone())));
        }
        LensRows {
            nodes: SortedRows::new(
                rows.nodes
                    .into_iter()
                    .filter_map(|(id, parent)| Some((id, parent?))),
            ),
            containers: SortedRows::new(
                rows.containers
                    .into_iter()
                    .map(|(id, parent, label)| (id, (parent, label))),
            ),
            below: SortedRows::new(below.into_iter()),
            node_sum,
            container_sum,
        }
    }

    /// The part of the definition's key that stands for the rows.
    pub(crate) fn key_text(&self) -> String {
        format!(
            "{}\u{1}{}\u{1}{:016x}\u{1}{:016x}",
            self.nodes.len(),
            self.containers.len(),
            self.node_sum,
            self.container_sum
        )
    }

    /// The rows without the removed ones, with the given ones (an id given replaces its row). A delta that lists an id twice (in
    /// `nodes` or in `containers`) is refused, as the full definition is. Not checked beyond that (`fits`).
    pub(crate) fn changed(&self, delta: &LensParentsDelta) -> Result<LensRows, String> {
        let mut nodes: BTreeMap<&str, Option<String>> = BTreeMap::new();
        for (id, parent) in &delta.nodes {
            if nodes.insert(id, parent.clone()).is_some() {
                return Err(format!("The node {id} has two parent rows"));
            }
        }
        for id in &delta.remove_nodes {
            nodes.entry(id).or_insert(None);
        }
        let mut containers: BTreeMap<&str, Option<Container>> = BTreeMap::new();
        for (id, parent, label) in &delta.containers {
            if containers
                .insert(id, Some((parent.clone(), label.clone())))
                .is_some()
            {
                return Err(format!("The container {id} has two rows"));
            }
        }
        for id in &delta.remove_containers {
            containers.entry(id).or_insert(None);
        }
        let mut below: BTreeMap<&str, i64> = BTreeMap::new();
        let (mut node_sum, mut container_sum) = (self.node_sum, self.container_sum);
        for (&id, parent) in &nodes {
            if let Some(old) = self.nodes.get(id) {
                *below.entry(old).or_default() -= 1;
                node_sum = node_sum.wrapping_sub(node_hash(id, old));
            }
            if let Some(parent) = parent {
                *below.entry(parent).or_default() += 1;
                node_sum = node_sum.wrapping_add(node_hash(id, parent));
            }
        }
        for (&id, row) in &containers {
            if let Some(old) = self.containers.get(id) {
                if let Some(parent) = &old.0 {
                    *below.entry(parent).or_default() -= 1;
                }
                container_sum = container_sum.wrapping_sub(container_hash(id, old));
            }
            if let Some(row) = row {
                if let Some(parent) = &row.0 {
                    *below.entry(parent).or_default() += 1;
                }
                container_sum = container_sum.wrapping_add(container_hash(id, row));
            }
        }
        let below: BTreeMap<&str, Option<u32>> = below
            .into_iter()
            .filter(|&(_, by)| by != 0)
            .map(|(id, by)| {
                let n = i64::from(self.below.get(id).copied().unwrap_or(0)) + by;
                (id, u32::try_from(n).ok().filter(|&n| n > 0))
            })
            .collect();
        Ok(LensRows {
            nodes: self.nodes.changed(&nodes),
            containers: self.containers.changed(&containers),
            below: self.below.changed(&below),
            node_sum,
            container_sum,
        })
    }

    /// Whether these rows, made by `changed(delta)` from rows that were a hierarchy, still are one: looks only at what the delta
    /// names. Parents are containers, a container is not a node row, a removed container has nothing below it, no cycle.
    pub(crate) fn fits(&self, delta: &LensParentsDelta) -> bool {
        let container = |id: &str| self.containers.get(id).is_some();
        let nodes_fit = delta.nodes.iter().all(|(id, parent)| {
            parent
                .as_deref()
                .is_none_or(|p| container(p) && !container(id))
        });
        let removed_fit = delta
            .remove_containers
            .iter()
            .all(|id| container(id) || self.below.get(id).is_none());
        if !nodes_fit || !removed_fit {
            return false;
        }
        // A cycle goes through a container the delta gives: walk up from each, once over any chain.
        let mut clear: HashSet<&str> = HashSet::new();
        delta.containers.iter().all(|(id, _, _)| {
            if self.nodes.get(id).is_some() {
                return false;
            }
            let mut chain: HashSet<&str> = HashSet::new();
            let mut at = Some(id.as_str());
            while let Some(c) = at.filter(|c| !clear.contains(c)) {
                let Some(row) = self.containers.get(c) else {
                    return false;
                };
                if !chain.insert(c) {
                    return false;
                }
                at = row.0.as_deref();
            }
            clear.extend(chain);
            true
        })
    }

    /// All rows as the contract type.
    pub(crate) fn to_parents(&self) -> LensParents {
        LensParents {
            nodes: self
                .nodes
                .iter()
                .map(|(id, parent)| (id.clone(), Some(parent.clone())))
                .collect(),
            containers: self
                .containers
                .iter()
                .map(|(id, (parent, label))| (id.clone(), parent.clone(), label.clone()))
                .collect(),
        }
    }

    pub(crate) fn heap_bytes(&self) -> usize {
        self.nodes.heap_bytes() + self.containers.heap_bytes() + self.below.heap_bytes()
    }
}

/// The form of `LensParents`, written from the chunks.
impl Serialize for LensRows {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        struct Nodes<'a>(&'a SortedRows<String>);
        impl Serialize for Nodes<'_> {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                let mut seq = serializer.serialize_seq(Some(self.0.len()))?;
                for (id, parent) in self.0.iter() {
                    seq.serialize_element(&(id, parent))?;
                }
                seq.end()
            }
        }
        struct Containers<'a>(&'a SortedRows<Container>);
        impl Serialize for Containers<'_> {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                let mut seq = serializer.serialize_seq(Some(self.0.len()))?;
                for (id, (parent, label)) in self.0.iter() {
                    seq.serialize_element(&(id, parent, label))?;
                }
                seq.end()
            }
        }
        let mut map = serializer.serialize_map(None)?;
        if self.nodes.len() > 0 {
            map.serialize_entry("nodes", &Nodes(&self.nodes))?;
        }
        if self.containers.len() > 0 {
            map.serialize_entry("containers", &Containers(&self.containers))?;
        }
        map.end()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Against a `BTreeMap` over many changes: the same rows, chunks of a bounded length, unchanged chunks shared.
    #[test]
    fn changed_rows_are_those_of_a_map() {
        let mut map: BTreeMap<String, String> = (0..1000)
            .map(|i| (format!("n{i:04}"), "a".to_string()))
            .collect();
        let mut rows = SortedRows::new(map.clone().into_iter());
        let mut seed = 7u64;
        let mut next = move |below: u64| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            (seed >> 33) % below
        };
        for round in 0..300 {
            // Some rounds remove a whole range, others add many ids at one place.
            let at = next(1200);
            let ids: Vec<String> = match round % 3 {
                0 => (at..at + 200).map(|i| format!("n{i:04}")).collect(),
                1 => (0..300).map(|i| format!("n{at:04}-{i:03}")).collect(),
                _ => (0..9).map(|_| format!("n{:04}", next(1200))).collect(),
            };
            let changes: BTreeMap<&str, Option<String>> = ids
                .iter()
                .map(|id| {
                    let value = (round % 3 != 0 && next(4) != 0).then(|| format!("v{round}"));
                    (id.as_str(), value)
                })
                .collect();
            for (id, value) in &changes {
                match value {
                    Some(v) => map.insert(id.to_string(), v.clone()),
                    None => map.remove(*id),
                };
            }
            let changed = rows.changed(&changes);
            assert!(changed.iter().map(|(a, b)| (a, b)).eq(map.iter()));
            assert_eq!(changed.len(), map.len());
            assert_eq!(
                changed.strings,
                map.iter().map(|(a, b)| a.len() + b.len()).sum::<usize>()
            );
            assert!(changed
                .chunks
                .iter()
                .all(|c| !c.is_empty() && c.len() <= 2 * CHUNK));
            assert!(map.keys().all(|id| changed.get(id) == map.get(id)));
            if round % 3 == 2 {
                let shared = changed
                    .chunks
                    .iter()
                    .filter(|c| rows.chunks.iter().any(|d| Arc::ptr_eq(c, d)))
                    .count();
                assert!(shared + 12 >= rows.chunks.len(), "{shared}");
            }
            rows = changed;
        }
    }
}
