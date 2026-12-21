//! Provisional (ADR 0054, S3, #1013): the rows of a compact session read from its columns and its delta, with no plain graph made. A
//! page costs what it reads: the first `limit + 1` rows after the cursor, found by a binary search in the base's id order
//! (`CompactIndex::order`, made once per base) merged with the delta's added elements (kept in id order). The ordering, the hashes and the cursor are
//! those of `rows.rs` (the plain session is the oracle: `crates/runtime/tests/compact_delta.rs`).
use super::{HeadRow, Item, Page, RANK_EDGE, RANK_NODE};
use crate::patch::compact_plan::CompactIndex;
use arqlet_model::compact::CompactWhole;
use arqlet_model::compact_delta::CompactDelta;
use arqlet_model::{Edge, Node};

/// The base, the delta and the tables of the base that a read goes through.
pub(crate) struct Source<'a> {
    pub(crate) base: &'a CompactWhole,
    pub(crate) delta: &'a CompactDelta,
    pub(crate) index: &'a CompactIndex,
}

/// The live elements after `after` in id order: the base's (by `order`, skipping what the delta removed, with its entries in place)
/// merged with the added ones.
fn merged<'a, T: 'a>(
    order: &'a [u32],
    start: usize,
    added: Box<dyn Iterator<Item = u32> + 'a>,
    get: impl Fn(u32) -> Option<T> + Copy + 'a,
    id: impl Fn(&T) -> &str + Copy + 'a,
) -> Box<dyn Iterator<Item = T> + 'a> {
    let mut old = order[start..]
        .iter()
        .filter_map(move |k| get(*k))
        .peekable();
    let mut new = added.filter_map(get).peekable();
    Box::new(std::iter::from_fn(move || {
        let from_old = match (old.peek(), new.peek()) {
            (None, None) => return None,
            (Some(_), None) => true,
            (None, Some(_)) => false,
            (Some(a), Some(b)) => id(a).as_bytes() <= id(b).as_bytes(),
        };
        if from_old {
            old.next()
        } else {
            new.next()
        }
    }))
}

impl Source<'_> {
    /// The live node and edge counts.
    pub(crate) fn counts(&self) -> (usize, usize) {
        self.delta.live_counts()
    }

    pub(super) fn node_by_id(&self, id: &str) -> Option<Node> {
        match self.delta.added_node_key(id) {
            Some(key) => self.delta.node_at(self.base, key),
            None => {
                let at = self.index.node(self.base, id)?;
                self.delta.node_at(self.base, at as u32)
            }
        }
    }

    pub(super) fn edge_by_id(&self, id: &str) -> Option<Edge> {
        match self.delta.added_edge_key(id) {
            Some(key) => self.delta.edge_at(self.base, key),
            None => {
                let at = self.index.edge(self.base, id)?;
                self.delta.edge_at(self.base, at as u32)
            }
        }
    }

    /// The hash of the row `rank`, `id` as the session has it now (`None`: it has none).
    pub(super) fn row_hash(&self, ctx: super::Ctx, rank: u8, id: &str) -> Option<String> {
        match rank {
            RANK_NODE => self
                .node_by_id(id)
                .map(|n| super::hash_at(ctx, Item::Node(&n))),
            RANK_EDGE => self
                .edge_by_id(id)
                .map(|e| super::hash_at(ctx, Item::Edge(&e))),
            _ => None,
        }
    }

    /// The nodes, then the edges, after the page's start, in id order (the kinds a compact read serves are those of a default
    /// request, nodes and edges). Lazy: a reader takes what it needs.
    pub(super) fn rows_after<'s>(&'s self, page: &Page) -> impl Iterator<Item = HeadRow<'s>> + 's {
        let (base, delta, index) = (self.base, self.delta, self.index);
        let order = index.order(base);
        let after = |rank: u8| match &page.after {
            Some((r, id)) if *r == rank => Some(id.as_str()),
            _ => None,
        };
        let past = |rank: u8| page.after.as_ref().is_some_and(|(r, _)| *r > rank);
        let nodes: Box<dyn Iterator<Item = HeadRow<'s>> + 's> = if past(RANK_NODE) {
            Box::new(std::iter::empty())
        } else {
            let after = after(RANK_NODE);
            let start = after.map_or(0, |a| {
                order.nodes.partition_point(|k| {
                    base.lists()
                        .with_node_id(*k as usize, |s| s.as_bytes() <= a.as_bytes())
                })
            });
            Box::new(
                merged(
                    &order.nodes,
                    start,
                    delta.added_nodes_after(after),
                    move |k| delta.node_at(base, k),
                    |n: &Node| n.id.as_str(),
                )
                .map(HeadRow::Node),
            )
        };
        let edges: Box<dyn Iterator<Item = HeadRow<'s>> + 's> = if past(RANK_EDGE) {
            Box::new(std::iter::empty())
        } else {
            let after = after(RANK_EDGE);
            let start = after.map_or(0, |a| {
                order.edges.partition_point(|k| {
                    base.lists()
                        .with_edge_id(*k as usize, |s| s.as_bytes() <= a.as_bytes())
                })
            });
            Box::new(
                merged(
                    &order.edges,
                    start,
                    delta.added_edges_after(after),
                    move |k| delta.edge_at(base, k),
                    |e: &Edge| e.id.as_str(),
                )
                .map(HeadRow::Edge),
            )
        };
        nodes.chain(edges)
    }
}
