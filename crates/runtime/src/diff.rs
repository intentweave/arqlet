//! Provisional (#277, part of #276): the operation `diff`. A host that keeps its graph in a database and can only reload a
//! whole revision has no deltas. `diff` compares a new revision of the source graph (and, in a session, of the properties)
//! with the one the view holds, by id, and derives the `patch` (and `payload`) that leads from one to the other. It returns
//! them, and with `apply: true` applies them through the patch path, so a small change of the revision costs a small patch
//! (the incremental structure of #260, the local layout of `incrementalPatch`) and the layout stays continuous.
//!
//! What a patch can say, and so what maps:
//! - nodes (kind, label, parent, shape) and edges (kind, ends, weight): added, removed, changed. A changed node or edge is
//!   a `changeNodes` / `changeEdges` entry with the fields that differ (#292): it keeps its place, its subtree and its edges,
//!   so nothing is written again (`rewritten` is 0). The changes apply first, so a node below a removed container that the
//!   new revision keeps is moved out of it before the removal takes the container, and an edge at a removed node that the
//!   new revision keeps is given its new ends first.
//! - memberships (dimensions and groups): removed and added by dimension, as far as the result equals the new revision.
//! - properties: the `payload` delta (`set`, `unset`) of the new properties against the session's content.
//!
//! What it does not say: ports, edge ports, buses, and the graph-level direction, strategy and routing constraints. A
//! revision that differs there (beyond what removals do on their own: a removed node's ports and a removed edge's bindings
//! go with them) is **not expressible**: the answer says why (`expressible: false`, `reasons`), applies nothing, and the host
//! imports the revision again. Extending the patch format for them is left to a decision (see ADR 0023 addendum).
//!
//! Order, for a deterministic patch: changes and removals follow the earlier graph's order, additions the new revision's. The
//! graph after the patch lists the surviving nodes and edges in their earlier order and the added ones after them, so it
//! equals the new revision as a set (by id and content), not as a list; the layout is the one the patch path gives.
use crate::content::{Content, VIRTUAL_KEYS};
use arqlet_model::ids::IdIndex;
use arqlet_model::{validate, Graph, GraphPatch, MembershipRemoval, Memberships};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;

/// What the diff of two graphs found.
#[derive(Debug, Default)]
pub struct GraphDiff {
    /// The patch: applying it to the earlier graph gives the new revision (when `reasons` is empty).
    pub patch: GraphPatch,
    /// Why the difference cannot be said as a patch (empty when it can).
    pub reasons: Vec<String>,
    pub nodes_added: usize,
    pub nodes_removed: usize,
    pub nodes_changed: usize,
    pub edges_added: usize,
    pub edges_removed: usize,
    pub edges_changed: usize,
    /// Nodes and edges the patch writes again only because a removal took them with a changed node. Always 0 since the patch
    /// changes in place (#292); kept so the answer's shape stays.
    pub rewritten_nodes: usize,
    pub rewritten_edges: usize,
    pub memberships_changed: bool,
}

impl GraphDiff {
    pub fn expressible(&self) -> bool {
        self.reasons.is_empty()
    }

    /// Whether the revision equals the earlier graph (nothing to say).
    pub fn is_empty(&self) -> bool {
        self.reasons.is_empty() && self.patch.is_empty()
    }
}

/// Whether the cached parent of `at` (and so the node) lies below a node the patch removes: memoized walk up the parents.
fn mark_cut(parent: &[Option<usize>], removes: &[bool]) -> Vec<bool> {
    // 0: not known, 1: cut, 2: not cut. A parent chain ends at a root; `validate` rules out cycles.
    let mut state = vec![0u8; parent.len()];
    let mut path: Vec<usize> = Vec::new();
    for start in 0..parent.len() {
        if state[start] != 0 {
            continue;
        }
        path.clear();
        let mut at = Some(start);
        let mut verdict = 2u8;
        while let Some(i) = at {
            if state[i] != 0 {
                verdict = state[i];
                break;
            }
            path.push(i);
            if removes[i] {
                verdict = 1;
                break;
            }
            at = parent[i];
        }
        // A node below a cut one is cut itself; the nodes on the path inherit the verdict of what they hang from.
        // (A removed node's own entry is 1, and every node below it on the path.)
        for &i in path.iter().rev() {
            if removes[i] {
                verdict = 1;
            }
            state[i] = verdict;
        }
    }
    state.iter().map(|s| *s == 1).collect()
}

/// The patch from `old` (the graph the view holds as its source) to `new` (a new revision, its unresolved edges already left
/// out). `new` must be valid (`validate`); the diff does not check it.
pub fn diff_graphs(old: &Graph, new: &Graph) -> GraphDiff {
    let mut diff = GraphDiff::default();
    // Interned tables (#262): ids are unique in a validated graph; both graphs are validated.
    let old_at = IdIndex::first(old.nodes.iter().map(|n| n.id.as_str()));
    let new_at = IdIndex::first(new.nodes.iter().map(|n| n.id.as_str()));
    // Nodes the patch removes by name: gone from the new revision. A node that stays is changed in place.
    let mut removes = vec![false; old.nodes.len()];
    let mut node_changes: Vec<arqlet_model::NodeChange> = Vec::new();
    for (i, n) in old.nodes.iter().enumerate() {
        match new_at.get(&n.id) {
            None => {
                removes[i] = true;
                diff.nodes_removed += 1;
            }
            Some(j) => {
                let m = &new.nodes[j];
                if n.kind != m.kind
                    || n.label != m.label
                    || n.parent_id != m.parent_id
                    || n.shape != m.shape
                {
                    diff.nodes_changed += 1;
                    node_changes.push(arqlet_model::NodeChange {
                        id: n.id.clone(),
                        kind: (n.kind != m.kind).then(|| m.kind.clone()),
                        label: (n.label != m.label).then(|| m.label.clone()),
                        shape: (n.shape != m.shape).then_some(m.shape),
                        parent_id: (n.parent_id != m.parent_id).then(|| m.parent_id.clone()),
                    });
                }
            }
        }
    }
    diff.patch.change_nodes = node_changes;
    // The parents after the changes (a node that stays takes its new parent; one the new revision adds is not in the earlier
    // graph, so the walk ends there): a removal takes what hangs below the removed nodes in that tree.
    let parent: Vec<Option<usize>> = old
        .nodes
        .iter()
        .map(|n| {
            let parent_id = new_at.get(&n.id).map_or(n.parent_id.as_deref(), |j| {
                new.nodes[j].parent_id.as_deref()
            });
            parent_id.and_then(|p| old_at.get(p))
        })
        .collect();
    // Nodes taken by a removal: the named ones and everything below them.
    let cut = mark_cut(&parent, &removes);
    for (i, n) in old.nodes.iter().enumerate() {
        // A topmost removal names itself; what hangs below it goes with it.
        if removes[i] && !parent[i].is_some_and(|p| cut[p]) {
            diff.patch.remove_nodes.push(n.id.clone());
        }
    }
    for n in new.nodes.iter() {
        if old_at.get(&n.id).is_none() {
            diff.nodes_added += 1;
            diff.patch.nodes.push(n.clone());
        }
    }
    // Edges: the ones at a removed node go with it; a changed edge is changed in place, with the fields that differ.
    let old_edge = IdIndex::first(old.edges.iter().map(|e| e.id.as_str()));
    let new_edge = IdIndex::first(new.edges.iter().map(|e| e.id.as_str()));
    let end_cut = |id: &str| old_at.get(id).is_some_and(|i| cut[i]);
    let taken: Vec<bool> = old
        .edges
        .iter()
        .map(|e| end_cut(&e.source) || e.target.as_deref().is_some_and(end_cut))
        .collect();
    let mut ends_changed: Vec<usize> = Vec::new();
    for (i, e) in old.edges.iter().enumerate() {
        match new_edge.get(&e.id) {
            None => {
                diff.edges_removed += 1;
                if !taken[i] {
                    diff.patch.remove_edges.push(e.id.clone());
                }
            }
            Some(j) => {
                let f = &new.edges[j];
                let ends = e.source != f.source || e.target != f.target;
                if e.kind != f.kind || ends || e.count() != f.count() {
                    diff.edges_changed += 1;
                    if ends {
                        ends_changed.push(i);
                    }
                    diff.patch.change_edges.push(arqlet_model::EdgeChange {
                        id: e.id.clone(),
                        kind: (e.kind != f.kind).then(|| f.kind.clone()),
                        // An edge that changes takes the weight as the revision writes it (an explicit 1 stays one).
                        weight: (e.weight != f.weight).then_some(f.weight),
                        source: (e.source != f.source).then(|| f.source.clone()),
                        target: if e.target != f.target {
                            f.target.clone()
                        } else {
                            None
                        },
                    });
                }
            }
        }
    }
    for f in new.edges.iter() {
        if old_edge.get(&f.id).is_none() {
            diff.edges_added += 1;
            diff.patch.edges.push(f.clone());
        }
    }
    // The ports and buses the old graph keeps after the changes (the rule of `changeEdges`: what hangs on an end that
    // changed goes where it no longer fits). The comparison below is against that.
    let scratch;
    let (old_edge_ports, old_buses): (&[arqlet_model::EdgePorts], &[arqlet_model::Bus]) =
        if !ends_changed.is_empty() && (!old.edge_ports.is_empty() || !old.buses.is_empty()) {
            let mut graph = old.clone();
            for &i in &ends_changed {
                if let Some(j) = new_edge.get(&old.edges[i].id) {
                    graph.edges[i].source = new.edges[j].source.clone();
                    graph.edges[i].target = new.edges[j].target.clone();
                }
            }
            let changed: std::collections::BTreeSet<&str> = ends_changed
                .iter()
                .map(|&i| old.edges[i].id.as_str())
                .collect();
            crate::patch::keep_what_hangs_on_changed_ends(&mut graph, &changed);
            scratch = graph;
            (&scratch.edge_ports, &scratch.buses)
        } else {
            (&old.edge_ports, &old.buses)
        };
    // What hangs on nodes and edges besides them, and what the patch cannot carry.
    let kept_edge = |id: &str| new_edge.contains(id);
    let kept_node = |id: &str| new_at.contains(id);
    if !same_list(
        old.ports
            .iter()
            .filter(|p| !old_at.get(&p.node_id).is_some_and(|i| cut[i])),
        &new.ports,
    ) {
        diff.reasons
            .push("ports differ (the patch carries none)".into());
    }
    if !same_list(
        old_edge_ports.iter().filter(|b| kept_edge(&b.edge_id)),
        &new.edge_ports,
    ) {
        diff.reasons
            .push("edge ports differ (the patch carries none)".into());
    }
    let buses_after: Vec<arqlet_model::Bus> = old_buses
        .iter()
        .map(|b| {
            let mut b = b.clone();
            b.edges.retain(|e| kept_edge(e));
            b.taps.retain(|t| kept_node(&t.node));
            b
        })
        .filter(|b| !b.edges.is_empty() || !b.taps.is_empty())
        .collect();
    if buses_after != new.buses {
        diff.reasons
            .push("buses differ (the patch carries none)".into());
    }
    if old.default_direction != new.default_direction
        || old.container_directions != new.container_directions
        || old.default_strategy != new.default_strategy
        || old.container_strategies != new.container_strategies
        || old.default_routing != new.default_routing
        || old.container_routing != new.container_routing
    {
        diff.reasons.push(
            "direction, strategy or routing constraints differ (the patch carries none)".into(),
        );
    }
    if old.memberships != new.memberships {
        match memberships_patch(&old.memberships, &new.memberships) {
            Some((added, removed)) => {
                diff.memberships_changed = true;
                diff.patch.memberships = added;
                diff.patch.remove_memberships = removed;
            }
            None => diff.reasons.push(
                "memberships differ in a way the patch cannot say (the order of dimensions)".into(),
            ),
        }
    }
    diff
}

fn same_list<'a, T: PartialEq + 'a>(
    expected: impl Iterator<Item = &'a T>,
    actual: &'a [T],
) -> bool {
    let mut actual = actual.iter();
    for e in expected {
        if actual.next() != Some(e) {
            return false;
        }
    }
    actual.next().is_none()
}

/// The membership changes that lead from `old` to `new`: dimensions that differ are removed and added whole. `None` when
/// the patch would not give `new` (it appends dimensions, so a different order cannot be said).
fn memberships_patch(
    old: &Memberships,
    new: &Memberships,
) -> Option<(Option<Memberships>, Vec<MembershipRemoval>)> {
    let mut removed = Vec::new();
    let mut added = Memberships::default();
    for d in &old.dimensions {
        if !new.dimensions.contains(d) {
            removed.push(MembershipRemoval {
                dimension: d.id.clone(),
                group: None,
            });
        }
    }
    for d in &new.dimensions {
        if !old.dimensions.contains(d) {
            added.dimensions.push(d.clone());
        }
    }
    let patch = GraphPatch {
        memberships: (!added.dimensions.is_empty()).then(|| added.clone()),
        remove_memberships: removed.clone(),
        ..GraphPatch::default()
    };
    let result = crate::patch::patched_memberships(old, &patch).ok()?;
    (result == *new).then_some((patch.memberships, removed))
}

/// The `payload` that leads from `old` to the complete properties `new` (`nodes` and `edges`, id → key → value): what is
/// set (new or changed values) and what is unset (keys the new properties no longer have). `None` when they are equal.
pub fn diff_content(old: &Content, new: &Content) -> Option<Value> {
    let mut set = Map::new();
    let mut unset = Map::new();
    for (part, before, after) in [
        ("nodes", old.side(true), new.side(true)),
        ("edges", old.side(false), new.side(false)),
    ] {
        let mut s = Map::new();
        let mut u = Map::new();
        // One row at a time, from the columns (no table of the whole content is built).
        for id in after.sorted_ids() {
            let properties = after.get(id).unwrap_or_default();
            let was = before.get(id);
            let mut changed = Map::new();
            for (key, value) in &properties {
                if was.as_ref().and_then(|w| w.get(key)) != Some(value) {
                    changed.insert(key.clone(), value.clone());
                }
            }
            if !changed.is_empty() {
                s.insert(id.to_string(), Value::Object(changed));
            }
        }
        for id in before.sorted_ids() {
            let properties = before.get(id).unwrap_or_default();
            let now = after.get(id);
            let gone: Vec<Value> = properties
                .keys()
                .filter(|k| !now.as_ref().is_some_and(|n| n.contains_key(*k)))
                .map(|k| json!(k))
                .collect();
            if !gone.is_empty() {
                u.insert(id.to_string(), Value::Array(gone));
            }
        }
        if !s.is_empty() {
            set.insert(part.into(), Value::Object(s));
        }
        if !u.is_empty() {
            unset.insert(part.into(), Value::Object(u));
        }
    }
    let mut payload = Map::new();
    if !set.is_empty() {
        payload.insert("set".into(), Value::Object(set));
    }
    if !unset.is_empty() {
        payload.insert("unset".into(), Value::Object(unset));
    }
    (!payload.is_empty()).then_some(Value::Object(payload))
}

/// The complete properties a request brings (`nodes`, `edges`: id → key → value); the model's own keys are refused, as a
/// `payload` refuses them. A table that is absent (or null) is *unchanged*: it stays as `old` has it; a table that is
/// present is complete, so what it leaves out is unset.
pub fn properties_of(v: &Value, old: &Content) -> Result<Content, String> {
    let table = |part: &str| -> Result<Option<crate::content::Properties>, String> {
        match v.get(part) {
            None | Some(Value::Null) => Ok(None),
            Some(t) => {
                let table: crate::content::Properties = serde_json::from_value(t.clone())
                    .map_err(|e| format!("diff payload.{part} must map ids to properties: {e}"))?;
                for (id, properties) in &table {
                    if let Some(key) = VIRTUAL_KEYS
                        .iter()
                        .find(|key| properties.contains_key(**key))
                    {
                        return Err(crate::content::reserved_key_error(key, id));
                    }
                }
                Ok(Some(
                    table
                        .into_iter()
                        .filter(|(_, p)| !p.is_empty())
                        .collect::<BTreeMap<_, _>>(),
                ))
            }
        }
    };
    let (nodes, edges) = (table("nodes")?, table("edges")?);
    Ok(old.with_tables(nodes.as_ref(), edges.as_ref()))
}

/// Why a snapshot's source graph cannot be compared with a revision of the whole graph: the import's selection dropped nodes
/// (a `limit` or a budget), so the source graph is only the selection. `None` when it can.
pub fn bounded_reason(snapshot: &arqlet_model::Snapshot) -> Option<String> {
    // Provisional (#349): a bounded import that kept its whole graph compares against it.
    snapshot.source_bounded.filter(|_| snapshot.full_graph.is_none()).map(|whole| {
        format!(
            "bounded import: the source graph is the selection of the {whole} nodes imported, not the whole graph; \
             import the revision again, or diff against a session that holds the full graph"
        )
    })
}

/// The expectations a request names against what the session holds, all of them, whatever the diff finds: a stale one is
/// refused before anything is compared or applied. `sequence` is the change log's number (a session; `None` without one).
pub fn check_expected(
    v: &Value,
    snapshot: &arqlet_model::Snapshot,
    sequence: Option<u64>,
    content_revision: Option<u64>,
) -> Result<(), String> {
    let named = |key: &str| v.get(key).filter(|x| !x.is_null());
    if let Some(x) = named("expectedRevision") {
        if x.as_u64() != Some(snapshot.revision) {
            return Err("Stale edit revision".into());
        }
    }
    if let Some(x) = named("expectedLayoutVersion") {
        if x.as_u64() != Some(snapshot.layout_version) {
            return Err("Stale edit revision".into());
        }
    }
    if let (Some(x), Some(now)) = (named("expectedSequence"), sequence) {
        if x.as_u64() != Some(now) {
            return Err(format!(
                "Stale change: expected sequence {x}, the log is at {now}"
            ));
        }
    }
    if let (Some(x), Some(now)) = (named("expectedContentRevision"), content_revision) {
        if x.as_u64() != Some(now) {
            return Err(format!(
                "Stale content: expected revision {x}, the content is at {now}"
            ));
        }
    }
    Ok(())
}

/// A new revision as the view would hold it: read, its unresolved edges left out (counted), and validated.
pub fn revision_of(v: &Value) -> Result<(Graph, usize), String> {
    let graph = <Graph as serde::Deserialize>::deserialize(v)
        .map_err(|e| format!("diff graph must be a graph as import takes it: {e}"))?;
    resolved_revision(graph)
}

/// `revision_of` for a graph already read.
pub fn resolved_revision(mut graph: Graph) -> Result<(Graph, usize), String> {
    // As the import prepares a graph: a bus with taps is a shared medium whatever its edges hold (#145).
    graph.taps_as_media();
    validate(&graph)?;
    let omitted = graph.edges.iter().filter(|e| e.target.is_none()).count();
    crate::resolved_source(&mut graph);
    Ok((graph, omitted))
}

/// The answer's description of a diff (without the patch and the payload themselves).
pub fn describe(diff: &GraphDiff, payload: Option<&Value>) -> Value {
    let count = |part: &str, how: &str| -> usize {
        payload
            .and_then(|p| p.get(how))
            .and_then(|s| s.get(part))
            .and_then(Value::as_object)
            .map_or(0, |m| m.len())
    };
    json!({
        "expressible": diff.expressible(),
        "reasons": diff.reasons,
        "empty": diff.is_empty() && payload.is_none(),
        "nodes": {"added": diff.nodes_added, "removed": diff.nodes_removed, "changed": diff.nodes_changed,
            "rewritten": diff.rewritten_nodes},
        "edges": {"added": diff.edges_added, "removed": diff.edges_removed, "changed": diff.edges_changed,
            "rewritten": diff.rewritten_edges},
        "memberships": diff.memberships_changed,
        "properties": {"nodesSet": count("nodes", "set"), "edgesSet": count("edges", "set"),
            "nodesUnset": count("nodes", "unset"), "edgesUnset": count("edges", "unset")},
    })
}

/// `diff` on a snapshot, without a session (`dispatch`): `snapshot`, `graph` (the new revision), optional `apply`. The
/// properties live in a session, so a `payload` is refused here. With `apply` and an expressible change the answer carries
/// the `snapshot` after the patch (the revision and layout version advance, stale ones are refused as for `patch`).
pub fn diff_response(v: &Value) -> Value {
    run(v).unwrap_or_else(|error| json!({"ok": false, "error": error}))
}

fn run(v: &Value) -> Result<Value, String> {
    use arqlet_model::Snapshot;
    if v.get("payload").is_some_and(|p| !p.is_null()) {
        return Err(
            "diff with a payload needs a resident session (the properties are kept by the session)"
                .into(),
        );
    }
    let snapshot: Snapshot =
        serde_json::from_value(v["snapshot"].clone()).map_err(|e| e.to_string())?;
    check_expected(v, &snapshot, None, None)?;
    let (new, omitted) = revision_of(&v["graph"])?;
    let mut diff = compare(&snapshot, &new, omitted);
    let mut answer = json!({"ok": true, "patch": diff.patch, "omittedUnresolvedEdges": omitted,
        "applied": false});
    merge(&mut answer, describe(&diff, None));
    if v.get("apply").and_then(Value::as_bool) == Some(true) && diff.expressible() {
        if diff.patch.is_empty() {
            return Ok(answer);
        }
        let patch = std::mem::take(&mut diff.patch);
        let next = crate::patch::patch_snapshot(
            &snapshot,
            snapshot.revision,
            snapshot.layout_version,
            &patch,
        )?;
        answer["applied"] = json!(true);
        answer["snapshot"] = serde_json::to_value(&next).map_err(|e| e.to_string())?;
    }
    Ok(answer)
}

/// The diff of a revision against the snapshot's source graph: not expressible for a bounded import; otherwise the patch,
/// which also carries the count of edges left out when it differs from the snapshot's.
pub fn compare(snapshot: &arqlet_model::Snapshot, new: &Graph, omitted: usize) -> GraphDiff {
    if let Some(reason) = bounded_reason(snapshot) {
        return GraphDiff {
            reasons: vec![reason],
            ..GraphDiff::default()
        };
    }
    let old = snapshot.whole_graph();
    let mut diff = diff_graphs(old, new);
    if omitted != snapshot.omitted_unresolved_edges {
        diff.patch.omitted_unresolved_edges = Some(omitted);
    }
    diff
}

/// Adds the fields of `extra` (an object) to `answer`.
pub fn merge(answer: &mut Value, extra: Value) {
    if let (Some(a), Value::Object(e)) = (answer.as_object_mut(), extra) {
        a.extend(e);
    }
}
