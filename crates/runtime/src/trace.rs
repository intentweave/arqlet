//! Provisional (path cut-out): the `trace` operation. The paths between two nodes of the source graph
//! (`arqlet_view::trace`), and what of them the current view shows: the visible node that holds each path node (itself, or
//! the collapsed container it is in), the routes that carry the path's edges, and how far every visible node is from the
//! path, so that a renderer can highlight the path and fade the rest. Read only: the snapshot is not changed.
use crate::structured;
use arqlet_model::StableSort;
use arqlet_model::{GraphRead, NeighbourhoodAnswer, Snapshot, TraceAnswer, VisibleParts};
use arqlet_view::{
    neighbourhood, neighbourhood_bounded, trace_along, trace_along_bounded, trace_set_bounded,
    Bound, Reach, TraceMode,
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

pub fn trace_response(v: &Value) -> Value {
    match trace_of(v) {
        Ok(result) => result,
        Err(error) => json!({"ok": false, "error": error}),
    }
}

fn trace_of(v: &Value) -> Result<Value, String> {
    let snapshot: Snapshot =
        serde_json::from_value(v["snapshot"].clone()).map_err(|e| e.to_string())?;
    trace_on(&snapshot, v)
}

/// The trace of the request `v` (`from`, `to`, `mode`, `edgeKinds`) on a snapshot the caller holds (a session's).
/// `edgeKinds` (provisional): the paths follow only edges of these kinds (for example the data flow, not the calls).
pub fn trace_on(snapshot: &Snapshot, v: &Value) -> Result<Value, String> {
    trace_answer_on(snapshot, v).and_then(|answer| answered(&answer))
}

/// The answer of a `trace` request that carries its snapshot (`trace_on` as a typed value).
pub fn trace_answer(v: &Value) -> Result<TraceAnswer, String> {
    let snapshot: Snapshot =
        serde_json::from_value(v["snapshot"].clone()).map_err(|e| e.to_string())?;
    trace_answer_on(&snapshot, v)
}

/// The typed answer of `trace_on`.
pub fn trace_answer_on(snapshot: &Snapshot, v: &Value) -> Result<TraceAnswer, String> {
    trace_answer_with(snapshot, v, None)
}

/// `trace_on` for a session (#407): the searches run over the edge rows the session keeps and the view is mapped from its kept
/// structures, so the cost follows the search and not the size of the graph; the answer is the one `trace_on` gives.
pub fn trace_cached(
    snapshot: &Snapshot,
    v: &Value,
    cache: &mut crate::query::QueryCache,
) -> Result<Value, String> {
    trace_answer_with(snapshot, v, Some(CacheRef::Mut(cache))).and_then(|answer| answered(&answer))
}

/// Provisional (#353, #407): `trace_cached` on a cache several reads share; `None` when the cache would first have to build
/// something (the caller then takes the exclusive way).
pub fn trace_shared(
    snapshot: &Snapshot,
    v: &Value,
    cache: &crate::query::QueryCache,
) -> Option<Result<Value, String>> {
    shared_ready(snapshot, cache).then(|| {
        trace_answer_with(snapshot, v, Some(CacheRef::Shared(cache)))
            .and_then(|answer| answered(&answer))
    })
}

fn trace_answer_with(
    snapshot: &Snapshot,
    v: &Value,
    cache: Option<CacheRef<'_>>,
) -> Result<TraceAnswer, String> {
    let set = trace_set_of(v)?;
    let (from, to) = match set {
        Some(_) => ("", ""),
        None => (
            v["from"].as_str().ok_or("Missing from")?,
            v["to"].as_str().ok_or("Missing to")?,
        ),
    };
    let mode = match v["mode"].as_str() {
        None | Some("shortest") => TraceMode::Shortest,
        Some("all") => TraceMode::All,
        Some(other) => return Err(format!("Unknown trace mode: {other}")),
    };
    let kinds = edge_kinds_of(v, "Trace")?;
    let follow = |e: &arqlet_model::Edge| kinds.as_ref().is_none_or(|k| k.contains(&e.kind));
    let reads = kept_reads(snapshot, cache);
    // Provisional (#353): the work budget (`maxSteps`, `overBudget`) and the cancel flag of the call.
    let budget = crate::guard::ReadBudget::of(v, "Trace")?;
    let stop = crate::guard::stopped;
    let bound = Bound {
        max_steps: budget.max_steps,
        stop: Some(&stop),
    };
    let ((path, cut), (nodes, routes, distance)) = match &reads {
        Some(reads) => {
            let found = match &set {
                Some((members, hops)) => {
                    let members: Vec<&str> = members.iter().map(String::as_str).collect();
                    reads.trace_set(&members, *hops, follow, &bound)?
                }
                None => reads.trace(from, to, mode, follow, &bound)?,
            };
            if found.1.is_some() && !budget.partial {
                return Err(budget.error("Trace", found.1.map_or(0, |c| c.steps)));
            }
            let map = ViewMap::kept(snapshot, reads)?;
            let mapped = on_view_with(&map, &found.0.nodes, &found.0.edges, &kinds);
            (found, mapped)
        }
        None => {
            let navigable = navigable(snapshot);
            let found = match &set {
                Some((members, hops)) => {
                    let members: Vec<&str> = members.iter().map(String::as_str).collect();
                    trace_set_bounded(navigable.as_ref(), &members, *hops, follow, &bound)?
                }
                None => trace_along_bounded(navigable.as_ref(), from, to, mode, follow, &bound)?,
            };
            if found.1.is_some() && !budget.partial {
                return Err(budget.error("Trace", found.1.map_or(0, |c| c.steps)));
            }
            let mapped = on_view(snapshot, &found.0.nodes, &found.0.edges, &kinds)?;
            (found, mapped)
        }
    };
    Ok(TraceAnswer {
        found: path.length.is_some(),
        reversed: path.reversed,
        length: path.length,
        nodes: path.nodes,
        edges: path.edges,
        visible: VisibleParts {
            nodes,
            routes: routes.into_iter().collect(),
        },
        distance,
        truncated: budget.partial.then_some(cut.is_some()),
    })
}

/// Provisional (#844): the members and hop limit of a `trace` over a set of nodes (`nodeIds`, at least two different ones;
/// `hops`, 0 to 1000, default no limit), `None` for the pair form. The answer is that of mode `all` for every ordered pair of
/// members, in one search; `from`, `to` and mode `shortest` do not go with it.
fn trace_set_of(v: &Value) -> Result<Option<(Vec<String>, usize)>, String> {
    let Some(ids) = v.get("nodeIds").filter(|ids| !ids.is_null()) else {
        return Ok(None);
    };
    if v.get("from").is_some() || v.get("to").is_some() {
        return Err("Trace takes nodeIds or from and to, not both".into());
    }
    if v["mode"].as_str() == Some("shortest") {
        return Err("Trace over nodeIds answers mode all only".into());
    }
    let mut members: Vec<String> = Vec::new();
    for id in ids
        .as_array()
        .ok_or("Trace nodeIds must be a list of node ids")?
    {
        let id = id.as_str().ok_or("Trace nodeIds must be node ids")?;
        if !members.iter().any(|m| m == id) {
            members.push(id.to_string());
        }
    }
    if members.len() < 2 {
        return Err(format!(
            "Trace nodeIds must name at least two different nodes (got {})",
            members.len()
        ));
    }
    let hops = match v.get("hops") {
        None | Some(Value::Null) => usize::MAX,
        Some(h) => h
            .as_u64()
            .filter(|h| *h <= 1_000)
            .ok_or("Trace hops must be a whole number from 0 to 1000")? as usize,
    };
    Ok(Some((members, hops)))
}

/// A typed answer as JSON, with `ok: true` beside its fields (keys in order, as every answer).
pub(crate) fn answered<T: serde::Serialize>(answer: &T) -> Result<Value, String> {
    let mut value = serde_json::to_value(answer).map_err(|e| e.to_string())?;
    value
        .as_object_mut()
        .ok_or("An answer is an object")?
        .insert("ok".into(), json!(true));
    Ok(value)
}

/// The `edgeKinds` of a request (`what` names the operation in errors): `None` follows every edge.
pub(crate) fn edge_kinds_of(v: &Value, what: &str) -> Result<Option<BTreeSet<String>>, String> {
    match v.get("edgeKinds") {
        None | Some(Value::Null) => Ok(None),
        Some(k) => {
            let kinds: BTreeSet<String> = serde_json::from_value(k.clone())
                .map_err(|_| format!("{what} edgeKinds must be a list of edge kinds"))?;
            if kinds.is_empty() {
                return Err(format!(
                    "{what} edgeKinds must name at least one kind (leave it out to follow every edge)"
                ));
            }
            Ok(Some(kinds))
        }
    }
}

/// What of some source-graph nodes and edges the current view shows: the visible boxes that hold the nodes (sorted), the
/// routes that carry the edges (preferring a drawn edge of a followed kind), and the hops of every visible node from
/// those boxes through the drawn edges (for fading).
pub(crate) type OnView = (Vec<String>, BTreeSet<String>, BTreeMap<String, usize>);

/// Provisional (buses as data): the snapshot's source graph, with its buses given as members (`Bus::taps`) as nodes of
/// shape `busLine` and their edges (`arqlet_layout::with_bus_nodes`), so that a path or a neighbourhood crosses them as
/// it crosses a `busLine` node.
pub(crate) fn navigable(snapshot: &Snapshot) -> std::borrow::Cow<'_, arqlet_model::Graph> {
    let source = snapshot.whole_graph();
    match arqlet_layout::with_bus_nodes(source) {
        Some(graph) => std::borrow::Cow::Owned(graph),
        None => std::borrow::Cow::Borrowed(source),
    }
}

/// Provisional (#352): the structures a session keeps, for a read of this snapshot when its answer may come from them: the view's
/// graph is the source's (no buses given as data, no derived structure). `None` otherwise, without a cache, and where the cache
/// has none to give (`QueryCache::reads`); the read then takes the path over the whole graph.
pub(crate) fn kept_reads<'a>(
    snapshot: &'a Snapshot,
    cache: Option<CacheRef<'a>>,
) -> Option<crate::reads::Reads<'a>> {
    let cache = cache?;
    if !reads_apply(snapshot) {
        return None;
    }
    match cache {
        CacheRef::Mut(cache) => cache.reads(snapshot),
        CacheRef::Shared(cache) => match cache.reads_ref(snapshot) {
            crate::query::Readiness::Ready(reads) => {
                cache.count_shared_read();
                Some(reads)
            }
            _ => None,
        },
    }
}

/// Provisional (#353): the session's query store as a read holds it: exclusively (it may build what is missing), or shared with
/// other reads (it builds nothing; a read that would need to is refused by `shared_ready` before it starts).
pub(crate) enum CacheRef<'a> {
    Mut(&'a mut crate::query::QueryCache),
    Shared(&'a crate::query::QueryCache),
}

/// Whether a read of `snapshot` can run on a cache held shared: it needs no structure the cache does not yet hold (a read that
/// takes the whole-graph path needs none).
pub(crate) fn shared_ready(snapshot: &Snapshot, cache: &crate::query::QueryCache) -> bool {
    !reads_apply(snapshot) || !matches!(cache.reads_ref(snapshot), crate::query::Readiness::Cold)
}

/// Whether a read of this snapshot may answer from the session's structures (see `kept_reads`), as far as the snapshot alone
/// says: the graph has no buses given as data, and the options can be read (`reads::options_readable`).
pub(crate) fn reads_apply(snapshot: &Snapshot) -> bool {
    let buses = if snapshot.compact_whole.is_some() {
        snapshot
            .compact_read()
            .map_or(&[][..], |compact| compact.rest().buses.as_slice())
    } else {
        snapshot.whole_ref().buses()
    };
    crate::reads::options_readable(&snapshot.options) && !arqlet_layout::has_bus_nodes(buses)
}

/// Provisional (#605, PR 6): whether a read of a snapshot that holds the compact base can be answered at all: from the structures the
/// cache keeps over the columns. A read that would take the whole-graph path (buses given as data, a grouping priority, properties
/// loaded on demand, two nodes with one id) has no flat graph to read, and is refused as every operation the base does not serve.
pub(crate) fn compact_serves(
    snapshot: &Snapshot,
    cache: &mut crate::query::QueryCache,
    whole_path: bool,
) -> bool {
    snapshot.compact_whole.is_none()
        || (!whole_path && reads_apply(snapshot) && cache.reads(snapshot).is_some())
}

/// Provisional: how the current view shows the source graph: the visible box of every node (itself, or the outermost
/// collapsed container above it) and the drawn line that carries every edge. Built once per request (`trace`,
/// `neighbourhood`, `details`).
pub(crate) struct ViewMap<'a> {
    parent: Parents<'a>,
    /// The ends of every edge of the source graph (with buses as nodes).
    ends: Ends<'a>,
    data: std::sync::Arc<ViewData>,
}

impl std::ops::Deref for ViewMap<'_> {
    type Target = ViewData;
    fn deref(&self) -> &ViewData {
        &self.data
    }
}

/// What of the snapshot's view a `ViewMap` reads (not the source graph): the visible nodes, what is collapsed, the drawn edges.
/// A session keeps it between reads (#352), while the snapshot is the one it was made from (`ViewKey`).
pub(crate) struct ViewData {
    pub(crate) visible: BTreeSet<String>,
    collapsed: BTreeSet<String>,
    /// The drawn edges (and taps of drawn bus lines) by id: their visible ends, and their kinds.
    pub(crate) drawn: BTreeMap<String, (String, String)>,
    drawn_kind: BTreeMap<String, String>,
    /// The drawn edges between two visible nodes, in id order (one direction per key).
    pairs: BTreeMap<(String, String), Vec<String>>,
    trunk_taps: BTreeSet<String>,
    hub_refs: BTreeSet<String>,
    /// (#387) Whether the view lifts the edges between boxes of different containers (`lift_edges`).
    lifts: bool,
    /// The visible nodes next to each node through the drawn edges, both ways (made when a distance is asked for).
    next: std::sync::OnceLock<BTreeMap<String, Vec<String>>>,
    key: ViewKey,
    /// Provisional (#353): the heap bytes of the maps above, estimated when they were made (and of `next` when it is made), so that
    /// a session's weight can include them without walking them again.
    bytes: std::sync::atomic::AtomicUsize,
}

/// What identifies the snapshot a `ViewData` was made from, beside the session dropping it at every change it cannot follow.
#[derive(PartialEq, Eq)]
struct ViewKey(Vec<u64>);

impl ViewData {
    /// Whether this was made from a snapshot like `snapshot` (see `ViewKey`).
    pub(crate) fn describes(&self, snapshot: &Snapshot) -> bool {
        self.key == ViewKey::of(snapshot)
    }
}

impl ViewKey {
    fn of(snapshot: &Snapshot) -> ViewKey {
        // In u64: revisions and versions must not be cut to 32 bits on wasm32.
        let n = |x: usize| x as u64;
        ViewKey(vec![
            snapshot.revision,
            snapshot.layout_version,
            snapshot
                .source_graph
                .as_ref()
                .map_or(0, |a| std::sync::Arc::as_ptr(a) as usize as u64),
            n(snapshot.graph.node_count()),
            n(snapshot.graph.edge_count()),
            n(snapshot.graph.buses.len()),
            n(snapshot.boxes.len()),
            n(snapshot.routes.len()),
            n(snapshot.collapsed_ids.len()),
            n(snapshot.hub_refs.len()),
            n(snapshot.bus_lines.len()),
        ])
    }
}

/// The parent of every node of the view's structure: a map made for the request, or (#352) the kept tree of the source graph
/// when the view's structure is the source's.
enum Parents<'a> {
    Map(BTreeMap<String, Option<String>>),
    Kept(&'a crate::reads::Reads<'a>),
}

/// The ends of the edges of the source graph, as `Parents`.
enum Ends<'a> {
    Map(BTreeMap<String, (String, Option<String>)>),
    Kept(&'a crate::reads::Reads<'a>),
}

impl<'a> ViewMap<'a> {
    pub(crate) fn new(
        snapshot: &Snapshot,
        canonical: &arqlet_model::Graph,
    ) -> Result<ViewMap<'a>, String> {
        // The tree above the visible boxes is the selection's when the view is one (#349): the rest of the graph has no box.
        let basis = snapshot
            .source_graph
            .as_deref()
            .filter(|_| snapshot.full_graph.is_some())
            .unwrap_or(canonical);
        let view = structured(basis, &snapshot.options)?;
        let parent = Parents::Map(
            view.nodes
                .iter()
                .map(|n| (n.id.clone(), n.parent_id.clone()))
                .collect(),
        );
        let ends = Ends::Map(
            canonical
                .edges
                .iter()
                .map(|e| (e.id.clone(), (e.source.clone(), e.target.clone())))
                .collect(),
        );
        Self::build(snapshot, parent, ends)
    }

    /// `new` over the structures a session keeps (#352): nothing of it grows with the graph. For a view whose structure is the
    /// source graph's (`reads::structure_is_source`) and a graph without buses given as data (`navigable` borrows).
    pub(crate) fn kept(
        snapshot: &Snapshot,
        reads: &'a crate::reads::Reads<'a>,
    ) -> Result<ViewMap<'a>, String> {
        Ok(ViewMap {
            parent: Parents::Kept(reads),
            ends: Ends::Kept(reads),
            data: reads.view_data(snapshot, ViewData::of),
        })
    }

    fn build(
        snapshot: &Snapshot,
        parent: Parents<'a>,
        ends: Ends<'a>,
    ) -> Result<ViewMap<'a>, String> {
        Ok(ViewMap {
            parent,
            ends,
            data: std::sync::Arc::new(ViewData::of(snapshot)),
        })
    }
}

impl ViewData {
    fn of(snapshot: &Snapshot) -> ViewData {
        // A drawn bus line (`Bus::taps`) is shown as its bus node is, its taps as the bus's edges.
        let lines: Vec<&arqlet_model::Bus> = snapshot
            .graph
            .buses
            .iter()
            .filter(|b| snapshot.bus_lines.contains_key(&b.id))
            .collect();
        let visible = snapshot
            .graph
            .nodes
            .iter()
            .map(|n| n.id.clone())
            .chain(lines.iter().map(|b| b.id.clone()))
            .collect();
        let taps = || {
            lines.iter().flat_map(|b| {
                b.taps.iter().flat_map(move |t| {
                    // Every edge of a tap that carries several (#883), each in its own direction.
                    t.edge_list().into_iter().map(move |e| {
                        let ends = if e.to_bus {
                            (t.node.clone(), b.id.clone())
                        } else {
                            (b.id.clone(), t.node.clone())
                        };
                        (e.id, ends, e.kind)
                    })
                })
            })
        };
        let drawn: BTreeMap<String, (String, String)> = snapshot
            .graph
            .edges
            .iter()
            .filter_map(|e| Some((e.id.clone(), (e.source.clone(), e.target.clone()?))))
            .chain(taps().map(|(id, ends, _)| (id, ends)))
            .collect();
        let drawn_kind: BTreeMap<String, String> = snapshot
            .graph
            .edges
            .iter()
            .map(|e| (e.id.clone(), e.kind.clone()))
            .chain(taps().map(|(id, _, kind)| (id, kind)))
            .collect();
        let mut pairs: BTreeMap<(String, String), Vec<String>> = BTreeMap::new();
        for (id, (x, y)) in &drawn {
            pairs
                .entry((x.clone(), y.clone()))
                .or_default()
                .push(id.clone());
        }
        // A tap of a bus drawn as a shared line (`busStyle: trunk`) is the drawn edge with its id.
        let trunk_taps = snapshot
            .graph
            .buses
            .iter()
            .filter(|b| !b.taps.is_empty() && !b.edges.is_empty())
            .flat_map(|b| b.edges.iter().cloned())
            .collect();
        // A reference to a hub (`hubRefs`) is drawn as a stub with the edge's id.
        let hub_refs = snapshot.hub_refs.iter().map(|r| r.edge.clone()).collect();
        let collapsed: BTreeSet<String> = snapshot.collapsed_ids.iter().cloned().collect();
        // An estimate: each entry of an ordered map or set costs about its strings and a node of the tree.
        const ENTRY: usize = 48;
        let set = |s: &BTreeSet<String>| s.iter().map(|x| x.len() + 24 + ENTRY).sum::<usize>();
        let bytes = set(&visible)
            + set(&collapsed)
            + set(&trunk_taps)
            + set(&hub_refs)
            + drawn
                .iter()
                .map(|(k, (a, b))| k.len() + a.len() + b.len() + 72 + ENTRY)
                .sum::<usize>()
            + drawn_kind
                .iter()
                .map(|(k, v)| k.len() + v.len() + 48 + ENTRY)
                .sum::<usize>()
            + pairs
                .iter()
                .map(|((a, b), ids)| {
                    a.len() + b.len() + 72 + ENTRY + ids.iter().map(|i| i.len() + 24).sum::<usize>()
                })
                .sum::<usize>();
        ViewData {
            visible,
            collapsed,
            drawn,
            drawn_kind,
            pairs,
            trunk_taps,
            hub_refs,
            lifts: snapshot.options.lifts_edges(),
            next: std::sync::OnceLock::new(),
            key: ViewKey::of(snapshot),
            bytes: std::sync::atomic::AtomicUsize::new(bytes),
        }
    }

    /// Provisional (#353): the heap bytes of this, estimated (see `bytes`).
    pub(crate) fn heap_bytes(&self) -> usize {
        self.bytes.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// The nodes next to each node through the drawn edges, both ways.
    fn adjacency(&self) -> &BTreeMap<String, Vec<String>> {
        self.next.get_or_init(|| {
            let mut next: BTreeMap<String, Vec<String>> = BTreeMap::new();
            for (s, t) in self.drawn.values() {
                next.entry(s.clone()).or_default().push(t.clone());
                next.entry(t.clone()).or_default().push(s.clone());
            }
            let weight: usize = next
                .iter()
                .map(|(k, v)| k.len() + 72 + v.iter().map(|x| x.len() + 24).sum::<usize>())
                .sum();
            self.bytes
                .fetch_add(weight, std::sync::atomic::Ordering::Relaxed);
            next
        })
    }
}

impl<'a> ViewMap<'a> {
    /// Provisional (#352): the nodes of the source graph (positions) whose box is `owner`'s, or a superset of them: the
    /// descendants of `owner` in the view's structure, down a collapsed box all of them, else only through nodes the view does
    /// not show (a shown node is its own box, or is held by a collapsed one). Every one is checked with `owner` by the caller.
    ///
    /// (#387) With `through_visible` (a view that lifts its edges) also through the nodes the view shows: a line lifted onto an
    /// open container carries the edges of the boxes inside it.
    pub(crate) fn region(
        &self,
        reads: &crate::reads::Reads,
        owner: &str,
        through_visible: bool,
    ) -> Vec<u32> {
        let Some(root) = reads.view_node(owner) else {
            return Vec::new();
        };
        let collapsed = self.collapsed.contains(owner);
        let mut found = vec![root];
        let mut stack = vec![root];
        while let Some(v) = stack.pop() {
            for &c in reads.view_children(v) {
                if collapsed || through_visible || !self.visible.contains(&*reads.view_id(c)) {
                    found.push(c);
                    stack.push(c);
                }
            }
        }
        found
            .into_iter()
            .filter_map(|v| reads.source_of_view(v))
            .collect()
    }

    /// The parent of a node of the view's structure.
    pub(crate) fn parent_of(&self, id: &str) -> Option<std::borrow::Cow<'_, str>> {
        match &self.parent {
            Parents::Map(m) => m
                .get(id)
                .and_then(|p| p.as_deref())
                .map(std::borrow::Cow::Borrowed),
            Parents::Kept(r) => r.parent_id_of(id),
        }
    }

    /// The visible box that shows node `id`: the outermost visible node on its way up, a collapsed one first; `None` when
    /// the view shows none of them.
    pub(crate) fn owner(&self, id: &str) -> Option<String> {
        let mut shown: Option<std::borrow::Cow<'_, str>> = None;
        for node in self.up(id) {
            if self.visible.contains(&*node) {
                // The outermost visible one: a node inside an expanded container is visible as itself.
                if self.collapsed.contains(&*node) {
                    shown = Some(node);
                } else if shown.is_none() {
                    shown = Some(node);
                }
            }
        }
        shown.map(std::borrow::Cow::into_owned)
    }

    /// `id` and the nodes above it, innermost first. Bounded by the number of nodes, so that a `parent_id` cycle in a snapshot that
    /// was loaded without validation ends (#364) instead of looping.
    pub(crate) fn up<'s>(
        &'s self,
        id: &'s str,
    ) -> impl Iterator<Item = std::borrow::Cow<'s, str>> + 's {
        let bound = match &self.parent {
            Parents::Map(m) => m.len(),
            Parents::Kept(r) => r.graph.node_count(),
        };
        let mut at = Some(std::borrow::Cow::Borrowed(id));
        let mut taken = 0usize;
        std::iter::from_fn(move || {
            let node = at.take().filter(|_| taken <= bound)?;
            taken += 1;
            at = self
                .parent_of(&node)
                .map(|p| std::borrow::Cow::Owned(p.into_owned()));
            Some(node)
        })
    }

    /// The drawn line that carries edge `edge` of the source graph: the edge itself when it is drawn, else the edge the
    /// view draws between the two visible ends (with communities, one per pair for both directions; with `kinds`, a
    /// drawn edge of a followed kind first). `None` when the view does not show it.
    pub(crate) fn route_of(&self, edge: &str, kinds: &Option<BTreeSet<String>>) -> Option<String> {
        if self.hub_refs.contains(edge) {
            return Some(edge.to_string());
        }
        if self.trunk_taps.contains(edge) && self.drawn.contains_key(edge) {
            return Some(edge.to_string());
        }
        let (s, t) = match &self.ends {
            Ends::Map(m) => match m.get(edge)? {
                (s, Some(t)) => (
                    std::borrow::Cow::Borrowed(s.as_str()),
                    std::borrow::Cow::Borrowed(t.as_str()),
                ),
                _ => return None,
            },
            Ends::Kept(r) => r.edge_ends(edge)?,
        };
        let (a, b) = (self.owner(&s)?, self.owner(&t)?);
        if a == b {
            return None;
        }
        if self
            .drawn
            .get(edge)
            .is_some_and(|(x, y)| *x == a && *y == b)
        {
            return Some(edge.to_string());
        }
        // (#387) A view that lifts the edges between boxes in different containers (the abstracting views) draws them between the
        // children of the lowest common container: the line that carries this edge joins those, not the boxes that show its
        // ends (as the view's `lift_edges` and `project_merged_indexed` do).
        let (a, b) = {
            let (pa, pb): (Vec<std::borrow::Cow<str>>, Vec<std::borrow::Cow<str>>) = (
                self.up(&a).collect::<Vec<_>>().into_iter().rev().collect(),
                self.up(&b).collect::<Vec<_>>().into_iter().rev().collect(),
            );
            let common = pa.iter().zip(&pb).take_while(|(x, y)| x == y).count();
            let lifted = common != pa.len() && common != pb.len();
            let direct = self.pairs.contains_key(&(a.clone(), b.clone()))
                || self.pairs.contains_key(&(b.clone(), a.clone()));
            if self.lifts && lifted && !direct {
                (pa[common].to_string(), pb[common].to_string())
            } else {
                (a, b)
            }
        };
        let none = Vec::new();
        let forth = self.pairs.get(&(a.clone(), b.clone())).unwrap_or(&none);
        let back = self.pairs.get(&(b, a)).unwrap_or(&none);
        let mut between: Vec<&String> = forth.iter().chain(back.iter()).collect();
        between.stable_sort();
        let followed = |id: &str| {
            kinds.as_ref().is_none_or(|k| {
                self.drawn_kind
                    .get(id)
                    .is_some_and(|kind| k.contains(kind.as_str()))
            })
        };
        between
            .iter()
            .find(|id| followed(id))
            .or_else(|| between.first())
            .map(|id| (*id).clone())
    }
}

pub(crate) fn on_view(
    snapshot: &Snapshot,
    path_nodes: &[String],
    path_edges: &[String],
    kinds: &Option<BTreeSet<String>>,
) -> Result<OnView, String> {
    let navigable = navigable(snapshot);
    let map = ViewMap::new(snapshot, navigable.as_ref())?;
    Ok(on_view_with(&map, path_nodes, path_edges, kinds))
}

/// `on_view` over a map the caller made (`ViewMap::new`, or `ViewMap::kept` from a session's structures).
pub(crate) fn on_view_with(
    map: &ViewMap,
    path_nodes: &[String],
    path_edges: &[String],
    kinds: &Option<BTreeSet<String>>,
) -> OnView {
    let mut nodes: Vec<String> = path_nodes.iter().filter_map(|n| map.owner(n)).collect();
    nodes.stable_sort();
    nodes.dedup();
    let routes: BTreeSet<String> = path_edges
        .iter()
        .filter_map(|e| map.route_of(e, kinds))
        .collect();
    let visible = &map.visible;
    // Hops from the path through the drawn edges (both ways), for fading: the path's visible nodes and the containers
    // around them are 0; nodes the path cannot reach are left out.
    let mut distance: BTreeMap<String, usize> = BTreeMap::new();
    let mut queue = VecDeque::new();
    for node in &nodes {
        for n in map.up(node) {
            if visible.contains(&*n) && !distance.contains_key(&*n) {
                distance.insert(n.to_string(), 0);
                queue.push_back(n.to_string());
            }
        }
    }
    let next = map.adjacency();
    while let Some(n) = queue.pop_front() {
        let d = distance[&n];
        for m in next.get(n.as_str()).map(Vec::as_slice).unwrap_or(&[]) {
            if !distance.contains_key(m.as_str()) {
                distance.insert(m.clone(), d + 1);
                queue.push_back(m.clone());
            }
        }
    }
    (nodes, routes, distance)
}

/// Provisional: the `neighbourhood` operation (read only). The nodes within `hops` edges (default 1) of `nodeId` (or of
/// each of `nodeIds`), following edges `out`, `in` or `both` ways (`direction`, default `both`), only of `edgeKinds` if
/// given; and what of them the current view shows, as for `trace`, so that a host can highlight them or `reveal` them.
pub fn neighbourhood_response(v: &Value) -> Value {
    let result = neighbourhood_answer(v).and_then(|answer| answered(&answer));
    match result {
        Ok(result) => result,
        Err(error) => json!({"ok": false, "error": error}),
    }
}

/// The neighbourhood of the request `v` on a snapshot the caller holds (a session's).
pub fn neighbourhood_on(snapshot: &Snapshot, v: &Value) -> Result<Value, String> {
    neighbourhood_answer_on(snapshot, v).and_then(|answer| answered(&answer))
}

/// The answer of a `neighbourhood` request that carries its snapshot, as a typed value.
pub fn neighbourhood_answer(v: &Value) -> Result<NeighbourhoodAnswer, String> {
    let snapshot: Snapshot =
        serde_json::from_value(v["snapshot"].clone()).map_err(|e| e.to_string())?;
    neighbourhood_answer_on(&snapshot, v)
}

/// The typed answer of `neighbourhood_on`.
pub fn neighbourhood_answer_on(
    snapshot: &Snapshot,
    v: &Value,
) -> Result<NeighbourhoodAnswer, String> {
    neighbourhood_answer_with(snapshot, v, None)
}

/// `neighbourhood_on` for a session (#352): answered from the structures the session keeps (`reads`) where it can, so that the
/// cost follows the answer and not the graph; the answer is the one `neighbourhood_on` gives.
pub fn neighbourhood_cached(
    snapshot: &Snapshot,
    v: &Value,
    cache: &mut crate::query::QueryCache,
) -> Result<Value, String> {
    if !compact_serves(snapshot, cache, false) {
        return Ok(crate::graph_form::refusal(Some("neighbourhood")));
    }
    neighbourhood_answer_with(snapshot, v, Some(CacheRef::Mut(cache)))
        .and_then(|answer| answered(&answer))
}

/// Provisional (#353): `neighbourhood_cached` on a cache several reads share; `None` when the cache would first have to build
/// something (the caller then takes the exclusive way). The answer is the one `neighbourhood_cached` gives.
pub fn neighbourhood_shared(
    snapshot: &Snapshot,
    v: &Value,
    cache: &crate::query::QueryCache,
) -> Option<Result<Value, String>> {
    shared_ready(snapshot, cache).then(|| {
        neighbourhood_answer_with(snapshot, v, Some(CacheRef::Shared(cache)))
            .and_then(|answer| answered(&answer))
    })
}

fn neighbourhood_answer_with(
    snapshot: &Snapshot,
    v: &Value,
    cache: Option<CacheRef<'_>>,
) -> Result<NeighbourhoodAnswer, String> {
    let starts: Vec<&str> = match (v.get("nodeId"), v.get("nodeIds")) {
        (Some(id), None) => vec![id
            .as_str()
            .ok_or("Neighbourhood nodeId must be a node id")?],
        (None, Some(ids)) => ids
            .as_array()
            .filter(|ids| !ids.is_empty())
            .ok_or("Neighbourhood nodeIds must be a non-empty list of node ids")?
            .iter()
            .map(|id| id.as_str().ok_or("Neighbourhood nodeIds must be node ids"))
            .collect::<Result<_, _>>()?,
        _ => return Err("Neighbourhood needs nodeId or nodeIds (one of them)".into()),
    };
    let hops = match v.get("hops") {
        None => 1,
        Some(h) => h
            .as_u64()
            .filter(|h| *h <= 1_000)
            .ok_or("Neighbourhood hops must be a whole number from 0 to 1000")?
            as usize,
    };
    let reach = match v["direction"].as_str() {
        None | Some("both") => Reach::Both,
        Some("out") => Reach::Out,
        Some("in") => Reach::In,
        Some(other) => {
            return Err(format!(
                "Unknown neighbourhood direction: {other} (out, in or both)"
            ))
        }
    };
    let kinds = edge_kinds_of(v, "Neighbourhood")?;
    let follow = |e: &arqlet_model::Edge| kinds.as_ref().is_none_or(|k| k.contains(&e.kind));
    // The structures of the session, when this view's graph is the source's (no buses as nodes, no derived structure).
    let reads = kept_reads(snapshot, cache);
    // Provisional (#353): the work budget (`maxSteps`, `overBudget`) and the cancel flag of the call, asked between the levels.
    let budget = crate::guard::ReadBudget::of(v, "Neighbourhood")?;
    let stop = crate::guard::stopped;
    let bound = Bound {
        max_steps: budget.max_steps,
        stop: Some(&stop),
    };
    let ((found, cut), nodes, mut routes, distance) = match &reads {
        Some(reads) => {
            let found = reads.neighbourhood(&starts, hops, reach, follow, &bound)?;
            let map = ViewMap::kept(snapshot, reads)?;
            let (nodes, routes, distance) =
                on_view_with(&map, &found.0.nodes, &found.0.edges, &kinds);
            (found, nodes, routes, distance)
        }
        None => {
            // Only this path makes the graph the whole-graph functions read (#521, d2: the kept path reads the chunks in place).
            let navigable = navigable(snapshot);
            let found =
                neighbourhood_bounded(navigable.as_ref(), &starts, hops, reach, follow, &bound)?;
            let (nodes, routes, distance) =
                on_view(snapshot, &found.0.nodes, &found.0.edges, &kinds)?;
            (found, nodes, routes, distance)
        }
    };
    if let Some(cut) = cut.filter(|_| !budget.partial) {
        return Err(budget.error("Neighbourhood", cut.steps));
    }
    // #144: a bus given as data and drawn as lines (`busStyle: lines`) has no box of its own; reached, it is shown by its
    // lines, as a bar is shown by itself, so the neighbourhood looks across it in every bus style.
    let reached: BTreeSet<&str> = found.nodes.iter().map(String::as_str).collect();
    let drawn_routes: BTreeSet<&str> = snapshot.routes.iter().map(|r| r.id.as_str()).collect();
    for bus in snapshot.graph.buses.iter().filter(|b| {
        !b.taps.is_empty()
            && !snapshot.bus_lines.contains_key(&b.id)
            && reached.contains(b.id.as_str())
    }) {
        routes.extend(
            bus.edges
                .iter()
                .filter(|e| drawn_routes.contains(e.as_str()))
                .cloned(),
        );
    }
    Ok(NeighbourhoodAnswer {
        nodes: found.nodes,
        edges: found.edges,
        hops: found.hops,
        visible: VisibleParts {
            nodes,
            routes: routes.into_iter().collect(),
        },
        distance,
        truncated: budget.partial.then_some(cut.is_some()),
    })
}

/// Provisional (`overviewTrace`): the paths between `from` and `to` in a graph, without a view (`mode`, `edgeKinds` as for
/// `trace`). The overview's viewer maps them to its discs.
pub fn graph_trace(
    graph: &arqlet_model::Graph,
    v: &Value,
) -> Result<arqlet_model::GraphTrace, String> {
    let from = v["from"].as_str().ok_or("Missing from")?;
    let to = v["to"].as_str().ok_or("Missing to")?;
    let mode = match v["mode"].as_str() {
        None | Some("shortest") => TraceMode::Shortest,
        Some("all") => TraceMode::All,
        Some(other) => return Err(format!("Unknown trace mode: {other}")),
    };
    let kinds = edge_kinds_of(v, "Trace")?;
    let path = trace_along(graph, from, to, mode, |e| {
        kinds.as_ref().is_none_or(|k| k.contains(&e.kind))
    })?;
    Ok(arqlet_model::GraphTrace {
        found: path.length.is_some(),
        reversed: path.reversed,
        length: path.length,
        nodes: path.nodes,
        edges: path.edges,
    })
}

/// Provisional (`overviewNeighbourhood`): the nodes within `hops` of `nodeId` or `nodeIds` in a graph, without a view
/// (`direction`, `edgeKinds` as for `neighbourhood`).
pub fn graph_neighbourhood(
    graph: &arqlet_model::Graph,
    v: &Value,
) -> Result<arqlet_model::GraphNeighbourhood, String> {
    let starts: Vec<&str> = match (v.get("nodeId"), v.get("nodeIds")) {
        (Some(id), None) => vec![id
            .as_str()
            .ok_or("Neighbourhood nodeId must be a node id")?],
        (None, Some(ids)) => ids
            .as_array()
            .filter(|ids| !ids.is_empty())
            .ok_or("Neighbourhood nodeIds must be a non-empty list of node ids")?
            .iter()
            .map(|id| id.as_str().ok_or("Neighbourhood nodeIds must be node ids"))
            .collect::<Result<_, _>>()?,
        _ => return Err("Neighbourhood needs nodeId or nodeIds (one of them)".into()),
    };
    let hops = match v.get("hops") {
        None => 1,
        Some(h) => h
            .as_u64()
            .filter(|h| *h <= 1_000)
            .ok_or("Neighbourhood hops must be a whole number from 0 to 1000")?
            as usize,
    };
    let reach = match v["direction"].as_str() {
        None | Some("both") => Reach::Both,
        Some("out") => Reach::Out,
        Some("in") => Reach::In,
        Some(other) => {
            return Err(format!(
                "Unknown neighbourhood direction: {other} (out, in or both)"
            ))
        }
    };
    let kinds = edge_kinds_of(v, "Neighbourhood")?;
    let found = neighbourhood(graph, &starts, hops, reach, |e| {
        kinds.as_ref().is_none_or(|k| k.contains(&e.kind))
    })?;
    Ok(arqlet_model::GraphNeighbourhood {
        nodes: found.nodes,
        edges: found.edges,
        hops: found.hops,
    })
}

/// A graph read answer as JSON (`{ok: true, …}`), or the error.
pub(crate) fn graph_read_response(graph: Result<arqlet_model::Graph, String>, v: &Value) -> Value {
    let result = graph.and_then(|g| match v["op"].as_str() {
        Some("overviewTrace") => graph_trace(&g, v).and_then(|a| answered(&a)),
        _ => graph_neighbourhood(&g, v).and_then(|a| answered(&a)),
    });
    result.unwrap_or_else(|e| json!({"ok": false, "error": e}))
}
