//! Provisional (#260): the part of a `patch` that does not touch the whole graph. A session's snapshot keeps the structure of
//! its source graph (`Snapshot::structure`: the view with its communities, and its index). A patch that adds and removes a
//! few nodes and edges updates that structure instead of building it again:
//!
//! - it validates what the patch adds, plus what depends on it (a removed node takes its subtree and its edges with it,
//!   so what stays was valid already; `ViewStructure::source_validated` says that the source passed `validate`);
//! - it makes the new source graph from the old one without string-keyed sets over the whole graph (the structure's index
//!   finds nodes by id);
//! - it keeps the communities of every container whose members and links are the same, and computes those of the others
//!   with the function the whole graph uses (`arqlet_layout::overview::container_clusters`), then names every cluster with
//!   the same code (`arqlet_layout::communities::community_cluster_labels`), so the view is the one `structured` makes of the new
//!   source;
//! - it updates the index of the view in place of building it.
//!
//! The answer is the one the whole-graph path gives (tests compare them). A case that this module does not cover (ports,
//! bus data, grouping options, a patch node whose id looks like a community) returns `None`, and so does any refusal:
//! the caller then runs the whole-graph path, which says why.
use arqlet_layout::communities::{community_cluster_labels, COMMUNITY_KIND};
use arqlet_layout::overview::{
    container_clusters, Budget, Container, ContainerClusters, ContainerOutcome, COMMUNITY_PREFIX,
};
use arqlet_model::{
    Edge, EdgeChange, Graph, GraphIndex, GraphPatch, Node, Snapshot, ViewStructure, Whole,
};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::Arc;

use super::phases;

/// FNV-1a: ids are hashed by the million in the checks of a patch, and the sets are only asked whether they hold an id, so
/// the order of a hash table never shows in an answer.
#[derive(Default)]
struct Fnv(u64);

impl Hasher for Fnv {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        let mut h = if self.0 == 0 {
            0xcbf2_9ce4_8422_2325
        } else {
            self.0
        };
        for b in bytes {
            h ^= u64::from(*b);
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
        self.0 = h;
    }
}

type Set<'a> = HashSet<&'a str, BuildHasherDefault<Fnv>>;
type Map<'a, V> = HashMap<&'a str, V, BuildHasherDefault<Fnv>>;

/// "No node" (the root, an end the graph lacks, a removed node) in the index vectors; `usize` is 32 bits in WASM, and no
/// graph has that many nodes.
const NONE: usize = usize::MAX;

/// What a patch made of the source graph.
pub(crate) struct Applied {
    pub source: Whole,
    pub omitted: usize,
    /// The ids of the removed nodes.
    pub removed: Vec<String>,
    /// The ids of the edges that went (named, or at a node that went).
    pub edges_dropped: Vec<String>,
    /// The structure of `source`, for the options of the snapshot.
    pub structure: Arc<ViewStructure>,
    /// Provisional (#580): what the patch added to the view, when it only appends nodes and edges and changes nodes' fields in a
    /// view without communities: the projection of the result is made from the one of the revision before it.
    pub delta: Option<super::project_delta::Delta>,
}

/// Provisional (#292): what `changeNodes` and `changeEdges` do to the structure, resolved against the source (by old index).
/// Only what moves the containment or the links is kept here; kind, label, shape, edge kind and weight are written to the new
/// source graph as they are.
#[derive(Default)]
struct Changes {
    /// Nodes whose parent changes: the old index and the new parent's id (`None`: the top).
    parents: Vec<(usize, Option<String>)>,
    /// Edges whose ends change: the old index and the ends after the change.
    ends: Vec<(usize, String, String)>,
    /// Edges whose links change (ends or weight), by old index.
    links: Vec<usize>,
}

/// The structure the snapshot kept, without what it shows in part, when a patch can build on it: made for the snapshot's
/// own source graph and options, of a source that passed `validate`, with no option that gives the view a tree other than
/// the source's containers and communities (`groups`, grouping priority, a compacting filter).
pub(crate) fn base_of(snapshot: &Snapshot) -> Option<Arc<ViewStructure>> {
    let source = snapshot.source_graph.as_ref()?;
    let kept = snapshot.structure.as_ref()?;
    let options = &snapshot.options;
    if !Arc::ptr_eq(kept.source.flat(), source)
        || !kept.source_validated
        || kept.key != crate::structure_key(options)
        || !options.groups.is_empty()
        || !arqlet_model::grouping::is_default(&options.grouping_priority)
        || options.hidden.compacts()
    {
        return None;
    }
    let base = kept.base.as_ref().unwrap_or(kept);
    let real = source.nodes.len();
    let view = &base.view;
    // The shape this module relies on: the source's nodes first, then the communities; the same edges; an index of it.
    if !base.partial.is_empty()
        || view.nodes.len() < real
        || view.edges.len() != source.edges.len()
        || base.index.parent.len() != view.nodes.len()
        || base.index.ends.len() != view.edges.len()
        || (options.communities == 0 && view.nodes.len() != real)
        || view.nodes[real..].iter().any(|n| n.kind != COMMUNITY_KIND)
        || !source.ports.is_empty()
        || !source.edge_ports.is_empty()
        || !source.buses.is_empty()
    {
        return None;
    }
    Some(base.clone())
}

/// The patch applied to the source of `base` (`base_of`), with the structure of the result. `Err` and `None` both send the
/// caller to the whole-graph path.
pub(crate) fn apply(
    snapshot: &Snapshot,
    base: &Arc<ViewStructure>,
    patch: &GraphPatch,
) -> Result<Option<Applied>, String> {
    let s: &Graph = base.source.flat();
    let idx: &GraphIndex = &base.index;
    let real_old = s.nodes.len();
    let edges_old = s.edges.len();

    // The nodes named, by index (only the source's own nodes: a community is not one).
    let mut named = Vec::new();
    for id in &patch.remove_nodes {
        match idx.node.get(id.as_str()) {
            Some(i) if i < real_old => named.push(i),
            _ => return Err(format!("Unknown node: {id}")),
        }
    }
    // Everything below them, by the view's tree (its communities are on the way up).
    let mut gone = vec![false; real_old];
    let mut gone_count = 0usize;
    if !named.is_empty() {
        let n = idx.parent.len();
        let mut state = vec![0u8; n]; // 0 unknown, 1 stays, 2 goes
        for &i in &named {
            state[i] = 2;
        }
        let mut chain = Vec::new();
        for start in 0..n {
            if state[start] != 0 {
                continue;
            }
            chain.clear();
            let mut at = Some(start);
            let mut goes = false;
            while let Some(x) = at {
                match state[x] {
                    2 => {
                        goes = true;
                        break;
                    }
                    1 => break,
                    _ => {
                        chain.push(x);
                        at = idx.parent[x];
                    }
                }
            }
            for &x in &chain {
                state[x] = if goes { 2 } else { 1 };
            }
        }
        for i in 0..real_old {
            if state[i] == 2 {
                gone[i] = true;
                gone_count += 1;
            }
        }
    }
    // The edges that go: named, or at a node that goes.
    let mut dropped = vec![
        false;
        if gone_count > 0 || !patch.remove_edges.is_empty() {
            edges_old
        } else {
            0
        }
    ];
    if !patch.remove_edges.is_empty() {
        let wanted: Set = patch.remove_edges.iter().map(String::as_str).collect();
        let mut found = 0usize;
        for (e, edge) in s.edges.iter().enumerate() {
            if wanted.contains(edge.id.as_str()) {
                dropped[e] = true;
                found += 1;
            }
        }
        if found != wanted.len() {
            return Err("Unknown edge".into());
        }
    }
    let mut dropped_count = 0usize;
    if !dropped.is_empty() {
        for e in 0..edges_old {
            let (a, b) = idx.ends[e];
            let (Some(a), Some(b)) = (a, b) else {
                return Ok(None);
            };
            if gone[a] || gone[b] {
                dropped[e] = true;
            }
            dropped_count += usize::from(dropped[e]);
        }
    }
    let stays = |id: &str| idx.node.get(id).is_some_and(|i| i < real_old && !gone[i]);

    // New ids: not of a node that stays (the whole path says "Node exists"), not looking like a community.
    for node in &patch.nodes {
        if node.id.starts_with(COMMUNITY_PREFIX) {
            return Ok(None);
        }
        if stays(&node.id) {
            return Err(format!("Node exists: {}", node.id));
        }
    }
    phases::time("apply.checks", || ());
    let mut omitted = snapshot.omitted_unresolved_edges;
    let new_edges: Vec<&Edge> = patch
        .edges
        .iter()
        .filter(|e| {
            if e.target.is_none() {
                omitted += 1;
            }
            e.target.is_some()
        })
        .collect();
    // Every id the patch names counts, an edge left out for want of a target too (the whole path refuses it likewise).
    if !patch.edges.is_empty() {
        let fresh: Set = patch.edges.iter().map(|e| e.id.as_str()).collect();
        for (e, edge) in s.edges.iter().enumerate() {
            if fresh.contains(edge.id.as_str()) && !dropped.get(e).copied().unwrap_or(false) {
                return Err(format!("Edge exists: {}", edge.id));
            }
        }
    }

    // The new source graph. Changes in place (#292) are written first, at the old places; the lists keep their order.
    let mut g = phases::time("apply.clone", || s.clone());
    let mut changes = Changes::default();
    if !patch.change_nodes.is_empty() || !patch.change_edges.is_empty() {
        match phases::time("apply.changes", || {
            resolve_changes(patch, s, idx, real_old, &mut g)
        })? {
            Some(done) => changes = done,
            None => return Ok(None),
        }
    }
    if gone_count > 0 {
        let mut i = 0;
        g.nodes.retain(|_| {
            i += 1;
            !gone[i - 1]
        });
    }
    if dropped_count > 0 {
        phases::time("apply.drop_edges", || {
            let mut i = 0;
            g.edges.retain(|_| {
                i += 1;
                !dropped[i - 1]
            });
        });
    }
    phases::time("apply.edit", || {
        // `append` (#580, ADR 0053 amendment) writes behind the end of a list that another revision holds without copying it
        // (O(added)); an empty one changes nothing, where `extend` copied a held list (#521, #551).
        g.nodes.append(patch.nodes.to_vec());
        g.edges
            .append(new_edges.iter().map(|e| (*e).clone()).collect());
    });
    let touches_memberships = patch.memberships.is_some() || !patch.remove_memberships.is_empty();
    g.memberships = super::patched_memberships(&g.memberships, patch)?;

    // What `validate` checks, for what is new (the order of its checks is kept; the message comes from the whole path).
    let mut ids: Set = Set::default();
    for node in &patch.nodes {
        if node.id.is_empty() || !ids.insert(node.id.as_str()) {
            return Err("Empty or duplicate node ID".into());
        }
    }
    let by_id: Map<&Node> = patch.nodes.iter().map(|n| (n.id.as_str(), n)).collect();
    let mut good: Set = Set::default();
    for n in &patch.nodes {
        let mut seen: Vec<&str> = vec![n.id.as_str()];
        let mut parent = n.parent_id.as_deref();
        while let Some(id) = parent {
            if good.contains(id) || stays(id) {
                break;
            }
            if seen.contains(&id) {
                return Err(format!("Containment cycle: {id}"));
            }
            seen.push(id);
            parent = by_id
                .get(id)
                .ok_or_else(|| format!("Missing parent: {id}"))?
                .parent_id
                .as_deref();
        }
        good.extend(seen);
    }
    if touches_memberships {
        g.memberships.validate()?;
    }
    let exists = |id: &str| ids.contains(id) || stays(id);
    let mut edge_ids: Set = Set::default();
    for e in &new_edges {
        if !edge_ids.insert(e.id.as_str()) {
            return Err(format!("Duplicate edge: {}", e.id));
        }
        if e.weight == Some(0) {
            return Err(format!("Edge weight must be at least 1: {}", e.id));
        }
        if !exists(&e.source) {
            return Err(format!("Missing source: {}", e.id));
        }
        if e.target.as_deref().is_some_and(|t| !exists(t)) {
            return Err(format!("Missing target: {}", e.id));
        }
    }

    check_changes(
        &changes,
        &exists,
        &by_id,
        idx,
        s,
        real_old,
        real_old + patch.nodes.len(),
    )?;

    // The structure of the new source.
    let removed: Vec<String> = (0..real_old)
        .filter(|&i| gone[i])
        .map(|i| s.nodes[i].id.clone())
        .collect();
    let structure = phases::time("apply.restructure", || {
        restructure(
            snapshot, base, patch, &new_edges, &gone, gone_count, &dropped, &changes, g, &stays,
        )
    })?;
    let Some(structure) = structure else {
        return Ok(None);
    };
    #[cfg(test)]
    TAKEN.with(|t| t.set(t.get() + 1));
    let edges_dropped: Vec<String> = (0..edges_old)
        .filter(|&e| dropped.get(e).copied().unwrap_or(false))
        .map(|e| s.edges[e].id.clone())
        .collect();
    let plain = gone_count == 0
        && dropped_count == 0
        && patch.remove_edges.is_empty()
        && patch.change_edges.is_empty()
        && changes.parents.is_empty()
        && changes.ends.is_empty()
        && changes.links.is_empty()
        && !touches_memberships
        && Arc::ptr_eq(&structure.view, structure.source.flat());
    let delta = plain.then(|| {
        let first_new = |p: &Node| match p.parent_id.as_deref().and_then(|id| idx.node.get(id)) {
            // A parent of the source that was not a container becomes one; a new parent is a new container.
            Some(i) => i >= real_old || !idx.container[i],
            None => p.parent_id.is_some(),
        };
        super::project_delta::Delta {
            first_node: real_old,
            nodes: patch.nodes.len(),
            first_edge: edges_old,
            changed: patch
                .change_nodes
                .iter()
                .filter_map(|c| idx.node.get(c.id.as_str()))
                .collect(),
            base_revision: 0,
            flips: patch.nodes.iter().any(first_new),
            ids_by_content: true,
        }
    });
    Ok(Some(Applied {
        delta,
        source: structure.source.clone(),
        omitted,
        removed,
        edges_dropped,
        structure,
    }))
}

/// Writes `changeNodes` and `changeEdges` to `g` (a copy of the source, the old places) and resolves what moves the structure.
/// `Err` for what the whole path refuses with its own message (unknown, repeated and removed ids, weight 0), `None` for what
/// this module leaves to it (a community kind, a move or new ends together with a removal: the whole path judges the
/// removal against the changed tree).
fn resolve_changes(
    patch: &GraphPatch,
    s: &Graph,
    idx: &GraphIndex,
    real_old: usize,
    g: &mut Graph,
) -> Result<Option<Changes>, String> {
    let mut changes = Changes::default();
    let named_nodes: Set = patch.remove_nodes.iter().map(String::as_str).collect();
    let mut seen: Set = Set::default();
    for change in &patch.change_nodes {
        let i = match idx.node.get(change.id.as_str()) {
            Some(i) if i < real_old => i,
            _ => return Err(format!("Unknown node: {}", change.id)),
        };
        if !seen.insert(change.id.as_str()) {
            return Err(format!("Duplicate node change: {}", change.id));
        }
        if named_nodes.contains(change.id.as_str()) {
            return Err(format!("Change of a removed node: {}", change.id));
        }
        if change.kind.as_deref() == Some(COMMUNITY_KIND) {
            return Ok(None);
        }
        let node = &mut g.nodes[i];
        if let Some(kind) = &change.kind {
            node.kind = kind.clone();
        }
        if let Some(label) = &change.label {
            node.label = label.clone();
        }
        if let Some(shape) = change.shape {
            node.shape = shape;
        }
        if let Some(parent) = &change.parent_id {
            if *parent != node.parent_id {
                node.parent_id = parent.clone();
                changes.parents.push((i, parent.clone()));
            }
        }
    }
    if !patch.change_edges.is_empty() {
        // The places of the changed edges, in one pass over the list.
        let wanted: Map<&EdgeChange> = patch
            .change_edges
            .iter()
            .map(|c| (c.id.as_str(), c))
            .collect();
        let named_edges: Set = patch.remove_edges.iter().map(String::as_str).collect();
        let mut seen: Set = Set::default();
        for change in &patch.change_edges {
            if !seen.insert(change.id.as_str()) {
                return Err(format!("Duplicate edge change: {}", change.id));
            }
            if named_edges.contains(change.id.as_str()) {
                return Err(format!("Change of a removed edge: {}", change.id));
            }
        }
        let mut found = 0usize;
        for (e, edge) in s.edges.iter().enumerate() {
            let Some(change) = wanted.get(edge.id.as_str()) else {
                continue;
            };
            found += 1;
            if change.weight == Some(Some(0)) {
                return Err(format!("Edge weight must be at least 1: {}", edge.id));
            }
            let target = &mut g.edges[e];
            if let Some(kind) = &change.kind {
                target.kind = kind.clone();
            }
            let mut link = false;
            if let Some(weight) = change.weight {
                link |= edge.count() != weight.map_or(1, |w| w as usize);
                target.weight = weight;
            }
            let source = change.source.clone().unwrap_or_else(|| edge.source.clone());
            let end = change.target.clone().or_else(|| edge.target.clone());
            let Some(end) = end else {
                return Ok(None);
            };
            if source != edge.source || Some(&end) != edge.target.as_ref() {
                target.source = source.clone();
                target.target = Some(end.clone());
                changes.ends.push((e, source, end));
                link = true;
            }
            if link {
                changes.links.push(e);
            }
        }
        if found != wanted.len() {
            let known: Set = s.edges.iter().map(|e| e.id.as_str()).collect();
            let id = patch
                .change_edges
                .iter()
                .find(|c| !known.contains(c.id.as_str()))
                .map_or("", |c| c.id.as_str());
            return Err(format!("Unknown edge: {id}"));
        }
    }
    if !patch.remove_nodes.is_empty() && (!changes.parents.is_empty() || !changes.ends.is_empty()) {
        return Ok(None);
    }
    Ok(Some(changes))
}

/// What `validate` checks for the changes (the whole path gives the message): parents and ends exist, and no node is moved
/// below itself (the walk goes through the moved parents and the patch's new nodes).
fn check_changes(
    changes: &Changes,
    exists: &dyn Fn(&str) -> bool,
    by_id: &Map<&Node>,
    idx: &GraphIndex,
    s: &Graph,
    real_old: usize,
    limit: usize,
) -> Result<(), String> {
    for (_, source, target) in &changes.ends {
        if !exists(source) || !exists(target) {
            return Err("Missing source or target of a changed edge".into());
        }
    }
    if changes.parents.is_empty() {
        return Ok(());
    }
    let moved: Map<&Option<String>> = changes
        .parents
        .iter()
        .map(|(i, p)| (s.nodes[*i].id.as_str(), p))
        .collect();
    let parent_of = |id: &str| -> Option<String> {
        if let Some(p) = moved.get(id) {
            return (*p).clone();
        }
        if let Some(n) = by_id.get(id) {
            return n.parent_id.clone();
        }
        idx.node
            .get(id)
            .filter(|&i| i < real_old)
            .and_then(|i| s.nodes[i].parent_id.clone())
    };
    for (i, new_parent) in &changes.parents {
        let start = s.nodes[*i].id.as_str();
        let mut at = new_parent.clone();
        let mut steps = 0usize;
        while let Some(id) = at {
            if !exists(&id) {
                return Err(format!("Missing parent: {id}"));
            }
            steps += 1;
            if id == start || steps > limit {
                return Err(format!("Containment cycle: {id}"));
            }
            at = parent_of(&id);
        }
    }
    Ok(())
}

/// The structure of `g` (the base's source with the patch applied): the view, with the communities kept where a
/// container's members and links did not change, and its index.
#[allow(clippy::too_many_arguments)]
fn restructure(
    snapshot: &Snapshot,
    base: &Arc<ViewStructure>,
    patch: &GraphPatch,
    new_edges: &[&Edge],
    gone: &[bool],
    gone_count: usize,
    dropped: &[bool],
    changes: &Changes,
    g: Graph,
    stays: &dyn Fn(&str) -> bool,
) -> Result<Option<Arc<ViewStructure>>, String> {
    phases::lap("r.begin");
    let s: &Graph = base.source.flat();
    let idx: &GraphIndex = &base.index;
    let real_old = s.nodes.len();
    let added = patch.nodes.len();
    let real_new = real_old - gone_count + added;
    let threshold = snapshot.options.communities;
    let total = real_old + added; // unified numbering: the old nodes, then the patch's
    let any_gone = gone_count > 0;

    // The new place of an old node (monotone: the order of the nodes is kept), and of a unified number.
    let mut renumber: Vec<usize> = Vec::new();
    if any_gone {
        renumber = vec![NONE; real_old];
        let mut next = 0;
        for i in 0..real_old {
            if !gone[i] {
                renumber[i] = next;
                next += 1;
            }
        }
    }
    let place = |u: usize| -> usize {
        if u < real_old {
            if any_gone {
                renumber[u]
            } else {
                u
            }
        } else {
            real_old - gone_count + (u - real_old)
        }
    };
    let new_at: Map<usize> = patch
        .nodes
        .iter()
        .enumerate()
        .map(|(k, n)| (n.id.as_str(), real_old + k))
        .collect();
    // A node by id: the old one that stays, or the patch's.
    let unified = |id: &str| -> Option<usize> {
        if let Some(&u) = new_at.get(id) {
            return Some(u);
        }
        idx.node.get(id).filter(|&i| i < real_old && stays(id))
    };

    // The source's own containment (the view's has communities in it), by unified number.
    let mut sp = vec![NONE; total];
    for i in 0..if threshold > 0 { real_old } else { 0 } {
        let mut at = idx.parent[i];
        while let Some(p) = at {
            if p < real_old {
                break;
            }
            at = idx.parent[p];
        }
        sp[i] = at.unwrap_or(NONE);
    }
    for (k, n) in patch.nodes.iter().enumerate() {
        sp[real_old + k] = n.parent_id.as_deref().and_then(unified).unwrap_or(NONE);
    }
    // Changes in place (#292): the containment before the moves (for what the old places held) and after.
    let moved_to: HashMap<usize, usize> = changes
        .parents
        .iter()
        .map(|(i, p)| {
            let to = p.as_deref().and_then(unified).unwrap_or(NONE);
            (*i, to)
        })
        .collect();
    let sp_old = (threshold > 0 && !moved_to.is_empty()).then(|| sp.clone());
    if threshold > 0 {
        for (&i, &to) in &moved_to {
            sp[i] = to;
        }
    }
    let end_override: HashMap<usize, (usize, usize)> = changes
        .ends
        .iter()
        .filter_map(|(e, a, b)| Some((*e, (unified(a)?, unified(b)?))))
        .collect();
    if end_override.len() != changes.ends.len() {
        return Ok(None);
    }

    // Nothing leaves or moves and the view has no communities (none are made): the index's ends are the old ones and the new
    // edges', and nothing below reads the numbers of the ends or the weights of the edges (they feed the communities only),
    // so the passes over every edge (#580) are left out.
    let plain = threshold == 0
        && !any_gone
        && base.view.nodes.len() == real_old
        && end_override.is_empty()
        && !dropped.iter().any(|&d| d);
    // The new edges' ends, and every surviving edge's, by unified number.
    let mut ends: Vec<(usize, usize)> = Vec::new();
    let mut kept_edge = Vec::new();
    let mut plain_ends: Vec<(Option<usize>, Option<usize>)> = Vec::new();
    if plain {
        if idx.ends.iter().any(|&(a, b)| a.is_none() || b.is_none()) {
            return Ok(None);
        }
        plain_ends.reserve_exact(idx.ends.len() + new_edges.len());
        plain_ends.extend_from_slice(&idx.ends);
        for e in new_edges {
            let (Some(a), Some(b)) = (unified(&e.source), e.target.as_deref().and_then(unified))
            else {
                return Ok(None);
            };
            plain_ends.push((Some(a), Some(b)));
        }
    } else {
        ends.reserve(s.edges.len() + new_edges.len());
        kept_edge.reserve(s.edges.len());
        for (e, &(a, b)) in idx.ends.iter().enumerate() {
            if dropped.get(e).copied().unwrap_or(false) {
                continue;
            }
            let (Some(a), Some(b)) = (a, b) else {
                return Ok(None);
            };
            ends.push(end_override.get(&e).copied().unwrap_or((a, b)));
            kept_edge.push(e);
        }
        for e in new_edges {
            let (Some(a), Some(b)) = (unified(&e.source), e.target.as_deref().and_then(unified))
            else {
                return Ok(None);
            };
            ends.push((a, b));
        }
    }
    // The weight of an edge of the new source, in its order (kept edges, then the patch's): a change may have set it.
    let count_of = |k: usize| -> usize { g.edges[k].count() };

    phases::lap("r.setup_ends");
    // Which containers' members or links changed.
    let depths = |sp: &[usize]| -> Vec<u32> {
        let mut depth = vec![u32::MAX; total];
        let mut chain = Vec::new();
        for start in 0..total {
            if depth[start] != u32::MAX {
                continue;
            }
            chain.clear();
            let mut at = start;
            let base_depth;
            loop {
                if depth[at] != u32::MAX {
                    base_depth = depth[at];
                    break;
                }
                chain.push(at);
                if sp[at] == NONE {
                    base_depth = u32::MAX; // the top: its children have depth 0
                    break;
                }
                at = sp[at];
            }
            let mut d = base_depth.wrapping_add(1);
            for &x in chain.iter().rev() {
                depth[x] = d;
                d += 1;
            }
        }
        depth
    };
    let depth = if threshold > 0 {
        depths(&sp)
    } else {
        Vec::new()
    };
    // The lowest common container of two nodes, with the two children of it that lead to them (as `Hierarchy` counts links);
    // `None` for a node and itself or an ancestor.
    let lca_in =
        |sp: &[usize], depth: &[u32], a: usize, b: usize| -> Option<(usize, usize, usize)> {
            if a == b {
                return None;
            }
            let (mut u, mut v) = (a, b);
            while depth[u] > depth[v] {
                u = sp[u];
            }
            while depth[v] > depth[u] {
                v = sp[v];
            }
            if u == v {
                return None;
            }
            while sp[u] != sp[v] {
                u = sp[u];
                v = sp[v];
            }
            Some((sp[u], u, v))
        };
    let lca = |a: usize, b: usize| lca_in(&sp, &depth, a, b);
    // The containment before the moves, for what the old places held (the same arrays when nothing moves).
    let depth_old = sp_old.as_deref().map(depths);
    let lca_old = |a: usize, b: usize| match (&sp_old, &depth_old) {
        (Some(sp_old), Some(depth_old)) => lca_in(sp_old, depth_old, a, b),
        _ => lca(a, b),
    };
    let mut affected: BTreeMap<usize, usize> = BTreeMap::new(); // container (unified; NONE for the root) -> slot
    let mut mark = |c: usize| {
        let next = affected.len();
        affected.entry(c).or_insert(next);
    };
    for i in 0..if threshold > 0 { real_old } else { 0 } {
        if gone[i] && (sp[i] == NONE || !gone[sp[i]]) {
            mark(sp[i]);
        }
    }
    for k in 0..if threshold > 0 { added } else { 0 } {
        mark(sp[real_old + k]);
    }
    if threshold > 0 {
        for (e, &(a, b)) in idx.ends.iter().enumerate() {
            if dropped.get(e).copied().unwrap_or(false) {
                if let (Some(a), Some(b)) = (a, b) {
                    if let Some((c, _, _)) = lca_old(a, b) {
                        if c == NONE || !gone[c] {
                            mark(c);
                        }
                    }
                }
            }
        }
        for &(a, b) in &ends[kept_edge.len()..] {
            if let Some((c, _, _)) = lca(a, b) {
                mark(c);
            }
        }
    }
    // Changes in place (#292): the containers a moved node leaves and joins, and those whose links an edge changed (its
    // ends or its weight) or a move rerouted through another lowest common container. Their members and links are made
    // again, the others keep their communities.
    if threshold > 0 && (!changes.parents.is_empty() || !changes.links.is_empty()) {
        if let Some(sp_old) = &sp_old {
            for (i, _) in &changes.parents {
                mark(sp_old[*i]);
                mark(sp[*i]);
            }
        }
        let linked: HashSet<usize> = changes.links.iter().copied().collect();
        for (k, &e) in kept_edge.iter().enumerate() {
            let (Some(a), Some(b)) = idx.ends[e] else {
                return Ok(None);
            };
            let (before, after) = (lca_old(a, b), lca(ends[k].0, ends[k].1));
            if before != after || linked.contains(&e) {
                if let Some((c, _, _)) = before {
                    if c == NONE || !gone[c] {
                        mark(c);
                    }
                }
                if let Some((c, _, _)) = after {
                    mark(c);
                }
            }
        }
    }

    phases::lap("r.sp_ends_depth");
    // Members and links of the affected containers, and their communities.
    let mut results: BTreeMap<usize, Option<ContainerClusters>> = BTreeMap::new();
    let mut members: Vec<Vec<usize>> = vec![Vec::new(); affected.len()];
    let mut links: Vec<BTreeMap<(usize, usize), f64>> = vec![BTreeMap::new(); affected.len()];
    if threshold > 0 {
        for u in 0..total {
            if u < real_old && gone[u] {
                continue;
            }
            if let Some(&slot) = affected.get(&sp[u]) {
                members[slot].push(u);
            }
        }
        for (k, &(a, b)) in ends.iter().enumerate() {
            if let Some((c, u, v)) = lca(a, b) {
                if let Some(&slot) = affected.get(&c) {
                    if members[slot].len() > threshold {
                        *links[slot].entry((u.min(v), u.max(v))).or_default() += count_of(k) as f64;
                    }
                }
            }
        }
        let hubs = crate::hubs_of(&snapshot.options.community_hubs);
        let detection = crate::detection_of(&snapshot.options)?;
        let taken = |id: &str| unified(id).is_some();
        for (&c, &slot) in &affected {
            let list = &members[slot];
            if list.len() <= threshold {
                results.insert(c, None);
                continue;
            }
            let name = if c == NONE {
                "#".to_string()
            } else if c < real_old {
                s.nodes[c].id.clone()
            } else {
                patch.nodes[c - real_old].id.clone()
            };
            let local: HashMap<usize, usize> =
                list.iter().enumerate().map(|(k, &m)| (m, k)).collect();
            let all_links: Vec<(usize, usize, f64)> = links[slot]
                .iter()
                .map(|(&(a, b), &w)| (local[&a], local[&b], w))
                .collect();
            let member_ids: Vec<&str> = list
                .iter()
                .map(|&u| {
                    if u < real_old {
                        s.nodes[u].id.as_str()
                    } else {
                        patch.nodes[u - real_old].id.as_str()
                    }
                })
                .collect();
            let container = if c == NONE {
                Container::Root
            } else {
                Container::Node(place(c))
            };
            match container_clusters(
                &name,
                container,
                &member_ids,
                all_links,
                &hubs,
                &detection,
                &taken,
                &mut Budget::unlimited(),
            )? {
                ContainerOutcome::Clusters(made) => {
                    results.insert(c, Some(made));
                }
                ContainerOutcome::Left => {
                    results.insert(c, None);
                }
                ContainerOutcome::OverBudget => return Ok(None),
            }
        }
    }

    phases::lap("r.clusters");
    // The new nodes: the source's own, then the communities, container by container in the order of the containers.
    // The lists grew by pushes and extensions: trimmed, as the import trims the source graph it keeps (#263).
    let mut g = g;
    phases::time("apply.shrink", || g.shrink_to_fit());
    let source = Arc::new(g);
    // The view's nodes: a copy of the source's only where the view has communities (#262); without them the view is the
    // source itself (below), and nothing in it is written.
    let mut nodes: Vec<Node> = if threshold > 0 {
        source.nodes.to_vec()
    } else {
        Vec::new()
    };
    let clusters_old = real_old..idx.parent.len();
    // The communities that stay, by their container.
    let mut kept_groups: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for c in clusters_old {
        let mut at = idx.parent[c];
        while let Some(p) = at {
            if p < real_old {
                break;
            }
            at = idx.parent[p];
        }
        let owner = at.unwrap_or(NONE);
        if (owner == NONE || !gone[owner]) && !(threshold > 0 && affected.contains_key(&owner)) {
            kept_groups.entry(owner).or_default().push(c);
        }
    }
    let mut order: Vec<usize> = kept_groups.keys().copied().collect();
    order.extend(results.iter().filter(|(_, r)| r.is_some()).map(|(&c, _)| c));
    order.sort_unstable();
    order.dedup();

    let mut cluster_nodes: Vec<Node> = Vec::new();
    let mut cluster_parent: Vec<Option<usize>> = Vec::new(); // by new index
    let mut moved: HashMap<usize, usize> = HashMap::new(); // old community -> its new index
    let mut fresh: BTreeMap<usize, usize> = BTreeMap::new(); // affected container -> first new index of its communities
    for owner in order {
        if let Some(kept) = kept_groups.get(&owner) {
            for &c in kept {
                let at = real_new + cluster_nodes.len();
                moved.insert(c, at);
                cluster_nodes.push(base.view.nodes[c].clone());
                cluster_parent.push(idx.parent[c].map(|p| {
                    if p < real_old {
                        place(p)
                    } else {
                        moved[&p]
                    }
                }));
            }
        } else if let Some(Some(made)) = results.get(&owner) {
            let first = real_new + cluster_nodes.len();
            fresh.insert(owner, first);
            let owner_id: Option<String> = if owner == NONE {
                None
            } else if owner < real_old {
                Some(s.nodes[owner].id.clone())
            } else {
                Some(patch.nodes[owner - real_old].id.clone())
            };
            for (id, under) in &made.clusters {
                let parent_id = match under {
                    Some(k) => Some(made.clusters[*k].0.clone()),
                    None => owner_id.clone(),
                };
                cluster_nodes.push(Node {
                    apex: Default::default(),
                    points: None,
                    id: id.clone(),
                    kind: COMMUNITY_KIND.into(),
                    label: String::new(),
                    parent_id,
                    shape: Default::default(),
                });
                cluster_parent.push(match under {
                    Some(k) => Some(first + k),
                    None if owner == NONE => None,
                    None => Some(place(owner)),
                });
            }
        }
    }

    phases::lap("r.nodes_kept");
    // The parents of the source's nodes: the old community's, where the container is unchanged; else the new one's.
    let mut parent: Vec<Option<usize>> = Vec::with_capacity(real_new + cluster_nodes.len());
    let in_affected = |u: usize| threshold > 0 && affected.contains_key(&sp[u]);
    for u in 0..total {
        if u < real_old && gone[u] {
            continue;
        }
        let at = place(u);
        if !in_affected(u) {
            if let Some(&to) = moved_to.get(&u) {
                // Moved by `changeNodes` into a container that makes no communities (its source parent is the parent).
                parent.push(if to == NONE { None } else { Some(place(to)) });
                continue;
            }
            if u < real_old {
                // Unchanged container: its old place (a community moves with its container).
                let old = idx.parent[u];
                parent.push(old.map(|p| if p < real_old { place(p) } else { moved[&p] }));
                if let Some(p) = old {
                    if p >= real_old {
                        // A community of the old view: there were communities, so `threshold > 0`.
                        debug_assert!(threshold > 0);
                        nodes[at].parent_id = base.view.nodes[u].parent_id.clone();
                    }
                }
            } else {
                parent.push(if sp[u] == NONE {
                    None
                } else {
                    Some(place(sp[u]))
                });
            }
            continue;
        }
        // A member of an affected container: the community it joins now, if any.
        let owner = sp[u];
        let slot = affected[&owner];
        let k = members[slot]
            .binary_search(&u)
            .expect("a member of its container");
        match results.get(&owner) {
            Some(Some(made)) => match made.member[k] {
                Some(cluster) => {
                    let id = &made.clusters[cluster].0;
                    nodes[at].parent_id = Some(id.clone());
                    parent.push(Some(fresh[&owner] + cluster));
                }
                None => parent.push(if owner == NONE {
                    None
                } else {
                    Some(place(owner))
                }),
            },
            _ => parent.push(if owner == NONE {
                None
            } else {
                Some(place(owner))
            }),
        }
    }
    debug_assert_eq!(parent.len(), real_new);
    parent.extend(cluster_parent.iter().copied());

    phases::lap("r.parents");
    // The index ends (new places), the edges per node by weight, and the labels of the communities.
    let new_ends: Vec<(Option<usize>, Option<usize>)> = if plain {
        plain_ends
    } else {
        ends.iter()
            .map(|&(a, b)| (Some(place(a)), Some(place(b))))
            .collect()
    };
    // The degrees and the labels belong to the communities: a view without any has neither (`plain` has none).
    let mut kept_degree: Option<Vec<u64>> = None;
    if !cluster_nodes.is_empty() {
        // Provisional (#580): the degrees of the base's source, which its structure kept, updated by what the patch took away,
        // changed and added; else one pass over every edge. Either way the result keeps them for the next patch.
        let derived = base
            .cache
            .as_ref()
            .filter(|c| c.degree.len() == real_old)
            .and_then(|c| {
                derive_degrees(
                    &c.degree,
                    DegreeEdit {
                        total,
                        real_new,
                        place: &place,
                        old_ends: &idx.ends,
                        old_edges: &s.edges,
                        dropped,
                        changed: changes
                            .links
                            .iter()
                            .copied()
                            .chain(end_override.keys().copied())
                            .collect(),
                        kept_edge: &kept_edge,
                        ends: &ends,
                        edges: &source.edges,
                    },
                )
            });
        #[cfg(test)]
        DERIVED.with(|d| d.set(d.get() + usize::from(derived.is_some())));
        let degree64 = derived.unwrap_or_else(|| {
            let mut degree = vec![0u64; real_new];
            for (k, &(a, b)) in ends.iter().enumerate() {
                let (a, b) = (place(a), place(b));
                let w = source.edges[k].count() as u64;
                degree[a] = degree[a].saturating_add(w);
                if b != a {
                    degree[b] = degree[b].saturating_add(w);
                }
            }
            degree
        });
        let degree: Vec<usize> = degree64
            .iter()
            .map(|&d| usize::try_from(d).unwrap_or(usize::MAX))
            .collect();
        let cluster_ids: Vec<&str> = cluster_nodes.iter().map(|n| n.id.as_str()).collect();
        let labels = community_cluster_labels(real_new, &parent, &degree, &cluster_ids, &|b| {
            let node = &source.nodes[b];
            if node.label.is_empty() {
                node.id.clone()
            } else {
                node.label.clone()
            }
        });
        for (node, label) in cluster_nodes.iter_mut().zip(labels) {
            node.label = label;
        }
        kept_degree = Some(degree64);
    }

    phases::lap("r.degree_labels");
    // The view, and its index.
    let view = if cluster_nodes.is_empty() && threshold == 0 {
        source.clone()
    } else {
        nodes.extend(cluster_nodes);
        Arc::new(source.clone_with_nodes(nodes))
    };
    // Nothing moves when no node goes and the old view has no communities (they are made again).
    let unchanged = !any_gone && base.view.nodes.len() == real_old;
    let node = crate::lookup_after(
        &idx.node,
        &view,
        &|o| (o < real_old && !gone[o]).then(|| place(o)),
        real_new - added,
        unchanged,
    );
    let mut container = vec![false; view.nodes.len()];
    for p in parent.iter().flatten() {
        container[*p] = true;
    }
    let index = GraphIndex {
        node,
        parent,
        container,
        ends: new_ends,
    };
    phases::lap("r.view_lookup");
    Ok(Some(Arc::new(ViewStructure {
        source: Whole::Flat(source),
        key: base.key.clone(),
        view,
        validated: true,
        source_validated: true,
        index: Arc::new(index),
        partial: BTreeMap::new(),
        base: None,
        // The degrees only (`counts_made` is false): a patch in place makes the rest first.
        cache: kept_degree.map(|degree| {
            Arc::new(arqlet_model::PatchCache {
                degree,
                ..Default::default()
            })
        }),
    })))
}

/// What a patch did to the edges, by the numbers `restructure` uses.
struct DegreeEdit<'a> {
    /// Nodes of the unified numbering (old, then the patch's) and of the new source.
    total: usize,
    real_new: usize,
    place: &'a dyn Fn(usize) -> usize,
    old_ends: &'a [(Option<usize>, Option<usize>)],
    old_edges: &'a [Edge],
    dropped: &'a [bool],
    /// Old edges whose ends or weight changed.
    changed: Vec<usize>,
    /// The old index of each edge that stays, in the new order (the patch's edges follow), and the ends and edges of the new source.
    kept_edge: &'a [usize],
    ends: &'a [(usize, usize)],
    edges: &'a [Edge],
}

/// Provisional (#580): the edges at each node by weight of the new source from the old one's: what dropped, changed and new edges
/// take away or add (O(what the patch touched) besides the copy of the list and the renumbering of the nodes), the same numbers as
/// one pass over every edge. `None` when an edge is not where it should be (the pass over every edge is made instead).
fn derive_degrees(old: &[u64], edit: DegreeEdit) -> Option<Vec<u64>> {
    let mut degree: Vec<u64> = Vec::with_capacity(edit.total);
    degree.extend_from_slice(old);
    degree.resize(edit.total, 0);
    let apply = |degree: &mut Vec<u64>, a: usize, b: usize, w: u64, add: bool| {
        let step = |d: &mut u64| {
            *d = if add {
                d.saturating_add(w)
            } else {
                d.saturating_sub(w)
            }
        };
        step(&mut degree[a]);
        if b != a {
            step(&mut degree[b]);
        }
    };
    for (e, &dropped) in edit.dropped.iter().enumerate() {
        if dropped {
            if let (Some(a), Some(b)) = edit.old_ends[e] {
                apply(&mut degree, a, b, edit.old_edges[e].count() as u64, false);
            }
        }
    }
    let mut changed = edit.changed;
    changed.sort_unstable();
    changed.dedup();
    for e in changed {
        if edit.dropped.get(e).copied().unwrap_or(false) {
            continue;
        }
        let (Some(a), Some(b)) = edit.old_ends[e] else {
            return None;
        };
        let k = edit.kept_edge.binary_search(&e).ok()?;
        apply(&mut degree, a, b, edit.old_edges[e].count() as u64, false);
        let (a, b) = edit.ends[k];
        apply(&mut degree, a, b, edit.edges[k].count() as u64, true);
    }
    for k in edit.kept_edge.len()..edit.ends.len() {
        let (a, b) = edit.ends[k];
        apply(&mut degree, a, b, edit.edges[k].count() as u64, true);
    }
    // The nodes that stay, at their new places (the nodes that went had their edges dropped with them).
    if edit.real_new == edit.total {
        return Some(degree); // no node went: the numbers are the new places
    }
    let mut placed = vec![0u64; edit.real_new];
    for (u, &d) in degree.iter().enumerate() {
        let at = (edit.place)(u);
        if at < edit.real_new {
            placed[at] = d;
        }
    }
    Some(placed)
}

#[cfg(test)]
thread_local! {
    /// How many patches of this thread derived their degrees from the base's (tests check that they did).
    pub(crate) static DERIVED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// How many patches of this thread took the incremental path (tests check that they did).
    pub(crate) static TAKEN: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::patch::{patch_snapshot, patch_snapshot_whole};
    use crate::{import_graph_with, reveal_nodes, structured, toggle_container};
    use arqlet_model::LayoutOptions;
    use serde_json::{json, Value};

    /// A code-index shaped graph: three directories of four files of 60 symbols, calls mostly within a file in groups of
    /// ten (so that Louvain finds them), some between files and directories, a few at the top.
    fn code_graph() -> Value {
        let mut nodes = Vec::new();
        let mut edges = Vec::new();
        let mut seed = 12345u64;
        let mut rnd = |m: usize| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((seed >> 33) as usize) % m
        };
        for d in 0..3 {
            nodes.push(
                json!({"id": format!("d{d}"), "kind": "directory", "label": format!("d{d}")}),
            );
            for f in 0..4 {
                let file = format!("d{d}/f{f}");
                nodes.push(json!({"id": file, "kind": "file", "label": format!("f{f}"), "parentId": format!("d{d}")}));
                for s in 0..60 {
                    nodes.push(json!({"id": format!("{file}/s{s}"), "kind": "symbol", "label": format!("s{s}"), "parentId": file}));
                }
                for s in 0..60 {
                    for _ in 0..2 {
                        let group = s / 10 * 10;
                        let t = group + rnd(10);
                        edges.push(json!({"id": format!("e{}", edges.len()), "kind": "call",
                            "source": format!("{file}/s{s}"), "target": format!("{file}/s{t}")}));
                    }
                }
            }
        }
        for k in 0..40 {
            let (a, b) = (rnd(3), rnd(3));
            edges.push(json!({"id": format!("x{k}"), "kind": "call", "source": format!("d{a}/f{}/s{}", rnd(4), rnd(60)),
                "target": format!("d{b}/f{}/s{}", rnd(4), rnd(60))}));
        }
        json!({"nodes": nodes, "edges": edges})
    }

    fn options() -> LayoutOptions {
        serde_json::from_value(
            json!({"levelOfDetail": {"nodes": 40, "edges": 120}, "liftEdges": true}),
        )
        .unwrap()
    }

    fn start() -> arqlet_model::Snapshot {
        let graph = serde_json::from_value(code_graph()).unwrap();
        import_graph_with(graph, 10_000, &options()).unwrap()
    }

    fn patch_of(v: Value) -> arqlet_model::GraphPatch {
        serde_json::from_value(v).unwrap()
    }

    fn symbols(file: &str, tag: &str, count: usize, edges_per: usize) -> Value {
        let nodes: Vec<Value> = (0..count)
            .map(|k| json!({"id": format!("{file}/{tag}{k}"), "kind": "symbol", "label": format!("{tag}{k}"), "parentId": file}))
            .collect();
        let mut edges = Vec::new();
        for k in 0..count {
            for j in 0..edges_per {
                edges.push(json!({"id": format!("{tag}-{file}-e{}", edges.len()), "kind": "call",
                    "source": format!("{file}/{tag}{k}"), "target": format!("{file}/{tag}{}", (k + 1 + j) % count)}));
            }
        }
        json!({"nodes": nodes, "edges": edges})
    }

    pub(crate) fn assert_node_lookups(
        a: &arqlet_model::NodeLookup,
        b: &arqlet_model::NodeLookup,
        view: &Graph,
    ) {
        assert_eq!(
            a.values().collect::<Vec<_>>(),
            b.values().collect::<Vec<_>>(),
            "index: nodes"
        );
        for (i, n) in view.nodes.iter().enumerate() {
            assert_eq!(a.get(&n.id), Some(i));
        }
    }

    /// The structure the incremental path keeps is the one the whole graph gives, with the index of it.
    pub(crate) fn assert_structure_is_whole(s: &arqlet_model::Snapshot) {
        let kept = s.structure.as_ref().expect("a structure is kept");
        let source = s.source_graph.as_ref().unwrap();
        assert!(Arc::ptr_eq(kept.source.flat(), source));
        let base = kept.base.as_ref().unwrap_or(kept);
        let mut o = s.options.clone();
        o.partial.clear();
        let whole = structured(source, &o).unwrap();
        let (a, b) = (
            serde_json::to_value(&*base.view).unwrap(),
            serde_json::to_value(&*whole).unwrap(),
        );
        assert_eq!(a, b, "the view");
        let index = GraphIndex::of(&base.view);
        assert_node_lookups(&base.index.node, &index.node, &base.view);
        assert_eq!(base.index.parent, index.parent, "index: parents");
        assert_eq!(base.index.container, index.container, "index: containers");
        assert_eq!(base.index.ends, index.ends, "index: ends");
        arqlet_model::validate(source).unwrap();
        arqlet_model::validate(&base.view).unwrap();
        // With containers shown in part: the rests are the ones `structured` makes, and the index is of that view.
        let shown = structured(source, &s.options).unwrap();
        assert_eq!(
            serde_json::to_value(&*kept.view).unwrap(),
            serde_json::to_value(&*shown).unwrap(),
            "the view with rests"
        );
        let index = GraphIndex::of(&kept.view);
        assert_node_lookups(&kept.index.node, &index.node, &kept.view);
        assert_eq!(kept.index.parent, index.parent, "rests index: parents");
        assert_eq!(
            kept.index.container, index.container,
            "rests index: containers"
        );
        assert_eq!(kept.index.ends, index.ends, "rests index: ends");
    }

    /// The patch on both paths: the same answer (the whole snapshot as JSON), the same refusal.
    fn both(s: &arqlet_model::Snapshot, p: Value) -> Result<arqlet_model::Snapshot, String> {
        let patch = patch_of(p);
        let (r, l) = (s.revision, s.layout_version);
        let before = TAKEN.with(|t| t.get());
        let fast = patch_snapshot(s, r, l, &patch);
        let taken = TAKEN.with(|t| t.get()) > before;
        let whole = patch_snapshot_whole(s, r, l, &patch);
        match (&fast, &whole) {
            (Ok(a), Ok(b)) => {
                assert_eq!(
                    serde_json::to_string(a).unwrap(),
                    serde_json::to_string(b).unwrap(),
                    "the answers differ"
                );
                assert!(a.structure.is_some());
                assert!(taken, "the incremental path was not taken");
                assert_structure_is_whole(a);
            }
            (Err(a), Err(b)) => assert_eq!(a, b),
            _ => panic!("one path refuses, the other does not: {fast:?} {whole:?}"),
        }
        fast
    }

    /// #551: a patch that adds no edge does not copy the edge list a revision still holds (an empty `extend` of a `SharedVec` did).
    #[test]
    fn a_patch_without_new_edges_shares_the_edge_list() {
        let s = start();
        let base = base_of(&s).expect("a base");
        let kept = base.source.flat().edges.clone();
        let applied = apply(&s, &base, &patch_of(symbols("d0/f0", "ps", 3, 0)))
            .unwrap()
            .expect("applied");
        assert_eq!(
            applied.source.flat().nodes.len(),
            base.source.flat().nodes.len() + 3
        );
        assert!(applied.source.flat().edges.ptr_eq(&kept));
        let applied = apply(
            &s,
            &base,
            &patch_of(json!({"changeNodes": [{"id": "d0/f0/s1", "label": "changed"}]})),
        )
        .unwrap()
        .expect("applied");
        assert!(applied.source.flat().edges.ptr_eq(&kept));
    }

    /// #521: a patch that adds, changes or removes edges only does not copy the node list a revision still holds (the list is
    /// shared as a whole, as the edge list is); the answers stay those of the whole path (`patches_give_the_answers_...`).
    #[test]
    fn an_edge_only_patch_shares_the_node_list() {
        let s = start();
        let base = base_of(&s).expect("a base");
        let kept = base.source.flat().nodes.clone();
        for patch in [
            json!({"edges": [{"id": "x521", "kind": "c", "source": "d0/f0", "target": "d0/f0/s1"}]}),
            json!({"removeEdges": [base.source.flat().edges[0].id.clone()]}),
        ] {
            let applied = apply(&s, &base, &patch_of(patch))
                .unwrap()
                .expect("applied");
            assert!(applied.source.flat().nodes.ptr_eq(&kept));
        }
    }

    #[test]
    fn patches_give_the_answers_of_the_whole_graph_path() {
        let mut s = start();
        assert!(s.structure.as_ref().unwrap().source_validated);
        let communities = |s: &arqlet_model::Snapshot| {
            let kept = s.structure.as_ref().unwrap();
            let base = kept.base.as_ref().unwrap_or(kept);
            base.view
                .nodes
                .iter()
                .filter(|n| n.kind == COMMUNITY_KIND)
                .map(|n| format!("{}={}", n.id, n.label))
                .collect::<Vec<_>>()
        };
        let first = communities(&s);
        assert!(first.len() >= 12, "{first:?}");
        // A small patch into a file.
        s = both(&s, symbols("d0/f0", "ps", 5, 2)).unwrap();
        // Edges only, then their removal.
        s = both(
            &s,
            json!({"edges": [
            {"id": "n1", "kind": "call", "source": "d0/f1/s3", "target": "d2/f3/s4"},
            {"id": "n2", "kind": "call", "source": "d0/f1/s3", "target": "d0/f1/s9"},
            {"id": "n3", "kind": "call", "source": "d0/f1/s3", "target": null}]}),
        )
        .unwrap();
        s = both(&s, json!({"removeEdges": ["n1", "e3", "x4"]})).unwrap();
        // A node with its edges, a whole file, a directory.
        s = both(&s, json!({"removeNodes": ["d1/f2/s7", "d1/f2/s8"]})).unwrap();
        s = both(&s, json!({"removeNodes": ["d2/f1"]})).unwrap();
        // A new file of 50 symbols with its calls (a container that gets communities), and a new directory.
        let mut file = symbols("d2/f9", "n", 50, 3);
        file["nodes"].as_array_mut().unwrap().insert(
            0,
            json!({"id": "d2/f9", "kind": "file", "label": "f9", "parentId": "d2"}),
        );
        s = both(&s, file).unwrap();
        s = both(
            &s,
            json!({"nodes": [{"id": "d9", "kind": "directory", "label": "d9"},
            {"id": "d9/a", "kind": "file", "label": "a", "parentId": "d9"}]}),
        )
        .unwrap();
        // A clique into a file: its communities change.
        let mut clique = symbols("d0/f2", "q", 24, 8);
        clique["edges"].as_array_mut().unwrap().extend((0..60).map(|k| {
            json!({"id": format!("qq{k}"), "kind": "call", "source": format!("d0/f2/q{}", k % 24), "target": format!("d0/f2/s{}", k % 60)})
        }));
        let before = communities(&s);
        s = both(&s, clique).unwrap();
        assert_ne!(
            before,
            communities(&s),
            "the clique changes the communities"
        );
        // Removing and adding in one patch; a node of a removed id again.
        s = both(&s, json!({"removeNodes": ["d0/f0/ps0"], "nodes": [{"id": "d0/f0/ps0", "kind": "symbol", "label": "again", "parentId": "d0/f0"}],
            "edges": [{"id": "again", "kind": "call", "source": "d0/f0/ps0", "target": "d0/f0/s1"}]}))
        .unwrap();
        // A directory goes.
        s = both(&s, json!({"removeNodes": ["d9"]})).unwrap();
        // Toggle and reveal in between: the structure the view kept takes the next patch.
        s = toggle_container(&s, s.revision, s.layout_version, "d1").unwrap();
        s = both(&s, symbols("d1/f0", "t", 6, 2)).unwrap();
        let shown = "d1/f0/s2".to_string();
        s = reveal_nodes(&s, s.revision, s.layout_version, &[shown], true).unwrap();
        assert!(!s.options.partial.is_empty());
        s = both(&s, symbols("d1/f3", "r", 7, 2)).unwrap();
        both(&s, json!({"removeNodes": ["d1/f3/s1"]})).unwrap();
    }

    /// The lookup made from the old one equals the one built from the new graph, also where an id comes back (a removed
    /// node added again) and where an old node and a new one share an id (the first, by position, is kept).
    #[test]
    fn a_lookup_made_from_the_old_one_is_the_lookup_of_the_new_graph() {
        let node = |id: &str| Node {
            apex: Default::default(),
            points: None,
            id: id.into(),
            kind: "k".into(),
            label: id.into(),
            parent_id: None,
            shape: Default::default(),
        };
        let graph = |ids: &[&str]| -> Arc<Graph> {
            let mut g: Graph = serde_json::from_value(json!({"nodes": [], "edges": []})).unwrap();
            g.nodes = ids.iter().map(|i| node(i)).collect();
            Arc::new(g)
        };
        let old = graph(&["a", "b", "c", "community:x"]);
        let index = GraphIndex::of_shared(old.clone());
        // "b" goes and comes back; "d" is new.
        let new = graph(&["a", "c", "community:x", "b", "d"]);
        let remap = |o: usize| match o {
            0 => Some(0),
            2 => Some(1),
            3 => Some(2),
            _ => None,
        };
        let made = crate::lookup_after(&index.node, &new, &remap, 3, false);
        let built = GraphIndex::of_shared(new.clone()).node;
        assert_eq!(
            made.values().collect::<Vec<_>>(),
            built.values().collect::<Vec<_>>()
        );
        // An old node that stays and a new one of its id: the old one is the node of that id.
        let twice = graph(&["a", "b", "c", "community:x", "c"]);
        let made = crate::lookup_after(&index.node, &twice, &Some, 4, true);
        let built = GraphIndex::of_shared(twice.clone()).node;
        assert_eq!(
            made.values().collect::<Vec<_>>(),
            built.values().collect::<Vec<_>>()
        );
        assert_eq!(made.get("c"), Some(2));
    }

    /// The one-walk projection of an abstracting view (#262, `project_merged_indexed`) is the projection, lift and merge of
    /// three steps (what a view without an index takes), under level of detail, communities, with and without lifted edges,
    /// and with containers opened and closed.
    #[test]
    fn the_merged_projection_is_the_projection_of_three_steps() {
        let graph: Graph = serde_json::from_value(code_graph()).unwrap();
        let variants = [
            json!({"levelOfDetail": {"nodes": 40, "edges": 120}, "liftEdges": true}),
            json!({"levelOfDetail": {"nodes": 40, "edges": 120}, "liftEdges": false}),
            json!({"levelOfDetail": {"depth": 0}}),
            json!({"communities": 8}),
            json!({"communities": 8, "levelOfDetail": {"depth": 1}, "liftEdges": false}),
        ];
        for variant in variants {
            let options: LayoutOptions = serde_json::from_value(variant.clone()).unwrap();
            let snapshot = import_graph_with(graph.clone(), 10_000, &options).unwrap();
            let view = Arc::new(structured(&graph, &options).unwrap().into_owned());
            let index = GraphIndex::of_shared(view.clone());
            // The first view's collapsed containers, then each of them opened in turn.
            let closed: Vec<String> = snapshot
                .collapsed_ids
                .iter()
                .filter(|id| index.node.get(id).is_some_and(|i| index.container[i]))
                .cloned()
                .collect();
            let mut sets = vec![closed.clone()];
            for open in &closed {
                sets.push(closed.iter().filter(|c| *c != open).cloned().collect());
            }
            assert!(!closed.is_empty(), "{variant}");
            for collapsed in sets {
                let fast = crate::project_view_on(
                    view.clone(),
                    Some(&index),
                    &collapsed,
                    &options,
                    crate::abstracts(&options),
                )
                .unwrap();
                let slow = crate::project_view_on(
                    view.clone(),
                    None,
                    &collapsed,
                    &options,
                    crate::abstracts(&options),
                )
                .unwrap();
                assert_eq!(
                    serde_json::to_string(&fast.projected).unwrap(),
                    serde_json::to_string(&slow.projected).unwrap(),
                    "{variant}"
                );
                assert_eq!(fast.weights, slow.weights, "{variant}");
                assert_eq!(fast.collapsed, slow.collapsed, "{variant}");
            }
        }
    }

    /// With `incrementalPatch` (#267) on, a view that does not abstract still keeps its structure through the patches, and
    /// each answer equals the one of the whole-graph path with the same option.
    #[test]
    fn the_incremental_layout_option_keeps_the_incremental_structure() {
        let graph = serde_json::from_value(code_graph()).unwrap();
        let options: LayoutOptions =
            serde_json::from_value(json!({"incrementalPatch": true})).unwrap();
        let mut s = import_graph_with(graph, 10_000, &options).unwrap();
        // The first patch has no structure to build on (a plain import keeps none) and leaves one.
        s = patch_snapshot(
            &s,
            s.revision,
            s.layout_version,
            &patch_of(symbols("d0/f0", "pa", 3, 1)),
        )
        .unwrap();
        assert!(s.structure.as_ref().is_some_and(|k| k.source_validated));
        s = both(&s, symbols("d0/f1", "pb", 3, 1)).unwrap();
        both(&s, json!({"removeNodes": ["d0/f1/pb0"]})).unwrap();
    }

    #[test]
    fn refusals_are_the_same() {
        let s = start();
        let cases = [
            json!({"removeNodes": ["nope"]}),
            json!({"removeNodes": ["community:d0/f0:1.0"]}),
            json!({"removeEdges": ["nope"]}),
            json!({"nodes": [{"id": "d0/f0/s1", "kind": "symbol", "label": "x", "parentId": "d0/f0"}]}),
            json!({"nodes": [{"id": "", "kind": "symbol", "label": "x", "parentId": "d0/f0"}]}),
            json!({"nodes": [{"id": "a", "kind": "symbol", "label": "x"}, {"id": "a", "kind": "symbol", "label": "y"}]}),
            json!({"nodes": [{"id": "a", "kind": "symbol", "label": "x", "parentId": "missing"}]}),
            json!({"nodes": [{"id": "a", "kind": "symbol", "label": "x", "parentId": "b"}, {"id": "b", "kind": "symbol", "label": "x", "parentId": "a"}]}),
            json!({"nodes": [{"id": "a", "kind": "symbol", "label": "x", "parentId": "a"}]}),
            json!({"nodes": [{"id": "a", "kind": "symbol", "label": "x", "parentId": "d0/f0/s1"}], "removeNodes": ["d0/f0"]}),
            json!({"edges": [{"id": "e1", "kind": "call", "source": "d0/f0/s1", "target": "d0/f0/s2"}]}),
            json!({"edges": [{"id": "z", "kind": "call", "source": "d0/f0/s1", "target": "d0/f0/s2"},
                {"id": "z", "kind": "call", "source": "d0/f0/s1", "target": "d0/f0/s3"}]}),
            json!({"edges": [{"id": "z", "kind": "call", "source": "d0/f0/s1", "target": "d0/f0/s2", "weight": 0}]}),
            json!({"edges": [{"id": "z", "kind": "call", "source": "gone", "target": "d0/f0/s2"}]}),
            json!({"edges": [{"id": "z", "kind": "call", "source": "d0/f0/s1", "target": "gone"}]}),
            json!({"edges": [{"id": "z", "kind": "call", "source": "d0/f0/s1", "target": "d0/f0/s2"}], "removeNodes": ["d0/f0/s2"]}),
            json!({"nodes": [{"id": "community:d0/f0:1.0", "kind": "symbol", "label": "x", "parentId": "d0/f0"}]}),
            json!({"removeEdges": ["e1"], "edges": [{"id": "e1", "kind": "call", "source": "d0/f0/s1", "target": "d0/f0/s2"}]}),
            json!({"removeMemberships": [{"dimension": "none"}]}),
            json!({"edges": [{"id": "e1", "kind": "call", "source": "d0/f0/s1", "target": null}]}),
            json!({"edges": [{"id": "e1", "kind": "call", "source": "d0/f0/s1", "target": null}], "removeEdges": ["e1"]}),
        ];
        for case in cases {
            let patch = patch_of(case.clone());
            let fast = patch_snapshot(&s, s.revision, s.layout_version, &patch);
            let whole = patch_snapshot_whole(&s, s.revision, s.layout_version, &patch);
            match (fast, whole) {
                (Ok(a), Ok(b)) => assert_eq!(
                    serde_json::to_string(&a).unwrap(),
                    serde_json::to_string(&b).unwrap(),
                    "{case}"
                ),
                (Err(a), Err(b)) => assert_eq!(a, b, "{case}"),
                (a, b) => panic!("{case}: {:?} {:?}", a.map(|_| ()), b.map(|_| ())),
            }
        }
    }

    /// The patch on both paths where the incremental one may decline (it leaves a move together with a removal to the whole
    /// path): the same answer or the same refusal.
    fn either(s: &arqlet_model::Snapshot, p: Value) -> Result<arqlet_model::Snapshot, String> {
        let patch = patch_of(p);
        let (r, l) = (s.revision, s.layout_version);
        let fast = patch_snapshot(s, r, l, &patch);
        let whole = patch_snapshot_whole(s, r, l, &patch);
        match (&fast, &whole) {
            (Ok(a), Ok(b)) => assert_eq!(
                serde_json::to_string(a).unwrap(),
                serde_json::to_string(b).unwrap()
            ),
            (Err(a), Err(b)) => assert_eq!(a, b),
            _ => panic!("one path refuses, the other does not: {fast:?} {whole:?}"),
        }
        fast
    }

    fn node_of<'a>(s: &'a arqlet_model::Snapshot, id: &str) -> &'a Node {
        let source = s.source_graph.as_ref().unwrap();
        source.nodes.iter().find(|n| n.id == id).unwrap()
    }

    /// #292: `changeNodes` and `changeEdges` on the incremental path give the answer of the whole-graph path, with
    /// communities (a threshold above 0) and without, for each field alone and together with additions and removals.
    #[test]
    fn changes_in_place_give_the_answers_of_the_whole_graph_path() {
        for communities in [None, Some(0)] {
            let mut o = json!({"levelOfDetail": {"nodes": 40, "edges": 120}, "liftEdges": true});
            if let Some(c) = communities {
                o["communities"] = json!(c);
            }
            let options: LayoutOptions = serde_json::from_value(o).unwrap();
            let graph = serde_json::from_value(code_graph()).unwrap();
            let mut s = import_graph_with(graph, 10_000, &options).unwrap();
            let before = s.source_graph.as_ref().unwrap().nodes.len();
            // Each node field alone, a label (the name of a community may follow it), a kind, a shape.
            s = both(
                &s,
                json!({"changeNodes": [{"id": "d0/f0/s1", "label": "renamed"}]}),
            )
            .unwrap();
            assert_eq!(node_of(&s, "d0/f0/s1").label, "renamed");
            s = both(
                &s,
                json!({"changeNodes": [{"id": "d0/f0/s1", "kind": "method"}]}),
            )
            .unwrap();
            s = both(
                &s,
                json!({"changeNodes": [{"id": "d0/f0/s2", "shape": "circle"}]}),
            )
            .unwrap();
            s = both(
                &s,
                json!({"changeNodes": [{"id": "d0/f0/s3", "label": ""}]}),
            )
            .unwrap();
            // The hub of its file: relabelled, so a community named after it changes its name.
            s = both(
                &s,
                json!({"changeNodes": (0..60).map(|k| json!({"id": format!("d1/f1/s{k}"), "label": format!("n{k}")})).collect::<Vec<_>>()}),
            )
            .unwrap();
            // Each edge field alone: kind, weight (set, changed, cleared), a target in the same file, a source in another.
            s = both(&s, json!({"changeEdges": [{"id": "e3", "kind": "uses"}]})).unwrap();
            s = both(&s, json!({"changeEdges": [{"id": "e3", "weight": 9}]})).unwrap();
            s = both(
                &s,
                json!({"changeEdges": [{"id": "e3", "weight": 4}, {"id": "e4", "weight": 2}]}),
            )
            .unwrap();
            s = both(&s, json!({"changeEdges": [{"id": "e3", "weight": null}]})).unwrap();
            let edge = |s: &arqlet_model::Snapshot, id: &str| {
                s.source_graph
                    .as_ref()
                    .unwrap()
                    .edges
                    .iter()
                    .find(|e| e.id == id)
                    .unwrap()
                    .clone()
            };
            assert_eq!(edge(&s, "e3").weight, None);
            assert_eq!(edge(&s, "e4").weight, Some(2));
            s = both(
                &s,
                json!({"changeEdges": [{"id": "e5", "target": "d0/f0/s9"}]}),
            )
            .unwrap();
            s = both(
                &s,
                json!({"changeEdges": [{"id": "e5", "source": "d2/f3/s4"}]}),
            )
            .unwrap();
            // Ends across directories, both ends at once, a self-loop made and a parallel edge made.
            s = both(
                &s,
                json!({"changeEdges": [{"id": "e6", "source": "d2/f0/s1", "target": "d1/f2/s2"}]}),
            )
            .unwrap();
            s = both(
                &s,
                json!({"changeEdges": [{"id": "e7", "source": "d0/f1/s1", "target": "d0/f1/s1"}]}),
            )
            .unwrap();
            let (src, tgt) = {
                let e = edge(&s, "e8");
                (e.source, e.target.unwrap())
            };
            s = both(
                &s,
                json!({"changeEdges": [{"id": "e9", "source": src, "target": tgt}]}),
            )
            .unwrap();
            // A move of a symbol into another file of the same directory and of another one, and to the top.
            s = both(
                &s,
                json!({"changeNodes": [{"id": "d0/f0/s5", "parentId": "d0/f1"}]}),
            )
            .unwrap();
            assert_eq!(node_of(&s, "d0/f0/s5").parent_id.as_deref(), Some("d0/f1"));
            s = both(
                &s,
                json!({"changeNodes": [{"id": "d0/f1/s6", "parentId": "d2/f2"}]}),
            )
            .unwrap();
            s = both(
                &s,
                json!({"changeNodes": [{"id": "d0/f1/s7", "parentId": null}]}),
            )
            .unwrap();
            assert_eq!(node_of(&s, "d0/f1/s7").parent_id, None);
            // A move of a file (a container of 60 symbols with its edges) into another directory, and of a directory.
            s = both(
                &s,
                json!({"changeNodes": [{"id": "d1/f1", "parentId": "d0"}]}),
            )
            .unwrap();
            s = both(&s, json!({"changeNodes": [{"id": "d2", "parentId": "d0"}]})).unwrap();
            // The node list keeps its places: the moved ones did not go to the end, and nothing was added or lost.
            assert_eq!(s.source_graph.as_ref().unwrap().nodes.len(), before);
            let ids: Vec<&str> = s
                .source_graph
                .as_ref()
                .unwrap()
                .nodes
                .iter()
                .map(|n| n.id.as_str())
                .collect();
            assert!(
                ids.iter().position(|i| *i == "d1/f1") < ids.iter().position(|i| *i == "d1/f2")
            );
            // Together: several fields of one node, changes with additions and removals of other nodes and edges.
            s = both(
                &s,
                json!({"changeNodes": [{"id": "d0/f2/s1", "kind": "k", "label": "l", "parentId": "d0/f3"}],
                    "changeEdges": [{"id": "e20", "kind": "k", "weight": 3, "target": "d0/f3/s2"}],
                    "removeEdges": ["e21"],
                    "nodes": [{"id": "new1", "kind": "symbol", "label": "n", "parentId": "d0/f3"}],
                    "edges": [{"id": "ne", "kind": "call", "source": "new1", "target": "d0/f2/s1"}]}),
            )
            .unwrap();
            // A node added below a moved one, and an edge to the moved node.
            s = both(
                &s,
                json!({"changeNodes": [{"id": "d0/f3", "parentId": "d1"}],
                    "nodes": [{"id": "new2", "kind": "symbol", "label": "n", "parentId": "d0/f3"}],
                    "edges": [{"id": "ne2", "kind": "call", "source": "new2", "target": "d0/f3/s7"}]}),
            )
            .unwrap();
            // A move into a container added by the same patch.
            s = both(
                &s,
                json!({"changeNodes": [{"id": "d1/f0/s3", "parentId": "fresh"}],
                    "nodes": [{"id": "fresh", "kind": "file", "label": "f", "parentId": "d1"}]}),
            )
            .unwrap();
            // A move out of a container and a removal of what is left of it, in one patch: the move comes first, so the
            // node stays (the incremental path leaves this to the whole one).
            s = either(
                &s,
                json!({"changeNodes": [{"id": "d1/f2/s4", "parentId": "d1"}], "removeNodes": ["d1/f2"]}),
            )
            .unwrap();
            assert_eq!(node_of(&s, "d1/f2/s4").parent_id.as_deref(), Some("d1"));
            // Edges of a moved end, changed edges of a removed node (the removal takes them as it does their node).
            s = either(
                &s,
                json!({"changeEdges": [{"id": "e30", "kind": "k"}], "removeNodes": ["d2/f3/s9"]}),
            )
            .unwrap();
        }
    }

    /// #292: what the changes refuse, on both paths with the same message.
    #[test]
    fn refused_changes_are_refused_alike() {
        let s = start();
        let cases = [
            (
                json!({"changeNodes": [{"id": "nope", "label": "x"}]}),
                "Unknown node: nope",
            ),
            (
                json!({"changeNodes": [{"id": "community:d0/f0:1.0", "label": "x"}]}),
                "Unknown node",
            ),
            (
                json!({"changeNodes": [{"id": "d0/f0/s1", "label": "x"}, {"id": "d0/f0/s1", "kind": "y"}]}),
                "Duplicate node change: d0/f0/s1",
            ),
            (
                json!({"changeNodes": [{"id": "d0/f0/s1", "label": "x"}], "removeNodes": ["d0/f0/s1"]}),
                "Change of a removed node: d0/f0/s1",
            ),
            (
                json!({"changeNodes": [{"id": "d0/f0/s1", "parentId": "gone"}]}),
                "Missing parent: gone",
            ),
            (
                json!({"changeNodes": [{"id": "d0/f0", "parentId": "d0/f0/s1"}]}),
                "Containment cycle",
            ),
            (
                json!({"changeNodes": [{"id": "d0/f0", "parentId": "d0/f0"}]}),
                "Containment cycle: d0/f0",
            ),
            (
                json!({"changeNodes": [{"id": "d0", "parentId": "d1"}, {"id": "d1", "parentId": "d0"}]}),
                "Containment cycle",
            ),
            (
                json!({"changeNodes": [{"id": "d0/f0", "parentId": "a"}], "nodes": [{"id": "a", "kind": "k", "label": "a", "parentId": "d0/f0/s1"}]}),
                "Containment cycle",
            ),
            (
                json!({"changeEdges": [{"id": "nope", "kind": "x"}]}),
                "Unknown edge: nope",
            ),
            (
                json!({"changeEdges": [{"id": "e1", "kind": "x"}, {"id": "e1", "weight": 2}]}),
                "Duplicate edge change: e1",
            ),
            (
                json!({"changeEdges": [{"id": "e1", "kind": "x"}], "removeEdges": ["e1"]}),
                "Change of a removed edge: e1",
            ),
            (
                json!({"changeEdges": [{"id": "e1", "weight": 0}]}),
                "Edge weight must be at least 1: e1",
            ),
            (
                json!({"changeEdges": [{"id": "e1", "source": "gone"}]}),
                "Missing source: e1",
            ),
            (
                json!({"changeEdges": [{"id": "e1", "target": "gone"}]}),
                "Missing target: e1",
            ),
            // Changes come before additions: an id the patch adds is not there to change.
            (
                json!({"changeNodes": [{"id": "a", "label": "x"}], "nodes": [{"id": "a", "kind": "k", "label": "a"}]}),
                "Unknown node: a",
            ),
            (
                json!({"changeEdges": [{"id": "z", "kind": "x"}], "edges": [{"id": "z", "kind": "k", "source": "d0/f0/s1", "target": "d0/f0/s2"}]}),
                "Unknown edge: z",
            ),
            // The addition of an id a change kept is refused as ever.
            (
                json!({"changeNodes": [{"id": "d0/f0/s1", "label": "x"}], "nodes": [{"id": "d0/f0/s1", "kind": "k", "label": "a"}]}),
                "Node exists: d0/f0/s1",
            ),
        ];
        for (case, message) in cases {
            let patch = patch_of(case.clone());
            let fast = patch_snapshot(&s, s.revision, s.layout_version, &patch);
            let whole = patch_snapshot_whole(&s, s.revision, s.layout_version, &patch);
            let (Err(a), Err(b)) = (fast.as_ref().map(|_| ()), whole.as_ref().map(|_| ())) else {
                panic!("{case}: not refused");
            };
            assert_eq!(a, b, "{case}");
            assert!(a.contains(message), "{case}: {a}");
        }
    }

    /// #292: seeded random patches, each on both paths: the same snapshot bytes, or the same refusal. Patches mix changes
    /// (also invalid ones: cycles, unknown ids, missing ends, repeated ids), removals and additions; a patch that succeeds
    /// is the start of the next, so the structure the incremental path keeps is tested through a long history.
    #[test]
    fn random_patches_give_the_same_answers_on_both_paths() {
        for communities in [None, Some(0)] {
            let mut o = json!({"levelOfDetail": {"nodes": 40, "edges": 120}, "liftEdges": true});
            if let Some(c) = communities {
                o["communities"] = json!(c);
            }
            let options: LayoutOptions = serde_json::from_value(o).unwrap();
            for seed in [1u64, 2, 3] {
                let graph = serde_json::from_value(code_graph()).unwrap();
                let mut s = import_graph_with(graph, 10_000, &options).unwrap();
                let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
                let mut rnd = |m: usize| -> usize {
                    state ^= state << 13;
                    state ^= state >> 7;
                    state ^= state << 17;
                    (state >> 11) as usize % m
                };
                let (mut accepted, mut refused) = (0, 0);
                for round in 0..50 {
                    let (nodes, edges): (
                        Vec<(String, Option<String>)>,
                        Vec<(String, String, String)>,
                    ) = {
                        let g = s.source_graph.as_ref().unwrap();
                        (
                            g.nodes
                                .iter()
                                .map(|n| (n.id.clone(), n.parent_id.clone()))
                                .collect(),
                            g.edges
                                .iter()
                                .map(|e| {
                                    (e.id.clone(), e.source.clone(), e.target.clone().unwrap())
                                })
                                .collect(),
                        )
                    };
                    let node = |r: &mut dyn FnMut(usize) -> usize| nodes[r(nodes.len())].0.clone();
                    let mut patch = serde_json::Map::new();
                    let mut change_nodes = Vec::new();
                    let mut named: Vec<String> = Vec::new();
                    for _ in 0..rnd(4) {
                        let id = if rnd(25) == 0 {
                            "ghost".to_string()
                        } else {
                            node(&mut rnd)
                        };
                        let mut c = json!({"id": id});
                        if rnd(2) == 0 {
                            c["label"] = json!(format!("l{round}-{}", rnd(100)));
                        }
                        if rnd(4) == 0 {
                            c["kind"] = json!(["symbol", "method", "k"][rnd(3)]);
                        }
                        if rnd(6) == 0 {
                            c["shape"] = json!(["rect", "circle", "square"][rnd(3)]);
                        }
                        match rnd(5) {
                            0 => c["parentId"] = json!(node(&mut rnd)),
                            1 => c["parentId"] = json!(null),
                            _ => {}
                        }
                        named.push(id);
                        change_nodes.push(c);
                    }
                    let mut change_edges = Vec::new();
                    for _ in 0..rnd(4) {
                        let id = if rnd(25) == 0 {
                            "ghost".to_string()
                        } else {
                            edges[rnd(edges.len())].0.clone()
                        };
                        let mut c = json!({"id": id});
                        if rnd(3) == 0 {
                            c["kind"] = json!("k");
                        }
                        match rnd(4) {
                            0 => c["weight"] = json!(1 + rnd(5)),
                            1 => c["weight"] = json!(null),
                            _ => {}
                        }
                        if rnd(3) == 0 {
                            c["source"] = json!(node(&mut rnd));
                        }
                        if rnd(3) == 0 {
                            c["target"] = json!(node(&mut rnd));
                        }
                        change_edges.push(c);
                    }
                    if rnd(3) == 0 {
                        // Repeats a change, or names a change's id for removal.
                        if let Some(c) = change_nodes.first().cloned() {
                            if rnd(2) == 0 {
                                change_nodes.push(c);
                            } else {
                                patch.insert("removeNodes".into(), json!([c["id"]]));
                            }
                        }
                    }
                    if rnd(5) == 0 && !patch.contains_key("removeNodes") {
                        // A file or a symbol goes.
                        let id = node(&mut rnd);
                        patch.insert("removeNodes".into(), json!([id]));
                    }
                    if rnd(5) == 0 {
                        patch.insert(
                            "removeEdges".into(),
                            json!([edges[rnd(edges.len())].0.clone()]),
                        );
                    }
                    if rnd(4) == 0 {
                        let parent = node(&mut rnd);
                        let id = format!("r{round}-{}", rnd(3));
                        patch.insert(
                            "nodes".into(),
                            json!([{"id": id, "kind": "symbol", "label": "n", "parentId": parent}]),
                        );
                        patch.insert("edges".into(), json!([{"id": format!("re{round}"), "kind": "call", "source": id, "target": node(&mut rnd)}]));
                    }
                    if !change_nodes.is_empty() {
                        patch.insert("changeNodes".into(), json!(change_nodes));
                    }
                    if !change_edges.is_empty() {
                        patch.insert("changeEdges".into(), json!(change_edges));
                    }
                    let _ = named;
                    if patch.is_empty() {
                        continue;
                    }
                    match either(&s, Value::Object(patch)) {
                        Ok(next) => {
                            accepted += 1;
                            s = next;
                        }
                        Err(_) => refused += 1,
                    }
                }
                assert!(
                    accepted >= 8,
                    "seed {seed}: only {accepted} patches accepted ({refused} refused)"
                );
                assert!(refused >= 3, "seed {seed}: only {refused} patches refused");
            }
        }
    }
}
