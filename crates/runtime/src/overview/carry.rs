//! Provisional (#531, ADR 0034 section 12): the hierarchy index of one revision, derived for the next from the patches between them.
//!
//! Only what can be derived exactly is derived; for every other patch kind the next revision starts with an empty index and builds it
//! when asked, as before. The derived base is the one `build_base` makes on the patched graph, byte for byte:
//!
//! - Only the *base* of a lens without groups is carried: the hierarchy of the graph's own containment with its edges aggregated. The
//!   clustered hierarchies (communities, satellites) are not: their detection reads the whole graph, so a derived one would differ.
//! - A patch is derivable when it adds nodes, appends edges, and changes nodes in kind, label or shape. Added nodes get the next indices
//!   and appended edges come last in the edge order, so the sums of the links (floating point, in edge order) are those of a build on the
//!   patched graph. A removal shifts indices, a move changes depths, and a change of an edge's ends or weight changes sums out of
//!   order: those patches are built again.
//! - Whatever the checks below cannot prove (a base that is not the plain shared one, ends or parents that are not found, counts or ids
//!   that differ from what the patches say) gives `None`, and the base is built again.
use super::{Base, Grouped, RevisionDerived};
use arqlet_layout::overview::{Hierarchy, Ids};
use arqlet_model::{Graph, GraphPatch};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

/// The derived data of the graph `graph`, made from `old` (the derived data of the graph before `patches`, which are consecutive).
pub(crate) fn carry(
    old: Arc<RevisionDerived>,
    graph: &Arc<Graph>,
    patches: &[GraphPatch],
) -> Arc<RevisionDerived> {
    if !patches.iter().all(derivable) {
        return Arc::default();
    }
    let next = RevisionDerived::default();
    for (key, base) in old.into_bases() {
        if !plain(&key) {
            continue;
        }
        if let Some(base) = carry_base(base, graph, patches) {
            next.put_base(key, Arc::new(base));
        }
    }
    Arc::new(next)
}

/// Nodes and edges added, nodes changed in kind, label or shape; nothing else.
fn derivable(p: &GraphPatch) -> bool {
    p.remove_nodes.is_empty()
        && p.remove_edges.is_empty()
        && p.change_edges.is_empty()
        && p.memberships.is_none()
        && p.remove_memberships.is_empty()
        && p.omitted_unresolved_edges.is_none()
        && p.change_nodes.iter().all(|c| c.parent_id.is_none())
}

/// The key of a base without groups and without attributed references (`hierarchy_of`'s base key).
fn plain(key: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(key)
        .map(|k| k["groups"].is_null() && k.get("referenceEdges").is_none())
        .unwrap_or(false)
}

fn carry_base(base: Arc<Base>, graph: &Arc<Graph>, patches: &[GraphPatch]) -> Option<Base> {
    // Taken apart when nothing else holds the old base (no copy), cloned otherwise (a view that is still running holds it).
    let (grouped, h, given) = match Arc::try_unwrap(base) {
        Ok(b) => (b.grouped, b.h, b.given),
        Err(b) => (b.grouped.clone(), b.h.clone(), b.given),
    };
    let (g0, mut resolved) = match Arc::try_unwrap(grouped) {
        Ok(Grouped::Shared {
            base,
            tail,
            resolved,
            ..
        }) if tail.is_empty() => (base, resolved),
        Err(shared) => match &*shared {
            Grouped::Shared {
                base,
                tail,
                resolved,
                ..
            } if tail.is_empty() => (base.clone(), resolved.clone()),
            _ => return None,
        },
        _ => return None,
    };
    let mut h = Arc::try_unwrap(h).unwrap_or_else(|shared| (*shared).clone());
    let n0 = g0.nodes.len();
    let e0 = g0.edges.len();
    // A plain shared base: the graph's own nodes, every edge resolved, no buses (their nodes are not the graph's), no ports.
    if given != n0
        || h.real != n0
        || h.ids.len() != n0
        || h.parent.len() != n0
        || h.edges.len() != e0
        || resolved.len() != e0
        || !g0.buses.is_empty()
        || !graph.buses.is_empty()
        || !graph.ports.is_empty()
    {
        return None;
    }
    let added_nodes: Vec<&arqlet_model::Node> = patches.iter().flat_map(|p| &p.nodes).collect();
    let added_edges: Vec<&arqlet_model::Edge> = patches
        .iter()
        .flat_map(|p| &p.edges)
        .filter(|e| e.target.is_some())
        .collect();
    let n = n0 + added_nodes.len();
    if graph.nodes.len() != n
        || graph.edges.len() != e0 + added_edges.len()
        || graph.nodes[n0..]
            .iter()
            .map(|x| &x.id)
            .ne(added_nodes.iter().map(|x| &x.id))
        || graph.edges[e0..]
            .iter()
            .map(|x| &x.id)
            .ne(added_edges.iter().map(|x| &x.id))
    {
        return None;
    }
    // The indices of the nodes the additions name: one pass over the old nodes (no index of every id is built).
    let mut needed: HashSet<&str> = HashSet::new();
    for node in &added_nodes {
        needed.extend(node.parent_id.as_deref());
    }
    for e in &added_edges {
        needed.insert(e.source.as_str());
        needed.extend(e.target.as_deref());
    }
    let mut at: HashMap<&str, usize> = HashMap::new();
    if !needed.is_empty() {
        for (i, node) in graph.nodes[..n0].iter().enumerate() {
            if needed.contains(node.id.as_str()) {
                at.insert(node.id.as_str(), i);
            }
        }
    }
    for (k, node) in added_nodes.iter().enumerate() {
        if at.insert(node.id.as_str(), n0 + k).is_some() {
            return None;
        }
    }
    // Nodes: the next indices; the root's slot of `links` stays last.
    let root = h.links.pop()?;
    h.children.resize(n, Vec::new());
    h.links.resize(n, Vec::new());
    h.links.push(root);
    for (k, node) in added_nodes.iter().enumerate() {
        let i = n0 + k;
        let parent = match node.parent_id.as_deref() {
            Some(p) => Some(*at.get(p)?),
            None => None,
        };
        h.parent.push(parent);
        match parent {
            Some(p) => h.children[p].push(i),
            None => h.roots.push(i),
        }
    }
    // Edges: appended in order, so each link's sum gets its terms in the order of a build. New links wait in `fresh` and are
    // merged once per container at the end (inserting each into the sorted list would be quadratic for a bulk append).
    let mut fresh: BTreeMap<usize, BTreeMap<(usize, usize), f64>> = BTreeMap::new();
    for (j, e) in added_edges.iter().enumerate() {
        let a = *at.get(e.source.as_str())?;
        let b = *at.get(e.target.as_deref()?)?;
        let w = e.count() as f64;
        h.edges.push((a, b));
        h.weights.push(w);
        resolved.push(u32::try_from(e0 + j).ok()?);
        add_link(&mut h, &mut fresh, a, b, w, n)?;
    }
    for (slot, links) in fresh {
        let list = &mut h.links[slot];
        list.extend(links.into_iter().map(|((x, y), w)| (x, y, w)));
        list.sort_unstable_by_key(|&(x, y, _)| (x, y));
    }
    h.ids = Ids::shared(graph, Vec::new());
    h.real = n;
    resolved.shrink_to_fit();
    Some(Base {
        grouped: Arc::new(Grouped::Shared {
            base: graph.clone(),
            tail: Vec::new(),
            resolved,
            parents: None,
        }),
        h: Arc::new(h),
        given: n,
    })
}

/// What `build` does for one edge: the link between the two children of the lowest common container that the ends lead to.
fn add_link(
    h: &mut Hierarchy,
    fresh: &mut BTreeMap<usize, BTreeMap<(usize, usize), f64>>,
    a: usize,
    b: usize,
    w: f64,
    n: usize,
) -> Option<()> {
    if a == b {
        return Some(());
    }
    let depth = |mut x: usize| {
        let mut d = 0usize;
        while let Some(p) = h.parent[x] {
            d += 1;
            x = p;
            if d > n {
                return None;
            }
        }
        Some(d)
    };
    let (mut u, mut v) = (a, b);
    let (mut du, mut dv) = (depth(u)?, depth(v)?);
    while du > dv {
        u = h.parent[u]?;
        du -= 1;
    }
    while dv > du {
        v = h.parent[v]?;
        dv -= 1;
    }
    if u == v {
        return Some(());
    }
    while h.parent[u] != h.parent[v] {
        u = h.parent[u]?;
        v = h.parent[v]?;
    }
    let slot = h.parent[u].unwrap_or(n);
    let key = (u.min(v), u.max(v));
    let list = &mut h.links[slot];
    match list.binary_search_by(|&(x, y, _)| (x, y).cmp(&key)) {
        Ok(i) => list[i].2 += w,
        // A link the build would start at `0.0 + w` and add to in edge order: the same in `fresh`.
        Err(_) => *fresh.entry(slot).or_default().entry(key).or_insert(0.0) += w,
    }
    Some(())
}
