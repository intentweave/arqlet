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
use arqlet_model::{Graph, LayoutOptions, Point, Rect, ResolvedPort, Route, Snapshot};
use std::collections::{BTreeMap, BTreeSet};

/// What a local completion did, for the diagnostics and the gate.
pub(crate) struct Counts {
    pub routes: usize,
    pub carried: usize,
    pub constructed: usize,
    pub repaired: usize,
}

const EPS: f64 = 1e-6;

/// Up to this many edges of a toggle, besides the new ones, are built from the plans' sections instead of repaired.
const CONSTRUCT_AT_MOST: usize = 24;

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
    shift.x.sort_by(by);
    shift.y.sort_by(by);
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
pub(crate) fn changed_nodes(
    graph: &Graph,
    previous: &Snapshot,
    boxes: &BTreeMap<String, Rect>,
) -> BTreeSet<String> {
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
            v.sort();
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
            !same_box || was.get(&n.id) != is.get(&n.id)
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
    sub.nodes = nodes;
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
) -> Result<(), String> {
    let parent: BTreeMap<&str, Option<&str>> = graph
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n.parent_id.as_deref()))
        .collect();
    if options.fixed_blocks
        || options.bundling != arqlet_model::Bundling::None
        || !options.pins.is_empty()
        || !graph.buses.is_empty()
        || !graph.ports.is_empty()
        || !graph.edge_ports.is_empty()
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
) -> Result<(Snapshot, Counts), String> {
    applies(graph, previous, options)?;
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
    let before: BTreeMap<&str, &Route> =
        previous.routes.iter().map(|r| (r.id.as_str(), r)).collect();
    let before_edges: BTreeMap<&str, (&str, Option<&str>)> = previous
        .graph
        .edges
        .iter()
        .map(|e| (e.id.as_str(), (e.source.as_str(), e.target.as_deref())))
        .collect();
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
            let area = parent_of.get(edge.source.as_str()).copied().flatten();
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
            // Clear of every box of the area, but its own ends.
            let (mut lo_x, mut lo_y, mut hi_x, mut hi_y) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
            for p in &candidate.points {
                lo_x = lo_x.min(p.x);
                hi_x = hi_x.max(p.x);
                lo_y = lo_y.min(p.y);
                hi_y = hi_y.max(p.y);
            }
            for (id, r) in siblings.get(&area).map(|v| &v[..]).unwrap_or(&[]) {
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
    let edge_area: BTreeMap<&str, Option<&str>> = graph
        .edges
        .iter()
        .map(|e| {
            (
                e.id.as_str(),
                parent_of.get(e.source.as_str()).copied().flatten(),
            )
        })
        .collect();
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
    // The routes that are new or changed: built, repaired, or drawn again below.
    let mut fresh_ids: BTreeSet<String> = affected.clone();
    // The rest: built from the plans' sections around the kept routes, then repaired.
    let mut ports_now: Vec<ResolvedPort> = ports_in;
    let mut built_routes: Vec<Route> = Vec::new();
    let mut constructed = 0;
    let mut repaired = 0;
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
        built_routes = build_subset(
            graph,
            &new,
            &mut ports_now,
            options,
            plans,
            &brand_new,
            &kept,
            search,
        );
        for route in &built_routes {
            affected.remove(&route.id);
        }
        constructed = built_routes.len();
        if !affected.is_empty() {
            let seeds: Vec<Route> =
                crate::route_from_ports(graph, &ports_now, options.self_loop_clearance)
                    .into_iter()
                    .filter(|r| affected.contains(&r.id))
                    .collect();
            repaired = seeds.len();
            let fixed: Vec<Route> = kept.iter().chain(built_routes.iter()).cloned().collect();
            let drawn = arqlet_routing::repair_subset_counted(
                graph,
                &new,
                &seeds,
                &fixed,
                &affected,
                routing_params(options),
                search,
            );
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
        let seeds: Vec<Route> =
            crate::route_from_ports(graph, &ports_now, options.self_loop_clearance)
                .into_iter()
                .filter(|r| failing.contains(&r.id))
                .collect();
        let others: Vec<Route> = routes
            .iter()
            .filter(|r| !failing.contains(&r.id))
            .cloned()
            .collect();
        let drawn = arqlet_routing::repair_subset_counted(
            graph,
            &new,
            &seeds,
            &others,
            &failing,
            routing_params(options),
            search,
        );
        let mut by_id: BTreeMap<String, Route> =
            drawn.into_iter().map(|r| (r.id.clone(), r)).collect();
        for route in routes.iter_mut() {
            if let Some(better) = by_id.remove(&route.id) {
                *route = better;
            }
        }
        repaired += failing.len();
        fresh_ids.extend(failing.iter().cloned());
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
                    .filter_map(|id| edge_area.get(id.as_str()).copied()),
            )
            .collect();
        let in_touched: Vec<usize> = (0..routes.len())
            .filter(|&i| {
                edge_area
                    .get(routes[i].id.as_str())
                    .is_some_and(|a| touched.contains(a))
            })
            .collect();
        let pairs_of = |routes: &[Route]| -> BTreeSet<(String, String)> {
            let refs: Vec<&Route> = in_touched.iter().map(|&i| &routes[i]).collect();
            shared_pairs(&refs)
                .into_iter()
                .map(|(a, b)| {
                    let (a, b) = (&refs[a].id, &refs[b].id);
                    (a.min(b).clone(), a.max(b).clone())
                })
                .collect()
        };
        let mut was: Option<BTreeSet<(String, String)>> = None;
        for round in 0..3 {
            let mut pairs = pairs_of(&routes);
            if !pairs.is_empty() {
                let was = was.get_or_insert_with(|| {
                    let before_routes: Vec<&Route> = previous
                        .routes
                        .iter()
                        .filter(|r| {
                            edge_area
                                .get(r.id.as_str())
                                .is_some_and(|a| touched.contains(a))
                        })
                        .collect();
                    shared_pairs(&before_routes)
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
                return Err(format!(
                    "{} route pairs share a line that the tracks of the changed channels could not separate",
                    pairs.len()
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
                    batch,
                    &fixed,
                    search,
                );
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
    }
    // Gate: a new or changed route runs through no box of its area (the boxes of its siblings, containers with everything in
    // them, and the boxes of its own ends but along the border): only these routes, against the boxes of their area.
    let edge_of: BTreeMap<&str, &arqlet_model::Edge> =
        graph.edges.iter().map(|e| (e.id.as_str(), e)).collect();
    for route in routes.iter().filter(|r| fresh_ids.contains(&r.id)) {
        let Some(edge) = edge_of.get(route.id.as_str()) else {
            continue;
        };
        let area = parent_of.get(edge.source.as_str()).copied().flatten();
        if let Some(id) = runs_through(route, siblings.get(&area).map(|v| &v[..]).unwrap_or(&[])) {
            return Err(format!(
                "the new route of {} runs through the box of {id}",
                route.id
            ));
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
    if let (true, Ok(now), Ok(before)) = (
        options.local_toggle_strict,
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
    crate::labels::decorate(&mut drawing);
    Ok((
        drawing,
        Counts {
            routes: routed,
            carried,
            constructed,
            repaired,
        },
    ))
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
) -> Vec<Route> {
    let built = constructive::construct_planned_subset(
        graph,
        boxes,
        ports_now,
        crate::constructive_spacing(options),
        &BTreeMap::new(),
        plans,
        ids,
        fixed,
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
        segments.sort_by(|p, q| p.0.total_cmp(&q.0).then(p.2.cmp(&q.2)));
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
