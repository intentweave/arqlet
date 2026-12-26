//! Provisional (ADR 0049 addendum "a lens rendered with any layout", #726, step 1): the operation `lens`, with
//! `render: {strategy: "layered", as: "containers"}`.
//!
//! A lens here is `{grouping?, filter?, render}`. It is evaluated in the order of the ADR: the filter drops nodes and edges, the
//! grouping makes the group tree, and the rendering draws it. The result is one **resolved lens**: members, groups (ids, labels, the
//! node a group stands for), the places of every member (a primary place and references) and the edges between members.
//!
//! The layered rendering reads the resolved lens as a graph of its own, the *derived graph*: the members as leaves, the groups as
//! containers of kind `group`, a reference as a leaf of kind `reference` (`ref:<group id>:<node id>`, no edges), and the edges between
//! members. It is laid out by the engine's ordinary import with `liftEdges` (so every edge joins two siblings and the local toggle
//! of ADR 0037 can continue the drawing). The canonical graph is not touched, and a lens view is an ordinary layered snapshot of the
//! derived graph.
//!
//! * `grouping` is an ordered list of steps, outermost first (later steps nest). `{by: "kind"}`: one group per node kind (id
//!   `kind:<k>`, label the kind). `{by: {relation: <edge kind>, container: "source" | "target"}}`: the node at the `container` end of
//!   the member's edges of that kind is the group, drawn once as a box with its own label, never also a leaf (id = node id, nested
//!   `parentId/id`). A member without a value in a step is in the group `none:<step>`, labelled "No group". A member with several
//!   values has one place per combination: the first (the step's order, then the id) is primary and owns the edges, the others are
//!   references (ADR 0034 section 15).
//! * `filter` is `{nodeKinds?, nodes?, edgeKinds?}`: it drops members and edges from the lens. A node that is the group of a step is
//!   never dropped by it (to drop a group, drop its members or the relation).
//!
//! What the answer says. `kept` and `moved` are positions only: a box is kept when its top-left corner did not move by more than the
//! tolerance (sizes may change; a group that grew has the same place). `dropped` counts what the lens left out by reason (filtered
//! nodes, group nodes whose own places in other steps are not drawn, unresolved edges, edges of the grouping relation, edges of a
//! filtered kind, edges with an end that is not a member). A lifted route (an edge between boxes of different groups) stands for all
//! the edges of that pair of boxes: it carries the first edge's id, `weight` (edges one way) and `backWeight` (edges the other way);
//! the ids of the other edges are not listed. Ids of the answer are those of the nodes and groups of the lens, not of its source.
//!
//! Step 2 (#726): `render.as: "lanes"` draws one lane per group of a one-step grouping (the pipeline's memberships lanes over the
//! transient dimension `lens` of the derived graph; a reference is a box in each further lane); `toggle` takes one id, or
//! `containers: "all" | {depth} | [ids]` with `to` as the general toggle does, toggled one by one and answered as one scene; a lane is not collapsed (#727); a request with
//! `start.carry` over an open view switches grouping or filter with the shared boxes pinned (`carried`). Measured: it does not keep
//! the places at scale and costs about twice a fresh layout (`benchmarks/results/lens-switch-20261213.md`).
//!
//! "Lens view" here is the layered drawing of the operation `lens` (`LensView`); it is not an overview lens view of the shared store
//! (`views/lens.rs`, ADR 0034), which draws the overview's disc packing and is unchanged.
//!
//! Hosts: `dispatch` answers the operation statelessly (`graph` or `snapshot` in the request, the lens snapshot in the answer); an
//! `EngineSession` keeps the lens view (`LensView`) and answers `lens` from its source graph, with the versions of ADR 0049 A7.
use crate::protocol::{handle, Edit, Request, Response};
use crate::ContainerSet;
use arqlet_layout::communities::{
    parse_reference, reference_id, with_group_references, GroupStep, REFERENCE_KIND,
    REFERENCE_PREFIX,
};
use arqlet_model::StableSort;
use arqlet_model::{
    Edge, Graph, MembershipDimension, MembershipGroup, Memberships, Node, Snapshot,
};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};

/// The rendering strategies that are built. Any other is refused naming it (ADR 0049 A2 decision 4).
pub const BUILT_STRATEGIES: [&str; 4] = ["layered", "pack", "overview", "organic"];

/// The rendering of a lens, as the request names it (`overview` is another name of `pack`, ADR 0049 A2 decision 7).
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Strategy {
    Layered,
    /// The overview's form: the groups packed as discs, the members inside them (`crate::overview`).
    Pack,
    /// The fallback of A2 decision 7 until organic inside containers exists (#724): the pack of the groups, the members of a group
    /// set loosely, by the overview's forces with the `ORGANIC_*` values.
    Organic,
}

impl Strategy {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Layered => "layered",
            Self::Pack => "pack",
            Self::Organic => "organic",
        }
    }
}

/// The forces of the organic fallback: more repulsion and less pull to the centre than the overview's defaults (0.05 and 0.1, which
/// pack the discs tightly), so that the members of a group spread by their links instead of lying packed.
const ORGANIC_CHARGE: f64 = 0.6;
const ORGANIC_GRAVITY: f64 = 0.03;

/// The bus keys of `render` (the layout options of the same names, ADR 0005 and #770), for the layered rendering.
const BUS_KEYS: [&str; 2] = ["busStyle", "trunks"];

/// The keys of `render` of a lens drawn as bus lines (`as: "bus"`) besides the ones all renderings have.
const BUS_LENS_KEYS: [&str; 1] = ["members"];

const LENS_KEYS: [&str; 5] = ["grouping", "filter", "render", "groups", "subgraph"];

enum Step {
    Kind,
    /// An edge kind and whether the group is the target end (else the source end).
    Relation(String, bool),
    /// Provisional (#753): the rows of a Cypher query, `member` and `group` (`crate::lens_query`).
    Query(String),
}

#[derive(Default)]
struct Filter {
    node_kinds: BTreeSet<String>,
    nodes: BTreeSet<String>,
    edge_kinds: BTreeSet<String>,
}

struct Definition {
    steps: Vec<Step>,
    filter: Filter,
    /// `render.as: "lanes"`: the groups are bands across the flow (a transient memberships dimension), not containers.
    lanes: bool,
    strategy: Strategy,
    /// `render.busStyle` and `render.trunks` as given: when either is present the lens's buses are drawn (those of the graph that
    /// keep an edge among the members), with these layout options.
    bus: Option<Map<String, Value>>,
    /// `render.edgeLabels` (provisional, #714): the labels of the edges as the layered `edgeLabels` option, checked.
    labels: Option<Value>,
    /// `render.as: "bus"` (#829): each group of the one relation step is a bus line, its members the taps on it.
    group_buses: Option<GroupBuses>,
    /// `render.as: "scene"` (#726, provisional) with the strategy organic or pack: the groups are containers of a scene with routes,
    /// laid out as the layered rendering is, but with the strategy's own placement (`lay_out_with`).
    scene: bool,
}

/// How a lens draws its groups as bus lines (#829, provisional).
#[derive(Clone, Copy, PartialEq, Debug)]
struct GroupBuses {
    /// `render.members: "perGroup"`: a member of several groups is drawn once per group (a reference box on each further bus);
    /// by default it is drawn once, with one tap per bus.
    per_group: bool,
}

/// The kind of the bus a group of a bus lens is drawn as (`Bus::kind`); the groups' own kinds are in the answer's `groups` (`of`).
pub const GROUP_BUS_KIND: &str = "lensBus";

/// The id of the transient memberships dimension a lanes lens draws (ADR 0022); the lens view's graph has it, the source never.
pub const LANE_DIMENSION: &str = "lens";

fn strings(value: &Value, what: &str) -> Result<BTreeSet<String>, String> {
    value
        .as_array()
        .and_then(|a| a.iter().map(|s| s.as_str().map(String::from)).collect())
        .ok_or_else(|| format!("Lens {what} must be a list of text"))
}

/// Reads and checks a lens definition against the graph. Every refusal names what is wrong.
fn parse(def: &Value, graph: &Graph) -> Result<Definition, String> {
    let map = def
        .as_object()
        .ok_or("A lens must be an object {grouping?, filter?, render}")?;
    if let Some(key) = map.keys().find(|k| !LENS_KEYS.contains(&k.as_str())) {
        return Err(format!(
            "The lens has the key {key}; the lens operation reads {{grouping?, filter?, subgraph?, render}}"
        ));
    }
    if map.contains_key("groups") && map.contains_key("grouping") {
        return Err("The lens gives both groups and grouping; give it in one place".into());
    }
    if map.contains_key("groups") {
        return Err(
            "The lens key groups is not built for the layered rendering yet; give grouping".into(),
        );
    }
    let render = map.get("render").and_then(Value::as_object).ok_or(
        "The lens has no render: the lens operation draws a lens with render {strategy, as}",
    )?;
    if let Some(key) = render.keys().find(|k| {
        !["strategy", "as", "edgeLabels"].contains(&k.as_str())
            && !BUS_KEYS.contains(&k.as_str())
            && !BUS_LENS_KEYS.contains(&k.as_str())
    }) {
        return Err(format!(
            "The lens render has the key {key}; it is {{strategy, as, busStyle?, trunks?, members?, edgeLabels?}}"
        ));
    }
    let strategy = render
        .get("strategy")
        .and_then(Value::as_str)
        .ok_or("The lens render needs a strategy")?;
    let form = render.get("as").map_or(Ok("containers"), |a| {
        a.as_str().ok_or("The lens render.as must be text")
    })?;
    if !["containers", "lanes", "bus", "scene"].contains(&form) {
        return Err(format!(
            "The lens render.as {form} is not containers, lanes, bus or scene"
        ));
    }
    if form == "scene" && !["organic", "pack", "overview"].contains(&strategy) {
        return Err(format!(
            "The lens render has strategy {strategy} with as scene; a scene of the groups as containers is drawn by the organic and the pack strategy (the layered rendering draws containers or lanes)"
        ));
    }
    if form != "bus" && render.contains_key("members") {
        return Err(
            "The lens render has the key members; it belongs to render.as bus (a member of several groups: once or perGroup)".into(),
        );
    }
    if form == "bus" && !["layered", "organic"].contains(&strategy) {
        return Err(format!(
            "The lens render has strategy {strategy} with as bus; groups are drawn as bus lines by the layered and the organic rendering only"
        ));
    }
    if form == "lanes" && strategy != "layered" {
        return Err(format!(
            "The lens render has strategy {strategy} with as lanes; lanes are bands of the layered rendering only"
        ));
    }
    if !BUILT_STRATEGIES.contains(&strategy) {
        return Err(format!(
            "The lens render.strategy {strategy} is not built yet; built: {}",
            BUILT_STRATEGIES.join(", ")
        ));
    }
    let strategy = match strategy {
        "layered" => Strategy::Layered,
        "organic" => Strategy::Organic,
        _ => Strategy::Pack,
    };
    let mut labels = None;
    if let Some(value) = render.get("edgeLabels").filter(|v| !v.is_null()) {
        if strategy != Strategy::Layered {
            return Err(format!(
                "The lens render has the key edgeLabels with strategy {}; edge labels are placed on the routes of the layered rendering only",
                strategy.name()
            ));
        }
        let specs: BTreeMap<String, arqlet_model::LabelSpec> =
            serde_json::from_value(value.clone()).map_err(|e| {
                format!(
                    "The lens render.edgeLabels must map edge ids to {{text, width, height}}: {e}"
                )
            })?;
        if let Some((id, _)) = specs.iter().find(|(_, s)| {
            ![s.width, s.height]
                .iter()
                .all(|v| v.is_finite() && *v > 0. && *v <= 10000.)
        }) {
            return Err(format!(
                "The lens render.edgeLabels: the label of {id} must be a size above 0 and at most 10000"
            ));
        }
        labels = Some(value.clone());
    }
    let per_group = match render.get("members").map(Value::as_str) {
        None | Some(Some("once")) => false,
        Some(Some("perGroup")) => true,
        Some(_) => {
            return Err(
                "The lens render.members must be once or perGroup (a member of several groups: one box with a tap on each bus, or a box on each bus)"
                    .into(),
            )
        }
    };
    let mut bus = None;
    if let Some(key) = render.keys().find(|k| BUS_KEYS.contains(&k.as_str())) {
        if strategy != Strategy::Layered {
            return Err(format!(
                "The lens render has the key {key} with strategy {}; buses are drawn by the layered rendering only",
                strategy.name()
            ));
        }
        let mut options = Map::new();
        for (key, value) in render
            .iter()
            .filter(|(k, _)| BUS_KEYS.contains(&k.as_str()))
        {
            let ok = match key.as_str() {
                "busStyle" => {
                    serde_json::from_value::<arqlet_model::BusStyle>(value.clone()).is_ok()
                }
                _ => serde_json::from_value::<arqlet_model::Trunks>(value.clone()).is_ok(),
            };
            if !ok {
                return Err(format!(
                    "The lens render.{key} {value} is not {}",
                    if key == "busStyle" {
                        "bar, trunk or lines"
                    } else {
                        "off or sourcePort"
                    }
                ));
            }
            options.insert(key.clone(), value.clone());
        }
        bus = Some(options);
    }
    let mut steps = Vec::new();
    for (i, step) in map
        .get("grouping")
        .map_or(Ok(&Vec::new()), |g| {
            g.as_array()
                .ok_or("The lens grouping must be a list of steps")
        })?
        .iter()
        .enumerate()
    {
        let step = step
            .as_object()
            .filter(|s| s.contains_key("by"))
            .ok_or_else(|| format!("Grouping step {i} must be {{by: ...}}"))?;
        let by_query = step["by"] == "query";
        if step.len() != if by_query { 2 } else { 1 } {
            return Err(if by_query {
                format!("Grouping step {i} by query must be {{by: \"query\", query: ...}}")
            } else {
                format!("Grouping step {i} must be {{by: ...}}")
            });
        }
        match &step["by"] {
            Value::String(_) if by_query => {
                let query = step
                    .get("query")
                    .and_then(Value::as_str)
                    .filter(|q| !q.trim().is_empty())
                    .ok_or_else(|| {
                        format!(
                            "Grouping step {i} by query: query must be the text of a Cypher query"
                        )
                    })?;
                if !cfg!(feature = "query") {
                    return Err(format!(
                        "Grouping step {i} by query: {}",
                        crate::lens_query::NEEDS_FEATURE
                    ));
                }
                steps.push(Step::Query(query.into()));
            }
            Value::String(by) if by == "kind" => steps.push(Step::Kind),
            Value::String(by) if by == "containment" => {
                return Err(format!(
                    "Grouping step {i}: containment is not built yet; built: kind, relation, query"
                ))
            }
            Value::Object(by) => {
                if let Some(key) = by
                    .keys()
                    .find(|k| !["relation", "container"].contains(&k.as_str()))
                {
                    return Err(format!(
                        "Grouping step {i}: by has the key {key}; it is {{relation, container}}"
                    ));
                }
                let kind = by.get("relation").and_then(Value::as_str).ok_or_else(|| {
                    format!("Grouping step {i}: by.relation must be an edge kind")
                })?;
                let target = match by.get("container").and_then(Value::as_str) {
                    None | Some("target") => true,
                    Some("source") => false,
                    Some(other) => {
                        return Err(format!(
                            "Grouping step {i}: container {other} is not source or target"
                        ))
                    }
                };
                if !graph.edges.iter().any(|e| e.kind == kind) {
                    return Err(format!(
                        "Grouping step {i}: the graph has no edge of the relation kind {kind}"
                    ));
                }
                steps.push(Step::Relation(kind.into(), target));
            }
            other => {
                return Err(format!(
                "Grouping step {i}: by {other} is not kind, containment or {{relation, container}}"
            ))
            }
        }
    }
    let mut filter = Filter::default();
    if let Some(f) = map.get("filter") {
        let f = f.as_object().ok_or("The lens filter must be an object")?;
        for (key, value) in f {
            match key.as_str() {
                "nodeKinds" => filter.node_kinds = strings(value, "filter.nodeKinds")?,
                "nodes" => filter.nodes = strings(value, "filter.nodes")?,
                "edgeKinds" => filter.edge_kinds = strings(value, "filter.edgeKinds")?,
                "compact" => {
                    return Err(
                        "The lens filter has the key compact: a lens filter drops members and keeps no room, so compact is refused"
                            .into(),
                    )
                }
                other => {
                    return Err(format!(
                        "The lens filter has the key {other}; it is {{nodeKinds, nodes, edgeKinds}}"
                    ))
                }
            }
        }
    }
    let lanes = form == "lanes";
    if lanes {
        match steps.len() {
            0 => {
                return Err(
                    "The lens render.as lanes needs a grouping step: a lane is a group of the lens (one step, for example by kind)"
                        .into(),
                )
            }
            1 => {}
            n => {
                return Err(format!(
                    "The lens render.as lanes takes one grouping step and the lens has {n}: ADR 0022 draws lanes across the flow (a second dimension as phases along it); a nested grouping is drawn as containers, with render.as containers"
                ))
            }
        }
    }
    let group_buses = (form == "bus").then_some(GroupBuses { per_group });
    if group_buses.is_some() && !matches!(steps.as_slice(), [Step::Relation(..)]) {
        return Err(format!(
            "The lens render.as bus draws each group of one relation as a bus line, so it needs exactly one grouping step by relation; the lens has {} step(s){}",
            steps.len(),
            if steps
                .iter()
                .any(|s| matches!(s, Step::Kind | Step::Query(_)))
            {
                " (a grouping by kind or by query is not a relation)"
            } else {
                ""
            }
        ));
    }
    Ok(Definition {
        steps,
        filter,
        lanes,
        strategy,
        bus,
        labels,
        group_buses,
        scene: form == "scene",
    })
}

/// What a lens makes of a graph: the derived graph, the groups as the answer lists them, and a signature of both (a lens view
/// changes its version when the signature does).
pub(crate) struct Resolved {
    pub derived: Graph,
    pub groups: Vec<Value>,
    /// What the lens left out, by reason (`dropped_of`).
    pub dropped: Value,
    pub signature: u64,
    /// Drawn as lanes (`render.as: "lanes"`).
    pub lanes: bool,
    pub strategy: Strategy,
    /// The bus options of the layered rendering (`render.busStyle`, `render.trunks`), when the request has one.
    pub bus: Option<Map<String, Value>>,
    /// `render.edgeLabels` of the layered rendering (provisional, #714), when the request has one.
    pub labels: Option<Value>,
    /// Drawn as bus lines (`render.as: "bus"`).
    pub group_buses: bool,
    /// Drawn as a scene by the organic or pack strategy (`render.as: "scene"`).
    pub scene: bool,
    /// What the pack and organic renderings read: the members and their edges, and the places of each member as paths of the
    /// group steps (the overview's `groups`). The same places `with_group_references` makes the derived graph from.
    pub pack: Option<Pack>,
    /// The `threads` of the request (the pack's arrangement runs its containers in parallel, with the same result for any value).
    pub threads: usize,
    /// ADR 0055 L3 (provisional): the ids of the members after `subgraph` and before `filter`, sorted (the whole graph when the lens has no
    /// `subgraph`, as drawn).
    pub members: Option<Vec<String>>,
}

pub(crate) struct Pack {
    pub base: Graph,
    pub groups: Value,
}

/// The pure evaluation (ADR 0049 A4): the same graph and lens give the same result on every platform and for every thread count.
pub(crate) fn resolve(graph: &Graph, def: &Value) -> Result<Resolved, String> {
    resolve_with(graph, def, None)
}

/// `resolve` with the content a query step may read the properties of (#753).
pub(crate) fn resolve_with(
    graph: &Graph,
    def: &Value,
    content: Option<&crate::content::Content>,
) -> Result<Resolved, String> {
    // ADR 0055 L3 (provisional): `subgraph` restricts the graph to its members before anything else; the lens then reads that graph.
    let restricted;
    let mut subgraph_members = None;
    let graph = match def.get("subgraph").filter(|s| !s.is_null()) {
        Some(subgraph) => {
            restricted = crate::subgraph::restrict(graph, subgraph)?.0;
            let mut ids: Vec<String> = restricted.nodes.iter().map(|n| n.id.clone()).collect();
            ids.sort_unstable();
            subgraph_members = Some(ids);
            &restricted
        }
        None => graph,
    };
    // A lens without `subgraph` holds the whole graph as drawn: recorded now, so that a later write does not change what the view holds.
    let subgraph_members = subgraph_members.or_else(|| {
        let mut ids: Vec<String> = graph.nodes.iter().map(|n| n.id.clone()).collect();
        ids.sort_unstable();
        Some(ids)
    });
    let definition = parse(def, graph)?;
    let by_id: BTreeMap<&str, &Node> = graph.nodes.iter().map(|n| (n.id.as_str(), n)).collect();
    // Unresolved edges (no target, or an end the graph lacks) are left out before anything else.
    let resolved: Vec<&Edge> = graph
        .edges
        .iter()
        .filter(|e| {
            by_id.contains_key(e.source.as_str())
                && e.target.as_deref().is_some_and(|t| by_id.contains_key(t))
        })
        .collect();
    let kept = |n: &Node| {
        !definition.filter.node_kinds.contains(&n.kind) && !definition.filter.nodes.contains(&n.id)
    };
    // The graph a query step sees (#753): what the lens keeps, the nodes its filter keeps and the edges between them.
    let seen = definition
        .steps
        .iter()
        .any(|s| matches!(s, Step::Query(_)))
        .then(|| {
            let mut seen = graph.shell();
            // A parent the lens does not keep reads as no parent (the query sees the lens, not what the filter dropped).
            seen.nodes = graph
                .nodes
                .iter()
                .filter(|n| kept(n))
                .map(|n| Node {
                    parent_id: n
                        .parent_id
                        .clone()
                        .filter(|p| by_id.get(p.as_str()).is_some_and(|q| kept(q))),
                    ..n.clone()
                })
                .collect();
            seen.edges = resolved
                .iter()
                .filter(|e| {
                    !definition.filter.edge_kinds.contains(&e.kind)
                        && by_id.get(e.source.as_str()).is_some_and(|n| kept(n))
                        && e.target
                            .as_deref()
                            .and_then(|t| by_id.get(t))
                            .is_some_and(|n| kept(n))
                })
                .map(|e| (*e).clone())
                .collect();
            seen
        });
    // The places a query step gives each member: (group id, label, the node it stands for), in the order of the rows, once each.
    let mut queried: BTreeMap<usize, BTreeMap<String, Vec<(String, String, Option<String>)>>> =
        BTreeMap::new();
    // The group nodes of the relation and query steps, and each node's values per step (relations: sorted by id, once each).
    let mut values: Vec<BTreeMap<&str, BTreeSet<&str>>> = Vec::new();
    let mut group_nodes: BTreeSet<&str> = BTreeSet::new();
    for (s, step) in definition.steps.iter().enumerate() {
        let mut per_node: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        if let (Step::Query(query), Some(seen)) = (step, &seen) {
            let rows = crate::lens_query::rows(seen, content, query)
                .map_err(|e| format!("Grouping step {s} by query: {e}"))?;
            for (member, group) in rows {
                let Some((&near, _)) = by_id.get_key_value(member.as_str()) else {
                    continue;
                };
                let place = match group {
                    crate::lens_query::Group::Text(text) => {
                        let id = format!("query:{text}");
                        if by_id.contains_key(id.as_str()) {
                            return Err(format!(
                                "Grouping step {s} by query: the text group {id} has the id of the node {id}: a group id and a node id must differ"
                            ));
                        }
                        per_node.entry(near).or_default();
                        (id, text, None)
                    }
                    crate::lens_query::Group::Node(id) => {
                        // A node is not its own group (as for a relation).
                        let Some((&far, node)) = by_id.get_key_value(id.as_str()) else {
                            continue;
                        };
                        if far == near {
                            continue;
                        }
                        per_node.entry(near).or_default().insert(far);
                        group_nodes.insert(far);
                        (id, node.label.clone(), Some(far.to_string()))
                    }
                };
                let list = queried.entry(s).or_default().entry(member).or_default();
                if !list.contains(&place) {
                    list.push(place);
                }
            }
        }
        if let Step::Relation(kind, target) = step {
            for e in resolved.iter().filter(|e| &e.kind == kind) {
                // A node is not its own group: a relation of a node to itself groups nothing (the edge stays an edge).
                if e.target.as_deref() == Some(e.source.as_str()) {
                    continue;
                }
                let (near, far) = match (target, e.target.as_deref()) {
                    (true, Some(t)) => (e.source.as_str(), t),
                    (false, Some(t)) => (t, e.source.as_str()),
                    _ => continue,
                };
                if by_id.get(near).is_some_and(|n| kept(n)) {
                    per_node.entry(near).or_default().insert(far);
                    group_nodes.insert(far);
                }
            }
        }
        values.push(per_node);
    }
    let members: Vec<&Node> = graph
        .nodes
        .iter()
        .filter(|n| kept(n) && !group_nodes.contains(n.id.as_str()))
        .collect();
    let member_ids: BTreeSet<&str> = members.iter().map(|n| n.id.as_str()).collect();
    let mut dropped = dropped_of(
        graph,
        &definition,
        &resolved,
        &kept,
        &values,
        &group_nodes,
        &member_ids,
    );

    // The places of every member: the product of its values per step, the first step varying slowest.
    let mut steps_of: BTreeMap<String, Vec<GroupStep>> = BTreeMap::new();
    let mut others: BTreeMap<String, Vec<Vec<GroupStep>>> = BTreeMap::new();
    let mut tree: BTreeMap<String, Value> = BTreeMap::new();
    let mut boxes = 0u64;
    for member in &members {
        let per_step: Vec<Vec<(String, String, Option<&str>)>> = definition
            .steps
            .iter()
            .enumerate()
            .map(|(s, step)| match step {
                Step::Kind => vec![(format!("kind:{}", member.kind), member.kind.clone(), None)],
                Step::Query(_) => match queried.get(&s).and_then(|m| m.get(&member.id)) {
                    Some(places) => places
                        .iter()
                        .map(|(id, label, of)| (id.clone(), label.clone(), of.as_deref()))
                        .collect(),
                    None => vec![(format!("none:{s}"), "No group".to_string(), None)],
                },
                Step::Relation(..) => match values[s].get(member.id.as_str()) {
                    Some(far) => far
                        .iter()
                        .map(|f| (f.to_string(), by_id[f].label.clone(), Some(*f)))
                        .collect(),
                    None => vec![(format!("none:{s}"), "No group".to_string(), None)],
                },
            })
            .collect();
        if per_step.is_empty() {
            continue;
        }
        // References multiply: a place for each combination of the member's values (checked before they are made).
        boxes = boxes.saturating_add(
            per_step
                .iter()
                .fold(1u64, |n, step| n.saturating_mul(step.len() as u64)),
        );
        if boxes > MAX_BOXES as u64 {
            return Err(format!(
                "The lens would draw more than {MAX_BOXES} boxes: a node in several groups has a reference in each, and the references of the members so far are more than {MAX_BOXES}. The most a lens view draws is {MAX_BOXES}; narrow it with a filter, or group by fewer relations"
            ));
        }
        let mut paths: Vec<Vec<GroupStep>> = Vec::new();
        let mut index = vec![0usize; per_step.len()];
        'combinations: loop {
            let mut path: Vec<GroupStep> = Vec::new();
            let mut parent: Option<String> = None;
            for (s, &i) in index.iter().enumerate() {
                let (id, label, of) = &per_step[s][i];
                let full = match &parent {
                    None => id.clone(),
                    Some(p) => format!("{p}/{id}"),
                };
                tree.entry(full.clone()).or_insert_with(
                    || json!({"id": full, "label": label, "parent": parent, "of": of}),
                );
                path.push((Some(full.clone()), label.clone()));
                parent = Some(full);
            }
            paths.push(path);
            // The next combination: the last step varies fastest.
            let mut at = index.len();
            loop {
                if at == 0 {
                    break 'combinations;
                }
                at -= 1;
                index[at] += 1;
                if index[at] < per_step[at].len() {
                    break;
                }
                index[at] = 0;
            }
        }
        let mut paths = paths.into_iter();
        let first = paths.next().unwrap_or_default();
        steps_of.insert(member.id.clone(), first);
        let rest: Vec<Vec<GroupStep>> = paths.collect();
        if !rest.is_empty() {
            others.insert(member.id.clone(), rest);
        }
    }

    // A group's id must not be a member's id, nor one the engine keeps for its own groups.
    for (id, group) in &tree {
        if let Some(node) = by_id
            .get(id.as_str())
            .filter(|n| member_ids.contains(n.id.as_str()))
        {
            return Err(format!(
                "The lens's group {id} ({}) has the same id as the node {id} (kind {}, label {}) and collides with it: a group id and a node id must differ",
                group["label"], node.kind, node.label
            ));
        }
        if let Some(prefix) = ["group:", "community:", "rest:", "ref:"]
            .iter()
            .find(|p| id.starts_with(**p))
        {
            return Err(format!(
                "The lens's group {id} starts with {prefix}, which the engine keeps for its own ids: the node {id} cannot be a group of the lens"
            ));
        }
    }
    // The derived graph: the members and the edges between them, then the groups and references.
    let mut base = graph.shell();
    // The lens's groups are the only containment of its drawing: a member's own container is not kept (`by: "containment"`, which
    // would keep it as a step, is not built yet), so groups of one id are one box wherever their members came from.
    base.nodes = members
        .iter()
        .map(|n| Node {
            parent_id: None,
            ..(*n).clone()
        })
        .collect();
    base.edges = resolved
        .iter()
        .filter(|e| {
            !definition.filter.edge_kinds.contains(&e.kind)
                && member_ids.contains(e.source.as_str())
                && e.target.as_deref().is_some_and(|t| member_ids.contains(t))
        })
        .map(|e| (*e).clone())
        .collect();
    // With bus options the graph's buses are drawn as far as the lens keeps them: a bus keeps the edges that are drawn, a bus given
    // by taps keeps all its taps or none, and a bus left with nothing is not drawn (counted in `dropped`).
    if definition.bus.is_some() {
        let drawn: BTreeSet<&str> = base.edges.iter().map(|e| e.id.as_str()).collect();
        let before = base.buses.len();
        let mut buses = std::mem::take(&mut base.buses);
        for bus in &mut buses {
            bus.edges.retain(|e| drawn.contains(e.as_str()));
            // The taps of a bus given by taps stay where they attach a member and their kind is not filtered.
            bus.taps.retain(|t| {
                member_ids.contains(t.node.as_str())
                    && !definition.filter.edge_kinds.contains(&t.kind)
            });
        }
        buses.retain(|b| !b.edges.is_empty() || !b.taps.is_empty());
        if buses.len() < before {
            dropped["buses"] = json!(before - buses.len());
        }
        base.buses = buses;
    }
    let pack = (definition.strategy != Strategy::Layered
        && definition.group_buses.is_none()
        && !definition.scene)
        .then(|| {
            let step = |(id, label): &GroupStep| json!({"id": id, "label": label});
            let path = |p: &Vec<GroupStep>| Value::Array(p.iter().map(step).collect());
            let groups: Map<String, Value> = steps_of
                .iter()
                .map(|(member, first)| {
                    let mut paths = vec![path(first)];
                    paths.extend(others.get(member).into_iter().flatten().map(path));
                    (member.clone(), Value::Array(paths))
                })
                .collect();
            // The overview draws the members and their edges: a bus of the graph is not a member (a bus given by taps would become a
            // node of the overview), so the pack holds none.
            let mut pack_base = base.clone();
            pack_base.buses.clear();
            Pack {
                base: pack_base,
                groups: Value::Object(groups),
            }
        });
    let mut tree = tree;
    let derived = if let Some(how) = definition.group_buses {
        let Some(Step::Relation(kind, target)) = definition.steps.first() else {
            return Err("The lens render.as bus needs a grouping step by relation".into());
        };
        tree.remove("none:0");
        group_bus_graph(
            base,
            how,
            (kind, *target),
            &resolved,
            &member_ids,
            (&steps_of, &others),
            &tree,
        )?
    } else if definition.lanes {
        lane_graph(base, &steps_of, &others, &tree)?
    } else {
        with_group_references(&base, &steps_of, &others, false, false)
            .map_err(|e| format!("The lens cannot be drawn: {e}"))?
            .0
    };
    let groups: Vec<Value> = tree.into_values().collect();
    // Organic bus lines (#829): the overview draws the derived graph (members, references, the buses as bus lines) with no groups,
    // and sets the members of each bus in a row (`busRows`).
    let pack = if definition.group_buses.is_some() && definition.strategy != Strategy::Layered {
        Some(Pack {
            base: derived.clone(),
            groups: json!({}),
        })
    } else {
        pack
    };
    // The signature covers everything that is drawn (ids, kinds, labels, shapes, parents, edges with their weights), so a renamed
    // node is a changed lens.
    let text = format!(
        "{}{:?}{:?}{dropped}{}{:?}",
        serde_json::to_string(&groups).unwrap_or_default(),
        derived.nodes,
        derived.edges,
        definition.lanes,
        derived.memberships
    );
    // What differs from a layered lens without buses is part of the signature; a layered lens without it signs as before.
    let text = match &definition.labels {
        Some(labels) => format!("{text}{labels}"),
        None => text,
    };
    let text = if definition.scene {
        format!("{text}scene")
    } else {
        text
    };
    let text = match (definition.strategy, &definition.bus) {
        (Strategy::Layered, None) if definition.group_buses.is_none() => text,
        // The buses drawn (kept edges and taps) are part of what is drawn: a change of a bus alone is a changed lens.
        (strategy, bus) => {
            let buses = (bus.is_some() || definition.group_buses.is_some())
                .then(|| format!("{:?}", derived.buses));
            format!(
                "{text}{strategy:?}{bus:?}{buses:?}{:?}",
                definition.group_buses
            )
        }
    };
    Ok(Resolved {
        derived,
        groups,
        dropped,
        signature: arqlet_model::ids::hash_id(&text),
        lanes: definition.lanes,
        strategy: definition.strategy,
        bus: definition.bus,
        labels: definition.labels,
        group_buses: definition.group_buses.is_some(),
        scene: definition.scene,
        pack,
        threads: 1,
        members: subgraph_members,
    })
}

/// The derived graph of a lanes lens (ADR 0049 A4): the members flat, a reference box (kind `reference`, no edge) for every further
/// place, and one transient memberships dimension with a group, a lane, for every group of the lens; the lane's members are its
/// primary members and its references. The lane order is the order of the group ids.
fn lane_graph(
    mut graph: Graph,
    steps_of: &BTreeMap<String, Vec<GroupStep>>,
    others: &BTreeMap<String, Vec<Vec<GroupStep>>>,
    tree: &BTreeMap<String, Value>,
) -> Result<Graph, String> {
    if let Some(n) = graph
        .nodes
        .iter()
        .find(|n| !others.is_empty() && n.id.starts_with(REFERENCE_PREFIX))
    {
        return Err(format!(
            "The lens cannot be drawn: a node has an id that starts with {REFERENCE_PREFIX}, which references use: {}",
            n.id
        ));
    }
    let last = |path: &[GroupStep]| {
        path.last()
            .and_then(|(id, _)| id.clone())
            .unwrap_or_default()
    };
    let mut lanes: BTreeMap<String, Vec<String>> =
        tree.keys().map(|g| (g.clone(), Vec::new())).collect();
    for n in &graph.nodes {
        if let Some(path) = steps_of.get(&n.id) {
            lanes.entry(last(path)).or_default().push(n.id.clone());
        }
    }
    let labels: BTreeMap<String, String> = graph
        .nodes
        .iter()
        .map(|n| (n.id.clone(), n.label.clone()))
        .collect();
    for (member, paths) in others {
        for path in paths {
            let group = last(path);
            let id = reference_id(&group, member);
            graph.nodes.push(Node {
                apex: Default::default(),
                points: None,
                id: id.clone(),
                kind: REFERENCE_KIND.into(),
                label: labels.get(member).cloned().unwrap_or_default(),
                parent_id: None,
                shape: Default::default(),
            });
            lanes.entry(group).or_default().push(id);
        }
    }
    graph.memberships = Memberships {
        dimensions: vec![MembershipDimension {
            id: LANE_DIMENSION.into(),
            label: "Lens".into(),
            groups: lanes
                .into_iter()
                .map(|(id, members)| MembershipGroup {
                    label: tree[&id]["label"].as_str().unwrap_or_default().to_string(),
                    id,
                    parent: None,
                    members,
                })
                .collect(),
        }],
    };
    Ok(graph)
}

/// The derived graph of a lens drawn as bus lines (#829): the members flat, and for each group of the relation one bus (id the
/// group's, label its label, kind `GROUP_BUS_KIND`) with a tap for each member, which is the member's own edge of the relation, so
/// its id and its direction are the graph's (`toBus` when the member is the source and the group the target). A member of several
/// groups has one tap on each bus; with `perGroup` it is a reference box (`ref:<group>:<member>`) on each bus but its first. A member
/// without a group is drawn alone, on no bus. The edges among the members are the base's.
fn group_bus_graph(
    mut graph: Graph,
    how: GroupBuses,
    (kind, target): (&str, bool),
    edges: &[&Edge],
    member_ids: &BTreeSet<&str>,
    (steps_of, others): (
        &BTreeMap<String, Vec<GroupStep>>,
        &BTreeMap<String, Vec<Vec<GroupStep>>>,
    ),
    tree: &BTreeMap<String, Value>,
) -> Result<Graph, String> {
    if how.per_group {
        if let Some(n) = graph
            .nodes
            .iter()
            .find(|n| !others.is_empty() && n.id.starts_with(REFERENCE_PREFIX))
        {
            return Err(format!(
                "The lens cannot be drawn: a node has an id that starts with {REFERENCE_PREFIX}, which references use: {}",
                n.id
            ));
        }
    }
    // The member's first edge of the relation to each group (the graph's order): the tap's edge.
    let mut tap_edge: BTreeMap<(&str, &str), &Edge> = BTreeMap::new();
    for e in edges.iter().filter(|e| e.kind == kind) {
        let Some(t) = e.target.as_deref().filter(|t| *t != e.source) else {
            continue;
        };
        let (near, far) = if target {
            (e.source.as_str(), t)
        } else {
            (t, e.source.as_str())
        };
        if member_ids.contains(near) {
            tap_edge.entry((near, far)).or_insert(e);
        }
    }
    let labels: BTreeMap<String, String> = graph
        .nodes
        .iter()
        .map(|n| (n.id.clone(), n.label.clone()))
        .collect();
    let mut taps: BTreeMap<&str, Vec<arqlet_model::BusTap>> = BTreeMap::new();
    let mut references: Vec<Node> = Vec::new();
    for (member, first) in steps_of {
        let places = std::iter::once(first).chain(others.get(member).into_iter().flatten());
        for (i, path) in places.enumerate() {
            let Some(group) = path.last().and_then(|(id, _)| id.as_deref()) else {
                continue;
            };
            let Some(edge) = tap_edge.get(&(member.as_str(), group)) else {
                continue; // the group "No group"
            };
            let node = if i > 0 && how.per_group {
                let id = reference_id(group, member);
                references.push(Node {
                    apex: Default::default(),
                    points: None,
                    id: id.clone(),
                    kind: REFERENCE_KIND.into(),
                    label: labels.get(member).cloned().unwrap_or_default(),
                    parent_id: None,
                    shape: Default::default(),
                });
                id
            } else {
                member.clone()
            };
            taps.entry(group).or_default().push(arqlet_model::BusTap {
                edge: edge.id.clone(),
                node,
                to_bus: target,
                kind: edge.kind.clone(),
                edges: Vec::new(),
            });
        }
    }
    graph.nodes.extend(references);
    for (id, mut list) in taps {
        if graph.buses.iter().any(|b| b.id == id) {
            return Err(format!(
                "The lens's group {id} has the id of a bus of the graph: a group drawn as a bus line and a bus must differ"
            ));
        }
        list.stable_sort_by(|a, b| a.edge.cmp(&b.edge));
        graph.buses.push(arqlet_model::Bus {
            id: id.to_string(),
            edges: Vec::new(),
            label: tree
                .get(id)
                .and_then(|g| g["label"].as_str())
                .map(String::from),
            taps: list,
            kind: Some(GROUP_BUS_KIND.into()),
            parent_id: None,
        });
    }
    Ok(graph)
}

/// The most boxes (members, groups and references) a lens view draws; a lens that would draw more is refused.
pub const MAX_BOXES: usize = 200_000;

/// What the lens leaves out, counted by reason (the answer's `dropped`), never silent. `nodes`: those the filter drops, and group
/// nodes whose own places in other steps are not drawn. `edges`: those unresolved, those of a grouping relation (they are the
/// containment), those of a filtered kind, and those with an end that is not a member (a group node or a filtered node).
fn dropped_of(
    graph: &Graph,
    definition: &Definition,
    resolved: &[&Edge],
    kept: &dyn Fn(&Node) -> bool,
    values: &[BTreeMap<&str, BTreeSet<&str>>],
    group_nodes: &BTreeSet<&str>,
    member_ids: &BTreeSet<&str>,
) -> Value {
    let mut nodes: BTreeMap<&str, u64> = BTreeMap::new();
    for n in &graph.nodes {
        if !kept(n) && !group_nodes.contains(n.id.as_str()) {
            *nodes.entry("filtered").or_default() += 1;
        }
    }
    for g in group_nodes {
        if values.iter().any(|v| v.contains_key(g)) {
            *nodes
                .entry("group node: its own places in other steps are not drawn")
                .or_default() += 1;
        }
    }
    let relations: BTreeSet<&str> = definition
        .steps
        .iter()
        .filter_map(|s| match s {
            Step::Relation(kind, _) => Some(kind.as_str()),
            Step::Kind | Step::Query(_) => None,
        })
        .collect();
    let mut edges: BTreeMap<&str, u64> = BTreeMap::new();
    let unresolved = graph.edges.len() - resolved.len();
    if unresolved > 0 {
        edges.insert("unresolved", unresolved as u64);
    }
    for e in resolved {
        let target = e.target.as_deref().unwrap_or_default();
        let reason = if relations.contains(e.kind.as_str())
            && (group_nodes.contains(e.source.as_str()) || group_nodes.contains(target))
        {
            "grouping relation"
        } else if definition.filter.edge_kinds.contains(&e.kind) {
            "edge kind filtered"
        } else if !member_ids.contains(e.source.as_str()) || !member_ids.contains(target) {
            "an end is not a member"
        } else {
            continue;
        };
        *edges.entry(reason).or_default() += 1;
    }
    json!({"nodes": nodes, "edges": edges})
}

/// A lens view: the layered snapshot of the derived graph, with what the answer lists besides the scene.
#[derive(Clone)]
pub struct LensView {
    /// ADR 0055 L5 (provisional): what the lens of a scope session covers, said on every answer of the view; `None` otherwise.
    pub(crate) coverage: Option<Value>,
    /// The layered drawing. A pack or organic view draws none: its `snapshot` is the import of an empty graph (it only counts
    /// the layout version) and the drawing is `overview`.
    pub(crate) snapshot: Snapshot,
    /// The overview of a pack or organic view (`Overview` as JSON), in place of a snapshot.
    pub(crate) overview: Option<Value>,
    /// How the view is drawn (the strategy as the request named it, canonically).
    pub(crate) strategy: Strategy,
    /// Drawn as bus lines (`render.as: "bus"`, #829).
    pub(crate) group_buses: bool,
    /// Drawn as a scene by the organic or pack strategy (`render.as: "scene"`, #726): `snapshot` is that drawing, which has no
    /// layered toggle.
    pub(crate) scene: bool,
    pub(crate) groups: Vec<Value>,
    pub(crate) dropped: Value,
    pub(crate) signature: u64,
    pub(crate) lens_version: u64,
    /// The source revision this view was derived at (a session's).
    pub(crate) source_revision: u64,
    /// ADR 0055 L3 (provisional): the ids of its members after `subgraph`, sorted; `None`: the session's whole resident graph.
    pub(crate) members: Option<std::sync::Arc<Vec<String>>>,
}

fn import_options(lanes: bool, bus: Option<&Map<String, Value>>, labels: Option<&Value>) -> Value {
    let mut options = json!({"liftEdges": true, "liftEdgesFrom": 0, "levelOfDetail": {}});
    if let Some(labels) = labels {
        options["edgeLabels"] = labels.clone();
    }
    for (key, value) in bus.into_iter().flatten() {
        options[key] = value.clone();
    }
    if lanes {
        // The lanes are the first criterion, across the flow; the parent hierarchy (flat here) comes second.
        options["groupingPriority"] =
            json!([{"by": LANE_DIMENSION, "as": "lanes"}, {"by": "parent"}]);
    }
    options
}

/// Whether a lens snapshot draws its groups as bus lines (#829).
fn is_group_buses(snapshot: &Snapshot) -> bool {
    snapshot
        .whole_graph()
        .buses
        .iter()
        .any(|b| b.kind.as_deref() == Some(GROUP_BUS_KIND))
}

/// Whether a lens snapshot draws its groups as lanes.
fn is_lanes(snapshot: &Snapshot) -> bool {
    snapshot
        .options
        .grouping_priority
        .first()
        .is_some_and(|c| c.by == LANE_DIMENSION)
}

/// Lays the derived graph out: a layered snapshot with every group open.
fn lay_out(resolved: &Resolved) -> Result<Snapshot, String> {
    lay_out_with(resolved, None)
}

/// `lay_out` with pins (box id to its place relative to its parent) held by the arrangement.
fn lay_out_with(resolved: &Resolved, pins: Option<Map<String, Value>>) -> Result<Snapshot, String> {
    let limit = resolved.derived.nodes.len() as u64;
    let mut options = import_options(
        resolved.lanes,
        resolved.bus.as_ref(),
        resolved.labels.as_ref(),
    );
    if let Some(pins) = pins.filter(|p| !p.is_empty()) {
        options["pins"] = Value::Object(pins);
        options["pinsInSinglePass"] = json!(true);
    }
    let mut graph = resolved.derived.clone();
    if resolved.scene {
        scene_setup(&mut graph, &mut options, resolved.strategy);
    }
    match handle(Request::Import {
        graph: Box::new(graph),
        limit: limit.max(1),
        options: Some(options),
    }) {
        Response::Snapshot(s) => Ok(*s),
        Response::Error(e) => Err(e),
        _ => Err("The layout of the lens gave no snapshot".into()),
    }
}

/// What a scene of the organic or pack strategy sets on the derived graph and the import (#726, provisional).
/// Organic: every area is placed by the organic strategy, each fresh area by `organicMethod: constructive` (ADR 0056). `auto` would
/// leave routes between groups through other groups on 300 persons (117 line-node hits against 0); see
/// `benchmarks/results/lens-scene-726-20261219.md`. Pack: the layered areas pack their connected components in rank space
/// (`packComponents`, the engine's component packing), so the groups and the members of a group stand close, not in one long row.
fn scene_setup(graph: &mut Graph, options: &mut Value, strategy: Strategy) {
    // The explicit marker of a scene snapshot: later requests over the snapshot read it, not the forced options.
    options["lensScene"] = json!(strategy.name());
    match strategy {
        Strategy::Organic => {
            graph.default_strategy =
                arqlet_model::StrategyConstraint::Fixed(arqlet_model::LayoutStrategy::Organic);
            options["organicMethod"] = json!("constructive");
        }
        _ => options["packComponents"] = json!({}),
    }
}

/// The snapshot a pack or organic view keeps in place of a drawing: the import of an empty graph.
fn placeholder() -> Result<Snapshot, String> {
    let graph: Graph =
        serde_json::from_value(json!({"nodes": [], "edges": []})).map_err(|e| e.to_string())?;
    match handle(Request::Import {
        graph: Box::new(graph),
        limit: 1,
        options: Some(import_options(false, None, None)),
    }) {
        Response::Snapshot(s) => Ok(*s),
        Response::Error(e) => Err(e),
        _ => Err("The import of an empty graph gave no snapshot".into()),
    }
}

/// The overview of a pack or organic lens: the members with the places of the resolved lens as the overview's `groups` (the
/// ids of the groups are the lens's), no communities, the members as boxes. Organic sets the forces loosely.
fn pack_overview(resolved: &Resolved, pack: &Pack) -> Result<Value, String> {
    let mut options = json!({"groups": pack.groups, "communities": 0});
    if resolved.group_buses {
        options["busRows"] = json!(true);
    }
    if resolved.strategy == Strategy::Organic {
        options["charge"] = json!(ORGANIC_CHARGE);
        options["gravity"] = json!(ORGANIC_GRAVITY);
    }
    let request = json!({"op": "overview", "options": options, "leafShape": "box", "threads": resolved.threads});
    let mut answer = crate::overview::OverviewSession::default().run_with(
        &request,
        Some(pack.base.clone()),
        resolved.threads,
    );
    if answer["ok"] != json!(true) {
        return Err(format!(
            "The {} lens cannot be drawn: {}",
            resolved.strategy.name(),
            answer["error"]
                .as_str()
                .unwrap_or("the overview was refused")
        ));
    }
    Ok(answer["overview"].take())
}

/// The `threads` of a request (1 by default).
pub(crate) fn threads_of(v: &Value) -> usize {
    v["threads"]
        .as_u64()
        .unwrap_or(1)
        .clamp(1, crate::MAX_THREADS as u64) as usize
}

/// The lens view of a resolved lens.
pub(crate) fn view_of(
    resolved: Resolved,
    lens_version: u64,
    source_revision: u64,
) -> Result<LensView, String> {
    let strategy = resolved.strategy;
    let (snapshot, overview) = match &resolved.pack {
        Some(pack) => (placeholder()?, Some(pack_overview(&resolved, pack)?)),
        None => (lay_out(&resolved)?, None),
    };
    Ok(LensView {
        coverage: None,
        snapshot,
        overview,
        strategy,
        group_buses: resolved.group_buses,
        scene: resolved.scene,
        groups: resolved.groups,
        dropped: resolved.dropped,
        signature: resolved.signature,
        lens_version,
        source_revision,
        members: resolved.members.map(std::sync::Arc::new),
    })
}

/// How a toggle treats the earlier places.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Carry {
    /// No `start.carry`: the toggle is what the engine's own rule makes of it.
    Off,
    /// `carry: true`: the local toggle is tried; where it declines, the answer says so.
    On,
    /// `carry: "required"`: where the local toggle declines, the request is refused.
    Required,
}

pub(crate) fn carry_of(v: &Value) -> Result<(Carry, f64), String> {
    let start = match v.get("start") {
        None | Some(Value::Null) => return Ok((Carry::Off, 0.)),
        Some(Value::Object(s)) => s,
        Some(_) => return Err("start must be an object".into()),
    };
    let (carry, own) = match start.get("carry") {
        None | Some(Value::Null) | Some(Value::Bool(false)) => (Carry::Off, None),
        Some(Value::Bool(true)) => (Carry::On, None),
        Some(Value::String(s)) if s == "required" => (Carry::Required, None),
        Some(Value::Object(o)) => (
            Carry::On,
            Some(
                o.get("tolerance")
                    .and_then(Value::as_f64)
                    .ok_or("start.carry.tolerance must be a number")?,
            ),
        ),
        Some(_) => return Err("start.carry must be true, \"required\" or {tolerance}".into()),
    };
    Ok((carry, own.unwrap_or(0.).max(0.)))
}

/// What a toggle did to the places: ids that kept their position (within the tolerance), ids that moved, and those that appeared
/// or went.
pub(crate) struct Report {
    pub(crate) kept: Vec<String>,
    pub(crate) moved: Vec<Value>,
    pub(crate) added: Vec<String>,
    pub(crate) removed: Vec<String>,
    pub(crate) declined: Option<String>,
    /// Provisional (#749): how a switch kept the places (`"append"`, `"removal"`, `"pins"`), and why the append did not apply when pins did.
    pub(crate) by: Option<(&'static str, Option<String>)>,
    /// Provisional (ADR 0055 L2): the containers of a switch that are new or left (`containers_changed`); a toggle has none.
    pub(crate) containers: Option<Value>,
    /// Provisional (#749): the boxes both drawings have, in the same parent, whose rank and order among those are the same in both
    /// (`ranks_kept`); set by a switch.
    pub(crate) in_order: Option<usize>,
}

/// Provisional (#749 criterion 2): the boxes both drawings have (in the same parent) that keep their rank and their order. Per
/// area, the ranks of its plan are read with the boxes both drawings have only (others and the dummies are left out, ranks that
/// have none are not counted); a box counts when its rank number and its place in the rank are the same in both. Read from the
/// stored plans; an area without a plan in either drawing counts none of its boxes (a box that did not move keeps both, whatever
/// the plans say: `unmoved` lists them, and those with the same parent in both drawings are added).
pub(crate) fn ranks_kept(
    before: &Snapshot,
    after: &Snapshot,
    unmoved: &[String],
) -> BTreeSet<String> {
    let parents = |s: &Snapshot| -> BTreeMap<String, Option<String>> {
        s.whole_graph()
            .nodes
            .iter()
            .map(|n| (n.id.clone(), n.parent_id.clone()))
            .collect()
    };
    let (was, now) = (parents(before), parents(after));
    let shared = |id: &String, parent: &str| {
        was.get(id)
            .is_some_and(|p| p.as_deref().unwrap_or("<root>") == parent)
            && now
                .get(id)
                .is_some_and(|p| p.as_deref().unwrap_or("<root>") == parent)
    };
    let places = |s: &Snapshot, area: &str| -> BTreeMap<String, (usize, usize)> {
        let mut out = BTreeMap::new();
        let Some(plan) = s.layered_plans.get(area) else {
            return out;
        };
        let mut rank = 0;
        for r in &plan.ranks {
            let ids: Vec<&String> = r.iter().filter(|id| shared(id, area)).collect();
            if ids.is_empty() {
                continue;
            }
            for (at, id) in ids.into_iter().enumerate() {
                out.insert(id.clone(), (rank, at));
            }
            rank += 1;
        }
        out
    };
    let same_parent = unmoved
        .iter()
        .filter(|id| matches!((was.get(*id), now.get(*id)), (Some(a), Some(b)) if a == b))
        .cloned();
    same_parent
        .chain(
            before
                .layered_plans
                .keys()
                .filter(|a| after.layered_plans.contains_key(*a))
                .flat_map(|area| {
                    let (a, b) = (places(before, area), places(after, area));
                    a.into_iter()
                        .filter(|(id, p)| b.get(id) == Some(p))
                        .map(|(id, _)| id)
                        .collect::<Vec<_>>()
                }),
        )
        .collect()
}

/// ADR 0055 L2 (provisional): the containers (groups) the second drawing has and the first has not, and the other way round. A new
/// container is `placed: "new"` (the layout places it around its members; `carriedMembers` of its members had a place before); an
/// id that was a leaf and is a container now is new, one that was a container and is a leaf now has left.
pub(crate) fn containers_changed(before: &Snapshot, after: &Snapshot) -> Value {
    // The groups of a drawing, by its form: group boxes (`containers`), the lanes of the memberships dimension, or the bus lines.
    let groups = |s: &Snapshot| -> BTreeSet<String> {
        let g = s.whole_graph();
        if is_lanes(s) {
            g.memberships
                .dimension(LANE_DIMENSION)
                .map(|d| d.groups.iter().map(|x| x.id.clone()).collect())
                .unwrap_or_default()
        } else if is_group_buses(s) {
            g.buses
                .iter()
                .filter(|b| b.kind.as_deref() == Some(GROUP_BUS_KIND))
                .map(|b| b.id.clone())
                .collect()
        } else {
            g.nodes
                .iter()
                .filter(|n| n.kind == arqlet_layout::communities::GROUP_KIND)
                .map(|n| n.id.clone())
                .collect()
        }
    };
    let kind = if is_lanes(after) {
        "lanes"
    } else if is_group_buses(after) {
        "bus"
    } else {
        "containers"
    };
    let (was, now) = (groups(before), groups(after));
    let was_ids: BTreeSet<&str> = before
        .whole_graph()
        .nodes
        .iter()
        .map(|n| n.id.as_str())
        .collect();
    let graph = after.whole_graph();
    let parent: BTreeMap<&str, Option<&str>> = graph
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n.parent_id.as_deref()))
        .collect();
    let mut carried: BTreeMap<&str, usize> = BTreeMap::new();
    for n in graph.nodes.iter().filter(|n| {
        n.kind != arqlet_layout::communities::GROUP_KIND && was_ids.contains(n.id.as_str())
    }) {
        let mut up = n.parent_id.as_deref();
        let mut steps = 0usize;
        while let Some(p) = up {
            *carried.entry(p).or_insert(0) += 1;
            up = parent.get(p).copied().flatten();
            steps += 1;
            if steps > parent.len() {
                break;
            }
        }
    }
    if kind == "lanes" {
        // A lane's members are the leaves it holds (the dimension's group), not children of a box.
        if let Some(d) = graph.memberships.dimension(LANE_DIMENSION) {
            for lane in &d.groups {
                let n = lane
                    .members
                    .iter()
                    .filter(|m| was_ids.contains(m.as_str()))
                    .count();
                carried.insert(lane.id.as_str(), n);
            }
        }
    }
    let added: Vec<Value> = now
        .difference(&was)
        .map(|id| {
            let mut a = json!({"id": id, "placed": "new"});
            if kind != "bus" {
                a["carriedMembers"] = json!(carried.get(id.as_str()).copied().unwrap_or(0));
            }
            a
        })
        .collect();
    let removed: Vec<&String> = was.difference(&now).collect();
    json!({"kind": kind, "added": added, "removed": removed})
}

pub(crate) fn places(snapshot: &Snapshot) -> Result<BTreeMap<String, (f64, f64)>, String> {
    let scene = crate::filter::scene_of(snapshot)?;
    Ok(scene
        .nodes
        .iter()
        .map(|n| (n.node.id.clone(), (n.bounds.x, n.bounds.y)))
        .collect())
}

/// What one toggle request of a lens asks for (ADR 0049 A5; the shape of the general `toggle`, #727): one group (`toggle: "<id>"`),
/// or `containers: "all" | {depth: n} | [ids]` with `to: "collapsed" | "expanded"`. A request with several groups sets each to the
/// state asked for (one already in it is left), one by one, the deepest first to collapse and the outermost first to expand, and is
/// answered as one scene: the one after the same toggles, one at a time.
pub(crate) enum Collapse {
    One(String),
    Set(ContainerSet, bool),
}

/// The toggle the request asks for, if it asks for one (`toggle` or `containers`).
pub(crate) fn collapse_of(v: &Value) -> Result<Option<Collapse>, String> {
    let one = v.get("toggle").filter(|t| !t.is_null());
    let Some(_) = v.get("containers").filter(|c| !c.is_null()) else {
        return one
            .map(|t| {
                t.as_str()
                    .map(|id| Collapse::One(id.into()))
                    .ok_or_else(|| "toggle must be the id of a group".to_string())
            })
            .transpose();
    };
    if one.is_some() {
        return Err("A lens takes toggle or containers, not both".into());
    }
    // Parsing and its refusals are the general toggle's (`toggle_carry::set_of`, #727): one wording for a host to learn.
    let (set, collapse) = crate::toggle_carry::set_of(v)?.ok_or("containers is missing")?;
    Ok(Some(Collapse::Set(set, collapse)))
}

/// The groups to toggle, in the order they are toggled.
fn plan(snapshot: &Snapshot, how: &Collapse) -> Result<Vec<String>, String> {
    let graph = snapshot.whole_graph();
    let groups: BTreeMap<&str, Option<&str>> = graph
        .nodes
        .iter()
        .filter(|n| n.kind == "group")
        .map(|n| (n.id.as_str(), n.parent_id.as_deref()))
        .collect();
    let shut = |id: &str| snapshot.collapsed_ids.iter().any(|c| c == id);
    let level = |id: &str| {
        let (mut n, mut at) = (0usize, groups.get(id).copied().flatten());
        while let Some(parent) = at {
            n += 1;
            at = groups.get(parent).copied().flatten();
        }
        n
    };
    // Shown: no group above it is collapsed.
    let shown = |id: &str| {
        let mut at = groups.get(id).copied().flatten();
        while let Some(parent) = at {
            if shut(parent) {
                return false;
            }
            at = groups.get(parent).copied().flatten();
        }
        true
    };
    let (set, collapse) = match how {
        Collapse::One(id) => {
            if !groups.contains_key(id.as_str()) {
                return Err(format!("{id} is not a container"));
            }
            if !shown(id) {
                return Err(format!("Container {id} is not visible"));
            }
            return Ok(vec![id.clone()]);
        }
        Collapse::Set(set, collapse) => (set, *collapse),
    };
    let mut chosen: Vec<&str> = match set {
        ContainerSet::Ids(ids) => {
            for id in ids {
                if !groups.contains_key(id.as_str()) {
                    return Err(format!("{id} is not a container"));
                }
                if !shown(id) {
                    return Err(format!("Container {id} is not visible"));
                }
            }
            ids.iter().map(String::as_str).collect()
        }
        ContainerSet::All if !collapse => groups.keys().copied().collect(),
        ContainerSet::All => groups.keys().copied().filter(|g| shown(g)).collect(),
        ContainerSet::Above(d) if !collapse => {
            groups.keys().copied().filter(|g| level(g) < *d).collect()
        }
        ContainerSet::Above(d) => groups
            .keys()
            .copied()
            .filter(|g| level(g) < *d && shown(g))
            .collect(),
        ContainerSet::Depth(d) => groups
            .keys()
            .copied()
            .filter(|g| level(g) == *d && shown(g))
            .collect(),
    };
    let mut seen = BTreeSet::new();
    chosen.retain(|id| seen.insert(*id));
    // Only what is not in the state asked for; collapsing the deepest first, expanding the outermost first.
    chosen.retain(|id| shut(id) != collapse);
    chosen.stable_sort_by_key(|id| {
        let l = level(id);
        (if collapse { usize::MAX - l } else { l }, id.to_string())
    });
    Ok(chosen.into_iter().map(String::from).collect())
}

/// One toggle of the snapshot's group `id`: the new snapshot, and the reason the local toggle declined (when carry was asked).
fn step(from: &Snapshot, id: &str, carry: Carry) -> Result<(Snapshot, Option<String>), String> {
    let mut start = from.clone();
    let (local, widen, auto) = (
        start.options.local_toggle,
        start.options.local_toggle_widen,
        start.options.local_toggle_auto,
    );
    if carry != Carry::Off {
        start.options.local_toggle = true;
        start.options.local_toggle_widen = true;
    } else {
        start.options.local_toggle = false;
        start.options.local_toggle_auto = false;
    }
    let revision = start.revision;
    let layout = start.layout_version;
    let mut after = match handle(Request::Toggle {
        on: Edit {
            snapshot: Box::new(start),
            expected_revision: revision,
            expected_layout_version: layout,
        },
        node_id: id.into(),
    }) {
        Response::Snapshot(s) => *s,
        Response::Error(e) => return Err(e),
        _ => return Err("The toggle gave no snapshot".into()),
    };
    // The options of the view are those it had; only this request changed them.
    after.options.local_toggle = local;
    after.options.local_toggle_widen = widen;
    after.options.local_toggle_auto = auto;
    let declined = after
        .layout_diagnostics
        .iter()
        .find(|d| d.starts_with("Local toggle declined"))
        .cloned();
    if carry == Carry::Required {
        if let Some(reason) = &declined {
            return Err(format!(
                "carry was required and the toggle of {id} did not keep the places: {reason}"
            ));
        }
    }
    Ok((after, declined))
}

/// The report of a change of a lens view: what kept its place (within `tolerance`), what moved, what appeared and what went.
pub(crate) fn report_of(
    before: &Snapshot,
    after: &Snapshot,
    tolerance: f64,
    declined: Option<String>,
) -> Result<Report, String> {
    let (was, now) = (places(before)?, places(after)?);
    let mut report = Report {
        kept: Vec::new(),
        moved: Vec::new(),
        added: now
            .keys()
            .filter(|k| !was.contains_key(*k))
            .cloned()
            .collect(),
        removed: was
            .keys()
            .filter(|k| !now.contains_key(*k))
            .cloned()
            .collect(),
        declined,
        by: None,
        containers: None,
        in_order: None,
    };
    for (key, (x, y)) in &now {
        let Some((px, py)) = was.get(key) else {
            continue;
        };
        let (dx, dy) = (x - px, y - py);
        if dx.abs() <= tolerance && dy.abs() <= tolerance {
            report.kept.push(key.clone());
        } else {
            report
                .moved
                .push(json!({"id": key, "dx": round(dx), "dy": round(dy)}));
        }
    }
    // Provisional (#749): the cause of each move, from the two drawings' groups: another group, a group that moved, or a place that
    // the new layout chose (a rank or an order that changed).
    let parent_of = |s: &Snapshot| -> BTreeMap<String, Option<String>> {
        s.whole_graph()
            .nodes
            .iter()
            .map(|n| (n.id.clone(), n.parent_id.clone()))
            .collect()
    };
    let (was_parent, now_parent) = (parent_of(before), parent_of(after));
    let moved_ids: BTreeSet<String> = report
        .moved
        .iter()
        .filter_map(|m| m["id"].as_str().map(String::from))
        .collect();
    for m in report.moved.iter_mut() {
        let id = m["id"].as_str().unwrap_or_default().to_string();
        let (was, now) = (was_parent.get(&id), now_parent.get(&id));
        let cause = if was != now {
            "its group changed"
        } else if now
            .and_then(|p| p.as_ref())
            .is_some_and(|p| moved_ids.contains(p))
        {
            "its group moved"
        } else {
            "its rank or order in the new layout changed"
        };
        m["cause"] = json!(cause);
    }
    Ok(report)
}

/// The toggle of the lens view: one group, or several in one request (`how`). Refusals name both values of a stale version, and the
/// id of what is not a group. A lane is not collapsed: that needs collapsible lanes in the layered pipeline (#727).
pub(crate) fn toggle(
    view: &LensView,
    how: &Collapse,
    carry: Carry,
    tolerance: f64,
) -> Result<(Snapshot, Report), String> {
    if is_lanes(&view.snapshot) {
        // A lane named: the wording of the general toggle (`lane_refusal`), with the issue that would lift it.
        let named: Vec<&String> = match how {
            Collapse::One(id) => vec![id],
            Collapse::Set(ContainerSet::Ids(ids), _) => ids.iter().collect(),
            Collapse::Set(..) => Vec::new(),
        };
        let (graph, options) = (view.snapshot.whole_graph(), &view.snapshot.options);
        if let Some(why) = named
            .into_iter()
            .find_map(|id| crate::lane_refusal(graph, options, id))
        {
            return Err(format!("{why} (collapsible lanes: #727)"));
        }
        return Err(
            "A lane cannot be collapsed yet: collapsing a lane needs collapsible lanes in the layered pipeline (#727). This lens draws its groups as lanes; draw it as containers to collapse a group"
                .into(),
        );
    }
    let ids = plan(&view.snapshot, how)?;
    let mut current: Option<Snapshot> = None;
    let mut declined: Vec<String> = Vec::new();
    for id in &ids {
        let (next, why) = step(current.as_ref().unwrap_or(&view.snapshot), id, carry)?;
        if let Some(why) = why.filter(|w| !declined.contains(w)) {
            declined.push(why);
        }
        current = Some(next);
    }
    let mut after = current.unwrap_or_else(|| view.snapshot.clone());
    // One request is one layout step, however many groups it toggled.
    if ids.len() > 1 {
        after.layout_version = view.snapshot.layout_version + 1;
    }
    let declined = (carry != Carry::Off && !declined.is_empty()).then(|| declined.join("; "));
    let report = report_of(&view.snapshot, &after, tolerance, declined)?;
    Ok((after, report))
}

fn round(x: f64) -> f64 {
    (x * 1000.).round() / 1000.
}

/// The lens view's new drawing with the places of the old one held (ADR 0049 A5, switching a lens): the new derived graph is laid
/// out with a pin on every box both drawings have under the same parent, at its place relative to that parent, as a constraint of
/// the single-pass arrangement (`pinsInSinglePass`, ADR 0016). The pins are a means of this layout only: they are not kept in the
/// snapshot, which is an ordinary lens snapshot afterwards. Boxes that change their group, and the boxes of groups that are new,
/// are placed by the arrangement around the pinned ones.
fn carried(
    view: &LensView,
    resolved: &Resolved,
) -> Result<(Snapshot, (&'static str, Option<String>)), String> {
    let prev = &view.snapshot;
    if is_lanes(prev) != resolved.lanes {
        return Err(
            "the lens changes its form between containers and lanes: places do not carry across forms, so a new layout was made"
                .into(),
        );
    }
    // Provisional (#749): a switch that only adds whole new groups keeps every box where it is.
    // The new lens prepared for a drawing, not laid out: made once, for whichever path asks first (#1025).
    let mut shown = None;
    let why = match appended(prev, resolved, &mut shown) {
        Ok(snapshot) => return Ok((snapshot, ("append", None))),
        Err(why) => why,
    };
    // Provisional (#749): a switch that only removes members or edges continues the old drawing without them.
    let why = match removed(view, resolved, &mut shown) {
        Ok(snapshot) => return Ok((snapshot, ("removal", None))),
        Err(removal) => format!("{why}; removal: {removal}"),
    };
    // Provisional (#749): else, in a view above `PINS_FIRST_NODES`, the new lens is laid out from the order of the old drawing
    // (`stableOrder`). Below it the pins hold every place (measured: 12 of 12 in a view of 12 boxes), which is better than moving by
    // the room the layout needs; above it the pins keep a few (20 of 376 at 300 persons).
    // Provisional (#1025): a switch after which no box is in the group it was in (a regrouping) has no rank or order to keep and
    // nothing to pin: it is drawn as a fresh request draws it.
    let groups: BTreeMap<&str, Option<&str>> = prev
        .whole_graph()
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n.parent_id.as_deref()))
        .collect();
    if !resolved
        .derived
        .nodes
        .iter()
        .any(|n| groups.get(n.id.as_str()) == Some(&n.parent_id.as_deref()))
    {
        let why = format!("{why}; order: no box stays in its group");
        return Ok((lay_out(resolved)?, ("pins", Some(why))));
    }
    let why = if resolved.derived.nodes.len() > PINS_FIRST_NODES {
        match ordered(view, resolved, &mut shown) {
            Ok(snapshot) => return Ok((snapshot, ("order", Some(why)))),
            Err(order) => format!("{why}; order: {order}"),
        }
    } else {
        why
    };
    let at = places(prev)?;
    let old: BTreeMap<&str, &Node> = prev
        .whole_graph()
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n))
        .collect();
    let mut pins = Map::new();
    for n in &resolved.derived.nodes {
        // A group that was collapsed opens in the new drawing: its place and size were those of the closed box, no pin.
        if prev.collapsed_ids.iter().any(|c| c == &n.id) {
            continue;
        }
        let Some(was) = old
            .get(n.id.as_str())
            .filter(|w| w.parent_id == n.parent_id)
        else {
            continue;
        };
        let (Some(&(x, y)), Some(&(px, py))) = (
            at.get(&n.id),
            was.parent_id
                .as_ref()
                .map_or(Some(&(0., 0.)), |p| at.get(p)),
        ) else {
            continue;
        };
        pins.insert(n.id.clone(), json!({"x": x - px, "y": y - py}));
    }
    let mut snapshot = lay_out_with(resolved, Some(pins))?;
    snapshot.options.pins.clear();
    snapshot.options.pins_in_single_pass = false;
    Ok((snapshot, ("pins", Some(why))))
}

/// The new lens prepared for a drawing (`defer_import` with the import options of a containers lens), in `slot`: the append, the
/// removal and the order path read the same one.
fn shown_of<'a>(
    slot: &'a mut Option<Snapshot>,
    resolved: &Resolved,
) -> Result<&'a Snapshot, String> {
    if slot.is_none() {
        let options =
            crate::options_from_patch(&import_options(false, None, resolved.labels.as_ref()))?;
        let limit = resolved.derived.nodes.len().max(1);
        let (shown, _) = crate::defer_import(resolved.derived.clone(), limit, &options)?;
        *slot = Some(shown);
    }
    slot.as_ref()
        .ok_or_else(|| "the lens was not prepared".to_string())
}

/// Provisional (#749, ADR 0049 A5): the new drawing of a lens whose derived graph only grew by whole new top-level groups (or
/// leaves) and edges, as the old drawing with the new boxes placed beyond its last rank and the new routes built around what
/// stays (`arqlet_layout::append_in_place`, the in-place machinery of ADR 0040 step 4): no box of the old drawing moves. The new
/// groups are laid out as a drawing of their own first. `Err` says why not (a member removed or changed, a member that joins a
/// group the drawing has, lanes, buses, a gate of the completion); the caller then holds the places by pins.
fn appended(
    prev: &Snapshot,
    resolved: &Resolved,
    slot: &mut Option<Snapshot>,
) -> Result<Snapshot, String> {
    if resolved.lanes || resolved.bus.is_some() || !prev.whole_graph().buses.is_empty() {
        return Err("append is built for containers without buses".into());
    }
    if !prev.collapsed_ids.is_empty() {
        return Err("a group of the drawing is collapsed".into());
    }
    let (old, new) = (prev.whole_graph(), &resolved.derived);
    let new_nodes: BTreeMap<&str, &Node> = new.nodes.iter().map(|n| (n.id.as_str(), n)).collect();
    if old
        .nodes
        .iter()
        .any(|n| new_nodes.get(n.id.as_str()) != Some(&n))
    {
        return Err("a member or group of the drawing was removed or changed".into());
    }
    let new_edges: BTreeMap<&str, &Edge> = new.edges.iter().map(|e| (e.id.as_str(), e)).collect();
    if old
        .edges
        .iter()
        .any(|e| new_edges.get(e.id.as_str()) != Some(&e))
    {
        return Err("an edge of the drawing was removed or changed".into());
    }
    let had: BTreeSet<&str> = old.nodes.iter().map(|n| n.id.as_str()).collect();
    let fresh: BTreeSet<&str> = new
        .nodes
        .iter()
        .map(|n| n.id.as_str())
        .filter(|id| !had.contains(id))
        .collect();
    let mut sub_nodes: Vec<Node> = Vec::new();
    for n in new.nodes.iter().filter(|n| fresh.contains(n.id.as_str())) {
        if n.parent_id.as_deref().is_some_and(|p| !fresh.contains(p)) {
            return Err("a member joins a group the drawing has (the group would grow)".into());
        }
        sub_nodes.push(n.clone());
    }
    let sub_edges: Vec<Edge> = new
        .edges
        .iter()
        .filter(|e| {
            fresh.contains(e.source.as_str())
                && e.target.as_deref().is_some_and(|t| fresh.contains(t))
        })
        .cloned()
        .collect();
    let sub: Graph = serde_json::from_value(json!({"nodes": sub_nodes, "edges": sub_edges}))
        .map_err(|e| e.to_string())?;
    let shown = shown_of(slot, resolved)?;
    if prev.options.edge_labels != shown.options.edge_labels {
        return Err("the edge labels of the lens differ from those of the drawing".into());
    }
    // Before the new groups are laid out on their own, which a declined append would pay for nothing (#1025).
    arqlet_layout::append_work_check(&shown.graph, prev)?;
    let options =
        crate::options_from_patch(&import_options(false, None, resolved.labels.as_ref()))?;
    let (own, _) = crate::import_graph_counted(sub, new.nodes.len().max(1), &options)?;
    let mut snapshot = arqlet_layout::append_in_place(&shown.graph, prev, &shown.options, &own)?;
    beside_the_import(&mut snapshot, shown);
    Ok(snapshot)
}

/// What an import of the new lens would say beside a drawing that continues the old one.
fn beside_the_import(snapshot: &mut Snapshot, shown: &Snapshot) {
    snapshot.source_graph = shown.source_graph.clone();
    snapshot.collapsed_ids = shown.collapsed_ids.clone();
    snapshot.omitted_unresolved_edges = shown.omitted_unresolved_edges;
    snapshot.options = shown.options.clone();
    snapshot.revision = 0;
    snapshot.base_revision = None;
    snapshot.layout_version = 0;
}

/// Provisional (#749 criterion 2, ADR 0049 A5): the new drawing of a lens whose derived graph only lost members, groups and edges
/// (a filter that removes members or an edge kind): the old drawing without them, as the local patch continues it
/// (`arqlet_layout::patch_in_place`: the boxes that stay keep their places and sizes, so every box whose rank and order would
/// not change keeps its place, and so do those that would; the routes at what went are drawn again around the routes that stay).
/// `Err` says why not (a member added or changed, lanes, buses, a collapsed group, a gate of the completion); the caller then holds
/// the places by pins.
fn removed(
    view: &LensView,
    resolved: &Resolved,
    slot: &mut Option<Snapshot>,
) -> Result<Snapshot, String> {
    let prev = &view.snapshot;
    // The same rendering as the drawing continued: what a lens draws beside its members (the strategy, bus lines, the options of
    // the import) is not carried by the patch.
    if view.strategy != resolved.strategy || view.group_buses != resolved.group_buses {
        return Err("the rendering (strategy or bus lines) changes".into());
    }
    if resolved.lanes || resolved.bus.is_some() || !prev.whole_graph().buses.is_empty() {
        return Err("removal is built for containers without buses".into());
    }
    if !prev.collapsed_ids.is_empty() {
        return Err("a group of the drawing is collapsed".into());
    }
    let (old, new) = (prev.whole_graph(), &resolved.derived);
    let old_nodes: BTreeMap<&str, &Node> = old.nodes.iter().map(|n| (n.id.as_str(), n)).collect();
    if new
        .nodes
        .iter()
        .any(|n| old_nodes.get(n.id.as_str()) != Some(&n))
    {
        return Err("a member or group was added or changed".into());
    }
    let old_edges: BTreeMap<&str, &Edge> = old.edges.iter().map(|e| (e.id.as_str(), e)).collect();
    if new
        .edges
        .iter()
        .any(|e| old_edges.get(e.id.as_str()) != Some(&e))
    {
        return Err("an edge was added or changed".into());
    }
    if new.nodes.len() == old.nodes.len() && new.edges.len() == old.edges.len() {
        return Err("nothing was removed".into());
    }
    let shown = shown_of(slot, resolved)?;
    // The import options of the lens are those of the drawing (the weights of merged edges are the drawing's own outcome).
    let (mut was, mut now) = (prev.options.clone(), shown.options.clone());
    (was.aggregate_weights, now.aggregate_weights) = Default::default();
    if was != now {
        return Err(
            "the options of the lens differ from those of the drawing (labels, buses)".into(),
        );
    }
    let mut snapshot = arqlet_layout::patch_in_place(&shown.graph, prev, &shown.options)?;
    // Not worse than the drawing it continues, by item: a hit or overlap that is new is a reason to lay out again. The earlier
    // drawing is measured only when the new one has any.
    let now = arqlet_layout::quality_items(&snapshot);
    if !now.is_empty() {
        let was = arqlet_layout::quality_items(prev);
        if let Some(item) = now.iter().find(|i| !was.contains(*i)) {
            return Err(format!("the continued drawing has a new defect ({item})"));
        }
    }
    beside_the_import(&mut snapshot, shown);
    Ok(snapshot)
}

/// Provisional (#749): the size of a derived graph (nodes) up to which a switch that the append and the removal do not carry is
/// held by pins, as before: they keep every place in a small view. Calibrated by hand between the 12 boxes of the tests of
/// `lens_render` (pins keep all) and the 127 of 100 persons (pins keep 0 to 20 of them), not derived.
const PINS_FIRST_NODES: usize = 60;

/// Provisional (#749, ADR 0049 A5): the new drawing of a lens laid out whole, from the ranks and order of the old drawing
/// (`stableOrder`): every box of the old drawing that keeps its rank and order keeps them, and moves only by what the new drawing
/// needs in room (the channels widen). The routes are those of a complete layout, so there is no routing of new routes beside full
/// channels. `Err` says why not (another rendering, lanes, buses, a collapsed group, an option the drawing was not made with).
fn ordered(
    view: &LensView,
    resolved: &Resolved,
    slot: &mut Option<Snapshot>,
) -> Result<Snapshot, String> {
    let prev = &view.snapshot;
    if view.strategy != resolved.strategy || view.group_buses != resolved.group_buses {
        return Err("the rendering (strategy or bus lines) changes".into());
    }
    if resolved.lanes || resolved.bus.is_some() || !prev.whole_graph().buses.is_empty() {
        return Err("order is built for containers without buses".into());
    }
    if !prev.collapsed_ids.is_empty() {
        return Err("a group of the drawing is collapsed".into());
    }
    let shown = shown_of(slot, resolved)?;
    let (mut was, mut now) = (prev.options.clone(), shown.options.clone());
    (was.aggregate_weights, now.aggregate_weights) = Default::default();
    if was != now {
        return Err(
            "the options of the lens differ from those of the drawing (labels, buses)".into(),
        );
    }
    let dirty: BTreeSet<String> = shown.graph.nodes.iter().map(|n| n.id.clone()).collect();
    let mut with = shown.options.clone();
    with.stable_order = true;
    let mut snapshot =
        arqlet_layout::compute(&shown.graph, Some(&ranks_in_a_row(prev)), &dirty, &with)?;
    beside_the_import(&mut snapshot, shown);
    Ok(snapshot)
}

/// Provisional (#1025): the drawing as the order of `ordered` reads it: the ranks of every area's plan in one row, rank after
/// rank. A layout takes the order within a new rank from a box's share of its earlier rank, so where ranks merge (an edge kind
/// went) boxes of different ranks were interleaved, and boxes that nothing asked to move changed places. In one row every box
/// comes after all boxes of the ranks before its own; where no rank merges or splits, the order within a rank is the same.
fn ranks_in_a_row(prev: &Snapshot) -> Snapshot {
    let mut out = prev.clone();
    for plan in out.layered_plans.values_mut() {
        plan.ranks = vec![plan.ranks.concat()];
    }
    out
}

/// Switches a lens view to another resolved lens (ADR 0049 A5, criterion 7). Without `start.carry` it is a new layout. With it the
/// difference between the two drawings is patched into the view, so that the boxes both drawings have keep their places where
/// the engine's incremental layout can keep them; the report says which did (within `tolerance`) and which moved. Where the
/// patch is not possible (another form, containers and lanes) a new layout is made and the report says `declined` and why; with
/// `carry: "required"` the request is refused instead.
pub(crate) fn switch(
    prev: &LensView,
    resolved: Resolved,
    lens_version: u64,
    source_revision: u64,
    carry: Carry,
    tolerance: f64,
) -> Result<(LensView, Option<Report>), String> {
    if carry == Carry::Off {
        return Ok((view_of(resolved, lens_version, source_revision)?, None));
    }
    if prev.overview.is_some() || resolved.pack.is_some() || prev.scene || resolved.scene {
        return Err(format!(
            "start.carry is not built for the strategies pack and organic (a switch from {} to {}): places are kept across strategies by centres, #749; ask without it",
            prev.strategy.name(),
            resolved.strategy.name()
        ));
    }
    let (snapshot, declined, by) = match carried(prev, &resolved) {
        // Pins keep a place only where the layout leaves it (a few boxes): "required" asks for the boxes to stay.
        Ok((_, ("pins" | "order", why))) if carry == Carry::Required => {
            return Err(format!(
                "carry was required and the switch did not keep the places: {}",
                why.unwrap_or_default()
            ))
        }
        Ok((s, by)) => (s, None, Some(by)),
        Err(reason) if carry == Carry::Required => {
            return Err(format!(
                "carry was required and the switch did not keep the places: {reason}"
            ))
        }
        Err(reason) => (lay_out(&resolved)?, Some(reason), None),
    };
    let mut report = report_of(&prev.snapshot, &snapshot, tolerance, declined)?;
    report.by = by;
    report.containers = Some(containers_changed(&prev.snapshot, &snapshot));
    // A group that was collapsed is open now, a different box whatever its corner: it moved, it was not kept.
    for id in &prev.snapshot.collapsed_ids {
        if let Some(at) = report.kept.iter().position(|k| k == id) {
            report.kept.remove(at);
            report
                .moved
                .push(json!({"id": id, "dx": 0.0, "dy": 0.0, "opened": true, "cause": "a collapsed group is open now"}));
        }
    }
    // After the fix-up: a box that went to `moved` is not counted.
    report.in_order = Some(ranks_kept(&prev.snapshot, &snapshot, &report.kept).len());
    Ok((
        LensView {
            coverage: None,
            snapshot,
            overview: None,
            strategy: resolved.strategy,
            group_buses: resolved.group_buses,
            scene: false,
            groups: resolved.groups,
            dropped: resolved.dropped,
            signature: resolved.signature,
            lens_version,
            source_revision,
            members: resolved.members.map(std::sync::Arc::new),
        },
        Some(report),
    ))
}

/// The references of a lens snapshot, as the answer lists them (by id).
fn references_of(snapshot: &Snapshot) -> Vec<Value> {
    let mut out: Vec<(String, Value)> = snapshot
        .whole_graph()
        .nodes
        .iter()
        .filter(|n| n.kind == REFERENCE_KIND)
        .filter_map(|n| {
            let (_, of) = parse_reference(&n.id)?;
            // A reference in a container is its child; a reference in a lane is a member of the lane's group.
            let group = n.parent_id.clone().or_else(|| {
                snapshot
                    .whole_graph()
                    .memberships
                    .dimension(LANE_DIMENSION)?
                    .groups
                    .iter()
                    .find(|g| g.members.contains(&n.id))
                    .map(|g| g.id.clone())
            });
            Some((n.id.clone(), json!({"id": n.id, "of": of, "group": group})))
        })
        .collect();
    out.stable_sort_by(|a, b| a.0.cmp(&b.0));
    out.into_iter().map(|(_, v)| v).collect()
}

/// The answer of the operation: versions, the form drawn, the collapsed groups, groups and references, the scene, and what a toggle
/// kept. `groups` is the view's own list (a stateless toggle has none to give).
pub(crate) fn answer(
    snapshot: &Snapshot,
    parts: Option<(&[Value], &Value)>,
    revision: u64,
    lens_version: u64,
    report: Option<Report>,
    with_snapshot: bool,
) -> Result<Value, String> {
    let scene = crate::filter::scene_of(snapshot)?;
    let mut out = Map::new();
    out.insert("ok".into(), json!(true));
    out.insert("revision".into(), json!(revision));
    out.insert("lensVersion".into(), json!(lens_version));
    out.insert("layoutVersion".into(), json!(snapshot.layout_version));
    let form = if is_lanes(snapshot) {
        "lanes"
    } else if is_group_buses(snapshot) {
        "bus"
    } else {
        "containers"
    };
    let mut render = json!({"strategy": "layered", "as": form, "form": "layered"});
    // The bus options that were set (a default is not echoed).
    if !snapshot.options.bus_style.is_bar() {
        render["busStyle"] = json!(snapshot.options.bus_style);
    }
    if !snapshot.options.trunks.is_default() {
        render["trunks"] = json!(snapshot.options.trunks);
    }
    out.insert("render".into(), render);
    out.insert("collapsedIds".into(), json!(snapshot.collapsed_ids));
    if let Some((groups, dropped)) = parts {
        out.insert("groups".into(), json!(groups));
        out.insert("dropped".into(), dropped.clone());
    }
    out.insert("references".into(), json!(references_of(snapshot)));
    if let Some(r) = report {
        out.insert("kept".into(), json!(r.kept));
        out.insert("moved".into(), json!(r.moved));
        out.insert("added".into(), json!(r.added));
        out.insert("removed".into(), json!(r.removed));
        out.insert("keptCount".into(), json!(r.kept.len()));
        if let Some(n) = r.in_order {
            out.insert("keptInOrder".into(), json!(n));
        }
        if let Some(c) = r.containers {
            out.insert("containers".into(), c);
        }
        if let Some(d) = r.declined {
            out.insert("declined".into(), json!(d));
        }
        if let Some((by, why)) = r.by {
            out.insert("carriedBy".into(), json!(by));
            if let Some(why) = why {
                out.insert("appendDeclined".into(), json!(why));
            }
        }
    }
    out.insert(
        "scene".into(),
        serde_json::to_value(scene).map_err(|e| e.to_string())?,
    );
    if with_snapshot {
        out.insert(
            "snapshot".into(),
            serde_json::to_value(snapshot).map_err(|e| e.to_string())?,
        );
    }
    Ok(Value::Object(out))
}

/// The answer of a view of any strategy: the layered answer with its scene, or, for a pack or organic view, the overview (the
/// groups and references as the layered answer lists them, `render.form` `pack`, and for organic `inside: "organic"`).
pub(crate) fn view_answer(
    view: &LensView,
    revision: u64,
    report: Option<Report>,
    with_snapshot: bool,
) -> Result<Value, String> {
    let mut out = drawn_answer(view, revision, report, with_snapshot)?;
    if let Some(coverage) = &view.coverage {
        out["completeness"] = coverage.clone();
    }
    Ok(out)
}

fn drawn_answer(
    view: &LensView,
    revision: u64,
    report: Option<Report>,
    with_snapshot: bool,
) -> Result<Value, String> {
    let Some(overview) = &view.overview else {
        let mut out = answer(
            &view.snapshot,
            Some((&view.groups, &view.dropped)),
            revision,
            view.lens_version,
            report,
            with_snapshot,
        )?;
        if view.scene {
            out["render"] = scene_render(view.strategy);
        }
        return Ok(out);
    };
    let ids: Vec<&str> = overview["ids"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let parents = overview["parent"].as_array().cloned().unwrap_or_default();
    let mut references: Vec<(String, Value)> = ids
        .iter()
        .enumerate()
        .filter_map(|(i, id)| {
            let (_, of) = parse_reference(id)?;
            let group = parents
                .get(i)
                .and_then(Value::as_i64)
                .and_then(|p| usize::try_from(p).ok())
                .and_then(|p| ids.get(p));
            Some((id.to_string(), json!({"id": id, "of": of, "group": group})))
        })
        .collect();
    references.stable_sort_by(|a, b| a.0.cmp(&b.0));
    let form = if view.group_buses {
        "bus"
    } else {
        "containers"
    };
    let mut render = json!({"strategy": view.strategy.name(), "as": form, "form": "pack"});
    if view.strategy == Strategy::Organic {
        render["inside"] = json!("organic");
    }
    Ok(json!({
        "ok": true,
        "revision": revision,
        "lensVersion": view.lens_version,
        "layoutVersion": view.snapshot.layout_version,
        "render": render,
        "collapsedIds": [],
        "groups": view.groups,
        "dropped": view.dropped,
        "references": references.into_iter().map(|(_, v)| v).collect::<Vec<_>>(),
        "overview": overview,
    }))
}

/// The `render` of the answer for a lens drawn as a scene by the organic or pack strategy.
fn scene_render(strategy: Strategy) -> Value {
    let mut render = json!({"strategy": strategy.name(), "as": "scene", "form": "scene"});
    if strategy == Strategy::Organic {
        render["method"] = json!("constructive");
        render["defaultStrategy"] = json!("organic");
    } else {
        render["packComponents"] = json!({});
    }
    render
}

/// The refusal of an operation a pack or organic lens view does not allow (ADR 0049 A2 decision 9).
pub(crate) fn refuse_on(view: &LensView, operation: &str) -> String {
    if view.scene {
        return refuse_on_scene(view.strategy.name(), operation);
    }
    format!(
        "The operation {operation} is not allowed on a lens view drawn with the strategy {} (form pack): it has no layered drawing; ask for the lens again, or draw it with strategy layered",
        view.strategy.name()
    )
}

/// The refusal of an operation that needs the layered drawing, on a lens drawn as a scene (`render.as: "scene"`).
fn refuse_on_scene(strategy: &str, operation: &str) -> String {
    format!(
        "The operation {operation} is not allowed on a lens view drawn as a scene with the strategy {strategy}: it needs the layered drawing (a toggle opens or shuts a group of the layered pipeline, and start.carry keeps places across the same strategy only); ask for the lens again, or draw it with strategy layered"
    )
}

/// The strategy of a lens snapshot drawn as a scene (`render.as: "scene"`), by the marker `scene_setup` sets in its options.
fn scene_strategy_of(snapshot: &Snapshot) -> Option<Strategy> {
    match snapshot.options.lens_scene.as_deref() {
        Some("organic") => Some(Strategy::Organic),
        Some(_) => Some(Strategy::Pack),
        None => None,
    }
}

fn named(v: &Value, key: &str) -> Option<u64> {
    v.get(key).and_then(Value::as_u64)
}

/// The lens a request names or gives: an object, or the name of one of the request's `lenses`.
pub(crate) fn lens_of(v: &Value, known: Option<&BTreeMap<String, Value>>) -> Result<Value, String> {
    let mut def = match v.get("lens") {
        Some(def @ Value::Object(_)) => def.clone(),
        Some(Value::String(name)) => v
            .get("lenses")
            .and_then(|l| l.get(name))
            .or_else(|| known.and_then(|k| k.get(name)))
            .cloned()
            .ok_or_else(|| format!("The lens {name} is not among the lenses"))?,
        _ => {
            return Err(
                "The lens operation needs a lens (an object, or the name of one of the lenses)"
                    .into(),
            )
        }
    };
    // ADR 0055 L1 (provisional): `render` of the request replaces the lens's own `render` (its default) for this answer and view.
    match v.get("render") {
        None | Some(Value::Null) => {}
        Some(render @ Value::Object(_)) => {
            if let Some(map) = def.as_object_mut() {
                map.insert("render".into(), render.clone());
            }
        }
        Some(_) => return Err("The request render must be an object {strategy, as}".into()),
    }
    Ok(def)
}

/// Whether a snapshot is one this operation made: it has the options the lens sets (`import_options`). A host's own snapshot is not, unless it
/// has the same options: this is a heuristic on purpose (no stamp is kept in a snapshot), left as it is.
fn is_lens_snapshot(snapshot: &Snapshot) -> bool {
    let options = serde_json::to_value(&snapshot.options).unwrap_or_default();
    options["liftEdges"] == json!(true)
        && options["liftEdgesFrom"] == json!(0)
        && options.get("levelOfDetail").is_some_and(Value::is_object)
}

/// The stateless operation: `{op: "lens", graph, lens}` opens a lens view of the graph and answers with its snapshot;
/// `{op: "lens", snapshot, toggle}` toggles a group of such a snapshot. Stale `revision` or `layoutVersion` is refused naming both.
/// The request's `content`, only for a lens with a query step (#753): any other lens ignores the key, as before.
fn content_for(v: &Value, def: &Value) -> Result<Option<crate::content::Content>, String> {
    let queries = def["grouping"]
        .as_array()
        .is_some_and(|g| g.iter().any(|s| s["by"] == "query"));
    if queries {
        crate::query::content_of(&v["content"]).map(Some)
    } else {
        Ok(None)
    }
}

pub(crate) fn lens_response(v: &Value) -> Value {
    let result = (|| -> Result<Value, String> {
        if let Some(raw) = v.get("snapshot").filter(|s| !s.is_null()) {
            let snapshot: Snapshot =
                serde_json::from_value(raw.clone()).map_err(|e| e.to_string())?;
            let asked = collapse_of(v)?;
            if asked.is_some()
                && ["lens", "graph"]
                    .iter()
                    .any(|k| v.get(*k).is_some_and(|x| !x.is_null()))
            {
                return Err(
                    "A lens snapshot is toggled (toggle or containers) or switched (graph and lens), not both: the request has a toggle and a lens or graph"
                        .into(),
                );
            }
            if asked.is_none() && v.get("lens").is_none() {
                return Err(
                    "A lens snapshot is changed with toggle (the id of a group) or containers and to, or with graph and lens (a switch of the lens)"
                        .into(),
                );
            }
            if let Some(r) = named(v, "revision").filter(|r| *r != snapshot.revision) {
                return Err(format!(
                    "Stale lens request: revision {r}, the lens is at revision {}",
                    snapshot.revision
                ));
            }
            if let Some(l) = named(v, "layoutVersion").filter(|l| *l != snapshot.layout_version) {
                return Err(format!(
                    "Stale lens request: layoutVersion {l}, the lens is at layoutVersion {}",
                    snapshot.layout_version
                ));
            }
            // The stateless form has no lens view to count versions: its lens version is always 1.
            if let Some(l) = named(v, "lensVersion").filter(|l| *l != 1) {
                return Err(format!(
                    "Stale lens request: lensVersion {l}, the lens is at lensVersion 1"
                ));
            }
            if !is_lens_snapshot(&snapshot) {
                return Err(
                    "The snapshot is not a lens snapshot (the answer of the lens operation): it lacks the options the lens sets (liftEdges, liftEdgesFrom 0, levelOfDetail)"
                        .into(),
                );
            }
            let (carry, tolerance) = carry_of(v)?;
            // A snapshot of a scene lens is a scene view: its toggles are refused and a switch from it cannot carry places.
            let scene = scene_strategy_of(&snapshot);
            if let (Some(strategy), true) = (scene, carry != Carry::Off) {
                return Err(refuse_on_scene(strategy.name(), "start.carry"));
            }
            // The snapshot of a pack or organic view is the placeholder (an empty drawing): it carries no places, and the strategy of
            // a stateless snapshot is not recorded, so a carry from an empty drawing is refused rather than taken for a layered one.
            if carry != Carry::Off
                && asked.is_none()
                && scene.is_none()
                && snapshot.whole_graph().nodes.is_empty()
            {
                return Err(
                    "start.carry needs a layered lens snapshot with boxes: this snapshot has none (a pack or organic view keeps no drawing); ask without it"
                        .into(),
                );
            }
            let view = LensView {
                coverage: None,
                overview: None,
                strategy: scene.unwrap_or(Strategy::Layered),
                group_buses: is_group_buses(&snapshot),
                scene: scene.is_some(),
                lens_version: 1,
                source_revision: snapshot.revision,
                members: None,
                signature: 0,
                groups: Vec::new(),
                dropped: Value::Null,
                snapshot,
            };
            if let Some(how) = asked {
                if view.scene {
                    return Err(refuse_on(&view, "toggle"));
                }
                let (after, report) = toggle(&view, &how, carry, tolerance)?;
                return answer(&after, None, after.revision, 1, Some(report), true);
            }
            // A switch: the lens of the request over the graph of the request, the places of the snapshot carried.
            let graph = crate::overview::graph_of(v)?;
            let def = lens_of(v, None)?;
            let content = content_for(v, &def)?;
            let mut resolved = resolve_with(&graph, &def, content.as_ref())?;
            resolved.threads = threads_of(v);
            let (next, report) =
                switch(&view, resolved, 1, view.source_revision, carry, tolerance)?;
            return view_answer(
                &next,
                next.snapshot.revision,
                report,
                next.overview.is_none(),
            );
        }
        let graph = crate::overview::graph_of(v)?;
        let def = lens_of(v, None)?;
        let content = content_for(v, &def)?;
        let mut resolved = resolve_with(&graph, &def, content.as_ref())?;
        resolved.threads = threads_of(v);
        let view = view_of(resolved, 1, 1)?;
        if collapse_of(v)?.is_some() && (view.overview.is_some() || view.scene) {
            return Err(refuse_on(&view, "toggle"));
        }
        view_answer(&view, view.snapshot.revision, None, view.overview.is_none())
    })();
    result.unwrap_or_else(|error| json!({"ok": false, "error": error}))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A change of a bus alone (nothing else of the lens) is a changed lens when the lens draws buses, so a session redraws it.
    #[test]
    fn a_bus_only_edit_changes_the_signature_of_a_lens_with_bus_options() {
        let graph: Graph =
            serde_json::from_str(include_str!("../../../examples/lens/vehicle.json")).unwrap();
        let lens = json!({"grouping": [{"by": {"relation": "inZone", "container": "target"}}],
            "render": {"strategy": "layered", "busStyle": "bar"}});
        let mut edited = graph.clone();
        edited.buses[0].edges.pop();
        let sign = |g: &Graph| resolve(g, &lens).unwrap().signature;
        assert_ne!(sign(&graph), sign(&edited));
        let mut edited = graph.clone();
        edited.buses[1].taps.pop();
        assert_ne!(sign(&graph), sign(&edited));
        assert_eq!(sign(&graph), sign(&graph.clone()));
    }
}
