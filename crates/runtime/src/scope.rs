//! Provisional (#448, ADR 0043 section 4, ADR 0032 addendum 2026-12-11): a scoped context of a graph that lives in a store.
//!
//! `openScope` resolves a **scope** (step 1: a neighbourhood of `hops` hops around anchors; step 5a: a `subtree`, a root and its
//! descendants, whose demand also asks for the certified containment children) from **adjacency blocks that the
//! host supplies**, in the demand and resume protocol: a request without the blocks it needs answers
//! `{ok: false, error: "demand", demand: {blocks: [...], round}}`; the host loads them (`loadBlocks` of the storage adapter,
//! ADR 0042) and sends the request again with all the blocks it has. Each round is a fresh run on the blocks given: the core
//! keeps nothing between rounds and does no I/O. The answer carries the members as an ordinary graph, the **stubs** (nodes
//! outside the scope whose identity is known) and the **boundary edges** (every edge with exactly one member end, once, with
//! its direction), none of which the canonical graph holds. A boundary edge is never a resolved edge.
//!
//! `referenceBlocks` is the in-memory reference adapter: the blocks a store would answer for a demand, from a graph given
//! in the request. Pure; used by the tests, the playground and as the model for host adapters.
//!
//! Provisional: the names, the block shape and the answer may change before the scoped snapshot (step 3 of the plan).
use arqlet_model::{Edge, Graph, Node, PartialScope};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) mod evict;
pub(crate) mod expand;

/// The most hops a neighbourhood scope may have.
pub const MAX_HOPS: u64 = 16;
/// The most levels a subtree scope may reach below its root (`depth`, `moreDepth`): the same limit on every platform, as `MAX_HOPS`
/// is for hops (a `usize` is 32 bits in WASM, so a depth above 2^32 must not be read differently there; a host that wants the
/// whole tree leaves `depth` out). A tree this deep takes a round per level (the host caps the rounds).
pub const MAX_DEPTH: u64 = 65_536;
/// The most node ids one demand may name unless the request says otherwise (`maxDemand`); a larger one loads nothing.
pub const DEFAULT_MAX_DEMAND: usize = 10_000;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Block {
    on: String,
    ids: Vec<String>,
    #[serde(default)]
    revision: Value,
    #[serde(default)]
    complete: bool,
    #[serde(default)]
    nodes: Vec<Node>,
    #[serde(default)]
    edges: Vec<Edge>,
    /// The host's count of the edges of each id: `{id: {out, in}}`. Required for every id of the block, and checked.
    #[serde(default)]
    counts: BTreeMap<String, Counts>,
    /// The ids (of the block's own ids and of the far ends of its edges) the store does not have. With `nodes` this tells an
    /// omission from a real dangling edge: every id and every far end is in one of the two lists.
    #[serde(default, alias = "dangling")]
    missing: Vec<String>,
    /// Optional (step 5a): the containment children of ids, `{id: [child ids]}`. Present for the ids of a block that was
    /// demanded with `children: true`; certified by `childCounts` like the edges are by `counts`.
    #[serde(default)]
    children: BTreeMap<String, Vec<String>>,
    /// Optional (step 5a): the number of containment children of each id whose children the block states. An id with a count
    /// has its children certified; an id without one has none stated (an old block).
    #[serde(default)]
    child_counts: BTreeMap<String, usize>,
}

#[derive(Deserialize)]
struct Counts {
    out: usize,
    #[serde(rename = "in")]
    inn: usize,
}

#[derive(Clone, Copy, PartialEq)]
enum Direction {
    Out,
    In,
    Both,
}

struct Neighbourhood {
    anchors: Vec<String>,
    hops: usize,
    direction: Direction,
    edge_types: Option<BTreeSet<String>>,
}

/// Step 5a: a containment scope, the root and its descendants (down to `depth` levels below the root when given).
struct Subtree {
    root: String,
    depth: Option<usize>,
}

enum Scope {
    Neighbourhood(Neighbourhood),
    Subtree(Subtree),
}

fn refusal(code: &str, message: String) -> Value {
    json!({"ok": false, "error": code, "message": message})
}

fn parse_scope(scope: &Value) -> Result<Scope, Value> {
    let bad = |m: &str| refusal("scope", m.to_string());
    match scope["kind"].as_str() {
        Some("neighbourhood") => parse_neighbourhood(scope).map(Scope::Neighbourhood),
        Some("subtree") => {
            let root = scope["root"]
                .as_str()
                .ok_or_else(|| bad("a subtree scope needs a root (a node id)"))?;
            let depth = match scope.get("depth") {
                None | Some(Value::Null) => None,
                Some(d) => {
                    let d = d
                        .as_u64()
                        .ok_or_else(|| bad("depth must be a whole number"))?;
                    if d > MAX_DEPTH {
                        return Err(bad(&format!("depth over the limit of {MAX_DEPTH}")));
                    }
                    Some(d as usize)
                }
            };
            Ok(Scope::Subtree(Subtree {
                root: root.to_string(),
                depth,
            }))
        }
        Some(other) => Err(bad(&format!(
            "scope kind {other:?} is not supported yet (only \"neighbourhood\" and \"subtree\")"
        ))),
        None => Err(bad("a scope needs a kind")),
    }
}

fn parse_neighbourhood(scope: &Value) -> Result<Neighbourhood, Value> {
    let bad = |m: &str| refusal("scope", m.to_string());
    let anchors: BTreeSet<String> = scope["anchors"]
        .as_array()
        .ok_or_else(|| bad("a neighbourhood scope needs a list of anchors"))?
        .iter()
        .map(|a| a.as_str().map(str::to_string))
        .collect::<Option<_>>()
        .ok_or_else(|| bad("anchors must be strings"))?;
    if anchors.is_empty() {
        return Err(bad("a neighbourhood scope needs at least one anchor"));
    }
    let hops = scope["hops"]
        .as_u64()
        .ok_or_else(|| bad("a neighbourhood scope needs hops (a whole number)"))?;
    if hops > MAX_HOPS {
        return Err(bad(&format!("hops over the limit of {MAX_HOPS}")));
    }
    let direction = match scope.get("direction").and_then(Value::as_str) {
        None | Some("both") => Direction::Both,
        Some("out") => Direction::Out,
        Some("in") => Direction::In,
        Some(_) => return Err(bad("direction must be out, in or both")),
    };
    let edge_types = match scope.get("edgeTypes") {
        None | Some(Value::Null) => None,
        Some(t) => Some(
            t.as_array()
                .and_then(|l| {
                    l.iter()
                        .map(|k| k.as_str().map(str::to_string))
                        .collect::<Option<BTreeSet<_>>>()
                })
                .ok_or_else(|| bad("edgeTypes must be a list of strings"))?,
        ),
    };
    Ok(Neighbourhood {
        anchors: anchors.into_iter().collect(),
        hops: hops as usize,
        direction,
        edge_types,
    })
}

/// The canonical form of the scope (sorted keys through the value's map, sets sorted, defaults omitted, ADR 0032 section 1).
fn canonical(s: &Scope) -> Value {
    let s = match s {
        Scope::Neighbourhood(n) => n,
        Scope::Subtree(t) => {
            let mut v = json!({"kind": "subtree", "root": t.root});
            if let Some(d) = t.depth {
                v["depth"] = json!(d);
            }
            return v;
        }
    };
    let mut v = json!({"kind": "neighbourhood", "anchors": s.anchors, "hops": s.hops});
    match s.direction {
        Direction::Out => v["direction"] = json!("out"),
        Direction::In => v["direction"] = json!("in"),
        Direction::Both => {}
    }
    if let Some(types) = &s.edge_types {
        v["edgeTypes"] = json!(types);
    }
    v
}

/// What the blocks of a request add up to.
#[derive(Default)]
struct Loaded {
    nodes: BTreeMap<String, Node>,
    edges: BTreeMap<String, Edge>,
    /// The ids whose adjacency a block states complete, with the edges it listed for each.
    adjacency: BTreeMap<String, BTreeSet<String>>,
    /// The ids a block declares the store does not have.
    missing: BTreeSet<String>,
    /// The first block that carried each edge.
    edge_block: BTreeMap<String, usize>,
    /// The ids whose containment children a block certifies (`childCounts`), with the children it listed.
    children: BTreeMap<String, BTreeSet<String>>,
    /// The first block that carried each node.
    node_block: BTreeMap<String, usize>,
}

fn mismatch(index: usize, message: String) -> Value {
    let mut v = refusal("blockMismatch", message);
    v["block"] = json!(index);
    v
}

fn load_blocks(blocks: &[Block], revision: &mut Option<Value>) -> Result<Loaded, Value> {
    let mut loaded = Loaded::default();
    for (i, b) in blocks.iter().enumerate() {
        // The session reads one revision (ADR 0043 section 7): a block of another is stale and nothing is applied.
        match revision {
            Some(r) if *r != b.revision => {
                let mut v = refusal(
                    "stale",
                    format!(
                        "block {i} is for revision {}, the scope is read at {r}",
                        b.revision
                    ),
                );
                v["block"] = json!(i);
                return Err(v);
            }
            Some(_) => {}
            None => *revision = Some(b.revision.clone()),
        }
        if b.on != "adjacency" {
            return Err(mismatch(
                i,
                format!("block kind {:?} is not supported yet", b.on),
            ));
        }
        if !b.complete {
            return Err(mismatch(i, "a block must be marked complete".into()));
        }
        let ids: BTreeSet<&str> = b.ids.iter().map(String::as_str).collect();
        let block_nodes: BTreeMap<&str, &Node> =
            b.nodes.iter().map(|n| (n.id.as_str(), n)).collect();
        let declared: BTreeSet<&str> = b.missing.iter().map(String::as_str).collect();
        for m in &declared {
            if block_nodes.contains_key(m) || loaded.nodes.contains_key(*m) {
                return Err(mismatch(
                    i,
                    format!("node {m} is declared missing and carried as a node"),
                ));
            }
        }
        for n in &b.nodes {
            if loaded.missing.contains(&n.id) {
                return Err(mismatch(
                    i,
                    format!("node {} is declared missing by another block", n.id),
                ));
            }
            // A parent cycle (or a self-parent) never ends: refuse it.
            let mut at = n.parent_id.as_deref();
            let mut steps = 0;
            while let Some(p) = at {
                steps += 1;
                if steps > block_nodes.len() {
                    return Err(mismatch(
                        i,
                        format!("node {} is in a cycle of parents", n.id),
                    ));
                }
                at = block_nodes.get(p).and_then(|q| q.parent_id.as_deref());
            }
            // The parent chain of every node is in the block, so that `parentId` is never dangling.
            if let Some(p) = n.parent_id.as_deref() {
                if !block_nodes.contains_key(p) {
                    return Err(mismatch(
                        i,
                        format!(
                            "node {} names parent {p}, which the block does not carry",
                            n.id
                        ),
                    ));
                }
            }
            if let Some(known) = loaded.nodes.get(&n.id) {
                if known != n {
                    return Err(mismatch(i, format!("node {} differs between blocks", n.id)));
                }
            } else {
                loaded.nodes.insert(n.id.clone(), n.clone());
                loaded.node_block.insert(n.id.clone(), i);
            }
        }
        // The containment children (step 5a), certified like the edges: the count is the host's, the list is checked against it
        // and against every node of the block that names the id as its parent.
        if let Some(id) = b
            .children
            .keys()
            .find(|id| !b.child_counts.contains_key(*id))
        {
            return Err(mismatch(
                i,
                format!("children listed for {id}, which has no childCounts"),
            ));
        }
        // The block's nodes by parent, once (not a search of every node for every id with a count).
        let mut by_parent: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for n in &b.nodes {
            if let Some(p) = n.parent_id.as_deref() {
                by_parent.entry(p).or_default().push(n.id.as_str());
            }
        }
        let mut child_sets: BTreeMap<&str, BTreeSet<String>> = BTreeMap::new();
        for (id, count) in &b.child_counts {
            if !ids.contains(id.as_str()) || !block_nodes.contains_key(id.as_str()) {
                return Err(mismatch(
                    i,
                    format!("childCounts for {id}, which is not an existing id of the block"),
                ));
            }
            let list = b.children.get(id).map(Vec::as_slice).unwrap_or_default();
            let set: BTreeSet<String> = list.iter().cloned().collect();
            if set.len() != list.len() || *count != list.len() {
                return Err(mismatch(
                    i,
                    format!(
                        "node {id}: the host counts {count} children, the block lists {}",
                        set.len()
                    ),
                ));
            }
            for c in &set {
                match block_nodes.get(c.as_str()) {
                    Some(n) if n.parent_id.as_deref() == Some(id.as_str()) => {}
                    _ => {
                        return Err(mismatch(
                            i,
                            format!(
                                "child {c} of {id} is not a node of the block with that parent"
                            ),
                        ))
                    }
                }
            }
            if let Some(n) = by_parent
                .get(id.as_str())
                .and_then(|l| l.iter().find(|n| !set.contains(**n)))
            {
                return Err(mismatch(
                    i,
                    format!("node {n} has parent {id}, which does not list it as a child"),
                ));
            }
            child_sets.insert(id.as_str(), set);
        }
        for (id, set) in child_sets {
            if let Some(known) = loaded.children.get(id) {
                if *known != set {
                    return Err(mismatch(
                        i,
                        format!("blocks disagree on the children of node {id}"),
                    ));
                }
            } else {
                loaded.children.insert(id.to_string(), set);
            }
        }
        // Every id and every far end exists (is a node of the block) or is declared missing: an omission is refused, a real
        // dangling edge is told by the host.
        let known = |id: &str| block_nodes.contains_key(id) || declared.contains(id);
        for id in &ids {
            if !known(id) {
                return Err(mismatch(
                    i,
                    format!("id {id} is neither a node of the block nor declared missing"),
                ));
            }
            if !b.counts.contains_key(*id) {
                return Err(mismatch(
                    i,
                    format!("the block gives no counts for id {id}"),
                ));
            }
        }
        if let Some(extra) = b.counts.keys().find(|k| !ids.contains(k.as_str())) {
            return Err(mismatch(
                i,
                format!("counts for {extra}, which is no id of the block"),
            ));
        }
        let mut incident: BTreeMap<&str, BTreeSet<String>> =
            ids.iter().map(|id| (*id, BTreeSet::new())).collect();
        for e in &b.edges {
            let ends = [Some(e.source.as_str()), e.target.as_deref()];
            if !ends.iter().flatten().any(|end| ids.contains(end)) {
                return Err(mismatch(
                    i,
                    format!("edge {} touches none of the ids of the block", e.id),
                ));
            }
            if let Some(end) = ends.iter().flatten().find(|end| !known(end)) {
                return Err(mismatch(
                    i,
                    format!(
                        "edge {} has the end {end}, which is neither a node of the block nor declared missing",
                        e.id
                    ),
                ));
            }
            for end in ends.iter().flatten() {
                if let Some(set) = incident.get_mut(end) {
                    set.insert(e.id.clone());
                }
            }
            if let Some(known) = loaded.edges.get(&e.id) {
                if known != e {
                    return Err(mismatch(i, format!("edge {} differs between blocks", e.id)));
                }
            } else {
                loaded.edges.insert(e.id.clone(), e.clone());
                loaded.edge_block.insert(e.id.clone(), i);
            }
        }
        for (id, c) in &b.counts {
            let out = b.edges.iter().filter(|e| e.source == *id).count();
            let inn = b
                .edges
                .iter()
                .filter(|e| e.target.as_deref() == Some(id.as_str()))
                .count();
            if (out, inn) != (c.out, c.inn) {
                return Err(mismatch(
                    i,
                    format!(
                        "node {id}: the host counts {} out and {} in, the block carries {out} and {inn}",
                        c.out, c.inn
                    ),
                ));
            }
        }
        loaded
            .missing
            .extend(declared.iter().map(|m| m.to_string()));
        for (id, edges) in incident {
            if let Some(known) = loaded.adjacency.get(id) {
                if *known != edges {
                    return Err(mismatch(
                        i,
                        format!("blocks disagree on the edges of node {id}"),
                    ));
                }
            } else {
                loaded.adjacency.insert(id.to_string(), edges);
            }
        }
    }
    // A node any block carries is among the children of its parent wherever that parent's children are certified.
    for n in loaded.nodes.values() {
        if let Some(set) = n.parent_id.as_ref().and_then(|p| loaded.children.get(p)) {
            if !set.contains(&n.id) {
                return Err(mismatch(
                    loaded.node_block.get(&n.id).copied().unwrap_or(0),
                    format!(
                        "node {} has parent {}, whose children the store lists without it",
                        n.id,
                        n.parent_id.as_deref().unwrap_or_default()
                    ),
                ));
            }
        }
    }
    // An edge any block carries is in the adjacency of each of its ends whose adjacency is complete.
    for e in loaded.edges.values() {
        for end in [Some(e.source.as_str()), e.target.as_deref()]
            .into_iter()
            .flatten()
        {
            if let Some(set) = loaded.adjacency.get(end) {
                if !set.contains(&e.id) {
                    return Err(mismatch(
                        loaded.edge_block.get(&e.id).copied().unwrap_or(0),
                        format!(
                            "edge {} is missing from the complete adjacency of {end}",
                            e.id
                        ),
                    ));
                }
            }
        }
    }
    Ok(loaded)
}

/// `openScope`: the members, stubs and boundary edges of a neighbourhood scope, or the demand for the blocks it still needs.
pub fn open_scope_response(v: &Value) -> Value {
    match open_scope(v) {
        Ok(v) | Err(v) => v,
    }
}

fn open_scope(v: &Value) -> Result<Value, Value> {
    let scope = parse_scope(&v["scope"])?;
    let round = v["round"].as_u64().unwrap_or(0);
    let max_demand = v["maxDemand"].as_u64().map_or(DEFAULT_MAX_DEMAND, |m| {
        usize::try_from(m).unwrap_or(usize::MAX)
    });
    let blocks: Vec<Block> = match v.get("blocks") {
        None | Some(Value::Null) => Vec::new(),
        Some(b) => serde_json::from_value(b.clone())
            .map_err(|e| refusal("blockMismatch", format!("blocks are malformed: {e}")))?,
    };
    let mut revision = v.get("revision").filter(|r| !r.is_null()).cloned();
    let loaded = load_blocks(&blocks, &mut revision)?;

    let depth: BTreeMap<String, usize> = match &scope {
        Scope::Neighbourhood(scope) => traverse_neighbourhood(scope, &loaded, round, max_demand)?,
        Scope::Subtree(t) => traverse_subtree(t, &loaded, round, max_demand)?,
    };
    open_scope_from(&scope, &loaded, depth, revision, round)
}

/// The traversal of a neighbourhood: one depth per round. The adjacency of every member is needed (to know its boundary), the
/// far ends of the members at depth < hops are the next depth.
fn traverse_neighbourhood(
    scope: &Neighbourhood,
    loaded: &Loaded,
    round: u64,
    max_demand: usize,
) -> Result<BTreeMap<String, usize>, Value> {
    let mut depth: BTreeMap<String, usize> = BTreeMap::new();
    let mut frontier: Vec<String> = scope.anchors.clone();
    for a in &frontier {
        depth.insert(a.clone(), 0);
    }
    for d in 0..=scope.hops {
        let missing: Vec<String> = frontier
            .iter()
            .filter(|id| !loaded.adjacency.contains_key(*id))
            .cloned()
            .collect();
        if !missing.is_empty() {
            if missing.len() > max_demand {
                return Err(json!({"ok": false, "error": "demandTooLarge",
                    "message": "the demand is over the limit; nothing is loaded",
                    "demandSize": missing.len(), "maxDemand": max_demand}));
            }
            return Err(json!({"ok": false, "error": "demand",
                "demand": {"blocks": [{"on": "adjacency", "ids": missing, "direction": "both"}], "round": round.saturating_add(1)},
                "demandSize": missing.len()}));
        }
        if d == 0 {
            if let Some(a) = frontier.iter().find(|a| !loaded.nodes.contains_key(*a)) {
                return Err(refusal(
                    "unknownAnchor",
                    format!("the store has no node {a}"),
                ));
            }
        }
        if d == scope.hops {
            break;
        }
        let mut next: BTreeSet<String> = BTreeSet::new();
        for id in &frontier {
            for eid in &loaded.adjacency[id] {
                let e = &loaded.edges[eid];
                if scope
                    .edge_types
                    .as_ref()
                    .is_some_and(|t| !t.contains(&e.kind))
                {
                    continue;
                }
                let mut other = |o: Option<&str>| {
                    if let Some(o) = o {
                        if loaded.nodes.contains_key(o) && !depth.contains_key(o) {
                            next.insert(o.to_string());
                        }
                    }
                };
                if e.source == *id && scope.direction != Direction::In {
                    other(e.target.as_deref());
                }
                if e.target.as_deref() == Some(id.as_str()) && scope.direction != Direction::Out {
                    other(Some(e.source.as_str()));
                }
            }
        }
        for n in &next {
            depth.insert(n.clone(), d + 1);
        }
        frontier = next.into_iter().collect();
    }
    Ok(depth)
}

/// The traversal of a subtree: one level of containment per round. A level needs the adjacency and the certified children of
/// each of its nodes (the demand carries `children: true`); the next level is the children not yet reached. Stops at `depth`.
fn traverse_subtree(
    scope: &Subtree,
    loaded: &Loaded,
    round: u64,
    max_demand: usize,
) -> Result<BTreeMap<String, usize>, Value> {
    let mut depth: BTreeMap<String, usize> = BTreeMap::from([(scope.root.clone(), 0)]);
    let mut frontier: Vec<String> = vec![scope.root.clone()];
    let mut d = 0usize;
    loop {
        if d == 0 && loaded.missing.contains(&scope.root) {
            return Err(refusal(
                "unknownAnchor",
                format!("the store has no node {}", scope.root),
            ));
        }
        let missing: Vec<String> = frontier
            .iter()
            .filter(|id| !loaded.adjacency.contains_key(*id) || !loaded.children.contains_key(*id))
            .cloned()
            .collect();
        if !missing.is_empty() {
            if missing.len() > max_demand {
                return Err(json!({"ok": false, "error": "demandTooLarge",
                    "message": "the demand is over the limit; nothing is loaded",
                    "demandSize": missing.len(), "maxDemand": max_demand}));
            }
            return Err(json!({"ok": false, "error": "demand",
                "demand": {"blocks": [{"on": "adjacency", "ids": missing, "direction": "both", "children": true}], "round": round.saturating_add(1)},
                "demandSize": missing.len()}));
        }
        if scope.depth == Some(d) {
            break;
        }
        let next: BTreeSet<String> = frontier
            .iter()
            .flat_map(|id| loaded.children[id].iter())
            .filter(|c| !depth.contains_key(*c))
            .cloned()
            .collect();
        if next.is_empty() {
            break;
        }
        d += 1;
        for n in &next {
            depth.insert(n.clone(), d);
        }
        frontier = next.into_iter().collect();
    }
    Ok(depth)
}

/// The answer of an opened scope from the members (`depth` holds their ids): their edges, the boundary, the stubs.
fn open_scope_from(
    scope: &Scope,
    loaded: &Loaded,
    depth: BTreeMap<String, usize>,
    revision: Option<Value>,
    round: u64,
) -> Result<Value, Value> {
    // The members; their edges; the boundary.
    let member = |id: &str| depth.contains_key(id);
    let mut member_nodes = Vec::new();
    let mut reparented = Vec::new();
    for id in depth.keys() {
        let mut n = loaded.nodes[id].clone();
        if let Some(p) = n.parent_id.clone() {
            if !member(&p) {
                reparented.push(json!({"id": id, "parentId": p}));
                n.parent_id = None;
            }
        }
        member_nodes.push(n);
    }
    let mut inner: Vec<&Edge> = Vec::new();
    let mut boundary = Vec::new();
    let mut stubs: BTreeMap<String, BTreeSet<&str>> = BTreeMap::new();
    let mut counts: BTreeMap<(String, &str, &str), usize> = BTreeMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for id in depth.keys() {
        for eid in &loaded.adjacency[id] {
            if !seen.insert(eid.as_str()) {
                continue;
            }
            let e = &loaded.edges[eid];
            let target_in = e.target.as_deref().is_some_and(member);
            let source_in = member(&e.source);
            if source_in && target_in {
                inner.push(e);
                continue;
            }
            // Exactly one end is a member (the edge is in the adjacency of one at least). The direction is the member's.
            let (member_id, direction, other) = if source_in {
                (e.source.as_str(), "out", e.target.as_deref())
            } else {
                (
                    e.target.as_deref().unwrap_or_default(),
                    "in",
                    Some(e.source.as_str()),
                )
            };
            let end = match other {
                None => "noTarget",
                Some(o) if loaded.nodes.contains_key(o) => {
                    stubs.entry(o.to_string()).or_default().insert("boundary");
                    "stub"
                }
                Some(_) => "unresolved", // declared missing by the host (certified in `load_blocks`)
            };
            *counts
                .entry((member_id.to_string(), direction, end))
                .or_default() += 1;
            let mut b = json!({"edge": e.id, "kind": e.kind, "source": e.source, "target": e.target,
                "member": member_id, "direction": direction, "end": end});
            if end != "noTarget" {
                b["other"] = json!(other);
            }
            if let Some(w) = e.weight {
                b["weight"] = json!(w);
            }
            boundary.push(b);
        }
    }
    // A subtree cut by its depth: the children of its members that are not members are stubs (reason "child"), so that the cut
    // is never silent and an expansion can start at them.
    if matches!(scope, Scope::Subtree(_)) {
        for id in depth.keys() {
            for c in &loaded.children[id] {
                if !member(c) {
                    stubs.entry(c.clone()).or_default().insert("child");
                }
            }
        }
    }
    // Containment closure: the ancestors outside the scope, of members and of stubs, are stubs too.
    let chain_of: Vec<String> = depth.keys().cloned().chain(stubs.keys().cloned()).collect();
    for id in chain_of {
        let mut at = loaded.nodes[&id].parent_id.clone();
        let mut walked = BTreeSet::from([id.clone()]);
        while let Some(p) = at {
            if !walked.insert(p.clone()) {
                return Err(refusal(
                    "blockMismatch",
                    format!("node {id} is in a cycle of parents"),
                ));
            }
            if !member(&p) {
                stubs.entry(p.clone()).or_default().insert("ancestor");
            }
            at = loaded.nodes.get(&p).and_then(|n| n.parent_id.clone());
        }
    }
    boundary.sort_by(|a, b| a["edge"].as_str().cmp(&b["edge"].as_str()));
    inner.sort_by(|a, b| a.id.cmp(&b.id));
    let stub_list: Vec<Value> = stubs
        .iter()
        .map(|(id, reasons)| {
            let n = &loaded.nodes[id];
            json!({"id": id, "kind": n.kind, "label": n.label, "parentId": n.parent_id,
                "reasons": reasons, "adjacency": {"out": "notLoaded", "in": "notLoaded"}})
        })
        .collect();
    let counts: Vec<Value> = counts
        .into_iter()
        .map(|((node, direction, end), count)| json!({"node": node, "direction": direction, "end": end, "count": count}))
        .collect();
    let complete = boundary.is_empty() && stub_list.is_empty();
    let reason = if !boundary.is_empty() {
        "frontier"
    } else {
        "stubs"
    };
    let mut completeness =
        json!({"complete": complete, "stubs": stub_list.len(), "boundary": boundary.len()});
    if !complete {
        completeness["reason"] = json!(reason);
    }
    let canonical = canonical(scope);
    Ok(json!({
        "ok": true,
        "revision": revision,
        "scope": canonical,
        "scopeKey": canonical.to_string(),
        "graph": {"nodes": member_nodes, "edges": inner},
        "reparented": reparented,
        "stubs": stub_list,
        "boundary": boundary,
        "boundaryCounts": counts,
        "completeness": completeness,
        "rounds": round,
    }))
}

/// `referenceBlocks`: the in-memory reference adapter. `{graph, revision, demands: [{on: "adjacency", ids}]}` answers
/// `{ok, revision, blocks}`: for each demand the nodes of the ids, of the far ends of their edges and of all their ancestors,
/// every edge incident to an id (the adjacency, in both directions), the counts of every id, and the ids and far ends the
/// graph does not have (`missing`), marked complete. A parent cycle is refused (`blockMismatch`).
pub fn reference_blocks_response(v: &Value) -> Value {
    let graph = match serde_json::from_value::<Graph>(v["graph"].clone()) {
        Ok(g) => g,
        Err(e) => return refusal("graph", e.to_string()),
    };
    let Some(demands) = v["demands"].as_array() else {
        return refusal("demands", "demands must be a list".into());
    };
    let nodes: BTreeMap<&str, &Node> = graph.nodes.iter().map(|n| (n.id.as_str(), n)).collect();
    let revision = v.get("revision").cloned().unwrap_or(Value::Null);
    let mut blocks = Vec::new();
    for d in demands {
        if d["on"].as_str() != Some("adjacency") {
            return refusal("demands", "only adjacency demands are known".into());
        }
        let Some(ids) = d["ids"]
            .as_array()
            .and_then(|l| l.iter().map(Value::as_str).collect::<Option<BTreeSet<_>>>())
        else {
            return refusal("demands", "ids must be a list of strings".into());
        };
        let edges: Vec<&Edge> = graph
            .edges
            .iter()
            .filter(|e| {
                ids.contains(e.source.as_str())
                    || e.target.as_deref().is_some_and(|t| ids.contains(t))
            })
            .collect();
        let mut wanted: BTreeSet<&str> = ids
            .iter()
            .copied()
            .filter(|i| nodes.contains_key(i))
            .collect();
        for e in &edges {
            for end in [Some(e.source.as_str()), e.target.as_deref()]
                .into_iter()
                .flatten()
            {
                if nodes.contains_key(end) {
                    wanted.insert(end);
                }
            }
        }
        // Step 5a: with `children: true` the block certifies the containment children of the ids that exist.
        let mut children: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        if d["children"].as_bool() == Some(true) {
            for id in ids.iter().filter(|i| nodes.contains_key(*i)) {
                children.insert(id, Vec::new());
            }
            for n in &graph.nodes {
                if let Some(list) = n.parent_id.as_deref().and_then(|p| children.get_mut(p)) {
                    list.push(n.id.as_str());
                    wanted.insert(n.id.as_str());
                }
            }
            for list in children.values_mut() {
                list.sort_unstable();
            }
        }
        let mut with_ancestors = wanted.clone();
        for id in &wanted {
            let mut at = nodes[id].parent_id.as_deref();
            let mut walked = BTreeSet::from([*id]);
            while let Some(p) = at {
                if !walked.insert(p) {
                    return refusal(
                        "blockMismatch",
                        format!("node {id} is in a cycle of parents"),
                    );
                }
                with_ancestors.insert(p);
                at = nodes.get(p).and_then(|n| n.parent_id.as_deref());
            }
        }
        let counts: BTreeMap<&str, Value> = ids
            .iter()
            .map(|id| {
                let out = edges.iter().filter(|e| e.source == *id).count();
                let inn = edges
                    .iter()
                    .filter(|e| e.target.as_deref() == Some(*id))
                    .count();
                (*id, json!({"out": out, "in": inn}))
            })
            .collect();
        // Every id and far end the graph does not have: the host's statement that it does not exist (a real dangling edge).
        let mut missing: BTreeSet<&str> = ids
            .iter()
            .copied()
            .filter(|i| !nodes.contains_key(i))
            .collect();
        for e in &edges {
            for end in [Some(e.source.as_str()), e.target.as_deref()]
                .into_iter()
                .flatten()
            {
                if !nodes.contains_key(end) {
                    missing.insert(end);
                }
            }
        }
        let mut block = json!({
            "on": "adjacency", "ids": ids, "missing": missing, "direction": "both", "revision": revision, "complete": true,
            "nodes": with_ancestors.iter().filter_map(|i| nodes.get(i)).collect::<Vec<_>>(),
            "edges": edges,
            "counts": counts,
        });
        if d["children"].as_bool() == Some(true) {
            block["childCounts"] = json!(children
                .iter()
                .map(|(id, l)| (*id, l.len()))
                .collect::<BTreeMap<_, _>>());
            block["children"] = json!(children);
        }
        blocks.push(block);
    }
    json!({"ok": true, "revision": revision, "blocks": blocks})
}

// ---- Step 2: a session on a scope (#448, ADR 0043 addendum 2026-12-11) ----

/// The scope of an `openScope` answer, as a session keeps it. `None` when the answer is not an answer of an opened scope.
pub(crate) fn partial_of(answer: &Value) -> Option<PartialScope> {
    let list = |k: &str| answer.get(k).and_then(Value::as_array).cloned();
    Some(PartialScope {
        scope: answer.get("scope")?.clone(),
        scope_key: answer.get("scopeKey")?.as_str()?.to_string(),
        store_revision: answer.get("revision").cloned().unwrap_or(Value::Null),
        stubs: list("stubs")?,
        boundary: list("boundary")?,
        reparented: list("reparented")?,
        expansions: Vec::new(),
        budget: None,
        evictions: Vec::new(),
    })
}

/// The edges across the cut of a scope, as the scene draws them (`openEnds`): one per `boundary` entry. An entry that does not
/// read as one (a replica's snapshot that was edited by hand) is left out rather than guessed.
pub(crate) fn boundary_ends(p: &PartialScope) -> Vec<arqlet_scene::open_ends::BoundaryEnd> {
    use arqlet_scene::open_ends::{BoundaryEnd, OpenEndDirection, OpenEndKind};
    p.boundary
        .iter()
        .filter_map(|b| {
            let text = |k: &str| b.get(k).and_then(Value::as_str).map(str::to_string);
            Some(BoundaryEnd {
                edge: text("edge")?,
                kind: text("kind").unwrap_or_default(),
                member: text("member")?,
                direction: match b.get("direction")?.as_str()? {
                    "out" => OpenEndDirection::Out,
                    "in" => OpenEndDirection::In,
                    _ => return None,
                },
                end: match b.get("end")?.as_str()? {
                    "stub" => OpenEndKind::Stub,
                    "unresolved" => OpenEndKind::Unresolved,
                    "noTarget" => OpenEndKind::NoTarget,
                    _ => return None,
                },
                other: text("other"),
            })
        })
        .collect()
}

const EVICTIONS_SHAPE: &str =
    "load: partial.evictions entries must be objects with an `ids` array of strings and a `reason`";

fn evictions_shaped(list: &[Value]) -> bool {
    list.iter().all(|e| {
        e["reason"].is_string()
            && e["ids"]
                .as_array()
                .is_some_and(|ids| ids.iter().all(Value::is_string))
    })
}

/// The shapes of a snapshot's `partial` that deserialization alone would refuse with a message about a struct (or accept, a
/// null `storeRevision`): checked on the snapshot's JSON before it is read into its type.
pub(crate) fn check_partial_shape(snapshot: &Value) -> Result<(), String> {
    let Some(r) = snapshot.get("partial").filter(|r| !r.is_null()) else {
        return Ok(());
    };
    if !r["scopeKey"].is_string() {
        return Err("load: partial.scopeKey must be a string".into());
    }
    if r["storeRevision"].is_null() {
        return Err("load: partial.storeRevision is missing or null".into());
    }
    for key in ["stubs", "boundary"] {
        if !r[key].is_array() {
            return Err(format!("load: partial.{key} must be an array"));
        }
    }
    if let Some(list) = r.get("expansions").filter(|x| !x.is_null()) {
        let Some(list) = list.as_array() else {
            return Err("load: partial.expansions must be an array".into());
        };
        if list.iter().any(|e| !e.is_object() || !e["at"].is_array()) {
            return Err(
                "load: partial.expansions entries must be objects with an `at` array".into(),
            );
        }
    }
    if let Some(b) = r.get("budget").filter(|x| !x.is_null()) {
        evict::parse_budget(b).map_err(|m| format!("load: partial.budget: {m}"))?;
    }
    if let Some(list) = r.get("evictions").filter(|x| !x.is_null()) {
        if !list.as_array().is_some_and(|l| evictions_shaped(l)) {
            return Err(EVICTIONS_SHAPE.into());
        }
    }
    Ok(())
}

/// A scope that a `load` brings is refused when it cannot be what `openScope` made (a host's mistake or a damaged snapshot,
/// never applied silently). Cost: one pass over the stubs and the boundary, and over the nodes of the graph.
pub(crate) fn validate_partial(p: &PartialScope, graph: &Graph) -> Result<(), String> {
    if p.store_revision.is_null() {
        return Err("load: partial.storeRevision is missing or null".into());
    }
    if let Some(b) = &p.budget {
        evict::parse_budget(b).map_err(|m| format!("load: partial.budget: {m}"))?;
    }
    if !evictions_shaped(&p.evictions) {
        return Err(EVICTIONS_SHAPE.into());
    }
    let mut stub_ids = BTreeSet::new();
    for stub in &p.stubs {
        let id = stub["id"]
            .as_str()
            .ok_or("load: partial.stubs entries need a string id")?;
        stub_ids.insert(id);
    }
    let mut members = BTreeSet::new();
    for entry in &p.boundary {
        let member = entry["member"]
            .as_str()
            .ok_or("load: partial.boundary entries need a string member")?;
        members.insert(member);
    }
    let mut found = 0;
    for node in &graph.nodes {
        if stub_ids.contains(node.id.as_str()) {
            return Err(format!(
                "load: partial.stubs names {}, which is a node of the graph (a stub is outside the scope)",
                node.id
            ));
        }
        if members.contains(node.id.as_str()) {
            found += 1;
        }
    }
    if found != members.len() {
        let missing = members
            .iter()
            .find(|m| !graph.nodes.iter().any(|n| n.id == **m))
            .copied()
            .unwrap_or_default();
        return Err(format!(
            "load: partial.boundary names the member {missing}, which is not in the graph"
        ));
    }
    Ok(())
}

/// Whether the session holds all the scope there is: no stub and no boundary edge.
pub(crate) fn is_complete(p: &PartialScope) -> bool {
    p.stubs.is_empty() && p.boundary.is_empty()
}

/// The refusal of a request that names a store revision other than the one the session was read at (never applied silently).
pub(crate) fn check_store_revision(p: &PartialScope, request: &Value) -> Result<(), String> {
    match request.get("storeRevision") {
        None | Some(Value::Null) => Ok(()),
        Some(r) if *r == p.store_revision => Ok(()),
        Some(r) => Err(format!(
            "stale: the request is for store revision {r}, the scope session was read at {} (open the scope again at the new revision)",
            p.store_revision
        )),
    }
}

/// Adds `completeness` to the answer of a read of a scoped session (`query`, `neighbourhood`, `details`, `find`, `trace`):
/// `{complete, storeRevision, reason?, openEnds?, boundaryNodes?, boundary?}`.
/// - `neighbourhood` and `details` are exact: `complete` is false (`reason: "boundary"`) exactly when a member the result
///   expanded from has an edge the session does not hold (a member at a distance below `hops`, through a direction and an edge
///   kind the request follows; for `details` the node itself). `details` lists those edges as `boundary` entries: they are not
///   resolved edges, and the node's `incoming` and `outgoing` count only the resolved ones.
/// - `find`, `trace` and `query` read the whole scope, so they are partial (`reason: "scope"`) whenever the scope is; `openEnds`
///   counts the cut edges of the members the result names (`find` matches, `trace` path) and `boundaryNodes` lists those members.
///
/// An answer that is an error is left as it is.
pub(crate) fn annotate(p: &PartialScope, request: &Value, answer: &mut Value) {
    if answer["ok"].as_bool() == Some(false) || !answer.is_object() {
        return;
    }
    let strs = |v: &Value| -> Vec<String> {
        v.as_array()
            .map(|l| {
                l.iter()
                    .filter_map(|x| x.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default()
    };
    let op = request["op"].as_str().unwrap_or_default();
    let touched: BTreeSet<String>;
    let mut follows: Box<dyn Fn(&Value) -> bool> = Box::new(|_| true);
    let (reason, list_entries) = match op {
        "neighbourhood" => {
            let hops = request["hops"].as_u64().unwrap_or(1);
            let direction = request["direction"].as_str().unwrap_or("both").to_string();
            let kinds: Option<BTreeSet<String>> = request
                .get("edgeKinds")
                .filter(|k| k.is_array())
                .map(|k| strs(k).into_iter().collect());
            // The members the search expanded from: at a distance below `hops`.
            touched = match answer["hops"].as_object() {
                Some(map) => map
                    .iter()
                    .filter(|(_, d)| d.as_u64().is_some_and(|d| d < hops))
                    .map(|(id, _)| id.clone())
                    .collect(),
                None => strs(&answer["nodes"]).into_iter().collect(),
            };
            follows = Box::new(move |b: &Value| {
                (direction == "both" || b["direction"].as_str() == Some(direction.as_str()))
                    && kinds
                        .as_ref()
                        .is_none_or(|k| b["kind"].as_str().is_some_and(|x| k.contains(x)))
            });
            ("boundary", false)
        }
        "details" => {
            touched = answer["node"]["id"]
                .as_str()
                .map(|id| BTreeSet::from([id.to_string()]))
                .unwrap_or_default();
            ("boundary", true)
        }
        "find" => {
            touched = answer["matches"]
                .as_array()
                .map(|m| {
                    m.iter()
                        .filter_map(|x| x["id"].as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            ("scope", false)
        }
        "trace" => {
            touched = strs(&answer["nodes"]).into_iter().collect();
            ("scope", false)
        }
        "query" => {
            touched = BTreeSet::new();
            ("scope", false)
        }
        _ => return,
    };
    let entries: Vec<&Value> = p
        .boundary
        .iter()
        .filter(|b| b["member"].as_str().is_some_and(|m| touched.contains(m)) && follows(b))
        .collect();
    let complete = if reason == "boundary" {
        entries.is_empty()
    } else {
        is_complete(p)
    };
    let mut c = json!({"complete": complete, "storeRevision": p.store_revision});
    if !complete {
        c["reason"] = json!(reason);
    }
    if !entries.is_empty() {
        c["openEnds"] = json!(entries.len());
        if list_entries {
            c["boundary"] = json!(entries);
        } else {
            let nodes: BTreeSet<&str> = entries
                .iter()
                .filter_map(|b| b["member"].as_str())
                .collect();
            c["boundaryNodes"] = json!(nodes);
        }
    }
    answer["completeness"] = c;
}
