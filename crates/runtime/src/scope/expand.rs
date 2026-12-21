//! Provisional (#448, step 4, ADR 0043 addendum): the expansion of a scope session, `expandScope`.
//!
//! A scope session already holds the complete adjacency of every member (the edges among members in its graph, every edge across
//! the cut in `boundary`), so an expansion asks the host only for the adjacency of the nodes that are **not yet** members, in the
//! demand and resume protocol of `openScope`. When the blocks are there, the new members are the nodes the traversal reaches; the
//! boundary entries whose far end became a member turn into ordinary edges (carried in full by the new member's block), the
//! stubs, the boundary, `reparented` and the counts are recomputed, and the session's scope key does not move.
//!
//! This module is pure: it reads the session's scope and graph and the request, and answers the new scope and what to merge.
use super::*;
use arqlet_model::StableSort;

/// What an accepted expansion adds, for the session to merge.
pub(crate) struct Expanded {
    pub partial: PartialScope,
    /// The new members (a parent that is no member is cleared; `reparented` names it).
    pub nodes: Vec<Node>,
    /// The edges that are internal now and were not in the graph, sorted by id.
    pub edges: Vec<Edge>,
    /// Members of the session whose true parent became a member: `(id, parentId)`.
    pub reparent: Vec<(String, String)>,
    /// The nodes the request expanded from (resolved ids; empty for an eviction alone).
    pub at: Vec<String>,
    /// Step 6: the members of the session that go back to stubs (the eviction merged into this change), sorted.
    pub remove: Vec<String>,
    /// Step 6: members that stay whose parent is among `remove`; they go to the top (the stub is their parent now).
    pub orphan: Vec<String>,
    /// Step 6: the sizes after the change, when a budget or an eviction measured them.
    pub size: Option<super::evict::Sizes>,
    /// Step 6b (#584): the page the expansion brought (`{limit, after?, next, remaining, unloaded}`), when it was paged.
    pub page: Option<Value>,
}

pub(crate) enum Outcome {
    /// The traversal reaches no node that is not a member already: nothing changes (not even the revision).
    Nothing,
    Expanded(Box<Expanded>),
}

/// A labels scope's expansion (step 5b): the declared scope and the kinds that join (the requested ones that the scope does not
/// declare already).
struct LabelsRequest {
    declared: Labels,
    /// The kinds that earlier expansions added (`partial.expansions[*].moreKinds`): part of the scope as it stands.
    earlier: Vec<String>,
    more_kinds: Vec<String>,
}

struct Request {
    at: Vec<String>,
    /// A labels scope: its declared scope and the kinds to add.
    labels: Option<LabelsRequest>,
    /// Whether `at` (with `hops`) is expanded: always, unless a labels scope is asked only for `moreKinds`.
    use_at: bool,
    /// Edge hops (neighbourhood scopes) or levels of containment below `at` (subtree scopes).
    hops: usize,
    /// Whether the request expands a subtree scope, by containment.
    subtree: bool,
    direction: Direction,
    edge_types: Option<BTreeSet<String>>,
    /// Step 6b (#584): the page of the first hop (`limit`, `after`) and the cap of the step (`maxNew`).
    page: Page,
    /// Step 6d: the session's `autoPage` `(above, page)`, when it applies to this request (`at` with `hops: 1` and no page of its own).
    auto_page: Option<(usize, usize)>,
}

/// Step 6b (#584, provisional): how many of the neighbours of `at` an expansion brings, and from where. Paging is by edge id.
#[derive(Clone, Default)]
struct Page {
    /// The most new members the first hop brings (a page).
    limit: Option<usize>,
    /// The cursor of the page before: the id of the last edge it consumed.
    after: Option<String>,
    /// The step is refused (`expansionTooLarge`, with the size) when its first hop would bring more new members than this.
    max_new: Option<usize>,
}

impl Page {
    fn is_set(&self) -> bool {
        self.limit.is_some() || self.after.is_some() || self.max_new.is_some()
    }
}

/// `limit`, `after` and `maxNew` of a request.
fn parse_page(v: &Value) -> Result<Page, Value> {
    let bad = |m: &str| refusal("scope", m.to_string());
    let whole = |key: &str| -> Result<Option<usize>, Value> {
        match v.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(x) => x
                .as_u64()
                .filter(|n| *n >= 1)
                .and_then(|n| usize::try_from(n.min(u64::from(u32::MAX))).ok())
                .map(Some)
                .ok_or_else(|| bad(&format!("{key} must be a whole number of at least 1"))),
        }
    };
    let after = match v.get("after") {
        None | Some(Value::Null) => None,
        Some(a) => Some(
            a.as_str()
                .ok_or_else(|| bad("after must be a cursor (the `next` of a page)"))?
                .to_string(),
        ),
    };
    let page = Page {
        limit: whole("limit")?,
        after,
        max_new: whole("maxNew")?,
    };
    if page.after.is_some() && page.limit.is_none() {
        return Err(bad("after is the cursor of a page: it needs limit"));
    }
    Ok(page)
}

/// What `autoPage` proposes as the default when the owner accepts it (ADR 0043 step 6d).
const AUTO_PAGE_ABOVE: u64 = 500;
const AUTO_PAGE_PAGE: u64 = 250;

/// Reads the `autoPage` of `openScope`: `true` (the proposed values), `{above?, page?}` (whole numbers of at least 1, a missing key
/// takes the proposed value) or `false`/`null` (off, `None`). The result is the canonical `{above, page}` the session stores.
pub(crate) fn parse_auto_page(a: &Value) -> Result<Option<Value>, String> {
    let (mut above, mut page, mut page_given) = (AUTO_PAGE_ABOVE, AUTO_PAGE_PAGE, false);
    match a {
        Value::Null | Value::Bool(false) => return Ok(None),
        Value::Bool(true) => {}
        Value::Object(map) => {
            if let Some(k) = map.keys().find(|k| *k != "above" && *k != "page") {
                return Err(format!("unknown autoPage key {k:?} (above, page)"));
            }
            for (key, slot) in [("above", &mut above), ("page", &mut page)] {
                match map.get(key) {
                    None | Some(Value::Null) => {}
                    Some(x) => match x.as_u64() {
                        // As `limit` (`parse_page`): a larger number counts as the largest one.
                        Some(n) if n >= 1 => {
                            *slot = n.min(u64::from(u32::MAX));
                            page_given |= key == "page";
                        }
                        _ => {
                            return Err(format!(
                                "autoPage {key} must be a whole number of at least 1"
                            ))
                        }
                    },
                }
            }
        }
        _ => return Err("autoPage is true, false or an object {above?, page?}".into()),
    }
    // A page over `above` is refused: a hub just over the threshold would get a page larger than itself. A page left out is at most `above`.
    if !page_given {
        page = page.min(above);
    }
    if page > above {
        return Err(format!(
            "autoPage page ({page}) is over above ({above}): a page is at most the size that is paged"
        ));
    }
    Ok(Some(json!({"above": above, "page": page})))
}

/// What a session stores of its `autoPage` (`partial.autoPage`): `None` for the default (above 500, page 250; also what a record without
/// the key means, so snapshots of earlier versions get the default), `false` for a session that opted out, else the canonical `{above, page}`.
pub(crate) fn stored_auto_page(a: &Value) -> Result<Option<Value>, String> {
    Ok(match parse_auto_page(a)? {
        None => Some(Value::Bool(false)),
        Some(v) if v == json!({"above": AUTO_PAGE_ABOVE, "page": AUTO_PAGE_PAGE}) => None,
        Some(v) => Some(v),
    })
}

/// The `(above, page)` of a session's `autoPage`, `None` when it is off.
fn auto_page_of(p: &PartialScope) -> Option<(usize, usize)> {
    // Read through the parser: a loaded `true` or `{above: 5}` is the option it says, never an inert one (`load` keeps what it was given).
    let default = json!({"above": AUTO_PAGE_ABOVE, "page": AUTO_PAGE_PAGE});
    let a = match &p.auto_page {
        None => default,
        Some(v) => parse_auto_page(v).ok()??,
    };
    let n = |k: &str| usize::try_from(a.get(k)?.as_u64()?).ok();
    Some((n("above")?, n("page")?))
}

fn text(b: &Value, k: &str) -> Option<String> {
    b.get(k).and_then(Value::as_str).map(str::to_string)
}

fn parse(p: &PartialScope, v: &Value) -> Result<Request, Value> {
    let bad = |m: &str| refusal("scope", m.to_string());
    let strings = |x: &Value, what: &str| -> Result<Vec<String>, Value> {
        x.as_array()
            .and_then(|l| {
                l.iter()
                    .map(|k| k.as_str().map(str::to_string))
                    .collect::<Option<Vec<_>>>()
            })
            .ok_or_else(|| bad(&format!("{what} must be a list of strings")))
    };
    let labels = match parse_scope(&p.scope)? {
        Scope::Subtree(declared) => return parse_subtree(p, v, &declared),
        Scope::Labels(l) => Some(l),
        Scope::Neighbourhood(_) => None,
        Scope::Expression(_) => {
            return Err(bad(
                "expandScope does not handle an expression scope yet (ADR 0050, step 1): open it again with a larger rule",
            ))
        }
    };
    if labels.is_some() {
        // A labels scope grows by `at` with `hops` (as a neighbourhood does) and by `moreKinds`.
        for key in ["depth", "moreDepth", "moreHops"] {
            if v.get(key).is_some_and(|x| !x.is_null()) {
                return Err(bad(&format!(
                    "{key} does not apply to a labels scope (it grows by at, hops and moreKinds)"
                )));
            }
        }
    } else {
        for key in ["depth", "moreDepth", "moreKinds"] {
            if v.get(key).is_some_and(|x| !x.is_null()) {
                return Err(bad(&format!(
                    "{key} belongs to subtree or labels scopes; a neighbourhood scope grows by hops"
                )));
            }
        }
    }
    let requested: Option<BTreeSet<String>> = match v.get("moreKinds") {
        None | Some(Value::Null) => None,
        Some(k) => {
            let k: BTreeSet<String> = strings(k, "moreKinds")?.into_iter().collect();
            if k.is_empty() {
                return Err(bad("moreKinds must name at least one kind"));
            }
            Some(k)
        }
    };
    let at_given = v.get("at").is_some_and(|a| !a.is_null());
    let use_at = labels.is_none() || at_given || requested.is_none();
    if !use_at {
        for key in ["hops", "direction", "edgeTypes", "limit", "after", "maxNew"] {
            if v.get(key).is_some_and(|x| !x.is_null()) {
                return Err(bad(&format!(
                    "{key} belongs to at: with moreKinds alone it has nothing to follow"
                )));
            }
        }
    }
    let labels = labels.map(|declared| {
        let earlier: Vec<String> = p
            .expansions
            .iter()
            .filter_map(|e| e.get("moreKinds").and_then(Value::as_array))
            .flatten()
            .filter_map(|k| k.as_str().map(str::to_string))
            .collect();
        LabelsRequest {
            more_kinds: requested
                .iter()
                .flatten()
                .filter(|k| !declared.kinds.contains(k))
                .cloned()
                .collect(),
            earlier,
            declared,
        }
    });
    let direction = match v.get("direction").and_then(Value::as_str) {
        None => None,
        Some("both") => Some(Direction::Both),
        Some("out") => Some(Direction::Out),
        Some("in") => Some(Direction::In),
        Some(_) => return Err(bad("direction must be out, in or both")),
    };
    let edge_types = match v.get("edgeTypes") {
        None | Some(Value::Null) => None,
        Some(t) => Some(
            strings(t, "edgeTypes")?
                .into_iter()
                .collect::<BTreeSet<_>>(),
        ),
    };
    let page = parse_page(v)?;
    if let Some(more) = v.get("moreHops").filter(|m| !m.is_null()) {
        if page.is_set() {
            return Err(bad(
                "limit, after and maxNew page the neighbours of at: they do not apply to moreHops",
            ));
        }
        // k more hops from the declared anchors, with the declared direction and edge kinds.
        if v.get("at").is_some_and(|a| !a.is_null()) || v.get("hops").is_some_and(|a| !a.is_null())
        {
            return Err(bad("moreHops cannot be combined with at or hops"));
        }
        let more = more
            .as_u64()
            .ok_or_else(|| bad("moreHops must be a whole number"))?;
        let Scope::Neighbourhood(declared) = parse_scope(&p.scope)? else {
            return Err(bad("moreHops belongs to neighbourhood scopes"));
        };
        let hops = (declared.hops as u64).saturating_add(more);
        if hops > MAX_HOPS {
            return Err(bad(&format!("hops over the limit of {MAX_HOPS}")));
        }
        return Ok(Request {
            at: declared.anchors,
            labels: None,
            use_at: true,
            hops: hops as usize,
            subtree: false,
            direction: direction.unwrap_or(declared.direction),
            edge_types: edge_types.or(declared.edge_types),
            page: Page::default(),
            auto_page: None,
        });
    }
    let hops = match v.get("hops") {
        None | Some(Value::Null) => 0,
        Some(h) => h
            .as_u64()
            .ok_or_else(|| bad("hops must be a whole number"))?,
    };
    if hops > MAX_HOPS {
        return Err(bad(&format!("hops over the limit of {MAX_HOPS}")));
    }
    if page.limit.is_some() && hops != 1 {
        return Err(bad(
            "limit pages the first hop: it needs hops: 1 (a page of a deeper traversal has no meaning)",
        ));
    }
    if page.max_new.is_some() && hops < 1 {
        return Err(bad(
            "maxNew caps the first hop: it needs hops of at least 1",
        ));
    }
    let at: BTreeSet<String> = match v.get("at") {
        None | Some(Value::Null) if !use_at => BTreeSet::new(),
        None | Some(Value::Null) => p
            .stubs
            .iter()
            .filter(|s| {
                s["reasons"]
                    .as_array()
                    .is_some_and(|r| r.iter().any(|x| x == "boundary"))
            })
            .filter_map(|s| text(s, "id"))
            .collect(),
        Some(a) => strings(a, "at")?.into_iter().collect(),
    };
    // Step 6d: the session's `autoPage` pages a hub the host did not ask to page (an explicit `limit`, `after` or `maxNew` wins).
    let auto_page = (use_at && hops == 1 && !page.is_set())
        .then(|| auto_page_of(p))
        .flatten();
    Ok(Request {
        at: at.into_iter().collect(),
        labels,
        use_at,
        hops: hops as usize,
        subtree: false,
        direction: direction.unwrap_or(Direction::Both),
        edge_types,
        page,
        auto_page,
    })
}

/// A subtree scope grows by containment: `at` (default: the stubs the depth cut off, reason `child`) with `depth` levels below
/// each (default 0: the nodes themselves), or `moreDepth: k`, `k` more levels below the declared root. Edge hops, direction and
/// edge types do not apply: refused, not guessed.
fn parse_subtree(p: &PartialScope, v: &Value, declared: &Subtree) -> Result<Request, Value> {
    let bad = |m: &str| refusal("scope", m.to_string());
    for key in [
        "hops",
        "moreHops",
        "direction",
        "edgeTypes",
        "moreKinds",
        "limit",
        "after",
        "maxNew",
    ] {
        if v.get(key).is_some_and(|x| !x.is_null()) {
            return Err(bad(&format!(
                "{key} does not apply to a subtree scope (it grows by at, depth or moreDepth)"
            )));
        }
    }
    let whole = |key: &str| -> Result<Option<usize>, Value> {
        match v.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(x) => {
                let x = x
                    .as_u64()
                    .ok_or_else(|| bad(&format!("{key} must be a whole number")))?;
                if x > MAX_DEPTH {
                    return Err(bad(&format!("{key} over the limit of {MAX_DEPTH}")));
                }
                Ok(Some(x as usize))
            }
        }
    };
    if let Some(more) = whole("moreDepth")? {
        if v.get("at").is_some_and(|a| !a.is_null()) || v.get("depth").is_some_and(|a| !a.is_null())
        {
            return Err(bad("moreDepth cannot be combined with at or depth"));
        }
        let Some(depth) = declared.depth else {
            return Err(bad(
                "the subtree scope has no depth limit: nothing to extend",
            ));
        };
        if (depth as u64).saturating_add(more as u64) > MAX_DEPTH {
            return Err(bad(&format!("depth over the limit of {MAX_DEPTH}")));
        }
        return Ok(Request {
            at: vec![declared.root.clone()],
            labels: None,
            use_at: true,
            hops: depth + more,
            subtree: true,
            direction: Direction::Both,
            edge_types: None,
            page: Page::default(),
            auto_page: None,
        });
    }
    let at: BTreeSet<String> = match v.get("at") {
        None | Some(Value::Null) => p
            .stubs
            .iter()
            .filter(|s| {
                s["reasons"]
                    .as_array()
                    .is_some_and(|r| r.iter().any(|x| x == "child"))
            })
            .filter_map(|s| text(s, "id"))
            .collect(),
        Some(a) => a
            .as_array()
            .and_then(|l| {
                l.iter()
                    .map(|k| k.as_str().map(str::to_string))
                    .collect::<Option<BTreeSet<_>>>()
            })
            .ok_or_else(|| bad("at must be a list of strings"))?,
    };
    Ok(Request {
        at: at.into_iter().collect(),
        labels: None,
        use_at: true,
        hops: whole("depth")?.unwrap_or(0),
        subtree: true,
        direction: Direction::Both,
        edge_types: None,
        page: Page::default(),
        auto_page: None,
    })
}

/// One edge as the traversal needs it.
#[derive(Clone)]
struct Adj {
    id: String,
    kind: String,
    source: String,
    target: Option<String>,
}

/// `expandScope` over a session: `p` is its scope, `graph` its members. The demand and the refusals are the `Err` (an answer of
/// `ok: false`); the session is not touched either way.
pub(crate) fn expand<G: arqlet_model::GraphRead>(
    p: &PartialScope,
    graph: &G,
    v: &Value,
) -> Result<Outcome, Value> {
    let req = parse(p, v)?;
    let round = v["round"].as_u64().unwrap_or(0);
    let max_demand = v["maxDemand"].as_u64().map_or(DEFAULT_MAX_DEMAND, |m| {
        usize::try_from(m).unwrap_or(usize::MAX)
    });
    // The session reads one store revision: a request or a block for another is refused, never applied (ADR 0043 section 7).
    for key in ["revision", "storeRevision"] {
        if let Some(r) = v.get(key).filter(|r| !r.is_null()) {
            if *r != p.store_revision {
                let mut e = refusal(
                    "stale",
                    format!(
                        "the request is for store revision {r}, the scope session was read at {} (open the scope again at the new revision)",
                        p.store_revision
                    ),
                );
                e["storeRevision"] = p.store_revision.clone();
                return Err(e);
            }
        }
    }
    // Step 6b: a cursor is only good for the store revision its page was built against (`page.storeRevision`): edges inserted
    // below it, or removed, between two pages would go unnoticed otherwise. The host sends it back; without it, no `after`.
    if req.page.after.is_some()
        && ["revision", "storeRevision"]
            .iter()
            .all(|k| v.get(*k).is_none_or(Value::is_null))
    {
        return Err(refusal(
            "scope",
            "after is the cursor of a page of one store revision: send back the page's storeRevision with it".to_string(),
        ));
    }
    let blocks = parse_blocks(v)?;
    let mut revision = Some(p.store_revision.clone());
    let loaded = load_blocks(&blocks, &mut revision).map_err(|mut e| {
        if e["error"] == "stale" {
            e["storeRevision"] = p.store_revision.clone();
        }
        e
    })?;

    // What the session knows of its members: the edges among them and across the cut, both directions.
    let held_nodes: Vec<G::NodeRef<'_>> = graph.node_iter().collect();
    let members: BTreeMap<&str, &Node> = held_nodes.iter().map(|n| (n.id.as_str(), &**n)).collect();
    let stubs: BTreeMap<String, &Value> = p
        .stubs
        .iter()
        .filter_map(|s| text(s, "id").map(|id| (id, s)))
        .collect();
    let mut known: BTreeMap<String, Vec<Adj>> = BTreeMap::new();
    for e in graph.edge_iter() {
        let adj = Adj {
            id: e.id.clone(),
            kind: e.kind.clone(),
            source: e.source.clone(),
            target: e.target.clone(),
        };
        known.entry(e.source.clone()).or_default().push(adj.clone());
        if let Some(t) = e.target.as_deref().filter(|t| *t != e.source) {
            known.entry(t.to_string()).or_default().push(adj);
        }
    }
    let mut old_boundary: BTreeMap<String, &Value> = BTreeMap::new();
    for b in &p.boundary {
        let (Some(edge), Some(member)) = (text(b, "edge"), text(b, "member")) else {
            continue;
        };
        known.entry(member).or_default().push(Adj {
            id: edge.clone(),
            kind: text(b, "kind").unwrap_or_default(),
            source: text(b, "source").unwrap_or_default(),
            target: text(b, "target"),
        });
        old_boundary.insert(edge, b);
    }
    let is_member = |id: &str| members.contains_key(id);
    let followed = followed_kinds(&p.scope);
    // A block that states the adjacency of a member must agree with the session (a store that changed under one revision is
    // torn, not newer).
    for (id, edges) in &loaded.adjacency {
        if is_member(id) {
            let mine: BTreeSet<&str> = known
                .get(id.as_str())
                .map(|l| l.iter().map(|a| a.id.as_str()).collect())
                .unwrap_or_default();
            // The session holds no edge across the cut of a kind the scope does not follow (#716).
            let theirs: BTreeSet<&str> = edges
                .iter()
                .map(String::as_str)
                .filter(|e| {
                    mine.contains(e)
                        || loaded
                            .edges
                            .get(*e)
                            .is_none_or(|e| follows(&followed, &e.kind))
                })
                .collect();
            if mine != theirs {
                return Err(refusal(
                    "blockMismatch",
                    format!("the block's edges of member {id} differ from the session's: the store changed under one revision"),
                ));
            }
        }
    }
    let exists =
        |id: &str| is_member(id) || stubs.contains_key(id) || loaded.nodes.contains_key(id);

    // The children of the members, as the session knows them: a member's children are members or stubs of reason `child`
    // (a subtree session certifies the children of every node that joins).
    let mut kids_of: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    if req.subtree {
        for n in &held_nodes {
            if let Some(parent) = n.parent_id.as_deref() {
                kids_of.entry(parent).or_default().push(n.id.as_str());
            }
        }
        for (id, s) in &stubs {
            if s["reasons"]
                .as_array()
                .is_some_and(|r| r.iter().any(|x| x == "child"))
            {
                if let Some(parent) = s["parentId"].as_str() {
                    kids_of.entry(parent).or_default().push(id.as_str());
                }
            }
        }
    }

    // The edges of a node as the traversal needs them: a member's from the session (complete), another node's from the blocks.
    let adj_of = |id: &str| -> Vec<Adj> {
        if is_member(id) {
            known.get(id).cloned().unwrap_or_default()
        } else {
            loaded.adjacency[id]
                .iter()
                .map(|eid| {
                    let e = &loaded.edges[eid];
                    Adj {
                        id: e.id.clone(),
                        kind: e.kind.clone(),
                        source: e.source.clone(),
                        target: e.target.clone(),
                    }
                })
                .collect()
        }
    };

    // Provisional (#598): the view limit refuses by the count of the members known so far, as `openScope` does. A session with a
    // budget may make room by eviction, so there the count is checked after the eviction (`engine_session`), not here.
    let cap = Cap {
        view: p.budget.is_none().then_some(crate::MAX_VIEW_LIMIT),
        ..Default::default()
    };
    let known_after = |depth: &BTreeMap<String, usize>| {
        cap.check(
            graph.node_count()
                + depth
                    .keys()
                    .filter(|id| !members.contains_key(id.as_str()))
                    .count(),
        )
    };
    // The candidates of the first hop: the edges of `frontier` that lead to a node that is no member (and is not reached yet), as
    // `(edge, from, direction, type, far end)`.
    let first_hop = |frontier: &Vec<String>, depth: &BTreeMap<String, usize>| {
        let mut cands: Vec<(String, String, &str, String, String)> = Vec::new();
        for id in frontier {
            for a in adj_of(id) {
                if req
                    .edge_types
                    .as_ref()
                    .is_some_and(|t| !t.contains(&a.kind))
                {
                    continue;
                }
                let mut ends: Vec<(&str, &str)> = Vec::new();
                if a.source == *id && req.direction != Direction::In {
                    if let Some(t) = a.target.as_deref() {
                        ends.push(("out", t));
                    }
                }
                if a.target.as_deref() == Some(id.as_str()) && req.direction != Direction::Out {
                    ends.push(("in", a.source.as_str()));
                }
                for (direction, o) in ends {
                    if exists(o) && !is_member(o) && !depth.contains_key(o) {
                        cands.push((
                            a.id.clone(),
                            id.clone(),
                            direction,
                            a.kind.clone(),
                            o.to_string(),
                        ));
                    }
                }
            }
        }
        cands
    };
    // The traversal, one depth per round.
    let mut depth: BTreeMap<String, usize> = BTreeMap::new();
    let mut paging: Option<Value> = None;
    let mut frontier: Vec<String> = req.at.clone();
    for a in &frontier {
        depth.insert(a.clone(), 0);
    }
    // #765: a subtree block may add this many ids (the view limit less the members; none with a budget, which evicts instead).
    let subtree_room = Cap {
        view: cap.view.map(|v| v.saturating_sub(graph.node_count())),
        ..Default::default()
    };
    let mut matched = BTreeSet::new();
    for d in 0..=req.hops {
        if req.subtree && frontier.is_empty() {
            break;
        }
        if req.subtree {
            if let Some(a) = frontier.iter().find(|a| loaded.missing.contains(*a)) {
                return Err(refusal(
                    "unknownAnchor",
                    format!("the store has no node {a}"),
                ));
            }
        }
        if req.subtree && super::subtree_blocks_announced(v) {
            for id in frontier.iter().filter(|id| !is_member(id)) {
                super::match_subtree(&loaded, id, Some(req.hops - d), &mut matched, &subtree_room)?;
            }
        }
        let need: Vec<String> = frontier
            .iter()
            .filter(|id| {
                !is_member(id)
                    && (!loaded.adjacency.contains_key(*id)
                        || (req.subtree && !loaded.children.contains_key(*id)))
            })
            .cloned()
            .collect();
        if !need.is_empty() {
            if req.labels.is_some() {
                return Err(chunked_adjacency_demand(need, round, max_demand));
            }
            if need.len() > max_demand {
                return Err(json!({"ok": false, "error": "demandTooLarge",
                    "message": "the demand is over the limit; nothing is loaded",
                    "demandSize": need.len(), "maxDemand": max_demand}));
            }
            if req.subtree && super::subtree_blocks_announced(v) {
                super::unmatched_subtree(&loaded, &matched)?;
                super::subtree_demand(
                    &need,
                    Some(req.hops - d),
                    round,
                    (max_demand, super::subtree_limit(&subtree_room)),
                )?;
            }
            let mut demand = json!({"on": "adjacency", "ids": need, "direction": "both"});
            if req.subtree {
                demand["children"] = json!(true);
            }
            return Err(json!({"ok": false, "error": "demand",
                "demand": {"blocks": [demand], "round": round.saturating_add(1)},
                "demandSize": need.len()}));
        }
        if d == 0 {
            if let Some(a) = frontier.iter().find(|a| !exists(a)) {
                return Err(refusal(
                    "unknownAnchor",
                    format!("the store has no node {a}"),
                ));
            }
        }
        if d == req.hops {
            break;
        }
        let mut next: BTreeSet<String> = BTreeSet::new();
        if req.subtree {
            for id in &frontier {
                let kids: Vec<&str> = if is_member(id) {
                    kids_of.get(id.as_str()).cloned().unwrap_or_default()
                } else {
                    loaded.children[id].iter().map(String::as_str).collect()
                };
                for c in kids {
                    if !depth.contains_key(c) {
                        next.insert(c.to_string());
                    }
                }
            }
            for n in &next {
                depth.insert(n.clone(), d + 1);
            }
            known_after(&depth)?;
            frontier = next.into_iter().collect();
            continue;
        }
        // Step 6d: the session's `autoPage` pages a hop of more than `above` new members as `limit: page` would.
        let auto = d == 0
            && req.auto_page.is_some_and(|(above, _)| {
                first_hop(&frontier, &depth)
                    .iter()
                    .map(|c| c.4.as_str())
                    .collect::<BTreeSet<_>>()
                    .len()
                    > above
            });
        let limit = req
            .page
            .limit
            .or(req.auto_page.filter(|_| auto).map(|(_, page)| page));
        if d == 0 && (limit.is_some() || req.page.max_new.is_some()) {
            // Step 6b (#584): the first hop is paged and/or capped. The candidates are the edges of `at` that lead to a node that
            // is no member (and is not in `at`), taken by edge id, so the pages do not depend on the order of the blocks.
            let mut cands = first_hop(&frontier, &depth);
            cands.stable_sort();
            cands.dedup();
            if let Some(after) = &req.page.after {
                cands.retain(|c| c.0.as_str() > after.as_str());
            }
            let mut taken: Vec<&str> = Vec::new();
            let mut taken_set: BTreeSet<&str> = BTreeSet::new();
            let mut last_edge: Option<&str> = None;
            for c in &cands {
                if taken_set.contains(c.4.as_str()) {
                    continue;
                }
                if limit.is_some_and(|l| taken.len() >= l) {
                    break;
                }
                taken.push(c.4.as_str());
                taken_set.insert(c.4.as_str());
                last_edge = Some(c.0.as_str());
            }
            let counts_of_edges = |keep: &dyn Fn(&str) -> bool| -> Vec<Value> {
                let mut counts: BTreeMap<(&str, &str, &str), usize> = BTreeMap::new();
                for c in cands.iter().filter(|c| keep(c.4.as_str())) {
                    *counts.entry((c.1.as_str(), c.2, c.3.as_str())).or_default() += 1;
                }
                counts
                    .into_iter()
                    .map(|((node, direction, kind), count)| {
                        json!({"node": node, "direction": direction, "type": kind, "count": count})
                    })
                    .collect()
            };
            let distinct: BTreeSet<&str> = cands.iter().map(|c| c.4.as_str()).collect();
            if let Some(cap) = req.page.max_new.filter(|cap| taken.len() > *cap) {
                let mut e = refusal(
                    "expansionTooLarge",
                    format!(
                        "the expansion would bring {} new members, over maxNew {cap}; nothing is applied (maxNew caps only the first hop: expand by limit and after, or by direction and edgeTypes)",
                        taken.len()
                    ),
                );
                e["wanted"] = json!(taken.len());
                e["limit"] = json!(cap);
                e["boundaryCounts"] = json!(counts_of_edges(&|_| true));
                return Err(e);
            }
            if limit.is_some() {
                let remaining = distinct.len() - taken.len();
                let mut page = json!({"limit": limit, "next": null, "storeRevision": p.store_revision, "remaining": remaining,
                    "unloaded": counts_of_edges(&|o| !taken_set.contains(o))});
                if let Some(after) = &req.page.after {
                    page["after"] = json!(after);
                }
                if remaining > 0 {
                    page["next"] = json!(last_edge);
                }
                paging = Some(page);
            }
            let next: BTreeSet<String> = taken.iter().map(|t| t.to_string()).collect();
            for n in &next {
                depth.insert(n.clone(), d + 1);
            }
            known_after(&depth)?;
            frontier = next.into_iter().collect();
            continue;
        }
        for id in &frontier {
            let list = adj_of(id);
            for a in &list {
                if req
                    .edge_types
                    .as_ref()
                    .is_some_and(|t| !t.contains(&a.kind))
                {
                    continue;
                }
                let mut other = |o: Option<&str>| {
                    if let Some(o) = o {
                        if exists(o) && !depth.contains_key(o) {
                            next.insert(o.to_string());
                        }
                    }
                };
                if a.source == *id && req.direction != Direction::In {
                    other(a.target.as_deref());
                }
                if a.target.as_deref() == Some(id.as_str()) && req.direction != Direction::Out {
                    other(Some(a.source.as_str()));
                }
            }
        }
        for n in &next {
            depth.insert(n.clone(), d + 1);
        }
        known_after(&depth)?;
        frontier = next.into_iter().collect();
    }
    if req.subtree && super::subtree_blocks_announced(v) {
        super::unmatched_subtree(&loaded, &matched)?;
    }
    // Step 5b: the kinds that join a labels scope. Without anchors: every node of the new kinds (the certified lists); with anchors:
    // the nodes of the declared and the new kinds within `hops` edges of the anchors, along paths of those kinds, as opening the
    // scope with all of them would read it.
    if let Some(l) = req.labels.as_ref().filter(|l| !l.more_kinds.is_empty()) {
        match &l.declared.anchors {
            None => {
                if let Some(demand) = kind_demand(&l.more_kinds, &loaded, round, max_demand) {
                    return Err(demand);
                }
                // The session holds a node (a member or a stub) of a new kind that the store's list lacks: torn blocks.
                for kind in &l.more_kinds {
                    let listed = &loaded.kinds[kind].ids;
                    let held = held_nodes
                        .iter()
                        .filter(|n| n.kind == *kind)
                        .map(|n| n.id.clone())
                        .chain(
                            stubs
                                .iter()
                                .filter(|(_, s)| text(s, "kind").as_deref() == Some(kind.as_str()))
                                .map(|(id, _)| id.clone()),
                        );
                    if let Some(id) = held.into_iter().find(|id| !listed.contains(id)) {
                        return Err(refusal(
                            "blockMismatch",
                            format!("the session holds node {id} of kind {kind}, which the store lists without it"),
                        ));
                    }
                }
                let wanted: BTreeSet<&String> = l
                    .more_kinds
                    .iter()
                    .flat_map(|k| loaded.kinds[k].ids.iter())
                    .collect();
                let need: Vec<String> = wanted
                    .iter()
                    .filter(|id| !is_member(id) && !loaded.adjacency.contains_key(**id))
                    .map(|id| id.to_string())
                    .collect();
                if !need.is_empty() {
                    return Err(chunked_adjacency_demand(need, round, max_demand));
                }
                for id in wanted {
                    depth.entry(id.clone()).or_insert(0);
                }
                known_after(&depth)?;
            }
            Some(anchors) => {
                let union: BTreeSet<&str> = l
                    .declared
                    .kinds
                    .iter()
                    .chain(l.earlier.iter())
                    .chain(l.more_kinds.iter())
                    .map(String::as_str)
                    .collect();
                let kind_of = |id: &str| -> Option<String> {
                    if let Some(n) = members.get(id) {
                        return Some(n.kind.clone());
                    }
                    if let Some(n) = loaded.nodes.get(id) {
                        return Some(n.kind.clone());
                    }
                    stubs.get(id).and_then(|s| text(s, "kind"))
                };
                let in_union = |id: &str| kind_of(id).is_some_and(|k| union.contains(k.as_str()));
                let mut reach: BTreeMap<String, usize> =
                    anchors.iter().map(|a| (a.clone(), 0)).collect();
                let mut frontier: Vec<String> = anchors.clone();
                for d in 0..=l.declared.hops {
                    let need: Vec<String> = frontier
                        .iter()
                        .filter(|id| !is_member(id) && !loaded.adjacency.contains_key(*id))
                        .cloned()
                        .collect();
                    if !need.is_empty() {
                        return Err(chunked_adjacency_demand(need, round, max_demand));
                    }
                    if d == 0 {
                        if let Some(a) = frontier.iter().find(|a| !exists(a)) {
                            return Err(refusal(
                                "unknownAnchor",
                                format!("the store has no node {a}"),
                            ));
                        }
                    }
                    if d == l.declared.hops {
                        break;
                    }
                    let mut next: BTreeSet<String> = BTreeSet::new();
                    for id in &frontier {
                        for a in adj_of(id) {
                            for o in [Some(a.source.as_str()), a.target.as_deref()]
                                .into_iter()
                                .flatten()
                            {
                                if exists(o) && in_union(o) && !reach.contains_key(o) {
                                    next.insert(o.to_string());
                                }
                            }
                        }
                    }
                    for n in &next {
                        reach.insert(n.clone(), d + 1);
                    }
                    cap.check(
                        graph.node_count()
                            + reach
                                .keys()
                                .filter(|id| in_union(id) && !is_member(id))
                                .count(),
                    )?;
                    frontier = next.into_iter().collect();
                }
                for id in reach.keys().filter(|id| in_union(id)) {
                    depth.entry(id.clone()).or_insert(0);
                }
            }
        }
    }
    let added: BTreeSet<&str> = depth
        .keys()
        .map(String::as_str)
        .filter(|id| !is_member(id))
        .collect();
    if added.is_empty() {
        return Ok(Outcome::Nothing);
    }
    let member_after = |id: &str| is_member(id) || added.contains(id);

    // The new members, with a parent that is no member cleared and named in `reparented`.
    let mut new_nodes: Vec<Node> = Vec::new();
    let mut reparented: BTreeMap<String, String> = BTreeMap::new();
    for id in &added {
        let mut n = loaded.nodes[*id].clone();
        if let Some(parent) = n.parent_id.clone() {
            if !member_after(&parent) {
                reparented.insert(n.id.clone(), parent);
                n.parent_id = None;
            }
        }
        new_nodes.push(n);
    }
    // Members that were waiting for a parent that is a member now.
    let mut reparent: Vec<(String, String)> = Vec::new();
    for r in &p.reparented {
        if let (Some(id), Some(parent)) = (text(r, "id"), text(r, "parentId")) {
            if member_after(&parent) {
                reparent.push((id, parent));
            } else {
                reparented.insert(id, parent);
            }
        }
    }
    reparent.stable_sort();

    // The edges. An old boundary entry whose far end became a member is an ordinary edge now, carried in full by that member's
    // block; every other entry stays.
    let mut inner: BTreeMap<String, Edge> = BTreeMap::new();
    let mut boundary: BTreeMap<String, Value> = BTreeMap::new();
    for (eid, b) in &old_boundary {
        let other = text(b, "other");
        if let Some(o) = other.filter(|o| added.contains(o.as_str())) {
            let e = loaded.edges.get(eid).filter(|_| {
                loaded
                    .adjacency
                    .get(&o)
                    .is_some_and(|set| set.contains(eid))
            });
            let Some(e) = e else {
                return Err(refusal(
                    "blockMismatch",
                    format!("the block of {o} lacks edge {eid}, which the session holds at its member (the store changed under one revision)"),
                ));
            };
            let same = text(b, "kind").as_deref() == Some(e.kind.as_str())
                && text(b, "source").as_deref() == Some(e.source.as_str())
                && text(b, "target") == e.target
                && b.get("weight").and_then(Value::as_u64) == e.weight.map(u64::from);
            if !same {
                return Err(refusal(
                    "blockMismatch",
                    format!("edge {eid} differs between the session and the block of {o}"),
                ));
            }
            inner.insert(eid.clone(), e.clone());
        } else {
            boundary.insert(eid.clone(), (*b).clone());
        }
    }
    for n in &added {
        for eid in &loaded.adjacency[*n] {
            if inner.contains_key(eid) || boundary.contains_key(eid) {
                continue;
            }
            let e = &loaded.edges[eid];
            let source_in = member_after(&e.source);
            let target_in = e.target.as_deref().is_some_and(member_after);
            if source_in && target_in {
                // An old member at the other end is told by an entry of the session's boundary (handled above).
                let old_end = [Some(e.source.as_str()), e.target.as_deref()]
                    .into_iter()
                    .flatten()
                    .any(is_member);
                // An edge of a kind the scope does not follow was never a boundary entry: it is an ordinary edge now (#716).
                if old_end && follows(&followed, &e.kind) {
                    return Err(refusal(
                        "blockMismatch",
                        format!("the block of {n} holds edge {eid} to a member that the session does not hold (the store changed under one revision)"),
                    ));
                }
                inner.insert(eid.clone(), e.clone());
                continue;
            }
            if !follows(&followed, &e.kind) {
                continue;
            }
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
                Some(o) if exists(o) => "stub",
                Some(_) => "unresolved",
            };
            let mut b = json!({"edge": e.id, "kind": e.kind, "source": e.source, "target": e.target,
                "member": member_id, "direction": direction, "end": end});
            if end != "noTarget" {
                b["other"] = json!(other);
            }
            if let Some(w) = e.weight {
                b["weight"] = json!(w);
            }
            boundary.insert(eid.clone(), b);
        }
    }

    // The stubs: the far ends of the boundary, and the ancestors outside the scope of every member and stub.
    let node_info = |id: &str| -> Option<Option<String>> {
        if let Some(n) = loaded.nodes.get(id) {
            return Some(n.parent_id.clone());
        }
        stubs.get(id).map(|s| text(s, "parentId"))
    };
    let mut new_stubs: BTreeMap<String, BTreeSet<&str>> = BTreeMap::new();
    for b in boundary.values() {
        if b["end"] == "stub" {
            if let Some(o) = text(b, "other") {
                new_stubs.entry(o).or_default().insert("boundary");
            }
        }
    }
    if req.subtree {
        // The cut of the containment: the children of members that are not members are stubs of reason `child`.
        for (id, s) in &stubs {
            let child = s["reasons"]
                .as_array()
                .is_some_and(|r| r.iter().any(|x| x == "child"));
            if child && !member_after(id) {
                new_stubs.entry(id.clone()).or_default().insert("child");
            }
        }
        for id in &added {
            for c in &loaded.children[*id] {
                if !member_after(c) {
                    new_stubs.entry(c.clone()).or_default().insert("child");
                }
            }
        }
    }
    let true_parent = |id: &str| -> Option<String> {
        if is_member(id) {
            members[id].parent_id.clone().or_else(|| {
                p.reparented
                    .iter()
                    .find(|r| r["id"] == id)
                    .and_then(|r| text(r, "parentId"))
            })
        } else {
            node_info(id).flatten()
        }
    };
    let chain_of: Vec<String> = held_nodes
        .iter()
        .map(|n| n.id.clone())
        .chain(added.iter().map(|s| s.to_string()))
        .chain(new_stubs.keys().cloned())
        .collect();
    for id in chain_of {
        let mut at = true_parent(&id);
        let mut walked = BTreeSet::from([id.clone()]);
        while let Some(parent) = at {
            if !walked.insert(parent.clone()) {
                return Err(refusal(
                    "blockMismatch",
                    format!("node {id} is in a cycle of parents"),
                ));
            }
            if !member_after(&parent) {
                new_stubs
                    .entry(parent.clone())
                    .or_default()
                    .insert("ancestor");
            }
            at = if member_after(&parent) {
                None
            } else {
                match node_info(&parent) {
                    Some(next) => next,
                    None => {
                        return Err(refusal(
                            "blockMismatch",
                            format!("the parent chain of {id} names {parent}, which neither the blocks nor the session carry"),
                        ))
                    }
                }
            };
        }
    }
    let mut stub_list: Vec<Value> = Vec::new();
    for (id, reasons) in &new_stubs {
        let described = match loaded.nodes.get(id) {
            Some(n) => Some((n.kind.clone(), Some(n.label.clone()), n.parent_id.clone())),
            None => stubs.get(id).map(|s| {
                (
                    text(s, "kind").unwrap_or_default(),
                    text(s, "label"),
                    text(s, "parentId"),
                )
            }),
        };
        let Some((kind, label, parent)) = described else {
            return Err(refusal(
                "blockMismatch",
                format!("stub {id} is carried by neither the blocks nor the session"),
            ));
        };
        stub_list.push(
            json!({"id": id, "kind": kind, "label": label, "parentId": parent,
            "reasons": reasons, "adjacency": {"out": "notLoaded", "in": "notLoaded"}}),
        );
    }
    let mut partial = p.clone();
    partial.stubs = stub_list;
    partial.boundary = boundary.into_values().collect();
    partial.reparented = reparented
        .into_iter()
        .map(|(id, parent)| json!({"id": id, "parentId": parent}))
        .collect();
    let mut record = if req.subtree {
        json!({"at": req.at, "depth": req.hops})
    } else if req.use_at {
        json!({"at": req.at, "hops": req.hops})
    } else {
        json!({"at": req.at})
    };
    match req.direction {
        Direction::Out => record["direction"] = json!("out"),
        Direction::In => record["direction"] = json!("in"),
        Direction::Both => {}
    }
    if let Some(t) = &req.edge_types {
        record["edgeTypes"] = json!(t);
    }
    // An automatic page (step 6d) is recorded as the explicit page it equals.
    let paged_by = req.page.limit.or_else(|| {
        paging
            .as_ref()
            .and_then(|p| p["limit"].as_u64())
            .and_then(|l| usize::try_from(l).ok())
    });
    if let Some(l) = paged_by {
        record["limit"] = json!(l);
        if let Some(after) = &req.page.after {
            record["after"] = json!(after);
        }
    }
    if let Some(l) = req.labels.as_ref().filter(|l| !l.more_kinds.is_empty()) {
        record["moreKinds"] = json!(l.more_kinds);
    }
    partial.expansions.push(record);
    let known_edges: BTreeSet<String> = graph.edge_iter().map(|e| e.id.clone()).collect();
    Ok(Outcome::Expanded(Box::new(Expanded {
        partial,
        nodes: new_nodes,
        edges: inner
            .into_values()
            .filter(|e| !known_edges.contains(e.id.as_str()))
            .collect(),
        reparent,
        at: req.at.clone(),
        remove: Vec::new(),
        orphan: Vec::new(),
        size: None,
        page: paging,
    })))
}

/// `boundaryCounts` of a scope's boundary entries: `[{node, direction, end, count}]` sorted by node, direction, end (as
/// `openScope` gives them).
pub(crate) fn counts_of(p: &PartialScope) -> Vec<Value> {
    let mut counts: BTreeMap<(String, String, String), usize> = BTreeMap::new();
    for b in &p.boundary {
        let t = |k: &str| text(b, k).unwrap_or_default();
        *counts
            .entry((t("member"), t("direction"), t("end")))
            .or_default() += 1;
    }
    counts
        .into_iter()
        .map(|((node, direction, end), count)| {
            json!({"node": node, "direction": direction, "end": end, "count": count})
        })
        .collect()
}

/// The `completeness` of an `openScope` answer for a scope: `{complete, stubs, boundary, reason?}`.
pub(crate) fn completeness_of(p: &PartialScope) -> Value {
    let complete = p.boundary.is_empty() && p.stubs.is_empty();
    let mut c = json!({"complete": complete, "stubs": p.stubs.len(), "boundary": p.boundary.len()});
    if !complete {
        c["reason"] = json!(if p.boundary.is_empty() {
            "stubs"
        } else {
            "frontier"
        });
    }
    c
}
