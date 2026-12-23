//! Provisional (ADR 0038, spike, `LayoutOptions::separate_containers`): every container is laid out on its own.
//!
//! An edge that crosses a container border is split at the border: each crossing edge has its own port on the border of
//! every container it crosses. A container is laid out from its own children, bottom-up, with its border ports as fixed
//! boundary (the far ends of the edges stand outside it, and the layout of a container with the edges across its border places
//! the border ports itself; the routes are cut at the border); the container then is a block of known size with ports at known places, and the level above places it as a leaf
//! with explicit ports and routes port to port. The route of an edge is the concatenation of its pieces, in the order of
//! the logical direction.
//!
//! The side of a port follows the flow (an entering edge at the in side, a leaving one at the out side); the order of the
//! ports comes from a cheap global plan (`Plan`): for every level a layering and a few barycenter sweeps of its lifted
//! edges, and a port is ordered by the place, across the flow, of the child that holds the far end in the level where the
//! edge's ends part. (The abstract plan of `abstract_routing` needs the ranks of every area, which only the whole
//! placement produces, so it cannot be had before the containers are laid out.)
//!
//! The core stays synchronous and pure: `layout_container` lays out one container; `compute_with` takes the function that
//! runs the independent containers of one level (the runtime gives `parallel_map`, `compute_serial` runs them in order).
//! What is not supported falls back to the whole layout with a diagnostic (`prepare` says why).
mod carry;
mod simple;

use crate::{finish_routes, placed_snapshot};
use arqlet_model::StableSort;
use arqlet_model::{
    CachedContainer, DirectionConstraint, Edge, EdgePorts, Graph, LayoutOptions, LayoutStrategy,
    Node, NodeSize, OrderHint, Point, Port, PortSide, Rect, Route, SeparateCache, Snapshot,
    StrategyConstraint,
};
use std::collections::{BTreeMap, BTreeSet};

/// Side of the node that stands for the far end of an edge across the border of a container.
const FAR_END: f64 = 2.;
pub const ROOT: &str = "<root>";

/// The text of the diagnostic when the option falls back.
pub fn fallback_message(reason: &str) -> String {
    format!("separateContainers: off ({reason}); laid out as a whole")
}

/// One edge with its place in the hierarchy.
#[derive(Clone, Debug)]
struct EdgeInfo {
    source: String,
    target: String,
    /// The container where the ends part (`ROOT` for the top level).
    lca: String,
    /// The containers the source is inside of, below `lca`, innermost first.
    source_chain: Vec<String>,
    /// The same for the target.
    target_chain: Vec<String>,
    /// The area where the ends part in the hierarchy as it is (the plan's, whatever is hybrid).
    true_lca: String,
}

/// What `prepare` found: the hierarchy, the edges' places and the order of the ports.
pub struct Prepared {
    vertical: bool,
    reversed: bool,
    /// Lay out the containers without the layout pipeline (`simple`), from the global order.
    simple: bool,
    /// Round 4: a border node takes the lane of its inside neighbour only (`LayoutOptions::inside_borders`).
    inside_borders: bool,
    /// Round 4: a unit that ends at one child takes its port to the line of the route's first leg where that takes a jog away
    /// (`absorb_border_jog`).
    absorb_jogs: bool,
    /// The children of a container stand in the order of the global plan (order hints).
    child_order: bool,
    /// Bundled crossing edges (`crossingEdges`): the edges of a pair of containers that part at one level, from this many on,
    /// share a trunk and a border port per container (`None`: every edge on its own).
    bundle_at: Option<usize>,
    /// Names, not positions in the edge list, break every tie (with bundled edges and `localToggle`): the layout of a container
    /// is then the same when the view's edges are numbered again.
    stable: bool,
    /// The children of every container (`ROOT` too), in graph order.
    children: BTreeMap<String, Vec<String>>,
    /// Containers by height (0: no container below), innermost first; the root is last and alone.
    levels: Vec<Vec<String>>,
    /// Edge index to its place; the edges at a container and the ones crossing it.
    edges: Vec<EdgeInfo>,
    at_level: BTreeMap<String, Vec<usize>>,
    entering: BTreeMap<String, Vec<usize>>,
    leaving: BTreeMap<String, Vec<usize>>,
    /// The options every container's layout starts from (no node sizes).
    base: LayoutOptions,
    /// The parent of every node (`ROOT` for the top level).
    parent: BTreeMap<String, String>,
    /// The nearest separate container above every node (`ROOT` for the top level): the container whose layout holds it.
    owner: BTreeMap<String, String>,
}

impl Prepared {
    /// The containers by level, innermost first; the independent ones of a level can be laid out concurrently.
    pub fn levels(&self) -> &[Vec<String>] {
        &self.levels
    }
}

/// One laid out container: its size, its children's boxes in its frame, the pieces of the routes that run inside it (in its
/// frame, ending on the border at the ports) and its ports.
#[derive(Clone, Debug, Default)]
pub struct ContainerResult {
    pub size: (f64, f64),
    pub boxes: BTreeMap<String, Rect>,
    /// By edge index.
    pub routes: BTreeMap<usize, Vec<Point>>,
    /// By edge index: the side of the container and the place along it (a fraction of the side).
    pub ports: BTreeMap<usize, (PortSide, f64)>,
    pub nanos: u64,
    /// What the layout of the container reported (routing issues, diagnostics), by the container's id.
    pub notes: Vec<String>,
    /// Where the time of the container's own layout went (name, nanoseconds); zero without the benchmark timings.
    pub phases: Vec<(&'static str, u64)>,
    /// Provisional (#884): the work the layout of the container took (the `layoutWorkBudget` counts the containers as one).
    pub work: crate::WorkSpent,
    /// Taken from the cache of an earlier layout (its signature was the same).
    pub reused: bool,
    /// Carried from the cache of an earlier layout (`carry`): pushed for a child that changed its size.
    pub carried: bool,
    /// The geometry issues of the container's children (a container with a layout of its own checks its own children, the
    /// union over the containers is the layout's check).
    pub geometry: Vec<arqlet_model::GeometryIssue>,
    /// The named pieces of this result, for the cache of the next layout (with `localToggle`).
    pub cached: Option<CachedContainer>,
}

/// Why the option does not apply, or the hierarchy, the places of the edges and the order of the ports.
pub fn prepare(
    graph: &Graph,
    options: &LayoutOptions,
    hybrid: Option<(usize, usize)>,
) -> Result<Prepared, String> {
    let no = |why: &str| Err(why.to_string());
    if options.lifts_edges() {
        return no("lifted edges");
    }
    if options.hold_memberships
        || options.hub_refs.is_some()
        || !options.pins.is_empty()
        || !options.order_hints.is_empty()
        || !options.layer_hints.is_empty()
        || !options.container_sizing.is_empty()
        || !options.collapsed_sizes.is_empty()
        || !options.edge_labels.is_empty()
        || !options.port_labels.is_empty()
        || !options.edge_end_labels.is_empty()
        || !options.node_text.is_empty()
        || !options.node_names.is_empty()
        || !options.node_rows.is_empty()
        || options.bundling != arqlet_model::Bundling::None
        || options.continue_patch
    {
        return no("pins, order hints, sizes, labels, rows, bundling or holding");
    }
    if !graph.buses.is_empty() {
        return no("buses");
    }
    if !graph.ports.is_empty() || !graph.edge_ports.is_empty() {
        return no("explicit ports");
    }
    if graph.memberships != Default::default() {
        return no("memberships");
    }
    let layered = StrategyConstraint::Fixed(LayoutStrategy::None);
    if graph.default_strategy != layered
        || graph.container_strategies.values().any(|s| *s != layered)
    {
        return no("a strategy other than layered");
    }
    let orientation = match &graph.default_direction {
        DirectionConstraint::Fixed(o) => *o,
        _ => return no("a free direction"),
    };
    if graph
        .container_directions
        .values()
        .any(|d| *d != DirectionConstraint::Fixed(orientation))
    {
        return no("mixed axes");
    }
    if !graph.container_routing.is_empty() {
        return no("container routing");
    }
    // Hierarchy.
    let mut parent: BTreeMap<String, String> = BTreeMap::new();
    let mut children: BTreeMap<String, Vec<String>> = BTreeMap::new();
    children.insert(ROOT.into(), Vec::new());
    for n in &graph.nodes {
        let p = n.parent_id.clone().unwrap_or_else(|| ROOT.to_string());
        if parent.insert(n.id.clone(), p.clone()).is_some() {
            return no("duplicate node ids");
        }
        children.entry(p).or_default().push(n.id.clone());
    }
    if parent
        .values()
        .any(|p| p != ROOT && !parent.contains_key(p))
    {
        return no("a parent that is not a node");
    }
    let is_container = |id: &str| children.get(id).is_some_and(|c| !c.is_empty());
    let up = |id: &str| -> Result<Vec<String>, String> {
        let mut chain = vec![id.to_string()];
        while chain.last().map(String::as_str) != Some(ROOT) {
            if chain.len() > graph.nodes.len() + 1 {
                return Err("a cycle in the hierarchy".to_string());
            }
            let next = parent
                .get(chain.last().expect("one"))
                .cloned()
                .unwrap_or_else(|| ROOT.to_string());
            chain.push(next);
        }
        Ok(chain)
    };
    // Edges by the containers of the hierarchy as it is (`up_original`).
    let classify = |up: &dyn Fn(&str) -> Result<Vec<String>, String>,
                    source: &str,
                    target: &str|
     -> Result<(String, Vec<String>, Vec<String>), String> {
        let (us, ut) = (up(source)?, up(target)?);
        let in_t: BTreeSet<&String> = ut.iter().collect();
        let at = us
            .iter()
            .skip(1)
            .position(|x| in_t.contains(x))
            .map(|p| p + 1)
            .expect("the root is common");
        let lca = us[at].clone();
        let tat = ut.iter().position(|x| *x == lca).expect("common");
        Ok((lca, us[1..at].to_vec(), ut[1..tat].to_vec()))
    };
    let mut crossing: BTreeMap<String, usize> = BTreeMap::new();
    let mut original: Vec<String> = Vec::with_capacity(graph.edges.len());
    for e in graph.edges.iter() {
        let Some(target) = e.target.as_deref() else {
            return no("an unresolved edge");
        };
        if !parent.contains_key(&e.source) || !parent.contains_key(target) {
            return no("an edge to a node that is not there");
        }
        if is_container(&e.source) || is_container(target) {
            return no("an edge at a container");
        }
        let (lca, s_chain, t_chain) = classify(&up, &e.source, target)?;
        for x in s_chain.iter().chain(&t_chain) {
            *crossing.entry(x.clone()).or_default() += 1;
        }
        original.push(lca);
    }
    // Hybrid: a container with few children, or many edges across its border for its size, is no unit of its own; it is laid
    // out in the layout of the container that holds it, as in a whole layout.
    let separate: BTreeSet<String> = graph
        .nodes
        .iter()
        .filter(|n| is_container(&n.id))
        .filter(|n| {
            let kids = children[n.id.as_str()].len();
            hybrid.is_none_or(|(least, per_child)| {
                kids >= least && crossing.get(&n.id).copied().unwrap_or(0) <= per_child * kids
            })
        })
        .map(|n| n.id.clone())
        .collect();
    let mut owner: BTreeMap<String, String> = BTreeMap::new();
    for n in &graph.nodes {
        let mut at = parent[&n.id].as_str();
        while at != ROOT && !separate.contains(at) {
            at = parent[at].as_str();
        }
        owner.insert(n.id.clone(), at.to_string());
    }
    let mut kids_of: BTreeMap<String, Vec<String>> = BTreeMap::new();
    kids_of.insert(ROOT.into(), Vec::new());
    for c in &separate {
        kids_of.insert(c.clone(), Vec::new());
    }
    for n in &graph.nodes {
        kids_of
            .get_mut(owner[&n.id].as_str())
            .expect("an owner is separate")
            .push(n.id.clone());
    }
    let children = kids_of;
    let up_owner = |id: &str| -> Result<Vec<String>, String> {
        let mut chain = vec![id.to_string()];
        while chain.last().map(String::as_str) != Some(ROOT) {
            let last = chain.last().expect("one");
            chain.push(owner.get(last).cloned().unwrap_or_else(|| ROOT.to_string()));
        }
        Ok(chain)
    };
    let mut edges = Vec::with_capacity(graph.edges.len());
    for (i, e) in graph.edges.iter().enumerate() {
        let target = e.target.clone().expect("resolved");
        let (lca, source_chain, target_chain) = classify(&up_owner, &e.source, &target)?;
        edges.push(EdgeInfo {
            source: e.source.clone(),
            target,
            lca,
            source_chain,
            target_chain,
            true_lca: original[i].clone(),
        });
    }
    let mut at_level: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    let mut entering: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    let mut leaving: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (i, e) in edges.iter().enumerate() {
        at_level.entry(e.lca.clone()).or_default().push(i);
        for x in &e.source_chain {
            leaving.entry(x.clone()).or_default().push(i);
        }
        for x in &e.target_chain {
            entering.entry(x.clone()).or_default().push(i);
        }
    }
    // Levels by height in the tree of the separate containers.
    let containers: Vec<String> = std::iter::once(ROOT.to_string())
        .chain(
            graph
                .nodes
                .iter()
                .filter(|n| separate.contains(&n.id))
                .map(|n| n.id.clone()),
        )
        .collect();
    let mut height: BTreeMap<&str, usize> = BTreeMap::new();
    // Deepest first: by the depth of the chain to the root.
    let mut by_depth: Vec<(usize, &String)> = Vec::new();
    for c in &containers {
        by_depth.push((up_owner(c)?.len(), c));
    }
    by_depth.stable_sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(b.1)));
    for (_, c) in &by_depth {
        let h = children[c.as_str()]
            .iter()
            .filter(|k| separate.contains(*k))
            .map(|k| height[k.as_str()] + 1)
            .max()
            .unwrap_or(0);
        height.insert(c.as_str(), h);
    }
    let top = height[ROOT];
    let mut levels = vec![Vec::new(); top + 1];
    for c in &containers {
        levels[height[c.as_str()]].push(c.clone());
    }
    let mut base = LayoutOptions {
        node_sizes: BTreeMap::new(),
        ..options.clone()
    };
    base.separate_containers = false;
    base.inside_borders = true;
    // View state that names the view's own edges; the layout of a container has other edges.
    base.aggregate_weights.clear();
    let bundle_at = match options.crossing_edges {
        Some(arqlet_model::CrossingEdges::Bundled) => Some(1),
        Some(arqlet_model::CrossingEdges::Auto) => Some(
            options
                .bundle_from
                .unwrap_or(arqlet_model::DEFAULT_BUNDLE_FROM)
                .max(2),
        ),
        _ => None,
    };
    Ok(Prepared {
        vertical: orientation.vertical(),
        reversed: orientation.reversed(),
        simple: false,
        inside_borders: true,
        absorb_jogs: true,
        child_order: true,
        bundle_at,
        stable: bundle_at.is_some() || options.local_toggle,
        children,
        levels,
        edges,
        at_level,
        entering,
        leaving,
        base,
        parent,
        owner,
    })
}

/// The place across the flow of every node in its parent's level, `(index + 0.5) / length` of its rank: a layering by
/// longest paths (the cycle break ignores the edges that close a cycle in a depth-first walk) and four barycenter sweeps.
fn level_places(
    kids: &[String],
    lifted: &[(usize, usize)],
    out: &mut BTreeMap<String, f64>,
) -> Vec<bool> {
    let n = kids.len();
    let mut succ: Vec<Vec<(usize, usize)>> = vec![Vec::new(); n];
    for (i, &(a, b)) in lifted.iter().enumerate() {
        if a != b {
            succ[a].push((b, i));
        }
    }
    let mut back = vec![false; lifted.len()];
    // Depth-first walk (explicit stack), back edges dropped; finishing order gives a topological order.
    let mut state = vec![0u8; n];
    let mut order = Vec::with_capacity(n);
    let mut dag: Vec<Vec<usize>> = vec![Vec::new(); n];
    for root in 0..n {
        if state[root] != 0 {
            continue;
        }
        let mut stack: Vec<(usize, usize)> = vec![(root, 0)];
        state[root] = 1;
        while let Some(top) = stack.last_mut() {
            let v = top.0;
            if top.1 < succ[v].len() {
                let (w, i) = succ[v][top.1];
                top.1 += 1;
                match state[w] {
                    0 => {
                        dag[v].push(w);
                        state[w] = 1;
                        stack.push((w, 0));
                    }
                    2 => dag[v].push(w),
                    _ => back[i] = true,
                }
            } else {
                state[v] = 2;
                order.push(v);
                stack.pop();
            }
        }
    }
    let mut rank = vec![0usize; n];
    for &v in order.iter().rev() {
        for &w in &dag[v] {
            rank[w] = rank[w].max(rank[v] + 1);
        }
    }
    let top = rank.iter().copied().max().unwrap_or(0);
    let mut ranks: Vec<Vec<usize>> = vec![Vec::new(); top + 1];
    for (v, &r) in rank.iter().enumerate() {
        ranks[r].push(v);
    }
    let mut nb: Vec<Vec<usize>> = vec![Vec::new(); n];
    for &(a, b) in lifted {
        if a != b {
            nb[a].push(b);
            nb[b].push(a);
        }
    }
    let mut pos = vec![0.5f64; n];
    let refresh = |r: &[usize], pos: &mut Vec<f64>| {
        let len = r.len() as f64;
        for (i, &v) in r.iter().enumerate() {
            pos[v] = (i as f64 + 0.5) / len;
        }
    };
    for r in &ranks {
        refresh(r, &mut pos);
    }
    for sweep in 0..4 {
        let seq: Vec<usize> = if sweep % 2 == 0 {
            (0..ranks.len()).collect()
        } else {
            (0..ranks.len()).rev().collect()
        };
        for r in seq {
            let mut keyed: Vec<(f64, usize)> = ranks[r]
                .iter()
                .map(|&v| {
                    let far: Vec<f64> = nb[v]
                        .iter()
                        .filter(|&&w| rank[w] != r)
                        .map(|&w| pos[w])
                        .collect();
                    let key = if far.is_empty() {
                        pos[v]
                    } else {
                        far.iter().sum::<f64>() / far.len() as f64
                    };
                    (key, v)
                })
                .collect();
            keyed.stable_sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            ranks[r] = keyed.into_iter().map(|(_, v)| v).collect();
            refresh(&ranks[r], &mut pos);
        }
    }
    for (i, k) in kids.iter().enumerate() {
        out.insert(k.clone(), pos[i]);
    }
    back
}

/// The child of `container` that holds `node` (`node` itself when it is one).
fn lift(prep: &Prepared, container: &str, node: &str) -> String {
    let mut cur = node;
    while let Some(o) = prep.owner.get(cur) {
        if o == container {
            return cur.to_string();
        }
        cur = o;
    }
    node.to_string()
}

/// `lift` in the hierarchy as it is (the child of `container` that holds `node`, however deep the hybrid containers are).
fn lift_original(prep: &Prepared, container: &str, node: &str) -> String {
    let mut cur = node;
    while let Some(p) = prep.parent.get(cur) {
        if p == container {
            return cur.to_string();
        }
        cur = p;
    }
    node.to_string()
}

fn port_node(edge: &str) -> String {
    format!("\u{2}port:{edge}")
}

/// The cheap global plan: the place across the flow of every node in its parent's level.
pub struct Plan {
    keys: BTreeMap<String, f64>,
    /// By edge: the edge runs against the flow in the level where its ends part (the cycle break of the plan reverses it).
    back: Vec<bool>,
    /// By (container, edge): the place across the flow of the edge's border node in the container's plan, from the global order
    /// of `hierarchy_order` (empty for the proxy plan).
    border: BTreeMap<(String, usize), f64>,
    /// By container: the ranks of its area in the global plan (children, dummies and border nodes), in order across the flow.
    ranks: BTreeMap<String, Vec<Vec<String>>>,
    /// By container: its children in columns (the ranks of its plan without dummies and border nodes), in order across the flow.
    columns: BTreeMap<String, Vec<Vec<String>>>,
    /// By edge: the bundle it belongs to (`NO_BUNDLE`: it is routed on its own).
    bundle_of: Vec<usize>,
    /// By bundle: its edges, ascending (the first is the representative the bundle's pieces are named after), and its name.
    groups: Vec<Vec<usize>>,
    group_names: Vec<String>,
}

const NO_BUNDLE: usize = usize::MAX;

/// The plan from the global order: the plans of all areas after the order-only placement and the hierarchical sweep
/// (`crate::ordered_plans`). The edges that run against the flow are the links the cycle break of the area where the ends part
/// reversed; the order of the ports of a container is the order of its border nodes. `None` when the layout does not get to
/// the sweep or an area is missing.
pub fn plan_global(graph: &Graph, prep: &Prepared, options: &LayoutOptions) -> Option<Plan> {
    let plain = LayoutOptions {
        separate_containers: false,
        ..options.clone()
    };
    let plans = crate::ordered_plans(graph, &plain)?;
    let by_id: BTreeMap<&str, usize> = graph
        .edges
        .iter()
        .enumerate()
        .map(|(i, e)| (e.id.as_str(), i))
        .collect();
    let mut back = vec![false; prep.edges.len()];
    for (i, info) in prep.edges.iter().enumerate() {
        let area = plans.get(&info.true_lca)?;
        let a = lift_original(prep, &info.true_lca, &info.source);
        let b = lift_original(prep, &info.true_lca, &info.target);
        back[i] = area.reversed_links.contains(&(a, b));
    }
    let mut border = BTreeMap::new();
    for (container, area) in &plans {
        let at: BTreeMap<&str, usize> = area
            .ranks
            .iter()
            .flat_map(|r| r.iter().enumerate().map(|(p, d)| (d.as_str(), p)))
            .collect();
        for (edge, dummy) in &area.borders {
            if let (Some(&i), Some(&p)) = (by_id.get(edge.as_str()), at.get(dummy.as_str())) {
                border.insert((container.clone(), i), p as f64);
            }
        }
    }
    let ranks: BTreeMap<String, Vec<Vec<String>>> = plans
        .iter()
        .map(|(container, area)| (container.clone(), area.ranks.clone()))
        .collect();
    let mut columns = BTreeMap::new();
    for (container, area) in &plans {
        let Some(kids) = prep.children.get(container) else {
            continue;
        };
        let known: std::collections::BTreeSet<&str> = kids.iter().map(String::as_str).collect();
        let cols: Vec<Vec<String>> = area
            .ranks
            .iter()
            .map(|r| {
                r.iter()
                    .filter(|id| known.contains(id.as_str()))
                    .cloned()
                    .collect::<Vec<_>>()
            })
            .filter(|r| !r.is_empty())
            .collect();
        columns.insert(container.clone(), cols);
    }
    Some(Plan {
        keys: BTreeMap::new(),
        back,
        border,
        ranks,
        columns,
        bundle_of: Vec::new(),
        groups: Vec::new(),
        group_names: Vec::new(),
    })
}

/// Builds the plan (see the module text).
pub fn plan(prep: &Prepared) -> Plan {
    let mut keys = BTreeMap::new();
    let mut back = vec![false; prep.edges.len()];
    for (container, kids) in &prep.children {
        if kids.is_empty() {
            continue;
        }
        let index: BTreeMap<&str, usize> = kids
            .iter()
            .enumerate()
            .map(|(i, k)| (k.as_str(), i))
            .collect();
        let at: Vec<usize> = prep.at_level.get(container).cloned().unwrap_or_default();
        let lifted: Vec<(usize, usize)> = at
            .iter()
            .map(|&e| {
                let a = lift(prep, container, &prep.edges[e].source);
                let b = lift(prep, container, &prep.edges[e].target);
                (index[a.as_str()], index[b.as_str()])
            })
            .collect();
        if prep.bundle_at.is_some() {
            // Bundled: the plan of a level is of the pairs of children that have an edge, not of their number (an opened
            // container turns one edge into many, and must not change the plan of the level above).
            let mut unique: Vec<(usize, usize)> = Vec::new();
            let mut slot: BTreeMap<(usize, usize), usize> = BTreeMap::new();
            let of: Vec<usize> = lifted
                .iter()
                .map(|&pair| {
                    *slot.entry(pair).or_insert_with(|| {
                        unique.push(pair);
                        unique.len() - 1
                    })
                })
                .collect();
            let flags = level_places(kids, &unique, &mut keys);
            for (&e, &u) in at.iter().zip(&of) {
                back[e] = flags[u];
            }
        } else {
            let flags = level_places(kids, &lifted, &mut keys);
            for (&e, flag) in at.iter().zip(flags) {
                back[e] = flag;
            }
        }
    }
    Plan {
        keys,
        back,
        border: BTreeMap::new(),
        ranks: BTreeMap::new(),
        columns: BTreeMap::new(),
        bundle_of: Vec::new(),
        groups: Vec::new(),
        group_names: Vec::new(),
    }
}

/// Groups the edges that cross a container border into bundles: those with the same pair of children of the level where
/// their ends part, in the direction of the layout (`plan.back`), when the pair has at least `prep.bundle_at` edges. An edge
/// between siblings is never bundled. Sets `plan.bundle_of`, `plan.groups` and `plan.group_names`.
pub fn bundle(prep: &Prepared, plan: &mut Plan) {
    plan.bundle_of = vec![NO_BUNDLE; prep.edges.len()];
    plan.groups.clear();
    plan.group_names.clear();
    let Some(at) = prep.bundle_at else {
        return;
    };
    let mut by_pair: BTreeMap<(String, String, String), Vec<usize>> = BTreeMap::new();
    for (e, info) in prep.edges.iter().enumerate() {
        if info.source_chain.is_empty() && info.target_chain.is_empty() {
            continue;
        }
        let (mut a, mut b) = (
            lift(prep, &info.lca, &info.source),
            lift(prep, &info.lca, &info.target),
        );
        if plan.back[e] {
            std::mem::swap(&mut a, &mut b);
        }
        by_pair.entry((info.lca.clone(), a, b)).or_default().push(e);
    }
    for ((lca, a, b), members) in by_pair {
        if members.len() < at {
            continue;
        }
        let g = plan.groups.len();
        for &e in &members {
            plan.bundle_of[e] = g;
        }
        plan.groups.push(members);
        plan.group_names.push(format!("{lca}\u{1}{a}\u{1}{b}"));
    }
}

/// The ports of a container, by edge index: a unit is the edges of one bundle (or one edge) that share a port; the units are
/// ordered by the place of the child that holds the far end where the ends part (the mean over a bundle's edges).
fn ordered_ports(
    graph: &Graph,
    prep: &Prepared,
    plan: &Plan,
    container: &str,
    list: &[usize],
    entering: bool,
) -> Vec<Vec<usize>> {
    let mut slot: BTreeMap<usize, usize> = BTreeMap::new();
    let mut units: Vec<Vec<usize>> = Vec::new();
    for &e in list {
        match plan.bundle_of.get(e).copied().filter(|&b| b != NO_BUNDLE) {
            Some(b) => {
                let at = *slot.entry(b).or_insert_with(|| {
                    units.push(Vec::new());
                    units.len() - 1
                });
                units[at].push(e);
            }
            None => units.push(vec![e]),
        }
    }
    let place = |e: usize| -> f64 {
        let info = &prep.edges[e];
        // The far end by the direction of the layout (an edge that runs against the flow is laid out reversed).
        let far = if entering != plan.back[e] {
            &info.source
        } else {
            &info.target
        };
        if let Some(&place) = plan.border.get(&(container.to_string(), e)) {
            return place;
        }
        let part = lift(prep, &info.lca, far);
        plan.keys.get(&part).copied().unwrap_or(0.5)
    };
    let mut keyed: Vec<(f64, usize, Vec<usize>)> = units
        .into_iter()
        .map(|mut unit| {
            unit.sort_unstable();
            let key = unit.iter().map(|&e| place(e)).sum::<f64>() / unit.len() as f64;
            (key, unit[0], unit)
        })
        .collect();
    if prep.stable {
        // Ties by the unit's name, not by where the edge stands in the view's list.
        keyed.stable_sort_by(|a, b| {
            a.0.total_cmp(&b.0)
                .then_with(|| unit_name(graph, plan, a.1).cmp(&unit_name(graph, plan, b.1)))
        });
    } else {
        keyed.stable_sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    }
    keyed.into_iter().map(|(_, _, unit)| unit).collect()
}

/// One unit of edges that cross the border of a container, as the layout of the container saw it.
struct CrossingUnit {
    entering: bool,
    /// The id of the edge that reaches the border (the whole piece of a unit with one inner end, the stem of a junction).
    stem_id: String,
    /// The pieces inside: the edges that end at the same child, and the id of the edge laid out for them; with more than one, a
    /// junction node joins them to the stem.
    inner: Vec<(Vec<usize>, String)>,
    junction: bool,
}

/// The piece of the route of an edge through a junction: the stem (between the border and the junction) and the inner piece
/// (between the junction and the child), joined. The end of the inner piece that meets the junction is carried to the height
/// (or place) of the stem's end when the route has a bend to take the jog, else the jog is drawn.
fn join_at_junction(stem: &[Point], mut inner: Vec<Point>, entering: bool) -> Vec<Point> {
    use crate::local_toggle::{attach, attach_end, near};
    let mut out: Vec<Point> = Vec::with_capacity(stem.len() + inner.len() + 1);
    let push = |out: &mut Vec<Point>, p: &Point| {
        if out.last().is_none_or(|l| !near(l, p)) {
            out.push(p.clone());
        }
    };
    if entering {
        let (a, b) = (stem.last().expect("stem"), inner[0].clone());
        let horizontal = inner.len() > 1 && (inner[0].y - inner[1].y).abs() < 1e-6;
        let q = if horizontal {
            Point { x: b.x, y: a.y }
        } else {
            Point { x: a.x, y: b.y }
        };
        let carried = inner.len() >= 3 && attach(&mut inner, &q);
        for p in stem {
            push(&mut out, p);
        }
        if !carried {
            push(&mut out, &q);
        }
        for p in &inner {
            push(&mut out, p);
        }
    } else {
        let (a, b) = (inner.last().expect("inner").clone(), &stem[0]);
        let n = inner.len();
        let horizontal = n > 1 && (inner[n - 1].y - inner[n - 2].y).abs() < 1e-6;
        let q = if horizontal {
            Point { x: a.x, y: b.y }
        } else {
            Point { x: b.x, y: a.y }
        };
        let carried = inner.len() >= 3 && attach_end(&mut inner, &q);
        for p in &inner {
            push(&mut out, p);
        }
        if !carried {
            push(&mut out, &q);
        }
        for p in stem {
            push(&mut out, p);
        }
    }
    out
}

/// The name of a unit of edges in the layout of a container: the edge's id, or the bundle's name. The names stay the same when
/// the view's edges are numbered again (the cache of a container is by them).
fn unit_name(graph: &Graph, plan: &Plan, e: usize) -> String {
    match plan.bundle_of.get(e).copied().filter(|&b| b != NO_BUNDLE) {
        Some(b) => format!("\u{3}{}", plan.group_names[b]),
        None => graph.edges[e].id.clone(),
    }
}

/// The weight of the edge that stands for `members`: their sum (an aggregated edge weighs the edges it stands for), the
/// edge's own for one.
fn weight_of(graph: &Graph, members: &[usize]) -> Option<u32> {
    if members.len() == 1 {
        return graph.edges[members[0]].weight;
    }
    let sum: u32 = members
        .iter()
        .map(|&e| graph.edges[e].weight.unwrap_or(1))
        .fold(0u32, |a, w| a.saturating_add(w));
    (sum != 1).then_some(sum)
}

/// A container ready to be laid out: its graph, the names of the pieces its edges take their routes from, and a signature of
/// everything the layout is made from.
struct Built {
    sub: Graph,
    sub_options: LayoutOptions,
    wrapped: bool,
    /// The pieces inside: the id of the route in the container's layout, and the edges that take it.
    pieces: Vec<(String, Vec<usize>)>,
    /// The ports at the border: the name, and the edges that share the port.
    port_names: Vec<(String, Vec<usize>)>,
    units: Vec<CrossingUnit>,
    /// The ids of the routes of the edges between children (bundles: one).
    level_ids: Vec<String>,
    /// Take the ports of the units to the line of the route's first leg where that saves a jog (`absorb_border_jog`).
    absorb_jogs: bool,
    signature: u64,
    /// A hash of the layout's input without the children's sizes and the places of their ports (0 without a signature).
    structure: u64,
    build_nanos: u64,
}

/// FNV-1a over bytes, in `u64` (the same on every platform).
fn fnv(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// Builds the layout of one container (`ROOT` for the top level) from its children. `done` holds the results of the containers below.
fn build_container(
    graph: &Graph,
    prep: &Prepared,
    plan: &Plan,
    node_index: &BTreeMap<&str, &Node>,
    container: &str,
    done: &BTreeMap<String, ContainerResult>,
    options: &LayoutOptions,
    with_signature: bool,
) -> Result<Built, String> {
    let started = crate::stage_timer_start();
    let kids = &prep.children[container];
    let wrapped = container != ROOT;
    let empty: Vec<usize> = Vec::new();
    let at_level = prep.at_level.get(container).unwrap_or(&empty);
    let bundled = |e: usize| plan.bundle_of.get(e).copied().filter(|&b| b != NO_BUNDLE);
    let name = |e: usize| unit_name(graph, plan, e);
    // Ports by the direction of the layout: an edge that runs against the flow is laid out reversed (the plan's cycle break),
    // so one that leaves the container logically enters it in the layout, and the other way round.
    let by_layout = |entering: bool| -> Vec<Vec<usize>> {
        let list: Vec<usize> = prep
            .entering
            .get(container)
            .unwrap_or(&empty)
            .iter()
            .filter(|&&e| !plan.back[e] == entering)
            .chain(
                prep.leaving
                    .get(container)
                    .unwrap_or(&empty)
                    .iter()
                    .filter(|&&e| plan.back[e] == entering),
            )
            .copied()
            .collect();
        ordered_ports(graph, prep, plan, container, &list, entering)
    };
    let entering_units = by_layout(true);
    let leaving_units = by_layout(false);

    // The container with its children, and for every unit of edges across its border the far end as a node outside it: the
    // layout places the border ports itself (border nodes in the extra ranks of its sides), and the far ends stand in the order of
    // the plan (the first of the entering and of the leaving ones first, each after its predecessor).
    let mut sub = graph.shell();
    // The axis is the same everywhere (`prepare`), and the entries of the container map name nodes this graph does not have.
    sub.container_directions.clear();
    sub.container_strategies.clear();
    let mut sub_options = prep.base.clone();
    let mut hints: BTreeMap<String, OrderHint> = BTreeMap::new();
    if wrapped {
        let mut node = node_index[container].clone();
        node.parent_id = None;
        sub.nodes.push(node);
    }
    for k in kids {
        let mut node = node_index[k.as_str()].clone();
        // A child of the container hangs below it; one inside a hybrid container keeps its parent.
        node.parent_id = match node.parent_id.as_deref() {
            Some(p) if p != container => node.parent_id.clone(),
            _ => wrapped.then(|| container.to_string()),
        };
        sub.nodes.push(node);
        if let Some(r) = done.get(k) {
            sub_options.node_sizes.insert(
                k.clone(),
                NodeSize {
                    width: r.size.0,
                    height: r.size.1,
                },
            );
        } else if let Some(s) = options.node_sizes.get(k) {
            sub_options.node_sizes.insert(k.clone(), *s);
        }
    }
    for list in [&entering_units, &leaving_units] {
        let mut previous: Option<String> = None;
        for unit in list {
            let id = port_node(&name(unit[0]));
            sub.nodes.push(Node {
                apex: Default::default(),
                points: None,
                id: id.clone(),
                kind: "port".into(),
                label: String::new(),
                parent_id: None,
                shape: Default::default(),
            });
            sub_options.node_sizes.insert(
                id.clone(),
                NodeSize {
                    width: FAR_END,
                    height: FAR_END,
                },
            );
            hints.insert(
                id.clone(),
                OrderHint {
                    after: previous.clone(),
                },
            );
            previous = Some(id);
        }
    }
    if prep.child_order {
        // The children stand in the order of the global plan, as the ports (its border nodes) were ordered by it: the order of
        // the container's own ordering pass may differ, and then the ports and the children cross inside and the far ends cross
        // outside.
        sub_options.given_order = plan.ranks.get(container).cloned().unwrap_or_default();
    }
    sub_options.order_hints = hints;
    let mut sub_edges: Vec<Edge> = Vec::new();
    let mut ports: Vec<Port> = Vec::new();
    let mut edge_ports: Vec<EdgePorts> = Vec::new();
    // The port of a unit at a child that is a laid out container.
    let end = |e: usize, child: &str, source: bool, ports: &mut Vec<Port>| -> Option<String> {
        let r = done.get(child)?;
        let (side, offset) = r.ports.get(&e)?;
        let id = format!(
            "{}\u{2}{child}\u{2}{}",
            name(e),
            if source { "s" } else { "t" }
        );
        ports.push(Port {
            id: id.clone(),
            node_id: child.to_string(),
            side: *side,
            offset: *offset,
            row: None,
            forwards: Vec::new(),
        });
        Some(id)
    };
    let mut push_edge = |id: String,
                         kind: String,
                         weight: Option<u32>,
                         from: String,
                         to: String,
                         from_port: Option<String>,
                         to_port: Option<String>| {
        sub_edges.push(Edge {
            id: id.clone(),
            kind,
            source: from,
            target: Some(to),
            weight,
        });
        if from_port.is_some() || to_port.is_some() {
            edge_ports.push(EdgePorts {
                edge_id: id,
                source_port: from_port,
                target_port: to_port,
                ..Default::default()
            });
        }
    };
    // The kind of the edge a unit is laid out as: its own, or "bundle".
    let kind_of = |e: usize, bundle: bool| {
        if bundle {
            "bundle".to_string()
        } else {
            graph.edges[e].kind.clone()
        }
    };
    // The edges between children: a bundle is one trunk (named by the bundle), the others each. With stable names the order is
    // by name, so that it does not depend on how the view's edges are numbered.
    let mut level: Vec<(String, usize)> = Vec::new();
    for &e in at_level {
        if bundled(e).is_some_and(|b| plan.groups[b][0] != e) {
            continue;
        }
        level.push((name(e), e));
    }
    if prep.stable {
        level.stable_sort();
    }
    let mut pieces: Vec<(String, Vec<usize>)> = Vec::new();
    let mut level_ids: Vec<String> = Vec::new();
    for (id, e) in &level {
        let info = &prep.edges[*e];
        let (mut a, mut b) = (
            lift(prep, container, &info.source),
            lift(prep, container, &info.target),
        );
        if plan.back[*e] {
            std::mem::swap(&mut a, &mut b);
        }
        let pa = end(*e, &a, true, &mut ports);
        let pb = end(*e, &b, false, &mut ports);
        let members: Vec<usize> = match bundled(*e) {
            Some(g) => plan.groups[g].clone(),
            None => vec![*e],
        };
        push_edge(
            id.clone(),
            kind_of(*e, bundled(*e).is_some()),
            weight_of(graph, &members),
            a,
            b,
            pa,
            pb,
        );
        level_ids.push(id.clone());
        pieces.push((id.clone(), members));
    }
    // The child inside the container is the end of the logical source for a leaving edge and of the target for an entering one.
    let inner = |e: usize| {
        let info = &prep.edges[e];
        if prep.leaving.get(container).is_some_and(|l| l.contains(&e)) {
            lift(prep, container, &info.source)
        } else {
            lift(prep, container, &info.target)
        }
    };
    let mut units: Vec<CrossingUnit> = Vec::new();
    let mut port_names: Vec<(String, Vec<usize>)> = Vec::new();
    for (list, is_entering) in [(&leaving_units, false), (&entering_units, true)] {
        for unit in list {
            let rep = unit[0];
            let unit_id = name(rep);
            let is_bundle = bundled(rep).is_some();
            let far = port_node(&unit_id);
            // The edges of the unit by the child they end at (one piece each).
            let mut by_child: BTreeMap<String, Vec<usize>> = BTreeMap::new();
            for &e in unit {
                by_child.entry(inner(e)).or_default().push(e);
            }
            let mut by_child: Vec<(String, Vec<usize>)> = by_child.into_iter().collect();
            if prep.stable {
                by_child.stable_sort_by(|a, b| a.0.cmp(&b.0));
            } else {
                by_child.stable_sort_by_key(|(_, members)| members[0]);
            }
            let junction = by_child.len() > 1;
            let joint = format!("\u{2}junction:{unit_id}");
            if junction {
                sub.nodes.push(Node {
                    apex: Default::default(),
                    points: None,
                    id: joint.clone(),
                    kind: "port".into(),
                    label: String::new(),
                    parent_id: Some(container.to_string()),
                    shape: Default::default(),
                });
                sub_options.node_sizes.insert(
                    joint.clone(),
                    NodeSize {
                        width: FAR_END,
                        height: FAR_END,
                    },
                );
            }
            let stem_id = if junction {
                format!("{unit_id}\u{2}stem")
            } else {
                unit_id.clone()
            };
            let mut laid_for: Vec<(Vec<usize>, String)> = Vec::new();
            for (k, members) in &by_child {
                let e0 = members[0];
                let id = if junction {
                    format!("{unit_id}\u{2}in\u{2}{k}")
                } else {
                    stem_id.clone()
                };
                let weight = weight_of(graph, members);
                let kind = kind_of(e0, is_bundle);
                // The port at the child is the unit's, whichever of its edges names it.
                if is_entering {
                    let pk = end(e0, k, plan.back[e0], &mut ports);
                    let from = if junction { joint.clone() } else { far.clone() };
                    push_edge(id.clone(), kind, weight, from, k.clone(), None, pk);
                } else {
                    let pk = end(e0, k, !plan.back[e0], &mut ports);
                    let to = if junction { joint.clone() } else { far.clone() };
                    push_edge(id.clone(), kind, weight, k.clone(), to, pk, None);
                }
                laid_for.push((members.clone(), id));
            }
            if junction {
                let weight = weight_of(graph, unit);
                let kind = kind_of(rep, is_bundle);
                if is_entering {
                    push_edge(stem_id.clone(), kind, weight, far, joint, None, None);
                } else {
                    push_edge(stem_id.clone(), kind, weight, joint, far, None, None);
                }
            }
            for (members, id) in &laid_for {
                pieces.push((id.clone(), members.clone()));
            }
            port_names.push((unit_id, unit.clone()));
            units.push(CrossingUnit {
                entering: is_entering,
                stem_id,
                inner: laid_for,
                junction,
            });
        }
    }
    if prep.child_order {
        // The far ends (outside the container) and the border nodes in the order of the plan's ports.
        for entering in [false, true] {
            let stand_ins: Vec<String> = units
                .iter()
                .zip(&port_names)
                .filter(|(u, _)| u.entering == entering)
                .map(|(_, (id, _))| port_node(id))
                .collect();
            sub_options.given_order.push(stand_ins);
        }
    }
    sub.edges = sub_edges.into();
    sub.ports = ports;
    sub.edge_ports = edge_ports;
    let structure = if with_signature {
        let mut options_of = sub_options.clone();
        options_of.node_sizes.clear();
        let ports_of: Vec<(&String, &String, &PortSide)> = sub
            .ports
            .iter()
            .map(|p| (&p.id, &p.node_id, &p.side))
            .collect();
        // The edges by their ends, not their weights or kinds: a carried container keeps its earlier drawing.
        let edges_of: Vec<(&String, &String, &Option<String>)> = sub
            .edges
            .iter()
            .map(|e| (&e.id, &e.source, &e.target))
            .collect();
        let text = format!(
            "{:?}",
            (&sub.nodes, edges_of, &sub.edge_ports, ports_of, &options_of)
        );
        fnv(text.as_bytes())
    } else {
        0
    };
    let signature = if with_signature {
        // Debug text of the graph and the options: complete (every field) and the same on every platform (shortest `f64` text).
        let text = format!("{:?}", (&sub, &sub_options));
        fnv(text.as_bytes())
    } else {
        0
    };
    Ok(Built {
        sub,
        sub_options,
        wrapped,
        pieces,
        port_names,
        units,
        level_ids,
        absorb_jogs: prep.absorb_jogs,
        signature,
        structure,
        build_nanos: crate::elapsed_nanos(started),
    })
}

/// Least distance of two ports on one side of a container, and of a route's new leg from a child's box.
const PORT_GAP: f64 = 6.;
const LEG_CLEARANCE: f64 = 3.;

/// Round 4: a route that runs from inside a container to its border (`points`, the last point on the border `side`) and ends
/// in a jog, a leg along the flow, a short step across it and a last leg to the border, takes its port to the line of the first
/// leg instead: the step and one bend go, and with them the other (`points.len() == 4`: a straight line). The port moves along
/// the border, so the route stays where it is otherwise. Only when the longer last leg is free of the container's boxes and of
/// every other route, and no other port of that side lies between the old and the new place (or closer than `PORT_GAP` to the
/// new one). Returns the new place of the port along the border.
fn absorb_border_jog(
    points: &mut Vec<Point>,
    side: PortSide,
    size: (f64, f64),
    kids: &[&Rect],
    others: &[(&str, &Vec<Point>)],
    own: &str,
    ports: &[f64],
) -> Option<f64> {
    const EPS: f64 = 1e-6;
    let n = points.len();
    if n < 4 {
        return None;
    }
    // (along the flow, across it) of a point: the border is at `along == edge`.
    let flat = matches!(side, PortSide::Left | PortSide::Right);
    let uv = |p: &Point| if flat { (p.x, p.y) } else { (p.y, p.x) };
    let (extent_u, extent_v) = if flat { size } else { (size.1, size.0) };
    let edge = match side {
        PortSide::Left | PortSide::Top => 0.,
        PortSide::Right => extent_u,
        PortSide::Bottom => extent_u,
    };
    let (p0, p1, p2, p3) = (
        uv(&points[n - 4]),
        uv(&points[n - 3]),
        uv(&points[n - 2]),
        uv(&points[n - 1]),
    );
    // A leg along the flow, a step across it, the last leg to the border.
    let shape = (p0.1 - p1.1).abs() < EPS
        && (p1.0 - p2.0).abs() < EPS
        && (p2.1 - p3.1).abs() < EPS
        && (p3.0 - edge).abs() < EPS
        && (p1.1 - p2.1).abs() > EPS
        && (p0.0 - p1.0).abs() > EPS
        && (p2.0 - p3.0).abs() > EPS;
    if !shape {
        return None;
    }
    let (from, to) = (p2.1, p1.1);
    if to < -EPS || to > extent_v + EPS {
        return None;
    }
    // The new stretch: along the flow from the step to the border, at the first leg's line.
    let (lo, hi) = (p2.0.min(p3.0), p2.0.max(p3.0));
    for r in kids {
        let (ru0, ru1, rv0, rv1) = if flat {
            (r.x, r.x + r.width, r.y, r.y + r.height)
        } else {
            (r.y, r.y + r.height, r.x, r.x + r.width)
        };
        if ru1 > lo - LEG_CLEARANCE
            && ru0 < hi + LEG_CLEARANCE
            && rv1 > to - LEG_CLEARANCE
            && rv0 < to + LEG_CLEARANCE
        {
            return None;
        }
    }
    for (id, route) in others {
        if *id == own {
            continue;
        }
        for w in route.windows(2) {
            let (a, b) = (uv(&w[0]), uv(&w[1]));
            // A leg along the flow on the new line, or a step that lies on the new stretch (touching it).
            if (a.1 - to).abs() < PORT_GAP.min(1.) && (b.1 - to).abs() < PORT_GAP.min(1.) {
                if a.0.max(b.0) > lo + EPS && a.0.min(b.0) < hi - EPS {
                    return None;
                }
            }
        }
    }
    let (v_lo, v_hi) = (from.min(to), from.max(to));
    for &v in ports {
        if (v - from).abs() < EPS {
            continue;
        }
        if (v > v_lo - EPS && v < v_hi + EPS) || (v - to).abs() < PORT_GAP {
            return None;
        }
    }
    // Cut the step: the last two points go, the border point takes the first leg's line.
    points.truncate(n - 2);
    let end = if flat {
        Point { x: edge, y: to }
    } else {
        Point { x: to, y: edge }
    };
    points.push(end);
    Some(to)
}

/// The container laid out: its graph through the layout, the pieces cut at the border and the junctions joined, named.
fn finish_container(
    container: &str,
    kids: &[String],
    built: &Built,
) -> Result<(CachedContainer, Vec<(&'static str, u64)>, crate::WorkSpent), String> {
    let compute_started = crate::stage_timer_start();
    let all: BTreeSet<String> = built.sub.nodes.iter().map(|n| n.id.clone()).collect();
    let (laid, counters) = crate::compute_counted(&built.sub, None, &all, &built.sub_options)
        .map_err(|m| format!("container {container}: {m}"))?;
    let compute_nanos = crate::elapsed_nanos(compute_started);
    let post_started = crate::stage_timer_start();
    let mut result = CachedContainer {
        signature: built.signature,
        structure: built.structure,
        child_ports: built
            .sub
            .ports
            .iter()
            .map(|p| (p.id.clone(), p.node_id.clone(), p.side, p.offset))
            .collect(),
        ..Default::default()
    };
    // What a container reports as a problem (a route through a node, an unrouted edge); the notes about its channels are left out.
    result.notes = laid
        .routing_issues
        .iter()
        .filter(|m| !m.contains("Abstract capacity") && !m.contains("Single pass:"))
        .map(|m| format!("{container}: {m}"))
        .collect();
    let frame = if built.wrapped {
        laid.boxes
            .get(container)
            .cloned()
            .ok_or_else(|| format!("container {container} has no box"))?
    } else {
        let (mut x1, mut y1) = (0f64, 0f64);
        for b in laid.boxes.values() {
            x1 = x1.max(b.x + b.width);
            y1 = y1.max(b.y + b.height);
        }
        Rect {
            x: 0.,
            y: 0.,
            width: x1,
            height: y1,
        }
    };
    result.size = (frame.width, frame.height);
    for k in kids {
        let b = laid
            .boxes
            .get(k)
            .ok_or_else(|| format!("container {container}: {k} has no box"))?;
        result.boxes.insert(k.clone(), b.clone());
    }
    let by_id: BTreeMap<&str, &Route> = laid.routes.iter().map(|r| (r.id.as_str(), r)).collect();
    let to_frame = |p: &Point| Point {
        x: p.x - frame.x,
        y: p.y - frame.y,
    };
    let route_of = |id: &str| -> Result<Vec<Point>, String> {
        let route = by_id
            .get(id)
            .ok_or_else(|| format!("container {container}: edge {id} has no route"))?;
        Ok(route.points.iter().map(to_frame).collect())
    };
    for id in &built.level_ids {
        let points = route_of(id)?;
        if points.len() < 2 {
            return Err(format!("container {container}: edge {id} has no course"));
        }
        result.routes.insert(id.clone(), points);
    }
    for (unit, (port, _)) in built.units.iter().zip(&built.port_names) {
        let id = &unit.stem_id;
        let mut points = route_of(id)?;
        if unit.entering {
            points.reverse();
        }
        let (mut clipped, side, offset) = clip(&points, result.size)
            .ok_or_else(|| format!("container {container}: edge {id} does not cross its border"))?;
        if unit.entering {
            clipped.reverse();
        }
        if clipped.len() < 2 {
            return Err(format!("container {container}: edge {id} has no course"));
        }
        result.ports.insert(port.clone(), (side, offset));
        if !unit.junction {
            result.routes.insert(id.clone(), clipped);
            continue;
        }
        for (_, laid_id) in &unit.inner {
            let piece = route_of(laid_id)?;
            if piece.len() < 2 {
                return Err(format!(
                    "container {container}: edge {laid_id} has no course"
                ));
            }
            let joined = join_at_junction(&clipped, piece, unit.entering);
            result.routes.insert(laid_id.clone(), joined);
        }
    }
    if built.absorb_jogs {
        // Round 4: the units that end at one child (no junction) take their port to the line of the route's first leg where that
        // takes a jog and its bends away.
        let kid_boxes: Vec<&Rect> = result.boxes.values().collect();
        for (unit, (port, _)) in built.units.iter().zip(&built.port_names) {
            if unit.junction {
                continue;
            }
            let id = &unit.stem_id;
            let Some(&(side, _)) = result.ports.get(port) else {
                continue;
            };
            let mut points = result.routes[id].clone();
            if unit.entering {
                points.reverse();
            }
            let flat = matches!(side, PortSide::Left | PortSide::Right);
            let (_, extent_v) = if flat {
                result.size
            } else {
                (result.size.1, result.size.0)
            };
            let others: Vec<(&str, &Vec<Point>)> =
                result.routes.iter().map(|(k, v)| (k.as_str(), v)).collect();
            let ports: Vec<f64> = result
                .ports
                .values()
                .filter(|(s, _)| *s == side)
                .map(|(_, o)| o * extent_v)
                .collect();
            let Some(at) = absorb_border_jog(
                &mut points,
                side,
                result.size,
                &kid_boxes,
                &others,
                id,
                &ports,
            ) else {
                continue;
            };
            if unit.entering {
                points.reverse();
            }
            result.routes.insert(id.clone(), points);
            result
                .ports
                .insert(port.clone(), (side, (at / extent_v).clamp(0., 1.)));
        }
    }
    let ac = &counters.abstract_completion;
    let phases = vec![
        ("compute", compute_nanos),
        ("placement", counters.placement_nanos),
        ("portResolution", counters.port_resolution_nanos),
        ("routing", counters.routing_nanos),
        ("abstractPlan", ac.abstract_plan_nanos),
        ("growth", ac.growth_nanos),
        ("construction", ac.construction_nanos),
        ("fallbackRouting", ac.fallback_nanos),
        ("finalization", ac.finalization_nanos),
        ("post", crate::elapsed_nanos(post_started)),
    ];
    Ok((result, phases, crate::WorkSpent::of(&counters)))
}

/// The geometry issues of the children of a container: the check of `arqlet_scene::validate_geometry` on the container and its
/// children alone (siblings that overlap or come closer than the gap, a child outside its container's padding and header). The
/// containers are nested by construction, so no other pair of nodes can come too close when this holds in every container.
fn container_geometry(
    graph: &Graph,
    built: &Built,
    named: &CachedContainer,
    container: &str,
) -> Vec<arqlet_model::GeometryIssue> {
    let mut mini = graph.shell();
    mini.container_directions.clear();
    mini.container_strategies.clear();
    let mut boxes: BTreeMap<String, Rect> = named.boxes.clone();
    for n in built
        .sub
        .nodes
        .iter()
        .filter(|n| !n.id.starts_with('\u{2}'))
    {
        mini.nodes.push(n.clone());
    }
    if built.wrapped {
        boxes.insert(
            container.to_string(),
            Rect {
                x: 0.,
                y: 0.,
                width: named.size.0,
                height: named.size.1,
            },
        );
    }
    mini.nodes.retain(|n| boxes.contains_key(&n.id));
    arqlet_scene::validate_geometry(&mini, &boxes, arqlet_scene::GeometryRules::default())
}

/// The result of a container by edge index, from the named pieces.
fn expand(named: &CachedContainer, built: &Built) -> Result<ContainerResult, String> {
    let mut result = ContainerResult {
        size: named.size,
        boxes: named.boxes.clone(),
        notes: named.notes.clone(),
        geometry: named.geometry.clone(),
        ..Default::default()
    };
    for (id, members) in &built.pieces {
        let points = named
            .routes
            .get(id)
            .ok_or_else(|| format!("a piece {id:?} is missing in the container"))?;
        for &e in members {
            result.routes.insert(e, points.clone());
        }
    }
    for (port, members) in &built.port_names {
        let at = named
            .ports
            .get(port)
            .ok_or_else(|| format!("a port {port:?} is missing in the container"))?;
        for &e in members {
            result.ports.insert(e, *at);
        }
    }
    Ok(result)
}

/// Lays out one container (`ROOT` for the top level) from its children. `done` holds the results of the containers below. With
/// the cache of an earlier layout, a container whose signature is the same is not laid out again.
#[allow(clippy::too_many_arguments)]
pub fn layout_container(
    graph: &Graph,
    prep: &Prepared,
    plan: &Plan,
    node_index: &BTreeMap<&str, &Node>,
    container: &str,
    done: &BTreeMap<String, ContainerResult>,
    options: &LayoutOptions,
    previous: Option<&SeparateCache>,
) -> Result<ContainerResult, String> {
    let started = crate::stage_timer_start();
    if prep.simple {
        let empty: Vec<usize> = Vec::new();
        let at_level = prep.at_level.get(container).unwrap_or(&empty);
        let by_layout = |entering: bool| -> Vec<usize> {
            let list: Vec<usize> = prep
                .entering
                .get(container)
                .unwrap_or(&empty)
                .iter()
                .filter(|&&e| !plan.back[e] == entering)
                .chain(
                    prep.leaving
                        .get(container)
                        .unwrap_or(&empty)
                        .iter()
                        .filter(|&&e| plan.back[e] == entering),
                )
                .copied()
                .collect();
            ordered_ports(graph, prep, plan, container, &list, entering)
                .into_iter()
                .flatten()
                .collect()
        };
        let (entering, leaving) = (by_layout(true), by_layout(false));
        let mut result = simple::layout(
            graph, prep, plan, node_index, container, done, options, at_level, &entering, &leaving,
        )?;
        result.nanos = crate::elapsed_nanos(started);
        return Ok(result);
    }
    let built = build_container(
        graph,
        prep,
        plan,
        node_index,
        container,
        done,
        options,
        options.local_toggle,
    )?;
    let kids = &prep.children[container];
    if let Some(hit) = previous
        .and_then(|cache| cache.containers.get(container))
        .filter(|c| c.signature == built.signature)
    {
        let mut result = expand(hit, &built)?;
        result.reused = true;
        result.cached = Some(hit.clone());
        result.nanos = crate::elapsed_nanos(started);
        return Ok(result);
    }
    if options.carry_toggle && built.structure != 0 {
        let carried = previous
            .and_then(|cache| cache.containers.get(container))
            .filter(|c| c.structure == built.structure)
            .and_then(|c| carry::push(c, &built, kids));
        if let Some(mut named) = carried {
            named.geometry = container_geometry(graph, &built, &named, container);
            let mut result = expand(&named, &built)?;
            result.carried = true;
            result.cached = Some(named);
            result.nanos = crate::elapsed_nanos(started);
            return Ok(result);
        }
    }
    let (mut named, mut phases, work) = finish_container(container, kids, &built)?;
    named.geometry = container_geometry(graph, &built, &named, container);
    phases.insert(0, ("build", built.build_nanos));
    let mut result = expand(&named, &built)?;
    result.phases = phases;
    result.work = work;
    if options.local_toggle {
        result.cached = Some(named);
    }
    result.nanos = crate::elapsed_nanos(started);
    Ok(result)
}

/// The route of a leaving edge (it begins inside the frame `(0, 0, w, h)`) cut at the border: the points up to the crossing, the
/// crossing, the side it is on and its place along the side as a fraction.
fn clip(points: &[Point], size: (f64, f64)) -> Option<(Vec<Point>, PortSide, f64)> {
    const EPS: f64 = 1e-6;
    let (w, h) = size;
    let inside = |p: &Point| p.x >= -EPS && p.x <= w + EPS && p.y >= -EPS && p.y <= h + EPS;
    let mut kept: Vec<Point> = vec![points.first()?.clone()];
    if !inside(&kept[0]) {
        return None;
    }
    for pair in points.windows(2) {
        let (a, b) = (&pair[0], &pair[1]);
        if inside(b) {
            kept.push(b.clone());
            continue;
        }
        // The segment leaves the frame between a and b: the first parameter at which it is no longer inside.
        let mut t_exit = 1f64;
        let mut side = PortSide::Right;
        let mut consider =
            |lo: f64, hi: f64, from: f64, to: f64, low_side: PortSide, high_side: PortSide| {
                if to > hi + EPS {
                    let t = (hi - from) / (to - from);
                    if t < t_exit {
                        t_exit = t;
                        side = high_side;
                    }
                } else if to < lo - EPS {
                    let t = (lo - from) / (to - from);
                    if t < t_exit {
                        t_exit = t;
                        side = low_side;
                    }
                }
            };
        consider(0., w, a.x, b.x, PortSide::Left, PortSide::Right);
        consider(0., h, a.y, b.y, PortSide::Top, PortSide::Bottom);
        let at = Point {
            x: a.x + (b.x - a.x) * t_exit,
            y: a.y + (b.y - a.y) * t_exit,
        };
        let offset = match side {
            PortSide::Left | PortSide::Right => at.y / h,
            _ => at.x / w,
        }
        .clamp(0., 1.);
        let at = match side {
            PortSide::Left => Point { x: 0., y: at.y },
            PortSide::Right => Point { x: w, y: at.y },
            PortSide::Top => Point { x: at.x, y: 0. },
            PortSide::Bottom => Point { x: at.x, y: h },
        };
        if kept
            .last()
            .is_none_or(|l| (l.x - at.x).abs() > EPS || (l.y - at.y).abs() > EPS)
        {
            kept.push(at);
        }
        return Some((kept, side, offset));
    }
    None
}

/// A function that runs `layout` for every container of a level and returns the results in the order of `containers`.
/// The runtime gives one on `parallel_map`; the results do not depend on how it runs them.
pub type LevelRunner<'a> = &'a (dyn Fn(
    &[String],
    &(dyn Fn(&String) -> Result<ContainerResult, String> + Sync),
) -> Vec<Result<ContainerResult, String>>
         + Sync);

/// Times of one layout of this kind, in nanoseconds (zero without the benchmark timings), for the drivers.
#[derive(Clone, Debug, Default)]
pub struct Stats {
    pub prepare_nanos: u64,
    pub plan_nanos: u64,
    /// Wall time of every level, innermost first; the last is the root.
    pub level_nanos: Vec<u64>,
    /// The sum of the containers' own times (their work, whatever the runner did).
    pub container_work_nanos: u64,
    pub assemble_nanos: u64,
    pub containers: usize,
    /// The bundles of crossing edges and the edges in them.
    pub bundles: usize,
    pub bundled_edges: usize,
    /// The pairs of edges inside one bundle (the sharing of a trunk the drawing asks for).
    pub bundle_pairs: usize,
    /// The containers taken from the cache of an earlier layout (`localToggle`) and the ones laid out.
    pub reused: usize,
    pub laid_out: usize,
    /// The containers carried (`carry_toggle`): pushed for a child that changed its size, not laid out.
    pub carried: usize,
    /// The plan came from the global order (`plan_global`), not the proxy.
    pub global_plan: bool,
    /// The phases of the root's own layout.
    pub root_phases: Vec<(&'static str, u64)>,
}

/// The whole layout: `Err(reason)` when the option does not apply (the caller lays out as a whole).
/// What differs between the versions of the layout of a container the spike measures.
#[derive(Clone, Copy, Debug, Default)]
pub struct Variant {
    /// Lay out the containers without the layout pipeline (`simple`).
    pub simple: bool,
    /// Hybrid: a container with fewer children than `.0`, or more than `.1` edges across its border per child, is laid out in its
    /// parent's layout (not a unit of its own). `None`: every container is one.
    pub hybrid: Option<(usize, usize)>,
    /// The plan of the ports' order: `Some(true)` the global order (`plan_global`), `Some(false)` the proxy plan per level; `None`
    /// the global order, except with bundled edges and `localToggle` (a plan of the whole view would change with every toggle).
    pub global_plan: Option<bool>,
    /// Round 4, switched off for a measurement: a border node follows its outside neighbour as well (`inside_borders` off).
    pub plain_borders: bool,
    /// Round 4, switched off for a measurement: no port moves onto the line of the route's first leg (`absorb_border_jog`).
    pub keep_jogs: bool,
    /// Round 5, switched off for a measurement: a container's layout decides the order of its children, stand-ins and borders
    /// itself instead of following the global plan's.
    pub plain_order: bool,
}

pub fn compute_with(
    graph: &Graph,
    options: &LayoutOptions,
    run: LevelRunner<'_>,
) -> Result<(Snapshot, Stats), String> {
    compute_with_variant(graph, options, run, Variant::default())
}

/// `compute_with` in one of the versions.
pub fn compute_with_variant(
    graph: &Graph,
    options: &LayoutOptions,
    run: LevelRunner<'_>,
    variant: Variant,
) -> Result<(Snapshot, Stats), String> {
    compute_with_cache(graph, options, run, variant, None)
}

/// `compute_with_variant` that continues an earlier layout: a container whose signature is the one in `previous` (the same
/// children, results of the children, edges and ports) is not laid out again, its result is taken from the cache. The
/// drawing is what a layout without the cache draws. With `localToggle` the snapshot carries the cache of this layout
/// (`Snapshot::separate_cache`).
pub fn compute_with_cache(
    graph: &Graph,
    options: &LayoutOptions,
    run: LevelRunner<'_>,
    variant: Variant,
    previous: Option<&SeparateCache>,
) -> Result<(Snapshot, Stats), String> {
    let mut stats = Stats::default();
    let started = crate::stage_timer_start();
    let mut prep = prepare(graph, options, variant.hybrid)?;
    prep.simple = variant.simple;
    prep.inside_borders = !variant.plain_borders;
    prep.base.inside_borders = prep.inside_borders;
    prep.absorb_jogs = !variant.keep_jogs;
    prep.child_order = !variant.plain_order;
    stats.prepare_nanos = crate::elapsed_nanos(started);
    let started = crate::stage_timer_start();
    let global_wanted = variant
        .global_plan
        .unwrap_or(prep.bundle_at.is_none() && !options.local_toggle);
    let (mut plan, global) = match global_wanted.then(|| plan_global(graph, &prep, options)) {
        Some(Some(p)) => (p, true),
        _ => (plan(&prep), false),
    };
    bundle(&prep, &mut plan);
    stats.bundles = plan.groups.len();
    stats.bundled_edges = plan.groups.iter().map(Vec::len).sum();
    stats.bundle_pairs = plan
        .groups
        .iter()
        .map(|g| g.len() * g.len().saturating_sub(1) / 2)
        .sum();
    stats.global_plan = global;
    stats.plan_nanos = crate::elapsed_nanos(started);
    let node_index: BTreeMap<&str, &Node> =
        graph.nodes.iter().map(|n| (n.id.as_str(), n)).collect();
    let mut done: BTreeMap<String, ContainerResult> = BTreeMap::new();
    let mut cache = SeparateCache::default();
    let mut spent = crate::WorkSpent::default();
    for level in &prep.levels {
        let started = crate::stage_timer_start();
        let results = {
            let done_ref = &done;
            let work = |c: &String| {
                layout_container(
                    graph,
                    &prep,
                    &plan,
                    &node_index,
                    c,
                    done_ref,
                    options,
                    previous,
                )
            };
            run(level, &work)
        };
        for (c, r) in level.iter().zip(results) {
            let mut r = r?;
            // Provisional (#884): one budget for the layout. The containers of a level may have run on any number of threads;
            // their work is added here in the order of the level, so the refusal is the same for any thread count. Each
            // container is also bound by the whole budget on its own (its options carry it), which stops one early.
            if let Some(budget) = options.layout_work_budget {
                spent.add(&r.work);
                if let Some(refusal) = spent.refusal(budget) {
                    return Err(refusal);
                }
            }
            stats.container_work_nanos = stats.container_work_nanos.saturating_add(r.nanos);
            if r.reused {
                stats.reused += 1;
            } else if r.carried {
                stats.carried += 1;
            } else {
                stats.laid_out += 1;
            }
            if c == ROOT {
                stats.root_phases = r.phases.clone();
            }
            if let Some(named) = r.cached.take() {
                cache.containers.insert(c.clone(), named);
            }
            done.insert(c.clone(), r);
        }
        stats.containers += level.len();
        stats.level_nanos.push(crate::elapsed_nanos(started));
    }
    let started = crate::stage_timer_start();
    let mut snapshot = assemble(graph, options, &prep, &plan, &done)?;
    if options.local_toggle {
        snapshot.separate_cache = Some(std::sync::Arc::new(cache));
    }
    stats.assemble_nanos = crate::elapsed_nanos(started);
    Ok((snapshot, stats))
}

/// `compute_with`, one container after the other.
pub fn compute_serial(graph: &Graph, options: &LayoutOptions) -> Result<(Snapshot, Stats), String> {
    compute_with(graph, options, &|items, f| items.iter().map(f).collect())
}

/// The drawing from the containers' results: boxes in the frame of the parent, routes joined across the ports.
fn assemble(
    graph: &Graph,
    options: &LayoutOptions,
    prep: &Prepared,
    plan: &Plan,
    done: &BTreeMap<String, ContainerResult>,
) -> Result<Snapshot, String> {
    let mut boxes: BTreeMap<String, Rect> = BTreeMap::new();
    for r in done.values() {
        for (id, b) in &r.boxes {
            boxes.insert(id.clone(), b.clone());
        }
    }
    // Absolute origin of every container (separate or hybrid): its parent's origin and its box.
    let mut origin: BTreeMap<&str, (f64, f64)> = BTreeMap::new();
    origin.insert(ROOT, (0., 0.));
    let mut pending: Vec<&str> = prep
        .parent
        .values()
        .map(String::as_str)
        .filter(|p| *p != ROOT)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    while !pending.is_empty() {
        let before = pending.len();
        pending.retain(|c| {
            let p = prep.parent[*c].as_str();
            match origin.get(p).copied() {
                Some((px, py)) => {
                    let b = &boxes[*c];
                    origin.insert(c, (px + b.x, py + b.y));
                    false
                }
                None => true,
            }
        });
        if pending.len() == before {
            break;
        }
    }
    // The level of a container is below its parent's: walk the levels from the root down.
    let mut routes = Vec::with_capacity(graph.edges.len());
    for (i, edge) in graph.edges.iter().enumerate() {
        let info = &prep.edges[i];
        let mut points: Vec<Point> = Vec::new();
        let pieces = info
            .source_chain
            .iter()
            .chain(std::iter::once(&info.lca))
            .chain(info.target_chain.iter().rev());
        for container in pieces {
            let piece = done[container.as_str()]
                .routes
                .get(&i)
                .ok_or_else(|| format!("edge {} has no piece in {container}", edge.id))?;
            let (ox, oy) = origin[container.as_str()];
            // A piece runs the way the layout drew the edge; an edge the plan reverses is drawn from its logical target.
            let mut piece: Vec<Point> = piece.clone();
            if plan.back[i] {
                piece.reverse();
            }
            for p in &piece {
                let p = Point {
                    x: p.x + ox,
                    y: p.y + oy,
                };
                match points.last() {
                    Some(last) if (last.x - p.x).abs() < 1e-6 && (last.y - p.y).abs() < 1e-6 => {}
                    _ => points.push(p),
                }
            }
        }
        routes.push(Route::new(edge.id.clone(), points));
    }
    // The containers are nested by construction: the check of every container's own children is the check of the whole (a
    // container reused from the cache brings its earlier result).
    let geometry_issues = if prep.simple {
        arqlet_scene::validate_geometry(graph, &boxes, arqlet_scene::GeometryRules::default())
    } else {
        prep.levels
            .iter()
            .flatten()
            .flat_map(|c| done[c.as_str()].geometry.iter().cloned())
            .collect()
    };
    let mut snapshot = placed_snapshot(
        graph,
        None,
        options,
        boxes,
        routes,
        BTreeMap::new(),
        &BTreeMap::new(),
        geometry_issues,
        Vec::new(),
        &Default::default(),
    );
    finish_routes(&mut snapshot, true);
    for level in prep.levels.iter() {
        for c in level {
            snapshot
                .routing_issues
                .extend(done[c.as_str()].notes.iter().cloned());
        }
    }
    snapshot
        .layout_diagnostics
        .push("separateContainers: every container laid out on its own".into());
    Ok(snapshot)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pt(x: f64, y: f64) -> Point {
        Point { x, y }
    }

    fn jog() -> Vec<Point> {
        vec![pt(10., 50.), pt(100., 50.), pt(100., 30.), pt(200., 30.)]
    }

    #[test]
    fn a_port_moves_onto_the_line_of_the_first_leg() {
        let mut points = jog();
        let at = absorb_border_jog(
            &mut points,
            PortSide::Right,
            (200., 100.),
            &[],
            &[],
            "e",
            &[30.],
        );
        assert_eq!(at, Some(50.));
        assert_eq!(points.last(), Some(&pt(200., 50.)));
        assert!(points.iter().all(|p| (p.y - 50.).abs() < 1e-9));
    }

    #[test]
    fn it_stays_when_a_box_is_in_the_way_or_another_port_is_between() {
        let blocker = Rect {
            x: 120.,
            y: 40.,
            width: 30.,
            height: 20.,
        };
        let mut points = jog();
        assert_eq!(
            absorb_border_jog(
                &mut points,
                PortSide::Right,
                (200., 100.),
                &[&blocker],
                &[],
                "e",
                &[30.]
            ),
            None
        );
        assert_eq!(points, jog());
        assert_eq!(
            absorb_border_jog(
                &mut points,
                PortSide::Right,
                (200., 100.),
                &[],
                &[],
                "e",
                &[30., 40.]
            ),
            None
        );
        // Another route on the new line over the new stretch.
        let other = vec![pt(110., 50.), pt(190., 50.)];
        assert_eq!(
            absorb_border_jog(
                &mut points,
                PortSide::Right,
                (200., 100.),
                &[],
                &[("f", &other)],
                "e",
                &[30.]
            ),
            None
        );
    }

    #[test]
    fn it_works_across_a_horizontal_border_too() {
        // A top border: the flow runs down, the route ends on y = 0.
        let mut points = vec![pt(50., 100.), pt(50., 40.), pt(30., 40.), pt(30., 0.)];
        let at = absorb_border_jog(
            &mut points,
            PortSide::Top,
            (100., 100.),
            &[],
            &[],
            "e",
            &[30.],
        );
        assert_eq!(at, Some(50.));
        assert_eq!(points.last(), Some(&pt(50., 0.)));
    }
}
