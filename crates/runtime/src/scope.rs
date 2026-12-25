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
use arqlet_model::StableSort;
use arqlet_model::{Edge, Graph, Node, PartialScope};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) mod evict;
pub(crate) mod expand;
#[cfg(test)]
mod generic_tests;
pub(crate) mod lens_demand;
pub(crate) mod lens_overlay;
pub(crate) mod lens_overlay_session;
pub(crate) mod lens_retain;
pub(crate) mod overlay;
pub(crate) mod refresh;

/// The most hops a neighbourhood scope may have.
pub const MAX_HOPS: u64 = 16;
/// The most levels a subtree scope may reach below its root (`depth`, `moreDepth`): the same limit on every platform, as `MAX_HOPS`
/// is for hops (a `usize` is 32 bits in WASM, so a depth above 2^32 must not be read differently there; a host that wants the
/// whole tree leaves `depth` out). A tree this deep takes a round per level (the host caps the rounds).
pub const MAX_DEPTH: u64 = 65_536;
/// The most node ids one demand may name unless the request says otherwise (`maxDemand`); a larger one loads nothing.
pub const DEFAULT_MAX_DEMAND: usize = 10_000;

/// Provisional (ADR 0051 section 6, #693; owner decision 2026-12-13, to be checked against real data before release): a scope with
/// this many members or more is drawn coarse by default, unless the request sets the options itself.
pub const LARGE_SCOPE_MEMBERS: usize = 1_000;
/// Provisional (ADR 0051 section 6, #693): the node budget (`levelOfDetail.nodes`) of the default of a large scope.
pub const LARGE_SCOPE_NODE_BUDGET: usize = 1_500;

/// Provisional (ADR 0051 section 6, #693): the default of a large scope, put into the `options` of the import that draws it.
/// A scope of `LARGE_SCOPE_MEMBERS` members or more gets `liftEdges: true` and `levelOfDetail: {nodes: LARGE_SCOPE_NODE_BUDGET}`,
/// each only when the request does not name the option (a key that is present wins, whatever its value: `liftEdges: false`,
/// `levelOfDetail: null`, a budget of its own; `visibleNodeBudget` and `crossingEdges` count as the request's choice too).
/// Returns the report of what applied, `{members, threshold, liftEdges?, nodes?}` (the answer's `scopeDefault`), or `None`
/// (below the threshold, or nothing left to default): then the import is untouched and its answer byte-identical to today's.
/// Provisional (#693): which of the two defaulted choices an `options` object names, as `(lift, budget)`: a key that is present
/// counts, whatever its value (`null` included). `prior` of `apply_large_scope_default` is what the session named earlier.
pub(crate) fn named_view_options(options: &Value) -> (bool, bool) {
    let named = |key: &str| options.get(key).is_some();
    (
        named("liftEdges") || named("crossingEdges"),
        named("levelOfDetail") || named("visibleNodeBudget"),
    )
}

pub(crate) fn apply_large_scope_default(
    import: &mut Value,
    members: usize,
    prior: (bool, bool),
) -> Option<Value> {
    if members < LARGE_SCOPE_MEMBERS {
        return None;
    }
    let (lift_named, budget_named) = named_view_options(&import["options"]);
    let lift = !lift_named && !prior.0;
    let budget = !budget_named && !prior.1;
    if !lift && !budget {
        return None;
    }
    if !import["options"].is_object() {
        import["options"] = json!({});
    }
    let mut report = json!({"members": members, "threshold": LARGE_SCOPE_MEMBERS});
    if lift {
        import["options"]["liftEdges"] = json!(true);
        report["liftEdges"] = json!(true);
    }
    if budget {
        import["options"]["levelOfDetail"] = json!({"nodes": LARGE_SCOPE_NODE_BUDGET});
        report["nodes"] = json!(LARGE_SCOPE_NODE_BUDGET);
    }
    Some(report)
}

/// Provisional (#836): the payload a block states for its ids.
#[derive(Deserialize)]
struct BlockPayload {
    #[serde(default)]
    nodes: BTreeMap<String, Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Block {
    on: String,
    #[serde(default)]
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
    /// Blocks `on: "subtree"` only (provisional, #765): the root of the subtree and the levels below it the block reaches
    /// (absent: all of them).
    #[serde(default)]
    root: Option<String>,
    #[serde(default)]
    depth: Option<u64>,
    /// Optional (step 5b), blocks `on: "kind"` only: the kinds the block answers.
    #[serde(default)]
    kinds: Vec<String>,
    /// The host's count of the nodes of each kind of the block (all of them, not the page): `{kind: n}`.
    #[serde(default)]
    kind_counts: BTreeMap<String, usize>,
    /// Provisional (#836): the payload of the block's ids, `{nodes: {id: P}}`, for a block demanded with `payload: true`. A block that
    /// has the field states the payload of every id it lists (an id without an entry has none); one without it states nothing.
    #[serde(default)]
    payload: Option<BlockPayload>,
    /// The ids of the nodes of each kind, ascending by id, after the demand's cursor (one page; the whole kind when it fits).
    #[serde(default)]
    by_kind: BTreeMap<String, Vec<String>>,
    /// The kinds whose list is a page with more to come (every other kind of the block is stated to the end).
    #[serde(default)]
    more: Vec<String>,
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
#[derive(Clone)]
struct Subtree {
    root: String,
    depth: Option<usize>,
}

/// Step 5b: the nodes of some kinds, all of them, or those reachable from `anchors` within `hops` edges along paths of those kinds.
struct Labels {
    kinds: Vec<String>,
    anchors: Option<Vec<String>>,
    hops: usize,
}

enum Scope {
    Neighbourhood(Neighbourhood),
    Subtree(Subtree),
    Labels(Labels),
    Expression(Expression),
}

/// Provisional (ADR 0050, step 1): a subgraph as a seed set plus an expansion rule (`{kind: "expression", seeds, expand?}`).
/// The neighbourhood and the subtree scope are rewritten into it (`Scope::as_expression`) and resolved by the same code.
#[derive(Clone)]
struct Expression {
    seeds: Seeds,
    expand: Option<Expand>,
}

#[derive(Clone)]
enum Seeds {
    /// The anchors of a neighbourhood scope, as the rewrite of it (ADR 0050 section 3). Never the seeds of an `Expression` scope and
    /// never spelled in a request (section 2: an id list is a query); the ids of a query seed reach the resolver as `seed_ids`.
    Ids(Vec<String>),
    Subtree(Subtree),
    /// The nodes of a query over the session's graph (`column` when the query returns several columns).
    Query {
        query: String,
        params: Value,
        column: Option<String>,
    },
}

/// The closed list of ADR 0050 section 1 (`property` orders need the property demand, #278: not in step 1).
#[derive(Clone)]
struct Expand {
    hops: usize,
    direction: Direction,
    edge_types: Option<BTreeSet<String>>,
    node_kinds: Option<BTreeSet<String>>,
    order: Option<Order>,
    limit: Option<usize>,
}

#[derive(Clone)]
struct Order {
    by: OrderBy,
    descending: bool,
}

#[derive(Clone)]
enum OrderBy {
    /// Provisional: the number of distinct edges in the candidate's adjacency, of every kind and direction, as stored (parallel
    /// edges each, a self-loop once, an unresolved edge, without a target or to an id the store lacks, not). `edgeTypes` and `direction` of the rule do not narrow it. The ADR's
    /// certified `counts` may replace this definition.
    Degree,
    /// The `weight` (1 when left out) of the edges that lead to the candidate: the best of them in the order's direction.
    EdgeWeight,
}

impl Scope {
    /// The scope as an expression, for the kinds that are rewrites of it (ADR 0050 section 3). Labels is not one yet: its anchors
    /// are members only when they are of the kinds and its kind lists are demanded as lists, which the form does not say.
    fn as_expression(&self) -> Option<Expression> {
        match self {
            Scope::Neighbourhood(n) => Some(Expression {
                seeds: Seeds::Ids(n.anchors.clone()),
                expand: Some(Expand {
                    hops: n.hops,
                    direction: n.direction,
                    edge_types: n.edge_types.clone(),
                    node_kinds: None,
                    order: None,
                    limit: None,
                }),
            }),
            Scope::Subtree(t) => Some(Expression {
                seeds: Seeds::Subtree(t.clone()),
                expand: None,
            }),
            Scope::Expression(e) => Some(e.clone()),
            Scope::Labels(_) => None,
        }
    }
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
        Some("labels") => parse_labels(scope).map(Scope::Labels),
        Some("expression") => parse_expression(scope),
        Some(other) => Err(bad(&format!(
            "scope kind {other:?} is not supported yet (only \"neighbourhood\", \"subtree\", \"labels\" and \"expression\")"
        ))),
        None => Err(bad("a scope needs a kind")),
    }
}
/// Provisional (ADR 0050, step 1): `{kind: "expression", seeds, expand?}`. The keys are a closed list and an unknown one is refused
/// (nothing is guessed). Seeds are one of `subtree` (with `depth`) and `query` (with `params`, `column`); `community` and `search`
/// are later steps and say so. A subtree without `expand` is the subtree scope itself (the same session, the same answer).
fn parse_expression(scope: &Value) -> Result<Scope, Value> {
    let bad = |m: &str| refusal("scope", m.to_string());
    let only = |v: &Value, keys: &[&str], what: &str| -> Result<(), Value> {
        match v
            .as_object()
            .and_then(|m| m.keys().find(|k| !keys.contains(&k.as_str())))
        {
            Some(k) => Err(bad(&format!(
                "{what} has no key {k:?} ({})",
                keys.join(", ")
            ))),
            None => Ok(()),
        }
    };
    only(scope, &["kind", "seeds", "expand"], "an expression scope")?;
    let seeds = scope
        .get("seeds")
        .filter(|s| s.is_object())
        .ok_or_else(|| bad("an expression scope needs seeds (an object)"))?;
    let seeds = if seeds.get("subtree").is_some() {
        only(seeds, &["subtree", "depth"], "a subtree seed")?;
        let root = seeds["subtree"]
            .as_str()
            .ok_or_else(|| bad("a subtree seed needs a root (a node id)"))?;
        let depth = match seeds.get("depth") {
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
        Seeds::Subtree(Subtree {
            root: root.to_string(),
            depth,
        })
    } else if seeds.get("query").is_some() {
        only(seeds, &["query", "params", "column"], "a query seed")?;
        let query = seeds["query"]
            .as_str()
            .filter(|q| !q.trim().is_empty())
            .ok_or_else(|| bad("a query seed needs the query text"))?;
        let params = match seeds.get("params") {
            None | Some(Value::Null) => json!({}),
            Some(p) if p.is_object() => p.clone(),
            Some(_) => return Err(bad("params must be an object")),
        };
        let column = match seeds.get("column") {
            None | Some(Value::Null) => None,
            Some(c) => Some(
                c.as_str()
                    .ok_or_else(|| bad("column must be a string"))?
                    .to_string(),
            ),
        };
        Seeds::Query {
            query: query.to_string(),
            params,
            column,
        }
    } else {
        return Err(bad(
            "seeds is one of subtree and query (community and search seeds are later steps of ADR 0050, not built in step 1)",
        ));
    };
    let expand = match scope.get("expand") {
        None | Some(Value::Null) => None,
        Some(e) => Some(parse_expand(e)?),
    };
    Ok(match (seeds, expand) {
        (Seeds::Subtree(t), None) => Scope::Subtree(t),
        (seeds, expand) => Scope::Expression(Expression { seeds, expand }),
    })
}

fn parse_expand(e: &Value) -> Result<Expand, Value> {
    let bad = |m: &str| refusal("scope", m.to_string());
    let map = e
        .as_object()
        .ok_or_else(|| bad("expand must be an object"))?;
    if let Some(k) = map.keys().find(|k| {
        ![
            "hops",
            "direction",
            "edgeTypes",
            "nodeKinds",
            "order",
            "limit",
        ]
        .contains(&k.as_str())
    }) {
        return Err(bad(&format!(
            "expand has no key {k:?} (hops, direction, edgeTypes, nodeKinds, order, limit)"
        )));
    }
    let present = |k: &str| map.get(k).filter(|v| !v.is_null());
    let hops = match present("hops") {
        None => 1,
        Some(h) => h
            .as_u64()
            .ok_or_else(|| bad("hops must be a whole number"))?,
    };
    if hops > MAX_HOPS {
        return Err(bad(&format!("hops over the limit of {MAX_HOPS}")));
    }
    let direction = match present("direction").map(Value::as_str) {
        None | Some(Some("both")) => Direction::Both,
        Some(Some("out")) => Direction::Out,
        Some(Some("in")) => Direction::In,
        Some(_) => return Err(bad("direction must be out, in or both")),
    };
    let strings = |k: &str| -> Result<Option<BTreeSet<String>>, Value> {
        present(k)
            .map(|t| {
                t.as_array()
                    .and_then(|l| {
                        l.iter()
                            .map(|x| x.as_str().map(str::to_string))
                            .collect::<Option<BTreeSet<_>>>()
                    })
                    .ok_or_else(|| bad(&format!("{k} must be a list of strings")))
            })
            .transpose()
    };
    let order = match present("order") {
        None => None,
        Some(o) => {
            let m = o
                .as_object()
                .filter(|m| m.len() == 2 && m.contains_key("by") && m.contains_key("dir"))
                .ok_or_else(|| bad("order is {by, dir}"))?;
            let descending = match m["dir"].as_str() {
                Some("asc") => false,
                Some("desc") => true,
                _ => return Err(bad("order.dir must be asc or desc")),
            };
            let by = match &m["by"] {
                Value::String(s) if s == "degree" => OrderBy::Degree,
                Value::Object(b) if b.len() == 1 && b.get("edgeProperty") == Some(&json!("weight")) => {
                    OrderBy::EdgeWeight
                }
                Value::Object(b)
                    if b.len() == 1 && (b.contains_key("property") || b.contains_key("edgeProperty")) =>
                {
                    return Err(bad(
                        "order by a property needs the property demand (#278) and is not supported yet; blocks carry the degree and the weight of an edge ({edgeProperty: \"weight\"})",
                    ))
                }
                _ => {
                    return Err(bad(
                        "order.by is \"degree\", {property: key} or {edgeProperty: key}",
                    ))
                }
            };
            Some(Order { by, descending })
        }
    };
    let limit = match present("limit") {
        None => None,
        Some(l) => Some(
            usize::try_from(
                l.as_u64()
                    .ok_or_else(|| bad("limit must be a whole number"))?,
            )
            .map_err(|_| bad("limit is too large"))?,
        ),
    };
    Ok(Expand {
        hops: hops as usize,
        direction,
        edge_types: strings("edgeTypes")?,
        node_kinds: strings("nodeKinds")?,
        order,
        limit,
    })
}

/// The canonical form of an expression (sorted sets, defaults omitted; an `expand` that is given stays, even as `{}`: absent means
/// no expansion, `{}` one hop).
fn canonical_expression(x: &Expression) -> Value {
    let seeds = match &x.seeds {
        Seeds::Subtree(t) => {
            let mut s = json!({"subtree": t.root});
            if let Some(d) = t.depth {
                s["depth"] = json!(d);
            }
            s
        }
        Seeds::Query {
            query,
            params,
            column,
        } => {
            let mut s = json!({"query": query});
            if params.as_object().is_some_and(|m| !m.is_empty()) {
                s["params"] = params.clone();
            }
            if let Some(c) = column {
                s["column"] = json!(c);
            }
            s
        }
        // The rewrite of a neighbourhood keeps its own canonical form; it is never an `Expression` scope.
        Seeds::Ids(_) => unreachable!("an expression scope is never seeded by ids"),
    };
    let mut v = json!({"kind": "expression", "seeds": seeds});
    if let Some(e) = &x.expand {
        let mut m = json!({});
        if e.hops != 1 {
            m["hops"] = json!(e.hops);
        }
        match e.direction {
            Direction::Out => m["direction"] = json!("out"),
            Direction::In => m["direction"] = json!("in"),
            Direction::Both => {}
        }
        if let Some(t) = &e.edge_types {
            m["edgeTypes"] = json!(t);
        }
        if let Some(t) = &e.node_kinds {
            m["nodeKinds"] = json!(t);
        }
        if let Some(o) = &e.order {
            let by = match o.by {
                OrderBy::Degree => json!("degree"),
                OrderBy::EdgeWeight => json!({"edgeProperty": "weight"}),
            };
            m["order"] = json!({"by": by, "dir": if o.descending { "desc" } else { "asc" }});
        }
        if let Some(l) = e.limit {
            m["limit"] = json!(l);
        }
        v["expand"] = m;
    }
    v
}

/// A hash of the canonical expression (FNV-1a in `u64`, 16 hex digits, the same on every platform): what a token of a paged
/// evaluation carries, as the query's token carries the hash of the query (ADR 0050 section 5).
fn expression_hash(canonical: &Value) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in canonical.to_string().bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{h:016x}")
}

/// `{kind: "labels", kinds: [..], anchors?: [..], hops?}` (step 5b). Other keys are refused (nothing is guessed): a labels scope
/// has no direction or edge types. `hops` needs anchors and defaults to 1 with them.
fn parse_labels(scope: &Value) -> Result<Labels, Value> {
    let bad = |m: &str| refusal("scope", m.to_string());
    if let Some(k) = scope.as_object().and_then(|m| {
        m.keys()
            .find(|k| !["kind", "kinds", "anchors", "hops"].contains(&k.as_str()))
    }) {
        return Err(bad(&format!(
            "a labels scope has no key {k:?} (kind, kinds, anchors, hops)"
        )));
    }
    let strings = |v: &Value, what: &str| -> Result<BTreeSet<String>, Value> {
        v.as_array()
            .and_then(|l| {
                l.iter()
                    .map(|x| x.as_str().map(str::to_string))
                    .collect::<Option<BTreeSet<_>>>()
            })
            .ok_or_else(|| bad(&format!("{what} must be a list of strings")))
    };
    let kinds = strings(&scope["kinds"], "kinds")?;
    if kinds.is_empty() {
        return Err(bad("a labels scope needs at least one kind"));
    }
    let anchors = match scope.get("anchors") {
        None | Some(Value::Null) => None,
        Some(a) => {
            let a = strings(a, "anchors")?;
            if a.is_empty() {
                return Err(bad(
                    "anchors must not be empty (leave them out for every node of the kinds)",
                ));
            }
            Some(a.into_iter().collect::<Vec<_>>())
        }
    };
    let hops = match scope.get("hops") {
        None | Some(Value::Null) => None,
        Some(h) => Some(
            h.as_u64()
                .ok_or_else(|| bad("hops must be a whole number"))?,
        ),
    };
    if hops.is_some() && anchors.is_none() {
        return Err(bad(
            "hops belongs to anchors: a labels scope without anchors has none",
        ));
    }
    let hops = hops.unwrap_or(1);
    if hops > MAX_HOPS {
        return Err(bad(&format!("hops over the limit of {MAX_HOPS}")));
    }
    Ok(Labels {
        kinds: kinds.into_iter().collect(),
        anchors,
        hops: hops as usize,
    })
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
        Scope::Expression(x) => return canonical_expression(x),
        Scope::Labels(l) => {
            let mut v = json!({"kind": "labels", "kinds": l.kinds});
            if let Some(a) = &l.anchors {
                v["anchors"] = json!(a);
                v["hops"] = json!(l.hops);
            }
            return v;
        }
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

/// Provisional (#716): the edge kinds a scope follows, from its canonical form (`edgeTypes` of a neighbourhood, of the rule of an
/// expression); `None` when it follows every kind. The open ends of a scope (`boundary`, the stubs it makes, the counts and the
/// scene's segments) are the edges of these kinds across the cut: an edge of another kind is not followed, so opening its end
/// would show nothing, and it is not an open end of this scope (not at `unresolved` and not at `all` either). The edges among
/// the members stay whatever their kind.
pub(crate) fn followed_kinds(canonical: &Value) -> Option<BTreeSet<String>> {
    let types = canonical
        .get("edgeTypes")
        .or_else(|| canonical.pointer("/expand/edgeTypes"))?;
    Some(
        types
            .as_array()?
            .iter()
            .filter_map(|k| k.as_str().map(str::to_string))
            .collect(),
    )
}

/// Whether a scope that follows `kinds` (`followed_kinds`) follows an edge of `kind`.
pub(crate) fn follows(kinds: &Option<BTreeSet<String>>, kind: &str) -> bool {
    kinds.as_ref().is_none_or(|k| k.contains(kind))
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
    /// Step 5b: what the blocks `on: "kind"` say of each kind.
    kinds: BTreeMap<String, KindSet>,
    /// #765: the blocks `on: "subtree"` by `(root, depth)`, with the block's index and its number of ids.
    subtrees: BTreeMap<(String, Option<u64>), (usize, usize)>,
    /// Provisional (#836): the payload that blocks state for their ids, and the ids whose payload some block states (also those
    /// that have none).
    payload: BTreeMap<String, Value>,
    payload_stated: BTreeSet<String>,
}

/// The nodes of one kind that blocks `on: "kind"` list, with the host's count.
struct KindSet {
    count: usize,
    ids: BTreeSet<String>,
    /// Some block states the list to its end (no `more` for the kind): the union must then be the count.
    last: bool,
    block: usize,
}

impl KindSet {
    /// The kind is certified: the host stated the end of its list and the lists add up to the count.
    fn complete(&self) -> bool {
        self.last && self.ids.len() == self.count
    }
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
        if b.on != "adjacency" && b.on != "kind" && b.on != "subtree" {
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
        if let Some(p) = &b.payload {
            if let Some(id) = p.nodes.keys().find(|k| !ids.contains(k.as_str())) {
                return Err(mismatch(
                    i,
                    format!("payload for {id}, which is no id of the block"),
                ));
            }
            for id in &ids {
                let new = p.nodes.get(*id);
                if loaded.payload_stated.contains(*id) {
                    if loaded.payload.get(*id) != new {
                        return Err(mismatch(
                            i,
                            format!("blocks disagree on the payload of node {id}"),
                        ));
                    }
                } else {
                    loaded.payload_stated.insert(id.to_string());
                    if let Some(v) = new {
                        loaded.payload.insert(id.to_string(), v.clone());
                    }
                }
            }
        }
        if b.on == "kind" {
            certify_kind_block(i, b, &block_nodes, &mut loaded)?;
            continue;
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
        if b.on == "subtree" {
            certify_subtree_block(i, b, &ids, &declared, &child_sets)?;
            if let Some(root) = &b.root {
                loaded
                    .subtrees
                    .entry((root.clone(), b.depth))
                    .or_insert((i, ids.len()));
            }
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
        // The block's out and in edges of each id, in one pass over the edges (a self-loop counts as both).
        let mut carried: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
        for e in &b.edges {
            if b.counts.contains_key(e.source.as_str()) {
                carried.entry(e.source.as_str()).or_default().0 += 1;
            }
            if let Some(t) = e.target.as_deref().filter(|t| b.counts.contains_key(*t)) {
                carried.entry(t).or_default().1 += 1;
            }
        }
        for (id, c) in &b.counts {
            let (out, inn) = carried.get(id.as_str()).copied().unwrap_or_default();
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
    // A kind is certified when its lists add up to the host's count; a node of that kind that any block carries is in the list.
    for (kind, set) in &loaded.kinds {
        if set.last && set.ids.len() != set.count {
            return Err(mismatch(
                set.block,
                format!(
                    "kind {kind}: the host counts {} nodes, the blocks list {}",
                    set.count,
                    set.ids.len()
                ),
            ));
        }
        if set.complete() {
            if let Some(n) = loaded
                .nodes
                .values()
                .find(|n| n.kind == *kind && !set.ids.contains(&n.id))
            {
                return Err(mismatch(
                    loaded.node_block.get(&n.id).copied().unwrap_or(set.block),
                    format!(
                        "node {} is of kind {kind}, which the store lists without it",
                        n.id
                    ),
                ));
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

/// A block `on: "subtree"` (provisional, #765) is an adjacency block with children whose ids are exactly the root and its
/// descendants down to `depth`, by the children it certifies: an id left out, or one that is no descendant, refuses the block.
fn certify_subtree_block(
    index: usize,
    b: &Block,
    ids: &BTreeSet<&str>,
    declared: &BTreeSet<&str>,
    child_sets: &BTreeMap<&str, BTreeSet<String>>,
) -> Result<(), Value> {
    let Some(root) = b.root.as_deref() else {
        return Err(mismatch(index, "a subtree block names its root".into()));
    };
    let mut reached: BTreeSet<&str> = BTreeSet::from([root]);
    let mut frontier = vec![root];
    let mut level = 0u64;
    while !frontier.is_empty() && b.depth.is_none_or(|k| level < k) {
        let mut next = Vec::new();
        for id in frontier {
            // A declared-missing root has no children; every other id of the block has them certified.
            let Some(set) = child_sets.get(id) else {
                if declared.contains(id) {
                    continue;
                }
                return Err(mismatch(
                    index,
                    format!("subtree block: no certified children for {id}"),
                ));
            };
            for c in set {
                if reached.insert(c.as_str()) {
                    next.push(c.as_str());
                }
            }
        }
        frontier = next;
        level += 1;
    }
    // The ids at the last level need their children certified too (the cut's stubs), as in a level of the other protocol.
    if let Some(id) = frontier
        .iter()
        .find(|id| !child_sets.contains_key(*id) && !declared.contains(*id))
    {
        return Err(mismatch(
            index,
            format!("subtree block: no certified children for {id}"),
        ));
    }
    if reached != *ids {
        return Err(mismatch(
            index,
            "subtree block: its ids are not the root and its descendants to the depth".into(),
        ));
    }
    Ok(())
}

/// A block `on: "kind"` (step 5b): the nodes of some kinds, certified by the host's count like edges and children. A kind's list
/// may be a page (the kind is then in `more`, the list is not empty, and the demand names the cursor `after`); the last page
/// states the end, and then the union of the lists must be the count (a count that differs from the lists is refused).
fn certify_kind_block(
    i: usize,
    b: &Block,
    block_nodes: &BTreeMap<&str, &Node>,
    loaded: &mut Loaded,
) -> Result<(), Value> {
    if !(b.ids.is_empty()
        && b.edges.is_empty()
        && b.counts.is_empty()
        && b.missing.is_empty()
        && b.children.is_empty()
        && b.child_counts.is_empty())
    {
        return Err(mismatch(
            i,
            "a block on kind carries nodes, kinds, kindCounts, byKind and more only".into(),
        ));
    }
    let kinds: BTreeSet<&str> = b.kinds.iter().map(String::as_str).collect();
    if kinds.is_empty() || kinds.len() != b.kinds.len() {
        return Err(mismatch(
            i,
            "a block on kind names its kinds, each once".into(),
        ));
    }
    for (what, keys) in [
        ("kindCounts", b.kind_counts.keys().collect::<Vec<_>>()),
        ("byKind", b.by_kind.keys().collect()),
        ("more", b.more.iter().collect()),
    ] {
        if let Some(k) = keys.into_iter().find(|k| !kinds.contains(k.as_str())) {
            return Err(mismatch(
                i,
                format!("{what} names kind {k}, which the block does not answer"),
            ));
        }
    }
    for kind in &kinds {
        let Some(count) = b.kind_counts.get(*kind).copied() else {
            return Err(mismatch(
                i,
                format!("the block gives no kindCounts for kind {kind}"),
            ));
        };
        let list = b.by_kind.get(*kind).map(Vec::as_slice).unwrap_or_default();
        let set: BTreeSet<&str> = list.iter().map(String::as_str).collect();
        if set.len() != list.len() {
            return Err(mismatch(i, format!("kind {kind}: a node is listed twice")));
        }
        for id in &set {
            match block_nodes.get(id) {
                Some(n) if n.kind == *kind => {}
                Some(n) => {
                    return Err(mismatch(
                        i,
                        format!(
                            "node {id} is listed under kind {kind} and is of kind {}",
                            n.kind
                        ),
                    ))
                }
                None => {
                    return Err(mismatch(
                        i,
                        format!(
                            "node {id} is listed under kind {kind} and is not a node of the block"
                        ),
                    ))
                }
            }
        }
        let more = b.more.iter().any(|k| k == kind);
        if more && set.is_empty() {
            return Err(mismatch(
                i,
                format!("kind {kind}: a page with more to come lists no node"),
            ));
        }
        let entry = loaded.kinds.entry(kind.to_string()).or_insert(KindSet {
            count,
            ids: BTreeSet::new(),
            last: false,
            block: i,
        });
        if entry.count != count {
            return Err(mismatch(
                i,
                format!("blocks disagree on the count of kind {kind}"),
            ));
        }
        // A page with more to come must advance the list: a repeated page (or one that ignored the cursor `after`) would make the
        // engine demand the same page again for ever.
        if more && set.iter().all(|id| entry.ids.contains(*id)) {
            return Err(mismatch(
                i,
                format!("kind {kind}: a page with more to come lists no node beyond the cursor"),
            ));
        }
        entry.ids.extend(set.iter().map(|s| s.to_string()));
        entry.last |= !more;
        if entry.ids.len() > entry.count {
            return Err(mismatch(
                i,
                format!(
                    "kind {kind}: the host counts {count} nodes, the blocks list {}",
                    entry.ids.len()
                ),
            ));
        }
    }
    Ok(())
}

/// The demand for the nodes of the kinds of a labels scope that no certified list covers yet, or `None` when all are. A page is
/// named by the cursor `after` (the last id collected); `limit` is the most ids per kind and block (`maxDemand`).
fn kind_demand(kinds: &[String], loaded: &Loaded, round: u64, max_demand: usize) -> Option<Value> {
    let pending: Vec<&String> = kinds
        .iter()
        .filter(|k| !loaded.kinds.get(*k).is_some_and(KindSet::complete))
        .collect();
    if pending.is_empty() {
        return None;
    }
    let mut block = json!({"on": "kind", "kinds": pending, "limit": max_demand.max(1)});
    let after: BTreeMap<&String, &String> = pending
        .iter()
        .filter_map(|k| Some((*k, loaded.kinds.get(*k)?.ids.last()?)))
        .collect();
    if !after.is_empty() {
        block["after"] = json!(after);
    }
    Some(json!({"ok": false, "error": "demand",
        "demand": {"blocks": [block], "round": round.saturating_add(1)},
        "demandSize": pending.len()}))
}

/// The demand for the adjacency of nodes of a labels scope: at most `maxDemand` ids a round (the rest follows in the next round),
/// never `demandTooLarge`: the volume of a kind is not known before it is listed.
fn chunked_adjacency_demand(mut need: Vec<String>, round: u64, max_demand: usize) -> Value {
    need.stable_sort();
    need.truncate(max_demand.max(1));
    json!({"ok": false, "error": "demand",
        "demand": {"blocks": [{"on": "adjacency", "ids": need, "direction": "both"}], "round": round.saturating_add(1)},
        "demandSize": need.len()})
}

/// The blocks of a request. A block `on: "kind"` has no `ids`; every other block must have them (as before step 5b).
fn parse_blocks(v: &Value) -> Result<Vec<Block>, Value> {
    let malformed = |m: String| refusal("blockMismatch", format!("blocks are malformed: {m}"));
    let Some(b) = v.get("blocks").filter(|b| !b.is_null()) else {
        return Ok(Vec::new());
    };
    if let Some(list) = b.as_array() {
        if list
            .iter()
            .any(|x| x.get("on").and_then(Value::as_str) != Some("kind") && x.get("ids").is_none())
        {
            return Err(malformed("missing field `ids`".into()));
        }
    }
    serde_json::from_value(b.clone()).map_err(|e| malformed(e.to_string()))
}

/// The query of the seeds of an `expression` scope, as `(query, params, column)`: what a session runs over its own graph to know the
/// seed ids. `None` for every other scope, and for a scope that does not parse (`open_scope` reports that).
pub(crate) fn query_seed(scope: &Value) -> Option<(String, Value, Option<String>)> {
    match parse_scope(scope) {
        Ok(Scope::Expression(Expression {
            seeds:
                Seeds::Query {
                    query,
                    params,
                    column,
                },
            ..
        })) => Some((query, params, column)),
        _ => None,
    }
}

/// Provisional (ADR 0050): the ids of the nodes a query seed returns, ascending, from the answer of the query (`column` when it returns
/// several columns). Every cell of the column is a node (or null, which seeds nothing); a column of values or of a mix is not a
/// seed set. The `Err` is the refusal the request answers.
pub(crate) fn seed_ids_of_answer(
    answer: &Value,
    column: Option<&str>,
) -> Result<Vec<String>, Value> {
    let refuse =
        |code: &str, message: String| json!({"ok": false, "error": code, "message": message});
    let columns = answer["columns"].as_array().cloned().unwrap_or_default();
    let at = match column {
        Some(c) => columns
            .iter()
            .position(|x| x.as_str() == Some(c))
            .ok_or_else(|| refuse("scope", format!("the query has no column {c:?}")))?,
        None if columns.len() == 1 => 0,
        None => {
            return Err(refuse(
                "scope",
                "the query returns several columns: name one with `column`".into(),
            ))
        }
    };
    let name = columns[at].as_str().unwrap_or_default();
    let mut ids = std::collections::BTreeSet::new();
    let mut others = 0usize;
    for row in answer["rows"].as_array().into_iter().flatten() {
        match (row[at]["node"].as_str(), row[at].is_null()) {
            (Some(id), _) => {
                ids.insert(id.to_string());
            }
            (None, true) => {}
            (None, false) => others += 1,
        }
    }
    if others > 0 {
        let what = if ids.is_empty() {
            format!("the column {name:?} of the query holds no nodes")
        } else {
            format!("the column {name:?} of the query holds {others} cells that are not nodes among {} nodes", ids.len())
        };
        return Err(refuse("scope", what));
    }
    Ok(ids.into_iter().collect())
}

/// Provisional (ADR 0050, step 1): whether `scope` is a scope this resolver reads (its parse alone; nothing is evaluated).
pub(crate) fn check_scope(scope: &Value) -> Result<(), Value> {
    parse_scope(scope).map(|_| ())
}

/// Provisional (ADR 0050, step 1): the hash of the canonical form of a scope, as the answer's `q` of an expression scope.
pub(crate) fn scope_hash(scope: &Value) -> Result<String, Value> {
    Ok(expression_hash(&canonical(&parse_scope(scope)?)))
}

/// `openScope`: the members, stubs and boundary edges of a neighbourhood scope, or the demand for the blocks it still needs.
pub fn open_scope_response(v: &Value) -> Value {
    open_scope_capped(v, &Cap::default(), None)
}

/// `openScope` with the bounds of a session: the same answer, but a scope whose member count is known to exceed a bound is refused
/// as soon as the blocks in hand show it (`viewLimit`, `budget`: `wanted` is the count known then, `atLeast: true`), before the
/// traversal asks for the next round.
pub(crate) fn open_scope_capped(v: &Value, cap: &Cap, seed_ids: Option<&[String]>) -> Value {
    match open_scope(v, cap, seed_ids) {
        Ok(v) | Err(v) => v,
    }
}

/// Provisional (#598): the bounds that refuse a scope by its member count alone: the view limit of the session (`view`) and the
/// `nodes` of a budget. The count of the members found so far is checked after every level, not only the final scope.
#[derive(Clone, Debug, Default)]
pub(crate) struct Cap {
    pub view: Option<usize>,
    pub budget_nodes: Option<usize>,
    /// The `bytes` of the same budget, for the refusal's text only (the bytes cannot be known from a count).
    pub budget_bytes: Option<u64>,
}

impl Cap {
    /// The refusal when `known` members (a lower bound of the scope's size) are over a bound, else `Ok`.
    pub(crate) fn check(&self, known: usize) -> Result<(), Value> {
        if let Some(limit) = self.view.filter(|l| known > *l) {
            return Err(json!({"ok": false, "error": "viewLimit",
                "message": format!("the scope has at least {known} members, over the view limit of {limit}; nothing is loaded further and nothing is applied"),
                "wanted": known, "atLeast": true, "limit": limit}));
        }
        if let Some(nodes) = self.budget_nodes.filter(|n| known > *n) {
            return Err(json!({"ok": false, "error": "budget",
                "message": format!("the scope has at least {known} members, over the budget of {nodes} nodes, which a session never holds less than; nothing is loaded further and nothing is applied"),
                "budget": {"nodes": nodes, "bytes": self.budget_bytes},
                // The same keys as the refusal of `evict` (`pinned`, `wanted`); the bytes cannot be known from a count: `null`.
                "pinned": {"members": known, "nodes": known, "bytes": null},
                "wanted": {"nodes": known, "bytes": null},
                "atLeast": true}));
        }
        Ok(())
    }
}

/// What the resolver found: the members (the value is the level they were reached at) and, when the rule had a `limit`, what it did.
struct Resolved {
    depth: BTreeMap<String, usize>,
    bound: Option<Bound>,
}

/// ADR 0050 section 5: the limit of a rule, whether it was reached, and how many candidates of the level that it cut were not taken.
/// A bound that cut is not an incomplete graph: the members are exact for the rule.
struct Bound {
    limit: usize,
    reached: bool,
    left: usize,
}

/// The members of a query seed, from the session: `seed_ids` (made by `EngineSession::open_scope`). A request that has none for
/// its query seed (a stateless `openScope`) is refused: the query needs a graph to read.
fn open_scope(v: &Value, cap: &Cap, seed_ids: Option<&[String]>) -> Result<Value, Value> {
    let scope = parse_scope(&v["scope"])?;
    let round = v["round"].as_u64().unwrap_or(0);
    let max_demand = v["maxDemand"].as_u64().map_or(DEFAULT_MAX_DEMAND, |m| {
        usize::try_from(m).unwrap_or(usize::MAX)
    });
    let blocks = parse_blocks(v)?;
    let mut revision = v.get("revision").filter(|r| !r.is_null()).cloned();
    let loaded = load_blocks(&blocks, &mut revision)?;

    let resolved = match scope.as_expression() {
        // The neighbourhood, the subtree and the expression go through one resolver (ADR 0050 section 3).
        Some(expression) => resolve(
            &expression,
            seed_ids,
            &loaded,
            (round, max_demand, subtree_blocks_announced(v)),
            cap,
        )?,
        None => match &scope {
            Scope::Labels(l) => Resolved {
                depth: traverse_labels(l, &loaded, round, max_demand, cap)?,
                bound: None,
            },
            _ => unreachable!("every other kind is an expression"),
        },
    };
    open_scope_from(&scope, &loaded, resolved, revision, round)
}

/// The demand for the adjacency of `missing` (ascending ids), or the refusal of one over `max_demand`.
fn adjacency_demand(
    missing: Vec<String>,
    children: bool,
    round: u64,
    max_demand: usize,
) -> Result<(), Value> {
    if missing.is_empty() {
        return Ok(());
    }
    if missing.len() > max_demand {
        return Err(json!({"ok": false, "error": "demandTooLarge",
            "message": "the demand is over the limit; nothing is loaded",
            "demandSize": missing.len(), "maxDemand": max_demand}));
    }
    let mut block = json!({"on": "adjacency", "ids": missing, "direction": "both"});
    if children {
        block["children"] = json!(true);
    }
    Err(json!({"ok": false, "error": "demand",
        "demand": {"blocks": [block], "round": round.saturating_add(1)},
        "demandSize": missing.len()}))
}

/// Provisional (#765): whether the host answers blocks `on: "subtree"` (`subtreeBlocks: true` in the request). Without it the demand
/// is the level-by-level one of before.
pub(crate) fn subtree_blocks_announced(v: &Value) -> bool {
    v["subtreeBlocks"].as_bool() == Some(true)
}

/// Provisional (#765): the subtree block for `(root, rest)` that the traversal reads, marked as matched; it must not be over the cap.
/// The block of another root or another depth than the one demanded is never marked, and `unmatched_subtree` refuses it.
pub(crate) fn match_subtree(
    loaded: &Loaded,
    id: &str,
    rest: Option<usize>,
    matched: &mut BTreeSet<(String, Option<u64>)>,
    cap: &Cap,
) -> Result<(), Value> {
    let key = (id.to_string(), rest.map(|k| k as u64));
    if let Some((_, size)) = loaded.subtrees.get(&key) {
        cap.check(*size)?;
        matched.insert(key);
    }
    Ok(())
}

/// Provisional (#765): a block `on: "subtree"` that answers no demand of this traversal is `blockMismatch` (not ignored, so a host
/// cannot keep the engine asking until `maxRounds` with answers for something else).
pub(crate) fn unmatched_subtree(
    loaded: &Loaded,
    matched: &BTreeSet<(String, Option<u64>)>,
) -> Result<(), Value> {
    match loaded.subtrees.iter().find(|(k, _)| !matched.contains(*k)) {
        None => Ok(()),
        Some(((root, depth), (index, _))) => Err(mismatch(
            *index,
            format!("the subtree block for root {root}, depth {depth:?} answers no demand"),
        )),
    }
}

/// The most ids a subtree block may have: the tightest bound the session knows.
pub(crate) fn subtree_limit(cap: &Cap) -> Option<usize> {
    [cap.view, cap.budget_nodes].into_iter().flatten().min()
}

/// Provisional (#765): the demand for the whole subtree below each of `roots` (`depth` levels below each; all when `None`), one
/// block per root, in one round. Like the adjacency demand, over `max_demand` roots it loads nothing.
/// `limit` (when the session has a view limit or a node budget) is the most ids a block may have; a host must not answer one over it.
pub(crate) fn subtree_demand(
    roots: &[String],
    depth: Option<usize>,
    round: u64,
    (max_demand, limit): (usize, Option<usize>),
) -> Result<(), Value> {
    if roots.is_empty() {
        return Ok(());
    }
    if roots.len() > max_demand {
        return Err(json!({"ok": false, "error": "demandTooLarge",
            "message": "the demand is over the limit; nothing is loaded",
            "demandSize": roots.len(), "maxDemand": max_demand}));
    }
    let blocks: Vec<Value> = roots
        .iter()
        .map(|r| {
            let mut b = json!({"on": "subtree", "root": r});
            if let Some(k) = depth {
                b["depth"] = json!(k);
            }
            if let Some(l) = limit {
                b["limit"] = json!(l);
            }
            b
        })
        .collect();
    Err(json!({"ok": false, "error": "demand",
        "demand": {"blocks": blocks, "round": round.saturating_add(1)},
        "demandSize": roots.len()}))
}

/// Provisional (ADR 0050 section 1, step 1): the members of an expression, one level per round.
///
/// 1. The seeds: ids as given; a subtree level by level (the adjacency and the certified children of each level are demanded).
/// 2. The expansion (`expand`; without it, no hops): the adjacency of the members of a level is needed (to know the boundary), then
///    the candidates are the nodes one allowed edge away that are not members yet and are of `nodeKinds`; with an `order` they are
///    sorted by it, ties by id, and with a `limit` only the first of them are taken. A candidate that is not taken is not expanded
///    from. With `order: degree` the adjacency of the candidates is demanded first, as the degree is read from it.
///
/// The members are a function of the structure and the expression only: blocks in any order give the same answer.
fn resolve(
    x: &Expression,
    seed_ids: Option<&[String]>,
    loaded: &Loaded,
    (round, max_demand, subtree_blocks): (u64, usize, bool),
    cap: &Cap,
) -> Result<Resolved, Value> {
    let mut depth: BTreeMap<String, usize> = BTreeMap::new();
    match &x.seeds {
        Seeds::Ids(ids) => depth.extend(ids.iter().map(|id| (id.clone(), 0))),
        Seeds::Query { .. } => {
            let ids = seed_ids.ok_or_else(|| {
                refusal(
                    "scope",
                    "a query seed is read from the graph of a session: open the scope in a session (`open: true`) that holds the graph to query".into(),
                )
            })?;
            if ids.is_empty() {
                return Err(refusal(
                    "emptySeeds",
                    "the query of the seeds returned no node".into(),
                ));
            }
            depth.extend(ids.iter().map(|id| (id.clone(), 0)));
        }
        Seeds::Subtree(t) => {
            depth = resolve_subtree(t, loaded, (round, max_demand, subtree_blocks), cap)?
        }
    }
    let seeded_by_ids = !matches!(x.seeds, Seeds::Subtree(_));
    let plain = Expand {
        hops: 0,
        direction: Direction::Both,
        edge_types: None,
        node_kinds: None,
        order: None,
        limit: None,
    };
    let rule = x.expand.as_ref().unwrap_or(&plain);
    let mut frontier: Vec<String> = depth.keys().cloned().collect();
    let mut taken = 0usize;
    let mut left = 0usize;
    for d in 0..=rule.hops {
        let missing: Vec<String> = frontier
            .iter()
            .filter(|id| !loaded.adjacency.contains_key(*id))
            .cloned()
            .collect();
        adjacency_demand(missing, false, round, max_demand)?;
        if d == 0 && seeded_by_ids {
            if let Some(a) = frontier.iter().find(|a| !loaded.nodes.contains_key(*a)) {
                return Err(refusal(
                    "unknownAnchor",
                    format!("the store has no node {a}"),
                ));
            }
        }
        // A level that was cut ends the expansion (its members' adjacency was demanded above).
        if d == rule.hops || left > 0 {
            break;
        }
        // The candidates, each with the best weight of the edges that lead to it from the frontier.
        let mut candidates: BTreeMap<String, u32> = BTreeMap::new();
        let ascending = rule.order.as_ref().is_some_and(|o| !o.descending);
        for id in &frontier {
            for eid in &loaded.adjacency[id] {
                let e = &loaded.edges[eid];
                if rule
                    .edge_types
                    .as_ref()
                    .is_some_and(|t| !t.contains(&e.kind))
                {
                    continue;
                }
                let mut reach = |o: Option<&str>| {
                    if let Some(o) = o {
                        let kind_ok = |n: &Node| {
                            rule.node_kinds
                                .as_ref()
                                .is_none_or(|kinds| kinds.contains(&n.kind))
                        };
                        if loaded.nodes.get(o).is_some_and(kind_ok) && !depth.contains_key(o) {
                            let w = e.count().min(u32::MAX as usize) as u32;
                            candidates
                                .entry(o.to_string())
                                .and_modify(|b| {
                                    *b = if ascending { (*b).min(w) } else { (*b).max(w) }
                                })
                                .or_insert(w);
                        }
                    }
                };
                if e.source == *id && rule.direction != Direction::In {
                    reach(e.target.as_deref());
                }
                if e.target.as_deref() == Some(id.as_str()) && rule.direction != Direction::Out {
                    reach(Some(e.source.as_str()));
                }
            }
        }
        if rule
            .order
            .as_ref()
            .is_some_and(|o| matches!(o.by, OrderBy::Degree))
        {
            let missing: Vec<String> = candidates
                .keys()
                .filter(|id| !loaded.adjacency.contains_key(*id))
                .cloned()
                .collect();
            adjacency_demand(missing, false, round, max_demand)?;
        }
        let mut order: Vec<(String, u64)> = candidates
            .into_iter()
            .map(|(id, weight)| {
                let key = match rule.order.as_ref().map(|o| &o.by) {
                    Some(OrderBy::Degree) => loaded.adjacency[&id]
                        .iter()
                        .filter(|eid| {
                            let e = &loaded.edges[*eid];
                            e.target.as_deref().is_some_and(|t| {
                                !loaded.missing.contains(t) && !loaded.missing.contains(&e.source)
                            })
                        })
                        .count() as u64,
                    Some(OrderBy::EdgeWeight) => u64::from(weight),
                    None => 0,
                };
                (id, key)
            })
            .collect();
        if let Some(o) = &rule.order {
            // Ties by id, whatever the direction.
            order.stable_sort_by(|a, b| {
                let by_key = a.1.cmp(&b.1);
                (if o.descending {
                    by_key.reverse()
                } else {
                    by_key
                })
                .then_with(|| a.0.cmp(&b.0))
            });
        }
        let room = rule.limit.map_or(usize::MAX, |l| l - taken);
        left = order.len().saturating_sub(room);
        order.truncate(room);
        taken += order.len();
        let mut next: Vec<String> = order.into_iter().map(|(id, _)| id).collect();
        next.stable_sort();
        for n in &next {
            depth.insert(n.clone(), d + 1);
        }
        cap.check(depth.len())?;
        frontier = next;
    }
    let bound = rule.limit.map(|limit| Bound {
        limit,
        reached: taken >= limit,
        left,
    });
    Ok(Resolved { depth, bound })
}

/// The seeds of a subtree: one level of containment per round. A level needs the adjacency and the certified children of
/// each of its nodes (the demand carries `children: true`); the next level is the children not yet reached. Stops at `depth`.
fn resolve_subtree(
    scope: &Subtree,
    loaded: &Loaded,
    (round, max_demand, subtree_blocks): (u64, usize, bool),
    cap: &Cap,
) -> Result<BTreeMap<String, usize>, Value> {
    let mut depth: BTreeMap<String, usize> = BTreeMap::from([(scope.root.clone(), 0)]);
    let mut frontier: Vec<String> = vec![scope.root.clone()];
    let mut d = 0usize;
    let mut matched = BTreeSet::new();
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
        if subtree_blocks {
            let rest = scope.depth.map(|k| k - d);
            for id in &frontier {
                match_subtree(loaded, id, rest, &mut matched, cap)?;
            }
            unmatched_subtree(loaded, &matched)?;
            subtree_demand(&missing, rest, round, (max_demand, subtree_limit(cap)))?;
        } else {
            adjacency_demand(missing, true, round, max_demand)?;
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
        cap.check(depth.len())?;
        frontier = next.into_iter().collect();
    }
    Ok(depth)
}

/// The traversal of a labels scope. Without anchors: the certified lists of the kinds are the members (round one asks for the lists,
/// then the adjacency of the members, `maxDemand` ids a round). With anchors: the nodes of the kinds within `hops` edges of an
/// anchor, along paths whose nodes after the anchor are all of those kinds (a node of another kind is not crossed: the scope is
/// the kinds' own subgraph around the anchors, and it can be read again from the members and their boundary alone). An anchor is
/// a member only if it is of those kinds.
fn traverse_labels(
    scope: &Labels,
    loaded: &Loaded,
    round: u64,
    max_demand: usize,
    cap: &Cap,
) -> Result<BTreeMap<String, usize>, Value> {
    let in_kinds = |id: &str| {
        loaded
            .nodes
            .get(id)
            .is_some_and(|n| scope.kinds.contains(&n.kind))
    };
    let Some(anchors) = &scope.anchors else {
        if let Some(demand) = kind_demand(&scope.kinds, loaded, round, max_demand) {
            return Err(demand);
        }
        let members: BTreeSet<&String> = scope
            .kinds
            .iter()
            .flat_map(|k| loaded.kinds[k].ids.iter())
            .collect();
        cap.check(members.len())?;
        let need: Vec<String> = members
            .iter()
            .filter(|id| !loaded.adjacency.contains_key(**id))
            .map(|id| id.to_string())
            .collect();
        if !need.is_empty() {
            return Err(chunked_adjacency_demand(need, round, max_demand));
        }
        return Ok(members.into_iter().map(|id| (id.clone(), 0)).collect());
    };
    let mut reach: BTreeMap<String, usize> = anchors.iter().map(|a| (a.clone(), 0)).collect();
    let mut frontier: Vec<String> = anchors.clone();
    for d in 0..=scope.hops {
        let need: Vec<String> = frontier
            .iter()
            .filter(|id| !loaded.adjacency.contains_key(*id))
            .cloned()
            .collect();
        if !need.is_empty() {
            return Err(chunked_adjacency_demand(need, round, max_demand));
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
                for o in [Some(e.source.as_str()), e.target.as_deref()]
                    .into_iter()
                    .flatten()
                {
                    if in_kinds(o) && !reach.contains_key(o) {
                        next.insert(o.to_string());
                    }
                }
            }
        }
        for n in &next {
            reach.insert(n.clone(), d + 1);
        }
        // Every node of `reach` but the anchors is of the kinds; the count is a lower bound of the scope.
        cap.check(reach.keys().filter(|id| in_kinds(id)).count())?;
        frontier = next.into_iter().collect();
    }
    reach.retain(|id, _| in_kinds(id));
    Ok(reach)
}

/// The answer of an opened scope from the members (`depth` holds their ids): their edges, the boundary, the stubs.
fn open_scope_from(
    scope: &Scope,
    loaded: &Loaded,
    resolved: Resolved,
    revision: Option<Value>,
    round: u64,
) -> Result<Value, Value> {
    let Resolved { depth, bound } = resolved;
    let canonical = canonical(scope);
    let followed = followed_kinds(&canonical);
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
            // Exactly one end is a member (the edge is in the adjacency of one at least). An edge of a kind the scope does not
            // follow is not an open end of it (#716). The direction is the member's.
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
    // An expression seeded by a subtree has the children of its seed members only (the members the expansion added have none).
    let subtree_seeded = matches!(
        scope,
        Scope::Subtree(_)
            | Scope::Expression(Expression {
                seeds: Seeds::Subtree(_),
                ..
            })
    );
    if subtree_seeded {
        for id in depth.keys() {
            for c in loaded.children.get(id).into_iter().flatten() {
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
    boundary.stable_sort_by(|a, b| a["edge"].as_str().cmp(&b["edge"].as_str()));
    inner.stable_sort_by(|a, b| a.id.cmp(&b.id));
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
    let mut answer = json!({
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
    });
    if let Scope::Expression(_) = scope {
        // The hash of the expression, for the tokens of a paged evaluation (ADR 0050 section 5).
        answer["q"] = json!(expression_hash(&canonical));
    }
    if let Some(b) = bound {
        // The rule's limit, apart from `completeness`: a bound that cut leaves the members exact for the rule.
        answer["bound"] = json!({"limit": b.limit, "reached": b.reached, "left": b.left});
    }
    Ok(answer)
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
    let revision = v.get("revision").cloned().unwrap_or(Value::Null);
    let mut answer = reference_blocks(&graph, &revision, demands);
    // Provisional (#836): a demand with `payload: true` is answered with the payload of its ids from the request's
    // `payload: {nodes: {id: P}}` (one block per demand, in order; a block states the ids it has no entry for as without payload).
    if let (Some(map), Some(blocks)) = (
        v["payload"]["nodes"].as_object(),
        answer["blocks"].as_array_mut(),
    ) {
        for (d, block) in demands.iter().zip(blocks.iter_mut()) {
            if d["payload"].as_bool() != Some(true) || block["on"] != "adjacency" {
                continue;
            }
            let nodes: serde_json::Map<String, Value> = block["ids"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|id| id.as_str())
                .filter_map(|id| Some((id.to_string(), map.get(id)?.clone())))
                .collect();
            block["payload"] = json!({ "nodes": nodes });
        }
    }
    answer
}

/// `reference_blocks_response` on a graph in hand (a lens evaluates its subgraph over the graph it lays out, ADR 0050).
pub(crate) fn reference_blocks(graph: &Graph, revision: &Value, demands: &[Value]) -> Value {
    let nodes: BTreeMap<&str, &Node> = graph.nodes.iter().map(|n| (n.id.as_str(), n)).collect();
    let revision = revision.clone();
    let mut blocks = Vec::new();
    for d in demands {
        if d["on"].as_str() == Some("kind") {
            match kind_block(&graph.nodes, &nodes, &revision, d) {
                Ok(block) => blocks.push(block),
                Err(refused) => return refused,
            }
            continue;
        }
        if d["on"].as_str() == Some("subtree") {
            match subtree_block(graph, &nodes, &revision, d) {
                Ok(block) => blocks.push(block),
                Err(refused) => return refused,
            }
            continue;
        }
        if d["on"].as_str() != Some("adjacency") {
            return refusal(
                "demands",
                "only adjacency, subtree and kind demands are known".into(),
            );
        }
        let Some(ids) = d["ids"]
            .as_array()
            .and_then(|l| l.iter().map(Value::as_str).collect::<Option<BTreeSet<_>>>())
        else {
            return refusal("demands", "ids must be a list of strings".into());
        };
        match adjacency_block(
            graph,
            &nodes,
            &revision,
            &ids,
            d["children"].as_bool() == Some(true),
        ) {
            Ok(block) => blocks.push(block),
            Err(refused) => return refused,
        }
    }
    json!({"ok": true, "revision": revision, "blocks": blocks})
}

/// The block the reference adapter answers for an adjacency demand: see `reference_blocks_response`. `children` also certifies the
/// containment children of the ids that exist (step 5a).
fn adjacency_block(
    graph: &Graph,
    nodes: &BTreeMap<&str, &Node>,
    revision: &Value,
    ids: &BTreeSet<&str>,
    children_wanted: bool,
) -> Result<Value, Value> {
    let edges: Vec<&Edge> = graph
        .edges
        .iter()
        .filter(|e| {
            ids.contains(e.source.as_str()) || e.target.as_deref().is_some_and(|t| ids.contains(t))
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
    if children_wanted {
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
                return Err(refusal(
                    "blockMismatch",
                    format!("node {id} is in a cycle of parents"),
                ));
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
    if children_wanted {
        block["childCounts"] = json!(children
            .iter()
            .map(|(id, l)| (*id, l.len()))
            .collect::<BTreeMap<_, _>>());
        block["children"] = json!(children);
    }
    Ok(block)
}

/// The block the reference adapter answers for a demand `{on: "subtree", root, depth?}` (provisional, #765): the adjacency block with
/// the containment children of the root and of its descendants down to `depth` (all of them without it), marked `on: "subtree"`
/// with `root` and `depth`. A root the graph lacks gives a block of that id alone, declared missing.
fn subtree_block(
    graph: &Graph,
    nodes: &BTreeMap<&str, &Node>,
    revision: &Value,
    d: &Value,
) -> Result<Value, Value> {
    let Some(root) = d["root"].as_str() else {
        return Err(refusal("demands", "root must be a string".into()));
    };
    let depth = match d.get("depth") {
        None | Some(Value::Null) => None,
        Some(x) => Some(
            x.as_u64()
                .ok_or_else(|| refusal("demands", "depth must be a whole number".into()))?,
        ),
    };
    let mut kids: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for n in &graph.nodes {
        if let Some(p) = n.parent_id.as_deref() {
            kids.entry(p).or_default().push(n.id.as_str());
        }
    }
    let mut ids: BTreeSet<&str> = BTreeSet::from([root]);
    let mut frontier = vec![root];
    let mut level = 0u64;
    while !frontier.is_empty() && depth.is_none_or(|k| level < k) {
        let mut next = Vec::new();
        for id in frontier {
            for c in kids.get(id).into_iter().flatten() {
                if ids.insert(c) {
                    next.push(*c);
                }
            }
        }
        frontier = next;
        level += 1;
    }
    // A host must not answer a block over the demand's `limit`: it says so instead (the engine would refuse the block anyway).
    if let Some(limit) = d["limit"].as_u64() {
        if ids.len() as u64 > limit {
            let mut refused = refusal(
                "tooLarge",
                format!(
                    "the subtree of {root} has {} nodes, over the limit of {limit}",
                    ids.len()
                ),
            );
            refused["size"] = json!(ids.len());
            refused["limit"] = json!(limit);
            return Err(refused);
        }
    }
    let mut block = adjacency_block(graph, nodes, revision, &ids, true)?;
    block["on"] = json!("subtree");
    block["root"] = json!(root);
    if let Some(k) = depth {
        block["depth"] = json!(k);
    }
    Ok(block)
}

/// The block the reference adapter answers for a demand `{on: "kind", kinds, after?, limit?}` (step 5b): per kind the count of
/// all its nodes, and the ids ascending after the cursor `after[kind]`, at most `limit` of them; a kind with more to come is in
/// `more`. The nodes of the block are those listed and all their ancestors.
fn kind_block(
    all: &[Node],
    nodes: &BTreeMap<&str, &Node>,
    revision: &Value,
    d: &Value,
) -> Result<Value, Value> {
    let Some(kinds) = d["kinds"]
        .as_array()
        .and_then(|l| l.iter().map(Value::as_str).collect::<Option<BTreeSet<_>>>())
    else {
        return Err(refusal("demands", "kinds must be a list of strings".into()));
    };
    let limit = match d.get("limit") {
        None | Some(Value::Null) => usize::MAX,
        Some(l) => l
            .as_u64()
            .map(|l| usize::try_from(l).unwrap_or(usize::MAX))
            .ok_or_else(|| refusal("demands", "limit must be a whole number".into()))?,
    };
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    let mut by_kind: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    let mut more: BTreeSet<&str> = BTreeSet::new();
    let mut wanted: BTreeSet<&str> = BTreeSet::new();
    for kind in &kinds {
        let mut ids: Vec<&str> = all
            .iter()
            .filter(|n| n.kind == *kind)
            .map(|n| n.id.as_str())
            .collect();
        ids.sort_unstable();
        counts.insert(kind, ids.len());
        let after = d["after"][*kind].as_str();
        let rest: Vec<&str> = ids
            .into_iter()
            .filter(|id| after.is_none_or(|a| *id > a))
            .collect();
        if rest.len() > limit {
            more.insert(kind);
        }
        let page: Vec<&str> = rest.into_iter().take(limit).collect();
        wanted.extend(page.iter().copied());
        by_kind.insert(kind, page);
    }
    let mut with_ancestors = wanted.clone();
    for id in &wanted {
        let mut at = nodes[id].parent_id.as_deref();
        let mut walked = BTreeSet::from([*id]);
        while let Some(p) = at {
            if !walked.insert(p) {
                return Err(refusal(
                    "blockMismatch",
                    format!("node {id} is in a cycle of parents"),
                ));
            }
            with_ancestors.insert(p);
            at = nodes.get(p).and_then(|n| n.parent_id.as_deref());
        }
    }
    let mut block = json!({"on": "kind", "kinds": kinds, "revision": revision, "complete": true,
        "nodes": with_ancestors.iter().filter_map(|i| nodes.get(i)).collect::<Vec<_>>(),
        "kindCounts": counts, "byKind": by_kind});
    if !more.is_empty() {
        block["more"] = json!(more);
    }
    Ok(block)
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
        auto_page: None,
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

const MORE_KINDS_SHAPE: &str =
    "load: partial.expansions moreKinds must be a non-empty array of strings";

/// Step 5b: the kinds an expansion added are a list of strings.
fn more_kinds_shaped(list: &[Value]) -> bool {
    list.iter().all(|e| {
        e.get("moreKinds").is_none_or(|k| {
            k.as_array()
                .is_some_and(|l| !l.is_empty() && l.iter().all(Value::is_string))
        })
    })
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
        if !more_kinds_shaped(list) {
            return Err(MORE_KINDS_SHAPE.into());
        }
    }
    if let Some(b) = r.get("budget").filter(|x| !x.is_null()) {
        evict::parse_budget(b).map_err(|m| format!("load: partial.budget: {m}"))?;
    }
    if let Some(a) = r.get("autoPage").filter(|x| !x.is_null()) {
        expand::parse_auto_page(a).map_err(|m| format!("load: partial.autoPage: {m}"))?;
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
    if let Some(a) = &p.auto_page {
        expand::parse_auto_page(a).map_err(|m| format!("load: partial.autoPage: {m}"))?;
    }
    if !evictions_shaped(&p.evictions) {
        return Err(EVICTIONS_SHAPE.into());
    }
    if !more_kinds_shaped(&p.expansions) {
        return Err(MORE_KINDS_SHAPE.into());
    }
    // Step 5b: a labels scope is read again, and what it declares must hold. Without anchors it holds every node of its kinds,
    // so no stub is of one of them (the declared members are never evicted); `moreKinds` belongs to labels scopes alone.
    let scope = match p.scope["kind"].as_str() {
        Some("labels") => Some(parse_scope(&p.scope).map_err(|e| {
            format!(
                "load: partial.scope: {}",
                e["message"].as_str().unwrap_or("not a scope")
            )
        })?),
        _ => None,
    };
    if scope.is_none() && p.expansions.iter().any(|e| e.get("moreKinds").is_some()) {
        return Err(
            "load: partial.expansions names moreKinds, which only a labels scope has".into(),
        );
    }
    let mut stub_ids = BTreeSet::new();
    for stub in &p.stubs {
        let id = stub["id"]
            .as_str()
            .ok_or("load: partial.stubs entries need a string id")?;
        if let Some(Scope::Labels(Labels {
            kinds,
            anchors: None,
            ..
        })) = &scope
        {
            if stub["kind"]
                .as_str()
                .is_some_and(|k| kinds.iter().any(|x| x == k))
            {
                return Err(format!(
                    "load: partial.stubs names {id}, of a kind the labels scope holds entirely (a stub is outside the scope)"
                ));
            }
        }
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
            // Stage 8a (ADR 0044): a query that demands its frontier carries its own record, about what it read.
            if answer.get("completeness").is_some() && request["demand"]["structure"] == true {
                return;
            }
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
    // A scope that follows some edge kinds only holds the edges of those kinds across its cut (#716): the rest were not read.
    if let Some(kinds) = followed_kinds(&p.scope) {
        c["edgeTypes"] = json!(kinds);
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
