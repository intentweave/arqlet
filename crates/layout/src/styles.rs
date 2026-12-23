//! Edge routing styles per edge: the requirement of each edge's area (authored, else the legacy option, else orthogonal),
//! the choice where a requirement admits several drawn styles, and the straight segments of the chosen edges.
//! Orthogonal edges keep the routes of the orthogonal router; straight edges are replaced by one segment between their ports.

use super::{absolute_all, ports, published_key};
#[cfg(test)]
use arqlet_model::math::PortableMath;
use arqlet_model::outline::Outline;
use arqlet_model::*;
use std::collections::{BTreeMap, BTreeSet};

/// The style the legacy option names.
fn legacy_style(style: EdgeRouting) -> RoutingStyle {
    match style {
        EdgeRouting::Straight => RoutingStyle::Straight,
        EdgeRouting::Orthogonal => RoutingStyle::Orthogonal,
    }
}

/// The edges that cannot be straight, with the reason. None today: a self-loop has no second end to draw a segment to, so it
/// is never drawn straight, but that is not a refusal: it follows the loop rule (see `edge_choices`). Parallel and
/// antiparallel edges are drawn: each takes its own ports, so the segments lie side by side (see `PortContext::resolve_nodes`).
fn straight_refusals(_graph: &Graph) -> BTreeMap<String, String> {
    BTreeMap::new()
}

/// The drawn styles an edge may take under its area's requirement, the orthogonal baseline first. Refusals name the reason.
fn candidates(
    requirement: &RoutingConstraint,
    refusal: Option<&String>,
    who: &str,
) -> Result<Vec<RoutingStyle>, String> {
    let straight_ok = refusal.is_none();
    match requirement {
        RoutingConstraint::Fixed(style) if !style.supported() => Err(format!(
            "routing style {} is not drawn yet (for {who}); the drawn styles are straight, orthogonal, roundedOrthogonal, polyline, roundedPolyline, octilinear, curve and bus",
            style.name()
        )),
        RoutingConstraint::Fixed(RoutingStyle::Straight) => match refusal {
            Some(reason) => Err(reason.clone()),
            None => Ok(vec![RoutingStyle::Straight]),
        },
        RoutingConstraint::Fixed(style) => Ok(vec![*style]),
        RoutingConstraint::Auto => Ok(std::iter::once(RoutingStyle::Orthogonal)
            .chain(straight_ok.then_some(RoutingStyle::Straight))
            .collect()),
        RoutingConstraint::Allowed(list) => {
            let drawn: Vec<RoutingStyle> = [
                RoutingStyle::Orthogonal,
                RoutingStyle::RoundedOrthogonal,
                RoutingStyle::Polyline,
                RoutingStyle::RoundedPolyline,
                RoutingStyle::Octilinear,
                RoutingStyle::Curve,
                RoutingStyle::Bus,
                RoutingStyle::Straight,
            ]
            .into_iter()
                .filter(|s| list.contains(s) && (*s != RoutingStyle::Straight || straight_ok))
                .collect();
            if drawn.is_empty() {
                Err(format!("no drawn routing style is allowed for {who}"))
            } else {
                Ok(drawn)
            }
        }
    }
}

/// Scores an assignment on the whole drawing: the straight segments, the orthogonal routes around them, then the key.
/// A drawing that cannot be keyed ranks after every keyed one.
fn score(snapshot: &Snapshot, straight: &BTreeSet<String>) -> (bool, Vec<i64>) {
    let mut trial = snapshot.clone();
    // The choice compares the straight segment itself with the orthogonal route: a detour (`straightDetours`) is drawn for
    // edges that are straight, it does not make a blocked segment win the choice.
    // Provisional (#1100, `octilinearLinks`): the choice is made on the drawing as it is finished, with the detours, and by what
    // the objectives order first: hits, crossings, bends.
    let linked = trial.options.octilinear_links;
    if !linked {
        trial.options.straight_detours = false;
    }
    let routed = apply_straight_edges(&mut trial, straight).and_then(|()| {
        route_orthogonal_around(
            &mut trial,
            straight,
            &|| false,
            &mut arqlet_routing::channel::SearchCounters::default(),
        )
        .map_err(|_| "interrupted".to_string())
    });
    match routed {
        Ok(()) if linked => match crate::published_evaluation(&trial) {
            Ok((key, m)) => {
                let mut head = vec![m.line_node_hits as i64, m.crossings as i64, m.bends as i64];
                head.extend(key);
                (false, head)
            }
            Err(_) => (true, vec![]),
        },
        Ok(()) => match published_key(&trial) {
            Ok(key) => (false, key),
            Err(_) => (true, vec![]),
        },
        Err(_) => (true, vec![]),
    }
}

/// Routes the orthogonal edges again, each paying for its crossings with the straight segments, which stay fixed. The
/// straight segments are (re)placed first from the current ports, so they follow moved nodes and ports. Nothing changes
/// when no edge is straight, so an all-orthogonal drawing keeps its routes.
pub(crate) fn route_orthogonal_around(
    snapshot: &mut Snapshot,
    straight: &BTreeSet<String>,
    stop: &dyn Fn() -> bool,
    counters: &mut arqlet_routing::channel::SearchCounters,
) -> Result<(), arqlet_routing::channel::Stopped> {
    if straight.is_empty() {
        return Ok(());
    }
    let port_started = crate::stage_timer_start();
    apply_straight_edges(snapshot, straight).ok();
    counters.port_resolution_nanos = counters
        .port_resolution_nanos
        .saturating_add(crate::elapsed_nanos(port_started));
    let fixed: Vec<Route> = snapshot
        .routes
        .iter()
        .filter(|r| straight.contains(&r.id))
        .cloned()
        .collect();
    let orthogonal: Vec<Route> = snapshot
        .routes
        .iter()
        .filter(|r| !straight.contains(&r.id))
        .cloned()
        .collect();
    let rects = absolute_all(&snapshot.graph, &snapshot.boxes);
    let routing_started = crate::stage_timer_start();
    let improved = arqlet_routing::improve_until_counted_with_fixed(
        &snapshot.graph,
        &rects,
        &orthogonal,
        &fixed,
        super::routing_params(&snapshot.options),
        stop,
        counters,
    );
    counters.routing_nanos = counters
        .routing_nanos
        .saturating_add(crate::elapsed_nanos(routing_started));
    let improved = improved?;
    let points: BTreeMap<String, Vec<Point>> =
        improved.into_iter().map(|r| (r.id, r.points)).collect();
    for route in snapshot.routes.iter_mut() {
        if let Some(points) = points
            .get(&route.id)
            .filter(|_| !straight.contains(&route.id))
        {
            route.points = points.clone();
        }
    }
    let port_started = crate::stage_timer_start();
    apply_straight_edges(snapshot, straight).ok();
    counters.port_resolution_nanos = counters
        .port_resolution_nanos
        .saturating_add(crate::elapsed_nanos(port_started));
    Ok(())
}

/// The straight edges of a drawing, chosen from the requirements of the snapshot's graph and options. Where a requirement
/// admits several drawn styles, the choice is made per area: each style is tried for that area's edges and kept when the
/// conflict key of the whole drawing is better. Ties keep the orthogonal baseline; the order of a list is no preference.
/// The drawn styles each edge may take, and the areas whose edges have a choice. Known from the graph and the options alone.
type Choices = (
    BTreeMap<String, Vec<RoutingStyle>>,
    BTreeMap<String, Vec<String>>,
);

/// Whether every edge of the graph can only be drawn straight (no other style is admitted): its orthogonal routes are then
/// never drawn, except those `route_orthogonal_around` makes for the edges a straight line cannot take.
pub(crate) fn only_straight(graph: &Graph, options: &LayoutOptions) -> bool {
    edge_choices(graph, options).is_ok_and(|(choices, _)| {
        choices
            .values()
            .all(|list| list.iter().all(|s| *s == RoutingStyle::Straight))
    })
}

/// Whether every edge of the graph can only be drawn orthogonally: nothing asks for another routing style.
pub(crate) fn only_orthogonal(graph: &Graph, options: &LayoutOptions) -> bool {
    edge_choices(graph, options).is_ok_and(|(choices, _)| {
        choices
            .values()
            .all(|list| list.as_slice() == [RoutingStyle::Orthogonal])
    })
}

fn edge_choices(graph: &Graph, options: &LayoutOptions) -> Result<Choices, String> {
    let refusals = straight_refusals(graph);
    let legacy = options.edge_routing.map(legacy_style);
    let mut choices: BTreeMap<String, Vec<RoutingStyle>> = BTreeMap::new();
    let mut areas: BTreeMap<String, Vec<String>> = BTreeMap::new();
    // The parent of every node, once (the first node of an id, as `Graph::edge_area` and `Graph::routing_constraint` find
    // it): they searched the node list for every parent of every edge, quadratic in the size of the view, and the repair
    // asks for the choices again and again (a view of 1000 nodes of synthetic-20k did not finish in 15 minutes).
    let mut parent_of: BTreeMap<&str, Option<&str>> = BTreeMap::new();
    for n in &graph.nodes {
        parent_of
            .entry(n.id.as_str())
            .or_insert(n.parent_id.as_deref());
    }
    // The smallest container that holds both ends: the two chains of strict ancestors are walked up together, the longer one
    // first, until they meet (a chain of nested containers costs the distance between the ends, not the depth squared).
    let levels = crate::ports::chain_levels(&parent_of);
    let up = |id: &str| parent_of.get(id).copied().flatten();
    let level = |id: Option<&str>| id.map_or(0, |id| levels.get(id).copied().unwrap_or(1));
    let edge_area = |source: &str, target: &str| -> Option<String> {
        let (mut s, mut t) = (up(source), up(target));
        while s != t {
            if level(s) >= level(t) {
                s = up(s?);
            } else {
                t = up(t?);
            }
        }
        s.map(str::to_string)
    };
    let routing_constraint = |parent: Option<&str>| -> Option<RoutingConstraint> {
        // Nothing declared for a container: the walk up cannot find anything.
        if graph.container_routing.is_empty() {
            return graph.default_routing.clone();
        }
        let mut current = parent;
        while let Some(id) = current {
            if let Some(value) = graph.container_routing.get(id) {
                return Some(value.clone());
            }
            current = parent_of.get(id).copied().flatten();
        }
        graph.default_routing.clone()
    };
    for edge in graph.edges.iter().filter(|e| e.target.is_some()) {
        let target = edge.target.as_deref().unwrap_or_default();
        let area = edge_area(&edge.source, target);
        let who = area.as_deref().unwrap_or("the root");
        let authored = routing_constraint(area.as_deref());
        let requirement = match (&authored, legacy) {
            (Some(c), Some(style)) if !c.admits(style) => {
                return Err(format!(
                    "routing conflict for {who}: the layout option routes {} but the graph requires {}; remove one of them",
                    style.name(),
                    match c {
                        RoutingConstraint::Fixed(s) => s.name().to_string(),
                        RoutingConstraint::Auto => "auto".to_string(),
                        RoutingConstraint::Allowed(list) => format!(
                            "one of [{}]",
                            list.iter().map(|s| s.name()).collect::<Vec<_>>().join(", ")
                        ),
                    }
                ))
            }
            (Some(c), _) => c.clone(),
            (None, Some(style)) => RoutingConstraint::Fixed(style),
            // Provisional (#1100): the links of an octilinear area are straight (drawn on the 45 degree grid) unless a style is set.
            (None, None)
                if options.octilinear_links
                    && target != edge.source
                    && refusals.get(&edge.id).is_none()
                    && matches!(graph.area_mode(area.as_deref()), Ok(Mode::Octilinear)) =>
            {
                RoutingConstraint::Auto
            }
            (None, None) => RoutingConstraint::Fixed(RoutingStyle::Orthogonal),
        };
        let mut list = candidates(&requirement, refusals.get(&edge.id), who)?;
        // The loop rule: an edge that returns to its node is never drawn straight, whatever its area asks for. It takes the
        // other styles the area admits, else the orthogonal loop; ordinary edges of the area are drawn as asked.
        if target == edge.source {
            list.retain(|s| *s != RoutingStyle::Straight);
            if list.is_empty() {
                list.push(RoutingStyle::Orthogonal);
            }
        }
        if list.len() > 1 {
            areas
                .entry(area.unwrap_or_default())
                .or_default()
                .push(edge.id.clone());
        }
        choices.insert(edge.id.clone(), list);
    }
    Ok((choices, areas))
}

/// Whether every edge can only be drawn straight (its requirement allows no other style). Then no route runs in a corridor.
pub(crate) fn all_edges_straight(graph: &Graph, options: &LayoutOptions) -> bool {
    edge_choices(graph, options).is_ok_and(|(choices, _)| {
        !choices.is_empty()
            && choices
                .values()
                .all(|list| list.iter().all(|style| *style == RoutingStyle::Straight))
    })
}

/// The edges that may be drawn straight, from the graph and the options alone. A placement takes them into account before
/// the routes exist. An edge that could not be given a style is left out here; `plan_straight_edges` reports it.
pub(crate) fn straight_candidates(graph: &Graph, options: &LayoutOptions) -> BTreeSet<String> {
    edge_choices(graph, options)
        .map(|(choices, _)| {
            choices
                .into_iter()
                .filter(|(_, list)| list.contains(&RoutingStyle::Straight))
                .map(|(id, _)| id)
                .collect()
        })
        .unwrap_or_default()
}

pub(crate) fn plan_straight_edges(snapshot: &Snapshot) -> Result<BTreeSet<String>, String> {
    let (choices, areas) = edge_choices(&snapshot.graph, &snapshot.options)?;
    // Start from each edge's first candidate: the baseline where it is allowed, else its only drawn style.
    let mut current: BTreeSet<String> = choices
        .iter()
        .filter(|(_, list)| list[0] == RoutingStyle::Straight)
        .map(|(id, _)| id.clone())
        .collect();
    // Only a choice needs a key: without one the baseline stands and nothing is scored.
    let mut best = (!areas.is_empty()).then(|| score(snapshot, &current));
    for members in areas.values() {
        for style in [RoutingStyle::Orthogonal, RoutingStyle::Straight] {
            let mut trial = current.clone();
            for id in members {
                let admitted = match style {
                    RoutingStyle::Orthogonal => choices[id]
                        .iter()
                        .any(|s| !matches!(s, RoutingStyle::Straight)),
                    _ => choices[id].contains(&style),
                };
                if admitted && style == RoutingStyle::Straight {
                    trial.insert(id.clone());
                } else if admitted {
                    trial.remove(id);
                }
            }
            if trial == current {
                continue;
            }
            let trial_score = score(snapshot, &trial);
            if best.as_ref().is_none_or(|b| trial_score < *b) {
                best = Some(trial_score);
                current = trial;
            }
        }
    }
    // Provisional (#1100, `octilinearLinks`): the area choice is coarse (one edge that crosses more spoils the whole area), so
    // each edge with a choice is then flipped alone, in id order, and kept when the whole drawing scores better (hits, crossings,
    // bends first). Two rounds at most; only for a drawing of at most `OCTILINEAR_FLIP_EDGES` such edges (each flip routes the
    // drawing once).
    const OCTILINEAR_FLIP_EDGES: usize = 150;
    if snapshot.options.octilinear_links {
        let mut ids: Vec<&String> = areas.values().flatten().collect();
        ids.sort();
        if ids.len() <= OCTILINEAR_FLIP_EDGES {
            // Two descents, one from the assignment the areas gave and one from every edge straight (where a single flip of
            // the first rarely helps, since only all links together leave the crossings of the router's tracks behind).
            let mut all = current.clone();
            all.extend(ids.iter().map(|id| (*id).clone()));
            let mut result: Option<((bool, Vec<i64>), BTreeSet<String>)> = None;
            for start in [current.clone(), all] {
                let mut at = start;
                let mut at_score = score(snapshot, &at);
                for _ in 0..2 {
                    let mut changed = false;
                    for id in &ids {
                        let mut trial = at.clone();
                        if !trial.remove(*id) {
                            trial.insert((*id).clone());
                        }
                        let trial_score = score(snapshot, &trial);
                        if trial_score < at_score {
                            at_score = trial_score;
                            at = trial;
                            changed = true;
                        }
                    }
                    if !changed {
                        break;
                    }
                }
                if result.as_ref().is_none_or(|(r, _)| at_score < *r) {
                    result = Some((at_score, at));
                }
            }
            if let Some((_, chosen)) = result {
                current = chosen;
            }
        }
    }
    Ok(current)
}

/// What the channel router cannot draw in this snapshot, as diagnostics: it routes around rectangles only and does not see
/// straight segments. The diagnostics are part of the result, so a refinement or a repeated decoration reports them too.
pub(crate) fn capability_diagnostics(snapshot: &Snapshot) -> Vec<String> {
    if snapshot.options.routing_engine != RoutingEngine::Channel {
        return vec![];
    }
    let orthogonal = snapshot
        .graph
        .edges
        .iter()
        .filter(|e| e.target.is_some())
        .any(|e| !snapshot.straight_edges.contains(&e.id));
    if !orthogonal {
        return vec![];
    }
    let mut out = Vec::new();
    if snapshot
        .graph
        .nodes
        .iter()
        .any(|n| n.shape == NodeShape::Circle)
    {
        out.push("channel router: circle outlines are not routed around; the orthogonal edges ignore them, use the legacy engine".to_string());
    }
    if !snapshot.straight_edges.is_empty() {
        out.push("channel router: the orthogonal edges do not see the straight edges; use the legacy engine for mixed routing".to_string());
    }
    out
}

/// The start of the routing issues that `apply_straight_edges` reports about the drawn segments.
pub(crate) const STRAIGHT_ISSUE: &str = "straight edge ";

/// Replaces the routes of the straight edges by one segment between their ports, in edge order. Orthogonal routes are kept.
/// Foreign nodes that a segment enters are routing issues. Nothing changes when no edge is straight.
/// The detour of a straight edge (`straightDetours`): its current route in the snapshot (the orthogonal one on the first
/// application, the detour itself on a later one) pulled taut around the boxes of every node it does not lie in, its own
/// ends included (it leaves and reaches them along their border, as the scene's pulled routes do), if that route has a
/// bend and the result enters none of the other nodes' outlines.
fn detour(
    snapshot: &Snapshot,
    edge: &str,
    ends: (&str, &str),
    holding: &BTreeSet<&str>,
    grid: &crate::box_grid::BoxGrid,
    outlines: &[Option<Outline>],
    octilinear: bool,
) -> Option<Vec<Point>> {
    let route = snapshot
        .routes
        .iter()
        .find(|r| r.id == edge && r.bundle_of.is_none())?;
    if route.points.len() < 3 {
        return None;
    }
    // Only a node whose box meets a segment can be entered by it: the nodes near the segment are tested, not all of them.
    let points = arqlet_scene::geom::pull_taut_by(&route.points, |a, b| {
        !grid
            .near_segment(a.x, a.y, b.x, b.y, 1.)
            .into_iter()
            .any(|k| {
                let id = grid.ids[k as usize];
                let r = grid.rects[k as usize];
                (!holding.contains(id) || id == ends.0 || id == ends.1)
                    && arqlet_scene::geom::enters(
                        a,
                        b,
                        &arqlet_scene::geom::Rect {
                            x0: r.x,
                            y0: r.y,
                            x1: r.x + r.width,
                            y1: r.y + r.height,
                        },
                    )
            })
    });
    let clear_of = |a: &Point, b: &Point| {
        grid.near_segment(a.x, a.y, b.x, b.y, 1.)
            .into_iter()
            .all(|k| {
                holding.contains(grid.ids[k as usize])
                    || outlines[k as usize]
                        .as_ref()
                        .is_none_or(|outline| !outline.segment_enters(a.x, a.y, b.x, b.y, 0.))
            })
    };
    let clear = points.windows(2).all(|w| clear_of(&w[0], &w[1]));
    if !clear {
        return None;
    }
    if !octilinear {
        return Some(points);
    }
    // Provisional (#1088): in an octilinear area the detour has no slanted segment: the pulled route's slants are made 45 degree
    // segments where that keeps it clear of the nodes, else the route the detour started from (axis-parallel) stays.
    octilinearize(&points, &clear_of).or_else(|| {
        route
            .points
            .windows(2)
            .all(|w| clear_of(&w[0], &w[1]))
            .then(|| route.points.clone())
    })
}

/// Provisional (#1100): the ways from `start` to `end` made of a 45 degree part and axis-parallel parts whose parts are clear of
/// the nodes: the diagonal first, the diagonal last (one bend each), and the diagonal after a quarter, half and three quarters
/// of the axis-parallel run (two bends). In that order, so that a tie keeps the way with fewer bends.
fn bent_ways(
    start: &Point,
    end: &Point,
    clear_of: &dyn Fn(&Point, &Point) -> bool,
) -> Vec<Vec<Point>> {
    let (dx, dy) = (end.x - start.x, end.y - start.y);
    let (sx, sy) = (dx.signum(), dy.signum());
    let m = dx.abs().min(dy.abs());
    // The axis-parallel run is along x when the segment is flatter than 45 degrees, else along y.
    let along_x = dx.abs() > dy.abs();
    let run = if along_x { dx.abs() - m } else { dy.abs() - m };
    let mut ways = Vec::new();
    for fraction in [0., 1., 0.5, 0.25, 0.75] {
        let before = run * fraction;
        let (mut a, mut b) = (start.clone(), start.clone());
        if along_x {
            a.x += sx * before;
        } else {
            a.y += sy * before;
        }
        b.x = a.x + sx * m;
        b.y = a.y + sy * m;
        let mut path = vec![start.clone()];
        if before > 0. {
            path.push(a.clone());
        }
        if before < run {
            path.push(b);
        }
        path.push(end.clone());
        if path.windows(2).all(|w| clear_of(&w[0], &w[1])) {
            ways.push(path);
        }
    }
    ways
}

/// How many segments of `routes` the path crosses properly (not counting a shared end). Counted only for a drawing of at most
/// `OCTILINEAR_CROSSING_ROUTES` routes: a larger one keeps the first way round.
fn crossings_with(path: &[Point], routes: &[Route], skip: usize) -> usize {
    const OCTILINEAR_CROSSING_ROUTES: usize = 2000;
    if routes.len() > OCTILINEAR_CROSSING_ROUTES {
        return 0;
    }
    let side = |a: &Point, b: &Point, c: &Point| {
        let v = (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x);
        (v > 1e-9) as i8 - (v < -1e-9) as i8
    };
    let mut count = 0;
    for w in path.windows(2) {
        for (k, route) in routes.iter().enumerate() {
            if k == skip {
                continue;
            }
            for r in route.points.windows(2) {
                if side(&w[0], &w[1], &r[0]) * side(&w[0], &w[1], &r[1]) < 0
                    && side(&r[0], &r[1], &w[0]) * side(&r[0], &r[1], &w[1]) < 0
                {
                    count += 1;
                }
            }
        }
    }
    count
}

/// The smallest container that holds both nodes (`None`: the root), from the parents.
fn common_area<'a>(
    parent_of: &BTreeMap<&'a str, Option<&'a str>>,
    a: &'a str,
    b: &'a str,
) -> Option<&'a str> {
    let up = |id: &'a str| parent_of.get(id).copied().flatten();
    let mut chain: BTreeSet<&str> = BTreeSet::new();
    let mut at = up(a);
    while let Some(id) = at {
        chain.insert(id);
        at = up(id);
    }
    let mut at = up(b);
    while let Some(id) = at {
        if chain.contains(id) {
            return Some(id);
        }
        at = up(id);
    }
    None
}

/// Whether the segment from `a` to `b` is neither horizontal nor vertical nor at 45 degrees (within the metrics' tolerance).
fn slanted(a: &Point, b: &Point) -> bool {
    let (dx, dy) = ((b.x - a.x).abs(), (b.y - a.y).abs());
    dx.min(dy) > arqlet_scene::metrics::SLANT_TOLERANCE
        && (dx - dy).abs() > arqlet_scene::metrics::SLANT_TOLERANCE
}

/// Provisional (#1088): `points` without a slanted segment. Each slanted segment is made a 45 degree one by sliding its end
/// along the axis-parallel segment next to it (no new bend), else by a bend of its own (a 45 degree and an axis-parallel
/// part, either first). `None` when `clear_of` refuses every choice for some segment.
fn octilinearize(
    points: &[Point],
    clear_of: &dyn Fn(&Point, &Point) -> bool,
) -> Option<Vec<Point>> {
    let mut path = points.to_vec();
    // Every pass removes one slanted segment and adds none.
    for _ in 0..4 * points.len() {
        let Some(i) = (0..path.len() - 1).find(|&i| slanted(&path[i], &path[i + 1])) else {
            return Some(path);
        };
        let (a, b) = (path[i].clone(), path[i + 1].clone());
        let (sx, sy) = ((b.x - a.x).signum(), (b.y - a.y).signum());
        let (dx, dy) = ((b.x - a.x).abs(), (b.y - a.y).abs());
        // The point on the vertical (`vertical`) or horizontal line through `along` at 45 degrees from `from`, towards `to`.
        let slide = |from: &Point, to: &Point, along: &Point, vertical: bool| -> Point {
            if vertical {
                let d = (along.x - from.x).abs();
                Point {
                    x: along.x,
                    y: from.y + (to.y - from.y).signum() * d,
                }
            } else {
                let d = (along.y - from.y).abs();
                Point {
                    x: from.x + (to.x - from.x).signum() * d,
                    y: along.y,
                }
            }
        };
        let axis = |p: &Point, q: &Point| (p.x - q.x).abs() < 1e-9 || (p.y - q.y).abs() < 1e-9;
        // The route goes on the same way along the neighbour: the slid point stays before its far end.
        let before = |p: &Point, q: &Point, far: &Point| {
            (far.x - q.x) * (far.x - p.x) >= 0. && (far.y - q.y) * (far.y - p.y) >= 0.
        };
        let mut done = None;
        if i + 2 < path.len() && axis(&b, &path[i + 2]) {
            let c = path[i + 2].clone();
            let vertical = (b.x - c.x).abs() < 1e-9;
            let moved = slide(&a, &b, &b, vertical);
            if before(&moved, &b, &c) && clear_of(&a, &moved) && clear_of(&moved, &c) {
                path[i + 1] = moved;
                done = Some(());
            }
        }
        if done.is_none() && i >= 1 && axis(&a, &path[i - 1]) {
            let c = path[i - 1].clone();
            let vertical = (a.x - c.x).abs() < 1e-9;
            let moved = slide(&b, &a, &a, vertical);
            if before(&moved, &a, &c) && clear_of(&moved, &b) && clear_of(&c, &moved) {
                path[i] = moved;
                done = Some(());
            }
        }
        if done.is_none() {
            let m = dx.min(dy);
            let diagonal_first = Point {
                x: a.x + sx * m,
                y: a.y + sy * m,
            };
            let axis_first = Point {
                x: b.x - sx * m,
                y: b.y - sy * m,
            };
            let bend = [diagonal_first, axis_first]
                .into_iter()
                .find(|c| clear_of(&a, c) && clear_of(c, &b))?;
            path.insert(i + 1, bend);
        }
    }
    None
}

pub fn apply_straight_edges(
    snapshot: &mut Snapshot,
    straight: &BTreeSet<String>,
) -> Result<(), String> {
    if straight.is_empty() {
        return Ok(());
    }
    let graph = &snapshot.graph;
    // The same port rule as the routing and the published ports (flow sides with the experimental layered construction).
    let resolved = ports::PortContext::new(graph)
        .with_flow_sides(snapshot.options.layered_construction)
        .with_names(&snapshot.options)
        .with_grid_cells(&snapshot.organic_grids)
        .resolve_with(
            &snapshot.boxes,
            snapshot.options.port_placement,
            snapshot.options.min_port_spacing,
            &snapshot.options.rows_in_use(),
            snapshot.options.row_port_order,
        );
    let absolute = absolute_all(graph, &snapshot.boxes);
    // The first port of every end of every edge, the first node of every id, the first route of every id and the routes
    // that bundle another (each was a search of the whole list for every edge).
    let mut port_of: BTreeMap<(&str, bool), &Point> = BTreeMap::new();
    for p in &resolved {
        port_of
            .entry((p.edge_id.as_str(), p.endpoint == "source"))
            .or_insert(&p.position);
    }
    let mut parent_of: BTreeMap<&str, Option<&str>> = BTreeMap::new();
    for n in &graph.nodes {
        parent_of
            .entry(n.id.as_str())
            .or_insert(n.parent_id.as_deref());
    }
    let mut route_of: BTreeMap<&str, &Route> = BTreeMap::new();
    for r in &snapshot.routes {
        route_of.entry(r.id.as_str()).or_insert(r);
    }
    let bundled: BTreeSet<&str> = snapshot
        .routes
        .iter()
        .filter_map(|r| r.bundle_of.as_deref())
        .collect();
    let grid = crate::box_grid::BoxGrid::new(&absolute);
    // Each node's real outline: a circle is its disc, so a segment through the empty corner of its box is not an entry.
    let outlines: BTreeMap<&str, Outline> = graph
        .nodes
        .iter()
        .map(|n| {
            (
                n.id.as_str(),
                Outline::of(n.shape, &absolute[n.id.as_str()]),
            )
        })
        .collect();
    let outline_at: Vec<Option<Outline>> = grid
        .ids
        .iter()
        .map(|id| outlines.get(id).cloned())
        .collect();
    let mut routes = Vec::new();
    // Provisional (#1100): whether a segment from `a` to `b` is clear of the nodes outside `holding`, and the routes that were
    // bent (their index and holding set), whose way round is chosen again when all routes are drawn.
    let clear_in = |holding: &BTreeSet<&str>, a: &Point, b: &Point| {
        grid.near_segment(a.x, a.y, b.x, b.y, 1.)
            .into_iter()
            .all(|k| {
                holding.contains(grid.ids[k as usize])
                    || outline_at[k as usize]
                        .as_ref()
                        .is_none_or(|o| !o.segment_enters(a.x, a.y, b.x, b.y, 0.))
            })
    };
    let mut bent_at: Vec<(usize, BTreeSet<&str>)> = Vec::new();
    let mut issues = Vec::new();
    for e in graph.edges.iter().filter(|e| e.target.is_some()) {
        let target = e.target.as_deref().unwrap_or_default();
        if straight.contains(&e.id) {
            // A container that holds an endpoint is traversable for that endpoint's edge: its interior is not an obstacle.
            let holding = [e.source.as_str(), target]
                .into_iter()
                .flat_map(|id| {
                    std::iter::successors(Some(id), |id| parent_of.get(id).copied().flatten())
                })
                .collect::<BTreeSet<&str>>();
            if e.source == target {
                return Err(format!(
                    "straight routing does not draw the self-loop {}",
                    e.id
                ));
            }
            // Provisional (#1088): an edge between two children of one octilinear area is drawn without slanted segments.
            let octilinear = parent_of.get(e.source.as_str()) == parent_of.get(target)
                && matches!(
                    graph.area_mode(parent_of.get(target).copied().flatten()),
                    Ok(Mode::Octilinear)
                );
            // Provisional (#1100, `octilinearLinks`): also an edge whose smallest common container is an octilinear area, which
            // holds its ends in different groups, and a segment that is not blocked but slanted.
            let area_octilinear = snapshot.options.octilinear_links
                && matches!(
                    graph.area_mode(common_area(&parent_of, e.source.as_str(), target)),
                    Ok(Mode::Octilinear)
                );
            let octilinear = octilinear || area_octilinear;
            let position =
                |source: bool| port_of.get(&(e.id.as_str(), source)).map(|p| (*p).clone());
            let (Some(start), Some(end)) = (position(true), position(false)) else {
                continue;
            };
            // Only a node whose box meets the segment's box can be entered; they are taken in the order of the ids.
            let blocked: Vec<&str> = grid
                .near_segment(start.x, start.y, end.x, end.y, 1.)
                .into_iter()
                .map(|k| grid.ids[k as usize])
                .filter(|node| !holding.contains(node))
                .filter(|node| {
                    outlines
                        .get(node)
                        .is_some_and(|o| o.segment_enters(start.x, start.y, end.x, end.y, 0.))
                })
                .collect();
            // Experimental (`straightDetours`, ADR 0020 S1-1b): around the blockers, on the edge's earlier route pulled taut
            // around every node the edge does not end at or lie in; kept only when that route is clear of them.
            // A preview step of a settling keeps its straight edges straight (`settle_preview`): the converged step is repaired.
            let detour = (snapshot.options.straight_detours
                && !snapshot.options.settle_preview
                && !blocked.is_empty())
            .then(|| {
                detour(
                    snapshot,
                    &e.id,
                    (e.source.as_str(), target),
                    &holding,
                    &grid,
                    &outline_at,
                    octilinear,
                )
            })
            .flatten();
            // Provisional (#1100): a segment that is clear of the nodes but slanted becomes a 45 degree and an axis-parallel part:
            // of the two ways round (the diagonal first, or last) the one that crosses fewer of the routes drawn so far.
            let bent = (area_octilinear
                && detour.is_none()
                && blocked.is_empty()
                && slanted(&start, &end))
            .then(|| {
                bent_ways(&start, &end, &|a, b| clear_in(&holding, a, b))
                    .into_iter()
                    .min_by_key(|path| (crossings_with(path, &routes, usize::MAX), path.len()))
            })
            .flatten();
            if bent.is_some() {
                bent_at.push((routes.len(), holding.clone()));
            }
            let detour = detour.or(bent);
            if detour.is_none() {
                for node in blocked {
                    issues.push(format!("straight edge {} passes through node {node}", e.id));
                }
            }
            routes.push(Route {
                id: e.id.clone(),
                points: detour.unwrap_or_else(|| vec![start, end]),
                weight: 1,
                bundle_of: None,
            });
        } else if let Some(&route) = route_of.get(e.id.as_str()) {
            if route.bundle_of.is_some() || bundled.contains(e.id.as_str()) {
                return Err(format!(
                    "bundled orthogonal edge {} cannot be mixed with straight edges yet",
                    e.id
                ));
            }
            routes.push(route.clone());
        }
    }
    // Provisional (#1100): each bent route takes again, with every other route drawn, the way round that crosses fewer of them
    // (the current one on a tie), a few rounds while any changes.
    for _ in 0..3 {
        let mut changed = false;
        for (k, holding) in &bent_at {
            let (Some(start), Some(end)) = (
                routes[*k].points.first().cloned(),
                routes[*k].points.last().cloned(),
            ) else {
                continue;
            };
            let now = crossings_with(&routes[*k].points, &routes, *k);
            let best = bent_ways(&start, &end, &|a, b| clear_in(holding, a, b))
                .into_iter()
                .map(|path| (crossings_with(&path, &routes, *k), path))
                .min_by_key(|(n, path)| (*n, path.len()));
            if let Some((n, path)) = best {
                if n < now {
                    routes[*k].points = path;
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
    // With `straightDetours` the findings for the straight edges follow their drawn routes: the placement's finding for a
    // pair of a straight edge is replaced by one per node that edge's route actually enters, so a detour withdraws it and a
    // later application without one (the route drawn straight again) reports it again. Findings for other pairs stay.
    if snapshot.options.straight_detours {
        let pairs: BTreeSet<(&str, &str)> = graph
            .edges
            .iter()
            .filter(|e| straight.contains(&e.id))
            .filter_map(|e| e.target.as_deref().map(|t| (e.source.as_str(), t)))
            .flat_map(|(a, b)| [(a, b), (b, a)])
            .collect();
        let mut derived: Vec<GeometryIssue> = Vec::new();
        // The first route of every id (`find` took the first), and the nodes near a segment from the grid.
        let mut drawn_of: BTreeMap<&str, &Route> = BTreeMap::new();
        for r in &routes {
            drawn_of.entry(r.id.as_str()).or_insert(r);
        }
        for e in graph.edges.iter().filter(|e| straight.contains(&e.id)) {
            let (Some(target), Some(route)) = (e.target.as_deref(), drawn_of.get(e.id.as_str()))
            else {
                continue;
            };
            let holding: BTreeSet<&str> = [e.source.as_str(), target]
                .into_iter()
                .flat_map(|id| {
                    std::iter::successors(Some(id), |id| parent_of.get(id).copied().flatten())
                })
                .collect();
            // Only a node whose box meets a segment can be entered by it; they are taken in the order of the ids.
            let mut near: Vec<u32> = route
                .points
                .windows(2)
                .flat_map(|w| grid.near_segment(w[0].x, w[0].y, w[1].x, w[1].y, 1.))
                .collect();
            near.sort_unstable();
            near.dedup();
            for k in near {
                let node = grid.ids[k as usize];
                let Some(outline) = outline_at[k as usize].as_ref() else {
                    continue;
                };
                let entered = !holding.contains(node)
                    && route
                        .points
                        .windows(2)
                        .any(|w| outline.segment_enters(w[0].x, w[0].y, w[1].x, w[1].y, 0.));
                if !entered {
                    continue;
                }
                let issue = GeometryIssue {
                    kind: "straight-through-node".into(),
                    node_ids: vec![e.source.clone(), target.to_string(), node.to_string()],
                    message: format!(
                        "straight edge between {} and {target} passes through node {node}",
                        e.source
                    ),
                };
                if !derived.iter().any(|d| d.node_ids == issue.node_ids) {
                    derived.push(issue);
                }
            }
        }
        snapshot.geometry_issues.retain(|issue| {
            issue.kind != "straight-through-node"
                || !matches!(issue.node_ids.as_slice(), [a, b, _] if pairs.contains(&(a.as_str(), b.as_str())))
        });
        snapshot.geometry_issues.extend(derived);
    }
    snapshot.routes = routes;
    snapshot.straight_edges = straight.iter().cloned().collect();
    // Where the drawn routes meet a container's border follows the routes: derived again from the segments just placed.
    let drawn: Vec<Route> = snapshot
        .routes
        .iter()
        .filter(|r| r.bundle_of.is_none())
        .cloned()
        .collect();
    snapshot.boundary_crossings =
        ports::boundaries(&snapshot.graph, &snapshot.boxes, &drawn, straight);
    // The findings of an earlier application describe earlier segments: they are replaced, not accumulated.
    snapshot
        .routing_issues
        .retain(|issue| !issue.starts_with(STRAIGHT_ISSUE));
    let mut present: BTreeSet<String> = snapshot.routing_issues.iter().cloned().collect();
    for issue in issues {
        if present.insert(issue.clone()) {
            snapshot.routing_issues.push(issue);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A graph and its snapshot, with the boxes given (relative to their parents) instead of the laid-out ones.
    fn with_boxes(json: &str, boxes: &[(&str, f64, f64, f64, f64)], straight: &[&str]) -> Snapshot {
        let graph: Graph = serde_json::from_str(json).unwrap();
        let mut snapshot =
            crate::compute(&graph, None, &BTreeSet::new(), &LayoutOptions::default()).unwrap();
        for &(id, x, y, width, height) in boxes {
            snapshot.boxes.insert(
                id.into(),
                Rect {
                    x,
                    y,
                    width,
                    height,
                },
            );
        }
        let straight: BTreeSet<String> = straight.iter().map(|s| s.to_string()).collect();
        apply_straight_edges(&mut snapshot, &straight).unwrap();
        snapshot
    }

    /// The edge `cd` from `c` (inside container `g`) to `d` at the root. Its own container may be crossed: the boundary
    /// of an edge's endpoint container is not an obstacle to that edge.
    #[test]
    fn a_straight_edge_may_leave_its_own_container() {
        let json = r#"{"nodes":[{"id":"g","kind":"group","label":"G","parentId":null},{"id":"c","kind":"node","label":"C","parentId":"g"},{"id":"d","kind":"node","label":"D","parentId":null}],"edges":[{"id":"cd","kind":"flow","source":"c","target":"d"}]}"#;
        let s = with_boxes(
            json,
            &[
                ("g", 0., 0., 200., 300.),
                ("c", 40., 60., 50., 50.),
                ("d", 420., 100., 50., 50.),
            ],
            &["cd"],
        );
        assert!(s.routing_issues.is_empty(), "{:?}", s.routing_issues);
    }

    /// A sibling container that the edge crosses is protected: the edge is an issue, not a silent pass through it.
    #[test]
    fn a_straight_edge_may_not_cross_a_sibling_container() {
        let json = r#"{"nodes":[{"id":"g","kind":"group","label":"G","parentId":null},{"id":"c","kind":"node","label":"C","parentId":"g"},{"id":"h","kind":"group","label":"H","parentId":null},{"id":"k","kind":"node","label":"K","parentId":"h"},{"id":"d","kind":"node","label":"D","parentId":null}],"edges":[{"id":"cd","kind":"flow","source":"c","target":"d"}]}"#;
        let s = with_boxes(
            json,
            &[
                ("g", 0., 0., 200., 300.),
                ("c", 40., 60., 50., 50.),
                ("h", 250., 0., 100., 300.),
                ("k", 20., 60., 40., 40.),
                ("d", 420., 100., 50., 50.),
            ],
            &["cd"],
        );
        assert!(
            s.routing_issues
                .iter()
                .any(|i| i == "straight edge cd passes through node h"),
            "{:?}",
            s.routing_issues
        );
    }

    /// Nested containers: the edge may leave both of its endpoint's containers, but a sibling of the inner one, inside the
    /// outer one, stays protected. The issue names that sibling only.
    #[test]
    fn nested_boundaries_are_crossed_only_where_authorized() {
        let json = r#"{"nodes":[{"id":"g1","kind":"group","label":"G1","parentId":null},{"id":"g2","kind":"group","label":"G2","parentId":"g1"},{"id":"c","kind":"node","label":"C","parentId":"g2"},{"id":"h1","kind":"group","label":"H1","parentId":"g1"},{"id":"k1","kind":"node","label":"K1","parentId":"h1"},{"id":"d","kind":"node","label":"D","parentId":null}],"edges":[{"id":"cd","kind":"flow","source":"c","target":"d"}]}"#;
        let s = with_boxes(
            json,
            &[
                ("g1", 0., 0., 400., 300.),
                ("g2", 40., 40., 120., 200.),
                ("c", 20., 60., 40., 40.),
                ("h1", 200., 0., 100., 300.),
                ("k1", 20., 60., 40., 40.),
                ("d", 500., 100., 50., 50.),
            ],
            &["cd"],
        );
        assert!(
            s.routing_issues
                .iter()
                .any(|i| i == "straight edge cd passes through node h1"),
            "{:?}",
            s.routing_issues
        );
        assert!(
            s.routing_issues
                .iter()
                .all(|i| !i.contains("g1") && !i.contains("g2")),
            "{:?}",
            s.routing_issues
        );
    }

    /// The channel router does not see straight segments: a mixed drawing is refused for it at the plan, and the legacy
    /// engine draws the same graph. An all-orthogonal or an all-straight drawing is fine with the channel router.
    #[test]
    fn the_channel_router_refuses_mixed_drawings_and_no_others() {
        let mixed = r#"{"nodes":[{"id":"g","kind":"group","label":"G","parentId":null},{"id":"a","kind":"node","label":"A","parentId":"g"},{"id":"b","kind":"node","label":"B","parentId":"g"},{"id":"c","kind":"node","label":"C","parentId":null}],"edges":[{"id":"ab","kind":"flow","source":"a","target":"b"},{"id":"ac","kind":"flow","source":"a","target":"c"}],"defaultRouting":"straight","containerRouting":{"g":"orthogonal"}}"#;
        let graph: Graph = serde_json::from_str(mixed).unwrap();
        let channel = LayoutOptions {
            routing_engine: RoutingEngine::Channel,
            ..LayoutOptions::default()
        };
        // The result is produced; the refusal is a diagnostic in it, and a refinement keeps it.
        let mixed_result = crate::compute(&graph, None, &BTreeSet::new(), &channel).unwrap();
        assert!(
            mixed_result
                .routing_issues
                .iter()
                .any(|i| i.contains("do not see the straight edges")),
            "{:?}",
            mixed_result.routing_issues
        );
        let refined = crate::reroute(&mixed_result);
        assert!(
            refined
                .routing_issues
                .iter()
                .any(|i| i.contains("do not see the straight edges")),
            "{:?}",
            refined.routing_issues
        );
        assert!(
            crate::compute(&graph, None, &BTreeSet::new(), &LayoutOptions::default())
                .unwrap()
                .routing_issues
                .iter()
                .all(|i| !i.contains("channel router"))
        );

        let nodes = r#""nodes":[{"id":"g","kind":"group","label":"G","parentId":null},{"id":"a","kind":"node","label":"A","parentId":"g"},{"id":"b","kind":"node","label":"B","parentId":"g"},{"id":"c","kind":"node","label":"C","parentId":null}],"edges":[{"id":"ab","kind":"flow","source":"a","target":"b"},{"id":"ac","kind":"flow","source":"a","target":"c"}]"#;
        let all_straight: Graph =
            serde_json::from_str(&format!("{{{nodes},\"defaultRouting\":\"straight\"}}")).unwrap();
        let straight_result =
            crate::compute(&all_straight, None, &BTreeSet::new(), &channel).unwrap();
        assert!(straight_result
            .routing_issues
            .iter()
            .all(|i| !i.contains("channel router")));
        let orthogonal: Graph =
            serde_json::from_str(&format!("{{{nodes},\"defaultRouting\":\"orthogonal\"}}"))
                .unwrap();
        let orthogonal_result =
            crate::compute(&orthogonal, None, &BTreeSet::new(), &channel).unwrap();
        assert!(orthogonal_result
            .routing_issues
            .iter()
            .all(|i| !i.contains("channel router")));
    }
}

#[cfg(test)]
mod outline_tests {
    use super::*;

    /// Straight segments are checked against the real outline: a segment through the empty corner of a circle's box is not
    /// an entry into the circle, the same segment through a rectangle of that box is one.
    #[test]
    fn a_segment_through_a_circle_box_corner_is_not_a_hit() {
        let json = |shape: &str| {
            format!(
                r#"{{"nodes":[{{"id":"c","kind":"node","label":"C","parentId":null}},{{"id":"d","kind":"node","label":"D","parentId":null}},{{"id":"x","kind":"node","label":"X","parentId":null,"shape":"{shape}"}}],"edges":[{{"id":"cd","kind":"flow","source":"c","target":"d"}}]}}"#
            )
        };
        let boxes = [
            ("c", 0., 0., 50., 50.),
            ("d", 400., 0., 50., 50.),
            ("x", 180., 10., 60., 200.),
        ];
        let run = |shape: &str| {
            let graph: Graph = serde_json::from_str(&json(shape)).unwrap();
            let mut snapshot =
                crate::compute(&graph, None, &BTreeSet::new(), &LayoutOptions::default()).unwrap();
            for (id, x, y, width, height) in boxes {
                snapshot.boxes.insert(
                    id.into(),
                    Rect {
                        x,
                        y,
                        width,
                        height,
                    },
                );
            }
            apply_straight_edges(&mut snapshot, &BTreeSet::from(["cd".to_string()])).unwrap();
            snapshot.routing_issues
        };
        assert!(run("circle").is_empty(), "{:?}", run("circle"));
        assert!(
            run("rect")
                .iter()
                .any(|i| i.contains("passes through node x")),
            "{:?}",
            run("rect")
        );
    }
}

#[cfg(test)]
mod contour_port_tests {
    use super::*;

    /// A configured port on a circle leaves the disc on its side: the exit is never tangential, so the first segment of an
    /// orthogonal route can leave in the side's direction. The offset 0 and 1 of a side stay within 45 degrees of its normal.
    #[test]
    fn a_configured_circle_port_exits_on_its_side() {
        let json = r#"{"nodes":[{"id":"x","kind":"node","label":"X","parentId":null,"shape":"circle"},{"id":"b","kind":"node","label":"B","parentId":null}],"edges":[{"id":"xb","kind":"flow","source":"x","target":"b"}],"ports":[{"id":"east-low","nodeId":"x","side":"right","offset":0.0}],"edgePorts":[{"edgeId":"xb","sourcePort":"east-low","targetPort":null}]}"#;
        let graph: Graph = serde_json::from_str(json).unwrap();
        let s = crate::compute(&graph, None, &BTreeSet::new(), &LayoutOptions::default()).unwrap();
        let port = s
            .resolved_ports
            .iter()
            .find(|p| p.edge_id == "xb" && p.endpoint == "source")
            .unwrap();
        let x = &s.boxes["x"];
        let (cx, cy) = (x.x + x.width / 2., x.y + x.height / 2.);
        let r = x.width.min(x.height) / 2.;
        let (dx, dy) = (port.position.x - cx, port.position.y - cy);
        assert!(((dx.p_hypot(dy)) - r).abs() < 1e-6, "on the outline");
        assert_eq!(port.side, PortSide::Right);
        assert!(
            dx > 0. && dx / r >= (std::f64::consts::FRAC_PI_4).p_cos() - 1e-9,
            "exit toward the right: {dx}, {dy}"
        );
    }

    /// The channel router does not route around circles: an orthogonal edge in a drawing with a circle is refused for it.
    #[test]
    fn the_channel_router_refuses_circles_for_orthogonal_edges() {
        let json = r#"{"nodes":[{"id":"x","kind":"node","label":"X","parentId":null,"shape":"circle"},{"id":"b","kind":"node","label":"B","parentId":null}],"edges":[{"id":"xb","kind":"flow","source":"x","target":"b"}]}"#;
        let graph: Graph = serde_json::from_str(json).unwrap();
        let channel = LayoutOptions {
            routing_engine: RoutingEngine::Channel,
            ..LayoutOptions::default()
        };
        let result = crate::compute(&graph, None, &BTreeSet::new(), &channel).unwrap();
        assert!(
            result
                .routing_issues
                .iter()
                .any(|i| i.contains("circle outlines")),
            "{:?}",
            result.routing_issues
        );
        assert!(crate::compute(&graph, None, &BTreeSet::new(), &LayoutOptions::default()).is_ok());
    }
}

#[cfg(test)]
mod octilinear_detour_tests {
    use super::*;

    fn p(x: f64, y: f64) -> Point {
        Point { x, y }
    }

    #[test]
    fn a_slanted_segment_slides_its_end_along_the_axis_segment_next_to_it() {
        // (0,0) -> (400,300) then straight up to (400,-200): the corner moves up to (400,-400+0)... 45 degrees reaches y = -400.
        let path =
            octilinearize(&[p(0., 400.), p(400., 300.), p(400., -200.)], &|_, _| true).unwrap();
        assert_eq!(path.len(), 3, "no new bend: {path:?}");
        assert!(path.windows(2).all(|w| !slanted(&w[0], &w[1])), "{path:?}");
        assert_eq!(path[1], p(400., 0.));
    }

    #[test]
    fn a_slanted_segment_with_no_axis_neighbour_gets_a_bend_of_its_own() {
        let path = octilinearize(&[p(0., 0.), p(400., 300.)], &|_, _| true).unwrap();
        assert_eq!(path.len(), 3);
        assert!(path.windows(2).all(|w| !slanted(&w[0], &w[1])), "{path:?}");
    }

    #[test]
    fn nothing_is_chosen_that_the_clearance_refuses() {
        assert!(octilinearize(&[p(0., 0.), p(400., 300.)], &|_, _| false).is_none());
    }
}
