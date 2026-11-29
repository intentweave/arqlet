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
use arqlet_model::{Edge, Graph, GraphIndex, GraphPatch, Node, Snapshot, ViewStructure};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::Arc;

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
    pub source: Arc<Graph>,
    pub omitted: usize,
    /// The ids of the removed nodes.
    pub removed: Vec<String>,
    /// The ids of the edges that went (named, or at a node that went).
    pub edges_dropped: Vec<String>,
    /// The structure of `source`, for the options of the snapshot.
    pub structure: Arc<ViewStructure>,
}

/// The structure the snapshot kept, without what it shows in part, when a patch can build on it: made for the snapshot's
/// own source graph and options, of a source that passed `validate`, with no option that gives the view a tree other than
/// the source's containers and communities (`groups`, grouping priority, a compacting filter).
pub(crate) fn base_of(snapshot: &Snapshot) -> Option<Arc<ViewStructure>> {
    let source = snapshot.source_graph.as_ref()?;
    let kept = snapshot.structure.as_ref()?;
    let options = &snapshot.options;
    if !Arc::ptr_eq(&kept.source, source)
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
    let s: &Graph = &base.source;
    let idx: &GraphIndex = &base.index;
    let real_old = s.nodes.len();
    let edges_old = s.edges.len();

    // The nodes named, by index (only the source's own nodes: a community is not one).
    let mut named = Vec::new();
    for id in &patch.remove_nodes {
        match idx.node.get(id.as_str()) {
            Some(&i) if i < real_old => named.push(i),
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
    let stays = |id: &str| idx.node.get(id).is_some_and(|&i| i < real_old && !gone[i]);

    // New ids: not of a node that stays (the whole path says "Node exists"), not looking like a community.
    for node in &patch.nodes {
        if node.id.starts_with(COMMUNITY_PREFIX) {
            return Ok(None);
        }
        if stays(&node.id) {
            return Err(format!("Node exists: {}", node.id));
        }
    }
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

    // The new source graph.
    let mut g = s.clone();
    if gone_count > 0 {
        let mut i = 0;
        g.nodes.retain(|_| {
            i += 1;
            !gone[i - 1]
        });
    }
    if dropped_count > 0 {
        let mut i = 0;
        g.edges.retain(|_| {
            i += 1;
            !dropped[i - 1]
        });
    }
    g.nodes.extend(patch.nodes.iter().cloned());
    g.edges.extend(new_edges.iter().map(|e| (*e).clone()));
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

    // The structure of the new source.
    let removed: Vec<String> = (0..real_old)
        .filter(|&i| gone[i])
        .map(|i| s.nodes[i].id.clone())
        .collect();
    let structure = restructure(
        snapshot, base, patch, &new_edges, &gone, gone_count, &dropped, g, &stays,
    )?;
    let Some(structure) = structure else {
        return Ok(None);
    };
    #[cfg(test)]
    TAKEN.with(|t| t.set(t.get() + 1));
    let edges_dropped: Vec<String> = (0..edges_old)
        .filter(|&e| dropped.get(e).copied().unwrap_or(false))
        .map(|e| s.edges[e].id.clone())
        .collect();
    Ok(Some(Applied {
        source: structure.source.clone(),
        omitted,
        removed,
        edges_dropped,
        structure,
    }))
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
    g: Graph,
    stays: &dyn Fn(&str) -> bool,
) -> Result<Option<Arc<ViewStructure>>, String> {
    let s: &Graph = &base.source;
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
        idx.node
            .get(id)
            .copied()
            .filter(|&i| i < real_old && stays(id))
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

    // The new edges' ends, and every surviving edge's, by unified number.
    let mut ends: Vec<(usize, usize)> = Vec::with_capacity(s.edges.len() + new_edges.len());
    let mut kept_edge = Vec::with_capacity(s.edges.len());
    for (e, &(a, b)) in idx.ends.iter().enumerate() {
        if dropped.get(e).copied().unwrap_or(false) {
            continue;
        }
        let (Some(a), Some(b)) = (a, b) else {
            return Ok(None);
        };
        ends.push((a, b));
        kept_edge.push(e);
    }
    for e in new_edges {
        let (Some(a), Some(b)) = (unified(&e.source), e.target.as_deref().and_then(unified)) else {
            return Ok(None);
        };
        ends.push((a, b));
    }
    let count_of = |k: usize| -> usize {
        if k < kept_edge.len() {
            s.edges[kept_edge[k]].count()
        } else {
            new_edges[k - kept_edge.len()].count()
        }
    };

    // Which containers' members or links changed.
    let mut depth = vec![u32::MAX; if threshold > 0 { total } else { 0 }];
    if threshold > 0 {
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
    }
    // The lowest common container of two nodes, with the two children of it that lead to them (as `Hierarchy` counts links);
    // `None` for a node and itself or an ancestor.
    let lca = |a: usize, b: usize| -> Option<(usize, usize, usize)> {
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
    for (e, &(a, b)) in idx.ends.iter().enumerate() {
        if threshold > 0 && dropped.get(e).copied().unwrap_or(false) {
            if let (Some(a), Some(b)) = (a, b) {
                if let Some((c, _, _)) = lca(a, b) {
                    if c == NONE || !gone[c] {
                        mark(c);
                    }
                }
            }
        }
    }
    for &(a, b) in &ends[kept_edge.len()..] {
        if threshold == 0 {
            break;
        }
        if let Some((c, _, _)) = lca(a, b) {
            mark(c);
        }
    }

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
        let detection = crate::detection_of(
            snapshot.options.community_algorithm,
            snapshot.options.community_resolution,
        )?;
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

    // The new nodes: the source's own, then the communities, container by container in the order of the containers.
    // The lists grew by pushes and extensions: trimmed, as the import trims the source graph it keeps (#263).
    let mut g = g;
    g.shrink_to_fit();
    let source = Arc::new(g);
    let mut nodes: Vec<Node> = source.nodes.clone();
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

    // The parents of the source's nodes: the old community's, where the container is unchanged; else the new one's.
    let mut parent: Vec<Option<usize>> = Vec::with_capacity(real_new + cluster_nodes.len());
    let in_affected = |u: usize| threshold > 0 && affected.contains_key(&sp[u]);
    for u in 0..total {
        if u < real_old && gone[u] {
            continue;
        }
        let at = place(u);
        if !in_affected(u) {
            if u < real_old {
                // Unchanged container: its old place (a community moves with its container).
                let old = idx.parent[u];
                parent.push(old.map(|p| if p < real_old { place(p) } else { moved[&p] }));
                if let Some(p) = old {
                    if p >= real_old {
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

    // The index ends (new places), the edges per node by weight, and the labels of the communities.
    let new_ends: Vec<(Option<usize>, Option<usize>)> = ends
        .iter()
        .map(|&(a, b)| (Some(place(a)), Some(place(b))))
        .collect();
    let mut degree = vec![0usize; real_new];
    for (k, &(a, b)) in ends.iter().enumerate() {
        let (a, b) = (place(a), place(b));
        let w = count_of(k);
        degree[a] = degree[a].saturating_add(w);
        if b != a {
            degree[b] = degree[b].saturating_add(w);
        }
    }
    let cluster_ids: Vec<&str> = cluster_nodes.iter().map(|n| n.id.as_str()).collect();
    let labels = community_cluster_labels(real_new, &parent, &degree, &cluster_ids, &|b| {
        let node = &nodes[b];
        if node.label.is_empty() {
            node.id.clone()
        } else {
            node.label.clone()
        }
    });
    for (node, label) in cluster_nodes.iter_mut().zip(labels) {
        node.label = label;
    }

    // The view, and its index.
    let view = if cluster_nodes.is_empty() && threshold == 0 {
        source.clone()
    } else {
        nodes.extend(cluster_nodes);
        Arc::new(source.clone_with_nodes(nodes))
    };
    let node = crate::lookup_after(
        &idx.node,
        &base.view,
        &view,
        &|o| (o < real_old && !gone[o]).then(|| place(o)),
        real_new - added,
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
    Ok(Some(Arc::new(ViewStructure {
        source,
        key: base.key.clone(),
        view,
        validated: true,
        source_validated: true,
        index: Arc::new(index),
        partial: BTreeMap::new(),
        base: None,
    })))
}

#[cfg(test)]
thread_local! {
    /// How many patches of this thread took the incremental path (tests check that they did).
    pub(crate) static TAKEN: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
mod tests {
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

    fn assert_node_lookups(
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
            assert_eq!(a.get(&n.id), Some(&i));
        }
    }

    /// The structure the incremental path keeps is the one the whole graph gives, with the index of it.
    fn assert_structure_is_whole(s: &arqlet_model::Snapshot) {
        let kept = s.structure.as_ref().expect("a structure is kept");
        let source = s.source_graph.as_ref().unwrap();
        assert!(Arc::ptr_eq(&kept.source, source));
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
        let made = crate::lookup_after(&index.node, &old, &new, &remap, 3);
        let built = GraphIndex::of_shared(new.clone()).node;
        assert_eq!(
            made.values().collect::<Vec<_>>(),
            built.values().collect::<Vec<_>>()
        );
        // An old node that stays and a new one of its id: the old one is the node of that id.
        let twice = graph(&["a", "b", "c", "community:x", "c"]);
        let made = crate::lookup_after(&index.node, &old, &twice, &Some, 4);
        let built = GraphIndex::of_shared(twice.clone()).node;
        assert_eq!(
            made.values().collect::<Vec<_>>(),
            built.values().collect::<Vec<_>>()
        );
        assert_eq!(made.get("c"), Some(&2));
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
}
