//! Provisional (#277, part of #276): the operation `diff`. A host that keeps its graph in a database and can only reload a
//! whole revision has no deltas. `diff` compares a new revision of the source graph (and, in a session, of the properties)
//! with the one the view holds, by id, and derives the `patch` (and `payload`) that leads from one to the other. It returns
//! them, and with `apply: true` applies them through the patch path, so a small change of the revision costs a small patch
//! (the incremental structure of #260, the local layout of `incrementalPatch`) and the layout stays continuous.
//!
//! What a patch can say, and so what maps:
//! - nodes (kind, label, parent, shape) and edges (kind, ends, weight): added, removed, changed. The patch has no "change":
//!   a changed node is removed and added again, and a removal takes what a node holds and the edges at it, so the diff adds
//!   those again from the new revision (a change of a leaf costs two nodes and its edges; a change of a container its whole
//!   subtree). A changed edge is removed and added.
//! - memberships (dimensions and groups): removed and added by dimension, as far as the result equals the new revision.
//! - properties: the `payload` delta (`set`, `unset`) of the new properties against the session's content.
//!
//! What it does not say: ports, edge ports, buses, and the graph-level direction, strategy and routing constraints. A
//! revision that differs there (beyond what removals do on their own: a removed node's ports and a removed edge's bindings
//! go with them) is **not expressible**: the answer says why (`expressible: false`, `reasons`), applies nothing, and the host
//! imports the revision again. Extending the patch format for them is left to a decision (see ADR 0023 addendum).
//!
//! Order, for a deterministic patch: additions follow the new revision's order, removals the earlier graph's order. The
//! graph after the patch lists the surviving nodes and edges in their earlier order and the added ones after them, so it
//! equals the new revision as a set (by id and content), not as a list; the layout is the one the patch path gives.
use crate::content::{Content, VIRTUAL_KEYS};
use arqlet_model::{validate, Graph, GraphPatch, MembershipRemoval, Memberships};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap};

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
    /// Nodes and edges the patch writes again only because a removal took them with a changed node.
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
    let old_at: HashMap<&str, usize> = old
        .nodes
        .iter()
        .enumerate()
        .map(|(i, n)| (n.id.as_str(), i))
        .collect();
    let new_at: HashMap<&str, usize> = new
        .nodes
        .iter()
        .enumerate()
        .map(|(i, n)| (n.id.as_str(), i))
        .collect();
    // Nodes the patch removes by name: gone from the new revision, or changed (remove and add again).
    let mut removes = vec![false; old.nodes.len()];
    let mut changed = vec![false; old.nodes.len()];
    for (i, n) in old.nodes.iter().enumerate() {
        match new_at.get(n.id.as_str()) {
            None => {
                removes[i] = true;
                diff.nodes_removed += 1;
            }
            Some(&j) => {
                let m = &new.nodes[j];
                if n.kind != m.kind
                    || n.label != m.label
                    || n.parent_id != m.parent_id
                    || n.shape != m.shape
                {
                    removes[i] = true;
                    changed[i] = true;
                    diff.nodes_changed += 1;
                }
            }
        }
    }
    let parent: Vec<Option<usize>> = old
        .nodes
        .iter()
        .map(|n| n.parent_id.as_deref().and_then(|p| old_at.get(p).copied()))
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
        match old_at.get(n.id.as_str()) {
            None => {
                diff.nodes_added += 1;
                diff.patch.nodes.push(n.clone());
            }
            Some(&i) if cut[i] => {
                if !changed[i] {
                    diff.rewritten_nodes += 1;
                }
                diff.patch.nodes.push(n.clone());
            }
            Some(_) => {}
        }
    }
    // Edges: the ones at a removed node go with it; a changed edge is removed and added.
    let old_edge: HashMap<&str, usize> = old
        .edges
        .iter()
        .enumerate()
        .map(|(i, e)| (e.id.as_str(), i))
        .collect();
    let new_edge: HashMap<&str, usize> = new
        .edges
        .iter()
        .enumerate()
        .map(|(i, e)| (e.id.as_str(), i))
        .collect();
    let end_cut = |id: &str| old_at.get(id).is_some_and(|&i| cut[i]);
    let taken: Vec<bool> = old
        .edges
        .iter()
        .map(|e| end_cut(&e.source) || e.target.as_deref().is_some_and(end_cut))
        .collect();
    for (i, e) in old.edges.iter().enumerate() {
        match new_edge.get(e.id.as_str()) {
            None => {
                diff.edges_removed += 1;
                if !taken[i] {
                    diff.patch.remove_edges.push(e.id.clone());
                }
            }
            Some(&j) => {
                let f = &new.edges[j];
                if e.kind != f.kind
                    || e.source != f.source
                    || e.target != f.target
                    || e.weight != f.weight
                {
                    diff.edges_changed += 1;
                    if !taken[i] {
                        diff.patch.remove_edges.push(e.id.clone());
                    }
                }
            }
        }
    }
    for f in new.edges.iter() {
        match old_edge.get(f.id.as_str()) {
            None => {
                diff.edges_added += 1;
                diff.patch.edges.push(f.clone());
            }
            Some(&i) => {
                let e = &old.edges[i];
                let differs = e.kind != f.kind
                    || e.source != f.source
                    || e.target != f.target
                    || e.weight != f.weight;
                if differs {
                    diff.patch.edges.push(f.clone());
                } else if taken[i] {
                    diff.rewritten_edges += 1;
                    diff.patch.edges.push(f.clone());
                }
            }
        }
    }
    // What hangs on nodes and edges besides them, and what the patch cannot carry.
    let kept_edge = |id: &str| new_edge.contains_key(id);
    let kept_node = |id: &str| new_at.contains_key(id);
    if !same_list(
        old.ports
            .iter()
            .filter(|p| !old_at.get(p.node_id.as_str()).is_some_and(|&i| cut[i])),
        &new.ports,
    ) {
        diff.reasons
            .push("ports differ (the patch carries none)".into());
    }
    if !same_list(
        old.edge_ports.iter().filter(|b| kept_edge(&b.edge_id)),
        &new.edge_ports,
    ) {
        diff.reasons
            .push("edge ports differ (the patch carries none)".into());
    }
    let buses_after: Vec<arqlet_model::Bus> = old
        .buses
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
        ("nodes", &old.nodes, &new.nodes),
        ("edges", &old.edges, &new.edges),
    ] {
        let mut s = Map::new();
        let mut u = Map::new();
        for (id, properties) in after {
            let was = before.get(id);
            let mut changed = Map::new();
            for (key, value) in properties {
                if was.and_then(|w| w.get(key)) != Some(value) {
                    changed.insert(key.clone(), value.clone());
                }
            }
            if !changed.is_empty() {
                s.insert(id.clone(), Value::Object(changed));
            }
        }
        for (id, properties) in before {
            let now = after.get(id);
            let gone: Vec<Value> = properties
                .keys()
                .filter(|k| !now.is_some_and(|n| n.contains_key(*k)))
                .map(|k| json!(k))
                .collect();
            if !gone.is_empty() {
                u.insert(id.clone(), Value::Array(gone));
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
/// `payload` refuses them.
pub fn properties_of(v: &Value) -> Result<Content, String> {
    let table = |part: &str| -> Result<crate::content::Properties, String> {
        match v.get(part) {
            None | Some(Value::Null) => Ok(Default::default()),
            Some(t) => {
                let table: crate::content::Properties = serde_json::from_value(t.clone())
                    .map_err(|e| format!("diff payload.{part} must map ids to properties: {e}"))?;
                for (id, properties) in &table {
                    if let Some(key) = VIRTUAL_KEYS
                        .iter()
                        .find(|key| properties.contains_key(**key))
                    {
                        return Err(format!(
                            "payload key {key} is a property of the model itself (on {id}); use another name"
                        ));
                    }
                }
                Ok(table
                    .into_iter()
                    .filter(|(_, p)| !p.is_empty())
                    .collect::<BTreeMap<_, _>>())
            }
        }
    };
    Ok(Content {
        revision: 0,
        nodes: table("nodes")?,
        edges: table("edges")?,
    })
}

/// A new revision as the view would hold it: read, its unresolved edges left out (counted), and validated.
pub fn revision_of(v: &Value) -> Result<(Graph, usize), String> {
    let graph = <Graph as serde::Deserialize>::deserialize(v)
        .map_err(|e| format!("diff graph must be a graph as import takes it: {e}"))?;
    resolved_revision(graph)
}

/// `revision_of` for a graph already read.
pub fn resolved_revision(mut graph: Graph) -> Result<(Graph, usize), String> {
    let omitted = graph.edges.iter().filter(|e| e.target.is_none()).count();
    crate::resolved_source(&mut graph);
    validate(&graph)?;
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
    let (new, omitted) = revision_of(&v["graph"])?;
    let old = snapshot.source_graph.as_deref().unwrap_or(&snapshot.graph);
    let diff = diff_graphs(old, &new);
    let mut answer = json!({"ok": true, "patch": diff.patch, "omittedUnresolvedEdges": omitted,
        "applied": false});
    merge(&mut answer, describe(&diff, None));
    if v.get("apply").and_then(Value::as_bool) == Some(true) && diff.expressible() {
        if diff.patch.is_empty() {
            return Ok(answer);
        }
        let revision = |key: &str, now: u64| v.get(key).and_then(Value::as_u64).unwrap_or(now);
        let mut next = crate::patch::patch_snapshot(
            &snapshot,
            revision("expectedRevision", snapshot.revision),
            revision("expectedLayoutVersion", snapshot.layout_version),
            &diff.patch,
        )?;
        next.omitted_unresolved_edges = omitted;
        answer["applied"] = json!(true);
        answer["snapshot"] = serde_json::to_value(&next).map_err(|e| e.to_string())?;
    }
    Ok(answer)
}

/// Adds the fields of `extra` (an object) to `answer`.
pub fn merge(answer: &mut Value, extra: Value) {
    if let (Some(a), Value::Object(e)) = (answer.as_object_mut(), extra) {
        a.extend(e);
    }
}
