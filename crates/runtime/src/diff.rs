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

/// Provisional (#354): which row of one list of ids is which row of another, by id. A revision of a graph usually lists its
/// rows in the order the earlier one did, with a few removed, added or changed, so the two lists are walked side by side and
/// compared as strings; only the rows that do not line up (a removal, an addition, a row that moved) go through a hash table,
/// and nothing at all is allocated when the lists are the same. The result is what a lookup by id gives (ids are unique in a
/// validated graph and both graphs are), whatever the order of the rows.
struct Align {
    /// `None`: the lists are the same, row for row. Otherwise the row of the new list for each row of the old one.
    map: Option<(Vec<u32>, Vec<bool>)>,
}

const NONE: u32 = u32::MAX;
/// How far ahead on either side `Align` looks for the row that lines up again after a removal or an addition.
const LOOKAHEAD: usize = 8;

impl Align {
    fn new<'a>(
        old_len: usize,
        old_id: impl Fn(usize) -> &'a str,
        new_len: usize,
        new_id: impl Fn(usize) -> &'a str,
    ) -> Align {
        let shared = old_len.min(new_len);
        let mut same = 0;
        while same < shared && old_id(same) == new_id(same) {
            same += 1;
        }
        if same == old_len && same == new_len {
            return Align { map: None };
        }
        let mut of_old = vec![NONE; old_len];
        let mut matched = vec![false; new_len];
        for k in 0..same {
            of_old[k] = k as u32;
            matched[k] = true;
        }
        // Rows passed over on one side that the other side may still show: id -> position.
        let mut waiting_old: std::collections::HashMap<&str, usize> = Default::default();
        let mut waiting_new: std::collections::HashMap<&str, usize> = Default::default();
        let (mut i, mut j) = (same, same);
        while i < old_len || j < new_len {
            if i < old_len && j < new_len && old_id(i) == new_id(j) {
                of_old[i] = j as u32;
                matched[j] = true;
                i += 1;
                j += 1;
                continue;
            }
            if j < new_len && !waiting_old.is_empty() {
                if let Some(at) = waiting_old.remove(new_id(j)) {
                    of_old[at] = j as u32;
                    matched[j] = true;
                    j += 1;
                    continue;
                }
            }
            if i < old_len && !waiting_new.is_empty() {
                if let Some(at) = waiting_new.remove(old_id(i)) {
                    of_old[i] = at as u32;
                    matched[at] = true;
                    i += 1;
                    continue;
                }
            }
            if i < old_len && j < new_len {
                // A few rows removed or added: the rows of the other side line up again a little further on.
                let mut skipped = false;
                for d in 1..=LOOKAHEAD {
                    if i + d < old_len && old_id(i + d) == new_id(j) {
                        for k in i..i + d {
                            match waiting_new.remove(old_id(k)) {
                                Some(at) => {
                                    of_old[k] = at as u32;
                                    matched[at] = true;
                                }
                                None => {
                                    waiting_old.insert(old_id(k), k);
                                }
                            }
                        }
                        i += d;
                        skipped = true;
                        break;
                    }
                    if j + d < new_len && old_id(i) == new_id(j + d) {
                        for k in j..j + d {
                            match waiting_old.remove(new_id(k)) {
                                Some(at) => {
                                    of_old[at] = k as u32;
                                    matched[k] = true;
                                }
                                None => {
                                    waiting_new.insert(new_id(k), k);
                                }
                            }
                        }
                        j += d;
                        skipped = true;
                        break;
                    }
                }
                if skipped {
                    continue;
                }
            }
            if i < old_len {
                waiting_old.insert(old_id(i), i);
                i += 1;
            }
            if j < new_len {
                // A row of the old list passed over just above may be this one.
                match waiting_old.remove(new_id(j)) {
                    Some(at) => {
                        of_old[at] = j as u32;
                        matched[j] = true;
                    }
                    None => {
                        waiting_new.insert(new_id(j), j);
                    }
                }
                j += 1;
            }
        }
        Align {
            map: Some((of_old, matched)),
        }
    }

    /// The row of the new list that is the old list's row `i` (by id).
    fn new_of(&self, i: usize) -> Option<usize> {
        match &self.map {
            None => Some(i),
            Some((of_old, _)) => Some(of_old[i]).filter(|&j| j != NONE).map(|j| j as usize),
        }
    }

    /// Whether the new list's row `j` is also in the old list.
    fn in_old(&self, j: usize) -> bool {
        self.map.as_ref().is_none_or(|(_, matched)| matched[j])
    }
}

/// The patch from `old` (the graph the view holds as its source) to `new` (a new revision, its unresolved edges already left
/// out). `new` must be valid (`validate`); the diff does not check it. Provisional (#354): rows are compared in step
/// (`Align`) instead of through a table of every id, so a revision that changed nothing costs one pass of string compares and
/// allocates nothing; the answers are those of the table-based comparison (`reference::diff_graphs`, the twin test).
pub fn diff_graphs(old: &Graph, new: &Graph) -> GraphDiff {
    let mut diff = GraphDiff::default();
    let nodes = Align::new(
        old.nodes.len(),
        |i| old.nodes[i].id.as_str(),
        new.nodes.len(),
        |j| new.nodes[j].id.as_str(),
    );
    // Tables by id, built only where something asks by an id that is not a row of the list in hand.
    let old_at = std::cell::OnceCell::new();
    let new_at = std::cell::OnceCell::new();
    let old_node = |id: &str| -> Option<usize> {
        old_at
            .get_or_init(|| IdIndex::first(old.nodes.iter().map(|n| n.id.as_str())))
            .get(id)
    };
    let new_node_has = |id: &str| -> bool {
        new_at
            .get_or_init(|| IdIndex::first(new.nodes.iter().map(|n| n.id.as_str())))
            .contains(id)
    };
    // Nodes the patch removes by name: gone from the new revision. A node that stays is changed in place.
    let mut removes: Vec<usize> = Vec::new();
    let mut node_changes: Vec<arqlet_model::NodeChange> = Vec::new();
    for (i, n) in old.nodes.iter().enumerate() {
        match nodes.new_of(i) {
            None => {
                removes.push(i);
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
    // The nodes taken by a removal (the named ones and everything below them), in the tree after the changes: a node that
    // stays takes its new parent; one the new revision adds is not in the earlier graph, so the walk ends there. Without a
    // removal nothing is cut and none of this is built.
    let cut: Option<Vec<bool>> = if removes.is_empty() {
        None
    } else {
        let mut named = vec![false; old.nodes.len()];
        for &i in &removes {
            named[i] = true;
        }
        let parent: Vec<Option<usize>> = old
            .nodes
            .iter()
            .enumerate()
            .map(|(i, n)| {
                let parent_id = nodes.new_of(i).map_or(n.parent_id.as_deref(), |j| {
                    new.nodes[j].parent_id.as_deref()
                });
                parent_id.and_then(|p| old_node(p))
            })
            .collect();
        let cut = mark_cut(&parent, &named);
        for &i in &removes {
            // A topmost removal names itself; what hangs below it goes with it.
            if !parent[i].is_some_and(|p| cut[p]) {
                diff.patch.remove_nodes.push(old.nodes[i].id.clone());
            }
        }
        Some(cut)
    };
    let is_cut = |i: usize| cut.as_ref().is_some_and(|c| c[i]);
    for (j, n) in new.nodes.iter().enumerate() {
        if !nodes.in_old(j) {
            diff.nodes_added += 1;
            diff.patch.nodes.push(n.clone());
        }
    }
    // Edges: the ones at a removed node go with it; a changed edge is changed in place, with the fields that differ.
    let edges = Align::new(
        old.edges.len(),
        |i| old.edges[i].id.as_str(),
        new.edges.len(),
        |j| new.edges[j].id.as_str(),
    );
    let new_edge_at = std::cell::OnceCell::new();
    let new_edge_has = |id: &str| -> bool {
        new_edge_at
            .get_or_init(|| IdIndex::first(new.edges.iter().map(|e| e.id.as_str())))
            .contains(id)
    };
    let end_cut = |id: &str| old_node(id).is_some_and(is_cut);
    let mut ends_changed: Vec<usize> = Vec::new();
    for (i, e) in old.edges.iter().enumerate() {
        match edges.new_of(i) {
            None => {
                diff.edges_removed += 1;
                let taken = cut.is_some()
                    && (end_cut(&e.source) || e.target.as_deref().is_some_and(end_cut));
                if !taken {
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
    for (j, f) in new.edges.iter().enumerate() {
        if !edges.in_old(j) {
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
                if let Some(j) = edges.new_of(i) {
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
    if !same_list(
        old.ports
            .iter()
            .filter(|p| !old_node(&p.node_id).is_some_and(is_cut)),
        &new.ports,
    ) {
        diff.reasons
            .push("ports differ (the patch carries none)".into());
    }
    if !same_list(
        old_edge_ports.iter().filter(|b| new_edge_has(&b.edge_id)),
        &new.edge_ports,
    ) {
        diff.reasons
            .push("edge ports differ (the patch carries none)".into());
    }
    let buses_after: Vec<arqlet_model::Bus> = old_buses
        .iter()
        .map(|b| {
            let mut b = b.clone();
            b.edges.retain(|e| new_edge_has(e));
            b.taps.retain(|t| new_node_has(&t.node));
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

/// Whether the value of `column` at `row` (present) is `value`, as `column.json(row) == Some(value)` says, without building
/// the JSON of the common kinds.
fn cell_is(column: &crate::property_columns::Column, row: usize, value: &Value) -> bool {
    use crate::content::Cell;
    match (column.cell(row), value) {
        (Some(Cell::Str(a)), Value::String(b)) => a == b,
        (Some(Cell::Str(_)), _) => false,
        (Some(Cell::Bool(a)), Value::Bool(b)) => a == *b,
        (Some(Cell::Bool(_)), _) => false,
        (Some(Cell::Int(a)), Value::Number(n)) => n.as_i64() == Some(a),
        (Some(Cell::Int(_)), _) => false,
        (Some(Cell::Json(a)), b) => a == b,
        // Floats (and a row without a value): by the JSON itself.
        _ => column.json(row).as_ref() == Some(value),
    }
}

/// The `payload` that leads from the session's content `old` to the complete properties in the request's `wanted` (the
/// request's `payload`): what `diff_content(old, &properties_of(wanted, old)?)` answers, byte for byte (#354). Provisional.
/// Rows are compared one at a time against the columns, with no table of the new properties and no copy of the old rows;
/// a payload that is not plainly a table of rows of properties (or names a key of the model) takes the general way, which
/// gives the error.
pub fn diff_payload(old: &Content, wanted: &Value) -> Result<Option<Value>, String> {
    match diff_payload_fast(old, wanted) {
        Some(answer) => Ok(answer),
        None => Ok(diff_content(old, &properties_of(wanted, old)?)),
    }
}

/// `diff_payload` for a payload of the plain shape; `None` for any other (the general way answers it).
fn diff_payload_fast(old: &Content, wanted: &Value) -> Option<Option<Value>> {
    let mut set = Map::new();
    let mut unset = Map::new();
    for (part, nodes) in [("nodes", true), ("edges", false)] {
        let before = old.side(nodes);
        let table = match wanted.get(part) {
            // A table that is absent (or null) is unchanged.
            None | Some(Value::Null) => continue,
            Some(Value::Object(t)) => t,
            Some(_) => return None,
        };
        let columns: Vec<(&str, &crate::property_columns::Column)> = before
            .keys()
            .filter_map(|k| Some((k, before.column(k)?)))
            .collect();
        let mut s = Map::new();
        let mut u = Map::new();
        // Rows of the earlier content that a non-empty row of the table covers.
        let mut covered = 0usize;
        for (id, row) in table {
            let Value::Object(row) = row else { return None };
            if VIRTUAL_KEYS.iter().any(|key| row.contains_key(*key)) {
                return None;
            }
            // A row with no property is no row of the new properties.
            if row.is_empty() {
                continue;
            }
            let at = before.row_of(id).filter(|_| before.has(id));
            if let Some(at) = at {
                covered += 1;
                let gone: Vec<Value> = columns
                    .iter()
                    .filter(|(k, c)| c.is_present(at) && !row.contains_key(*k))
                    .map(|(k, _)| json!(k))
                    .collect();
                if !gone.is_empty() {
                    u.insert(id.clone(), Value::Array(gone));
                }
            }
            let mut changed = Map::new();
            for (key, value) in row {
                let same = at.is_some_and(|at| {
                    before
                        .column(key)
                        .is_some_and(|c| c.is_present(at) && cell_is(c, at, value))
                });
                if !same {
                    changed.insert(key.clone(), value.clone());
                }
            }
            if !changed.is_empty() {
                s.insert(id.clone(), Value::Object(changed));
            }
        }
        // Rows the earlier content has that the table lacks (or has as an empty row): all their keys go.
        if covered < before.len() {
            let in_table =
                |id: &str| matches!(table.get(id), Some(Value::Object(r)) if !r.is_empty());
            for id in before.ids().filter(|id| !in_table(id)) {
                let Some(at) = before.row_of(id) else {
                    continue;
                };
                let gone: Vec<Value> = columns
                    .iter()
                    .filter(|(_, c)| c.is_present(at))
                    .map(|(k, _)| json!(k))
                    .collect();
                if !gone.is_empty() {
                    u.insert(id.to_string(), Value::Array(gone));
                }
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
    Some((!payload.is_empty()).then_some(Value::Object(payload)))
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
    snapshot
        .source_bounded
        .filter(|_| snapshot.full_graph.is_none() && snapshot.compact_whole.is_none())
        .map(|whole| {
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

/// The diff of a revision that is the snapshot's own source graph (a `revisionKey` that matches): nothing to say, unless the
/// source graph cannot be compared (a bounded import), as `compare` says.
pub fn compare_same(snapshot: &arqlet_model::Snapshot) -> GraphDiff {
    GraphDiff {
        reasons: bounded_reason(snapshot).into_iter().collect(),
        ..GraphDiff::default()
    }
}

/// Adds the fields of `extra` (an object) to `answer`.
pub fn merge(answer: &mut Value, extra: Value) {
    if let (Some(a), Value::Object(e)) = (answer.as_object_mut(), extra) {
        a.extend(e);
    }
}

#[cfg(test)]
mod twin {
    //! #354: `diff_graphs` (rows compared in step) answers what the table-based comparison before it answered, on random
    //! graphs and random edits of them: removals (with their subtrees), additions, changes, parallel edges, self-loops,
    //! unresolved edges, ports, buses, reordered rows.
    use super::*;
    use serde_json::json;
    use std::collections::BTreeSet;

    const KINDS: [&str; 3] = ["a", "b", "c"];
    const EDGE_KINDS: [&str; 2] = ["x", "y"];

    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
        fn below(&mut self, n: usize) -> usize {
            (self.next() % n.max(1) as u64) as usize
        }
        fn chance(&mut self, percent: usize) -> bool {
            self.below(100) < percent
        }
    }

    /// The table-based comparison as it was before #354 (kept as the twin of `diff_graphs`).
    fn reference_diff_graphs(old: &Graph, new: &Graph) -> GraphDiff {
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
        let cut = super::mark_cut(&parent, &removes);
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
                    "memberships differ in a way the patch cannot say (the order of dimensions)"
                        .into(),
                ),
            }
        }
        diff
    }

    fn graph(value: &Value) -> Option<Graph> {
        let g: Graph = serde_json::from_value(value.clone()).ok()?;
        resolved_revision(g).ok().map(|(g, _)| g)
    }

    fn summary(d: &GraphDiff) -> String {
        format!(
            "{} {:?} {} {} {} {} {} {} {} {}",
            serde_json::to_string(&d.patch).unwrap(),
            d.reasons,
            d.nodes_added,
            d.nodes_removed,
            d.nodes_changed,
            d.edges_added,
            d.edges_removed,
            d.edges_changed,
            d.memberships_changed,
            d.is_empty()
        )
    }

    /// A random graph as JSON: a forest (parents listed anywhere), edges between random nodes (self-loops, parallels,
    /// unresolved ones), some ports and a bus.
    fn random_graph(rng: &mut Rng) -> Value {
        let n = 1 + rng.below(40);
        let mut nodes = Vec::new();
        for i in 0..n {
            let mut node = json!({"id": format!("n{i}"), "kind": KINDS[rng.below(3)], "label": format!("L{}", rng.below(5))});
            if i > 0 && rng.chance(60) {
                node["parentId"] = json!(format!("n{}", rng.below(i)));
            }
            if rng.chance(10) {
                node["shape"] = json!("circle");
            }
            nodes.push(node);
        }
        let mut edges = Vec::new();
        for k in 0..rng.below(80) {
            let mut e = json!({"id": format!("e{k}"), "kind": EDGE_KINDS[rng.below(2)], "source": format!("n{}", rng.below(n))});
            if !rng.chance(8) {
                e["target"] = json!(format!("n{}", rng.below(n)));
            }
            if rng.chance(10) {
                e["weight"] = json!(1 + rng.below(3));
            }
            edges.push(e);
        }
        let mut g = json!({"nodes": nodes, "edges": edges});
        if rng.chance(30) {
            let mut ports = Vec::new();
            for k in 0..rng.below(4) {
                ports.push(json!({"id": format!("p{k}"), "nodeId": format!("n{}", rng.below(n)), "side": "left", "offset": 0.5}));
            }
            g["ports"] = json!(ports);
        }
        if rng.chance(25) && !g["edges"].as_array().unwrap().is_empty() {
            let es = g["edges"].as_array().unwrap();
            let ids: Vec<Value> = (0..1 + rng.below(3))
                .map(|_| es[rng.below(es.len())]["id"].clone())
                .collect();
            let mut ids: Vec<Value> = ids;
            ids.dedup();
            g["buses"] = json!([{"id": "bus", "edges": ids}]);
        }
        if rng.chance(15) {
            g["defaultDirection"] = json!("right");
        }
        g
    }

    /// The next revision of `old`: random edits that keep it a valid graph (or not: invalid ones are skipped).
    fn edit(rng: &mut Rng, old: &Value) -> Value {
        let mut g = old.clone();
        let old_nodes = old["nodes"].as_array().unwrap().clone();
        // Removals: a node with everything below it, and the edges at them.
        let mut gone: BTreeSet<String> = BTreeSet::new();
        for _ in 0..rng.below(4) {
            if rng.chance(70) {
                gone.insert(
                    old_nodes[rng.below(old_nodes.len())]["id"]
                        .as_str()
                        .unwrap()
                        .to_string(),
                );
            }
        }
        loop {
            let before = gone.len();
            for n in &old_nodes {
                if let Some(p) = n["parentId"].as_str() {
                    if gone.contains(p) {
                        gone.insert(n["id"].as_str().unwrap().to_string());
                    }
                }
            }
            if gone.len() == before {
                break;
            }
        }
        let mut nodes: Vec<Value> = old_nodes
            .iter()
            .filter(|n| !gone.contains(n["id"].as_str().unwrap()))
            .cloned()
            .collect();
        for node in nodes.iter_mut() {
            if rng.chance(8) {
                node["label"] = json!(format!("changed{}", rng.below(3)));
            }
            if rng.chance(4) {
                node["kind"] = json!("z");
            }
            if rng.chance(4) {
                node["shape"] = json!("square");
            }
        }
        // Reparent a few to a node of a lower number (no cycle) that stays, or to the top.
        for k in 0..nodes.len() {
            if rng.chance(5) {
                let me: usize = nodes[k]["id"].as_str().unwrap()[1..].parse().unwrap_or(0);
                let candidates: Vec<String> = nodes
                    .iter()
                    .filter_map(|n| n["id"].as_str())
                    .filter(|id| id[1..].parse::<usize>().is_ok_and(|x| x < me))
                    .map(String::from)
                    .collect();
                if candidates.is_empty() || rng.chance(20) {
                    nodes[k].as_object_mut().unwrap().remove("parentId");
                } else {
                    nodes[k]["parentId"] = json!(candidates[rng.below(candidates.len())]);
                }
            }
        }
        // Additions.
        let kept: Vec<String> = nodes
            .iter()
            .map(|n| n["id"].as_str().unwrap().to_string())
            .collect();
        for k in 0..(rng.below(4).max(usize::from(nodes.is_empty()))) {
            let mut node = json!({"id": format!("new{k}"), "kind": "a", "label": "new"});
            if !kept.is_empty() && rng.chance(50) {
                node["parentId"] = json!(kept[rng.below(kept.len())]);
            }
            nodes.push(node);
        }
        let all: Vec<String> = nodes
            .iter()
            .map(|n| n["id"].as_str().unwrap().to_string())
            .collect();
        let mut edges: Vec<Value> = Vec::new();
        for e in old["edges"].as_array().unwrap() {
            let at_gone = gone.contains(e["source"].as_str().unwrap())
                || e["target"].as_str().is_some_and(|t| gone.contains(t));
            if at_gone || rng.chance(5) {
                continue;
            }
            let mut e = e.clone();
            if rng.chance(6) {
                e["target"] = json!(all[rng.below(all.len())]);
            }
            if rng.chance(4) {
                e["source"] = json!(all[rng.below(all.len())]);
            }
            if rng.chance(5) {
                e["kind"] = json!("w");
            }
            if rng.chance(4) {
                e["weight"] = json!(1 + rng.below(3));
            }
            edges.push(e);
        }
        for k in 0..rng.below(4) {
            let mut e =
                json!({"id": format!("ne{k}"), "kind": "x", "source": all[rng.below(all.len())]});
            if !rng.chance(20) {
                e["target"] = json!(all[rng.below(all.len())]);
            }
            edges.push(e);
        }
        if rng.chance(25) {
            // Another order of the rows (the diff compares by id).
            for list in [&mut nodes, &mut edges] {
                for i in (1..list.len()).rev() {
                    if rng.chance(30) {
                        let j = rng.below(i + 1);
                        list.swap(i, j);
                    }
                }
            }
        }
        if rng.chance(15) && nodes.len() > 2 {
            // A block moved.
            let a = rng.below(nodes.len() / 2);
            let block: Vec<Value> = nodes.drain(a..a + 1).collect();
            nodes.extend(block);
        }
        g["nodes"] = json!(nodes);
        g["edges"] = json!(edges);
        let edge_ids: BTreeSet<String> = g["edges"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["id"].as_str().unwrap().to_string())
            .collect();
        if let Some(ports) = old.get("ports").and_then(Value::as_array) {
            let ports: Vec<Value> = ports
                .iter()
                .filter(|p| {
                    all.iter().any(|n| Some(n.as_str()) == p["nodeId"].as_str()) && !rng.chance(10)
                })
                .cloned()
                .collect();
            g["ports"] = json!(ports);
        }
        if let Some(buses) = old.get("buses").and_then(Value::as_array) {
            let buses: Vec<Value> = buses
                .iter()
                .map(|b| {
                    let es: Vec<Value> = b["edges"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .filter(|e| edge_ids.contains(e.as_str().unwrap()) || rng.chance(5))
                        .cloned()
                        .collect();
                    json!({"id": b["id"], "edges": es})
                })
                .collect();
            g["buses"] = json!(buses);
        }
        if rng.chance(5) {
            g["defaultDirection"] = json!("down");
        }
        g
    }

    #[test]
    fn row_compare_answers_what_the_table_comparison_answered() {
        let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
        let (mut compared, mut empty, mut inexpressible, mut with_changes) = (0, 0, 0, 0);
        for _ in 0..3000 {
            let old_json = random_graph(&mut rng);
            let Some(old) = graph(&old_json) else {
                continue;
            };
            // A third of the revisions change nothing, a third are edits of the old one, the rest an unrelated graph.
            let new_json = match rng.below(3) {
                0 => old_json.clone(),
                1 => edit(&mut rng, &old_json),
                _ => random_graph(&mut rng),
            };
            let Some(new) = graph(&new_json) else {
                continue;
            };
            let a = diff_graphs(&old, &new);
            let b = reference_diff_graphs(&old, &new);
            assert_eq!(summary(&a), summary(&b), "old {old_json}\nnew {new_json}");
            compared += 1;
            empty += a.is_empty() as usize;
            inexpressible += !a.expressible() as usize;
            with_changes += (a.nodes_removed + a.nodes_changed + a.edges_changed > 0) as usize;
        }
        assert!(
            compared > 1500 && empty > 100 && inexpressible > 20 && with_changes > 300,
            "{compared} {empty} {inexpressible} {with_changes}"
        );
    }

    /// Rows listed in another order, and a long list with edits spread through it, still line up by id.
    #[test]
    fn long_lists_with_shifted_rows_line_up() {
        let mut rng = Rng(12345);
        for round in 0..300 {
            let n = 300 + rng.below(300);
            let old_ids: Vec<String> = (0..n).map(|i| format!("id{i}")).collect();
            let mut new_ids: Vec<String> = old_ids.clone();
            for _ in 0..(round % 10) * 3 {
                let at = rng.below(new_ids.len());
                match rng.below(3) {
                    0 => {
                        new_ids.remove(at);
                    }
                    1 => new_ids.insert(at, format!("add{}", rng.below(1_000_000))),
                    _ => {
                        let id = new_ids.remove(at);
                        let to = rng.below(new_ids.len() + 1);
                        new_ids.insert(to, id);
                    }
                }
            }
            new_ids.dedup();
            let unique: BTreeSet<&String> = new_ids.iter().collect();
            if unique.len() != new_ids.len() {
                continue;
            }
            let align = Align::new(
                old_ids.len(),
                |i| old_ids[i].as_str(),
                new_ids.len(),
                |j| new_ids[j].as_str(),
            );
            let at: std::collections::BTreeMap<&str, usize> = new_ids
                .iter()
                .enumerate()
                .map(|(j, id)| (id.as_str(), j))
                .collect();
            for (i, id) in old_ids.iter().enumerate() {
                assert_eq!(align.new_of(i), at.get(id.as_str()).copied(), "{id}");
            }
            let old_set: BTreeSet<&String> = old_ids.iter().collect();
            for (j, id) in new_ids.iter().enumerate() {
                assert_eq!(align.in_old(j), old_set.contains(id), "{id}");
            }
        }
    }
    fn random_value(rng: &mut Rng) -> Value {
        match rng.below(9) {
            0 => json!(format!("s{}", rng.below(3))),
            1 => json!(rng.below(3) as i64),
            2 => json!(-(rng.below(3) as i64)),
            3 => json!(rng.below(3) as f64 + 0.5),
            4 => json!(rng.below(2) == 0),
            5 => Value::Null,
            6 => json!([rng.below(2), "x"]),
            7 => json!({"k": rng.below(2)}),
            _ => json!(rng.below(3) as f64),
        }
    }

    fn random_table(rng: &mut Rng, ids: usize) -> crate::content::Properties {
        let mut table = crate::content::Properties::new();
        for i in 0..ids {
            if rng.chance(55) {
                let mut row = BTreeMap::new();
                for _ in 0..rng.below(4) {
                    row.insert(format!("k{}", rng.below(4)), random_value(rng));
                }
                if !row.is_empty() || rng.chance(10) {
                    table.insert(format!("n{i}"), row);
                }
            }
        }
        table
    }

    /// The payload delta of the request's `payload`, row by row, is the one the table-based comparison gave: random
    /// contents and random complete payloads (values of every kind, empty rows, absent tables, refused keys, shapes that
    /// are no table).
    #[test]
    fn payload_compare_answers_what_the_table_comparison_answered() {
        let mut rng = Rng(0xdead_beef_1234_5678);
        let (mut answers, mut errors, mut some) = (0, 0, 0);
        for _ in 0..4000 {
            let ids = 1 + rng.below(12);
            let (nodes, edges) = (random_table(&mut rng, ids), random_table(&mut rng, ids));
            let old = Content::from_tables(&nodes, &edges);
            let mut wanted = serde_json::Map::new();
            for (part, table) in [("nodes", &nodes), ("edges", &edges)] {
                let mut t = match rng.below(4) {
                    0 => continue,
                    1 => {
                        wanted.insert(part.into(), Value::Null);
                        continue;
                    }
                    2 => json!(table),
                    _ => json!(random_table(&mut rng, ids)),
                };
                // Edit the table: values changed, keys dropped, rows emptied, a refused key, a row that is no object.
                for (_, row) in t.as_object_mut().unwrap().iter_mut() {
                    let row = row.as_object_mut().unwrap();
                    if rng.chance(15) {
                        row.insert(format!("k{}", rng.below(4)), random_value(&mut rng));
                    }
                    if rng.chance(15) {
                        row.remove(&format!("k{}", rng.below(4)));
                    }
                    if rng.chance(5) {
                        row.clear();
                    }
                    if rng.chance(1) {
                        row.insert("label".into(), json!("x"));
                    }
                }
                if rng.chance(2) {
                    t["zz"] = json!(7);
                }
                if rng.chance(1) {
                    t = json!([1, 2]);
                }
                wanted.insert(part.into(), t);
            }
            let wanted = Value::Object(wanted);
            let fast = diff_payload(&old, &wanted);
            let table_way = properties_of(&wanted, &old).map(|new| diff_content(&old, &new));
            assert_eq!(
                fast.as_ref().map(|v| v.as_ref().map(|v| v.to_string())),
                table_way
                    .as_ref()
                    .map(|v| v.as_ref().map(|v| v.to_string())),
                "content {} wanted {wanted}",
                format!(
                    "{:?} {:?}",
                    old.side(true).to_properties(),
                    old.side(false).to_properties()
                )
            );
            answers += 1;
            errors += fast.is_err() as usize;
            some += fast.as_ref().is_ok_and(|v| v.is_some()) as usize;
        }
        assert!(
            answers == 4000 && errors > 10 && some > 1500,
            "{errors} {some}"
        );
    }
}
