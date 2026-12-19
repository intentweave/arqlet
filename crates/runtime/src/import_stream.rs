//! Provisional (#839, #971): the import of a structure-only session read from the request text into the compact columns
//! (`graphForm: "compact"`, `layout: "defer"`, a bound), without the typed graph. The flat path parses every node and edge into
//! a `Graph`, validates it, selects the view from it and only then compacts it, so the import peaks at the request plus the typed
//! graph (about 230 MB beside the 174 MB request on 180,000 nodes and 400,000 edges). Here the nodes and the edges are read one at a
//! time into a `CompactBuilder`; what the typed path would hold (ids, parents' ids) is a byte arena that is dropped when the
//! columns are built.
//!
//! A fast path, not another meaning: it answers only what it can prove equal to the flat path, and anything else returns `None`
//! and the caller runs the flat path on the same text, which gives its answers and its refusals. It takes a request with exactly the
//! fields `op`, `graph` (only `nodes` and then `edges`), `limit`, `scene`, `layout` and `graphForm`; nodes with a plain shape and
//! unique non-empty ids and parents that exist without a cycle; edges with a target, a weight other than 0, ends that are nodes and
//! unique ids; and a bound below the node count that the selection does not fill with ancestors.

use crate::{prepare_import_timed, select_connected_by, Bounds, PreparedImport};
use arqlet_model::compact::{CompactBuilder, CompactGraph, CompactWhole};
use arqlet_model::{Edge, Graph, LayoutOptions, Node, NodeShape, Snapshot};
use serde::de::{self, DeserializeSeed, IgnoredAny, MapAccess, SeqAccess, Visitor};
use std::borrow::Cow;

/// Byte strings by position (what a typed `Vec<String>` would hold, without a header and a block for each).
#[derive(Default)]
struct Arena {
    bytes: Vec<u8>,
    off: Vec<u32>,
}

impl Arena {
    fn push(&mut self, s: &str) -> Option<()> {
        if self.off.is_empty() {
            self.off.push(0);
        }
        self.bytes.extend_from_slice(s.as_bytes());
        self.off.push(u32::try_from(self.bytes.len()).ok()?);
        Some(())
    }

    fn get(&self, i: usize) -> &str {
        let (a, b) = (self.off[i] as usize, self.off[i + 1] as usize);
        std::str::from_utf8(&self.bytes[a..b]).expect("pushed from a str")
    }
}

#[derive(Default)]
struct State {
    b: Option<CompactBuilder>,
    ids: Arena,
    parents: Arena,
    /// Whether node `i` has a parent (its string is in `parents`, empty or not).
    has_parent: Vec<bool>,
    nodes_done: bool,
    edges_done: bool,
    graph_seen: bool,
    limit: Option<u64>,
}

fn refuse<E: de::Error>(why: &str) -> E {
    E::custom(why)
}

impl State {
    fn builder(&mut self) -> &mut CompactBuilder {
        self.b.get_or_insert_with(CompactBuilder::new)
    }

    fn node<E: de::Error>(&mut self, n: Node) -> Result<(), E> {
        if n.id.is_empty()
            || n.apex != arqlet_model::Apex::default()
            || n.points.is_some()
            || matches!(n.shape, NodeShape::Triangle | NodeShape::Polygon)
        {
            return Err(refuse("a node the flat path decides on"));
        }
        let ok = self.ids.push(&n.id).is_some()
            && self
                .parents
                .push(n.parent_id.as_deref().unwrap_or(""))
                .is_some();
        self.has_parent.push(n.parent_id.is_some());
        if !ok {
            return Err(refuse("ids past 4 GB"));
        }
        self.builder()
            .push_node(&n.kind, n.shape, &n.label)
            .map_err(|_| refuse("not compact"))
    }

    /// The nodes are all read: the table of ids, the references; the checks `validate` makes of nodes.
    fn end_nodes<E: de::Error>(&mut self) -> Result<(), E> {
        let (ids, parents, has) = (&self.ids, &self.parents, &self.has_parent);
        let b = self.b.get_or_insert_with(CompactBuilder::new);
        b.finish_nodes(|i| ids.get(i), |i| has[i].then(|| parents.get(i)))
            .map_err(|_| refuse("not compact"))?;
        b.nodes_are_valid().map_err(refuse)?;
        self.nodes_done = true;
        Ok(())
    }

    fn edge<E: de::Error>(&mut self, e: Edge) -> Result<(), E> {
        if e.target.is_none() || e.weight == Some(0) {
            return Err(refuse("an edge the flat path decides on"));
        }
        let ids = &self.ids;
        let b = self.b.as_mut().expect("the nodes came first");
        let at = b.graph().edge_count();
        b.push_edge(&e, |i| ids.get(i))
            .map_err(|_| refuse("not compact"))?;
        let (s, t) = b.graph().ends(at);
        let foreign = arqlet_model::FOREIGN_REF;
        if s >= foreign || t.is_none_or(|t| t >= foreign) {
            return Err(refuse("an end that is no node"));
        }
        Ok(())
    }

    fn end_edges<E: de::Error>(&mut self) -> Result<(), E> {
        let b = self.b.as_ref().expect("the nodes came first");
        if !b.edge_ids_are_unique() {
            return Err(refuse("a repeated edge id"));
        }
        self.edges_done = true;
        Ok(())
    }
}

struct Nodes<'s>(&'s mut State);
struct Edges<'s>(&'s mut State);
struct GraphSeed<'s>(&'s mut State);
struct RequestVisitor<'s>(&'s mut State);

impl<'de> DeserializeSeed<'de> for Nodes<'_> {
    type Value = ();
    fn deserialize<D: de::Deserializer<'de>>(self, d: D) -> Result<(), D::Error> {
        struct V<'s>(&'s mut State);
        impl<'de> Visitor<'de> for V<'_> {
            type Value = ();
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a list of nodes")
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
                while let Some(n) = seq.next_element::<Node>()? {
                    self.0.node(n)?;
                }
                self.0.end_nodes()
            }
        }
        d.deserialize_seq(V(self.0))
    }
}

impl<'de> DeserializeSeed<'de> for Edges<'_> {
    type Value = ();
    fn deserialize<D: de::Deserializer<'de>>(self, d: D) -> Result<(), D::Error> {
        struct V<'s>(&'s mut State);
        impl<'de> Visitor<'de> for V<'_> {
            type Value = ();
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a list of edges")
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
                while let Some(e) = seq.next_element::<Edge>()? {
                    self.0.edge(e)?;
                }
                self.0.end_edges()
            }
        }
        d.deserialize_seq(V(self.0))
    }
}

impl<'de> DeserializeSeed<'de> for GraphSeed<'_> {
    type Value = ();
    fn deserialize<D: de::Deserializer<'de>>(self, d: D) -> Result<(), D::Error> {
        impl<'de> Visitor<'de> for GraphSeed<'_> {
            type Value = ();
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a graph")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
                let state = self.0;
                if std::mem::replace(&mut state.graph_seen, true) {
                    return Err(refuse("a repeated graph"));
                }
                while let Some(key) = map.next_key::<Cow<str>>()? {
                    match key.as_ref() {
                        "nodes" if !state.nodes_done => map.next_value_seed(Nodes(state))?,
                        "edges" if state.nodes_done && !state.edges_done => {
                            map.next_value_seed(Edges(state))?
                        }
                        _ => return Err(refuse("a graph field the flat path reads")),
                    }
                }
                Ok(())
            }
        }
        d.deserialize_map(self)
    }
}

impl<'de> Visitor<'de> for RequestVisitor<'_> {
    type Value = ();
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("an import")
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        let state = self.0;
        while let Some(key) = map.next_key::<Cow<str>>()? {
            match key.as_ref() {
                "op" => {
                    if map.next_value::<String>()? != "import" {
                        return Err(refuse("not an import"));
                    }
                }
                "limit" => {
                    if state.limit.replace(map.next_value::<u64>()?).is_some() {
                        return Err(refuse("a repeated limit"));
                    }
                }
                "graph" => map.next_value_seed(GraphSeed(state))?,
                "scene" | "layout" | "graphForm" => {
                    map.next_value::<IgnoredAny>()?;
                }
                _ => return Err(refuse("a request field the flat path reads")),
            }
        }
        Ok(())
    }
}

/// The strings of a decoded node and edge have the room their decoding left; the view holds them for the session's life, as the
/// text of a parse is held, to their length.
fn tight_node(mut n: Node) -> Node {
    n.id.shrink_to_fit();
    n.kind.shrink_to_fit();
    n.label.shrink_to_fit();
    if let Some(p) = n.parent_id.as_mut() {
        p.shrink_to_fit();
    }
    n
}

fn tight_edge(mut e: Edge) -> Edge {
    e.id.shrink_to_fit();
    e.kind.shrink_to_fit();
    e.source.shrink_to_fit();
    if let Some(t) = e.target.as_mut() {
        t.shrink_to_fit();
    }
    e
}

/// A request that passes the reading and fails a later guard (a selection that fills the graph, a view that cannot be prepared) is
/// read twice, here and by the typed path: acceptable, bounded by one more pass over the text, and only for requests the typed path
/// decides.
///
/// The deferred, bounded import of `input` read into the compact columns: the placeholder snapshot (with the compact base as its
/// whole graph) and the pending first layout, as `defer_import` of the flat path makes them for a request of the shape above;
/// `None` for any other request or any doubt (the flat path then runs on the same text).
pub(crate) fn defer_import_streamed(
    input: &str,
) -> Option<(Snapshot, crate::deferred::Initial, (usize, usize, usize))> {
    let mut state = State::default();
    {
        let mut de = serde_json::Deserializer::from_str(input);
        de::Deserializer::deserialize_map(&mut de, RequestVisitor(&mut state)).ok()?;
        de.end().ok()?;
    }
    if !(state.graph_seen && state.nodes_done && state.edges_done) {
        return None;
    }
    let limit = usize::try_from(state.limit?).ok()?;
    let b = state.b.take()?;
    let ids = std::mem::take(&mut state.ids);
    let selected = select_view(&b, |i| ids.get(i), limit)?;
    // The ids are dropped before the view is prepared, as the typed path's graph would be.
    drop(ids);
    drop(state);
    finish_view(b, selected, limit)
}

/// Provisional (#600, ADR 0059): the same import read from a graph file (`kind` 1) into the compact columns, the strings borrowed
/// from the file's table. `None` for any file or request that the flat path decides (a refusal included): it then runs on the same
/// bytes and gives its answer. The file's table is the id arena; it is dropped (the caller's bytes stay) before the view is prepared.
pub(crate) fn defer_import_file(
    bytes: &[u8],
    limits: &arqlet_model::binary::DecodeLimits,
    limit: u64,
) -> Option<(Snapshot, crate::deferred::Initial, (usize, usize, usize))> {
    let limit = usize::try_from(limit).ok()?;
    let mut b = CompactBuilder::new();
    let ids = arqlet_model::binary::decode_graph_compact(bytes, limits, &mut b)
        .ok()
        .flatten()?;
    b.nodes_are_valid().ok()?;
    if !b.edge_ids_are_unique() {
        return None;
    }
    let selected = select_view(&b, |i| ids.id(i), limit)?;
    drop(ids);
    finish_view(b, selected, limit)
}

/// What `select_view` found: the typed view, and the counts of the whole graph (roots, nodes, edges).
struct Selected {
    view: Graph,
    whole: (usize, usize, usize),
}

/// The bound, the selection and its ancestors, and the typed view of them; `None` where the flat path decides (a bound that is 0,
/// above the view limit or not below the node count, a selection that fills the graph).
fn select_view<'a>(
    b: &CompactBuilder,
    id_at: impl Fn(usize) -> &'a str + Copy,
    limit: usize,
) -> Option<Selected> {
    if limit == 0 || limit > crate::MAX_VIEW_LIMIT {
        return None;
    }
    let g = b.graph();
    let (n, m) = (g.node_count(), g.edge_count());
    // Roots, nodes and edges (every edge has a target) of the whole graph, for the counts of the answer.
    let whole = ((0..n).filter(|&i| g.parent_of(i).is_none()).count(), n, m);
    if n <= limit {
        return None;
    }
    let selected = select_connected_by(
        m,
        |k| {
            let (s, t) = g.ends(k);
            (id_at(s as usize), id_at(t.expect("a target") as usize))
        },
        (0..n).map(id_at),
        limit,
    );
    // The selection and its ancestors, on positions as `prepare_selection` does.
    let mut keep = vec![false; n];
    for id in &selected {
        keep[b.position(id, id_at).expect("a selected id is a node")] = true;
    }
    for start in 0..n {
        if !keep[start] {
            continue;
        }
        let mut at = g.parent_of(start);
        while let Some(p) = at {
            if std::mem::replace(&mut keep[p as usize], true) {
                break;
            }
            at = g.parent_of(p as usize);
        }
    }
    // A selection that fills the graph is the flat path's unbounded import, which stays flat.
    if keep.iter().all(|&k| k) {
        return None;
    }
    let rest: Graph = serde_json::from_str(r#"{"nodes":[],"edges":[]}"#).ok()?;
    let mut view = rest.shell();
    view.nodes = (0..n)
        .filter(|&i| keep[i])
        .map(|i| tight_node(g.node(i)))
        .collect();
    view.edges = (0..m)
        .filter(|&k| {
            let (s, t) = g.ends(k);
            keep[s as usize] && keep[t.expect("a target") as usize]
        })
        .map(|k| tight_edge(g.edge(k)))
        .collect::<Vec<_>>()
        .into();
    view.shrink_to_fit();
    Some(Selected { view, whole })
}

fn finish_view(
    b: CompactBuilder,
    selected: Selected,
    limit: usize,
) -> Option<(Snapshot, crate::deferred::Initial, (usize, usize, usize))> {
    let Selected { view, whole } = selected;
    let n = whole.1;
    let rest: Graph = serde_json::from_str(r#"{"nodes":[],"edges":[]}"#).ok()?;
    let lists: CompactGraph = b.finish();
    // The view is prepared as an import of its own, which keeps all of it (its node count is the limit); the bound it came from
    // is what a bounded import records.
    let options = LayoutOptions::default();
    let in_view = view.nodes.len();
    let mut prepared = prepare_import_timed(view, in_view, &options).ok()?;
    let PreparedImport::Plain {
        bounded, omitted, ..
    } = &mut prepared
    else {
        return None;
    };
    if bounded.is_some() || *omitted != 0 {
        return None;
    }
    *bounded = Some(Bounds {
        whole: n,
        full: std::sync::Arc::new(rest.clone()),
        limit,
        released: true,
    });
    let laid_out = prepared.take_laid_out();
    let mut snapshot = prepared.placeholder(laid_out);
    snapshot.compact_whole = Some(std::sync::Arc::new(CompactWhole::from_parts(rest, lists)));
    Some((
        snapshot,
        crate::deferred::Initial { prepared, limit },
        whole,
    ))
}

#[cfg(test)]
mod tests {
    use super::defer_import_streamed;
    use serde_json::json;

    fn text(extra: serde_json::Value, limit: usize) -> String {
        let nodes: Vec<_> = (0..30)
            .map(|i| {
                let mut n = json!({"id": format!("n{i}"), "kind": "k", "label": ""});
                if i % 3 != 0 {
                    n["parentId"] = json!(format!("n{}", i - i % 3));
                }
                n
            })
            .collect();
        let edges: Vec<_> = (0..30)
            .map(|i| json!({"id": format!("e{i}"), "kind": "c", "source": format!("n{i}"), "target": format!("n{}", (i * 7) % 30)}))
            .collect();
        let mut r =
            json!({"op": "import", "limit": limit, "layout": "defer", "graphForm": "compact"});
        for (k, v) in extra.as_object().unwrap() {
            r[k] = v.clone();
        }
        // `json!` keeps its keys in order of the name; a host's text has the nodes first.
        let mut text = r.to_string();
        text.pop();
        format!(
            "{text},\"graph\":{{\"nodes\":{},\"edges\":{}}}}}",
            json!(nodes),
            json!(edges)
        )
    }

    /// Every field of the placeholder snapshot is the typed path's: the same request prepared on the whole graph (`defer_import`, then
    /// the move into the compact base) and streamed give the same snapshot value, source digest, open ends and pending layout.
    #[test]
    fn the_placeholder_is_the_one_the_typed_path_makes() {
        for limit in [3, 10, 25] {
            let input = text(json!({}), limit);
            let (streamed, initial, _) = defer_import_streamed(&input).expect("streamed");
            let (request, _) = crate::protocol::Request::from_json_delivered(&input).unwrap();
            let crate::protocol::Request::Import { graph, .. } = request else {
                panic!("an import")
            };
            let (mut typed, typed_initial) =
                crate::defer_import(*graph, limit, &arqlet_model::LayoutOptions::default())
                    .unwrap();
            crate::graph_form::compact_snapshot(&mut typed).unwrap();
            let value = |s: &arqlet_model::Snapshot| serde_json::to_value(s).unwrap();
            assert_eq!(value(&streamed), value(&typed));
            assert_eq!(
                arqlet_model::source_digest(streamed.source_graph.as_deref().unwrap()),
                arqlet_model::source_digest(typed.source_graph.as_deref().unwrap())
            );
            assert_eq!(streamed.open_edges, typed.open_edges);
            assert_eq!(
                (
                    streamed.source_bounded,
                    streamed.view_limit,
                    streamed.omitted_unresolved_edges
                ),
                (
                    typed.source_bounded,
                    typed.view_limit,
                    typed.omitted_unresolved_edges
                )
            );
            assert_eq!(initial.limit, typed_initial.limit);
            assert_eq!(
                serde_json::to_value(initial.prepared.laid_out()).unwrap(),
                serde_json::to_value(typed_initial.prepared.laid_out()).unwrap()
            );
            assert_eq!(
                streamed.compact_whole.as_ref().unwrap().lists(),
                typed.compact_whole.as_ref().unwrap().lists()
            );
        }
    }

    /// The streaming path is the one taken for the plain request (the answers are compared with the flat path in
    /// `tests/import_stream.rs`, which cannot tell the two apart), and a request it does not prove equal is left to the flat path.
    #[test]
    fn the_plain_request_is_streamed_and_the_others_are_left_to_the_flat_path() {
        let (snapshot, initial, whole) =
            defer_import_streamed(&text(json!({}), 10)).expect("streamed");
        assert!(snapshot.compact_whole.is_some() && snapshot.full_graph.is_none());
        assert_eq!(snapshot.source_bounded, Some(30));
        assert_eq!((initial.limit, whole.1), (10, 30));
        for (extra, limit) in [
            (json!({}), 30),
            (json!({}), 0),
            (json!({"options": {}}), 10),
            (json!({"omitSource": true}), 10),
            (json!({"extra": 1}), 10),
        ] {
            assert!(defer_import_streamed(&text(extra, limit)).is_none());
        }
    }

    /// #600: the file reader is the one taken for a graph file of the plain shape, and builds the very columns the text reader builds.
    #[test]
    fn a_graph_file_is_read_into_the_columns_the_text_reader_builds() {
        let text = text(json!({}), 10);
        let request: serde_json::Value = serde_json::from_str(&text).unwrap();
        let graph: arqlet_model::Graph = serde_json::from_value(request["graph"].clone()).unwrap();
        let bytes = arqlet_model::binary::encode_graph(&graph).unwrap();
        let limits = arqlet_model::binary::DecodeLimits::default();
        let (from_text, ..) = super::defer_import_streamed(&text).expect("streamed");
        let (from_file, initial, whole) =
            super::defer_import_file(&bytes, &limits, 10).expect("read from the file");
        assert_eq!((initial.limit, whole.1), (10, 30));
        assert_eq!(
            from_file.compact_whole.as_ref().unwrap().lists(),
            from_text.compact_whole.as_ref().unwrap().lists()
        );
        // The bound, and a file the flat path decides (cut, or an open end), are left to it.
        assert!(super::defer_import_file(&bytes, &limits, 30).is_none());
        assert!(super::defer_import_file(&bytes, &limits, 0).is_none());
        assert!(super::defer_import_file(&bytes[..bytes.len() - 8], &limits, 10).is_none());
        let mut open = graph.clone();
        open.edges = open
            .edges
            .iter()
            .cloned()
            .enumerate()
            .map(|(i, mut e)| {
                if i == 2 {
                    e.target = None;
                }
                e
            })
            .collect::<Vec<_>>()
            .into();
        let bytes = arqlet_model::binary::encode_graph(&open).unwrap();
        assert!(super::defer_import_file(&bytes, &limits, 10).is_none());
    }
}
