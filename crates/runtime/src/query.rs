//! Provisional (ADR 0021, stage M5b): the operation `query`, an openCypher query over the session's source graph and its
//! content (ADR 0023, R1).
//!
//! The query reads what the export contains (no synthetic bus nodes, unresolved edges left out) and the session's content
//! as its properties, in place: nothing is copied for it. The answer names ids and values. It maps them onto the current
//! view only on request (`"view": true`), because `ViewMap` is built over the whole source graph (ADR 0021, item 10): then
//! `shown` tells for each node id in the answer the box that shows it, and for each edge id the drawn line that carries it.
//!
//! With a session that loads properties on demand (`payload` with `loaded`, #278) a query that reads a property that is not
//! loaded answers `{ok: false, demand: {…}}` instead of reading null; see `arqlet_query_json` for the shape and the limits.
//!
//! A query sees the session's source graph. For an `import` with a `limit` that is the selection the engine kept (at most
//! 10 000 nodes and their ancestors), not the whole export; the answer says how large it was (`graph`).
//!
//! The operation exists only with the cargo feature `query`; without it every request is refused with that reason.
//!
//! Request: `query` (text), optional `params` (object of `$name` values), optional `maxSteps`, `maxRows`, `maxHops`
//! (the execution limits of ADR 0021 item 11), optional `overBudget` (`"answer"`: rows found so far and `truncated` at the
//! step limit, #351; see `arqlet_query_json`), optional `format: "mermaid"` with `maxNodes` and `maxChars` (#1185; see
//! `arqlet_query_json::mermaid`), optional `view`. A stateless `dispatch` request also carries the `snapshot`
//! and may carry `content` (`{"nodes": {id: {key: value}}, "edges": {…}}`); a session uses its own.
use crate::content::{Content, VIRTUAL_KEYS};
use arqlet_model::{GraphRead, Snapshot};
use serde_json::{json, Value};

/// A request that carries its snapshot (and, optionally, content with `loaded`, #278): the answer or an error.
pub fn query_response(v: &Value) -> Value {
    let result = serde_json::from_value::<Snapshot>(v["snapshot"].clone())
        .map_err(|e| e.to_string())
        .and_then(|snapshot| {
            let content = match v.get("content") {
                None | Some(Value::Null) => None,
                Some(c) => Some(content_of(c)?),
            };
            // Provisional (ADR 0044, 8a): a snapshot of a scope session with `demand: {structure: true}`.
            match snapshot.partial.as_ref() {
                Some(partial) if wants_structure(v) => {
                    query_scoped(&snapshot, content.as_ref(), None, partial, v)
                }
                _ => query_on(&snapshot, content.as_ref(), v),
            }
        });
    result.unwrap_or_else(|error| json!({"ok": false, "error": error}))
}

/// The content a stateless request brings; it may not use the model's own keys, as a session's content may not.
pub(crate) fn content_of(v: &Value) -> Result<Content, String> {
    let table = |part: &str| -> Result<crate::content::Properties, String> {
        match v.get(part) {
            None | Some(Value::Null) => Ok(Default::default()),
            Some(t) => serde_json::from_value(t.clone())
                .map_err(|e| format!("content.{part} must map ids to properties: {e}"))
                .and_then(|table: crate::content::Properties| {
                    for (id, properties) in &table {
                        if let Some(key) = VIRTUAL_KEYS
                            .iter()
                            .find(|key| properties.contains_key(**key))
                        {
                            return Err(format!(
                                "content key {key} is a property of the model itself (on {id}); use another name"
                            ));
                        }
                    }
                    Ok(table)
                }),
        }
    };
    let mut content = Content::from_tables(&table("nodes")?, &table("edges")?);
    // Provisional (#278): a stateless request may say what its `content` holds of the properties: `loaded` as `payload`
    // reads it; then what is not loaded is a demand.
    content.loaded = match v.get("loaded").filter(|l| !l.is_null()) {
        Some(l) => {
            let mut loaded = crate::content::Loaded::default();
            loaded.mark(l, None)?;
            Some(std::sync::Arc::new(loaded))
        }
        None => None,
    };
    Ok(content)
}

/// How often the index was built from scratch and how patches went (tests and measurements).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CacheStats {
    pub builds: usize,
    pub carried: usize,
    pub dropped: usize,
    /// Property indexes carried over patches (#344), and how often the row maps were carried.
    pub indexes_carried: usize,
    pub row_maps_carried: usize,
    /// Reads (`neighbourhood`, `details`, `find`, #352) answered from the kept structures, not by the whole-graph path.
    pub reads_kept: usize,
}

/// Provisional (#318, #314): what a session keeps of the query store between queries, so that a query does not index the
/// whole graph again: the structural index of the source graph and the count of content entries that name ids it does not
/// have. A request that may change the source graph or its content in a way the index cannot follow drops it, and the next
/// query builds it again lazily. A `patch` carries it over ([`QueryCache::carry`]) instead of dropping it: the index is
/// changed by what the patch touches. It is used only while it describes the very source graph the session holds (the same
/// `Arc`, which the cache keeps alive, so that its address cannot be taken by another graph) at the same snapshot revision,
/// and the content revision it was counted for is checked on every use: any doubt builds it again.
#[derive(Default)]
pub struct QueryCache {
    kept: Option<Kept>,
    /// Provisional (#605, PR 6): what the cache keeps for a session that holds its whole graph as the compact base (`kept` stays
    /// empty then): the id and adjacency index over the columns, and what a read needs beside it.
    compact: Option<CompactKept>,
    stats: CacheStats,
    /// Reads answered from the kept structures by callers that hold the cache only shared (#353); added to `stats.reads_kept`.
    shared_reads: std::sync::atomic::AtomicUsize,
    /// Provisional (#344, item 7): the node keys whose property index the session asked to have built ahead of the first
    /// query (`index` operation), in the order asked. Not dropped by `clear`; empty by default, and then nothing differs.
    configured: Vec<String>,
    /// The store was dropped since the configuration was set or last built: the next query builds it (`build_configured`).
    pending: bool,
    /// Tests: a smaller limit than `MAX_INDEX_WORK` (the real one needs millions of nodes).
    cap: Option<usize>,
    /// Provisional (#491): what the first read after a change needs (the index, the tree, the structure, the count of ignored
    /// content, the row maps), built by a reader that holds the cache only shared, off to the side of `kept` and set once. A cold
    /// build then never needs the session's write lock, which a writer waits for behind every running read and which keeps new
    /// readers out while it waits. `kept_ref` gives `kept`, else this; the next `&mut` use takes it into `kept` (`settle`).
    lazy: std::sync::OnceLock<Kept>,
    /// The same for a `kept` that a patch left without its tree or its view structure (it carried the index): the missing part,
    /// built for the `kept` it was made for (any `&mut` use settles it into `kept` first or drops it with the cache).
    lazy_tree: std::sync::OnceLock<std::sync::Arc<crate::reads::Tree>>,
    lazy_structure: std::sync::OnceLock<(
        std::sync::Arc<arqlet_model::ViewStructure>,
        crate::reads::Tree,
    )>,
    /// The count of ignored content (with the content revision it was counted for) and the row maps, for a `kept` that lacks them
    /// (a patch drops the rows and may ask for a recount), for the shared reads of a `query`; settled like the tree.
    lazy_ignored: std::sync::OnceLock<(usize, u64)>,
    lazy_rows: std::sync::OnceLock<std::sync::Arc<RowMaps>>,
    /// Provisional (ADR 0049 section 3): the nodes and edges whose properties the last query of a session with a payload budget read
    /// (only the exclusive way records them), for the session to take (`take_payload_reads`).
    payload_reads: (Vec<String>, Vec<String>),
    /// One builder of `lazy` at a time (the others wait for it, and only they).
    building: std::sync::Mutex<()>,
    /// Builds made into `lazy`, added to `stats.builds`.
    lazy_builds: std::sync::atomic::AtomicUsize,
}

/// Provisional (#344, item 7): the most work (nodes times keys) one `index` request or one pending build takes on. A guard,
/// not a measured bound: a backend's time limit per message (which restarts the process and loses its sessions) is the
/// host's to respect.
pub const MAX_INDEX_WORK: usize = 20_000_000;

pub fn index_work(nodes: usize, keys: usize) -> usize {
    nodes.saturating_mul(keys)
}

/// The index and the read structures of a compact base (see `QueryCache::compact`). The base is immutable, so the kept parts are good
/// while it is the very `Arc` (the cache holds it alive: its address cannot be taken by another) at the same snapshot revision.
pub(crate) struct CompactKept {
    base: std::sync::Arc<arqlet_model::compact::CompactWhole>,
    snapshot_revision: u64,
    index: std::sync::Arc<arqlet_query_model::ModelIndex>,
    ignored: usize,
    recount: bool,
    content_revision: u64,
    tree: Option<std::sync::Arc<crate::reads::Tree>>,
    structure: Option<(
        std::sync::Arc<arqlet_model::ViewStructure>,
        crate::reads::Tree,
    )>,
    views: std::sync::Mutex<Option<std::sync::Arc<crate::trace::ViewData>>>,
}

struct Kept {
    /// Shared, not owned, by the views of one source (ADR 0033 step 2): `QueryCache::share` hands them the same index, tree, row
    /// maps and property indexes. A session's own cache holds the only reference, so changing them in place copies nothing.
    index: std::sync::Arc<arqlet_query_model::ModelIndex>,
    ignored: usize,
    /// Whether `ignored` must be counted again before use (a patch removed ids).
    recount: bool,
    /// Read by the query's count of ignored content (the cargo feature `query`).
    #[cfg_attr(not(feature = "query"), allow(dead_code))]
    content_revision: u64,
    snapshot_revision: u64,
    /// The source graph the index describes, when the snapshot holds one in an `Arc`.
    source: Option<arqlet_model::Whole>,
    /// Provisional (#304): the content row of every node and edge of the source graph (by position), so that a read of a
    /// property needs no look-up by id; valid while the graph and the content's assignment of rows are the ones it was made for.
    rows: Option<std::sync::Arc<RowMaps>>,
    /// Property indexes (#304), built on first use of a key: the nodes that have a value of the key, ordered by it. Each says
    /// which state of the column and of the row assignment it describes.
    orders: std::collections::HashMap<String, OrderEntry>,
    /// Provisional (#352): the tree of the nodes (parent and children by position), for `details`, `find` and `neighbourhood`.
    /// Made on first use; dropped by a patch (it is made again from the graph when a read needs it).
    tree: Option<std::sync::Arc<crate::reads::Tree>>,
    /// Provisional (#352): the structure of the view when it differs from the source graph (communities, groups, rests of a
    /// partial reveal, a compacting filter), for a snapshot that holds none, and the tree of its nodes. Valid while it is the
    /// structure `structure_of_parts` gives for the snapshot's source and options.
    structure: Option<(
        std::sync::Arc<arqlet_model::ViewStructure>,
        crate::reads::Tree,
    )>,
    /// Provisional (#352): the view's data (visible nodes, drawn edges) a read maps onto, dropped by a patch.
    views: std::sync::Mutex<Option<std::sync::Arc<crate::trace::ViewData>>>,
}

/// What a cache held shared can give a read (provisional, #353): see `QueryCache::reads_ref`.
pub(crate) enum Readiness<'a> {
    Ready(crate::reads::Reads<'a>),
    Whole,
    Cold,
}

/// The content row of every node and edge of a graph (`NONE`: the id has no row), for the layouts of the content it was made for.
#[derive(Clone)]
struct RowMaps {
    node_layout: u64,
    edge_layout: u64,
    nodes: Vec<u32>,
    edges: Vec<u32>,
}

use crate::property_index::{build_order, NONE};

#[derive(Clone)]
struct OrderEntry {
    layout: u64,
    stamp: u64,
    order: std::sync::Arc<arqlet_query_model::NodeOrder>,
}

/// The prefix of the name an edge key's property index has in the map of the property indexes (#539).
const EDGE_PREFIX: &str = "\u{1}edge:";

/// The index of `key` over the nodes (made on first use, kept in `orders` while the column and the row assignment stay), when
/// the session can use one: the content is complete, the column is of one type, and the row maps exist for `nodes` nodes.
fn order_of(
    orders: &mut std::collections::HashMap<String, OrderEntry>,
    content: &Content,
    maps: &RowMaps,
    key: &str,
    nodes: usize,
    edges: bool,
) -> Option<(
    std::sync::Arc<arqlet_query_model::NodeOrder>,
    crate::content::Kind,
)> {
    if content.loaded.is_some() {
        return None;
    }
    let side = content.side(!edges);
    let column = side.column(key)?;
    let kind = column.kind()?;
    let rows = if edges { &maps.edges } else { &maps.nodes };
    if rows.len() != nodes {
        return None;
    }
    // The index of an edge key (provisional, #539) lives in the same map under a name no node key has; a patch carries only the
    // node ones (`carry_columns` finds no node column of that name and lets it go), and what drops the others drops it.
    let name = if edges {
        format!("{EDGE_PREFIX}{key}")
    } else {
        key.to_string()
    };
    if let Some(e) = orders.get(&name) {
        if e.layout == side.layout() && e.stamp == column.stamp() {
            return Some((e.order.clone(), kind));
        }
    }
    let order = std::sync::Arc::new(build_order(column, kind, rows));
    orders.insert(
        name,
        OrderEntry {
            layout: side.layout(),
            stamp: column.stamp(),
            order: order.clone(),
        },
    );
    Some((order, kind))
}

impl RowMaps {
    fn new(graph: impl GraphRead, content: &Content) -> RowMaps {
        let (n, e) = (content.side(true), content.side(false));
        let row = |side: &crate::property_columns::Side, id: &str| {
            side.row_of(id).map_or(NONE, |r| r as u32)
        };
        RowMaps {
            node_layout: n.layout(),
            edge_layout: e.layout(),
            nodes: graph.node_iter().map(|x| row(n, &x.id)).collect(),
            edges: graph.edge_iter().map(|x| row(e, &x.id)).collect(),
        }
    }

    fn fits(&self, graph: impl GraphRead, content: &Content) -> bool {
        self.node_layout == content.side(true).layout()
            && self.edge_layout == content.side(false).layout()
            && self.nodes.len() == graph.node_count()
            && self.edges.len() == graph.edge_count()
    }
}

impl Kept {
    /// Carries the row maps and the property indexes over a patch that took the graph from `old` to `new` (#344). What a patch
    /// does to the lists of nodes and edges is what `ModelIndex::apply_patch` relies on: those that stay keep their order, the
    /// removed ones are gone, the added ones come last. The content is not touched by a patch, so a row map is carried only
    /// while the content's row assignment is the one it was made for, and an index only while its column is the one it was
    /// made from. What cannot be shown to be so is dropped: the next query makes it again.
    fn carry_columns(
        &mut self,
        old: (usize, usize, Option<&arqlet_model::Whole>),
        new: &arqlet_model::Whole,
        patch: &arqlet_model::GraphPatch,
        content: &Content,
    ) -> (bool, usize) {
        let (old_nodes, old_edges, old) = old;
        use crate::property_index::{carry_order, renumbering, GONE};
        let rows = self.rows.take();
        let orders = std::mem::take(&mut self.orders);
        let Some(rows) = rows else { return (false, 0) };
        // Views of one source may still share the old row maps: this revision's are then a copy, the old ones stay theirs.
        let rows = std::sync::Arc::try_unwrap(rows).unwrap_or_else(|shared| (*shared).clone());
        let (nodes, edges) = (content.side(true), content.side(false));
        if rows.node_layout != nodes.layout() || rows.edge_layout != edges.layout() {
            return (false, 0);
        }
        if rows.nodes.len() != old_nodes || rows.edges.len() != old_edges {
            return (false, 0);
        }
        let added_edges = patch.edges.iter().filter(|e| e.target.is_some()).count();
        let (Some(kept_nodes), Some(kept_edges)) = (
            new.node_count().checked_sub(patch.nodes.len()),
            new.edge_count().checked_sub(added_edges),
        ) else {
            return (false, 0);
        };
        let removing = !patch.remove_nodes.is_empty() || !patch.remove_edges.is_empty();
        let (node_map, edge_map) = if removing {
            let Some(old) = old else { return (false, 0) };
            let n = renumbering(
                old.node_count(),
                |i| old.node(i).id.as_str(),
                kept_nodes,
                |i| new.node(i).id.as_str(),
            );
            let e = renumbering(
                old.edge_count(),
                |i| old.edge(i).id.as_str(),
                kept_edges,
                |i| new.edge(i).id.as_str(),
            );
            let (Some(n), Some(e)) = (n, e) else {
                return (false, 0);
            };
            (Some(n), Some(e))
        } else {
            // Nothing removed: the old lists are the start of the new ones.
            if kept_nodes != old_nodes || kept_edges != old_edges {
                return (false, 0);
            }
            (None, None)
        };
        let row_of = |side: &crate::property_columns::Side, id: &str| {
            side.row_of(id).map_or(NONE, |r| r as u32)
        };
        let carry_list = |old_rows: Vec<u32>, map: &Option<Vec<u32>>, kept: usize| -> Vec<u32> {
            match map {
                None => old_rows,
                Some(map) => {
                    let mut out = vec![NONE; kept];
                    for (i, &q) in map.iter().enumerate() {
                        if q != GONE {
                            out[q as usize] = old_rows[i];
                        }
                    }
                    out
                }
            }
        };
        let mut node_rows = carry_list(rows.nodes, &node_map, kept_nodes);
        node_rows.extend(new.node_iter_from(kept_nodes).map(|x| row_of(nodes, &x.id)));
        let mut edge_rows = carry_list(rows.edges, &edge_map, kept_edges);
        edge_rows.extend(new.edge_iter_from(kept_edges).map(|x| row_of(edges, &x.id)));
        // Grown by pushes: trimmed, as the lists the row maps were made as are.
        node_rows.shrink_to_fit();
        edge_rows.shrink_to_fit();
        let mut carried = 0usize;
        for (key, entry) in orders {
            let current = nodes.column(&key).filter(|c| {
                entry.layout == nodes.layout()
                    && entry.stamp == c.stamp()
                    && content.loaded.is_none()
            });
            let Some(column) = current else { continue };
            if let Some(order) = carry_order(
                entry.order,
                column,
                node_map.as_deref(),
                kept_nodes,
                &node_rows,
            ) {
                carried += 1;
                self.orders.insert(
                    key,
                    OrderEntry {
                        layout: entry.layout,
                        stamp: entry.stamp,
                        order: std::sync::Arc::new(order),
                    },
                );
            }
        }
        self.rows = Some(std::sync::Arc::new(RowMaps {
            node_layout: rows.node_layout,
            edge_layout: rows.edge_layout,
            nodes: node_rows,
            edges: edge_rows,
        }));
        (true, carried)
    }
}

/// What a `patch` is about to change in the query store: the graph and snapshot revision the index describes, when it
/// describes the session's current ones ([`QueryCache::hold`]).
#[derive(Default)]
pub struct Held {
    old: Option<Old>,
}

/// The graph the kept index describes, as a patch is about to change it.
enum Old {
    /// The graph itself (a patch that removes or moves ends needs its content). Held, so a patch cannot edit the graph where it
    /// stands.
    Whole(arqlet_model::Whole),
    /// Provisional (#249): for a patch that only adds, no more than what identifies it: the cache let go of the graph (the
    /// session's snapshot holds it alone, and the patch may edit it in place), and takes the new one when the patch is carried
    /// or the old one back when the patch is refused.
    Appended {
        revision: u64,
        address: usize,
        nodes: usize,
        edges: usize,
    },
}

/// What became of the kept index at a patch, for measurements and tests (`QueryCache::last_carry`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Carried {
    /// No index was kept (or it did not describe the session's graph): nothing to carry.
    #[default]
    Nothing,
    /// Carried over in place; touched rows are in the overlay.
    Overlay,
    /// Carried over in place; the CSR was folded.
    Compacted,
    /// The index could not say it describes the new graph; it was dropped (the next query builds it).
    Dropped,
}

impl QueryCache {
    /// What the cache holds: `kept`, else what a shared reader built into `lazy` (#491).
    /// Provisional (ADR 0054, S1): the revision moved and nothing else did (a fold): what is kept describes the same graph, so it
    /// is stamped with the new revision instead of being built again. The view data made for a drawing is dropped, as when a patch
    /// moves no structure.
    pub(crate) fn restamp(&mut self, revision: u64) {
        let lazy = self.lazy.get_mut();
        for kept in self.kept.iter_mut().chain(lazy) {
            kept.snapshot_revision = revision;
            *kept
                .views
                .get_mut()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
        }
        if let Some(compact) = self.compact.as_mut() {
            compact.snapshot_revision = revision;
        }
    }

    fn kept_ref(&self) -> Option<&Kept> {
        self.kept.as_ref().or_else(|| self.lazy.get())
    }

    /// Provisional (ADR 0049 section 3): the nodes and edges whose properties the last query read, taken (sorted; only for a session
    /// with a payload budget, otherwise empty).
    pub fn take_payload_reads(&mut self) -> (Vec<String>, Vec<String>) {
        std::mem::take(&mut self.payload_reads)
    }

    /// Takes what a shared reader built into `kept`; every `&mut` use of `kept` starts with it.
    fn settle(&mut self) {
        match self.lazy.take() {
            Some(built) if self.kept.is_none() => self.kept = Some(built),
            _ => {}
        }
        if let Some(kept) = self.kept.as_mut() {
            if let Some(tree) = self.lazy_tree.take() {
                kept.tree.get_or_insert(tree);
            }
            if let Some(structure) = self.lazy_structure.take() {
                kept.structure.get_or_insert(structure);
            }
            // What the exclusive way does when it finds them missing: lazy rows fill missing kept rows (and the property indexes
            // made for the old go; rows kept but no longer fitting are rebuilt later), the count replaces a stale one.
            if let Some(rows) = self.lazy_rows.take() {
                if kept.rows.is_none() {
                    kept.rows = Some(rows);
                    kept.orders.clear();
                }
            }
            if let Some((ignored, revision)) = self.lazy_ignored.take() {
                if kept.recount || kept.content_revision != revision {
                    kept.ignored = ignored;
                    kept.content_revision = revision;
                    kept.recount = false;
                }
            }
        } else {
            self.lazy_rows.take();
            self.lazy_ignored.take();
            self.lazy_tree.take();
            self.lazy_structure.take();
        }
        let built = self
            .lazy_builds
            .swap(0, std::sync::atomic::Ordering::Relaxed);
        self.stats.builds += built;
    }

    /// Provisional (#491): builds, with the cache held shared, what `prepare_read` builds with it held exclusively, when the
    /// cache holds nothing yet (the first read after an import or a change that dropped it): the same builds on a scratch cache
    /// (so the same structures, by construction), then set into `lazy`. Others who need it wait for this builder only, not for
    /// the session's write lock. `false` when the cache holds something already (it is then incomplete or stale, and the
    /// exclusive way builds what is missing).
    pub(crate) fn build_lazy(&self, snapshot: &Snapshot, content: &Content, query: bool) -> bool {
        let _one = self
            .building
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if self.kept.is_some() || self.lazy.get().is_some() {
            return self.build_missing(snapshot)
                && (!query || self.build_query_parts(snapshot, content));
        }
        let mut scratch = QueryCache {
            cap: self.cap,
            ..QueryCache::default()
        };
        #[cfg(feature = "query")]
        if query {
            let _ = query_cached(
                snapshot,
                Some(content),
                &mut scratch,
                &json!({"op": "query", "query": "RETURN 1"}),
            );
        }
        #[cfg(not(feature = "query"))]
        let _ = (query, content);
        if crate::trace::reads_apply(snapshot) {
            scratch.warm(snapshot);
        }
        let builds = scratch.stats.builds;
        match scratch.kept.take() {
            Some(built) => {
                let _ = self.lazy.set(built);
                self.lazy_builds
                    .fetch_add(builds, std::sync::atomic::Ordering::Relaxed);
                true
            }
            None => false,
        }
    }

    /// Provisional (#491): the count of ignored content and the row maps a `kept` lacks for a `query` (built as the exclusive way
    /// builds them, on a scratch cache that shares the index), set once. Whether the kept parts and these serve the query now.
    #[cfg(feature = "query")]
    fn build_query_parts(&self, snapshot: &Snapshot, content: &Content) -> bool {
        let graph = crate::reads::graph_of(snapshot);
        let Some(kept) = self.kept_ref() else {
            return false;
        };
        let revision = content.revision;
        let ready = |cache: &QueryCache| {
            let Some(kept) = cache.kept_ref() else {
                return false;
            };
            let ignored = (kept.content_revision == revision && !kept.recount)
                || cache
                    .lazy_ignored
                    .get()
                    .is_some_and(|(_, r)| *r == revision);
            let rows = kept.rows.as_ref().is_some_and(|r| r.fits(graph, content))
                || cache
                    .lazy_rows
                    .get()
                    .is_some_and(|r| r.fits(graph, content));
            ignored && rows
        };
        if ready(self) {
            return true;
        }
        let mut scratch = QueryCache {
            cap: self.cap,
            kept: Some(Kept {
                index: kept.index.clone(),
                ignored: kept.ignored,
                recount: kept.recount,
                content_revision: kept.content_revision,
                snapshot_revision: kept.snapshot_revision,
                source: kept.source.clone(),
                rows: kept.rows.clone(),
                orders: kept.orders.clone(),
                tree: None,
                structure: None,
                views: Default::default(),
            }),
            ..QueryCache::default()
        };
        let _ = query_cached(
            snapshot,
            Some(content),
            &mut scratch,
            &json!({"op": "query", "query": "RETURN 1"}),
        );
        if let Some(made) = scratch.kept.as_ref() {
            let _ = self.lazy_ignored.set((made.ignored, made.content_revision));
            if let Some(rows) = made.rows.clone() {
                let _ = self.lazy_rows.set(rows);
            }
        }
        ready(self)
    }

    #[cfg(not(feature = "query"))]
    fn build_query_parts(&self, _: &Snapshot, _: &Content) -> bool {
        false
    }

    /// Provisional (#491): the tree and the view structure a `kept` lacks (a patch drops them and carries the index), built with
    /// the cache held shared and set once (`lazy_tree`, `lazy_structure`). The part of `ensure_reads` after the index. `false`
    /// when the kept index is stale or reads do not use it (the exclusive way, or the whole-graph path, goes on as before).
    fn build_missing(&self, snapshot: &Snapshot) -> bool {
        let graph = crate::reads::graph_of(snapshot);
        let Some(kept) = self.kept_ref() else {
            return false;
        };
        if self.is_stale(graph, snapshot) || kept.index.has_repeated_node_id() {
            return false;
        }
        let tree = match kept.tree.as_ref().or_else(|| self.lazy_tree.get()) {
            Some(tree) => tree,
            None => {
                let _ = self
                    .lazy_tree
                    .set(std::sync::Arc::new(crate::reads::Tree::new(
                        graph,
                        &kept.index,
                    )));
                let Some(tree) = self.lazy_tree.get() else {
                    return false;
                };
                tree
            }
        };
        let options = &snapshot.options;
        let selection = snapshot.full_graph.is_some();
        if !selection && crate::reads::structure_is_source(options, tree) {
            return true;
        }
        let Some(source) = snapshot.source_graph.as_ref() else {
            return false;
        };
        let held = kept
            .structure
            .as_ref()
            .or_else(|| self.lazy_structure.get());
        let given = snapshot
            .structure
            .clone()
            .or_else(|| held.map(|(s, _)| s.clone()));
        let Some(made) =
            crate::structure_of_parts(Some(source), &snapshot.graph, given.as_ref(), options)
                .ok()
                .and_then(|(_, made, _)| made)
        else {
            return false;
        };
        if held.is_some_and(|(k, _)| std::sync::Arc::ptr_eq(k, &made)) {
            return true;
        }
        if held.is_some() {
            // A structure of another make is kept: the exclusive way replaces it.
            return false;
        }
        let tree = crate::reads::Tree::of_view(&made.index);
        let _ = self.lazy_structure.set((made, tree));
        true
    }

    /// Provisional (ADR 0033 step 2): the cache of a view on the same source as this cache's: the index, the tree, the row maps
    /// and the property indexes are the same objects (reference counted, not copied); the view's own structure and kept view
    /// data start empty. Only for a view whose whole graph is the very `Arc` the index describes (a graph that is not shared has
    /// no address a second view could use); otherwise the view's cache is empty and builds its own. Nothing is built here.
    pub(crate) fn share_for(&self, snapshot: &Snapshot) -> QueryCache {
        let mut out = QueryCache::default();
        let Some(k) = self.kept_ref() else {
            return out;
        };
        let shared = match (&k.source, snapshot.whole()) {
            (Some(kept), Some(now)) => kept.ptr_eq(&now) && k.index.fits(&now),
            _ => false,
        };
        if shared {
            out.kept = Some(Kept {
                index: k.index.clone(),
                ignored: k.ignored,
                recount: k.recount,
                content_revision: k.content_revision,
                snapshot_revision: snapshot.revision,
                source: k.source.clone(),
                rows: k.rows.clone(),
                orders: k.orders.clone(),
                tree: k.tree.clone(),
                structure: None,
                views: Default::default(),
            });
        }
        out
    }

    /// Whether both caches hold the very index (not a copy): the views of one source share it (tests).
    #[doc(hidden)]
    pub fn shares_index_with(&self, other: &QueryCache) -> bool {
        match (self.kept_ref(), other.kept_ref()) {
            (Some(a), Some(b)) => std::sync::Arc::ptr_eq(&a.index, &b.index),
            _ => false,
        }
    }

    /// How many row maps and property indexes the cache holds (a view that built one has more than it was given).
    pub(crate) fn parts(&self) -> usize {
        self.kept_ref().map_or(0, |k| {
            usize::from(k.rows.is_some()) + k.orders.len() + usize::from(!k.recount)
        })
    }

    /// Makes the index and the tree describe the snapshot's graph (see `ensure_reads`); nothing is answered.
    pub(crate) fn warm(&mut self, snapshot: &Snapshot) {
        let _ = self.ensure_reads(snapshot);
    }

    /// Provisional (ADR 0033 step 2): takes over what a view's cache built that this (the source's) cache lacks and that both
    /// describe the same index: the row maps, property indexes and the count of ignored content. The next view shares them
    /// instead of building its own. Whatever does not fit the content is checked on use, as for any kept part.
    pub(crate) fn adopt(&mut self, view: &QueryCache, graph: impl GraphRead, content: &Content) {
        self.settle();
        let (Some(mine), Some(theirs)) = (self.kept.as_mut(), view.kept_ref()) else {
            return;
        };
        if !std::sync::Arc::ptr_eq(&mine.index, &theirs.index) {
            return;
        }
        // The view built these for the content it read; the source's content may have changed since (a payload between the
        // view's read and now): only what fits the content as it is now is taken.
        if mine.rows.is_none() {
            mine.rows = theirs.rows.clone().filter(|r| r.fits(graph, content));
        }
        if let (Some(a), Some(b)) = (theirs.rows.as_ref(), mine.rows.as_ref()) {
            if std::sync::Arc::ptr_eq(a, b) && content.loaded.is_none() {
                let side = content.side(true);
                for (key, entry) in &theirs.orders {
                    let current = side
                        .column(key)
                        .is_some_and(|c| entry.layout == side.layout() && entry.stamp == c.stamp());
                    if current {
                        mine.orders
                            .entry(key.clone())
                            .or_insert_with(|| entry.clone());
                    }
                }
            }
        }
        if mine.recount && !theirs.recount && theirs.content_revision == content.revision {
            mine.ignored = theirs.ignored;
            mine.recount = false;
            mine.content_revision = theirs.content_revision;
        }
    }

    /// Provisional (ADR 0041, step a): how many strong holds (`0` or `1`) the kept index has on the snapshot's whole graph.
    pub(crate) fn holds_source(&self, snapshot: &Snapshot) -> usize {
        match (
            self.kept_ref().and_then(|k| k.source.as_ref()),
            snapshot.whole(),
        ) {
            (Some(kept), Some(now)) => usize::from(kept.ptr_eq(&now)),
            _ => 0,
        }
    }

    /// Provisional (ADR 0041, step a): takes over what the readers of a published revision built into the revision's cache
    /// (`view`, made by `share_for` from this cache for the very snapshot): the index when this cache holds none yet, otherwise
    /// what `adopt` takes. Nothing is built here. The next revision is then made from a cache that carries what was read.
    pub(crate) fn absorb_from(
        &mut self,
        view: &QueryCache,
        snapshot: &Snapshot,
        content: &Content,
    ) {
        self.settle();
        if self.kept.is_none() {
            self.kept = view.share_for(snapshot).kept;
        } else if let Some(graph) = snapshot.whole() {
            self.adopt(view, &graph, content);
        }
    }

    /// Forgets the index (the source graph or the content may have changed).
    pub fn clear(&mut self) {
        let stats = self.stats();
        let configured = std::mem::take(&mut self.configured);
        let cap = self.cap;
        *self = QueryCache::default();
        self.cap = cap;
        self.stats = stats;
        self.pending = !configured.is_empty();
        self.configured = configured;
    }

    /// Provisional (#344, item 7): the keys whose index is built ahead of the first query (empty: lazily, as ever).
    pub(crate) fn configured(&self) -> &[String] {
        &self.configured
    }

    /// Sets the configuration; the indexes of keys that are no longer configured are freed (they were made for it; a key that
    /// is queried makes its index again, as ever).
    #[cfg_attr(not(feature = "query"), allow(dead_code))]
    pub(crate) fn set_configured(&mut self, keys: Vec<String>) {
        self.settle();
        if let Some(kept) = self.kept.as_mut() {
            for old in &self.configured {
                if !keys.contains(old) {
                    kept.orders.remove(old);
                }
            }
        }
        self.pending = false;
        self.configured = keys;
    }

    /// The limit in force: `MAX_INDEX_WORK`, or a test's smaller one.
    pub(crate) fn index_cap(&self) -> usize {
        self.cap.unwrap_or(MAX_INDEX_WORK)
    }

    pub(crate) fn set_cap_for_tests(&mut self, cap: usize) {
        self.cap = Some(cap);
    }

    /// Tests (#546): damages the kept property index of an edge key (`edges`) or a node key, so that it no longer equals a fresh
    /// build; whether there was such an index.
    #[cfg(all(test, feature = "query"))]
    pub(crate) fn corrupt_order_for_tests(&mut self, edges: bool, key: &str) -> bool {
        self.settle();
        let name = if edges {
            format!("{EDGE_PREFIX}{key}")
        } else {
            key.to_string()
        };
        let Some(entry) = self
            .kept
            .as_mut()
            .and_then(|kept| kept.orders.get_mut(&name))
        else {
            return false;
        };
        let mut order = (*entry.order).clone();
        if order.order.len() < 2 {
            return false;
        }
        order.order.swap(0, 1);
        entry.order = std::sync::Arc::new(order);
        true
    }

    /// A build that could not run now (a deferred layout is pending) is left to the next query.
    #[cfg_attr(not(feature = "query"), allow(dead_code))]
    pub(crate) fn mark_pending(&mut self) {
        self.pending = true;
    }

    /// Whether the store was dropped since the configuration was set or last built.
    pub(crate) fn configured_pending(&self) -> bool {
        self.pending && !self.configured.is_empty()
    }

    /// The configured keys whose index is kept now (nothing is built).
    #[cfg_attr(not(feature = "query"), allow(dead_code))]
    pub(crate) fn kept_configured(&self, snapshot: &Snapshot, content: &Content) -> Vec<String> {
        self.configured
            .iter()
            .filter(|k| matches!(self.key_order_ref(snapshot, content, k), Some(Some(_))))
            .cloned()
            .collect()
    }

    /// Provisional (#344, item 7): builds the configured property indexes now, in the order configured, the way the first
    /// query that reads them would (`key_order`): same structures, same columns, so the answers do not differ, only when the
    /// work is done. A key the content cannot give an index for (absent, mixed types, content loaded on demand) is skipped:
    /// the query then goes its own way, as without the configuration. Returns the keys whose index is kept afterwards.
    pub(crate) fn build_configured(
        &mut self,
        snapshot: &Snapshot,
        content: &Content,
    ) -> Vec<String> {
        let mut built = Vec::new();
        self.pending = false;
        // The same limit the `index` request keeps: a graph that grew past it since is left to the lazy path.
        let nodes = crate::reads::graph_of(snapshot).node_count();
        if index_work(nodes, self.configured.len()) > self.index_cap() {
            return built;
        }
        for key in self.configured.clone() {
            if self.key_order(snapshot, content, &key).is_some() {
                built.push(key);
            }
        }
        built
    }

    /// Whether the kept index (if any) does not describe `graph` of this snapshot: another object, another revision.
    fn is_stale(&self, graph: impl GraphRead, snapshot: &Snapshot) -> bool {
        self.kept_ref().is_none_or(|k| {
            !k.index.fits(&graph)
                || k.snapshot_revision != snapshot.revision
                || match (&k.source, snapshot.whole()) {
                    (Some(kept), Some(now)) => !kept.ptr_eq(&now),
                    (None, None) => false,
                    _ => true,
                }
        })
    }

    /// Provisional (#605, PR 6): the kept parts of a compact base for this snapshot, built (the index over the columns, one pass) when
    /// the cache holds none for it. `None` for a snapshot without a compact base.
    #[cfg_attr(not(feature = "query"), allow(dead_code))]
    pub(crate) fn compact_kept(&mut self, snapshot: &Snapshot) -> Option<&mut CompactKept> {
        let base = snapshot.compact_read_arc()?;
        let stale = self.compact.as_ref().is_none_or(|k| {
            !std::sync::Arc::ptr_eq(&k.base, base) || k.snapshot_revision != snapshot.revision
        });
        if stale {
            self.stats.builds += 1;
            self.compact = Some(CompactKept {
                base: base.clone(),
                snapshot_revision: snapshot.revision,
                index: std::sync::Arc::new(arqlet_query_model::ModelIndex::new(base.lists())),
                ignored: 0,
                recount: true,
                content_revision: 0,
                tree: None,
                structure: None,
                views: Default::default(),
            });
        }
        self.compact.as_mut()
    }

    /// Provisional (#605, PR 6): `reads` for a compact base: the tree, and the view's structure (a compact session's view is always a
    /// selection of the whole graph), kept beside the index. `None` where `reads` gives none (two nodes with one id, a structure that
    /// cannot be made).
    fn compact_reads<'a>(&'a mut self, snapshot: &'a Snapshot) -> Option<crate::reads::Reads<'a>> {
        let kept = self.compact_kept(snapshot)?;
        if kept.index.has_repeated_node_id() {
            return None;
        }
        let graph = crate::reads::ReadGraph::Compact(kept.base.lists());
        if kept.tree.is_none() {
            kept.tree = Some(std::sync::Arc::new(crate::reads::Tree::new(
                graph,
                &kept.index,
            )));
        }
        let source = snapshot.source_graph.as_ref()?;
        let given = snapshot
            .structure
            .clone()
            .or_else(|| kept.structure.as_ref().map(|(s, _)| s.clone()));
        let (_, made, _) = crate::structure_of_parts(
            Some(source),
            &snapshot.graph,
            given.as_ref(),
            &snapshot.options,
        )
        .ok()?;
        let made = made?;
        if kept
            .structure
            .as_ref()
            .is_none_or(|(k, _)| !std::sync::Arc::ptr_eq(k, &made))
        {
            let tree = crate::reads::Tree::of_view(&made.index);
            kept.structure = Some((made, tree));
        }
        let kept = &*kept;
        let (structure, view_tree) = kept.structure.as_ref()?;
        Some(crate::reads::Reads::new(
            graph,
            &kept.index,
            kept.tree.as_ref()?,
            Some(crate::reads::ViewParts {
                graph: &structure.view,
                index: &structure.index,
                tree: view_tree,
            }),
            &kept.views,
        ))
    }

    /// Provisional (#352): makes sure the index and the tree describe the snapshot's graph (building them when they do not,
    /// the first read of a session), and gives the structures a read answers from. `None` without the cargo feature `query`,
    /// and for a graph in which two nodes have one id: the reads then take their whole-graph path.
    pub(crate) fn reads<'a>(
        &'a mut self,
        snapshot: &'a Snapshot,
    ) -> Option<crate::reads::Reads<'a>> {
        self.reads_counted(snapshot, true)
    }

    fn reads_counted<'a>(
        &'a mut self,
        snapshot: &'a Snapshot,
        count: bool,
    ) -> Option<crate::reads::Reads<'a>> {
        if snapshot.compact_whole.is_some() {
            if count {
                self.count_shared_read();
            }
            return self.compact_reads(snapshot);
        }
        self.ensure_reads(snapshot)?;
        let reads = self.reads_ref(snapshot);
        match reads {
            Readiness::Ready(reads) => {
                if count {
                    self.count_shared_read();
                }
                Some(reads)
            }
            _ => None,
        }
    }

    /// Builds what `reads_ref` gives (the index, the tree, the view's structure) when the cache does not hold it for this
    /// snapshot. `None` for a graph in which two nodes have one id.
    fn ensure_reads(&mut self, snapshot: &Snapshot) -> Option<()> {
        self.settle();
        let graph = crate::reads::graph_of(snapshot);
        if self.is_stale(graph, snapshot) {
            self.stats.builds += 1;
            let index = std::sync::Arc::new(arqlet_query_model::ModelIndex::new(&graph));
            self.kept = Some(Kept {
                index,
                ignored: 0,
                // Counted by the first query that needs it.
                recount: true,
                content_revision: 0,
                snapshot_revision: snapshot.revision,
                source: snapshot.whole(),
                rows: None,
                orders: std::collections::HashMap::new(),
                tree: None,
                structure: None,
                views: Default::default(),
            });
        }
        let kept = self.kept.as_mut()?;
        if kept.index.has_repeated_node_id() {
            return None;
        }
        if kept.tree.is_none() {
            kept.tree = Some(std::sync::Arc::new(crate::reads::Tree::new(
                graph,
                &kept.index,
            )));
        }
        // The view's structure, when it is not the graph the index describes: a view that is a selection of the whole import
        // (#349: the tree above its boxes is the selection's), or a derived one.
        let options = &snapshot.options;
        let selection = snapshot.full_graph.is_some();
        let own = !selection && crate::reads::structure_is_source(options, kept.tree.as_ref()?);
        if !own {
            let source = snapshot.source_graph.as_ref()?;
            let given = snapshot
                .structure
                .clone()
                .or_else(|| kept.structure.as_ref().map(|(s, _)| s.clone()));
            let (_, made, _) =
                crate::structure_of_parts(Some(source), &snapshot.graph, given.as_ref(), options)
                    .ok()?;
            let made = made?;
            if kept
                .structure
                .as_ref()
                .is_none_or(|(k, _)| !std::sync::Arc::ptr_eq(k, &made))
            {
                let tree = crate::reads::Tree::of_view(&made.index);
                kept.structure = Some((made, tree));
            }
        }
        Some(())
    }

    /// Provisional (#353): the structures of a read, from a cache held shared: nothing is built here. `Ready` when the cache holds
    /// them for this snapshot (what `reads` would give), `Whole` when they never will be (a graph in which two nodes have one id,
    /// or a view structure that cannot be made), `Cold` when `reads` would first have to build something.
    pub(crate) fn reads_ref<'a>(&'a self, snapshot: &'a Snapshot) -> Readiness<'a> {
        let graph = crate::reads::graph_of(snapshot);
        if self.is_stale(graph, snapshot) {
            return Readiness::Cold;
        }
        let Some(kept) = self.kept_ref() else {
            return Readiness::Cold;
        };
        if kept.index.has_repeated_node_id() {
            return Readiness::Whole;
        }
        let Some(tree) = kept.tree.as_ref().or_else(|| self.lazy_tree.get()) else {
            return Readiness::Cold;
        };
        let options = &snapshot.options;
        let selection = snapshot.full_graph.is_some();
        let own = !selection && crate::reads::structure_is_source(options, tree);
        let view = if own {
            None
        } else {
            let Some(source) = snapshot.source_graph.as_ref() else {
                return Readiness::Whole;
            };
            let held = kept
                .structure
                .as_ref()
                .or_else(|| self.lazy_structure.get());
            let given = snapshot
                .structure
                .clone()
                .or_else(|| held.map(|(s, _)| s.clone()));
            let made =
                crate::structure_of_parts(Some(source), &snapshot.graph, given.as_ref(), options)
                    .ok()
                    .and_then(|(_, made, _)| made);
            let Some(made) = made else {
                return Readiness::Whole;
            };
            match held {
                Some((k, tree)) if std::sync::Arc::ptr_eq(k, &made) => {
                    Some(crate::reads::ViewParts {
                        graph: &k.view,
                        index: &k.index,
                        tree,
                    })
                }
                _ => return Readiness::Cold,
            }
        };
        Readiness::Ready(crate::reads::Reads::new(
            crate::reads::ReadGraph::Plain(graph),
            &kept.index,
            tree,
            view,
            &kept.views,
        ))
    }

    /// Counts a read answered through a shared cache (see `reads_ref`).
    pub(crate) fn count_shared_read(&self) {
        self.shared_reads
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    /// Provisional (#353): `key_order` for a cache held shared: `None` when the index of `key` would first have to be built (the
    /// caller then takes the exclusive way), `Some(None)` when the session cannot use one, `Some(Some(..))` when it is kept.
    #[allow(clippy::type_complexity)]
    pub(crate) fn key_order_ref(
        &self,
        snapshot: &Snapshot,
        content: &Content,
        key: &str,
    ) -> Option<
        Option<(
            std::sync::Arc<crate::reads::NodeOrder>,
            crate::content::Kind,
        )>,
    > {
        let graph = crate::reads::graph_of(snapshot);
        if self.is_stale(graph, snapshot) {
            return None;
        }
        let kept = self.kept_ref()?;
        if kept.index.has_repeated_node_id() || content.loaded.is_some() {
            return Some(None);
        }
        let maps = kept.rows.as_ref().filter(|r| r.fits(graph, content))?;
        let side = content.side(true);
        let Some(column) = side.column(key) else {
            return Some(None);
        };
        let Some(kind) = column.kind() else {
            return Some(None);
        };
        if maps.nodes.len() != graph.node_count() {
            return Some(None);
        }
        let e = kept.orders.get(key)?;
        (e.layout == side.layout() && e.stamp == column.stamp())
            .then(|| Some((e.order.clone(), kind)))
    }

    /// Provisional (#352): the index of the nodes' values of `key` (made on first use, kept like the query's) and the type of
    /// the column, for a `find` by key; `None` when the session cannot use one (see `ContentSource::order`).
    pub(crate) fn key_order(
        &mut self,
        snapshot: &Snapshot,
        content: &Content,
        key: &str,
    ) -> Option<(
        std::sync::Arc<crate::reads::NodeOrder>,
        crate::content::Kind,
    )> {
        {
            self.reads_counted(snapshot, false)?;
            let graph = crate::reads::graph_of(snapshot);
            let kept = self.kept.as_mut()?;
            if content.loaded.is_some() {
                return None;
            }
            if kept.rows.as_ref().is_none_or(|r| !r.fits(graph, content)) {
                kept.rows = Some(std::sync::Arc::new(RowMaps::new(graph, content)));
                kept.orders.clear();
            }
            let maps = kept.rows.as_ref()?;
            order_of(
                &mut kept.orders,
                content,
                maps,
                key,
                graph.node_count(),
                false,
            )
        }
    }

    /// Builds, carried patches and dropped indexes so far.
    pub fn stats(&self) -> CacheStats {
        let mut stats = self.stats;
        stats.builds += self.lazy_builds.load(std::sync::atomic::Ordering::Relaxed);
        stats.reads_kept += self.shared_reads.load(std::sync::atomic::Ordering::Relaxed);
        stats
    }

    /// Whether an index is kept (tests and the memory report).
    pub fn is_built(&self) -> bool {
        self.kept_ref().is_some()
    }

    /// Approximate heap bytes of the kept index.
    pub fn heap_bytes(&self) -> usize {
        self.heap_bytes_of(true)
    }

    /// `heap_bytes` without the parts that other caches hold too (the index, the tree, the row maps and the property indexes a
    /// view shares with its source, ADR 0033 step 2): what this cache alone keeps alive.
    pub(crate) fn heap_bytes_unshared(&self) -> usize {
        self.heap_bytes_of(false)
    }

    fn heap_bytes_of(&self, shared_too: bool) -> usize {
        use std::sync::Arc;
        let mine = |count: usize| shared_too || count == 1;
        let compact = self.compact.as_ref().map_or(0, |k| {
            k.index.heap_bytes()
                + k.tree.as_ref().map_or(0, |t| t.heap_bytes())
                + k.structure.as_ref().map_or(0, |(s, t)| {
                    crate::memory::graph(&s.view) + crate::memory::index(&s.index) + t.heap_bytes()
                })
                + k.views
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .as_ref()
                    .map_or(0, |d| d.heap_bytes())
        });
        compact
            + self.kept_ref().map_or(0, |k| {
                usize::from(mine(Arc::strong_count(&k.index))) * k.index.heap_bytes()
                + k.rows.as_ref().map_or(0, |r| {
                if mine(Arc::strong_count(r)) {
                    (r.nodes.capacity() + r.edges.capacity()) * 4
                } else {
                    0
                }
            }) + k.tree.as_ref().map_or(0, |t| {
                if mine(Arc::strong_count(t)) {
                    t.heap_bytes()
                } else {
                    0
                }
            })
                // A structure kept for a snapshot that holds none (#352): its view graph (counted whole, an upper bound where
                // it shares nodes with the source), its index and the tree of its nodes.
                + k.structure.as_ref().map_or(0, |(s, t)| {
                    crate::memory::graph(&s.view) + crate::memory::index(&s.index) + t.heap_bytes()
                })
                + k.orders
                    .values()
                    .filter(|o| mine(Arc::strong_count(&o.order)))
                    .map(|o| o.order.heap_bytes())
                    .sum::<usize>()
                // The kept `ViewData` (a shared read makes it too; see `SharedSessionStore::with_session_shared`).
                + k.views
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .as_ref()
                    .map_or(0, |d| d.heap_bytes())
            })
    }

    /// Provisional (tests and debugging, #344): whether what the cache kept of the row maps and the property indexes is what a
    /// build from the session's graph and content gives now. `Err` names the first difference.
    #[doc(hidden)]
    pub fn verify(&self, snapshot: &Snapshot, content: &Content) -> Result<(), String> {
        {
            let Some(kept) = self.kept_ref() else {
                return Ok(());
            };
            let graph = &snapshot.whole_ref();
            // The index (carried over every write) is a fresh build's, read in the chunks and in the flat form alike (#521, d2).
            if kept.index.fits(graph) {
                kept.index
                    .equivalent(&arqlet_query_model::ModelIndex::new(graph), graph)
                    .map_err(|e| format!("the carried index differs from a fresh one: {e}"))?;
                let flat = snapshot.whole_graph();
                kept.index
                    .equivalent(&arqlet_query_model::ModelIndex::new(flat), flat)
                    .map_err(|e| format!("the carried index differs from the flat form's: {e}"))?;
            }
            let Some(rows) = kept.rows.as_ref().filter(|r| r.fits(graph, content)) else {
                return Ok(());
            };
            let fresh = RowMaps::new(graph, content);
            if rows.nodes != fresh.nodes || rows.edges != fresh.edges {
                return Err("the row maps differ from a fresh build".into());
            }
            for (name, entry) in &kept.orders {
                // The index of an edge key lives under `EDGE_PREFIX` (#539) and is built over the edges' rows.
                let (edges, key) = match name.strip_prefix(EDGE_PREFIX) {
                    Some(key) => (true, key),
                    None => (false, name.as_str()),
                };
                let side = content.side(!edges);
                let Some(column) = side.column(key) else {
                    continue;
                };
                if entry.layout != side.layout() || entry.stamp != column.stamp() {
                    continue;
                }
                let Some(kind) = column.kind() else {
                    return Err(format!("the index of {key} is kept for an untyped column"));
                };
                let rows = if edges { &fresh.edges } else { &fresh.nodes };
                if *entry.order != build_order(column, kind, rows) {
                    let what = if edges { "the edge index" } else { "the index" };
                    return Err(format!("{what} of {key} differs from a fresh build"));
                }
            }
            Ok(())
        }
    }

    /// Before a patch: remembers the graph and revision the kept index describes, when they are the snapshot's own.
    pub fn hold(
        &mut self,
        snapshot: Option<&Snapshot>,
        patch: Option<&arqlet_model::GraphPatch>,
    ) -> Held {
        let appends = patch.is_some_and(|p| {
            p.remove_nodes.is_empty() && p.remove_edges.is_empty() && p.change_edges.is_empty()
        });
        self.settle();
        let Some((kept, snapshot)) = self.kept.as_mut().zip(snapshot) else {
            return Held::default();
        };
        let current_ok = match (kept.source.as_ref(), snapshot.whole()) {
            (Some(source), Some(current)) => {
                source.ptr_eq(&current)
                    && kept.snapshot_revision == snapshot.revision
                    && kept.index.fits(source)
            }
            _ => false,
        };
        if !current_ok {
            return Held::default();
        }
        if appends {
            let Some(source) = kept.source.take() else {
                return Held::default();
            };
            return Held {
                old: Some(Old::Appended {
                    revision: snapshot.revision,
                    address: source.address(),
                    nodes: source.node_count(),
                    edges: source.edge_count(),
                }),
            };
        }
        Held {
            old: kept
                .source
                .as_ref()
                .map(|source| Old::Whole(source.clone())),
        }
    }

    /// After a patch that was refused: the snapshot is as it was, and the cache takes its graph back.
    pub fn restore(&mut self, held: Held, snapshot: Option<&Snapshot>) {
        let Some(Old::Appended {
            revision, address, ..
        }) = held.old
        else {
            return;
        };
        let back = snapshot
            .filter(|s| s.revision == revision)
            .and_then(|s| s.whole())
            .filter(|a| a.address() == address);
        self.settle();
        match (self.kept.as_mut(), back) {
            (Some(kept), Some(whole)) => kept.source = Some(whole),
            _ => self.clear(),
        }
    }

    /// After a patch that was applied: carries the kept index over it, or drops it when that cannot be done exactly.
    pub fn carry(
        &mut self,
        held: Held,
        snapshot: Option<&Snapshot>,
        patch: &arqlet_model::GraphPatch,
        content: &Content,
    ) -> Carried {
        {
            self.settle();
            let outcome = self.carry_over(held, snapshot, patch, content);
            match outcome {
                Carried::Overlay | Carried::Compacted => self.stats.carried += 1,
                Carried::Dropped => self.stats.dropped += 1,
                Carried::Nothing => {}
            }
            if matches!(outcome, Carried::Dropped)
                || (outcome == Carried::Nothing && self.kept.is_some())
            {
                self.clear();
            }
            outcome
        }
    }

    fn carry_over(
        &mut self,
        held: Held,
        snapshot: Option<&Snapshot>,
        patch: &arqlet_model::GraphPatch,
        content: &Content,
    ) -> Carried {
        use arqlet_query_model::Applied;
        let (Some(old), Some(snapshot), Some(kept)) = (held.old, snapshot, self.kept.as_mut())
        else {
            return Carried::Nothing;
        };
        let Some(new) = snapshot.whole() else {
            return Carried::Dropped;
        };
        let new = &new;
        let (old_nodes, old_edges, old_graph, unchanged) = match &old {
            Old::Whole(graph) => (
                graph.node_count(),
                graph.edge_count(),
                Some(graph),
                graph.ptr_eq(new),
            ),
            Old::Appended {
                revision,
                address,
                nodes,
                edges,
            } => (
                *nodes,
                *edges,
                None,
                // The same graph at the same revision: a patch that did nothing. (A later revision with the address and the
                // sizes of the old graph is followed by the sizes, not taken for the same graph.)
                snapshot.revision == *revision
                    && new.address() == *address
                    && new.node_count() == *nodes
                    && new.edge_count() == *edges,
            ),
        };
        if unchanged {
            // Nothing of the graph changed (a patch that moves no geometry and no structure): only the revision moved.
            kept.source = Some(new.clone());
            kept.snapshot_revision = snapshot.revision;
            *kept
                .views
                .get_mut()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
            return Carried::Overlay;
        }
        let applied = match old_graph {
            Some(old) => std::sync::Arc::make_mut(&mut kept.index).apply_patch(old, new, patch),
            None => std::sync::Arc::make_mut(&mut kept.index).apply_appended(new, patch),
        };
        let outcome = match applied {
            Ok(Applied::Overlay) => Carried::Overlay,
            Ok(Applied::Compacted) => Carried::Compacted,
            Err(_) => return Carried::Dropped,
        };
        // Positions moved: the row maps and the property indexes follow them (#344), or are made again when a query needs
        // them.
        kept.tree = None;
        kept.structure = None;
        *kept
            .views
            .get_mut()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
        let (rows, indexes) =
            kept.carry_columns((old_nodes, old_edges, old_graph), new, patch, content);
        self.stats.row_maps_carried += usize::from(rows);
        self.stats.indexes_carried += indexes;
        // The content entries that name an id: what the patch adds stops being ignored (a patch that removes ids recounts).
        if !patch.remove_nodes.is_empty() || !patch.remove_edges.is_empty() {
            kept.recount = true;
        } else if !kept.recount {
            let mut known = 0usize;
            for node in &patch.nodes {
                known += usize::from(content.has_node(&node.id));
            }
            for edge in patch.edges.iter().filter(|e| e.target.is_some()) {
                if content.has_edge(&edge.id) && kept.index.has_edge(new, &edge.id) {
                    known += 1;
                }
            }
            match kept.ignored.checked_sub(known) {
                Some(rest) => kept.ignored = rest,
                None => kept.recount = true,
            }
        }
        kept.source = Some(new.clone());
        kept.snapshot_revision = snapshot.revision;
        outcome
    }
}

/// Provisional (#600, ADR 0046 "Decided for step 5"): the answer to a `query` request over a graph file read in place
/// (`GraphView`): no graph is built from the file. The file has no content, so a property other than the model's own keys is
/// null; `view` (which maps the answer onto a view) and `content` need a snapshot and are refused.
#[cfg(feature = "query")]
pub fn query_view(view: &arqlet_model::binary::GraphView<'_>, v: &Value) -> Result<Value, String> {
    for key in ["view", "content", "loaded"] {
        if v.get(key)
            .is_some_and(|x| !x.is_null() && *x != json!(false))
        {
            return Err(format!(
                "query over a graph file does not take `{key}`: it reads the file's nodes and edges only (use a snapshot for that)"
            ));
        }
    }
    let payload = arqlet_query_model::Payload::default();
    let outcome = arqlet_query_json::run_stoppable(view, &payload, v, Some(crate::guard::stopped))?;
    Ok(outcome.answer)
}

#[cfg(not(feature = "query"))]
pub fn query_view(_: &arqlet_model::binary::GraphView<'_>, _: &Value) -> Result<Value, String> {
    Err("query is not built into this engine (cargo feature `query` of arqlet-runtime)".into())
}

#[cfg(not(feature = "query"))]
pub fn query_on(_: &Snapshot, _: Option<&Content>, _: &Value) -> Result<Value, String> {
    Err("query is not built into this engine (cargo feature `query` of arqlet-runtime)".into())
}

#[cfg(not(feature = "query"))]
pub fn query_cached(
    _: &Snapshot,
    _: Option<&Content>,
    _: &mut QueryCache,
    _: &Value,
) -> Result<Value, String> {
    Err("query is not built into this engine (cargo feature `query` of arqlet-runtime)".into())
}

/// The answer to a `query` request on a snapshot the caller holds, with its content; the store is built for this request.
#[cfg(feature = "query")]
pub fn query_on(
    snapshot: &Snapshot,
    content: Option<&Content>,
    v: &Value,
) -> Result<Value, String> {
    answer_on(snapshot, content, None, None, v, false, None, None)
}

/// Provisional (ADR 0039, step 1): the change a write query describes on a snapshot the caller holds, with its content; nothing
/// is applied. The answer is `arqlet_query_json::write`'s, with the payload's `unset` for the content of every removed element.
#[cfg(feature = "query")]
pub fn write_on(
    snapshot: &Snapshot,
    content: Option<&Content>,
    v: &Value,
) -> Result<Value, String> {
    answer_on(snapshot, content, None, None, v, true, None, None)
}

/// [`write_on`] for a session: the store's index is the one the session keeps (#318).
#[cfg(feature = "query")]
///
/// `ids` (ADR 0041 step e): the id tables of the session's whole graph, with which the change is judged against the model without a
/// copy and a validation of that graph, when it is of the shape `patch::bounded::plan` reads.
pub fn write_cached(
    snapshot: &Snapshot,
    content: Option<&Content>,
    cache: &mut QueryCache,
    v: &Value,
    ids: Option<&crate::content::GraphIds>,
) -> Result<Value, String> {
    answer_on(snapshot, content, Some(cache), None, v, true, ids, None)
}

/// Provisional (#988): the operation `cypherGraph`, Cypher `CREATE` patterns as a graph literal (see `arqlet_query_json::cypher_graph`).
pub fn cypher_graph_response(v: &Value) -> Value {
    #[cfg(feature = "query")]
    return arqlet_query_json::cypher_graph(v);
    #[cfg(not(feature = "query"))]
    {
        let _ = v;
        json!({"ok": false, "error": "cypherGraph is not built into this engine (cargo feature `query` of arqlet-runtime)"})
    }
}

/// Provisional (ADR 0039, step 1): a stateless request that carries its snapshot (and content): the change, never applied.
pub fn write_response(v: &Value) -> Value {
    let result = serde_json::from_value::<Snapshot>(v["snapshot"].clone())
        .map_err(|e| e.to_string())
        .and_then(|snapshot| {
            let content = match v.get("content") {
                None | Some(Value::Null) => None,
                Some(c) => Some(content_of(c)?),
            };
            if v.get("apply")
                .is_some_and(|a| !a.is_null() && a.as_bool() != Some(false))
            {
                return Err("queryWrite without a session cannot apply: it answers the change; apply it with `change` on a session".into());
            }
            write_on(&snapshot, content.as_ref(), v)
        });
    result.unwrap_or_else(|error| json!({"ok": false, "error": error}))
}

#[cfg(not(feature = "query"))]
pub fn write_on(_: &Snapshot, _: Option<&Content>, _: &Value) -> Result<Value, String> {
    Err("queryWrite is not built into this engine (cargo feature `query` of arqlet-runtime)".into())
}

#[cfg(not(feature = "query"))]
pub fn write_cached(
    _: &Snapshot,
    _: Option<&Content>,
    _: &mut QueryCache,
    _: &Value,
    _: Option<&crate::content::GraphIds>,
) -> Result<Value, String> {
    Err("queryWrite is not built into this engine (cargo feature `query` of arqlet-runtime)".into())
}

/// Provisional (ADR 0044, stage 8a): whether the request asks a scope session to demand the structure it is missing
/// (`demand: {structure: true}`). Without it a query on a scope session reads the members only, as before.
pub fn wants_structure(v: &Value) -> bool {
    v["demand"]["structure"] == true
}

#[cfg(not(feature = "query"))]
pub fn query_scoped(
    _: &Snapshot,
    _: Option<&Content>,
    _: Option<&mut QueryCache>,
    _: &arqlet_model::PartialScope,
    _: &Value,
) -> Result<Value, String> {
    Err("query is not built into this engine (cargo feature `query` of arqlet-runtime)".into())
}

/// Provisional (ADR 0044, stage 8a): a query on a scope session (`partial`: its record, `snapshot`: its members) that demands the
/// adjacency of the stubs it reads. The answer is the demand `{ok: false, error: "demand", demand: {blocks, round}, ...}` while the
/// run reads an open end, or the rows with a `completeness` record when it reads none; the blocks the host loaded come with the
/// request and make a graph for this request only (nothing of the session changes). See `scope::overlay`.
#[cfg(feature = "query")]
pub fn query_scoped(
    snapshot: &Snapshot,
    content: Option<&Content>,
    cache: Option<&mut QueryCache>,
    partial: &arqlet_model::PartialScope,
    v: &Value,
) -> Result<Value, String> {
    answer_on(
        snapshot,
        content,
        cache,
        None,
        v,
        false,
        None,
        Some(partial),
    )
}

/// `query_on` for a session: the store's index is kept in `cache` and reused while the session does not clear it (#318).
#[cfg(feature = "query")]
pub fn query_cached(
    snapshot: &Snapshot,
    content: Option<&Content>,
    cache: &mut QueryCache,
    v: &Value,
) -> Result<Value, String> {
    answer_on(snapshot, content, Some(cache), None, v, false, None, None)
}

/// Provisional (#353): `query_cached` on a cache several reads share; `None` when the cache would first have to change (the index,
/// the count of ignored content, the row maps, or a property index the query uses): the caller then takes the exclusive way. The
/// answer is the one `query_cached` gives.
#[cfg(feature = "query")]
pub fn query_shared(
    snapshot: &Snapshot,
    content: Option<&Content>,
    cache: &QueryCache,
    v: &Value,
) -> Option<Result<Value, String>> {
    match answer_on(snapshot, content, None, Some(cache), v, false, None, None) {
        Err(e) if e == NEEDS_EXCLUSIVE => None,
        other => Some(other),
    }
}

#[cfg(not(feature = "query"))]
pub fn query_shared(
    _: &Snapshot,
    _: Option<&Content>,
    _: &QueryCache,
    _: &Value,
) -> Option<Result<Value, String>> {
    None
}

/// What a query run on a shared cache answers (not to anyone) when it finds the cache would have to change.
#[cfg(feature = "query")]
const NEEDS_EXCLUSIVE: &str = "\u{0}needs the exclusive cache";

#[cfg(feature = "query")]
fn answer_on(
    snapshot: &Snapshot,
    content: Option<&Content>,
    cache: Option<&mut QueryCache>,
    shared: Option<&QueryCache>,
    v: &Value,
    write: bool,
    ids: Option<&crate::content::GraphIds>,
    scope: Option<&arqlet_model::PartialScope>,
) -> Result<Value, String> {
    use crate::content::{Cell as Stored, Kind};

    use arqlet_query::{PropertyRange, Value as Cell};
    use arqlet_query_model::{value_of, NodeOrder, PayloadSource};
    use std::cell::{Cell as Counter, RefCell};
    use std::cmp::Ordering;
    use std::collections::{BTreeMap, HashMap, HashSet};

    /// The session's content as a payload, read by the position of the node or edge in the graph (the content row is found
    /// through `rows`, or by id when there is none). A value the query layer has no type for (an integer beyond `i64`) reads as
    /// null and is counted, so the answer says that something was left out instead of changing it silently.
    struct ContentSource<'a> {
        content: Option<&'a Content>,
        skipped: &'a Counter<usize>,
        rows: Option<&'a RowMaps>,
        /// The property indexes of the session's cache, taken for the run and given back after it.
        orders: RefCell<HashMap<String, OrderEntry>>,
        /// Provisional (ADR 0049 section 3): the nodes and edges the run read a property of, when the session has a payload budget
        /// (`None`: not recorded).
        reads: Option<RefCell<(HashSet<String>, HashSet<String>)>>,
    }
    impl ContentSource<'_> {
        /// The row of the node or edge at `position` (named `id`), if it has one.
        fn row(&self, nodes: bool, position: Option<usize>, id: &str) -> Option<usize> {
            let side = self.content?.side(nodes);
            match (self.rows, position) {
                (Some(maps), Some(p)) => {
                    let list = if nodes { &maps.nodes } else { &maps.edges };
                    list.get(p)
                        .copied()
                        .filter(|&r| r != NONE)
                        .map(|r| r as usize)
                }
                _ => side.row_of(id),
            }
        }
        fn read(&self, nodes: bool, row: Option<usize>, key: &str) -> Cell {
            let (Some(row), Some(content)) = (row, self.content) else {
                return Cell::Null;
            };
            match content.side(nodes).column(key).and_then(|c| c.cell(row)) {
                None => Cell::Null,
                Some(Stored::Bool(b)) => Cell::Bool(b),
                Some(Stored::Int(i)) => Cell::Int(i),
                Some(Stored::Float(f)) => Cell::Float(f),
                Some(Stored::Str(s)) => Cell::String(s.to_string()),
                Some(Stored::Json(json)) => value_of(json).unwrap_or_else(|_| {
                    self.skipped.set(self.skipped.get() + 1);
                    Cell::Null
                }),
            }
        }
        /// How the value of the typed column `key` at a position compares with `value`, when `value` is of the very type of the
        /// column (the other comparisons, an integer with a float say, are the scan's); a float that is NaN is never asked.
        fn comparator(
            &self,
            of_nodes: bool,
            key: &str,
            kind: Kind,
            value: &Cell,
        ) -> Option<Box<dyn Fn(u32) -> Ordering + '_>> {
            let column = self.content?.side(of_nodes).column(key)?;
            let maps = self.rows?;
            let rows = if of_nodes { &maps.nodes } else { &maps.edges };
            let at = move |p: u32| column.cell(rows[p as usize] as usize);
            Some(match (kind, value) {
                (Kind::Int, Cell::Int(w)) => {
                    let w = *w;
                    Box::new(move |p| match at(p) {
                        Some(Stored::Int(i)) => i.cmp(&w),
                        _ => Ordering::Equal,
                    })
                }
                (Kind::Float, Cell::Float(w)) if !w.is_nan() => {
                    let w = *w;
                    Box::new(move |p| match at(p) {
                        Some(Stored::Float(f)) => f.partial_cmp(&w).unwrap_or(Ordering::Equal),
                        _ => Ordering::Equal,
                    })
                }
                (Kind::Str, Cell::String(w)) => {
                    let w = w.clone();
                    Box::new(move |p| match at(p) {
                        Some(Stored::Str(s)) => s.cmp(w.as_str()),
                        _ => Ordering::Equal,
                    })
                }
                (Kind::Bool, Cell::Bool(w)) => {
                    let w = *w;
                    Box::new(move |p| match at(p) {
                        Some(Stored::Bool(b)) => b.cmp(&w),
                        _ => Ordering::Equal,
                    })
                }
                _ => return None,
            })
        }
        /// The index of `key` over the nodes (made on first use, kept while the column and the row assignment stay), when the
        /// session can use one: the content is complete, the column is of one type, and the row maps exist.
        fn order(&self, key: &str, nodes: usize) -> Option<(std::sync::Arc<NodeOrder>, Kind)> {
            self.order_for(true, key, nodes)
        }
        /// [`ContentSource::order`] over the nodes or, with `of_nodes` false, over the edges (#539).
        fn order_for(
            &self,
            of_nodes: bool,
            key: &str,
            count: usize,
        ) -> Option<(std::sync::Arc<NodeOrder>, Kind)> {
            order_of(
                &mut self.orders.borrow_mut(),
                self.content?,
                self.rows?,
                key,
                count,
                !of_nodes,
            )
        }

        fn equal_in(
            &self,
            of_nodes: bool,
            key: &str,
            value: &Cell,
            nodes: usize,
        ) -> Option<(Vec<u32>, bool)> {
            let (order, kind) = self.order_for(of_nodes, key, nodes)?;
            let compare = self.comparator(of_nodes, key, kind, value)?;
            let lo = order
                .order
                .partition_point(|&p| compare(p) == Ordering::Less);
            let hi = order
                .order
                .partition_point(|&p| compare(p) != Ordering::Greater);
            Some((
                ascending(&order.order[lo..hi], nodes),
                order.order.len() == nodes,
            ))
        }
        fn range_in(
            &self,
            of_nodes: bool,
            key: &str,
            range: &PropertyRange,
            nodes: usize,
        ) -> Option<(Vec<u32>, bool)> {
            let (order, kind) = self.order_for(of_nodes, key, nodes)?;
            let list = &order.order;
            let (lo, hi) = match range {
                PropertyRange::Lt(w) | PropertyRange::Ge(w) => {
                    let below = self.comparator(of_nodes, key, kind, w)?;
                    let at = list.partition_point(|&p| below(p) == Ordering::Less);
                    if matches!(range, PropertyRange::Lt(_)) {
                        (0, at)
                    } else {
                        (at, list.len())
                    }
                }
                PropertyRange::Le(w) | PropertyRange::Gt(w) => {
                    let upto = self.comparator(of_nodes, key, kind, w)?;
                    let at = list.partition_point(|&p| upto(p) != Ordering::Greater);
                    if matches!(range, PropertyRange::Le(_)) {
                        (0, at)
                    } else {
                        (at, list.len())
                    }
                }
                PropertyRange::StartsWith(prefix) => {
                    if kind != Kind::Str {
                        return None;
                    }
                    let column = self.content?.side(of_nodes).column(key)?;
                    let maps = self.rows?;
                    let rows = if of_nodes { &maps.nodes } else { &maps.edges };
                    let text = |p: u32| match column.cell(rows[p as usize] as usize) {
                        Some(Stored::Str(s)) => s,
                        _ => "",
                    };
                    // Strings that start with the prefix are consecutive in byte order, from the first that is not below it.
                    let lo = list.partition_point(|&p| text(p) < prefix.as_str());
                    let n = list[lo..].partition_point(|&p| text(p).starts_with(prefix.as_str()));
                    (lo, lo + n)
                }
            };
            Some((ascending(&list[lo..hi], nodes), list.len() == nodes))
        }
        fn seek_possible_in(
            &self,
            of_nodes: bool,
            key: &str,
            probe: arqlet_query::SeekProbe<'_>,
            nodes: usize,
        ) -> bool {
            // The conditions of `order_of` and `comparator`, without building the index or reading a position (#411).
            let (Some(content), Some(maps)) = (self.content, self.rows) else {
                return false;
            };
            let held = if of_nodes {
                maps.nodes.len()
            } else {
                maps.edges.len()
            };
            if content.loaded.is_some() || held != nodes {
                return false;
            }
            let Some(kind) = content.side(of_nodes).column(key).and_then(|c| c.kind()) else {
                return false;
            };
            use crate::content::Kind;
            match probe {
                arqlet_query::SeekProbe::Order(_) => true,
                arqlet_query::SeekProbe::Property(_, v) => {
                    matches!(
                        (kind, v),
                        (Kind::Int, Cell::Int(_))
                            | (Kind::Str, Cell::String(_))
                            | (Kind::Bool, Cell::Bool(_))
                    ) || matches!((kind, v), (Kind::Float, Cell::Float(w)) if !w.is_nan())
                }
                arqlet_query::SeekProbe::Range(_, arqlet_query::PropertyRange::StartsWith(_)) => {
                    kind == Kind::Str
                }
                arqlet_query::SeekProbe::Range(_, r) => {
                    use arqlet_query::PropertyRange as R;
                    let (R::Lt(w) | R::Le(w) | R::Gt(w) | R::Ge(w)) = r else {
                        return false;
                    };
                    matches!(
                        (kind, w),
                        (Kind::Int, Cell::Int(_))
                            | (Kind::Str, Cell::String(_))
                            | (Kind::Bool, Cell::Bool(_))
                    ) || matches!((kind, w), (Kind::Float, Cell::Float(x)) if !x.is_nan())
                }
                _ => false,
            }
        }
    }
    /// The positions of a slice of an index, ascending: sorted, or read off a bitmap when the slice is a good part of the nodes.
    fn ascending(positions: &[u32], nodes: usize) -> Vec<u32> {
        if positions.len().saturating_mul(32) < nodes {
            let mut out = positions.to_vec();
            out.sort_unstable();
            return out;
        }
        let mut bits = vec![0u64; nodes.div_ceil(64)];
        for &p in positions {
            bits[p as usize / 64] |= 1 << (p % 64);
        }
        let mut out = Vec::with_capacity(positions.len());
        for (w, &word) in bits.iter().enumerate() {
            let mut word = word;
            while word != 0 {
                out.push((w * 64) as u32 + word.trailing_zeros());
                word &= word - 1;
            }
        }
        out
    }
    impl PayloadSource for ContentSource<'_> {
        fn on_demand(&self) -> bool {
            self.content.is_some_and(|c| c.loaded.is_some())
        }
        fn column_loaded(
            &self,
            nodes: bool,
            key: &str,
            kinds: Option<&std::collections::BTreeSet<String>>,
        ) -> bool {
            self.content
                .and_then(|c| c.loaded.as_ref())
                .is_some_and(|l| l.column_covers(nodes, key, kinds))
        }
        fn node_known(&self, id: &str, kind: &str, key: &str) -> bool {
            if let Some(reads) = &self.reads {
                let mut reads = reads.borrow_mut();
                if !reads.0.contains(id) {
                    reads.0.insert(id.to_string());
                }
            }
            self.content.is_none_or(|c| c.known(true, id, kind, key))
        }
        fn edge_known(&self, id: &str, kind: &str, key: &str) -> bool {
            if let Some(reads) = &self.reads {
                let mut reads = reads.borrow_mut();
                if !reads.1.contains(id) {
                    reads.1.insert(id.to_string());
                }
            }
            self.content.is_none_or(|c| c.known(false, id, kind, key))
        }
        fn node_property(&self, id: &str, key: &str) -> Cell {
            self.read(true, self.row(true, None, id), key)
        }
        fn edge_property(&self, id: &str, key: &str) -> Cell {
            self.read(false, self.row(false, None, id), key)
        }
        fn node_property_at(&self, position: usize, id: &str, key: &str) -> Cell {
            self.read(true, self.row(true, Some(position), id), key)
        }
        fn edge_property_at(&self, position: usize, id: &str, key: &str) -> Cell {
            self.read(false, self.row(false, Some(position), id), key)
        }
        fn node_equal(&self, key: &str, value: &Cell, nodes: usize) -> Option<(Vec<u32>, bool)> {
            self.equal_in(true, key, value, nodes)
        }
        fn node_range(
            &self,
            key: &str,
            range: &PropertyRange,
            nodes: usize,
        ) -> Option<(Vec<u32>, bool)> {
            self.range_in(true, key, range, nodes)
        }
        fn node_seek_possible(
            &self,
            key: &str,
            probe: arqlet_query::SeekProbe<'_>,
            nodes: usize,
        ) -> bool {
            self.seek_possible_in(true, key, probe, nodes)
        }
        fn edge_equal(&self, key: &str, value: &Cell, edges: usize) -> Option<(Vec<u32>, bool)> {
            self.equal_in(false, key, value, edges)
        }
        fn edge_range(
            &self,
            key: &str,
            range: &PropertyRange,
            edges: usize,
        ) -> Option<(Vec<u32>, bool)> {
            self.range_in(false, key, range, edges)
        }
        fn edge_order(&self, key: &str, edges: usize) -> Option<std::sync::Arc<NodeOrder>> {
            self.order_for(false, key, edges).map(|(order, _)| order)
        }
        fn edge_seek_possible(
            &self,
            key: &str,
            probe: arqlet_query::SeekProbe<'_>,
            edges: usize,
        ) -> bool {
            // `Order` of an edge key is `edge_order`'s; the two seeks are the node ones' conditions over the edge column.
            let probe = match probe {
                arqlet_query::SeekProbe::EdgeProperty(k, v) => {
                    arqlet_query::SeekProbe::Property(k, v)
                }
                arqlet_query::SeekProbe::EdgeRange(k, r) => arqlet_query::SeekProbe::Range(k, r),
                other => other,
            };
            self.seek_possible_in(false, key, probe, edges)
        }
        fn node_order(&self, key: &str, nodes: usize) -> Option<std::sync::Arc<NodeOrder>> {
            self.order(key, nodes).map(|(order, _)| order)
        }
        fn key_reads_cleanly(&self, key: &str) -> bool {
            match self.content {
                None => true,
                Some(c) => c
                    .side(true)
                    .column(key)
                    .is_none_or(|column| column.kind().is_some()),
            }
        }
        fn unknown(
            &self,
            known_node: &dyn Fn(&str) -> bool,
            known_edge: &dyn Fn(&str) -> bool,
        ) -> usize {
            self.content.map_or(0, |c| {
                c.side(true).ids().filter(|id| !known_node(id)).count()
                    + c.side(false).ids().filter(|id| !known_edge(id)).count()
            })
        }
    }

    let skipped = Counter::new(0);
    let plain = ContentSource {
        content,
        skipped: &skipped,
        rows: None,
        orders: RefCell::new(HashMap::new()),
        reads: (scope.is_some() && content.is_some_and(|c| c.payload_budget().is_some()))
            .then(Default::default),
    };
    if let Some(partial) = scope {
        let answer = scoped_answer(snapshot, partial, &plain, &skipped, v);
        // A session with a payload budget stamps what the answer read (the scoped way has no cache to leave them in: the caller
        // takes them from the answer's `payloadReads`).
        if let (Some(reads), Some(cache)) = (plain.reads, cache) {
            let (nodes, edges) = reads.into_inner();
            let sorted = |set: HashSet<String>| {
                let mut list: Vec<String> = set.into_iter().collect();
                list.sort_unstable();
                list
            };
            cache.payload_reads = (sorted(nodes), sorted(edges));
        }
        return answer;
    }
    // Provisional (#605, PR 6): a session that holds its whole graph as the compact base reads it in place, by position: the store is
    // built for this request over the columns and dropped with it (no kept index, no flat copy, nothing thawed). The shared and kept
    // ways need the flat or chunked form and are not taken (the session's shared read declines a compact session).
    let outcome = if let Some(compact) = snapshot.compact_read() {
        let graph = compact.lists();
        match cache {
            None => {
                if write {
                    written(arqlet_query_json::write_stoppable(
                        graph,
                        &plain,
                        v,
                        Some(crate::guard::stopped),
                    ))?
                } else {
                    arqlet_query_json::run_stoppable(graph, &plain, v, Some(crate::guard::stopped))?
                }
            }
            // A session keeps the index over the columns, as a flat one keeps its own (no row maps or property indexes: a property
            // is read by id, as it is where a cache has none yet).
            Some(cache) => {
                let revision = content.map_or(0, |c| c.revision);
                let kept = cache
                    .compact_kept(snapshot)
                    .expect("the snapshot holds a compact base");
                if kept.recount || kept.content_revision != revision {
                    kept.ignored = kept.index.ignored_payload(graph, &plain);
                    kept.content_revision = revision;
                    kept.recount = false;
                }
                let source = ContentSource {
                    content,
                    skipped: &skipped,
                    rows: None,
                    orders: RefCell::new(HashMap::new()),
                    reads: content
                        .is_some_and(|c| c.payload_budget().is_some())
                        .then(Default::default),
                };
                let result = if write {
                    written(arqlet_query_json::write_indexed_stoppable(
                        graph,
                        &kept.index,
                        kept.ignored,
                        &source,
                        v,
                        Some(crate::guard::stopped),
                    ))
                } else {
                    arqlet_query_json::run_indexed_stoppable(
                        graph,
                        &kept.index,
                        kept.ignored,
                        &source,
                        v,
                        Some(crate::guard::stopped),
                    )
                };
                if let Some(reads) = source.reads {
                    let (nodes, edges) = reads.into_inner();
                    let sorted = |set: HashSet<String>| {
                        let mut list: Vec<String> = set.into_iter().collect();
                        list.sort_unstable();
                        list
                    };
                    cache.payload_reads = (sorted(nodes), sorted(edges));
                }
                result?
            }
        }
    } else {
        // The source graph as the export has it, the same one `payload` counts against.
        let graph = &snapshot.whole_ref();
        match cache {
            None => match shared {
                None => {
                    if write {
                        written(arqlet_query_json::write_stoppable(
                            graph,
                            &plain,
                            v,
                            Some(crate::guard::stopped),
                        ))?
                    } else {
                        arqlet_query_json::run_stoppable(
                            graph,
                            &plain,
                            v,
                            Some(crate::guard::stopped),
                        )?
                    }
                }
                Some(cache) => {
                    let revision = content.map_or(0, |c| c.revision);
                    let exclusive = || Err::<(), String>(NEEDS_EXCLUSIVE.into());
                    // The reads of a session with a payload budget are recorded, in the order of the requests (ADR 0049 section 3).
                    if cache.is_stale(graph, snapshot)
                        || content.is_some_and(|c| c.payload_budget().is_some())
                    {
                        exclusive()?;
                    }
                    let kept = cache.kept_ref().ok_or(NEEDS_EXCLUSIVE)?;
                    // What a shared reader built for the kept index (#491) serves where the kept one does not.
                    let ignored = if kept.content_revision == revision && !kept.recount {
                        kept.ignored
                    } else {
                        match cache.lazy_ignored.get() {
                            Some((ignored, r)) if *r == revision => *ignored,
                            _ => return Err(NEEDS_EXCLUSIVE.into()),
                        }
                    };
                    let mut rows = kept.rows.as_deref();
                    let mut orders = kept.orders.clone();
                    if let Some(c) = content {
                        if kept.rows.as_ref().is_none_or(|r| !r.fits(graph, c)) {
                            // Row maps of another build: the property indexes made for the old ones go (as the exclusive way does).
                            rows = cache
                                .lazy_rows
                                .get()
                                .map(|r| &**r)
                                .filter(|r| r.fits(graph, c));
                            orders.clear();
                            if rows.is_none() {
                                exclusive()?;
                            }
                        }
                    }
                    let before = orders.clone();
                    let source = ContentSource {
                        content,
                        skipped: &skipped,
                        rows,
                        orders: RefCell::new(orders),
                        reads: None,
                    };
                    let result = if write {
                        written(arqlet_query_json::write_indexed_stoppable(
                            graph,
                            &kept.index,
                            ignored,
                            &source,
                            v,
                            Some(crate::guard::stopped),
                        ))
                    } else {
                        arqlet_query_json::run_indexed_stoppable(
                            graph,
                            &kept.index,
                            ignored,
                            &source,
                            v,
                            Some(crate::guard::stopped),
                        )
                    };
                    // An index the query built for itself would be lost with this run: the exclusive way builds and keeps it.
                    let after = source.orders.into_inner();
                    let same = after.len() == before.len()
                        && after.iter().all(|(k, e)| {
                            before
                                .get(k)
                                .is_some_and(|o| std::sync::Arc::ptr_eq(&o.order, &e.order))
                        });
                    if !same {
                        exclusive()?;
                    }
                    result?
                }
            },
            Some(cache) => {
                cache.settle();
                let revision = content.map_or(0, |c| c.revision);
                let stale = cache.is_stale(graph, snapshot);
                if stale {
                    cache.stats.builds += 1;
                    let index = std::sync::Arc::new(arqlet_query_model::ModelIndex::new(&graph));
                    let ignored = index.ignored_payload(graph, &plain);
                    cache.kept = Some(Kept {
                        index,
                        ignored,
                        recount: false,
                        content_revision: revision,
                        snapshot_revision: snapshot.revision,
                        source: snapshot.whole(),
                        rows: None,
                        orders: HashMap::new(),
                        tree: None,
                        structure: None,
                        views: Default::default(),
                    });
                }
                let kept = cache.kept.as_mut().expect("just built");
                if kept.content_revision != revision || kept.recount {
                    kept.ignored = kept.index.ignored_payload(graph, &plain);
                    kept.content_revision = revision;
                    kept.recount = false;
                }
                // The row maps (#304): by position in the graph, made once for the content's assignment of rows.
                if let Some(c) = content {
                    if kept.rows.as_ref().is_none_or(|r| !r.fits(graph, c)) {
                        kept.rows = Some(std::sync::Arc::new(RowMaps::new(graph, c)));
                        kept.orders.clear();
                    }
                }
                let source = ContentSource {
                    content,
                    skipped: &skipped,
                    rows: kept.rows.as_deref(),
                    orders: RefCell::new(std::mem::take(&mut kept.orders)),
                    reads: content
                        .is_some_and(|c| c.payload_budget().is_some())
                        .then(Default::default),
                };
                let result = if write {
                    written(arqlet_query_json::write_indexed_stoppable(
                        graph,
                        &kept.index,
                        kept.ignored,
                        &source,
                        v,
                        Some(crate::guard::stopped),
                    ))
                } else {
                    arqlet_query_json::run_indexed_stoppable(
                        graph,
                        &kept.index,
                        kept.ignored,
                        &source,
                        v,
                        Some(crate::guard::stopped),
                    )
                };
                let orders = source.orders.into_inner();
                kept.orders = orders;
                if let Some(reads) = source.reads {
                    let (nodes, edges) = reads.into_inner();
                    let sorted = |set: HashSet<String>| {
                        let mut list: Vec<String> = set.into_iter().collect();
                        list.sort_unstable();
                        list
                    };
                    cache.payload_reads = (sorted(nodes), sorted(edges));
                }
                result?
            }
        }
    };
    let mut answer = outcome.answer;
    // Provisional (#278): a demand (or its refusal) is the whole answer.
    if answer["ok"] == json!(false) {
        return Ok(answer);
    }
    if let Some(c) = content.filter(|c| !c.is_empty()) {
        answer["contentRevision"] = json!(c.revision);
    }
    if skipped.get() > 0 {
        answer["skippedValues"] = json!(skipped.get());
    }
    if write {
        // The content of what the change removes goes with it, in the same change: the store cannot list an element's keys,
        // the content can. (A removed id that is created again later must not inherit it, ADR 0039 section 4.)
        if let Some(c) = content {
            forget_removed(c, &mut answer);
        }
        // The change is judged against the model before it is answered, whether it is applied or not: an answer is a change
        // that `patch` and `payload` accept (the reasons are theirs).
        if let Some(patch) = answer["change"].get("patch").filter(|p| !p.is_null()) {
            let patch: arqlet_model::GraphPatch =
                serde_json::from_value(patch.clone()).map_err(|e| e.to_string())?;
            crate::patch::check_patch_ids(snapshot, ids, &patch)?;
        }
        if let Some(payload) = answer["change"].get("payload").filter(|p| !p.is_null()) {
            Content::validate_payload(payload)?;
        }
        return Ok(answer);
    }
    if v.get("view").and_then(Value::as_bool) == Some(true) {
        let navigable = crate::trace::navigable(snapshot);
        let map = crate::trace::ViewMap::new(snapshot, navigable.as_ref())?;
        let shown_nodes: BTreeMap<&String, Option<String>> =
            outcome.nodes.iter().map(|id| (id, map.owner(id))).collect();
        let shown_edges: BTreeMap<&String, Option<String>> = outcome
            .edges
            .iter()
            .map(|id| (id, map.route_of(id, &None)))
            .collect();
        answer["shown"] = json!({ "nodes": shown_nodes, "edges": shown_edges });
    }
    Ok(answer)
}

/// The answer of `query_scoped` (stage 8a). With `demand.continuation: true` (ADR 0052, provisional) every answer, a refusal as well,
/// carries the `progress` record.
#[cfg(feature = "query")]
fn scoped_answer(
    snapshot: &Snapshot,
    partial: &arqlet_model::PartialScope,
    inner: &dyn arqlet_query_model::PayloadSource,
    skipped: &std::cell::Cell<usize>,
    v: &Value,
) -> Result<Value, String> {
    let mut answer = scoped_run(snapshot, partial, inner, skipped, v)?;
    // Not a refusal (`stale`, `blockMismatch`, `continuationMismatch`...): a demand, the stop answers of a demand, and an answer.
    let shows = answer["ok"] == true
        || matches!(
            answer["error"].as_str(),
            Some("demand" | "demandTooLarge" | "leftOutTooLarge")
        );
    if v["demand"]["continuation"] == true && shows {
        answer["progress"] = arqlet_query_json::progress(v, &answer);
    }
    Ok(answer)
}

#[cfg(feature = "query")]
fn scoped_run(
    snapshot: &Snapshot,
    partial: &arqlet_model::PartialScope,
    inner: &dyn arqlet_query_model::PayloadSource,
    skipped: &std::cell::Cell<usize>,
    v: &Value,
) -> Result<Value, String> {
    use arqlet_query::Value as Cell;
    use arqlet_query_model::PayloadSource;
    use std::cell::Cell as Flag;
    use std::collections::BTreeSet;

    let overlay = match crate::scope::overlay::build(
        partial,
        snapshot.whole_graph(),
        || snapshot.whole_graph().shell(),
        v,
    ) {
        Ok(overlay) => overlay,
        Err(refusal) => return Ok(refusal),
    };
    /// The session's content, for the members: a property of a node or an edge the session does not hold (a stub, a node of a
    /// block) is not in it, and reading one is told in the answer instead of reading as if the node had none.
    struct Watched<'a> {
        inner: &'a dyn PayloadSource,
        nodes: &'a BTreeSet<String>,
        edges: &'a BTreeSet<String>,
        outside: Flag<bool>,
    }
    impl PayloadSource for Watched<'_> {
        fn node_property(&self, id: &str, key: &str) -> Cell {
            if self.nodes.contains(id) {
                self.outside.set(true);
            }
            self.inner.node_property(id, key)
        }
        fn edge_property(&self, id: &str, key: &str) -> Cell {
            if self.edges.contains(id) {
                self.outside.set(true);
            }
            self.inner.edge_property(id, key)
        }
        fn node_property_at(&self, _position: usize, id: &str, key: &str) -> Cell {
            self.node_property(id, key)
        }
        fn edge_property_at(&self, _position: usize, id: &str, key: &str) -> Cell {
            self.edge_property(id, key)
        }
        fn key_reads_cleanly(&self, key: &str) -> bool {
            self.inner.key_reads_cleanly(key)
        }
        fn on_demand(&self) -> bool {
            self.inner.on_demand()
        }
        fn column_loaded(&self, nodes: bool, key: &str, kinds: Option<&BTreeSet<String>>) -> bool {
            self.inner.column_loaded(nodes, key, kinds)
        }
        fn node_known(&self, id: &str, kind: &str, key: &str) -> bool {
            self.inner.node_known(id, kind, key)
        }
        fn edge_known(&self, id: &str, kind: &str, key: &str) -> bool {
            self.inner.edge_known(id, kind, key)
        }
        fn unknown(
            &self,
            known_node: &dyn Fn(&str) -> bool,
            known_edge: &dyn Fn(&str) -> bool,
        ) -> usize {
            self.inner.unknown(known_node, known_edge)
        }
    }
    let watched = Watched {
        inner,
        nodes: &overlay.outside_nodes,
        edges: &overlay.outside_edges,
        outside: Flag::new(false),
    };
    let outcome = arqlet_query_json::run_partial(
        &overlay.graph,
        &watched,
        &arqlet_query_json::PartialEnds {
            open: overlay.open,
            absent: overlay.absent,
        },
        v,
        Some(crate::guard::stopped),
    )?;
    let mut answer = outcome.answer;
    if answer["ok"] == json!(false) {
        // The left-out set of a page is of this store revision (the host sends it back, and a changed store makes it `stale`).
        if answer["demand"]["leftOut"].is_object() {
            answer["demand"]["leftOut"]["storeRevision"] = partial.store_revision.clone();
        }
        // The token of the store's walk is of this revision too (ADR 0052).
        if answer["demand"]["continue"]["token"].is_object() {
            answer["demand"]["continue"]["token"]["storeRevision"] = partial.store_revision.clone();
        }
        return Ok(answer);
    }
    if answer["explain"] == json!(true) {
        // Nothing ran, so nothing was read, demanded or loaded: there is no completeness to tell.
        return Err(
            "query: `explain` (or EXPLAIN) cannot be combined with `demand` on a scope session"
                .into(),
        );
    }
    if skipped.get() > 0 {
        answer["skippedValues"] = json!(skipped.get());
    }
    let c = &mut answer["completeness"];
    if watched.outside.get() && c["complete"] == json!(true) {
        c["complete"] = json!(false);
        c["reason"] = json!("properties");
    } else if watched.outside.get() && c["page"]["left"].as_u64().unwrap_or(0) > 0 {
        // A page that read a property of a node outside the session: an absent value is not a null (`IS NULL`, `<>`, `NOT =` on it
        // can add rows), so nothing is claimed of the rows, and both reasons are named.
        c["rows"] = json!("unknown");
        c["reasons"] = json!(["demandSize", "properties"]);
    }
    c["storeRevision"] = partial.store_revision.clone();
    // A scope that follows some edge kinds only holds the edges of those kinds across its cut (#716): the rest were not read.
    if let Some(kinds) = crate::scope::followed_kinds(&partial.scope) {
        c["edgeTypes"] = json!(kinds);
    }
    if c["page"]["next"].is_object() {
        c["page"]["next"]["storeRevision"] = partial.store_revision.clone();
    }
    c["rounds"] = json!(v["round"].as_u64().unwrap_or(0));
    c["loaded"] = json!({"nodes": overlay.loaded_nodes, "edges": overlay.loaded_edges});
    Ok(answer)
}

/// A write's answer as the outcome the read path handles (it names no nodes or edges).
#[cfg(feature = "query")]
fn written(answer: Result<Value, String>) -> Result<arqlet_query_json::Outcome, String> {
    answer.map(|answer| arqlet_query_json::Outcome {
        answer,
        nodes: Vec::new(),
        edges: Vec::new(),
    })
}

/// Adds to the change's payload an `unset` of every key the content holds for the elements the change removes.
#[cfg(feature = "query")]
fn forget_removed(content: &Content, answer: &mut Value) {
    let mut unset = serde_json::Map::new();
    for (part, nodes) in [("nodes", true), ("edges", false)] {
        let ids = answer["removed"][part]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let mut table = serde_json::Map::new();
        for id in ids.iter().filter_map(Value::as_str) {
            let row = if nodes {
                content.node(id)
            } else {
                content.edge(id)
            };
            if let Some(row) = row.filter(|r| !r.is_empty()) {
                table.insert(id.to_string(), json!(row.keys().collect::<Vec<_>>()));
            }
        }
        if !table.is_empty() {
            unset.insert(part.to_string(), Value::Object(table));
        }
    }
    if unset.is_empty() {
        return;
    }
    let change = &mut answer["change"];
    if !change.is_object() {
        *change = json!({});
    }
    let payload = &mut change["payload"];
    if !payload.is_object() {
        *payload = json!({});
    }
    let existing = &mut payload["unset"];
    if !existing.is_object() {
        *existing = json!({});
    }
    for (part, table) in unset {
        if !existing[part.as_str()].is_object() {
            existing[part.as_str()] = json!({});
        }
        if let Value::Object(rows) = table {
            for (id, keys) in rows {
                existing[part.as_str()][id.as_str()] = keys;
            }
        }
    }
}
