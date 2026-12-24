//! Provisional (ADR 0044, stage 8a): the graph a query reads on a scope session that demands its missing frontier.
//!
//! The session holds its members, the stubs (nodes outside the scope whose identity is known) and every boundary edge with its
//! far end's id. A query that follows an edge to a stub reaches a node whose adjacency the session does not hold: an **open
//! end**. The host loads the adjacency of those stubs as blocks of the contract of ADR 0043 (step 1) and sends them with the
//! request; this module certifies them against the session and builds, **for this request only**, the graph the query reads:
//! the members, the stubs and the nodes of the blocks, every edge the session or a block states, and which nodes are still open.
//! Nothing of it is kept: the session, its revision and its change log are not touched (ADR 0044 section 3).
//!
//! - A member is complete, whatever its boundary count: its edges are the internal ones and its boundary entries. A boundary entry
//!   whose far end is `unresolved` or `noTarget` is a certified dangling edge and is not an edge of the graph (as an unresolved edge
//!   is not on a full session).
//! - A stub no block resolved is open: the graph holds the edges that name it (to members and, from blocks, to other nodes), never
//!   an invented one.
//! - A node a block resolved (it is among the block's `ids`) is complete, and so are its edges: every block is certified alone, the
//!   edges it lists for a member must be the session's, and the boundary entries that name the node must be in the block.
//!
//! Nodes and edges are ordered by id, so the order a walk meets them in is a function of ids, not of the order of the blocks.
use super::*;
use arqlet_model::{NodeShape, SharedVec};

/// What `build` makes of a session and the blocks of one request.
// The fields the query reads are unused without its feature (a lens reads the graph and its ends).
#[cfg_attr(not(feature = "query"), allow(dead_code))]
pub(crate) struct Overlay {
    pub graph: Graph,
    /// The ids of the open ends: nodes that are not members and that no block resolved.
    pub open: BTreeSet<String>,
    /// The ids a block declared the store does not have.
    pub absent: BTreeSet<String>,
    /// The ids of the nodes that are not members, and of the edges the session's graph does not hold: their properties are not the
    /// session's content (a read of them is told in the answer).
    pub outside_nodes: BTreeSet<String>,
    pub outside_edges: BTreeSet<String>,
    /// How many nodes and edges the blocks carry.
    pub loaded_nodes: usize,
    pub loaded_edges: usize,
}

fn text(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(Value::as_str).map(str::to_string)
}

/// The refusal of a request for another store revision than the session was read at (never applied silently).
fn stale(p: &PartialScope, request_revision: &Value) -> Value {
    let mut e = refusal(
        "stale",
        format!(
            "the request is for store revision {request_revision}, the scope session was read at {} (open the scope again at the new revision)",
            p.store_revision
        ),
    );
    e["storeRevision"] = p.store_revision.clone();
    e
}

/// The overlay of the request `v` over the session `p` with the members `members`. The refusals are the `Err`: `stale` (a request
/// or a block of another store revision) and `blockMismatch` (a block that contradicts the session or itself). The session is not
/// touched.
///
/// `members` is any `GraphRead` (a flat graph, or a compact one); `shell` makes the graph's other fields (`Graph::shell`: options,
/// buses, memberships), which a list-only reader does not have; the overlay's graph is the shell with the merged lists.
pub(crate) fn build<G: arqlet_model::GraphRead>(
    p: &PartialScope,
    members: &G,
    shell: impl FnOnce() -> Graph,
    v: &Value,
) -> Result<Overlay, Value> {
    for key in ["revision", "storeRevision"] {
        if let Some(r) = v.get(key).filter(|r| !r.is_null()) {
            if *r != p.store_revision {
                return Err(stale(p, r));
            }
        }
    }
    // A cursor or a left-out set of the first page (ADR 0044 addendum) is of the revision it was made at.
    for token in [
        &v["demand"]["leftOut"],
        &v["demand"]["after"],
        // The token of the rows the store gave for a walk (ADR 0052, provisional).
        &v["continued"]["token"],
    ] {
        if let Some(r) = token.get("storeRevision").filter(|r| !r.is_null()) {
            if *r != p.store_revision {
                return Err(stale(p, r));
            }
        }
    }
    let blocks = parse_blocks(v)?;
    let mut revision = Some(p.store_revision.clone());
    let loaded = load_blocks(&blocks, &mut revision).map_err(|mut e| {
        if e["error"] == "stale" {
            e["storeRevision"] = p.store_revision.clone();
        }
        e
    })?;

    let held_nodes: Vec<G::NodeRef<'_>> = members.node_iter().collect();
    let member_nodes: BTreeMap<&str, &Node> =
        held_nodes.iter().map(|n| (n.id.as_str(), &**n)).collect();
    let held_edges: Vec<G::EdgeRef<'_>> = members.edge_iter().collect();
    let member_edges: BTreeSet<&str> = held_edges.iter().map(|e| e.id.as_str()).collect();
    let stubs: BTreeMap<String, &Value> = p
        .stubs
        .iter()
        .filter_map(|s| text(s, "id").map(|id| (id, s)))
        .collect();
    let reparented: BTreeMap<String, String> = p
        .reparented
        .iter()
        .filter_map(|r| Some((text(r, "id")?, text(r, "parentId")?)))
        .collect();

    let followed = followed_kinds(&p.scope);
    // The edges of each member as the session holds them (complete): its internal edges and every boundary entry.
    let mut session_edges: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for e in &held_edges {
        session_edges
            .entry(e.source.clone())
            .or_default()
            .insert(e.id.clone());
        if let Some(t) = e.target.as_ref() {
            session_edges
                .entry(t.clone())
                .or_default()
                .insert(e.id.clone());
        }
    }
    // The boundary entries whose far end is a stub, by stub: the edges a block of that stub has to list.
    let mut boundary_of: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut boundary_edges: BTreeMap<String, &Value> = BTreeMap::new();
    for b in &p.boundary {
        let (Some(edge), Some(member)) = (text(b, "edge"), text(b, "member")) else {
            continue;
        };
        session_edges
            .entry(member)
            .or_default()
            .insert(edge.clone());
        if b["end"] == "stub" {
            if let Some(other) = text(b, "other") {
                boundary_of.entry(other).or_default().insert(edge.clone());
            }
            boundary_edges.insert(edge, b);
        }
    }

    // A block states the adjacency of the ids it names; it must agree with the session on what the session holds.
    for (id, listed) in &loaded.adjacency {
        let block = loaded.node_block.get(id).copied().unwrap_or(0);
        if let Some(member) = member_nodes.get(id.as_str()) {
            let mine = session_edges.get(id).cloned().unwrap_or_default();
            // The session holds no edge across its cut of a kind it does not follow (#716), and a block lists every kind.
            let listed: BTreeSet<String> = listed
                .iter()
                .filter(|e| mine.contains(*e) || follows(&followed, &loaded.edges[*e].kind))
                .cloned()
                .collect();
            if mine != listed {
                return Err(mismatch(
                    block,
                    format!("the block's edges of member {id} differ from the session's: the store changed under one revision"),
                ));
            }
            if let Some(n) = loaded.nodes.get(id) {
                let parent = reparented.get(id).or(member.parent_id.as_ref());
                if n.kind != member.kind
                    || n.label != member.label
                    || n.parent_id.as_ref() != parent
                {
                    return Err(mismatch(
                        block,
                        format!("the block's node {id} differs from the session's member"),
                    ));
                }
            }
            continue;
        }
        // Another node: the boundary entries that name it are in its block, and every edge of the block that reaches a member is
        // one the session holds (a member's adjacency is complete there).
        if let Some(want) = boundary_of.get(id) {
            if let Some(missing) = want.iter().find(|e| !listed.contains(*e)) {
                return Err(mismatch(
                    block,
                    format!("the block of {id} lacks the edge {missing}, which the session's boundary names"),
                ));
            }
        }
        for eid in listed {
            let e = &loaded.edges[eid];
            if !follows(&followed, &e.kind) {
                continue;
            }
            let far = if e.source == *id {
                e.target.as_deref()
            } else {
                Some(e.source.as_str())
            };
            if let Some(f) = far.filter(|f| member_nodes.contains_key(*f)) {
                let held = session_edges.get(f).is_some_and(|set| set.contains(eid));
                if !held {
                    return Err(mismatch(
                        block,
                        format!("the block of {id} has the edge {eid} to member {f}, which the session does not hold"),
                    ));
                }
            }
        }
    }

    // The nodes: members (with the parent the store has), stubs, and the nodes the blocks carry.
    let mut nodes: BTreeMap<String, Node> = BTreeMap::new();
    for n in &held_nodes {
        let mut n: Node = (**n).clone();
        if let Some(parent) = reparented.get(&n.id) {
            n.parent_id = Some(parent.clone());
        }
        nodes.insert(n.id.clone(), n);
    }
    for (id, s) in &stubs {
        let node = Node {
            apex: Default::default(),
            points: None,
            id: id.clone(),
            kind: text(s, "kind").unwrap_or_default(),
            label: text(s, "label").unwrap_or_default(),
            parent_id: text(s, "parentId"),
            shape: NodeShape::default(),
        };
        if let Some(b) = loaded.nodes.get(id) {
            if b.kind != node.kind || b.label != node.label || b.parent_id != node.parent_id {
                return Err(mismatch(
                    loaded.node_block.get(id).copied().unwrap_or(0),
                    format!("the block's node {id} differs from the session's stub"),
                ));
            }
        }
        // The block's node where a block has it: a stub record has no shape.
        nodes.insert(id.clone(), loaded.nodes.get(id).cloned().unwrap_or(node));
    }
    for (id, n) in &loaded.nodes {
        nodes.entry(id.clone()).or_insert_with(|| n.clone());
    }

    // The edges: the session's, and the blocks'. An edge whose end the store does not have (declared missing, or no target) is not
    // an edge of the graph, as on a full session.
    let mut edges: BTreeMap<String, Edge> = BTreeMap::new();
    for e in &held_edges {
        edges.insert(e.id.clone(), (**e).clone());
    }
    for (id, b) in &boundary_edges {
        let edge = Edge {
            id: id.clone(),
            kind: text(b, "kind").unwrap_or_default(),
            source: text(b, "source").unwrap_or_default(),
            target: text(b, "target"),
            weight: b
                .get("weight")
                .and_then(Value::as_u64)
                .and_then(|w| u32::try_from(w).ok()),
        };
        edges.insert(id.clone(), edge);
    }
    for (id, e) in &loaded.edges {
        if let Some(held) = edges.get(id) {
            if held.kind != e.kind || held.source != e.source || held.target != e.target {
                return Err(mismatch(
                    loaded.edge_block.get(id).copied().unwrap_or(0),
                    format!("the block's edge {id} differs from the session's"),
                ));
            }
            continue;
        }
        // An edge of a kind the scope does not follow is not read (#716); the completeness record names the kinds that were.
        if !follows(&followed, &e.kind) {
            continue;
        }
        let ends_exist = nodes.contains_key(&e.source)
            && e.target.as_ref().is_some_and(|t| nodes.contains_key(t))
            && !loaded.missing.contains(&e.source)
            && e.target
                .as_ref()
                .is_none_or(|t| !loaded.missing.contains(t));
        if ends_exist {
            edges.insert(id.clone(), e.clone());
        }
    }

    // A node is open when it is not a member and no block resolved it.
    let open: BTreeSet<String> = nodes
        .keys()
        .filter(|id| !member_nodes.contains_key(id.as_str()) && !loaded.adjacency.contains_key(*id))
        .cloned()
        .collect();
    let outside_nodes: BTreeSet<String> = nodes
        .keys()
        .filter(|id| !member_nodes.contains_key(id.as_str()))
        .cloned()
        .collect();
    let outside_edges: BTreeSet<String> = edges
        .keys()
        .filter(|id| !member_edges.contains(id.as_str()))
        .cloned()
        .collect();
    let loaded_nodes = loaded.nodes.len();
    let loaded_edges = loaded.edges.len();

    let mut graph = shell();
    graph.nodes = nodes.into_values().collect();
    graph.edges = SharedVec::from(edges.into_values().collect::<Vec<_>>());
    Ok(Overlay {
        graph,
        open,
        absent: loaded.missing.clone(),
        outside_nodes,
        outside_edges,
        loaded_nodes,
        loaded_edges,
    })
}
