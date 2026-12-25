//! Provisional (`localToggle`, ADR 0037): the routes of a view that continues an earlier drawing after a container was opened
//! or closed, without the global plan, growth and construction of a complete layout.
//!
//! In a view that lifts its edges every edge joins two siblings, so an area (a container's children) is self-contained: the
//! inside of the opened container is a layout of its own, and the area above it only grows (`push_grown`: the boxes right of
//! and below a grown child move on by its growth). The same push, read as a map of the plane (every coordinate is moved on by
//! the shift of the nearest edge of a box of the area at or before it), carries the routes of the area along: a map that
//! moves x and y separately and never decreases keeps orthogonal routes orthogonal and every crossing a crossing. A carried
//! route is kept when its ends still meet their ports and it keeps clear of the boxes of its area; the others (the edges at
//! the container, new edges, edges at a box the push cut) are built from the plans' sections around the kept routes, and
//! what the construction cannot build is drawn by the repair. The order of the ports at a border is that of the plans
//! (`resolved_ports` come from the abstract plan's lanes), nothing is ordered again.
use crate::layered_plan::LayeredPlans;
use crate::{absolute_all, constructive, ports, routing_params};
use arqlet_model::StableSort;
use arqlet_model::{Graph, LayoutOptions, Point, Rect, ResolvedPort, Route, Snapshot};
use std::collections::{BTreeMap, BTreeSet};

/// What a local completion did, for the diagnostics and the gate.
pub(crate) struct Counts {
    pub routes: usize,
    /// The routes of the areas the change touched (an area with a new, changed or removed route, or laid out again): the size
    /// of the work a patch is judged against (`localPatch`, ADR 0040).
    pub area_routes: usize,
    pub carried: usize,
    pub constructed: usize,
    pub repaired: usize,
    /// The steps the completion took (router, construction, nudges) and the budget it had.
    pub steps: u64,
    pub budget: u64,
}

/// Provisional (ADR 0037, work budget): the steps a completion may take, relative to the touched areas: `BUDGET_BASE` and
/// `BUDGET_PER_ROUTE` for every route of an area that was moved or has a route to draw. A step is a heap pop or candidate of the
/// router, a cell, a lane transition or a tie candidate looked at again in the lane sweep of the construction, and, for the nudge, `NUDGE_OPS_PER_STEP` of its
/// elementary operations (a point or segment compared or copied) and, for each pair of routes that share a line, `STEPS_PER_SHARED_PAIR` (#1092). The
/// count is of work, not of time: the same input declines at the same point on every machine and for any thread count. A
/// completion over its budget declines with "work budget" and the toggle is laid out in full.
pub(crate) const BUDGET_BASE: u64 = 600_000_000;
pub(crate) const BUDGET_PER_ROUTE: u64 = 50_000;

/// Provisional (ADR 0040, #431): the budget of a patch (`continue_local_patch`) is smaller. It starts lower
/// (`PATCH_BUDGET_BASE`, the per-route share stays) and is capped at a quarter of the estimated cost of laying the whole view out
/// (`arqlet_model::detail::estimate_us` of its boxes and routes, times `PATCH_STEPS_PER_US`), so that one attempt of a patch that
/// declines costs at most about a quarter of the full layout it is declined to. Two things loosen that bound: the floor
/// `PATCH_BUDGET_FLOOR` (2 million steps, about 20 ms) is above a quarter of the estimate for views of a few dozen boxes, so that
/// a small view can still build a few routes, and `localToggleWiden` tries again up to `WIDEN_ATTEMPTS` times, each with a
/// budget of its own, so the worst case is `1 + WIDEN_ATTEMPTS` times the bound. All integers, so the same on every platform. `PATCH_STEPS_PER_US` is the steps a microsecond of the
/// estimate stands for: a step took 7 to 9 ns on the reference host (an Apple M3, `benchmarks/results/local-patch-lp-20261205.md`),
/// 100 per microsecond is the cautious end.
pub(crate) const PATCH_BUDGET_BASE: u64 = 20_000_000;
pub(crate) const PATCH_BUDGET_FLOOR: u64 = 2_000_000;
pub(crate) const PATCH_STEPS_PER_US: u64 = 100;

/// Provisional (#749): new routes times old routes above which an append is not tried.
const APPEND_WORK_LIMIT: usize = 1_500;

/// The steps a patch's completion may take: `touched_routes` is the size of the touched areas, `graph` the view.
pub(crate) fn patch_budget(graph: &Graph, touched_routes: usize) -> u64 {
    budget_of(graph, touched_routes, 4)
}

/// Provisional (#749): the steps an append in place may take: half the estimated cost of laying the view out, not a quarter (the
/// routes of every box that got a port are drawn again, which is more than a patch's few routes), so that an append that
/// does not reach its end is declined for about half a fresh layout's cost at most, and one that does costs less.
pub(crate) fn append_budget(graph: &Graph) -> u64 {
    budget_of(graph, usize::MAX, 2)
}

fn budget_of(graph: &Graph, touched_routes: usize, share: u64) -> u64 {
    let parents: BTreeSet<&str> = graph
        .nodes
        .iter()
        .filter_map(|n| n.parent_id.as_deref())
        .collect();
    let boxes = graph
        .nodes
        .iter()
        .filter(|n| !parents.contains(n.id.as_str()))
        .count() as u64;
    let routes = graph.edges.iter().filter(|e| e.target.is_some()).count() as u64;
    let cap = (arqlet_model::detail::estimate_us(boxes, routes) / share)
        .saturating_mul(PATCH_STEPS_PER_US)
        .max(PATCH_BUDGET_FLOOR);
    PATCH_BUDGET_BASE
        .saturating_add(BUDGET_PER_ROUTE.saturating_mul(touched_routes as u64))
        .min(cap)
}

thread_local! {
    /// Test hook (`set_total_override`): the total of the next completions of this thread, in place of the formula.
    static TOTAL_OVERRIDE: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

/// Sets (or, with `None`, clears) the budget total of the completions on this thread. For tests only (hidden, provisional):
/// the real total follows from the touched routes.
pub(crate) fn set_total_override(total: Option<u64>) {
    TOTAL_OVERRIDE.with(|c| c.set(total));
}

/// What the nudge did, in elementary operations (a point or segment compared, copied or looked up), and the most it may do
/// (#1092): the nudge charges the budget per candidate check, not per call. `NUDGE_OPS_PER_STEP` operations are one step of the
/// budget (the steps stand for about 8 ns each).
pub(crate) struct Work {
    done: std::cell::Cell<u64>,
    cap: u64,
}

/// Provisional (#1092): the operations of the nudge that stand for one step of the budget. Measured on the reference host (an
/// Apple M3, `benchmarks/results/nudge-budget-1092-20261223.md`): an operation takes 0.55 to 0.57 ns, 14 of them 7.7 to 8 ns.
pub(crate) const NUDGE_OPS_PER_STEP: u64 = 14;

/// Provisional (#1092): steps charged per pair of routes that share a line, found by `pairs_of` (the sweep, two string clones
/// and an insert into a set of pairs): 140 ns at a few thousand pairs, 210 ns at six million on the reference host, 26 steps are 208 ns.
const STEPS_PER_SHARED_PAIR: u64 = 26;

impl Work {
    pub(crate) fn new(cap_in_steps: u64) -> Self {
        Work {
            done: std::cell::Cell::new(0),
            cap: cap_in_steps.saturating_mul(NUDGE_OPS_PER_STEP),
        }
    }

    fn add(&self, ops: u64) {
        self.done.set(self.done.get().saturating_add(ops));
    }

    /// The cap is passed: the nudge stops looking (and fails), the budget declines the completion.
    fn over(&self) -> bool {
        self.done.get() > self.cap
    }

    /// The steps the operations stand for, at least one.
    fn steps(&self) -> u64 {
        (self.done.get() / NUDGE_OPS_PER_STEP).max(1)
    }
}

/// The steps taken since the completion began, against its budget.
struct Budget {
    total: u64,
    router_base: u64,
    construction_base: u64,
    nudges: std::cell::Cell<u64>,
}

impl Budget {
    fn new(total: u64, search: &arqlet_routing::channel::SearchCounters) -> Self {
        Budget {
            total,
            router_base: search.router_steps(),
            construction_base: search.construction.steps(),
            nudges: std::cell::Cell::new(0),
        }
    }

    /// Charges the nudge's work (steps).
    fn charge(&self, steps: u64) {
        self.nudges.set(self.nudges.get().saturating_add(steps));
    }

    fn used(&self, search: &arqlet_routing::channel::SearchCounters) -> u64 {
        search
            .router_steps()
            .saturating_sub(self.router_base)
            .saturating_add(
                search
                    .construction
                    .steps()
                    .saturating_sub(self.construction_base),
            )
            .saturating_add(self.nudges.get())
    }

    fn remaining(&self, search: &arqlet_routing::channel::SearchCounters) -> u64 {
        self.total.saturating_sub(self.used(search))
    }

    /// Gives the router what is left of the budget (it stops by itself when that is gone).
    fn arm_router(&self, search: &mut arqlet_routing::channel::SearchCounters) {
        search.step_limit = Some(search.router_steps().saturating_add(self.remaining(search)));
    }

    /// Declines when the budget is gone or a search was refused for it.
    fn check(&self, search: &arqlet_routing::channel::SearchCounters) -> Result<(), String> {
        if search.construction.exhausted || search.over_limit() || self.used(search) > self.total {
            Err(format!(
                "work budget: {} steps of {} taken",
                self.used(search),
                self.total
            ) + &format!(
                " (router {}, construction {}, nudges {})",
                search.router_steps().saturating_sub(self.router_base),
                search
                    .construction
                    .steps()
                    .saturating_sub(self.construction_base),
                self.nudges.get()
            ))
        } else {
            Ok(())
        }
    }
}

const EPS: f64 = 1e-6;

/// How often a declined toggle is tried again after widening (`localToggleWiden`).
pub(crate) const WIDEN_ATTEMPTS: usize = 3;

/// Up to this many edges of a toggle, besides the new ones, are built from the plans' sections instead of repaired.
const CONSTRUCT_AT_MOST: usize = 24;

/// With `localToggleWiden`: at most this many routes that run through a box are built again from the plans (and the toggle is
/// tried again after widening only for so few): the construction around the carried routes costs seconds to minutes per
/// long route in a large view (12k: 33 routes took more than 20 minutes), more than the full layout.
const REBUILD_AT_MOST: usize = 12;

/// The shift of a coordinate by a push: the samples (old coordinate, shift of that edge), sorted.
#[derive(Default)]
struct Shift {
    x: Vec<(f64, f64)>,
    y: Vec<(f64, f64)>,
    /// Where the map folds (a box closed up: the shift falls by `d` at `c`, so the coordinates in `c - d .. c` would map
    /// across those of `c ..`): a route with a bend there is not carried.
    fold_x: Vec<(f64, f64)>,
    fold_y: Vec<(f64, f64)>,
    /// A box of the area got smaller (a container closed): only then are folds looked at. A push that grows a box folds the
    /// map around boxes it did not move too, and routes there were kept (they are checked against the boxes).
    closing: bool,
}

impl Shift {
    fn at(samples: &[(f64, f64)], v: f64) -> f64 {
        // The last sample at or before `v` (a later one wins a tie: a right edge before a left edge at the same place).
        let n = samples.partition_point(|(c, _)| *c <= v + EPS);
        if n == 0 {
            0.
        } else {
            samples[n - 1].1
        }
    }
    fn map(&self, p: &Point) -> Point {
        Point {
            x: p.x + Self::at(&self.x, p.x),
            y: p.y + Self::at(&self.y, p.y),
        }
    }
    fn folded(&self, p: &Point) -> bool {
        self.closing
            && (self
                .fold_x
                .iter()
                .any(|(lo, hi)| p.x >= *lo - EPS && p.x < *hi - EPS)
                || self
                    .fold_y
                    .iter()
                    .any(|(lo, hi)| p.y >= *lo - EPS && p.y < *hi - EPS))
    }
    fn is_identity(&self) -> bool {
        self.x.iter().chain(&self.y).all(|(_, s)| s.abs() < EPS)
    }
}

fn samples_of(old: &Rect, new: &Rect, out: &mut Shift) {
    if new.width < old.width - EPS || new.height < old.height - EPS {
        out.closing = true;
    }
    out.x.push((old.x, new.x - old.x));
    out.x
        .push((old.x + old.width, (new.x + new.width) - (old.x + old.width)));
    out.y.push((old.y, new.y - old.y));
    out.y.push((
        old.y + old.height,
        (new.y + new.height) - (old.y + old.height),
    ));
}

fn sorted(mut shift: Shift) -> Shift {
    let by = |a: &(f64, f64), b: &(f64, f64)| a.0.total_cmp(&b.0);
    shift.x.stable_sort_by(by);
    shift.y.stable_sort_by(by);
    let folds = |samples: &[(f64, f64)]| -> Vec<(f64, f64)> {
        samples
            .windows(2)
            .filter(|w| w[0].1 - w[1].1 > EPS)
            .map(|w| (w[1].0 - (w[0].1 - w[1].1), w[1].0))
            .collect()
    };
    shift.fold_x = folds(&shift.x);
    shift.fold_y = folds(&shift.y);
    shift
}

pub(crate) fn near(a: &Point, b: &Point) -> bool {
    (a.x - b.x).abs() < EPS && (a.y - b.y).abs() < EPS
}

/// The route's start moved to `q`: the first stub keeps its direction and the bend after it follows. `false` when the route
/// has no bend to take the jog (a straight line), or the stub would turn round.
pub(crate) fn attach(points: &mut [Point], q: &Point) -> bool {
    if near(&points[0], q) {
        return true;
    }
    if points.len() < 3 {
        return false;
    }
    let (p0, p1) = (points[0].clone(), points[1].clone());
    if (p0.y - p1.y).abs() < EPS && (p0.x - p1.x).abs() >= EPS {
        // A horizontal stub: the bend moves to the port's height; the next segment is vertical and only changes its length.
        if (p1.x - q.x) * (p1.x - p0.x) <= 0. || (points[2].x - p1.x).abs() >= EPS {
            return false;
        }
        points[0] = q.clone();
        points[1] = Point { x: p1.x, y: q.y };
        true
    } else if (p0.x - p1.x).abs() < EPS && (p0.y - p1.y).abs() >= EPS {
        if (p1.y - q.y) * (p1.y - p0.y) <= 0. || (points[2].y - p1.y).abs() >= EPS {
            return false;
        }
        points[0] = q.clone();
        points[1] = Point { x: q.x, y: p1.y };
        true
    } else {
        false
    }
}

/// `attach` for the end of the route.
pub(crate) fn attach_end(points: &mut [Point], q: &Point) -> bool {
    let mut reversed: Vec<Point> = points.iter().rev().cloned().collect();
    let done = attach(&mut reversed, q);
    for (slot, p) in points.iter_mut().zip(reversed.into_iter().rev()) {
        *slot = p;
    }
    done
}

/// The nodes whose ports have to be resolved again: new ones, ones whose box changed its size, and ones whose edges changed
/// (the opened container and its children). The graph of those, their neighbours and the containers above them, with the edges
/// at them: resolving its ports gives the ports of the changed nodes without resolving the rest of a large view.
/// The areas (a container's children, `None` for the root) that were laid out again, not pushed: one holds a node the earlier
/// drawing did not have (the children of an opened container, a node a patch added) or one that came from another container.
/// Their boxes are not the earlier ones moved by a push, so nothing of them is carried along.
fn rebuilt_areas<'a>(
    graph: &'a Graph,
    previous: &Snapshot,
    in_place: bool,
) -> BTreeSet<Option<&'a str>> {
    let before: BTreeMap<&str, Option<&str>> = previous
        .graph
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n.parent_id.as_deref()))
        .collect();
    graph
        .nodes
        .iter()
        .filter(|n| before.get(n.id.as_str()) != Some(&n.parent_id.as_deref()))
        // In place no box of the drawing moves (#749): an area that gained nodes beside the old ones keeps the routes between
        // them; only an area that is new itself, or that got a node from another container, is laid out again.
        .filter(|n| {
            !in_place
                || before.contains_key(n.id.as_str())
                || n.parent_id
                    .as_deref()
                    .is_some_and(|p| !before.contains_key(p))
        })
        .map(|n| n.parent_id.as_deref())
        .collect()
}

pub(crate) fn changed_nodes(
    graph: &Graph,
    previous: &Snapshot,
    boxes: &BTreeMap<String, Rect>,
) -> BTreeSet<String> {
    let rebuilt = rebuilt_areas(graph, previous, false);
    let ends = |g: &Graph| {
        let mut by: BTreeMap<String, Vec<(String, bool)>> = BTreeMap::new();
        for e in g.edges.iter() {
            if let Some(t) = e.target.as_deref() {
                by.entry(e.source.clone())
                    .or_default()
                    .push((e.id.clone(), true));
                by.entry(t.to_string())
                    .or_default()
                    .push((e.id.clone(), false));
            }
        }
        for v in by.values_mut() {
            v.stable_sort();
        }
        by
    };
    let (was, is) = (ends(&previous.graph), ends(graph));
    graph
        .nodes
        .iter()
        .filter(|n| {
            let same_box = match (previous.boxes.get(&n.id), boxes.get(&n.id)) {
                (Some(a), Some(b)) => {
                    (a.width - b.width).abs() <= EPS && (a.height - b.height).abs() <= EPS
                }
                _ => false,
            };
            !same_box
                || was.get(&n.id) != is.get(&n.id)
                // The ports of the children of an area laid out again are resolved again (the plan's sides may differ).
                || rebuilt.contains(&n.parent_id.as_deref())
        })
        .map(|n| n.id.clone())
        .collect()
}

/// The graph `changed_nodes` describes, for the port resolution.
pub(crate) fn reduced_graph(graph: &Graph, changed: &BTreeSet<String>) -> Graph {
    let mut keep: BTreeSet<&str> = changed.iter().map(String::as_str).collect();
    let edges: Vec<arqlet_model::Edge> = graph
        .edges
        .iter()
        .filter(|e| {
            e.target.is_some()
                && (changed.contains(&e.source)
                    || e.target.as_deref().is_some_and(|t| changed.contains(t)))
        })
        .cloned()
        .collect();
    for e in &edges {
        keep.insert(e.source.as_str());
        if let Some(t) = e.target.as_deref() {
            keep.insert(t);
        }
    }
    let parent: BTreeMap<&str, Option<&str>> = graph
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n.parent_id.as_deref()))
        .collect();
    let mut up: Vec<&str> = keep.iter().copied().collect();
    while let Some(id) = up.pop() {
        if let Some(Some(p)) = parent.get(id) {
            if keep.insert(p) {
                up.push(p);
            }
        }
    }
    let nodes: Vec<arqlet_model::Node> = graph
        .nodes
        .iter()
        .filter(|n| keep.contains(n.id.as_str()))
        .cloned()
        .collect();
    let mut sub = graph.shell();
    sub.nodes = nodes.into();
    sub.edges = edges.into();
    sub
}

/// The ports of the drawing: a node whose box kept its size and its edges keeps the ports of the earlier drawing, moved with
/// the box (its routes end there); the others take the resolved ones (the ports of the opened container and of new nodes).
fn kept_ports(
    graph: &Graph,
    earlier: &Snapshot,
    fresh: &[ResolvedPort],
    changed: &BTreeSet<String>,
    old: &BTreeMap<String, Rect>,
    new: &BTreeMap<String, Rect>,
) -> Result<Vec<ResolvedPort>, String> {
    let before: BTreeMap<(&str, &str), &ResolvedPort> = earlier
        .resolved_ports
        .iter()
        .map(|p| ((p.edge_id.as_str(), p.endpoint.as_str()), p))
        .collect();
    let now: BTreeMap<(&str, &str), &ResolvedPort> = fresh
        .iter()
        .map(|p| ((p.edge_id.as_str(), p.endpoint.as_str()), p))
        .collect();
    let mut out = Vec::new();
    for e in graph.edges.iter() {
        let Some(t) = e.target.as_deref() else {
            continue;
        };
        for (endpoint, node) in [("source", e.source.as_str()), ("target", t)] {
            let port = if changed.contains(node) {
                (*now
                    .get(&(e.id.as_str(), endpoint))
                    .ok_or_else(|| format!("no resolved port for {}", e.id))?)
                .clone()
            } else {
                let o = before
                    .get(&(e.id.as_str(), endpoint))
                    .ok_or_else(|| format!("no earlier port for {}", e.id))?;
                let (a, b) = (
                    old.get(node).ok_or("a node without an earlier box")?,
                    new.get(node).ok_or("a node without a box")?,
                );
                ResolvedPort {
                    position: Point {
                        x: o.position.x + (b.x - a.x),
                        y: o.position.y + (b.y - a.y),
                    },
                    ..(*o).clone()
                }
            };
            out.push(port);
        }
    }
    Ok(out)
}

/// Whether the view is one this completion handles: every edge joins two siblings (lifted edges), and nothing needs the
/// global pass (bundles, buses, hubs, straight edges, pins).
pub(crate) fn applies(
    graph: &Graph,
    previous: &Snapshot,
    options: &LayoutOptions,
    across: bool,
) -> Result<(), String> {
    let parent: BTreeMap<&str, Option<&str>> = graph
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n.parent_id.as_deref()))
        .collect();
    if options.fixed_blocks
        || options.bundling != arqlet_model::Bundling::None
        || (!options.pins.is_empty() || !options.focus_places.is_empty())
        || !options.layer_hints.is_empty()
        || !graph.buses.is_empty()
        || options.trunks != arqlet_model::Trunks::Off
        || (!(across && options.patch_with_ports)
            && (!graph.ports.is_empty() || !graph.edge_ports.is_empty()))
        || !previous.straight_edges.is_empty()
        || !previous.hub_refs.is_empty()
        || !previous.bus_lines.is_empty()
        || previous.routes.iter().any(|r| r.bundle_of.is_some())
    {
        return Err("pins, bundles, buses, hubs or straight edges".into());
    }
    if previous.routes.is_empty() && !previous.graph.edges.is_empty() {
        return Err("earlier drawing without routes".into());
    }
    for e in &graph.edges {
        let Some(target) = e.target.as_deref() else {
            continue;
        };
        match (parent.get(e.source.as_str()), parent.get(target)) {
            (Some(a), Some(b)) if a == b => {}
            // Provisional (`localPatch`, ADR 0040 step 4): in place (no box moves) an edge may join nodes of different
            // containers; its route runs in the areas on the path between them.
            (Some(_), Some(_)) if across => {}
            _ => return Err("an edge between nodes of different containers".into()),
        }
    }
    Ok(())
}

/// The routes of `graph` laid out on `input.boxes` (placed, with `input.resolved_ports`) after `previous`. `Err` says why the
/// drawing was not continued locally (the caller lays the view out as before).
pub(crate) fn complete(
    graph: &Graph,
    previous: &Snapshot,
    input: &Snapshot,
    changed: &BTreeSet<String>,
    plans: &LayeredPlans,
    options: &LayoutOptions,
    search: &mut arqlet_routing::channel::SearchCounters,
    hint: &mut Vec<String>,
    in_place: bool,
) -> Result<(Snapshot, Counts), String> {
    // The limits are the completion's own: a retry after widening starts with a new budget, and what runs after it does not
    // inherit the limit.
    search.construction.exhausted = false;
    let result = complete_within(
        graph, previous, input, changed, plans, options, search, hint, in_place,
    );
    search.step_limit = None;
    result
}

#[allow(clippy::too_many_arguments)]
fn complete_within(
    graph: &Graph,
    previous: &Snapshot,
    input: &Snapshot,
    changed: &BTreeSet<String>,
    plans: &LayeredPlans,
    options: &LayoutOptions,
    search: &mut arqlet_routing::channel::SearchCounters,
    hint: &mut Vec<String>,
    in_place: bool,
) -> Result<(Snapshot, Counts), String> {
    applies(graph, previous, options, in_place)?;
    // The shortcut below (a route that is as it was keeps its clearance) holds only because no box moves in place.
    debug_assert!(
        !in_place
            || input
                .boxes
                .iter()
                .all(|(id, b)| previous.boxes.get(id).is_none_or(|p| p == b)),
        "in place, no box moves"
    );
    // Every area with children needs a plan: the construction builds from the plans' sections.
    let parents: BTreeSet<&str> = graph
        .nodes
        .iter()
        .filter_map(|n| n.parent_id.as_deref())
        .collect();
    let has_children_at_root = graph.nodes.iter().any(|n| n.parent_id.is_none());
    if (has_children_at_root && !plans.contains_key("<root>"))
        || parents.iter().any(|p| !plans.contains_key(*p))
    {
        return Err("an area without a layered plan".into());
    }
    let new = absolute_all(graph, &input.boxes);
    let old = absolute_all(&previous.graph, &previous.boxes);
    // The shift of each area, from the boxes of its children and its own.
    let mut shifts: BTreeMap<Option<&str>, Shift> = BTreeMap::new();
    for n in &graph.nodes {
        let (Some(o), Some(m)) = (old.get(&n.id), new.get(&n.id)) else {
            continue;
        };
        let area = n.parent_id.as_deref();
        samples_of(o, m, shifts.entry(area).or_default());
        // The area's own box bounds what lies inside it on every side.
        if parents.contains(n.id.as_str()) {
            samples_of(o, m, shifts.entry(Some(n.id.as_str())).or_default());
        }
    }
    let shifts: BTreeMap<Option<&str>, Shift> =
        shifts.into_iter().map(|(k, v)| (k, sorted(v))).collect();
    let parent_of: BTreeMap<&str, Option<&str>> = graph
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n.parent_id.as_deref()))
        .collect();
    let mut siblings: BTreeMap<Option<&str>, Vec<(&str, &Rect)>> = BTreeMap::new();
    for n in &graph.nodes {
        if let Some(r) = new.get(&n.id) {
            siblings
                .entry(n.parent_id.as_deref())
                .or_default()
                .push((n.id.as_str(), r));
        }
    }
    // The areas an edge's route runs in: its home (the lowest area that holds both ends) first, then the areas below it on the
    // way to each end. One area for an edge between siblings (always, but in place).
    let edge_path: BTreeMap<&str, Vec<Option<&str>>> = graph
        .edges
        .iter()
        .filter_map(|e| {
            let t = e.target.as_deref()?;
            Some((e.id.as_str(), path_of(&parent_of, e.source.as_str(), t)))
        })
        .collect();
    let ancestors = |id: &str| -> Vec<&str> {
        let mut out = Vec::new();
        let mut at = parent_of.get(id).copied().flatten();
        while let Some(a) = at {
            out.push(a);
            at = parent_of.get(a).copied().flatten();
        }
        out
    };
    // The boxes a route of the edge must keep clear of: those of the areas on its path, but the containers it runs inside
    // (the ancestors of its ends). The edge's own ends are among them.
    let along = |edge: &arqlet_model::Edge| -> std::borrow::Cow<[(&str, &Rect)]> {
        let none: &[Option<&str>] = &[];
        let path = edge_path.get(edge.id.as_str()).map_or(none, |p| &p[..]);
        if path.len() <= 1 {
            let area = path.first().copied().flatten();
            return std::borrow::Cow::Borrowed(siblings.get(&area).map(|v| &v[..]).unwrap_or(&[]));
        }
        let mut inside: BTreeSet<&str> = ancestors(edge.source.as_str()).into_iter().collect();
        if let Some(t) = edge.target.as_deref() {
            inside.extend(ancestors(t));
        }
        let mut out: Vec<(&str, &Rect)> = Vec::new();
        for area in path {
            for item in siblings.get(area).map(|v| &v[..]).unwrap_or(&[]) {
                if !inside.contains(item.0) {
                    out.push(*item);
                }
            }
        }
        std::borrow::Cow::Owned(out)
    };
    let before: BTreeMap<&str, &Route> =
        previous.routes.iter().map(|r| (r.id.as_str(), r)).collect();
    let before_edges: BTreeMap<&str, (&str, Option<&str>)> = previous
        .graph
        .edges
        .iter()
        .map(|e| (e.id.as_str(), (e.source.as_str(), e.target.as_deref())))
        .collect();
    let rebuilt = rebuilt_areas(graph, previous, in_place);
    let ports_in = kept_ports(graph, previous, &input.resolved_ports, changed, &old, &new)?;
    let ends = ports::PortEnds::new(&ports_in);
    let margin = crate::NODE_MARGIN;
    let mut kept: Vec<Route> = Vec::new();
    let mut affected: BTreeSet<String> = BTreeSet::new();
    let mut routed = 0usize;
    for edge in &graph.edges {
        let Some(target) = edge.target.as_deref() else {
            continue;
        };
        routed += 1;
        let carried = (|| {
            let (s, t) = *before_edges.get(edge.id.as_str())?;
            if s != edge.source || t != Some(target) {
                return None;
            }
            let route = before.get(edge.id.as_str())?;
            let path = edge_path.get(edge.id.as_str())?;
            let area = path[0];
            if path.iter().any(|a| rebuilt.contains(a)) {
                return None;
            }
            let across = path.len() > 1;
            // A route that runs in several areas is carried only where none of them moved (a push is a map of one area).
            if across
                && path
                    .iter()
                    .any(|a| shifts.get(a).is_some_and(|shift| !shift.is_identity()))
            {
                return None;
            }
            let points: Vec<Point> = match shifts.get(&area) {
                Some(shift) if !shift.is_identity() => {
                    // The bends between the end stubs (which are attached to the ports anyway) must not lie where the map folds.
                    let n = route.points.len();
                    if n > 4 && route.points[2..n - 2].iter().any(|p| shift.folded(p)) {
                        return None;
                    }
                    route.points.iter().map(|p| shift.map(p)).collect()
                }
                _ => route.points.clone(),
            };
            let source = ends.get(&edge.id, "source")?;
            let end = ends.get(&edge.id, "target")?;
            let mut points = points;
            if points.len() < 2 || !attach(&mut points, &source.position) {
                return None;
            }
            if !attach_end(&mut points, &end.position) {
                return None;
            }
            points.dedup_by(|a, b| near(a, b));
            if points
                .windows(2)
                .any(|p| (p[0].x - p[1].x).abs() > EPS && (p[0].y - p[1].y).abs() > EPS)
            {
                return None;
            }
            let candidate = Route {
                points,
                ..(*route).clone()
            };
            // In place no box moved (asserted at the top of `complete_within`): a route that is as it was is as clear as it was.
            if in_place
                && candidate.points.len() == route.points.len()
                && candidate
                    .points
                    .iter()
                    .zip(route.points.iter())
                    .all(|(a, b)| near(a, b))
            {
                return Some(candidate);
            }
            // Clear of every box of the area, but its own ends.
            let (mut lo_x, mut lo_y, mut hi_x, mut hi_y) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
            for p in &candidate.points {
                lo_x = lo_x.min(p.x);
                hi_x = hi_x.max(p.x);
                lo_y = lo_y.min(p.y);
                hi_y = hi_y.max(p.y);
            }
            for (id, r) in along(edge).iter() {
                if *id == edge.source || *id == target {
                    continue;
                }
                if r.x - margin > hi_x
                    || r.x + r.width + margin < lo_x
                    || r.y - margin > hi_y
                    || r.y + r.height + margin < lo_y
                {
                    continue;
                }
                if arqlet_routing::hits(
                    &candidate,
                    &Rect {
                        x: r.x - margin,
                        y: r.y - margin,
                        width: r.width + 2. * margin,
                        height: r.height + 2. * margin,
                    },
                ) {
                    return None;
                }
            }
            Some(candidate)
        })();
        match carried {
            Some(route) => kept.push(route),
            None => {
                affected.insert(edge.id.clone());
            }
        }
    }
    // The areas whose routes were moved by a push: carried routes there can run onto each other where the map is not one to one
    // (it folds around boxes the push did not move), so the carried routes of such an area are looked at together, and of
    // two that share a line the later edge is drawn again with the others fixed.
    let edge_area: BTreeMap<&str, Option<&str>> =
        edge_path.iter().map(|(id, p)| (*id, p[0])).collect();
    let edge_of_id: BTreeMap<&str, &arqlet_model::Edge> =
        graph.edges.iter().map(|e| (e.id.as_str(), e)).collect();
    // In place only the routes between siblings that the plans know (the edge is as it was) are built from the plans' sections:
    // a new or re-ended edge is not in them (they are those of the drawing before), and for an edge across containers the
    // construction around thousands of fixed routes took 46 million steps where the router took tens of thousands
    // (benchmarks/results/local-patch-plain-20261207.md). The others go to the router, which draws around the routes that stay.
    let in_plans = |ids: &BTreeSet<String>| -> BTreeSet<String> {
        if !in_place {
            return ids.clone();
        }
        ids.iter()
            .filter(|id| {
                edge_path.get(id.as_str()).is_some_and(|p| p.len() == 1)
                    && before_edges.get(id.as_str()).is_some_and(|(s, t)| {
                        edge_of_id
                            .get(id.as_str())
                            .is_some_and(|e| e.source == *s && e.target.as_deref() == *t)
                    })
            })
            .cloned()
            .collect()
    };
    let moved: BTreeSet<Option<&str>> = shifts
        .iter()
        .filter(|(_, shift)| !shift.is_identity())
        .map(|(area, _)| *area)
        .collect();
    {
        let candidates: Vec<&Route> = kept
            .iter()
            .filter(|r| moved.contains(&edge_area[r.id.as_str()]))
            .collect();
        let mut demoted: BTreeSet<String> = BTreeSet::new();
        for (_, j) in shared_pairs(&candidates) {
            demoted.insert(candidates[j].id.clone());
        }
        if !demoted.is_empty() {
            kept.retain(|r| !demoted.contains(&r.id));
            affected.extend(demoted);
        }
    }
    let carried = kept.len();
    // The size of the work: the routes of every area with a route to build, and of the areas laid out again.
    let area_routes = {
        let mut areas: BTreeSet<Option<&str>> = rebuilt.clone();
        // A route across containers runs in every area of its path: those are the areas it touches.
        for id in affected.iter() {
            match edge_path.get(id.as_str()) {
                Some(path) => areas.extend(path.iter().copied()),
                None => areas.extend(edge_area.get(id.as_str()).copied()),
            }
        }
        edge_area.values().filter(|a| areas.contains(a)).count()
    };
    // The work budget: relative to the routes of the touched areas (moved, or with a route to draw).
    let budget = {
        let areas: BTreeSet<Option<&str>> = moved
            .iter()
            .copied()
            .chain(
                affected
                    .iter()
                    .filter_map(|id| edge_area.get(id.as_str()).copied()),
            )
            .collect();
        let touched_routes = edge_area.values().filter(|a| areas.contains(*a)).count();
        Budget::new(
            TOTAL_OVERRIDE
                .with(std::cell::Cell::get)
                .unwrap_or_else(|| {
                    if options.continue_local_patch && options.routing_track_separation && in_place
                    {
                        append_budget(graph)
                    } else if options.continue_local_patch {
                        patch_budget(graph, touched_routes)
                    } else {
                        BUDGET_BASE
                            .saturating_add(BUDGET_PER_ROUTE.saturating_mul(touched_routes as u64))
                    }
                }),
            search,
        )
    };
    // The routes that are new or changed: built, repaired, or drawn again below.
    let mut fresh_ids: BTreeSet<String> = affected.clone();
    // The rest: built from the plans' sections around the kept routes, then repaired.
    let mut ports_now: Vec<ResolvedPort> = ports_in;
    let mut built_routes: Vec<Route> = Vec::new();
    let mut constructed = 0;
    let mut repaired = 0;
    let mut repaired_ids: BTreeSet<String> = BTreeSet::new();
    if !affected.is_empty() {
        // Edges without an earlier route (the inside of an opened container) are built from the plans' sections; an edge whose
        // carried route failed goes to the repair (the sections' tracks are taken by the routes kept around it).
        // Few such edges are built too (their search costs little and draws fewer crossings than the repair); many are not
        // (each search around the kept routes costs about 1 ms, benchmarks/results/toggle-local-20261203.md).
        let few = affected.len() <= CONSTRUCT_AT_MOST;
        let brand_new: BTreeSet<String> = affected
            .iter()
            .filter(|id| few || !before.contains_key(id.as_str()))
            .cloned()
            .collect();
        let brand_new = in_plans(&brand_new);
        built_routes = build_subset(
            graph,
            &new,
            &mut ports_now,
            options,
            plans,
            &brand_new,
            &kept,
            search,
            &budget,
        );
        budget.check(search)?;
        for route in &built_routes {
            affected.remove(&route.id);
        }
        constructed = built_routes.len();
        if !affected.is_empty() {
            let seeds: Vec<Route> = crate::route_from_ports(graph, &new, &ports_now, options)
                .into_iter()
                .filter(|r| affected.contains(&r.id))
                .collect();
            repaired = seeds.len();
            repaired_ids.extend(seeds.iter().map(|r| r.id.clone()));
            let fixed: Vec<Route> = kept.iter().chain(built_routes.iter()).cloned().collect();
            budget.arm_router(search);
            let drawn = arqlet_routing::repair_subset_counted(
                graph,
                &new,
                &seeds,
                &fixed,
                &affected,
                routing_params(options),
                search,
            );
            budget.check(search)?;
            built_routes.extend(drawn.into_iter().filter(|r| affected.contains(&r.id)));
        }
    }
    let mut by_id: BTreeMap<String, Route> = BTreeMap::new();
    for route in kept.into_iter().chain(built_routes) {
        by_id.insert(route.id.clone(), route);
    }
    let mut routes = Vec::with_capacity(routed);
    for edge in &graph.edges {
        if edge.target.is_some() {
            routes.push(
                by_id
                    .remove(&edge.id)
                    .ok_or_else(|| format!("no route for edge {}", edge.id))?,
            );
        }
    }
    // A route that does not leave its box where its port is (a channel of the plan that now lies inside a box that grew) is
    // drawn again by the repair; it is declined only when that does not help either.
    let ends_now = ports::PortEnds::new(&ports_now);
    let failing: BTreeSet<String> = routes
        .iter()
        .filter(
            |r| match (ends_now.get(&r.id, "source"), ends_now.get(&r.id, "target")) {
                (Some(s), Some(t)) => check_ends(r, s, t, &new).is_err(),
                _ => false,
            },
        )
        .map(|r| r.id.clone())
        .collect();
    if !failing.is_empty() {
        let seeds: Vec<Route> = crate::route_from_ports(graph, &new, &ports_now, options)
            .into_iter()
            .filter(|r| failing.contains(&r.id))
            .collect();
        let others: Vec<Route> = routes
            .iter()
            .filter(|r| !failing.contains(&r.id))
            .cloned()
            .collect();
        budget.arm_router(search);
        let drawn = arqlet_routing::repair_subset_counted(
            graph,
            &new,
            &seeds,
            &others,
            &failing,
            routing_params(options),
            search,
        );
        budget.check(search)?;
        let mut by_id: BTreeMap<String, Route> =
            drawn.into_iter().map(|r| (r.id.clone(), r)).collect();
        for route in routes.iter_mut() {
            if let Some(better) = by_id.remove(&route.id) {
                *route = better;
            }
        }
        repaired += failing.len();
        repaired_ids.extend(failing.iter().cloned());
        fresh_ids.extend(failing.iter().cloned());
    }
    // `localToggleWiden`: a drawn route that runs through a box of its area (the router found no way and left the seed) is
    // built from the plans' sections around the other routes instead; what the construction cannot build stays.
    if options.local_toggle_widen {
        let edge_by: BTreeMap<&str, &arqlet_model::Edge> =
            graph.edges.iter().map(|e| (e.id.as_str(), e)).collect();
        let through: BTreeSet<String> = routes
            .iter()
            .filter(|r| fresh_ids.contains(&r.id))
            .filter(|r| {
                edge_by
                    .get(r.id.as_str())
                    .is_some_and(|e| runs_through(r, &along(e)).is_some())
            })
            .map(|r| r.id.clone())
            .collect();
        if !through.is_empty() && through.len() <= REBUILD_AT_MOST {
            let fixed: Vec<Route> = routes
                .iter()
                .filter(|r| !through.contains(&r.id))
                .cloned()
                .collect();
            let built = build_subset(
                graph,
                &new,
                &mut ports_now,
                options,
                plans,
                &in_plans(&through),
                &fixed,
                search,
                &budget,
            );
            budget.check(search)?;
            // A route repaired before and built now counts once, as constructed.
            let again = built.iter().filter(|r| repaired_ids.remove(&r.id)).count();
            repaired = repaired.saturating_sub(again);
            constructed += built.len();
            let mut by_id: BTreeMap<String, Route> =
                built.into_iter().map(|r| (r.id.clone(), r)).collect();
            for route in routes.iter_mut() {
                if let Some(better) = by_id.remove(&route.id) {
                    *route = better;
                }
            }
        }
    }
    // No new shared line: the routes of every area that was moved or has a new route share no line segment that the drawing
    // before did not have already. New routes that share one (a seed drawn by the repair takes the middle track whoever
    // holds it) are built again with the others fixed, then the carried routes they share with too; what is left declines.
    {
        let touched: BTreeSet<Option<&str>> = moved
            .iter()
            .copied()
            .chain(
                fresh_ids
                    .iter()
                    .filter_map(|id| edge_path.get(id.as_str()))
                    .flatten()
                    .copied(),
            )
            .collect();
        let in_touched_id = |id: &str| {
            edge_path
                .get(id)
                .is_some_and(|p| p.iter().any(|a| touched.contains(a)))
        };
        let in_touched: Vec<usize> = (0..routes.len())
            .filter(|&i| in_touched_id(routes[i].id.as_str()))
            .collect();
        // The pairs of the touched routes that share a line, charged to the budget in two parts (the sweep, then the pairs of ids)
        // and checked after each, so that a view with millions of pairs declines before the second part is paid.
        let pairs_of = |routes: &[Route],
                        search: &arqlet_routing::channel::SearchCounters|
         -> Result<BTreeSet<(String, String)>, String> {
            let refs: Vec<&Route> = in_touched.iter().map(|&i| &routes[i]).collect();
            let found = shared_pairs(&refs);
            let steps = (found.len() as u64).saturating_mul(STEPS_PER_SHARED_PAIR / 2);
            budget.charge(steps);
            budget.check(search)?;
            let pairs = found
                .into_iter()
                .map(|(a, b)| {
                    let (a, b) = (&refs[a].id, &refs[b].id);
                    (a.min(b).clone(), a.max(b).clone())
                })
                .collect();
            budget.charge(steps);
            Ok(pairs)
        };
        let counter = arqlet_routing::NodeHitCounter::new(graph, &new, routing_params(options));
        let hits = |r: &Route| usize::from(counter.hits(r));
        let index: BTreeMap<String, usize> = routes
            .iter()
            .enumerate()
            .map(|(i, r)| (r.id.clone(), i))
            .collect();
        let margin = options
            .required_clearance
            .map_or(arqlet_scene::metrics::HUG_MARGIN, |c| {
                c.max(arqlet_scene::metrics::HUG_MARGIN)
            });
        let mut was: Option<BTreeSet<(String, String)>> = None;
        for round in 0..3 {
            let mut pairs = pairs_of(&routes, search)?;
            if !pairs.is_empty() {
                let was = was.get_or_insert_with(|| {
                    let before_routes: Vec<&Route> = previous
                        .routes
                        .iter()
                        .filter(|r| in_touched_id(r.id.as_str()))
                        .collect();
                    let found = shared_pairs(&before_routes);
                    budget.charge((found.len() as u64).saturating_mul(STEPS_PER_SHARED_PAIR));
                    found
                        .into_iter()
                        .map(|(a, b)| {
                            let (a, b) = (&before_routes[a].id, &before_routes[b].id);
                            (a.min(b).clone(), a.max(b).clone())
                        })
                        .collect()
                });
                pairs.retain(|p| !was.contains(p));
            }
            if pairs.is_empty() {
                break;
            }
            if round == 2 {
                // The construction left these edges to the router (`TrackTaken`: the channel has no free track, the full
                // layout would have widened it) and the router knows no other route: their segments move aside by tracks.
                let order: Vec<(String, String)> = pairs.iter().cloned().collect();
                let track = crate::constructive_spacing(options).track;
                // An append (#749) may need several passes: a pair that was blocked by a route that moved later is tried again.
                let relaxed = options.routing_track_separation && in_place;
                for _ in 0..if relaxed { 4 } else { 1 } {
                    for (a, b) in &order {
                        let (Some(&ia), Some(&ib)) = (index.get(a), index.get(b)) else {
                            continue;
                        };
                        // The later route moves; the earlier one when the later one cannot.
                        for (mover, other) in [(ib, ia), (ia, ib)] {
                            budget.check(search)?;
                            let work = Work::new(budget.remaining(search));
                            let area = edge_area.get(routes[mover].id.as_str()).copied().flatten();
                            let boxes_cow = edge_of_id
                                .get(routes[mover].id.as_str())
                                .map(|e| along(e))
                                .unwrap_or(std::borrow::Cow::Borrowed(&[]));
                            let boxes = &boxes_cow[..];
                            let within = area.and_then(|a| new.get(a));
                            let was = was.as_ref().expect("pairs were computed");
                            let nudged = nudge_apart(
                                &mut routes,
                                mover,
                                other,
                                track,
                                boxes,
                                within,
                                &hits,
                                margin,
                                &in_touched,
                                was,
                                relaxed,
                                &work,
                            );
                            budget.charge(work.steps());
                            budget.check(search)?;
                            if nudged {
                                fresh_ids.insert(routes[mover].id.clone());
                                break;
                            }
                        }
                    }
                    let mut left = pairs_of(&routes, search)?;
                    left.retain(|p| !was.as_ref().is_some_and(|w| w.contains(p)));
                    if left.is_empty() {
                        break;
                    }
                }
                let mut again = pairs_of(&routes, search)?;
                again.retain(|p| !was.as_ref().is_some_and(|w| w.contains(p)));
                if again.is_empty() {
                    break;
                }
                return Err(format!(
                    "{} route pairs share a line that the tracks of the changed channels could not separate (e.g. {} and {})",
                    again.len(),
                    again.iter().next().map_or("", |p| p.0.as_str()),
                    again.iter().next().map_or("", |p| p.1.as_str())
                ));
            }
            // First the new routes of the pairs, then every route of them.
            let mut redo: BTreeSet<String> = BTreeSet::new();
            for (a, b) in &pairs {
                for id in [a, b] {
                    if round == 1 || fresh_ids.contains(id) {
                        redo.insert(id.clone());
                    }
                }
                if round == 0 && !fresh_ids.contains(a) && !fresh_ids.contains(b) {
                    redo.insert(b.clone());
                }
            }
            let mut fixed: Vec<Route> = routes
                .iter()
                .filter(|r| !redo.contains(&r.id))
                .cloned()
                .collect();
            let batches: Vec<BTreeSet<String>> = vec![redo.clone()];
            let mut by_id: BTreeMap<String, Route> = BTreeMap::new();
            for batch in &batches {
                let built = build_subset(
                    graph,
                    &new,
                    &mut ports_now,
                    options,
                    plans,
                    &in_plans(batch),
                    &fixed,
                    search,
                    &budget,
                );
                budget.check(search)?;
                let again = built.iter().filter(|r| repaired_ids.remove(&r.id)).count();
                repaired = repaired.saturating_sub(again);
                constructed += built.len();
                for route in built {
                    fixed.push(route.clone());
                    by_id.insert(route.id.clone(), route);
                }
            }
            for route in routes.iter_mut() {
                if let Some(better) = by_id.remove(&route.id) {
                    *route = better;
                }
            }
            fresh_ids.extend(redo);
        }
        // Pairs the drawing before had are not new and never decline the toggle; where a segment can move aside they are
        // separated too (best effort), so that a chain of toggles does not carry them along.
        let inherited = pairs_of(&routes, search)?;
        for (a, b) in &inherited {
            let (Some(&ia), Some(&ib)) = (index.get(a), index.get(b)) else {
                continue;
            };
            for (mover, other) in [(ib, ia), (ia, ib)] {
                budget.check(search)?;
                let work = Work::new(budget.remaining(search));
                let area = edge_area.get(routes[mover].id.as_str()).copied().flatten();
                let boxes_cow = edge_of_id
                    .get(routes[mover].id.as_str())
                    .map(|e| along(e))
                    .unwrap_or(std::borrow::Cow::Borrowed(&[]));
                let boxes = &boxes_cow[..];
                let within = area.and_then(|a| new.get(a));
                let track = crate::constructive_spacing(options).track;
                let nudged = nudge_apart(
                    &mut routes,
                    mover,
                    other,
                    track,
                    boxes,
                    within,
                    &hits,
                    margin,
                    &in_touched,
                    &inherited,
                    options.routing_track_separation && in_place,
                    &work,
                );
                budget.charge(work.steps());
                budget.check(search)?;
                if nudged {
                    fresh_ids.insert(routes[mover].id.clone());
                    break;
                }
            }
        }
        // G4 for a patch, once more over the same routes after the last nudge (the cost is that of these areas, not of the view:
        // the whole-drawing metric of `localToggleStrict` costs seconds at 100k).
        if options.continue_local_patch {
            let now = pairs_of(&routes, search)?;
            if !now.is_empty() {
                let before: Vec<&Route> = previous
                    .routes
                    .iter()
                    .filter(|r| in_touched_id(r.id.as_str()))
                    .collect();
                let found = shared_pairs(&before);
                budget.charge((found.len() as u64).saturating_mul(STEPS_PER_SHARED_PAIR));
                let had: BTreeSet<(String, String)> = found
                    .into_iter()
                    .map(|(a, b)| {
                        let (a, b) = (&before[a].id, &before[b].id);
                        (a.min(b).clone(), a.max(b).clone())
                    })
                    .collect();
                let new_pairs = now.iter().filter(|p| !had.contains(*p)).count();
                if new_pairs > 0 {
                    return Err(format!(
                        "{new_pairs} route pairs share a line that the drawing before did not have"
                    ));
                }
            }
        }
    }
    // Gate: a new or changed route runs through no box of its area (the boxes of its siblings, containers with everything in
    // them, and the boxes of its own ends but along the border): only these routes, against the boxes of their area.
    let edge_of: BTreeMap<&str, &arqlet_model::Edge> =
        graph.edges.iter().map(|e| (e.id.as_str(), e)).collect();
    let mut through: Option<String> = None;
    let mut through_ids: Vec<String> = Vec::new();
    for route in routes.iter().filter(|r| fresh_ids.contains(&r.id)) {
        let Some(edge) = edge_of.get(route.id.as_str()) else {
            continue;
        };
        if let Some(id) = runs_through(route, &along(edge)) {
            through_ids.push(route.id.clone());
            through.get_or_insert_with(|| {
                format!("the new route of {} runs through the box of {id}", route.id)
            });
        }
    }
    if let Some(reason) = through {
        if through_ids.len() <= REBUILD_AT_MOST {
            hint.extend(through_ids);
        }
        return Err(reason);
    }
    // Gate (a patch, ADR 0040 G4): a required clearance is a hard requirement of the published metric, and a route drawn by the
    // repair can run along a box closer than that. A new or changed route keeps the clearance to the boxes of its area that are
    // leaves (the metric's `hug_pairs`); beyond the stub that leaves its port, its own ends count too.
    if options.continue_local_patch {
        if let Some(clearance) = options.required_clearance {
            for route in routes.iter().filter(|r| fresh_ids.contains(&r.id)) {
                let Some(edge) = edge_of.get(route.id.as_str()) else {
                    continue;
                };
                for (id, r) in along(edge).iter() {
                    if parents.contains(id) {
                        continue;
                    }
                    let own = *id == edge.source || edge.target.as_deref() == Some(*id);
                    if hugs(&route.points, r, clearance, own) {
                        return Err(format!(
                            "the new route of {} runs within the clearance of the box of {id}",
                            route.id
                        ));
                    }
                }
            }
        }
    }
    let ends_now = ports::PortEnds::new(&ports_now);
    for route in &routes {
        let (Some(s), Some(t)) = (
            ends_now.get(&route.id, "source"),
            ends_now.get(&route.id, "target"),
        ) else {
            return Err(format!("no port for edge {}", route.id));
        };
        if !route.points.first().is_some_and(|p| near(p, &s.position))
            || !route.points.last().is_some_and(|p| near(p, &t.position))
        {
            return Err(format!("route of {} does not meet its ports", route.id));
        }
        if route
            .points
            .windows(2)
            .any(|p| (p[0].x - p[1].x).abs() > EPS && (p[0].y - p[1].y).abs() > EPS)
        {
            return Err(format!("route of {} is not orthogonal", route.id));
        }
        check_ends(route, s, t, &new)?;
    }
    let mut drawing = input.clone();
    drawing.routes = routes;
    drawing.resolved_ports = ports_now;
    drawing.layered_plans = plans
        .iter()
        .map(|(area, plan)| (area.clone(), plan.to_stored()))
        .collect();
    drawing.corridor_gaps.clear();
    drawing.boundary_crossings = ports::boundaries(
        &drawing.graph,
        &drawing.boxes,
        &drawing.routes,
        &BTreeSet::new(),
    );
    drawing.geometry_issues = arqlet_scene::validate_geometry(
        &drawing.graph,
        &drawing.boxes,
        arqlet_scene::GeometryRules::default(),
    );
    // Not more geometry issues than the drawing before.
    if drawing.geometry_issues.len() > previous.geometry_issues.len() {
        return Err(format!(
            "{} geometry issues against {} before",
            drawing.geometry_issues.len(),
            previous.geometry_issues.len()
        ));
    }
    // With `localToggleStrict`: not more routes that share a line segment than the drawing before (ADR 0037 gate G4: the carried and the new routes
    // are not given tracks together, so a new route can run over a carried one; a full layout does not).
    // (The two metrics are measured only then: a tuple of the three would measure them whatever the option says.)
    if options.local_toggle_strict {
        if let (Ok(now), Ok(before)) = (
            crate::published_metrics(&drawing),
            crate::published_metrics(previous),
        ) {
            if now.shared_line_pairs > before.shared_line_pairs {
                return Err(format!(
                    "{} route pairs share a line against {} before",
                    now.shared_line_pairs, before.shared_line_pairs
                ));
            }
        }
    }
    crate::labels::decorate(&mut drawing);
    Ok((
        drawing,
        Counts {
            routes: routed,
            area_routes,
            carried,
            constructed,
            repaired,
            steps: budget.used(search),
            budget: budget.total,
        },
    ))
}

/// The areas the route of an edge from `source` to `target` runs in (`None` is the root): the lowest area that holds both ends
/// first, then the areas below it on the way to each end, the source's before the target's. One area for siblings.
fn path_of<'a>(
    parent_of: &BTreeMap<&'a str, Option<&'a str>>,
    source: &'a str,
    target: &'a str,
) -> Vec<Option<&'a str>> {
    let chain = |id: &'a str| -> Vec<Option<&'a str>> {
        let mut out = vec![parent_of.get(id).copied().flatten()];
        while let Some(Some(a)) = out.last().copied() {
            out.push(parent_of.get(a).copied().flatten());
            if out.len() > parent_of.len() + 1 {
                break;
            }
        }
        out
    };
    let (up_s, up_t) = (chain(source), chain(target));
    let Some(home) = up_s.iter().find(|a| up_t.contains(a)).copied() else {
        return vec![None];
    };
    let mut path = vec![home];
    for up in [&up_s, &up_t] {
        for a in up.iter() {
            if *a == home {
                break;
            }
            if !path.contains(a) {
                path.push(*a);
            }
        }
    }
    path
}

/// Builds the routes of `ids` from the plans' sections around the `fixed` routes (their tracks are taken), and moves the ports
/// the construction moved. The edges it cannot build are left out.
#[allow(clippy::too_many_arguments)]
fn build_subset(
    graph: &Graph,
    boxes: &BTreeMap<String, Rect>,
    ports_now: &mut [ResolvedPort],
    options: &LayoutOptions,
    plans: &LayeredPlans,
    ids: &BTreeSet<String>,
    fixed: &[Route],
    search: &mut arqlet_routing::channel::SearchCounters,
    budget: &Budget,
) -> Vec<Route> {
    if ids.is_empty() {
        return Vec::new();
    }
    let built = constructive::construct_planned_subset(
        graph,
        boxes,
        ports_now,
        crate::constructive_spacing(options),
        &BTreeMap::new(),
        plans,
        ids,
        fixed,
        Some(budget.remaining(search)),
    );
    search.construction.add(&built.work);
    for (id, source, target) in &built.moved_ends {
        for port in ports_now.iter_mut().filter(|p| &p.edge_id == id) {
            let at = if port.endpoint == "source" {
                source
            } else {
                target
            };
            if let Some(at) = at {
                port.position = at.clone();
            }
        }
    }
    for route in &built.routes {
        for port in ports_now.iter_mut().filter(|p| p.edge_id == route.id) {
            let at = if port.endpoint == "source" {
                route.points.first()
            } else {
                route.points.last()
            };
            if let Some(at) = at {
                port.position = at.clone();
            }
        }
    }
    built.routes
}

/// Provisional (`localToggleWiden`): widens the channels that the routes `edges` need, in the boxes of their areas. For each
/// area the gaps between its children along the axis (attempt 0: the axis the two ends are further apart on; later attempts
/// both axes) that touch the span of an edge's ends are made wider by a track for every failing edge that uses them (two at
/// least; from attempt 2 on twice that): the children at or beyond the gap move on, the area's box grows by the same, and so
/// does every box above it (the boxes beyond an area's earlier edge move on in the area above, as a child that grew pushes its
/// neighbours). The dummies of the plans move like the boxes. The areas are taken deepest first, and the gaps of each are
/// found on the boxes as the areas below left them, so a box that an earlier area moved or grew is not looked at by its old
/// place. Edges whose ends lie in different areas are skipped (the boxes are relative to the area). Returns the areas that
/// were changed (`None` when no gap was found).
pub(crate) fn widen(
    graph: &Graph,
    boxes: &mut BTreeMap<String, Rect>,
    plans: &mut LayeredPlans,
    edges: &[String],
    attempt: usize,
    track: f64,
) -> Option<Vec<String>> {
    let track = if track > EPS { track } else { 6. };
    let parent_of: BTreeMap<&str, Option<&str>> = graph
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n.parent_id.as_deref()))
        .collect();
    let edge_of: BTreeMap<&str, &arqlet_model::Edge> =
        graph.edges.iter().map(|e| (e.id.as_str(), e)).collect();
    let depth = |area: Option<&str>| {
        let mut d = 0usize;
        let mut at = area;
        while let Some(a) = at {
            d += 1;
            at = parent_of.get(a).copied().flatten();
            if d > parent_of.len() {
                break;
            }
        }
        d
    };
    // The edges of each area with the axes they widen along (decided on the boxes as they are given).
    let mut wanted: BTreeMap<Option<&str>, Vec<(&arqlet_model::Edge, Vec<bool>)>> = BTreeMap::new();
    for id in edges {
        let Some(edge) = edge_of.get(id.as_str()) else {
            continue;
        };
        let area = parent_of.get(edge.source.as_str()).copied().flatten();
        let Some(target) = edge.target.as_deref() else {
            continue;
        };
        if parent_of.get(target).copied().flatten() != area {
            continue;
        }
        let (Some(s), Some(t)) = (boxes.get(edge.source.as_str()), boxes.get(target)) else {
            continue;
        };
        let spread_x = ((s.x + s.width / 2.) - (t.x + t.width / 2.)).abs();
        let spread_y = ((s.y + s.height / 2.) - (t.y + t.height / 2.)).abs();
        let axes = if attempt == 0 {
            vec![spread_y > spread_x]
        } else {
            vec![false, true]
        };
        wanted.entry(area).or_default().push((edge, axes));
    }
    let mut order: Vec<Option<&str>> = wanted.keys().copied().collect();
    order.stable_sort_by(|p, q| depth(*q).cmp(&depth(*p)).then(p.cmp(q)));
    let mut widened: Vec<String> = Vec::new();
    let mut any = false;
    for area in order {
        for vertical in [false, true] {
            // The cuts of this area and axis on the boxes as they are now: the edge of the child beyond a gap, with the
            // number of failing edges that use the gap. (`+ 0.` turns -0.0 into 0.0, so one cut has one key.)
            let mut cuts: BTreeMap<u64, usize> = BTreeMap::new();
            let along = |r: &Rect| {
                if vertical {
                    (r.y, r.y + r.height)
                } else {
                    (r.x, r.x + r.width)
                }
            };
            let mut spans: Vec<(f64, f64)> = graph
                .nodes
                .iter()
                .filter(|n| n.parent_id.as_deref() == area)
                .filter_map(|n| boxes.get(&n.id).map(along))
                .collect();
            spans.stable_sort_by(|p, q| p.0.total_cmp(&q.0).then(p.1.total_cmp(&q.1)));
            for (edge, axes) in &wanted[&area] {
                if !axes.contains(&vertical) {
                    continue;
                }
                let (Some(s), Some(t)) = (
                    boxes.get(edge.source.as_str()),
                    edge.target.as_deref().and_then(|t| boxes.get(t)),
                ) else {
                    continue;
                };
                let (a, b) = (along(s), along(t));
                let (lo, hi) = (a.0.min(b.0), a.1.max(b.1));
                // The gaps between the merged spans that touch [lo, hi].
                let mut reach = f64::NEG_INFINITY;
                for &(from, to) in &spans {
                    if reach.is_finite()
                        && from >= reach - 1e-9
                        && reach <= hi + EPS
                        && from >= lo - EPS
                    {
                        *cuts.entry((from + 0.).to_bits()).or_insert(0) += 1;
                    }
                    reach = reach.max(to);
                }
            }
            let mut at: Vec<(f64, usize)> = cuts
                .into_iter()
                .map(|(b, n)| (f64::from_bits(b), n))
                .collect();
            at.stable_sort_by(|p, q| q.0.total_cmp(&p.0));
            for (cut, demand) in at {
                any = true;
                // The channel needs a track for every failing route that uses it (from attempt 2 on twice as many), two at
                // least.
                let delta = track * (demand.max(2) as f64) * if attempt >= 2 { 2. } else { 1. };
                let mut level: Option<String> = area.map(str::to_string);
                let mut cut = cut;
                loop {
                    let pick = |r: &mut Rect| {
                        let v = if vertical { &mut r.y } else { &mut r.x };
                        if *v >= cut - 1e-9 {
                            *v += delta;
                        }
                    };
                    for n in graph
                        .nodes
                        .iter()
                        .filter(|n| n.parent_id.as_deref() == level.as_deref())
                    {
                        if let Some(r) = boxes.get_mut(&n.id) {
                            pick(r);
                        }
                    }
                    if let Some(plan) = plans.get_mut(level.as_deref().unwrap_or("<root>")) {
                        for d in plan.dummies.values_mut() {
                            pick(d);
                        }
                    }
                    widened.push(level.clone().unwrap_or_else(|| "<root>".into()));
                    let Some(l) = level else { break };
                    let Some(r) = boxes.get_mut(&l) else { break };
                    cut = if vertical {
                        r.y + r.height
                    } else {
                        r.x + r.width
                    };
                    if vertical {
                        r.height += delta;
                    } else {
                        r.width += delta;
                    }
                    level = parent_of
                        .get(l.as_str())
                        .copied()
                        .flatten()
                        .map(str::to_string);
                }
            }
        }
    }
    if !any {
        return None;
    }
    widened.retain(|a| a != "<root>");
    widened.stable_sort();
    widened.dedup();
    Some(widened)
}

/// Moves the segments of `routes[mover]` that lie on a line with a segment of `routes[other]` aside, by whole tracks (`step`)
/// nearest first: only inner segments move (the ends stay at their ports), the legs next to the moved one
/// grow or shrink but keep their direction, the route stays clear of `boxes`, and the move adds no shared line against the
/// routes `in_touched` that the drawing before (`was`) did not have. Returns whether the two no longer share a line; when they
/// still do, `routes` is left as it was (the mover is changed on a copy and written back only on success).
fn nudge_apart(
    routes: &mut [Route],
    mover: usize,
    other: usize,
    step: f64,
    boxes: &[(&str, &Rect)],
    within: Option<&Rect>,
    hits: &dyn Fn(&Route) -> usize,
    margin: f64,
    in_touched: &[usize],
    was: &BTreeSet<(String, String)>,
    relaxed: bool,
    work: &Work,
) -> bool {
    let overlapping = |a: &Route, b: &Route| -> Vec<usize> {
        // Every segment of `a` against every segment of `b`.
        work.add(a.points.len() as u64 * b.points.len() as u64);
        let mut found = Vec::new();
        for (k, w) in a.points.windows(2).enumerate() {
            let horizontal = (w[0].y - w[1].y).abs() <= EPS && (w[0].x - w[1].x).abs() > EPS;
            let vertical = (w[0].x - w[1].x).abs() <= EPS && (w[0].y - w[1].y).abs() > EPS;
            if !horizontal && !vertical {
                continue;
            }
            let overlap =
                |lo: f64, hi: f64, v0: f64, v1: f64| hi.min(v0.max(v1)) - lo.max(v0.min(v1)) > EPS;
            let hit = b.points.windows(2).any(|v| {
                if horizontal {
                    (v[0].y - v[1].y).abs() <= EPS
                        && (v[0].y - w[0].y).abs() <= EPS
                        && overlap(w[0].x.min(w[1].x), w[0].x.max(w[1].x), v[0].x, v[1].x)
                } else {
                    (v[0].x - v[1].x).abs() <= EPS
                        && (v[0].x - w[0].x).abs() <= EPS
                        && overlap(w[0].y.min(w[1].y), w[0].y.max(w[1].y), v[0].y, v[1].y)
                }
            });
            if hit {
                found.push(k);
            }
        }
        found
    };
    let step = if step > EPS { step } else { 6. };
    // The mover is edited on a copy: a failed nudge leaves no extra bends or jogs behind.
    let original = routes[mover].clone();
    let mut cur = original.clone();
    let bounds_of = |r: &Route| -> [f64; 4] {
        r.points.iter().fold(
            [
                f64::INFINITY,
                f64::INFINITY,
                f64::NEG_INFINITY,
                f64::NEG_INFINITY,
            ],
            |b, p| [b[0].min(p.x), b[1].min(p.y), b[2].max(p.x), b[3].max(p.y)],
        )
    };
    // The routes the candidate can share a line with, with their bounds (once per call).
    work.add(
        in_touched
            .iter()
            .map(|&i| routes[i].points.len() as u64)
            .sum::<u64>(),
    );
    let neighbours: Vec<(usize, [f64; 4])> = in_touched
        .iter()
        .filter(|&&i| i != mover)
        .map(|&i| (i, bounds_of(&routes[i])))
        .collect();
    // Whole tracks, nearest first: a closer line would hug the other routes (the required clearance follows the track spacing).
    // `relaxed` (an append in place, #749): many new routes may run along one line (into one box), so more tracks are tried, and
    // a move that leaves the shared line with the other route in part is taken when it shares with no third route.
    let offsets: Vec<f64> = (1..=if relaxed { 64 } else { 8 })
        .map(|m| m as f64 * step)
        .collect();
    // No box of the area comes closer than the margin that the route was not already that close to (the metric's hugging);
    // the boxes of its own ends are among those it starts at.
    let grazed = |r: &Route| -> BTreeSet<&str> {
        let mut set = BTreeSet::new();
        // The stub at each end (as long as the margin) is exempt, as in the metric.
        let pts = trimmed(&r.points, margin);
        for w in pts.windows(2) {
            let (x0, x1) = (w[0].x.min(w[1].x), w[0].x.max(w[1].x));
            let (y0, y1) = (w[0].y.min(w[1].y), w[0].y.max(w[1].y));
            for (id, b) in boxes {
                if x1 > b.x - margin + 1e-3
                    && x0 < b.x + b.width + margin - 1e-3
                    && y1 > b.y - margin + 1e-3
                    && y0 < b.y + b.height + margin - 1e-3
                {
                    set.insert(*id);
                }
            }
        }
        set
    };
    // What the mover was like before: the same for every candidate, computed once and only when a candidate gets that far.
    let base_grazed = std::cell::OnceCell::new();
    let base_hits = std::cell::OnceCell::new();
    // A candidate is taken when it is clear of the boxes and adds no shared line that was not there. The cheap tests come
    // first; a candidate is compared only with the routes whose bounds meet its own.
    let acceptable = |routes: &[Route], candidate: &Route| -> bool {
        let segments = candidate.points.len() as u64;
        // The candidate's points, its segments against the boxes, the bounds of every neighbour.
        work.add(segments * (1 + boxes.len() as u64) + neighbours.len() as u64);
        if work.over() {
            return false;
        }
        // The route stays inside the box of its area: it must not run over the nodes of other areas.
        if let Some(r) = within {
            let m = 1e-3;
            if candidate.points.iter().any(|p| {
                p.x < r.x - m
                    || p.x > r.x + r.width + m
                    || p.y < r.y - m
                    || p.y > r.y + r.height + m
            }) {
                return false;
            }
        }
        if runs_through(candidate, boxes).is_some() {
            return false;
        }
        let near: Vec<&Route> = {
            let b = bounds_of(candidate);
            neighbours
                .iter()
                .filter(|(_, o)| {
                    !(b[2] < o[0] - EPS
                        || o[2] < b[0] - EPS
                        || b[3] < o[1] - EPS
                        || o[3] < b[1] - EPS)
                })
                // A shared line needs a segment of the candidate inside the bounds of the other route (a long route has big
                // bounds and few lines): the others cannot share one, and are left out of the comparison.
                .filter(|(_, o)| {
                    candidate.points.windows(2).any(|w| {
                        w[0].x.min(w[1].x) <= o[2] + EPS
                            && w[0].x.max(w[1].x) >= o[0] - EPS
                            && w[0].y.min(w[1].y) <= o[3] + EPS
                            && w[0].y.max(w[1].y) >= o[1] - EPS
                    })
                })
                .map(|(i, _)| &routes[*i])
                .collect()
        };
        let mut refs: Vec<&Route> = vec![candidate];
        refs.extend(near);
        // The neighbours' segments against the candidate's (filter), their lines against its lines (shared_with_first), twice
        // with `relaxed`; the grazed and hit tests once per candidate that gets here.
        let others: u64 = refs[1..].iter().map(|r| r.points.len() as u64).sum();
        work.add(
            (others * segments + others + segments) * if relaxed { 2 } else { 1 }
                + segments * (1 + boxes.len() as u64) * 2,
        );
        // An append: the lines the mover shared with a route before stay for another pair to separate; only a new one is refused.
        let shared_before: BTreeSet<&str> = if relaxed {
            let mut with_original: Vec<&Route> = vec![&original];
            with_original.extend(refs[1..].iter().copied());
            shared_with_first(&with_original)
                .into_iter()
                .map(|b| with_original[b].id.as_str())
                .collect()
        } else {
            BTreeSet::new()
        };
        if shared_with_first(&refs).into_iter().any(|b| {
            let (x, y) = (&refs[0].id, &refs[b].id);
            !(relaxed && (*y == routes[other].id || shared_before.contains(y.as_str())))
                && !was.contains(&(x.min(y).clone(), x.max(y).clone()))
        }) {
            return false;
        }
        if !grazed(candidate).is_subset(base_grazed.get_or_init(|| grazed(&original))) {
            return false;
        }
        // No more nodes hit (with the clearance of the repair's obstacles) than the route had.
        hits(candidate) <= *base_hits.get_or_init(|| hits(&original))
    };
    for _ in 0..8 {
        let segments = overlapping(&cur, &routes[other]);
        if segments.is_empty() {
            routes[mover] = cur;
            return true;
        }
        let n = cur.points.len();
        let mut moved_one = false;
        'segments: for &k in &segments {
            let horizontal = (cur.points[k].y - cur.points[k + 1].y).abs() <= EPS;
            // 1. The whole inner segment moves aside, its legs growing or shrinking; the segments next to the shared one
            // too (the track of the corner, which frees an end segment).
            for s in [k, k.wrapping_sub(1), k + 1] {
                if s < 1 || s >= n.saturating_sub(2) {
                    continue;
                }
                let sh = (cur.points[s].y - cur.points[s + 1].y).abs() <= EPS;
                if sh == horizontal && s != k {
                    continue;
                }
                'candidates: for d in offsets.iter().flat_map(|d| [*d, -*d]) {
                    if work.over() {
                        return false;
                    }
                    work.add(cur.points.len() as u64);
                    let mut candidate = cur.clone();
                    for j in [s, s + 1] {
                        if sh {
                            candidate.points[j].y += d;
                        } else {
                            candidate.points[j].x += d;
                        }
                    }
                    // The legs at both ends of the moved segment are perpendicular, keep their direction and a length.
                    for (j, before) in [(s, s - 1), (s + 1, s + 2)] {
                        let (a, b) = (&cur.points[before], &cur.points[j]);
                        let (c, e) = (&candidate.points[before], &candidate.points[j]);
                        let (old, new, perpendicular) = if sh {
                            (b.y - a.y, e.y - c.y, (b.x - a.x).abs() <= EPS)
                        } else {
                            (b.x - a.x, e.x - c.x, (b.y - a.y).abs() <= EPS)
                        };
                        if !perpendicular || new.abs() < 1. || old.abs() <= EPS || old * new < 0. {
                            continue 'candidates;
                        }
                    }
                    if overlapping(&candidate, &routes[other]).len() < segments.len()
                        && acceptable(routes, &candidate)
                    {
                        cur = candidate;
                        moved_one = true;
                        break 'segments;
                    }
                }
            }
            // 2. A jog: the segment keeps its ends and steps aside around the stretch it shares (also at the end segments
            // and where the next leg lies on the same line).
            let (a, b) = (cur.points[k].clone(), cur.points[k + 1].clone());
            let (from, to) = if horizontal { (a.x, b.x) } else { (a.y, b.y) };
            let sign = if to >= from { 1. } else { -1. };
            // The stretch shared with the other route, along the segment's direction.
            let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
            for v in routes[other].points.windows(2) {
                let same = if horizontal {
                    (v[0].y - v[1].y).abs() <= EPS && (v[0].y - a.y).abs() <= EPS
                } else {
                    (v[0].x - v[1].x).abs() <= EPS && (v[0].x - a.x).abs() <= EPS
                };
                if !same {
                    continue;
                }
                let (p, q) = if horizontal {
                    (v[0].x.min(v[1].x), v[0].x.max(v[1].x))
                } else {
                    (v[0].y.min(v[1].y), v[0].y.max(v[1].y))
                };
                lo = lo.min(p);
                hi = hi.max(q);
            }
            let (seg_lo, seg_hi) = (from.min(to), from.max(to));
            let (lo, hi) = (lo.max(seg_lo), hi.min(seg_hi));
            // The jog's two legs lie outside the shared stretch, inside the segment, a track from its ends at least.
            let (first, second) = (lo - step, hi + step);
            if first < seg_lo + step || second > seg_hi - step || lo >= hi {
                continue;
            }
            let (t0, t1) = if sign > 0. {
                (first, second)
            } else {
                (second, first)
            };
            for d in offsets.iter().flat_map(|d| [*d, -*d]) {
                if work.over() {
                    return false;
                }
                work.add(cur.points.len() as u64);
                let at = |t: f64, off: f64| {
                    if horizontal {
                        Point { x: t, y: a.y + off }
                    } else {
                        Point { x: a.x + off, y: t }
                    }
                };
                let mut candidate = cur.clone();
                candidate
                    .points
                    .splice(k + 1..k + 1, [at(t0, 0.), at(t0, d), at(t1, d), at(t1, 0.)]);
                if overlapping(&candidate, &routes[other]).len() < segments.len()
                    && acceptable(routes, &candidate)
                {
                    cur = candidate;
                    moved_one = true;
                    break 'segments;
                }
            }
        }
        if !moved_one {
            return false;
        }
    }
    if overlapping(&cur, &routes[other]).is_empty() {
        routes[mover] = cur;
        true
    } else {
        false
    }
}

/// The polyline without its first and last `length` units (empty when it is not longer than twice that).
fn trimmed(points: &[Point], length: f64) -> Vec<Point> {
    let cut = |pts: &[Point], mut left: f64| -> Vec<Point> {
        let mut at = 0;
        while at + 1 < pts.len() {
            let d = (pts[at + 1].x - pts[at].x).abs() + (pts[at + 1].y - pts[at].y).abs();
            if d > left {
                let t = left / d;
                let start = Point {
                    x: pts[at].x + (pts[at + 1].x - pts[at].x) * t,
                    y: pts[at].y + (pts[at + 1].y - pts[at].y) * t,
                };
                let mut out = vec![start];
                out.extend(pts[at + 1..].iter().cloned());
                return out;
            }
            left -= d;
            at += 1;
        }
        Vec::new()
    };
    if points.len() < 2 {
        return Vec::new();
    }
    let front = cut(points, length);
    if front.len() < 2 {
        return Vec::new();
    }
    let mut back: Vec<Point> = front;
    back.reverse();
    let mut out = cut(&back, length);
    out.reverse();
    out
}

/// The routes of `routes[1..]` that share a line segment with `routes[0]`, as indices into `routes`: the pairs `(0, j)` of
/// `shared_pairs`, found without the pairs the other routes make among themselves (which a candidate of the nudge never asks
/// for, and which grow with the square of the neighbours).
fn shared_with_first(routes: &[&Route]) -> BTreeSet<usize> {
    let mut found = BTreeSet::new();
    let Some((first, rest)) = routes.split_first() else {
        return found;
    };
    // (horizontal, coordinate in 1e-4 units) -> (from, to)
    let segment = |a: &Point, b: &Point| -> Option<((bool, i64), (f64, f64))> {
        if (a.y - b.y).abs() <= EPS && (a.x - b.x).abs() > EPS {
            Some((
                (true, (a.y * 1e4).round() as i64),
                (a.x.min(b.x), a.x.max(b.x)),
            ))
        } else if (a.x - b.x).abs() <= EPS && (a.y - b.y).abs() > EPS {
            Some((
                (false, (a.x * 1e4).round() as i64),
                (a.y.min(b.y), a.y.max(b.y)),
            ))
        } else {
            None
        }
    };
    // The lines of the first route: a handful, so a scan is cheaper than a map.
    let lines: Vec<((bool, i64), (f64, f64))> = first
        .points
        .windows(2)
        .filter_map(|w| segment(&w[0], &w[1]))
        .collect();
    if lines.is_empty() {
        return found;
    }
    for (k, route) in rest.iter().enumerate() {
        for w in route.points.windows(2) {
            if let Some((key, (lo, hi))) = segment(&w[0], &w[1]) {
                if lines
                    .iter()
                    .any(|&(own, (a, b))| own == key && b.min(hi) - a.max(lo) > EPS)
                {
                    found.insert(k + 1);
                    break;
                }
            }
        }
    }
    found
}

/// Pairs of routes that share a line segment (collinear, overlapping by more than `EPS`), as indices into `routes` with
/// `i < j`: the pairs the shared-line metric counts (nothing here has ports or bundles that would exempt a stub). One sweep per
/// line, no pairwise test of all routes.
fn shared_pairs(routes: &[&Route]) -> BTreeSet<(usize, usize)> {
    // (horizontal, coordinate in 1e-4 units) -> (from, to, route)
    let mut lines: BTreeMap<(bool, i64), Vec<(f64, f64, usize)>> = BTreeMap::new();
    for (i, route) in routes.iter().enumerate() {
        for w in route.points.windows(2) {
            let (a, b) = (&w[0], &w[1]);
            if (a.y - b.y).abs() <= EPS && (a.x - b.x).abs() > EPS {
                lines
                    .entry((true, (a.y * 1e4).round() as i64))
                    .or_default()
                    .push((a.x.min(b.x), a.x.max(b.x), i));
            } else if (a.x - b.x).abs() <= EPS && (a.y - b.y).abs() > EPS {
                lines
                    .entry((false, (a.x * 1e4).round() as i64))
                    .or_default()
                    .push((a.y.min(b.y), a.y.max(b.y), i));
            }
        }
    }
    let mut pairs = BTreeSet::new();
    for segments in lines.values_mut() {
        if segments.len() < 2 {
            continue;
        }
        segments.stable_sort_by(|p, q| p.0.total_cmp(&q.0).then(p.2.cmp(&q.2)));
        // The segments that reach past the start of the next one.
        let mut active: Vec<(f64, usize)> = Vec::new();
        for &(lo, hi, i) in segments.iter() {
            active.retain(|(reach, _)| *reach - lo > EPS);
            for &(_, j) in &active {
                if i != j {
                    pairs.insert((i.min(j), i.max(j)));
                }
            }
            active.push((hi, i));
        }
    }
    pairs
}

/// Each end of the route lies on the border of its box, on the side of its port, and the route leaves the box there (or runs
/// along the border), never into the box.
fn check_ends(
    route: &Route,
    s: &ResolvedPort,
    t: &ResolvedPort,
    new: &BTreeMap<String, Rect>,
) -> Result<(), String> {
    // Each end lies on the border of its box, on the side of its port, and the route leaves the box there.
    let n = route.points.len();
    if n < 2 {
        return Err(format!("route of {} has one point", route.id));
    }
    for (port, at, others) in [
        (s, &route.points[0], route.points.iter().collect::<Vec<_>>()),
        (
            t,
            &route.points[n - 1],
            route.points.iter().rev().collect::<Vec<_>>(),
        ),
    ] {
        let Some(r) = new.get(&port.node_id) else {
            return Err(format!("no box for the end of {}", route.id));
        };
        // The first point that is not the end itself (a segment of length 0 is skipped).
        let Some(next) = others.iter().find(|p| !near(p, at)) else {
            return Err(format!("route of {} is a single point", route.id));
        };
        let (within_x, within_y) = (
            at.x >= r.x - EPS && at.x <= r.x + r.width + EPS,
            at.y >= r.y - EPS && at.y <= r.y + r.height + EPS,
        );
        // On the border of the port's side; the route goes outwards or along the border, never into the box.
        let leaves = match port.side {
            arqlet_model::PortSide::Left => {
                (at.x - r.x).abs() < EPS && within_y && next.x <= at.x + EPS
            }
            arqlet_model::PortSide::Right => {
                (at.x - (r.x + r.width)).abs() < EPS && within_y && next.x >= at.x - EPS
            }
            arqlet_model::PortSide::Top => {
                (at.y - r.y).abs() < EPS && within_x && next.y <= at.y + EPS
            }
            arqlet_model::PortSide::Bottom => {
                (at.y - (r.y + r.height)).abs() < EPS && within_x && next.y >= at.y - EPS
            }
        };
        if !leaves {
            return Err(format!(
                "an end of {} is not on its box's border where the route leaves it (side {:?}, port ({}, {}), first route point ({}, {}), next point ({}, {}), box {} at ({}, {}) {} x {})",
                route.id,
                port.side,
                port.position.x,
                port.position.y,
                at.x,
                at.y,
                next.x,
                next.y,
                port.node_id,
                r.x,
                r.y,
                r.width,
                r.height
            ) + &format!(" route {:?}", route.points.iter().map(|p| (p.x, p.y)).collect::<Vec<_>>()));
        }
    }
    Ok(())
}

/// Whether the orthogonal route runs, for more than a rounding, within `clearance` of the box `r` (the length the metric counts as
/// hugging); for an own end of the route the first and last `clearance` of its length (the stub at the port) are left out.
fn hugs(points: &[Point], r: &Rect, clearance: f64, own: bool) -> bool {
    use arqlet_scene::geom;
    let inflated = geom::Rect {
        x0: r.x - clearance,
        y0: r.y - clearance,
        x1: r.x + r.width + clearance,
        y1: r.y + r.height + clearance,
    };
    let total: f64 = points.windows(2).map(|w| geom::dist(&w[0], &w[1])).sum();
    let (lo, hi) = if own {
        (clearance, total - clearance)
    } else {
        (0., total)
    };
    let mut at = 0.;
    let mut length = 0.;
    for w in points.windows(2) {
        let d = geom::dist(&w[0], &w[1]);
        let (from, to) = ((lo - at).max(0.), (hi - at).min(d));
        at += d;
        if d <= 0. || to <= from {
            continue;
        }
        let point = |t: f64| Point {
            x: w[0].x + (w[1].x - w[0].x) * t / d,
            y: w[0].y + (w[1].y - w[0].y) * t / d,
        };
        length += geom::clip_length(&point(from), &point(to), &inflated);
    }
    length > geom::EPS
}

/// The box a route runs through (its inside, a touch of the border does not count), among `boxes`; `None` when it runs through
/// none. The boxes of the route's ends are included: a route may leave its end along the border, not through it.
fn runs_through<'a>(route: &Route, boxes: &[(&'a str, &Rect)]) -> Option<&'a str> {
    const INSIDE: f64 = 1e-3;
    for w in route.points.windows(2) {
        let (x0, x1) = (w[0].x.min(w[1].x), w[0].x.max(w[1].x));
        let (y0, y1) = (w[0].y.min(w[1].y), w[0].y.max(w[1].y));
        for (id, r) in boxes {
            if x1 > r.x + INSIDE
                && x0 < r.x + r.width - INSIDE
                && y1 > r.y + INSIDE
                && y0 < r.y + r.height - INSIDE
            {
                return Some(id);
            }
        }
    }
    None
}

/// More than a quarter of the routes of the areas the change touched (at least 8, so a small area may repair two) were drawn by
/// the router: the drawing is not continued, it is laid out again.
fn too_many_repairs(repaired: usize, area_routes: usize) -> bool {
    repaired * 4 > area_routes.max(8)
}

/// Drops from the stored plans what the graph no longer has (ADR 0040 step 4): the nodes that went, the border and side nodes of
/// removed edges, and the chains (with their dummies) and reversed links of links that no edge joins any more. Ranks keep their
/// places (an empty rank stays, so that the rank numbers and the neighbours of the others do not change). Without this a removed
/// edge's chain or border would stay in the plan and be read as the plan of an edge that is not there (`port_keys`, `end_sides`,
/// the hierarchical order of a later layout, `localToggle`).
fn prune_plans(plans: &mut LayeredPlans, graph: &Graph) {
    let alive: BTreeSet<&str> = graph.nodes.iter().map(|n| n.id.as_str()).collect();
    let edges: BTreeSet<&str> = graph.edges.iter().map(|e| e.id.as_str()).collect();
    let parent_of: BTreeMap<&str, Option<&str>> = graph
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n.parent_id.as_deref()))
        .collect();
    // The child of `area` that holds `id` (the node itself where it is one).
    let child_in = |id: &str, area: Option<&str>| -> Option<String> {
        let mut at = id;
        for _ in 0..=parent_of.len() {
            let up = parent_of.get(at).copied()?;
            if up == area {
                return Some(at.to_string());
            }
            at = up?;
        }
        None
    };
    // The links between children that an edge still joins, by area, in the orientation of the edge.
    let mut links: BTreeMap<String, BTreeSet<(String, String)>> = BTreeMap::new();
    for e in graph.edges.iter() {
        let Some(t) = e.target.as_deref() else {
            continue;
        };
        let home = path_of(&parent_of, e.source.as_str(), t)[0];
        if let (Some(a), Some(b)) = (child_in(&e.source, home), child_in(t, home)) {
            links
                .entry(home.unwrap_or("<root>").to_string())
                .or_default()
                .insert((a, b));
        }
    }
    for (area, plan) in plans.iter_mut() {
        plan.borders.retain(|edge, _| edges.contains(edge.as_str()));
        plan.sides.retain(|edge, _| edges.contains(edge.as_str()));
        let mut keep: BTreeSet<String> = plan
            .borders
            .values()
            .chain(plan.sides.values())
            .cloned()
            .collect();
        let none = BTreeSet::new();
        let joined = links.get(area).unwrap_or(&none);
        let linked = |a: &String, b: &String| {
            joined.contains(&(a.clone(), b.clone())) || joined.contains(&(b.clone(), a.clone()))
        };
        let dummies = plan.dummies.clone();
        let real = |x: &String| !dummies.contains_key(x);
        plan.chains.retain(|(a, b), _| {
            let ends = |x: &String| {
                if real(x) {
                    alive.contains(x.as_str())
                } else {
                    keep.contains(x)
                }
            };
            ends(a) && ends(b) && (!(real(a) && real(b)) || linked(a, b))
        });
        plan.reversed_links.retain(|(a, b)| {
            alive.contains(a.as_str()) && alive.contains(b.as_str()) && linked(a, b)
        });
        for ds in plan.chains.values() {
            keep.extend(ds.iter().cloned());
        }
        plan.dummies.retain(|d, _| keep.contains(d));
        for rank in plan.ranks.iter_mut() {
            rank.retain(|x| alive.contains(x.as_str()) || keep.contains(x));
        }
    }
}

/// The options half of `patch_in_place`, also asked before a patch that keeps the drawing (a write that changes only an edge's
/// kind, weight or label): those are read by `octilinear_arrange` and the per-container layout, so the drawing is kept only
/// where the layered pipeline alone made it.
pub fn in_place_options_apply(
    graph: &Graph,
    previous: &Snapshot,
    options: &LayoutOptions,
) -> Result<(), String> {
    if !(options.single_pass
        && options.abstract_routing
        && options.layered_construction
        && options.hierarchical_ordering)
        || options.region_child_ports
        || options.separate_containers
    {
        return Err("the view's options are not those of a single pass layered drawing".into());
    }
    // Options that are on by default and act only on some graphs: a region of another strategy in a layered area (its edges are
    // joined afterwards), a view that flows against its axis everywhere (laid out mirrored).
    if options.region_ports && crate::region_ports::split(graph).is_some() {
        return Err("the view has regions of another strategy (regionPorts)".into());
    }
    if options.single_pass_reversed && crate::mirror::uniform_reversal(graph, options).is_some() {
        return Err("the view flows against its axis (singlePassReversed)".into());
    }
    if options.octilinear_refine
        || options.octilinear_aspect != 0.
        || options.octilinear_compact
        || options.octilinear_links
        || options.force_directed
        || options.edge_routing.is_some()
    {
        return Err(
            "the view uses another strategy (octilinear, force directed or edge routing)".into(),
        );
    }
    if previous.layered_plans.is_empty() {
        return Err("the earlier drawing has no layered plans".into());
    }
    Ok(())
}

/// Provisional (`localPatch`, ADR 0040 step 4, #431, #257): a patch of a plain layered view (one that does not lift its edges)
/// whose nodes keep their boxes, laid out in place. Edges may join nodes of different containers; nodes may have gone (their
/// boxes stay empty); no node is new, moved or resized. No box moves, so no area grows or is pushed and the border contract of
/// every container holds: what crosses a container's border and did not change keeps its route, a new edge across containers
/// gains a crossing of every border on its path (built from the plans' sections where the plans know it, else by the router
/// around the routes that stay), a removed one loses its. The ports of the nodes that got new edges are resolved again (the
/// routes of their other edges are re-attached with a jog, or built again). `Err` says why the drawing was not continued; the
/// caller lays the view out as it does without the option.
pub fn patch_in_place(
    graph: &Graph,
    previous: &Snapshot,
    options: &LayoutOptions,
) -> Result<Snapshot, String> {
    patch_in_place_with(graph, previous, options, None)
}

/// Provisional (#749): `patch_in_place` for a view that only grew by whole new top-level nodes (a group with its members, or a
/// leaf), laid out as a drawing of their own (`added`: an import of just the new nodes and the edges among them). The boxes of
/// the earlier drawing stay where they are, exactly; the new top-level boxes are placed in a row beyond the last rank, in the
/// direction of the flow, and the new routes (those to the new boxes, and any between boxes of the drawing) are built around
/// what stays. The routes inside a new group are those of its own layout. `Err` says why not (a node in a group the drawing
/// had, a node removed or resized, a gate of the completion); the caller lays the view out as it would without.
///
/// The plan of the root area is left out of the snapshot: it knows nothing of the new nodes, and a later toggle that finds the
/// area without a plan lays the view out in full (it declines, and says so).
pub fn append_in_place(
    graph: &Graph,
    previous: &Snapshot,
    options: &LayoutOptions,
    added: &Snapshot,
) -> Result<Snapshot, String> {
    patch_in_place_with(graph, previous, options, Some(added))
}

/// Provisional (#749): whether an append of `graph` to `previous` is worth trying, read from two counts: new routes times old
/// routes. A doomed append costs more than the layout it falls back to: the router draws every new route around the old ones and
/// the boxes that got a port have their routes built again. The bound lies between two measured sizes
/// (`benchmarks/results/lens-carry-20261215.md`): 100 persons gives 544 and applies, 300 gives 3168 and declines.
/// `append_in_place` asks it too; a host asks it before it lays the new boxes out for that call (#1025).
pub fn append_work_check(graph: &Graph, previous: &Snapshot) -> Result<(), String> {
    let had: BTreeSet<&str> = previous.graph.edges.iter().map(|e| e.id.as_str()).collect();
    let fresh = graph
        .edges
        .iter()
        .filter(|e| !had.contains(e.id.as_str()))
        .count();
    let work = fresh.saturating_mul(previous.routes.len());
    if work > APPEND_WORK_LIMIT {
        return Err(format!(
            "{fresh} new routes among {} (estimated router work {work} over {APPEND_WORK_LIMIT})",
            previous.routes.len()
        ));
    }
    Ok(())
}

/// The row of the new top-level boxes (`append_in_place`): `roots` (id, width, height) beyond the last rank of the area, along
/// the flow of `orientation`, stacked across it from the start of the old extent. `gap` is the room left for the tracks of the
/// routes into the row, `across_gap` the room between the boxes of the row.
fn append_row(
    old: &[Rect],
    roots: &[(String, f64, f64)],
    orientation: arqlet_model::Orientation,
    gap: f64,
    across_gap: f64,
) -> BTreeMap<String, Rect> {
    use arqlet_model::Orientation::*;
    let min_x = old.iter().map(|r| r.x).fold(f64::INFINITY, f64::min);
    let min_y = old.iter().map(|r| r.y).fold(f64::INFINITY, f64::min);
    let max_x = old
        .iter()
        .map(|r| r.x + r.width)
        .fold(f64::NEG_INFINITY, f64::max);
    let max_y = old
        .iter()
        .map(|r| r.y + r.height)
        .fold(f64::NEG_INFINITY, f64::max);
    let (min_x, min_y, max_x, max_y) = if old.is_empty() {
        (0., 0., 0., 0.)
    } else {
        (min_x, min_y, max_x, max_y)
    };
    let mut out = BTreeMap::new();
    let mut across = 0.;
    for (id, w, h) in roots {
        let (x, y) = match orientation {
            Lr => (max_x + gap, min_y + across),
            Rl => (min_x - gap - w, min_y + across),
            Tb => (min_x + across, max_y + gap),
            Bt => (min_x + across, min_y - gap - h),
        };
        across += across_gap + if orientation.vertical() { *w } else { *h };
        out.insert(
            id.clone(),
            Rect {
                x,
                y,
                width: *w,
                height: *h,
            },
        );
    }
    out
}

fn patch_in_place_with(
    graph: &Graph,
    previous: &Snapshot,
    options: &LayoutOptions,
    added: Option<&Snapshot>,
) -> Result<Snapshot, String> {
    in_place_options_apply(graph, previous, options)?;
    if added.is_some() {
        append_work_check(graph, previous)?;
    }
    let known: BTreeSet<&str> = graph.nodes.iter().map(|n| n.id.as_str()).collect();
    // The plan of an area that still has children (a container that lost all of them is a box now).
    let holders: BTreeSet<&str> = graph
        .nodes
        .iter()
        .filter_map(|n| n.parent_id.as_deref())
        .collect();
    let plans: LayeredPlans = previous
        .layered_plans
        .iter()
        .filter(|(area, _)| area.as_str() == "<root>" || holders.contains(area.as_str()))
        .filter_map(|(area, plan)| {
            Some((
                area.clone(),
                crate::layered_plan::AreaPlan::from_stored(plan)?,
            ))
        })
        .collect();
    let mut plans = plans;
    let mut boxes: BTreeMap<String, Rect> = previous
        .boxes
        .iter()
        .filter(|(id, _)| known.contains(id.as_str()))
        .map(|(id, r)| (id.clone(), r.clone()))
        .collect();
    let mut new_orientations: BTreeMap<String, arqlet_model::Orientation> = BTreeMap::new();
    if let Some(added) = added {
        let was: BTreeSet<&str> = previous.graph.nodes.iter().map(|n| n.id.as_str()).collect();
        let mut roots: Vec<(String, f64, f64)> = Vec::new();
        for n in graph.nodes.iter().filter(|n| !was.contains(n.id.as_str())) {
            let Some(b) = added.boxes.get(&n.id) else {
                return Err("a new node without a box of its own layout".into());
            };
            match n.parent_id.as_deref() {
                None => roots.push((n.id.clone(), b.width, b.height)),
                Some(p) if was.contains(p) => {
                    return Err(
                        "a node joins a group the drawing has (the group would grow)".into(),
                    )
                }
                Some(_) => {
                    boxes.insert(n.id.clone(), b.clone());
                }
            }
        }
        roots.stable_sort_by(|a, b| a.0.cmp(&b.0));
        let orientation = previous
            .area_orientations
            .get("<root>")
            .copied()
            .unwrap_or_default();
        let old: Vec<Rect> = graph
            .nodes
            .iter()
            .filter(|n| n.parent_id.is_none() && was.contains(n.id.as_str()))
            .filter_map(|n| boxes.get(&n.id).cloned())
            .collect();
        let params = routing_params(options);
        let touching = graph
            .edges
            .iter()
            .filter(|e| {
                let new = |id: &str| !was.contains(id);
                new(&e.source) || e.target.as_deref().is_some_and(new)
            })
            .count();
        let gap = 200. + 2. * params.clearance + options.track_spacing * (touching as f64 + 2.);
        let across_gap = 2. * params.clearance + options.track_spacing * 4.;
        boxes.extend(append_row(&old, &roots, orientation, gap, across_gap));
        // The plans and orientations of the new groups: those of their own layout.
        for (area, plan) in added
            .layered_plans
            .iter()
            .filter(|(a, _)| a.as_str() != "<root>")
        {
            if let Some(plan) = crate::layered_plan::AreaPlan::from_stored(plan) {
                plans.insert(area.clone(), plan);
            }
        }
        for (area, o) in added
            .area_orientations
            .iter()
            .filter(|(a, _)| a.as_str() != "<root>")
        {
            new_orientations.insert(area.clone(), *o);
        }
    }
    prune_plans(&mut plans, graph);
    if graph.nodes.iter().any(|n| !boxes.contains_key(&n.id)) {
        return Err("a node without an earlier box".into());
    }
    // The nodes with a new or re-ended edge: their ports are resolved again, the others keep theirs.
    let was: BTreeMap<&str, (&str, Option<&str>)> = previous
        .graph
        .edges
        .iter()
        .map(|e| (e.id.as_str(), (e.source.as_str(), e.target.as_deref())))
        .collect();
    let mut changed: BTreeSet<String> = BTreeSet::new();
    for e in graph.edges.iter() {
        let Some(t) = e.target.as_deref() else {
            continue;
        };
        if was.get(e.id.as_str()) != Some(&(e.source.as_str(), Some(t))) {
            changed.insert(e.source.clone());
            changed.insert(t.to_string());
        }
    }
    let sub = reduced_graph(graph, &changed);
    let context = ports::PortContext::new(&sub)
        .with_flow_sides(options.layered_construction)
        .with_names(options)
        .with_loop_space(options.loop_space)
        .with_grid_cells(&previous.organic_grids);
    let mut lanes = crate::layered_plan::port_lanes(&plans, &sub, &absolute_all(&sub, &boxes));
    {
        // As a toggle: the lane of a container's border node is plan geometry, ports of a container are spread along its side.
        let containers: BTreeSet<&str> = sub
            .nodes
            .iter()
            .filter_map(|n| n.parent_id.as_deref())
            .collect();
        let ends: BTreeMap<&str, (&str, Option<&str>)> = sub
            .edges
            .iter()
            .map(|e| (e.id.as_str(), (e.source.as_str(), e.target.as_deref())))
            .collect();
        lanes.retain(|(edge, source), _| {
            ends.get(edge.as_str()).is_none_or(|(s, t)| {
                let end = if *source { Some(*s) } else { *t };
                !end.is_some_and(|n| containers.contains(n))
            })
        });
    }
    let resolved = context
        .with_order_keys(crate::layered_plan::port_keys(&plans, &sub))
        .with_end_sides(crate::layered_plan::end_sides(
            &plans,
            &sub,
            options.single_pass,
        ))
        .with_lanes(lanes)
        .resolve_with(
            &boxes,
            options.port_placement,
            options.min_port_spacing,
            &options.rows_in_use(),
            options.row_port_order,
        );
    let mut with = options.clone();
    with.continue_local_patch = true;
    with.local_toggle_widen = true;
    if added.is_some() {
        with.routing_track_separation = true;
    }
    let orientations: BTreeMap<String, arqlet_model::Orientation> = previous
        .area_orientations
        .iter()
        .filter(|(area, _)| area.as_str() == "<root>" || known.contains(area.as_str()))
        .map(|(a, o)| (a.clone(), *o))
        .chain(new_orientations)
        .collect();
    let mut input = crate::placed_snapshot(
        graph,
        Some(previous),
        &with,
        boxes,
        Vec::new(),
        orientations,
        &BTreeMap::new(),
        Vec::new(),
        Vec::new(),
        &plans,
    );
    input.resolved_ports = resolved;
    let mut search = arqlet_routing::channel::SearchCounters::default();
    let mut hint: Vec<String> = Vec::new();
    let (mut snapshot, counts) = complete(
        graph,
        previous,
        &input,
        &changed,
        &plans,
        &with,
        &mut search,
        &mut hint,
        true,
    )?;
    // The share of routes the repair had to draw is judged against the routes of the areas the change touched.
    // An append: the plans know nothing of the new edges, and the ports of the boxes they join are resolved again, so the router
    // draws them and some routes beside them. The share of repairs measures a toggle's construction and is not asked of it; the
    // gates of the completion are (geometry, node hits, shared lines, ports).
    if added.is_none() && too_many_repairs(counts.repaired, counts.area_routes) {
        return Err(format!(
            "{} of {} routes had to be repaired",
            counts.repaired, counts.area_routes
        ));
    }
    snapshot.layout_diagnostics.push(format!(
        "Local patch: in place, {} of {} routes carried along, {} constructed, {} repaired, {} of {} steps",
        counts.carried, counts.routes, counts.constructed, counts.repaired, counts.steps, counts.budget
    ));
    if added.is_some() {
        snapshot.layered_plans.remove("<root>");
    }
    crate::apply_aggregate_weights(&mut snapshot);
    Ok(snapshot)
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_repair_threshold_is_a_quarter_of_the_touched_routes_with_a_floor_of_eight() {
        use super::too_many_repairs as over;
        // At the floor: 2 of 8 is allowed, 3 is not (a small area).
        assert!(!over(0, 0) && !over(2, 0) && !over(2, 8) && over(3, 8));
        // Above it, a quarter: 25 of 100 is allowed, 26 is not.
        assert!(!over(25, 100) && over(26, 100));
        assert!(!over(250, 1000) && over(251, 1000));
        // The count is of the routes of the areas on the path, not of the whole drawing: the same repairs against a larger count
        // pass, which is why a route across containers counts every area it runs in.
        assert!(over(26, 100) && !over(26, 104));
    }

    use super::*;

    fn route(id: &str, points: &[(f64, f64)]) -> Route {
        Route::new(id, points.iter().map(|&(x, y)| Point { x, y }).collect())
    }

    fn pairs(routes: &[Route]) -> usize {
        let refs: Vec<&Route> = routes.iter().collect();
        shared_pairs(&refs).len()
    }

    fn orthogonal(r: &Route) -> bool {
        r.points
            .windows(2)
            .all(|w| (w[0].x - w[1].x).abs() <= EPS || (w[0].y - w[1].y).abs() <= EPS)
    }

    /// The router's route into a port slot runs a leg of its own along the last run of another route (the case of the
    /// shifted port slot in synthetic-3k): the segment steps aside in a jog; ends and orthogonality stay.
    #[test]
    fn a_leg_on_the_last_run_of_another_route_steps_aside_in_a_jog() {
        let mut routes = vec![
            route(
                "e515",
                &[
                    (68828., 4212.75),
                    (68804., 4212.75),
                    (68804., 1746.75),
                    (10862., 1746.75),
                ],
            ),
            route(
                "e816",
                &[
                    (105950., 5895.9375),
                    (87359., 5895.9375),
                    (87359., 4212.75),
                    (68788., 4212.75),
                    (68768., 4212.75),
                ],
            ),
        ];
        assert_eq!(pairs(&routes), 1);
        let ends: Vec<(Point, Point)> = routes
            .iter()
            .map(|r| (r.points[0].clone(), r.points.last().unwrap().clone()))
            .collect();
        let was = BTreeSet::new();
        assert!(nudge_apart(
            &mut routes,
            1,
            0,
            6.,
            &[],
            None,
            &|_| 0,
            0.,
            &[0, 1],
            &was,
            false,
            &Work::new(u64::MAX)
        ));
        assert_eq!(pairs(&routes), 0);
        assert!(routes.iter().all(orthogonal));
        for (r, (first, last)) in routes.iter().zip(&ends) {
            assert!(near(&r.points[0], first) && near(r.points.last().unwrap(), last));
        }
    }

    /// The segment next to the shared one moves when the shared one is an end segment: the vertical leg of a Z route steps
    /// by whole tracks until the end run clears the other route.
    #[test]
    fn the_corner_of_a_z_route_moves_to_free_its_end_run() {
        let mut routes = vec![
            route("a", &[(0., 40.), (30., 40.)]),
            route("b", &[(0., 0.), (20., 0.), (20., 40.), (60., 40.)]),
        ];
        assert_eq!(pairs(&routes), 1);
        assert!(nudge_apart(
            &mut routes,
            1,
            0,
            6.,
            &[],
            None,
            &|_| 0,
            0.,
            &[0, 1],
            &BTreeSet::new(),
            false,
            &Work::new(u64::MAX)
        ));
        assert_eq!(pairs(&routes), 0);
        assert!((routes[1].points[1].x - 32.).abs() < EPS);
        assert!(orthogonal(&routes[1]));
    }

    /// Two Z routes that cross in opposite directions between the same two columns cannot be separated by moving
    /// segments: any corner position puts one end run or the corner on a shared line; nothing is changed that helps.
    #[test]
    fn opposite_z_routes_cannot_be_separated_by_moving_segments() {
        let mut routes = vec![
            route(
                "e1003",
                &[
                    (1518., 763.5),
                    (1536., 763.5),
                    (1536., 835.5),
                    (1560., 835.5),
                ],
            ),
            route(
                "e1946",
                &[
                    (1518., 835.5),
                    (1539., 835.5),
                    (1539., 763.5),
                    (1560., 763.5),
                ],
            ),
        ];
        assert_eq!(pairs(&routes), 1);
        assert!(!nudge_apart(
            &mut routes,
            0,
            1,
            6.,
            &[],
            None,
            &|_| 0,
            0.,
            &[0, 1],
            &BTreeSet::new(),
            false,
            &Work::new(u64::MAX)
        ));
        assert!(routes.iter().all(orthogonal));
    }

    fn z_pair() -> Vec<Route> {
        vec![
            route("a", &[(0., 40.), (30., 40.)]),
            route("b", &[(0., 0.), (20., 0.), (20., 40.), (60., 40.)]),
        ]
    }

    /// A nudge that cannot finish leaves the mover as it was: the first step moves a segment aside, the last shared run is
    /// an end segment that stays, so the step is taken back.
    #[test]
    fn a_failed_nudge_leaves_the_mover_unchanged() {
        let stairs = || {
            route(
                "m",
                &[
                    (0., 0.),
                    (20., 0.),
                    (20., 50.),
                    (60., 50.),
                    (60., 100.),
                    (100., 100.),
                ],
            )
        };
        // Sharing only the inner run: one step suffices.
        let mut easy = vec![route("o", &[(20., 50.), (60., 50.)]), stairs()];
        assert!(nudge_apart(
            &mut easy,
            1,
            0,
            6.,
            &[],
            None,
            &|_| 0,
            0.,
            &[0, 1],
            &BTreeSet::new(),
            false,
            &Work::new(u64::MAX)
        ));
        assert_ne!(easy[1].points, stairs().points);
        // Sharing the whole end segment too: the first step is possible, the last one is not.
        let other = route("o", &[(20., 50.), (60., 50.), (60., 100.), (100., 100.)]);
        let mut routes = vec![other.clone(), stairs()];
        assert!(!nudge_apart(
            &mut routes,
            1,
            0,
            6.,
            &[],
            None,
            &|_| 0,
            0.,
            &[0, 1],
            &BTreeSet::new(),
            false,
            &Work::new(u64::MAX)
        ));
        assert_eq!(routes[1].points, stairs().points);
        assert_eq!(routes[0].points, other.points);
    }

    /// A move onto the line of a third route is refused unless the drawing before had that pair already (`was`).
    #[test]
    fn a_move_onto_a_third_route_is_refused_unless_the_pair_was_shared_before() {
        let third = route("c", &[(32., -10.), (32., 50.)]);
        let mut routes = z_pair();
        routes.push(third);
        let mut refused = routes.clone();
        assert!(nudge_apart(
            &mut refused,
            1,
            0,
            6.,
            &[],
            None,
            &|_| 0,
            0.,
            &[0, 1, 2],
            &BTreeSet::new(),
            false,
            &Work::new(u64::MAX)
        ));
        assert!((refused[1].points[1].x - 38.).abs() < EPS);
        let was: BTreeSet<(String, String)> = [("b".to_string(), "c".to_string())].into();
        assert!(nudge_apart(
            &mut routes,
            1,
            0,
            6.,
            &[],
            None,
            &|_| 0,
            0.,
            &[0, 1, 2],
            &was,
            false,
            &Work::new(u64::MAX)
        ));
        assert!((routes[1].points[1].x - 32.).abs() < EPS);
    }

    /// The moved route keeps clear of the boxes of its area.
    #[test]
    fn a_move_into_a_box_of_the_area_is_refused() {
        let block = Rect {
            x: 30.,
            y: 10.,
            width: 10.,
            height: 20.,
        };
        let mut routes = z_pair();
        assert!(nudge_apart(
            &mut routes,
            1,
            0,
            6.,
            &[("block", &block)],
            None,
            &|_| 0,
            0.,
            &[0, 1],
            &BTreeSet::new(),
            false,
            &Work::new(u64::MAX)
        ));
        assert!((routes[1].points[1].x - 44.).abs() < EPS);
    }

    /// The moved route stays inside the box of its area; when no move does, nothing changes.
    #[test]
    fn a_move_out_of_the_area_is_refused() {
        let area = Rect {
            x: 0.,
            y: 0.,
            width: 31.,
            height: 40.,
        };
        let mut routes = z_pair();
        assert!(!nudge_apart(
            &mut routes,
            1,
            0,
            6.,
            &[],
            Some(&area),
            &|_| 0,
            0.,
            &[0, 1],
            &BTreeSet::new(),
            false,
            &Work::new(u64::MAX)
        ));
        assert_eq!(routes[1].points, z_pair()[1].points);
    }

    fn widen_graph() -> Graph {
        serde_json::from_value(serde_json::json!({
            "nodes": [
                {"id": "k", "kind": "group", "label": "K", "parentId": null},
                {"id": "z", "kind": "symbol", "label": "Z", "parentId": null},
                {"id": "a", "kind": "symbol", "label": "A", "parentId": "k"},
                {"id": "b", "kind": "symbol", "label": "B", "parentId": "k"},
                {"id": "c", "kind": "symbol", "label": "C", "parentId": "k"}
            ],
            "edges": [
                {"id": "e1", "kind": "calls", "source": "a", "target": "c"},
                {"id": "e2", "kind": "calls", "source": "a", "target": "a"}
            ]
        }))
        .unwrap()
    }

    fn widen_boxes() -> BTreeMap<String, Rect> {
        let rect = |x: f64, y: f64, width: f64, height: f64| Rect {
            x,
            y,
            width,
            height,
        };
        [
            ("k", rect(0., 0., 300., 40.)),
            ("z", rect(400., 0., 20., 20.)),
            ("a", rect(10., 10., 20., 20.)),
            ("b", rect(100., 10., 20., 20.)),
            ("c", rect(200., 10., 20., 20.)),
        ]
        .into_iter()
        .map(|(id, r)| (id.to_string(), r))
        .collect()
    }

    /// The gaps between the ends of a failing edge are widened inside its area; the area grows by the same and pushes its
    /// right neighbour on; nothing left of a gap moves.
    #[test]
    fn widening_moves_the_boxes_beyond_each_gap_and_grows_the_area() {
        let graph = widen_graph();
        let mut boxes = widen_boxes();
        let mut plans = LayeredPlans::new();
        let areas = widen(&graph, &mut boxes, &mut plans, &["e1".to_string()], 0, 6.)
            .expect("two gaps lie between the ends");
        assert_eq!(areas, vec!["k".to_string()]);
        // Two tracks at each of the two gaps.
        assert!((boxes["a"].x - 10.).abs() < EPS);
        assert!((boxes["b"].x - 112.).abs() < EPS);
        assert!((boxes["c"].x - 224.).abs() < EPS);
        assert!((boxes["k"].width - 324.).abs() < EPS);
        assert!((boxes["z"].x - 424.).abs() < EPS);
        // The heights and the other axis stay.
        assert!((boxes["k"].height - 40.).abs() < EPS && (boxes["c"].y - 10.).abs() < EPS);
    }

    /// Without a gap next to the ends (one child, a self-loop) there is nothing to widen.
    #[test]
    fn widening_without_a_gap_changes_nothing() {
        let mut graph = widen_graph();
        graph.nodes.retain(|n| n.id != "b" && n.id != "c");
        let mut boxes = widen_boxes();
        let before = boxes.clone();
        assert!(widen(
            &graph,
            &mut boxes,
            &mut LayeredPlans::new(),
            &["e2".to_string()],
            0,
            6.
        )
        .is_none());
        assert_eq!(boxes, before);
    }

    /// More failing edges at a gap need more room there, and later attempts widen twice as much.
    #[test]
    fn widening_grows_with_the_demand_and_the_attempt() {
        let graph = widen_graph();
        let mut boxes = widen_boxes();
        let ids: Vec<String> = ["e1"; 5].iter().map(|s| s.to_string()).collect();
        widen(&graph, &mut boxes, &mut LayeredPlans::new(), &ids, 2, 6.).unwrap();
        // Five edges, twice as many tracks from attempt 2: 60 at each gap.
        assert!((boxes["c"].x - 320.).abs() < EPS);
    }

    /// An area that sorts before the area above it (`a_in` inside `b_out`) is widened first; the gaps of the area above are
    /// then found on the boxes as they are, so that a box next to the shifted ones does not move with them by a stale cut.
    #[test]
    fn a_child_area_before_its_ancestor_leaves_the_stale_cut_alone() {
        let graph: Graph = serde_json::from_value(serde_json::json!({
            "nodes": [
                {"id": "b_out", "kind": "group", "label": "B", "parentId": null},
                {"id": "d", "kind": "symbol", "label": "D", "parentId": "b_out"},
                {"id": "a_in", "kind": "group", "label": "A", "parentId": "b_out"},
                {"id": "h", "kind": "symbol", "label": "H", "parentId": "b_out"},
                {"id": "e", "kind": "symbol", "label": "E", "parentId": "b_out"},
                {"id": "p", "kind": "symbol", "label": "P", "parentId": "a_in"},
                {"id": "q", "kind": "symbol", "label": "Q", "parentId": "a_in"}
            ],
            "edges": [
                {"id": "f1", "kind": "calls", "source": "p", "target": "q"},
                {"id": "f2", "kind": "calls", "source": "d", "target": "e"}
            ]
        }))
        .unwrap();
        let rect = |x: f64, y: f64, width: f64, height: f64| Rect {
            x,
            y,
            width,
            height,
        };
        let mut boxes: BTreeMap<String, Rect> = [
            ("b_out", rect(0., 0., 400., 100.)),
            ("d", rect(10., 10., 20., 20.)),
            ("a_in", rect(100., 10., 200., 50.)),
            ("h", rect(310., 10., 5., 20.)),
            ("e", rect(320., 10., 20., 20.)),
            ("p", rect(10., 10., 20., 20.)),
            ("q", rect(150., 10., 20., 20.)),
        ]
        .into_iter()
        .map(|(id, r)| (id.to_string(), r))
        .collect();
        let areas = widen(
            &graph,
            &mut boxes,
            &mut LayeredPlans::new(),
            &["f1".to_string(), "f2".to_string()],
            0,
            6.,
        )
        .unwrap();
        assert_eq!(areas, vec!["a_in".to_string(), "b_out".to_string()]);
        // a_in: one gap of two tracks (12) between p and q; b_out: three gaps (e, h, a_in) of 12 each, the cuts taken from the
        // boxes after a_in grew.
        assert!((boxes["q"].x - 162.).abs() < EPS);
        assert!((boxes["a_in"].x - 112.).abs() < EPS && (boxes["a_in"].width - 212.).abs() < EPS);
        assert!((boxes["d"].x - 10.).abs() < EPS);
        assert!((boxes["h"].x - 346.).abs() < EPS, "{}", boxes["h"].x);
        assert!((boxes["e"].x - 368.).abs() < EPS, "{}", boxes["e"].x);
        assert!((boxes["b_out"].width - 448.).abs() < EPS);
    }

    fn pts(v: &[(f64, f64)]) -> Vec<Point> {
        v.iter().map(|&(x, y)| Point { x, y }).collect()
    }

    fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
        Rect {
            x,
            y,
            width: w,
            height: h,
        }
    }

    /// A route within the clearance of a foreign box hugs it; one beyond the clearance does not.
    #[test]
    fn a_route_within_the_clearance_of_a_foreign_box_hugs_it() {
        let b = rect(100., 100., 50., 50.);
        let route = |y: f64| pts(&[(0., y), (300., y)]);
        assert!(hugs(&route(95.), &b, 6., false));
        assert!(!hugs(&route(160.), &b, 6., false));
        assert!(!hugs(&route(93.), &b, 6., false));
        assert!(!hugs(&route(200.), &b, 6., false));
        // Through the box counts too (the gate for hits is a separate one).
        assert!(hugs(&route(120.), &b, 6., false));
    }

    /// An own end is left out for the stub that leaves its port (the first and last `clearance` of the route), but not beyond.
    #[test]
    fn an_own_end_is_exempt_only_for_its_stub() {
        let b = rect(100., 100., 50., 50.);
        // Leaves the right side of the box at y 125, 12 long (6 of stub, then 6 clear of the inflated box), goes up and away.
        let leaving = pts(&[(150., 125.), (162., 125.), (162., 20.), (400., 20.)]);
        assert!(!hugs(&leaving, &b, 6., true));
        // Runs along the box's border at 3 beyond the stub: a hug.
        let along = pts(&[(150., 125.), (153., 125.), (153., 200.), (400., 200.)]);
        assert!(hugs(&along, &b, 6., true));
        // The same shape as a foreign box's route hugs from its first point.
        assert!(hugs(&leaving, &b, 6., false));
    }

    /// A route shorter than twice the clearance is all stub for an own box: nothing is left to hug with, and nothing panics.
    #[test]
    fn a_route_shorter_than_two_clearances_is_all_stub() {
        let b = rect(100., 100., 50., 50.);
        let short = pts(&[(150., 125.), (155., 125.)]);
        assert!(!hugs(&short, &b, 6., true));
        let degenerate = pts(&[(150., 125.), (150., 125.)]);
        assert!(!hugs(&degenerate, &b, 6., true));
        assert!(!hugs(&[], &b, 6., true));
    }

    /// The budget of a patch is the smaller of its own formula and a quarter of the view's estimated layout cost, never below the
    /// floor, never above what a toggle gets, and grows with the touched routes only up to the cap.
    #[test]
    fn a_patch_budget_is_capped_by_the_view() {
        let g = widen_graph();
        // A tiny view: the floor.
        assert_eq!(patch_budget(&g, 0), PATCH_BUDGET_FLOOR);
        assert_eq!(patch_budget(&g, 1_000_000), PATCH_BUDGET_FLOOR);
        // A large view: the formula until the cap, and the cap is a quarter of the estimate.
        let mut nodes = vec![];
        for i in 0..3000 {
            nodes.push(serde_json::json!({"id": format!("n{i}"), "kind": "k", "label": "n"}));
        }
        let mut edges = vec![];
        for i in 0..3000 {
            edges.push(serde_json::json!({"id": format!("e{i}"), "kind": "k",
                "source": format!("n{i}"), "target": format!("n{}", (i * 7 + 1) % 3000)}));
        }
        let big: Graph =
            serde_json::from_value(serde_json::json!({"nodes": nodes, "edges": edges})).unwrap();
        let cap = (arqlet_model::detail::estimate_us(3000, 3000) / 4) * PATCH_STEPS_PER_US;
        assert!(cap > PATCH_BUDGET_BASE);
        assert_eq!(patch_budget(&big, 0), PATCH_BUDGET_BASE);
        assert!(patch_budget(&big, 100) > PATCH_BUDGET_BASE);
        assert_eq!(patch_budget(&big, 10_000_000), cap);
        assert!(patch_budget(&big, 10_000_000) < BUDGET_BASE + BUDGET_PER_ROUTE * 10_000_000);
    }

    /// The budget counts the steps of the router, the construction and the nudges taken since it began, gives the router what
    /// is left, and declines when a search was refused or the total is passed.
    #[test]
    fn the_budget_counts_steps_and_declines_when_they_are_gone() {
        let mut search = arqlet_routing::channel::SearchCounters::default();
        search.expansions = 100;
        search.construction.states = 50;
        let budget = Budget::new(1000, &search);
        assert_eq!(budget.used(&search), 0);
        search.legacy_grid_pops += 300;
        search.construction.transitions += 200;
        budget.charge(100);
        assert_eq!(budget.used(&search), 600);
        assert_eq!(budget.remaining(&search), 400);
        assert!(budget.check(&search).is_ok());
        budget.arm_router(&mut search);
        assert_eq!(search.step_limit, Some(400 + 100 + 300));
        assert!(!search.over_limit());
        search.legacy_grid_pops += 401;
        assert!(search.over_limit());
        assert!(budget
            .check(&search)
            .unwrap_err()
            .starts_with("work budget"));
        // A construction search refused for the limit declines too.
        let mut fresh = arqlet_routing::channel::SearchCounters::default();
        let budget = Budget::new(1000, &fresh);
        fresh.construction.exhausted = true;
        assert!(budget.check(&fresh).is_err());
    }
}
