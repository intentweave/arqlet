//! The adjacency the executor walks (provisional): the edges of a node in a direction, read from the store once per run
//! into one flat array, so that a traversal does not allocate a `Vec` per step.

use crate::store::{Direction, EdgeRef, GraphStore};
use crate::value::NodeId;

const UNLOADED: usize = usize::MAX;

/// A lazy CSR: per direction, an offset and a length per node into one array of [`EdgeRef`]. A node's edges are loaded from
/// the store on first use, so a query that touches few nodes does not pay for the whole graph. Offsets are `usize` (32 bit
/// on `wasm32`; a graph has fewer than 2^32 edges, so `edges * 2` entries fit).
pub(crate) struct Adjacency {
    nodes: usize,
    lists: [Dir; 3],
}

struct Dir {
    /// Per node: where its edges start in `data` (`UNLOADED` before the first read) and how many there are.
    index: Vec<(usize, usize)>,
    data: Vec<EdgeRef>,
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
        };
        Adjacency {
            nodes,
            lists: [dir(), dir(), dir()],
        }
    }

    /// The range of `node`'s edges in `direction`, loading it when it is the first read. The edges are read with
    /// [`Adjacency::edge`], by position, so that a caller can go on using the adjacency (and load more) meanwhile.
    pub(crate) fn range(
        &mut self,
        store: &dyn GraphStore,
        node: NodeId,
        direction: Direction,
    ) -> (usize, usize) {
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
        }
        list.index[at]
    }

    pub(crate) fn edge(&self, direction: Direction, position: usize) -> EdgeRef {
        self.lists[slot(direction)].data[position]
    }
}
