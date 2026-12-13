//! The adjacency the executor walks (provisional): the edges of a node in a direction. A store that keeps prebuilt rows for
//! a direction ([`GraphStore::edge_row`], #314) is read in place; for the others the edges are read from the store once
//! per run into one flat array, so that a traversal does not allocate a `Vec` per step.

use crate::store::{Direction, EdgeRef, GraphStore};
use crate::value::NodeId;
use std::collections::BTreeSet;

const UNLOADED: usize = usize::MAX;

/// A lazy CSR: per direction, an offset and a length per node into one array of [`EdgeRef`]. A node's edges are loaded from
/// the store on first use, so a query that touches few nodes does not pay for the whole graph. Offsets are `usize` (32 bit
/// on `wasm32`; a graph has fewer than 2^32 edges, so `edges * 2` entries fit).
pub(crate) struct Adjacency {
    nodes: usize,
    lists: [Dir; 3],
    /// Provisional (ADR 0044, 8a): the nodes whose edges were read while the store said they are an open end (a sorted set:
    /// no hash order enters the demand).
    frontier: BTreeSet<NodeId>,
}

struct Dir {
    /// Per node: where its edges start in `data` (`UNLOADED` before the first read) and how many there are.
    index: Vec<(usize, usize)>,
    data: Vec<EdgeRef>,
    /// The nodes whose edges in this direction are an open end (asked once, when they were loaded).
    open: BTreeSet<u32>,
}

fn slot(direction: Direction) -> usize {
    match direction {
        Direction::Out => 0,
        Direction::In => 1,
        Direction::Both => 2,
    }
}

impl Adjacency {
    pub(crate) fn new(nodes: usize) -> Self {
        let dir = || Dir {
            index: Vec::new(),
            data: Vec::new(),
            open: BTreeSet::new(),
        };
        Adjacency {
            nodes,
            lists: [dir(), dir(), dir()],
            frontier: BTreeSet::new(),
        }
    }

    /// The range of `node`'s edges in `direction`, loading it when it is the first read. The edges are read with
    /// [`Adjacency::edge`], by position, so that a caller can go on using the adjacency (and load more) meanwhile.
    ///
    /// For a direction the store keeps rows for, nothing is loaded or copied: the range is `(0, row length)` and the edge at
    /// position `k` is the row's `k`th.
    pub(crate) fn range(
        &mut self,
        store: &dyn GraphStore,
        node: NodeId,
        direction: Direction,
    ) -> (usize, usize) {
        if let Some(len) = store.edge_row_len(node, direction) {
            // The open end is asked on every read here (the store answers from a table); the lazy path asks once.
            if store.open_end(node, direction) {
                self.frontier.insert(node);
            }
            return (0, len);
        }
        let list = &mut self.lists[slot(direction)];
        if list.index.is_empty() {
            // Allocated on the first read in this direction, not before.
            list.index = vec![(UNLOADED, 0); self.nodes];
        }
        let at = node.0 as usize;
        if list.index[at].0 == UNLOADED {
            let start = list.data.len();
            store.edges_into(node, direction, &mut list.data);
            list.index[at] = (start, list.data.len() - start);
            if store.open_end(node, direction) {
                list.open.insert(node.0);
            }
        }
        // Every read of an open end is recorded, not only the first: a later use of a node already loaded is a use too.
        if !list.open.is_empty() && list.open.contains(&node.0) {
            self.frontier.insert(node);
        }
        list.index[at]
    }

    /// The nodes whose edges were read through an open end, ascending.
    pub(crate) fn frontier(&self) -> &BTreeSet<NodeId> {
        &self.frontier
    }

    /// The edge at `position` of the range [`Adjacency::range`] gave for `node` in `direction`.
    pub(crate) fn edge(
        &self,
        store: &dyn GraphStore,
        node: NodeId,
        direction: Direction,
        position: usize,
    ) -> EdgeRef {
        match store.edge_at(node, direction, position) {
            Some(found) => found,
            None => self.lists[slot(direction)].data[position],
        }
    }
}
