//! Provisional (#448, step 6, ADR 0043 addendum): the memory budget of a scope session and the eviction of members back to stubs.
//!
//! A scope session may carry a **budget** (`{nodes?, bytes?}`, an option of `openScope` with `open: true`). When an expansion
//! would take the session over it, the session **evicts** members: the farthest first (hops over the members' edges and
//! containment, from the anchors or the subtree root and from the points of the expansion; ties by id), never what is pinned.
//! Pinned are the declared scope (it is the smallest part a session ever holds), what the host names (`keep`), the members the
//! expansion itself brings, and the member ancestors of all of these. A budget that cannot be met without evicting a pinned
//! member refuses the request, with the sizes. `evictScope` is the same eviction on the host's own say (`keep` or `drop`).
//!
//! An eviction is a function of the member set: the state after it (the edges among the kept members, the boundary, the stubs,
//! `reparented`) is derived from the members that stay and the nodes and edges the session knows, so a session that evicted a
//! part and expanded it again holds exactly what one that never evicted it holds. This module is pure; the session merges the
//! result through its patch path.
//!
//! **Bytes** are a portable model, not the heap: the heap of `memory` depends on the pointer width of the build, and which
//! members an eviction takes must be the same on every platform (native = WASM). The model counts a fixed cost per node and
//! edge plus the lengths of their strings, and the text length of the JSON of the stubs, the boundary and `reparented`; on a
//! 64-bit build it is within a factor of two of the counted heap of `memory::graph` (a test).
use super::expand::Expanded;
use super::*;
use arqlet_model::StableSort;
use arqlet_model::{GraphRead, Node as GNode};
use std::borrow::{Borrow, Cow};
use std::collections::{HashMap, HashSet};

/// What a node and an edge cost beside their strings (the portable model of the budget's `bytes`).
pub(crate) const NODE_FIXED: u64 = 112;
pub(crate) const EDGE_FIXED: u64 = 96;

/// The budget of a session: at most `nodes` members and/or `bytes` of the model in this module.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Budget {
    pub nodes: Option<u64>,
    pub bytes: Option<u64>,
}

/// Reads `{nodes?, bytes?}`: whole numbers of at least 1, at least one of the two, nothing else.
pub(crate) fn parse_budget(b: &Value) -> Result<Budget, String> {
    let Some(map) = b.as_object() else {
        return Err("a budget is an object {nodes?, bytes?}".into());
    };
    if let Some(k) = map.keys().find(|k| *k != "nodes" && *k != "bytes") {
        return Err(format!("unknown budget key {k:?} (nodes, bytes)"));
    }
    let get = |k: &str| -> Result<Option<u64>, String> {
        match map.get(k) {
            None | Some(Value::Null) => Ok(None),
            Some(x) => match x.as_u64() {
                Some(n) if n >= 1 => Ok(Some(n)),
                _ => Err(format!("{k} must be a whole number of at least 1")),
            },
        }
    };
    let budget = Budget {
        nodes: get("nodes")?,
        bytes: get("bytes")?,
    };
    if budget == Budget::default() {
        return Err("a budget needs nodes or bytes".into());
    }
    Ok(budget)
}

/// The budget of a session's scope (a scope that was loaded with a malformed one has none: `load` refuses those).
pub(crate) fn budget_of(p: &PartialScope) -> Option<Budget> {
    p.budget.as_ref().and_then(|b| parse_budget(b).ok())
}

/// What a scope session holds, in members and in the bytes of the portable model.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Sizes {
    pub nodes: u64,
    pub bytes: u64,
}

impl Sizes {
    pub fn json(&self) -> Value {
        json!({"nodes": self.nodes, "bytes": self.bytes})
    }

    fn within(&self, b: &Budget) -> bool {
        b.nodes.is_none_or(|n| self.nodes <= n) && b.bytes.is_none_or(|n| self.bytes <= n)
    }
}

/// The length of the compact JSON text of a value (without building it).
pub(crate) fn text_len(v: &Value) -> u64 {
    match v {
        Value::Null => 4,
        Value::Bool(b) => {
            if *b {
                4
            } else {
                5
            }
        }
        Value::Number(n) => n.to_string().len() as u64,
        Value::String(s) => s.len() as u64 + 2,
        Value::Array(l) => {
            2 + l.iter().map(text_len).sum::<u64>() + (l.len() as u64).saturating_sub(1)
        }
        Value::Object(m) => {
            2 + m
                .iter()
                .map(|(k, v)| k.len() as u64 + 3 + text_len(v))
                .sum::<u64>()
                + (m.len() as u64).saturating_sub(1)
        }
    }
}

pub(crate) fn node_bytes(n: &GNode) -> u64 {
    NODE_FIXED
        + (n.id.len() + n.kind.len() + n.label.len() + n.parent_id.as_ref().map_or(0, String::len))
            as u64
}

pub(crate) fn edge_bytes(e: &Edge) -> u64 {
    EDGE_FIXED
        + (e.id.len() + e.kind.len() + e.source.len() + e.target.as_ref().map_or(0, String::len))
            as u64
}

/// The size of a scope state: the members `nodes` with their `edges`, and the stubs, boundary and `reparented` of `p`.
pub(crate) fn sizes<N: Borrow<GNode>, E: Borrow<Edge>>(
    nodes: &[N],
    edges: &[E],
    p: &PartialScope,
) -> Sizes {
    let bytes = nodes.iter().map(|n| node_bytes(n.borrow())).sum::<u64>()
        + edges.iter().map(|e| edge_bytes(e.borrow())).sum::<u64>()
        + [&p.stubs, &p.boundary, &p.reparented]
            .iter()
            .flat_map(|l| l.iter())
            .map(text_len)
            .sum::<u64>();
    Sizes {
        nodes: nodes.len() as u64,
        bytes,
    }
}

fn text(b: &Value, k: &str) -> Option<String> {
    b.get(k).and_then(Value::as_str).map(str::to_string)
}

/// A scope state: the members with the parents they keep, their edges, and the scope record.
struct Derived {
    partial: PartialScope,
    nodes: Vec<GNode>,
    edges: Vec<Edge>,
}

/// The scope record without its three lists (stubs, boundary, `reparented`): the other fields are cloned, the lists, which are
/// the large part, are not (the new lists replace them).
fn light(p: &PartialScope) -> PartialScope {
    PartialScope {
        scope: p.scope.clone(),
        scope_key: p.scope_key.clone(),
        store_revision: p.store_revision.clone(),
        stubs: Vec::new(),
        boundary: Vec::new(),
        reparented: Vec::new(),
        expansions: p.expansions.clone(),
        budget: p.budget.clone(),
        evictions: p.evictions.clone(),
        auto_page: p.auto_page.clone(),
    }
}

/// What a derivation reads of the session and does not change with the members that go: the lookups by id, built once for a
/// state and shared by every derivation of it (the bisection of a budget derives the same state for several prefixes).
struct Index<'a> {
    subtree: bool,
    by_id: HashMap<&'a str, &'a GNode>,
    old_stubs: HashMap<&'a str, &'a Value>,
    waiting: HashMap<&'a str, &'a str>,
    /// Subtree scopes: the children of each node (members and old stubs), by their true parent.
    children: HashMap<&'a str, Vec<&'a str>>,
}

impl<'a> Index<'a> {
    fn new(p: &'a PartialScope, nodes: &[&'a GNode]) -> Result<Self, Value> {
        let subtree = matches!(parse_scope(&p.scope)?, Scope::Subtree(_));
        let by_id: HashMap<&str, &GNode> = nodes.iter().map(|n| (n.id.as_str(), *n)).collect();
        let old_stubs: HashMap<&str, &Value> = p
            .stubs
            .iter()
            .filter_map(|s| s["id"].as_str().map(|id| (id, s)))
            .collect();
        let waiting: HashMap<&str, &str> = p
            .reparented
            .iter()
            .filter_map(|r| Some((r["id"].as_str()?, r["parentId"].as_str()?)))
            .collect();
        let mut index = Index {
            subtree,
            by_id,
            old_stubs,
            waiting,
            children: HashMap::new(),
        };
        if subtree {
            // The cut of the containment: a child of a member that is no member is a stub (reason `child`).
            let mut children: HashMap<&str, Vec<&str>> = HashMap::new();
            for n in nodes {
                if let Some(Some(parent)) = index.true_parent(&n.id) {
                    children.entry(parent).or_default().push(n.id.as_str());
                }
            }
            for (id, s) in &index.old_stubs {
                if let Some(parent) = s["parentId"].as_str() {
                    children.entry(parent).or_default().push(id);
                }
            }
            index.children = children;
        }
        Ok(index)
    }

    /// The true parent of a member, or of a stub (`None`: the session does not know the node).
    fn true_parent(&self, id: &str) -> Option<Option<&'a str>> {
        if let Some(n) = self.by_id.get(id) {
            return Some(
                n.parent_id
                    .as_deref()
                    .or_else(|| self.waiting.get(id).copied()),
            );
        }
        self.old_stubs.get(id).map(|s| s["parentId"].as_str())
    }
}

/// The state of the session with the members `evict` taken out. `nodes` are the members as the session holds them (a parent
/// that is no member is cleared, `p.reparented` names it) and `edges` the edges among them. Every member that stays keeps its
/// edges: an edge to an evicted member is a boundary entry now (the evicted node a stub), an edge between two evicted members
/// is gone. The stubs are what the boundary, the cut containment (subtree scopes) and the ancestors outside the members make.
/// `index` is `Index::new(p, nodes)`.
fn derive(
    index: &Index,
    p: &PartialScope,
    nodes: &[&GNode],
    edges: &[&Edge],
    evict: &HashSet<&str>,
) -> Result<Derived, Value> {
    let kept = |id: &str| !evict.contains(id);
    let is_member = |id: &str| index.by_id.contains_key(id) && kept(id);

    let mut out_nodes: Vec<GNode> = Vec::with_capacity(nodes.len().saturating_sub(evict.len()));
    let mut reparented: BTreeMap<&str, &str> = BTreeMap::new();
    for n in nodes.iter().filter(|n| kept(&n.id)) {
        let mut n = (*n).clone();
        if let Some(Some(parent)) = index.true_parent(&n.id) {
            if is_member(parent) {
                n.parent_id = Some(parent.to_string());
            } else {
                reparented.insert(index.by_id[n.id.as_str()].id.as_str(), parent);
                n.parent_id = None;
            }
        }
        out_nodes.push(n);
    }

    let mut inner: Vec<Edge> = Vec::new();
    // An edge to an evicted member is an open end only when the scope follows its kind (#716).
    let followed = followed_kinds(&p.scope);
    // The boundary by edge id: what the edges make (new) and what the scope held for members that stay (kept as it is).
    let mut boundary: BTreeMap<&str, Cow<Value>> = BTreeMap::new();
    for e in edges {
        let source_in = is_member(&e.source);
        let target_in = e.target.as_deref().is_some_and(is_member);
        if source_in && target_in {
            inner.push((*e).clone());
        } else if (source_in || target_in) && follows(&followed, &e.kind) {
            let (member, direction, other) = if source_in {
                (e.source.as_str(), "out", e.target.as_deref())
            } else {
                (
                    e.target.as_deref().unwrap_or_default(),
                    "in",
                    Some(e.source.as_str()),
                )
            };
            let mut b = json!({"edge": e.id, "kind": e.kind, "source": e.source, "target": e.target,
                "member": member, "direction": direction, "end": "stub"});
            b["other"] = json!(other);
            if let Some(w) = e.weight {
                b["weight"] = json!(w);
            }
            boundary.insert(e.id.as_str(), Cow::Owned(b));
        }
    }
    for b in &p.boundary {
        if b["member"].as_str().is_some_and(is_member) {
            if let Some(id) = b["edge"].as_str() {
                boundary.insert(id, Cow::Borrowed(b));
            }
        }
    }
    inner.stable_sort_by(|a, b| a.id.cmp(&b.id));

    // The stubs: far ends of the boundary, the children a subtree cuts off, and the ancestors outside the members.
    let mut stubs: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for b in boundary.values() {
        if b["end"] == "stub" {
            if let Some(o) = b["other"].as_str() {
                stubs.entry(o).or_default().insert("boundary");
            }
        }
    }
    if index.subtree {
        for n in &out_nodes {
            for c in index.children.get(n.id.as_str()).into_iter().flatten() {
                if !is_member(c) {
                    stubs.entry(c).or_default().insert("child");
                }
            }
        }
    }
    let mut walked_up: HashSet<&str> = HashSet::new();
    let starts: Vec<&str> = out_nodes
        .iter()
        .map(|n| index.by_id[n.id.as_str()].id.as_str())
        .chain(stubs.keys().copied())
        .collect();
    for id in starts {
        let mut at = index.true_parent(id).flatten();
        let mut walked = BTreeSet::from([id]);
        while let Some(parent) = at {
            if !walked.insert(parent) {
                return Err(refusal(
                    "blockMismatch",
                    format!("node {id} is in a cycle of parents"),
                ));
            }
            if is_member(parent) {
                break;
            }
            stubs.entry(parent).or_default().insert("ancestor");
            if !walked_up.insert(parent) {
                break; // its chain is in already
            }
            at = match index.true_parent(parent) {
                Some(next) => next,
                None => {
                    return Err(refusal(
                        "blockMismatch",
                        format!(
                        "the parent chain of {id} names {parent}, which the session does not know"
                    ),
                    ))
                }
            };
        }
    }
    let mut stub_list: Vec<Value> = Vec::with_capacity(stubs.len());
    for (id, reasons) in &stubs {
        let described = if let Some(n) = index.by_id.get(id) {
            Some((
                n.kind.clone(),
                Some(n.label.clone()),
                index.true_parent(id).flatten().map(str::to_string),
            ))
        } else {
            index.old_stubs.get(id).map(|s| {
                (
                    text(s, "kind").unwrap_or_default(),
                    text(s, "label"),
                    text(s, "parentId"),
                )
            })
        };
        let Some((kind, label, parent)) = described else {
            return Err(refusal(
                "blockMismatch",
                format!("stub {id} is not known to the session"),
            ));
        };
        stub_list.push(
            json!({"id": id, "kind": kind, "label": label, "parentId": parent,
            "reasons": reasons, "adjacency": {"out": "notLoaded", "in": "notLoaded"}}),
        );
    }
    let mut partial = light(p);
    partial.stubs = stub_list;
    partial.boundary = boundary.into_values().map(Cow::into_owned).collect();
    partial.reparented = reparented
        .into_iter()
        .map(|(id, parent)| json!({"id": id, "parentId": parent}))
        .collect();
    Ok(Derived {
        partial,
        nodes: out_nodes,
        edges: inner,
    })
}

/// The members the declared scope holds: they are pinned (a session never holds less than what it was opened on). Computed
/// from the members and their edges, so it is the same after a `load`.
fn declared(
    p: &PartialScope,
    nodes: &[&GNode],
    edges: &[&Edge],
) -> Result<BTreeSet<String>, Value> {
    let ids: BTreeSet<&str> = nodes.iter().map(|n| n.id.as_str()).collect();
    let mut reached: BTreeSet<String> = BTreeSet::new();
    match parse_scope(&p.scope)? {
        Scope::Neighbourhood(s) => {
            let mut frontier: Vec<String> = s
                .anchors
                .iter()
                .filter(|a| ids.contains(a.as_str()))
                .cloned()
                .collect();
            reached.extend(frontier.iter().cloned());
            for _ in 0..s.hops {
                let at: BTreeSet<&str> = frontier.iter().map(String::as_str).collect();
                let mut next: BTreeSet<String> = BTreeSet::new();
                for e in edges {
                    if s.edge_types.as_ref().is_some_and(|t| !t.contains(&e.kind)) {
                        continue;
                    }
                    let Some(t) = e.target.as_deref() else {
                        continue;
                    };
                    if at.contains(e.source.as_str())
                        && s.direction != Direction::In
                        && !reached.contains(t)
                    {
                        next.insert(t.to_string());
                    }
                    if at.contains(t)
                        && s.direction != Direction::Out
                        && !reached.contains(&e.source)
                    {
                        next.insert(e.source.clone());
                    }
                }
                reached.extend(next.iter().cloned());
                frontier = next.into_iter().collect();
                if frontier.is_empty() {
                    break;
                }
            }
        }
        Scope::Labels(l) => {
            // The nodes of the kinds, all of them or those within `hops` edges of the anchors along paths of those kinds. A path
            // runs over members only, and an anchor that is no member (of another kind) joins them through the boundary entries
            // that name it as the far end, so the set is read again from the session's own state.
            let kind_of: BTreeMap<&str, &str> = nodes
                .iter()
                .map(|n| (n.id.as_str(), n.kind.as_str()))
                .collect();
            let in_kinds = |id: &str| {
                kind_of
                    .get(id)
                    .is_some_and(|k| l.kinds.iter().any(|x| x == k))
            };
            match &l.anchors {
                None => reached.extend(
                    nodes
                        .iter()
                        .filter(|n| in_kinds(&n.id))
                        .map(|n| n.id.clone()),
                ),
                Some(anchors) => {
                    let mut next_to: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
                    for e in edges {
                        if let Some(t) = e.target.as_deref() {
                            next_to.entry(e.source.as_str()).or_default().push(t);
                            next_to.entry(t).or_default().push(e.source.as_str());
                        }
                    }
                    for b in &p.boundary {
                        if let (Some(m), Some(o)) = (b["member"].as_str(), b["other"].as_str()) {
                            next_to.entry(m).or_default().push(o);
                            next_to.entry(o).or_default().push(m);
                        }
                    }
                    let mut seen: BTreeSet<&str> = anchors.iter().map(String::as_str).collect();
                    let mut frontier: Vec<&str> = seen.iter().copied().collect();
                    for _ in 0..l.hops {
                        let mut next: Vec<&str> = Vec::new();
                        for id in frontier {
                            for o in next_to.get(id).into_iter().flatten() {
                                if in_kinds(o) && seen.insert(o) {
                                    next.push(o);
                                }
                            }
                        }
                        frontier = next;
                    }
                    reached.extend(
                        seen.into_iter()
                            .filter(|id| in_kinds(id))
                            .map(str::to_string),
                    );
                }
            }
        }
        Scope::Expression(_) => {
            return Err(refusal(
                "scope",
                "this operation does not handle an expression scope yet (ADR 0050, step 1)".into(),
            ))
        }
        Scope::Subtree(s) => {
            if ids.contains(s.root.as_str()) {
                let mut kids: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
                for n in nodes {
                    if let Some(parent) = n.parent_id.as_deref() {
                        kids.entry(parent).or_default().push(n.id.as_str());
                    }
                }
                reached.insert(s.root.clone());
                let mut frontier = vec![s.root.as_str()];
                let mut d = 0usize;
                while !frontier.is_empty() && s.depth != Some(d) {
                    let mut next = Vec::new();
                    for id in &frontier {
                        for c in kids.get(id).into_iter().flatten() {
                            if reached.insert(c.to_string()) {
                                next.push(*c);
                            }
                        }
                    }
                    frontier = next;
                    d += 1;
                }
            }
        }
    }
    Ok(reached)
}

/// The members the declared scope starts from: the anchors, or the root; for a labels scope the members of the declared scope
/// (all of them are at distance 0: what an expansion brings is measured from them).
fn origins(p: &PartialScope, nodes: &[&GNode], edges: &[&Edge]) -> Result<Vec<String>, Value> {
    Ok(match parse_scope(&p.scope)? {
        Scope::Neighbourhood(s) => s.anchors,
        Scope::Subtree(s) => vec![s.root],
        Scope::Labels(_) => declared(p, nodes, edges)?.into_iter().collect(),
        Scope::Expression(_) => {
            return Err(refusal(
                "scope",
                "this operation does not handle an expression scope yet (ADR 0050, step 1)".into(),
            ))
        }
    })
}

/// Hops from `focus` over the members' edges and containment (both ways); a member that no path reaches has no entry.
fn distances(nodes: &[&GNode], edges: &[&Edge], focus: &BTreeSet<String>) -> BTreeMap<String, u64> {
    let mut next_to: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for e in edges {
        if let Some(t) = e.target.as_deref() {
            next_to.entry(e.source.as_str()).or_default().push(t);
            next_to.entry(t).or_default().push(e.source.as_str());
        }
    }
    for n in nodes {
        if let Some(parent) = n.parent_id.as_deref() {
            next_to.entry(parent).or_default().push(n.id.as_str());
            next_to.entry(n.id.as_str()).or_default().push(parent);
        }
    }
    let mut distance: BTreeMap<String, u64> = BTreeMap::new();
    let mut frontier: Vec<&str> = Vec::new();
    for n in nodes {
        if focus.contains(&n.id) {
            distance.insert(n.id.clone(), 0);
            frontier.push(n.id.as_str());
        }
    }
    let mut d = 0u64;
    while !frontier.is_empty() {
        d += 1;
        let mut next: Vec<&str> = Vec::new();
        for id in frontier {
            for o in next_to.get(id).into_iter().flatten() {
                if !distance.contains_key(*o) {
                    distance.insert(o.to_string(), d);
                    next.push(o);
                }
            }
        }
        frontier = next;
    }
    distance
}

/// `ids` and the members that contain them, up the chain.
fn with_ancestors(nodes: &[&GNode], ids: BTreeSet<String>) -> BTreeSet<String> {
    let parent: BTreeMap<&str, &str> = nodes
        .iter()
        .filter_map(|n| Some((n.id.as_str(), n.parent_id.as_deref()?)))
        .collect();
    let mut all = ids.clone();
    for id in &ids {
        let mut at = parent.get(id.as_str()).copied();
        while let Some(p) = at {
            if !all.insert(p.to_string()) {
                break;
            }
            at = parent.get(p).copied();
        }
    }
    all
}

fn budget_text(b: &Budget) -> String {
    match (b.nodes, b.bytes) {
        (Some(n), Some(y)) => format!("{n} nodes and {y} bytes"),
        (Some(n), None) => format!("{n} nodes"),
        (None, Some(y)) => format!("{y} bytes"),
        (None, None) => "unbounded".into(),
    }
}

fn refuse_budget(budget: &Budget, floor: Sizes, pinned_members: usize, wanted: Sizes) -> Value {
    json!({"ok": false, "error": "budget",
        "message": format!(
            "the budget ({}) cannot be met without evicting pinned members: the pinned part alone is {} nodes and {} bytes; nothing is applied",
            budget_text(budget), floor.nodes, floor.bytes),
        "budget": {"nodes": budget.nodes, "bytes": budget.bytes},
        "pinned": {"members": pinned_members, "nodes": floor.nodes, "bytes": floor.bytes},
        "wanted": wanted.json()})
}

/// Whether the members `nodes` and the scope `p` fit the budget: the refusal (`budget`, with the sizes) when they do not.
/// Used when a scope is opened: its own members are what the session never holds less than.
pub(crate) fn check_open(
    budget: &Budget,
    nodes: &[GNode],
    edges: &[Edge],
    p: &PartialScope,
) -> Result<Sizes, Value> {
    let size = sizes(nodes, edges, p);
    if size.within(budget) {
        return Ok(size);
    }
    Err(refuse_budget(budget, size, nodes.len(), size))
}

/// The old members that the reparenting of `expanded` changes, as copies with their new parent, by position in `nodes` (the
/// first entry of an id counts). Everything else is only borrowed (`after`).
fn repatched(nodes: &[&GNode], expanded: &Expanded) -> Vec<(usize, GNode)> {
    let mut parent_of: HashMap<&str, &String> = HashMap::new();
    for (id, parent) in &expanded.reparent {
        parent_of.entry(id.as_str()).or_insert(parent);
    }
    nodes
        .iter()
        .enumerate()
        .filter_map(|(at, n)| {
            let parent = parent_of.get(n.id.as_str())?;
            let mut n = (*n).clone();
            n.parent_id = Some((*parent).clone());
            Some((at, n))
        })
        .collect()
}

/// The members and edges of the session after `expanded` joins (the new members have their parents set), as references: into
/// `nodes` and `edges`, into `expanded`, and into `patched` (`repatched`) where a parent is set.
fn after<'a>(
    nodes: &[&'a GNode],
    edges: &[&'a Edge],
    expanded: &'a Expanded,
    patched: &'a [(usize, GNode)],
) -> (Vec<&'a GNode>, Vec<&'a Edge>) {
    let mut changed = patched.iter().peekable();
    let mut all: Vec<&GNode> = Vec::with_capacity(nodes.len() + expanded.nodes.len());
    for (at, n) in nodes.iter().enumerate() {
        match changed.next_if(|(p, _)| *p == at) {
            Some((_, c)) => all.push(c),
            None => all.push(n),
        }
    }
    all.extend(expanded.nodes.iter());
    let mut all_edges: Vec<&Edge> = edges.to_vec();
    all_edges.extend(expanded.edges.iter());
    (all, all_edges)
}

fn touches(e: &Edge, set: &BTreeSet<String>) -> bool {
    set.contains(&e.source) || e.target.as_ref().is_some_and(|t| set.contains(t))
}

/// Builds the merge of an eviction of `evict` (old members only) into `expanded` (the accepted expansion, or `None` for an
/// eviction alone), over the session's members `nodes` and `edges`. `reason` goes into `partial.evictions`.
fn merge(
    p: &PartialScope,
    nodes: &[&GNode],
    edges: &[&Edge],
    expanded: Option<Expanded>,
    evict: &BTreeSet<String>,
    reason: &str,
) -> Result<Expanded, Value> {
    let alone = expanded.is_none();
    let mut expanded = expanded.unwrap_or_else(|| Expanded {
        // The record is read from `p` itself (nothing of it is copied for an eviction alone).
        partial: PartialScope::default(),
        at: Vec::new(),
        nodes: Vec::new(),
        edges: Vec::new(),
        reparent: Vec::new(),
        remove: Vec::new(),
        orphan: Vec::new(),
        size: None,
        page: None,
    });
    let derived = {
        let patched = repatched(nodes, &expanded);
        let (all_nodes, all_edges) = after(nodes, edges, &expanded, &patched);
        let set: HashSet<&str> = evict.iter().map(String::as_str).collect();
        let source = if alone { p } else { &expanded.partial };
        let index = Index::new(source, &all_nodes)?;
        derive(&index, source, &all_nodes, &all_edges, &set)?
    };
    let mut partial = derived.partial;
    super::lens_retain::forget_evicted(&mut partial, evict);
    partial
        .evictions
        .push(json!({"ids": evict, "reason": reason}));
    // The nodes of the session whose parent leaves with the eviction stay on top (`reparented` names the parent).
    let orphan: Vec<String> = nodes
        .iter()
        .filter(|n| !evict.contains(&n.id))
        .filter(|n| n.parent_id.as_ref().is_some_and(|p| evict.contains(p)))
        .map(|n| n.id.clone())
        .collect();
    for n in &mut expanded.nodes {
        if n.parent_id.as_ref().is_some_and(|p| evict.contains(p)) {
            n.parent_id = None;
        }
    }
    expanded.edges.retain(|e| !touches(e, evict));
    expanded
        .reparent
        .retain(|(id, parent)| !evict.contains(id) && !evict.contains(parent));
    expanded.size = Some(sizes(&derived.nodes, &derived.edges, &partial));
    expanded.partial = partial;
    expanded.remove = evict.iter().cloned().collect();
    expanded.orphan = orphan;
    Ok(expanded)
}

/// The session's budget applied to an accepted expansion: unchanged when the result fits, otherwise the expansion with the
/// eviction that makes room merged into it (one patch, one revision). The members the expansion brings and its `at`, the
/// declared scope, `keep` and their member ancestors are pinned; the rest goes farthest first from the anchors (or root),
/// `at` and `keep`, ties by id, as few as it takes. A budget that does not fit around the pinned part is a `budget` refusal.
///
/// A budget in nodes alone needs no derivation to find the prefix: the members that stay are the members less the prefix, so
/// the shortest prefix that fits is the excess. A budget in bytes derives the state of a prefix, from one index of the session
/// shared by all the prefixes tried.
pub(crate) fn make_room<G: GraphRead>(
    p: &PartialScope,
    graph: &G,
    expanded: Expanded,
    keep: &[String],
) -> Result<Expanded, Value> {
    held(graph, |nodes, edges| {
        make_room_on(p, nodes, edges, expanded, keep)
    })
}

/// Runs `f` on the members and edges of `graph` as references, in order. Everything below works on these (a flat graph lends its
/// own, a compact one its decoded ones for the duration of the call).
fn held<G: GraphRead, R>(graph: &G, f: impl FnOnce(&[&GNode], &[&Edge]) -> R) -> R {
    let nodes: Vec<G::NodeRef<'_>> = graph.node_iter().collect();
    let edges: Vec<G::EdgeRef<'_>> = graph.edge_iter().collect();
    let nodes: Vec<&GNode> = nodes.iter().map(|n| &**n).collect();
    let edges: Vec<&Edge> = edges.iter().map(|e| &**e).collect();
    f(&nodes, &edges)
}

fn make_room_on(
    p: &PartialScope,
    nodes: &[&GNode],
    edges: &[&Edge],
    expanded: Expanded,
    keep: &[String],
) -> Result<Expanded, Value> {
    let Some(budget) = budget_of(p) else {
        return Ok(expanded);
    };
    let evict: BTreeSet<String> = {
        let patched = repatched(nodes, &expanded);
        let (all_nodes, all_edges) = after(nodes, edges, &expanded, &patched);
        let now = sizes(&all_nodes, &all_edges, &expanded.partial);
        if now.within(&budget) {
            let mut expanded = expanded;
            expanded.size = Some(now);
            return Ok(expanded);
        }
        let old: BTreeSet<&str> = nodes.iter().map(|n| n.id.as_str()).collect();
        let member: HashSet<&str> = all_nodes.iter().map(|n| n.id.as_str()).collect();
        let named = |ids: &[String]| -> Vec<String> {
            ids.iter()
                .filter(|i| member.contains(i.as_str()))
                .cloned()
                .collect()
        };
        let mut pinned: BTreeSet<String> = declared(&expanded.partial, &all_nodes, &all_edges)?;
        pinned.extend(named(keep));
        pinned.extend(named(&expanded.at));
        pinned.extend(expanded.nodes.iter().map(|n| n.id.clone()));
        let pinned = with_ancestors(&all_nodes, pinned);
        let mut focus: BTreeSet<String> = origins(&expanded.partial, &all_nodes, &all_edges)?
            .into_iter()
            .collect();
        focus.extend(named(keep));
        focus.extend(named(&expanded.at));
        let distance = distances(&all_nodes, &all_edges, &focus);
        let mut candidates: Vec<&str> = old
            .iter()
            .copied()
            .filter(|id| !pinned.contains(*id))
            .collect();
        // The farthest first (a member no path reaches is the farthest), ties by id.
        candidates.stable_sort_by(|a, b| {
            let (da, db) = (
                distance.get(*a).copied().unwrap_or(u64::MAX),
                distance.get(*b).copied().unwrap_or(u64::MAX),
            );
            db.cmp(&da).then(a.cmp(b))
        });
        // The shortest prefix of the candidates whose eviction fits, found by bisection: the whole list is tried first (for the
        // refusal), then the bounds close in on a prefix that fits. The members only fall with k, but the bytes need not (an
        // evicted member's edges become boundary entries, which cost more than the edge did), so the prefix found fits and is
        // the shortest when the sizes fall with k, as they do for a budget in nodes; otherwise it may be longer than the
        // shortest. Either way it is a function of the state and the request.
        let index = Index::new(&expanded.partial, &all_nodes)?;
        let fits = |k: usize| -> Result<(bool, Sizes), Value> {
            let set: HashSet<&str> = candidates[..k].iter().copied().collect();
            let derived = derive(&index, &expanded.partial, &all_nodes, &all_edges, &set)?;
            let size = sizes(&derived.nodes, &derived.edges, &derived.partial);
            Ok((size.within(&budget), size))
        };
        let refuse = || -> Result<Value, Value> {
            let (_, floor) = fits(candidates.len())?;
            Ok(refuse_budget(&budget, floor, pinned.len(), now))
        };
        let take = match budget {
            Budget {
                nodes: Some(limit),
                bytes: None,
            } => {
                let total = all_nodes.len() as u64;
                if total - candidates.len() as u64 > limit {
                    return Err(refuse()?);
                }
                (total.saturating_sub(limit)) as usize
            }
            _ => {
                if !fits(candidates.len())?.0 {
                    return Err(refuse()?);
                }
                let (mut low, mut high) = (0usize, candidates.len());
                while low < high {
                    let mid = low + (high - low) / 2;
                    if fits(mid)?.0 {
                        high = mid;
                    } else {
                        low = mid + 1;
                    }
                }
                high
            }
        };
        candidates[..take].iter().map(|s| s.to_string()).collect()
    };
    merge(p, nodes, edges, Some(expanded), &evict, "budget")
}

/// `evictScope`: what the request names, as a merge. `{keep: [ids]}` evicts every member that is not pinned or kept (the
/// declared scope, `keep` and their member ancestors stay); `{drop: [ids]}` evicts the members named (an id that is no member is
/// left out and reported as absent; a declared member is refused: `pinned`). Anything else is refused as malformed. The merge
/// is `None` when nothing is to go.
pub(crate) fn explicit<G: GraphRead>(
    p: &PartialScope,
    graph: &G,
    v: &Value,
) -> Result<(Option<Expanded>, Vec<String>), Value> {
    held(graph, |nodes, edges| explicit_on(p, nodes, edges, v))
}

fn explicit_on(
    p: &PartialScope,
    nodes: &[&GNode],
    edges: &[&Edge],
    v: &Value,
) -> Result<(Option<Expanded>, Vec<String>), Value> {
    let bad = |m: &str| refusal("scope", m.to_string());
    let strings = |key: &str| -> Result<Option<Vec<String>>, Value> {
        match v.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(x) => x
                .as_array()
                .and_then(|l| {
                    l.iter()
                        .map(|k| k.as_str().map(str::to_string))
                        .collect::<Option<Vec<_>>>()
                })
                .map(Some)
                .ok_or_else(|| bad(&format!("{key} must be a list of strings"))),
        }
    };
    let (keep, drop) = (strings("keep")?, strings("drop")?);
    let member: BTreeSet<&str> = nodes.iter().map(|n| n.id.as_str()).collect();
    let declared = declared(p, nodes, edges)?;
    let split = |ids: &[String]| -> (BTreeSet<String>, Vec<String>) {
        let (present, absent): (Vec<&String>, Vec<&String>) =
            ids.iter().partition(|i| member.contains(i.as_str()));
        (
            present.into_iter().cloned().collect(),
            absent.into_iter().cloned().collect(),
        )
    };
    let (evict, absent): (BTreeSet<String>, Vec<String>) = match (keep, drop) {
        (Some(_), Some(_)) | (None, None) => {
            return Err(bad("evictScope takes keep or drop (one of the two)"));
        }
        (Some(keep), None) => {
            let (named, absent) = split(&keep);
            let stays = with_ancestors(nodes, declared.iter().cloned().chain(named).collect());
            (
                nodes
                    .iter()
                    .map(|n| n.id.clone())
                    .filter(|id| !stays.contains(id))
                    .collect(),
                absent,
            )
        }
        (None, Some(drop)) => {
            let (named, absent) = split(&drop);
            let pinned: Vec<&String> = named.iter().filter(|i| declared.contains(*i)).collect();
            if !pinned.is_empty() {
                let mut e = refusal(
                    "pinned",
                    format!(
                        "{} of the members named belong to the declared scope and are never evicted: {}",
                        pinned.len(),
                        pinned
                            .iter()
                            .take(8)
                            .map(|s| s.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                );
                e["pinned"] = json!(pinned);
                return Err(e);
            }
            (named, absent)
        }
    };
    if evict.is_empty() {
        return Ok((None, absent));
    }
    Ok((
        Some(merge(p, nodes, edges, None, &evict, "explicit")?),
        absent,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The portable model is of the order of the heap that `memory::graph` counts on a 64-bit build (it is not a measurement).
    #[cfg(target_pointer_width = "64")]
    #[test]
    fn the_byte_model_is_of_the_order_of_the_counted_heap() {
        let nodes: Vec<Value> = (0..300)
            .map(|i| json!({"id": format!("node-{i}"), "kind": "service", "label": format!("Service number {i}")}))
            .collect();
        let edges: Vec<Value> = (0..600)
            .map(|i| json!({"id": format!("edge-{i}"), "kind": "calls", "source": format!("node-{}", i % 300), "target": format!("node-{}", (i * 7 + 1) % 300)}))
            .collect();
        let graph: Graph = serde_json::from_value(json!({"nodes": nodes, "edges": edges})).unwrap();
        let model = sizes(&graph.nodes, &graph.edges, &PartialScope::default()).bytes as f64;
        let heap = crate::memory::graph(&graph) as f64;
        let ratio = model / heap;
        assert!((0.5..=2.0).contains(&ratio), "model {model} heap {heap}");
    }

    #[test]
    fn budgets_are_read_strictly() {
        assert_eq!(
            parse_budget(&json!({"nodes": 5})).unwrap(),
            Budget {
                nodes: Some(5),
                bytes: None
            }
        );
        for bad in [
            json!({}),
            json!({"nodes": 0}),
            json!({"bytes": -1}),
            json!({"nodes": 1.5}),
            json!({"nodes": 1, "pages": 2}),
            json!(null),
            json!([1]),
        ] {
            assert!(parse_budget(&bad).is_err(), "{bad}");
        }
    }
}
