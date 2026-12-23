//! Bounded orthogonal lane search. This is a heuristic, not a complete path finder.
#[cfg(test)]
use arqlet_model::math::PortableMath;
use arqlet_model::StableSort;
pub mod channel;
pub mod fixed_tracks;

use arqlet_model::outline::Outline;
use arqlet_model::*;
use std::collections::{BTreeMap, BTreeSet};
const EPS: f64 = 1e-6;
fn horizontal(a: &Point, b: &Point) -> bool {
    (a.y - b.y).abs() < EPS
}
fn vertical(a: &Point, b: &Point) -> bool {
    (a.x - b.x).abs() < EPS
}
fn inside(v: f64, a: f64, b: f64) -> bool {
    v > a.min(b) + EPS && v < a.max(b) - EPS
}
/// Closed bounding box as [min x, min y, max x, max y].
type Bounds = [f64; 4];

fn route_bounds(route: &Route) -> Bounds {
    route.points.iter().fold(
        [
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        ],
        |b, p| [b[0].min(p.x), b[1].min(p.y), b[2].max(p.x), b[3].max(p.y)],
    )
}

fn rect_bounds(r: &Rect) -> Bounds {
    [r.x, r.y, r.x + r.width, r.y + r.height]
}

/// Conservative prefilter: closed boxes that touch are not apart, so no real interaction is skipped.
fn apart(a: &Bounds, b: &Bounds) -> bool {
    a[2] < b[0] || b[2] < a[0] || a[3] < b[1] || b[3] < a[1]
}

/// A route with its bounding box computed once, for repeated pairwise tests.
#[derive(Clone, Copy)]
struct Probe<'a> {
    route: &'a Route,
    bounds: Bounds,
}

fn probe(route: &Route) -> Probe<'_> {
    Probe {
        route,
        bounds: route_bounds(route),
    }
}

/// The points of a route without the interior points that continue in the same direction. A straight run split at a
/// vertex is one line, so a crossing at that vertex is an interior crossing of the run. Reversals are kept.
fn straight_points(points: &[Point]) -> Vec<Point> {
    let mut out: Vec<Point> = Vec::with_capacity(points.len());
    for p in points {
        if out
            .last()
            .is_some_and(|q| (q.x - p.x).abs() < EPS && (q.y - p.y).abs() < EPS)
        {
            continue;
        }
        while out.len() >= 2 && continues(&out[out.len() - 2], &out[out.len() - 1], p) {
            out.pop();
        }
        out.push(p.clone());
    }
    out
}

/// True when `b` lies between `a` and `c` on one line, moving the same way from `a` to `b` as from `b` to `c`.
fn continues(a: &Point, b: &Point, c: &Point) -> bool {
    let vertical = (a.x - b.x).abs() < EPS && (b.x - c.x).abs() < EPS;
    let horizontal = (a.y - b.y).abs() < EPS && (b.y - c.y).abs() < EPS;
    (vertical && (b.y - a.y) * (c.y - b.y) > 0.) || (horizontal && (b.x - a.x) * (c.x - b.x) > 0.)
}

impl std::ops::Deref for Probe<'_> {
    type Target = Route;
    fn deref(&self) -> &Route {
        self.route
    }
}

/// Strict interior crossings, excluding bend touches and shared endpoints.
/// Strict interior crossing of two routes. Straight runs split at a vertex count as one line, so a crossing at such a
/// vertex is found; the routing decisions (`score`, `route`) use `crosses_probe` on the points as drawn.
pub fn crosses(a: &Route, b: &Route) -> bool {
    crosses_points(
        &probe(a),
        &probe(b),
        &straight_points(&a.points),
        &straight_points(&b.points),
    )
}

fn crosses_probe(a: &Probe, b: &Probe) -> bool {
    crosses_points(a, b, &a.route.points, &b.route.points)
}

fn crosses_points(a: &Probe, b: &Probe, pa: &[Point], pb: &[Point]) -> bool {
    if apart(&a.bounds, &b.bounds) {
        return false;
    }
    pa.windows(2).any(|x| {
        pb.windows(2).any(|y| {
            if horizontal(&x[0], &x[1]) && vertical(&y[0], &y[1]) {
                inside(y[0].x, x[0].x, x[1].x) && inside(x[0].y, y[0].y, y[1].y)
            } else if vertical(&x[0], &x[1]) && horizontal(&y[0], &y[1]) {
                inside(x[0].x, y[0].x, y[1].x) && inside(y[0].y, x[0].y, x[1].y)
            } else if axis_aligned(&x[0], &x[1]) && axis_aligned(&y[0], &y[1]) {
                false
            } else {
                // A diagonal segment (a straight edge): the general strict crossing.
                strictly_crosses(&x[0], &x[1], &y[0], &y[1])
            }
        })
    })
}

fn axis_aligned(a: &Point, b: &Point) -> bool {
    horizontal(a, b) || vertical(a, b)
}

/// The side of the line `a`-`b` on which `c` lies: -1, 0 (on the line) or 1.
fn side(a: &Point, b: &Point, c: &Point) -> i8 {
    let d = (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x);
    if d > EPS {
        1
    } else if d < -EPS {
        -1
    } else {
        0
    }
}

/// Strict crossing of two segments in their interiors; touching and shared endpoints do not count.
fn strictly_crosses(a: &Point, b: &Point, c: &Point, d: &Point) -> bool {
    side(a, b, c) * side(a, b, d) < 0 && side(c, d, a) * side(c, d, b) < 0
}

pub fn shares_segment(a: &Route, b: &Route) -> bool {
    shares_probe(&probe(a), &probe(b))
}

fn shares_probe(a: &Probe, b: &Probe) -> bool {
    if apart(&a.bounds, &b.bounds) {
        return false;
    }
    shares_pairs(a, b)
}

/// Provisional: `shares_segment` without the test of the two routes' bounding boxes, that is whether some segment of `a` shares
/// a line with one of `b`. The test of the boxes is strict, so it can say "apart" for a segment whose own box lies a rounding
/// error away from `b`'s, when the box of the whole route `a` does not: a caller that asks segment by segment applies it to
/// the whole route itself.
pub fn shares_segment_unbounded(a: &Route, b: &Route) -> bool {
    shares_pairs(&probe(a), &probe(b))
}

fn shares_pairs(a: &Probe, b: &Probe) -> bool {
    let overlap =
        |a: f64, b: f64, c: f64, d: f64| a.max(b).min(c.max(d)) - a.min(b).max(c.min(d)) > EPS;
    a.points.windows(2).any(|x| {
        b.points.windows(2).any(|y| {
            if horizontal(&x[0], &x[1]) && horizontal(&y[0], &y[1]) && (x[0].y - y[0].y).abs() < EPS
            {
                overlap(x[0].x, x[1].x, y[0].x, y[1].x)
            } else if vertical(&x[0], &x[1])
                && vertical(&y[0], &y[1])
                && (x[0].x - y[0].x).abs() < EPS
            {
                overlap(x[0].y, x[1].y, y[0].y, y[1].y)
            } else {
                false
            }
        })
    })
}
pub fn hits(route: &Route, r: &Rect) -> bool {
    hits_probe(&probe(route), r)
}

/// Whether a route enters an obstacle outline: a rectangle as `hits`, a disc by any segment entering it (a segment through
/// the empty corner of the disc's box does not).
pub fn hits_outline(route: &Route, outline: &Outline) -> bool {
    hits_outline_probe(&probe(route), outline)
}

fn hits_outline_probe(route: &Probe, outline: &Outline) -> bool {
    hits_outline_points(&route.bounds, &route.points, outline)
}

/// `hits_outline` on points whose bounding box is `bounds`, so that a caller can test a segment without building a route.
fn hits_outline_points(bounds: &Bounds, points: &[Point], outline: &Outline) -> bool {
    match outline {
        Outline::Rect(r) => hits_points(bounds, points, r),
        Outline::Disc { .. } | Outline::Poly(_) => {
            if apart(bounds, &rect_bounds(&outline.bounds())) {
                return false;
            }
            points
                .windows(2)
                .any(|w| outline.segment_enters(w[0].x, w[0].y, w[1].x, w[1].y, 0.))
        }
    }
}

fn hits_probe(route: &Probe, r: &Rect) -> bool {
    hits_points(&route.bounds, &route.points, r)
}

fn hits_points(bounds: &Bounds, points: &[Point], r: &Rect) -> bool {
    if apart(bounds, &rect_bounds(r)) {
        return false;
    }
    points.windows(2).any(|w| {
        if horizontal(&w[0], &w[1]) {
            inside(w[0].y, r.y, r.y + r.height)
                && w[0].x.max(w[1].x) > r.x + EPS
                && w[0].x.min(w[1].x) < r.x + r.width - EPS
        } else if vertical(&w[0], &w[1]) {
            inside(w[0].x, r.x, r.x + r.width)
                && w[0].y.max(w[1].y) > r.y + EPS
                && w[0].y.min(w[1].y) < r.y + r.height - EPS
        } else {
            // An oblique segment (a straight edge) is judged on the outline itself: it hits when it enters the interior.
            Outline::Rect(r.clone()).segment_enters(w[0].x, w[0].y, w[1].x, w[1].y, 0.)
        }
    })
}
pub fn excluded(graph: &Graph, edge: &Edge) -> BTreeSet<String> {
    excluded_with(&parent_map(graph), edge)
}

/// Provisional: `excluded` for many edges of one graph, with the parent map built once.
pub struct Exclusions<'a> {
    info: NodeInfo<'a>,
    /// By node, the entry and exit times of a walk down the containment: a node lies inside another when it is entered
    /// between the other's entry and exit.
    span: BTreeMap<&'a str, (usize, usize)>,
}

impl<'a> Exclusions<'a> {
    pub fn new(graph: &'a Graph) -> Self {
        let info = parent_map(graph);
        let span = containment_spans(&info);
        Exclusions { info, span }
    }

    /// The same set as `excluded(graph, edge)`.
    pub fn of(&self, edge: &Edge) -> BTreeSet<String> {
        excluded_with(&self.info, edge)
    }

    /// Whether `id` is in `of(edge)`: an end of the edge or a container of one. Answered from the spans, without building the
    /// set (which holds every container of the ends: a long chain of nested containers made it as long as the chain).
    pub fn excludes(&self, edge: &Edge, id: &str) -> bool {
        in_spans(&self.span, edge, id)
    }

    /// `excludes` for one edge, with the spans of its ends found once: one lookup per question.
    pub fn excluder<'s>(&'s self, edge: &'s Edge) -> impl Fn(&str) -> bool + 's {
        let ends: Vec<(&str, Option<(usize, usize)>)> =
            [Some(edge.source.as_str()), edge.target.as_deref()]
                .into_iter()
                .flatten()
                .map(|end| (end, self.span.get(end).copied()))
                .collect();
        move |id| {
            let own = self.span.get(id).copied();
            ends.iter().any(|&(end, inner)| {
                end == id
                    || matches!(
                        (own, inner),
                        (Some(outer), Some(inner)) if outer.0 < inner.0 && inner.0 <= outer.1
                    )
            })
        }
    }
}

/// By node, the entry and exit times of a walk down the containment (iterative): a node lies inside another when it is entered
/// between the other's entry and exit.
fn containment_spans<'a>(info: &NodeInfo<'a>) -> BTreeMap<&'a str, (usize, usize)> {
    let mut children: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    let mut roots: Vec<&str> = Vec::new();
    for (&id, (parent, _, _)) in info {
        match parent.filter(|p| info.contains_key(p)) {
            Some(parent) => children.entry(parent).or_default().push(id),
            None => roots.push(id),
        }
    }
    let mut span = BTreeMap::new();
    let mut clock = 0usize;
    for root in roots {
        clock += 1;
        let mut walk = vec![(root, clock, 0usize)];
        while let Some(&(at, entry, next)) = walk.last() {
            if let Some(&child) = children.get(at).and_then(|c| c.get(next)) {
                walk.last_mut().expect("a frame").2 += 1;
                clock += 1;
                walk.push((child, clock, 0));
            } else {
                span.insert(at, (entry, clock));
                walk.pop();
            }
        }
    }
    span
}

/// Whether `id` is an end of `edge` or a container of one, by `containment_spans`: what `excluded_with` holds.
fn in_spans(span: &BTreeMap<&str, (usize, usize)>, edge: &Edge, id: &str) -> bool {
    [Some(edge.source.as_str()), edge.target.as_deref()]
        .into_iter()
        .flatten()
        .any(|end| {
            end == id
                || matches!(
                    (span.get(id), span.get(end)),
                    (Some(outer), Some(inner)) if outer.0 < inner.0 && inner.0 <= outer.1
                )
        })
}

/// Provisional: routes prepared once for many tests, so that `crosses`, `shares_segment` and `hits` on them do not rebuild
/// each route's bounds and straight runs per call. Each test gives the same answer as the free function.
pub struct PreparedRoutes<'a> {
    probes: Vec<Probe<'a>>,
    straight: Vec<Vec<Point>>,
}

impl<'a> PreparedRoutes<'a> {
    pub fn new(routes: &[&'a Route]) -> Self {
        PreparedRoutes {
            probes: routes.iter().map(|r| probe(r)).collect(),
            straight: routes.iter().map(|r| straight_points(&r.points)).collect(),
        }
    }

    /// `crosses(routes[i], routes[j])`.
    pub fn crosses(&self, i: usize, j: usize) -> bool {
        crosses_points(
            &self.probes[i],
            &self.probes[j],
            &self.straight[i],
            &self.straight[j],
        )
    }

    /// `shares_segment(routes[i], routes[j])`.
    pub fn shares_segment(&self, i: usize, j: usize) -> bool {
        shares_probe(&self.probes[i], &self.probes[j])
    }

    /// Every pair `(i, j)`, `i < j`, with `shares_segment(i, j)`, in no particular order. The same pairs as testing all of
    /// them: two routes share a segment only through a horizontal segment of each at (nearly) the same `y`, or a vertical
    /// one of each at the same `x`, so the segments are sorted by that coordinate and only routes with a segment within
    /// `EPS` of one another are tested (with `shares_segment` itself).
    pub fn sharing_pairs(&self) -> Vec<(usize, usize)> {
        let mut candidates: Vec<(usize, usize)> = Vec::new();
        for axis_is_y in [true, false] {
            // (coordinate of the segment's line, route)
            let mut lines: Vec<(f64, usize)> = Vec::new();
            for (i, p) in self.probes.iter().enumerate() {
                for w in p.route.points.windows(2) {
                    if axis_is_y && horizontal(&w[0], &w[1]) {
                        lines.push((w[0].y, i));
                    } else if !axis_is_y && vertical(&w[0], &w[1]) {
                        lines.push((w[0].x, i));
                    }
                }
            }
            lines.stable_sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            lines.dedup();
            for (at, &(line, i)) in lines.iter().enumerate() {
                for &(other, j) in &lines[at + 1..] {
                    if other - line >= EPS {
                        break;
                    }
                    if i != j {
                        candidates.push((i.min(j), i.max(j)));
                    }
                }
            }
        }
        candidates.sort_unstable();
        candidates.dedup();
        candidates.retain(|&(i, j)| shares_probe(&self.probes[i], &self.probes[j]));
        candidates
    }

    /// `hits(routes[i], r)`.
    pub fn hits(&self, i: usize, r: &Rect) -> bool {
        hits_probe(&self.probes[i], r)
    }

    /// `hits_outline(routes[i], outline)`.
    pub fn hits_outline(&self, i: usize, outline: &Outline) -> bool {
        hits_outline_probe(&self.probes[i], outline)
    }
}

/// The parent and the shape of every node, the two facts the router needs about a node.
type NodeInfo<'a> = BTreeMap<&'a str, (Option<&'a str>, NodeShape, Option<&'a Node>)>;

fn parent_map(graph: &Graph) -> NodeInfo<'_> {
    graph
        .nodes
        .iter()
        .map(|n| {
            // Provisional (#771): the node itself is kept for a shape with corners (the end of a route lies on its outline).
            let corners = matches!(n.shape, NodeShape::Triangle | NodeShape::Polygon).then_some(n);
            (n.id.as_str(), (n.parent_id.as_deref(), n.shape, corners))
        })
        .collect()
}

fn shape_in(info: &NodeInfo<'_>, id: &str) -> NodeShape {
    info.get(id)
        .map_or_else(NodeShape::default, |(_, shape, _)| *shape)
}

/// Provisional (#771): the corners in unit space of a triangle or polygon node (`Node::unit_outline`), `None` for the others.
fn corners_in(info: &NodeInfo<'_>, id: &str) -> Option<Vec<(f64, f64)>> {
    info.get(id)
        .and_then(|(_, _, node)| node.and_then(Node::unit_outline))
}

/// Endpoints and their ancestors. `parents` is precomputed by callers that test many edges.
fn excluded_with(parents: &NodeInfo<'_>, edge: &Edge) -> BTreeSet<String> {
    let mut ids = BTreeSet::new();
    for endpoint in [Some(edge.source.as_str()), edge.target.as_deref()] {
        let mut current = endpoint;
        while let Some(id) = current {
            ids.insert(id.to_string());
            current = parents.get(id).and_then(|(parent, _, _)| *parent);
        }
    }
    ids
}
pub fn length(route: &Route) -> f64 {
    route
        .points
        .windows(2)
        .map(|w| (w[0].x - w[1].x).abs() + (w[0].y - w[1].y).abs())
        .sum()
}
type Score = (usize, usize, usize, f64);

fn score(route: &Probe, obstacles: &[&Outline], grid: &RouteGrid, near: &mut Vec<usize>) -> Score {
    grid.near(&route.points, near);
    (
        obstacles
            .iter()
            .filter(|o| hits_outline_probe(route, o))
            .count(),
        near.iter()
            .filter(|s| shares_probe(route, &grid.probe(**s)))
            .count(),
        near.iter()
            .filter(|s| crosses_probe(route, &grid.probe(**s)))
            .count(),
        length(route) + 4. * route.points.len() as f64,
    )
}

/// Same ordering as `score`, but gives up as soon as the lexicographic prefix proves the candidate
/// is not strictly better than `limit`. The selected route is therefore identical to a full score.
fn better_score(
    route: &Probe,
    obstacles: &[&Outline],
    grid: &RouteGrid,
    near: &mut Vec<usize>,
    limit: &Score,
) -> Option<Score> {
    let mut hit = 0;
    for o in obstacles {
        if hits_outline_probe(route, o) {
            hit += 1;
            if hit > limit.0 {
                return None;
            }
        }
    }
    grid.near(&route.points, near);
    let mut shared = 0;
    for r in near.iter() {
        if shares_probe(route, &grid.probe(*r)) {
            shared += 1;
            if hit == limit.0 && shared > limit.1 {
                return None;
            }
        }
    }
    let mut crossed = 0;
    for r in near.iter() {
        if crosses_probe(route, &grid.probe(*r)) {
            crossed += 1;
            if hit == limit.0 && shared == limit.1 && crossed > limit.2 {
                return None;
            }
        }
    }
    let total = length(route) + 4. * route.points.len() as f64;
    let candidate = (hit, shared, crossed, total);
    (candidate < *limit).then_some(candidate)
}

/// The routes that occupy space while one edge is routed. The routes lie in a uniform grid by the boxes of their segments,
/// so a candidate is tested only against the routes that share a cell with one of its segments (the first lens spent a
/// quarter of its layout testing every candidate against every other route). The test of a pair stays the exact one
/// (`shares_probe`, `crosses_probe`); the grid only leaves out routes that cannot qualify, so every count is the one over
/// all routes. The boxes are widened by `EPS`, the tolerance of the tests of a pair.
struct RouteGrid {
    routes: Vec<Route>,
    bounds: Vec<Bounds>,
    active: Vec<bool>,
    /// The stamp of the last query that listed a route (one list per query without repeats).
    seen: Vec<std::cell::Cell<u64>>,
    stamp: std::cell::Cell<u64>,
    cells: Vec<Vec<u32>>,
    /// Routes with a segment over too many cells: listed for every query.
    always: Vec<u32>,
    origin: [f64; 2],
    cell: [f64; 2],
    /// Cells per axis.
    side: usize,
}

/// Most cells per axis of a `RouteGrid`; the grid has about three cells per axis for every square root of its routes.
const GRID: usize = 128;
/// A segment over more cells than this puts its route on the `always` list.
const GRID_WIDE: usize = 1024;

impl RouteGrid {
    /// A grid over the finite points of `extent_of` (the routes themselves are added with `insert`).
    fn new<'a>(extent_of: impl Iterator<Item = &'a Route>, count: usize) -> Self {
        // Small reroutes (an edit of a few routes) must not pay for a large grid.
        let side = ((3. * (count as f64).sqrt()).ceil() as usize).clamp(1, GRID);
        let mut lo = [f64::INFINITY; 2];
        let mut hi = [f64::NEG_INFINITY; 2];
        for route in extent_of {
            for p in &route.points {
                if p.x.is_finite() && p.y.is_finite() {
                    lo = [lo[0].min(p.x), lo[1].min(p.y)];
                    hi = [hi[0].max(p.x), hi[1].max(p.y)];
                }
            }
        }
        if lo[0] > hi[0] {
            lo = [0.; 2];
            hi = [1.; 2];
        }
        RouteGrid {
            routes: Vec::new(),
            bounds: Vec::new(),
            active: Vec::new(),
            seen: Vec::new(),
            stamp: std::cell::Cell::new(0),
            cells: vec![Vec::new(); side * side],
            always: Vec::new(),
            origin: lo,
            side,
            cell: [
                (hi[0] - lo[0]).max(1.) / side as f64,
                (hi[1] - lo[1]).max(1.) / side as f64,
            ],
        }
    }

    fn cell_of(&self, axis: usize, v: f64) -> usize {
        let t = ((v - self.origin[axis]) / self.cell[axis]).floor();
        if t.is_nan() {
            0
        } else {
            t.clamp(0., (self.side - 1) as f64) as usize
        }
    }

    /// The cell ranges `[x0, x1, y0, y1]` of a segment's box, widened by `EPS`.
    fn range(&self, a: &Point, b: &Point) -> [usize; 4] {
        [
            self.cell_of(0, a.x.min(b.x) - EPS),
            self.cell_of(0, a.x.max(b.x) + EPS),
            self.cell_of(1, a.y.min(b.y) - EPS),
            self.cell_of(1, a.y.max(b.y) + EPS),
        ]
    }

    /// Adds a route and returns its slot.
    fn insert(&mut self, route: Route) -> usize {
        let slot = self.routes.len();
        let id = u32::try_from(slot).expect("fewer than 2^32 routes");
        let mut wide = false;
        for w in route.points.windows(2) {
            let [x0, x1, y0, y1] = self.range(&w[0], &w[1]);
            if (x1 + 1).saturating_sub(x0) * (y1 + 1).saturating_sub(y0) > GRID_WIDE {
                wide = true;
                continue;
            }
            for cy in y0..=y1 {
                for cx in x0..=x1 {
                    let cell = &mut self.cells[cy * self.side + cx];
                    if cell.last() != Some(&id) {
                        cell.push(id);
                    }
                }
            }
        }
        if wide {
            self.always.push(id);
        }
        self.bounds.push(route_bounds(&route));
        self.routes.push(route);
        self.active.push(true);
        self.seen.push(std::cell::Cell::new(0));
        slot
    }

    /// The route no longer occupies space (its entries in the cells stay and are skipped).
    fn deactivate(&mut self, slot: usize) {
        self.active[slot] = false;
    }

    fn probe(&self, slot: usize) -> Probe<'_> {
        Probe {
            route: &self.routes[slot],
            bounds: self.bounds[slot],
        }
    }

    /// The routes in use.
    fn active_routes(&self) -> impl Iterator<Item = &Route> {
        self.routes
            .iter()
            .zip(&self.active)
            .filter(|(_, on)| **on)
            .map(|(route, _)| route)
    }

    /// Lists, once each, the routes in use that share a cell with a segment of `points`. Every route that shares a segment
    /// with, or crosses, a route of these points is in the list.
    fn near(&self, points: &[Point], out: &mut Vec<usize>) {
        out.clear();
        let stamp = self.stamp.get().wrapping_add(1);
        self.stamp.set(stamp);
        let mut take = |slot: u32| {
            let s = slot as usize;
            if self.active[s] && self.seen[s].get() != stamp {
                self.seen[s].set(stamp);
                out.push(s);
            }
        };
        for w in points.windows(2) {
            let [x0, x1, y0, y1] = self.range(&w[0], &w[1]);
            for cy in y0..=y1 {
                for cx in x0..=x1 {
                    for slot in &self.cells[cy * self.side + cx] {
                        take(*slot);
                    }
                }
            }
        }
        for slot in &self.always {
            take(*slot);
        }
    }
}

fn clean(mut route: Route) -> Route {
    route
        .points
        .dedup_by(|a, b| (a.x - b.x).abs() < EPS && (a.y - b.y).abs() < EPS);
    let mut i = 1;
    while i + 1 < route.points.len() {
        let a = &route.points[i - 1];
        let b = &route.points[i];
        let c = &route.points[i + 1];
        if (horizontal(a, b) && horizontal(b, c) && b.x >= a.x.min(c.x) && b.x <= a.x.max(c.x))
            || (vertical(a, b) && vertical(b, c) && b.y >= a.y.min(c.y) && b.y <= a.y.max(c.y))
        {
            route.points.remove(i);
        } else {
            i += 1;
        }
    }
    route
}
/// Routing parameters. `clearance` keeps routes away from other nodes' edges; `track` is the spacing
/// between parallel routes. The defaults reproduce the prototype's behaviour exactly.
#[derive(Clone, Copy, Debug)]
pub struct Params {
    pub clearance: f64,
    pub track: f64,
    /// Adds corridor centres as candidate tracks. Off by default: it changes the prototype's routes.
    pub corridors: bool,
    /// Spreads clusters of parallel segments to the track spacing after routing. Off by default.
    pub spread: bool,
    /// Distance of the candidate tracks beyond an obstacle boundary. The prototype uses 12; a required clearance uses the
    /// track spacing, because the obstacle is already inflated by the clearance.
    pub rail_offset: f64,
    /// The clearance kept from the edge's own nodes beyond the stub at its port (ADR 0005). Zero leaves the stubs and
    /// rails at the prototype's distances. With a value, the stub leaves the port at least this far and the rails
    /// beside an own node lie beyond it.
    pub own_clearance: f64,
    /// Provisional (#203): when the grid of the whole view is over the limit of the repair search, the sparse grid of
    /// the whole view (`sparse_lines`) is searched, with a cost per bend. Off by default: it changes the routes of views
    /// over the limit.
    pub sparse_grid: bool,
    /// Provisional (#1146): without `sparse_grid`, the sparse grid is the last means for a route the windows found no way
    /// for. Set by the repair for a view with containers (organic areas with groups above about 100 nodes kept routes
    /// through other containers' contents); a view without containers keeps the windows only, because there the detours
    /// cost many crossings (`sparseRepairGrid` switches the sparse grid on for it, first), until a single pass (#398) does better.
    pub sparse_last: bool,
}
impl Default for Params {
    fn default() -> Self {
        Self {
            clearance: 0.,
            track: 6.,
            corridors: false,
            spread: false,
            rail_offset: 12.,
            own_clearance: 0.,
            sparse_grid: false,
            sparse_last: false,
        }
    }
}

/// A node's rectangle as an obstacle. Endpoints of the routed edge keep their true body, so the stub
/// leaving a port is not judged against its own node.
fn obstacle(id: &str, rect: &Rect, shape: NodeShape, edge: &Edge, params: Params) -> Outline {
    obstacle_corners(id, rect, shape, None, edge, params)
}

/// `obstacle` for a node that may have corners in unit space (#771): an end of the edge is the polygon itself, so that the
/// stub from a port on the outline is not judged against the node's box; any other node is its box.
fn obstacle_corners(
    id: &str,
    rect: &Rect,
    shape: NodeShape,
    corners: Option<&[(f64, f64)]>,
    edge: &Edge,
    params: Params,
) -> Outline {
    let end = id == edge.source || edge.target.as_deref() == Some(id);
    match corners {
        Some(_) if end => Outline::of_corners(shape, corners, rect),
        _ => obstacle_with(end, rect, shape, params),
    }
}

/// `obstacle` for a box that is (`end`) or is not one of the edge's ends.
fn obstacle_with(end: bool, rect: &Rect, shape: NodeShape, params: Params) -> Outline {
    if params.clearance <= 0. || end {
        return Outline::of(shape, rect);
    }
    // The clearance grows the box, and a circle's disc inscribed in it grows by the same amount.
    Outline::of(
        shape,
        &Rect {
            x: rect.x - params.clearance,
            y: rect.y - params.clearance,
            width: rect.width + 2. * params.clearance,
            height: rect.height + 2. * params.clearance,
        },
    )
}

pub fn improve(graph: &Graph, rects: &BTreeMap<String, Rect>, routes: &[Route]) -> Vec<Route> {
    improve_with(graph, rects, routes, Params::default())
}

/// Removes spikes: a route that doubles back onto its own previous segment gains nothing and adds two
/// bends. Only points that lie on the previous segment are removed, so the drawn geometry is unchanged
/// apart from the retraced part.
pub fn simplify(routes: Vec<Route>) -> Vec<Route> {
    routes
        .into_iter()
        .map(|mut route| {
            route.points = simplify_points(&route.points);
            route
        })
        .collect()
}

fn simplify_points(points: &[Point]) -> Vec<Point> {
    const EPS: f64 = 1e-6;
    let same = |a: &Point, b: &Point| (a.x - b.x).abs() < EPS && (a.y - b.y).abs() < EPS;
    let mut out: Vec<Point> = Vec::with_capacity(points.len());
    for p in points {
        if out.last().is_some_and(|q| same(q, p)) {
            continue;
        }
        out.push(p.clone());
        while out.len() >= 3 {
            let n = out.len();
            let (a, b, c) = (&out[n - 3], &out[n - 2], &out[n - 1]);
            let (ab, ac) = ((b.x - a.x, b.y - a.y), (c.x - a.x, c.y - a.y));
            let collinear = (ab.0 * ac.1 - ab.1 * ac.0).abs() < EPS;
            let within = ab.0 * ac.0 + ab.1 * ac.1 >= -EPS
                && ac.0 * ac.0 + ac.1 * ac.1 <= ab.0 * ab.0 + ab.1 * ab.1 + EPS;
            if !(collinear && within) {
                break;
            }
            // c lies on the segment a-b: the route retraces b, so b is removed.
            out.remove(n - 2);
            if out.len() >= 2 && same(&out[out.len() - 2], &out[out.len() - 1]) {
                out.pop();
            }
        }
    }
    out
}

pub fn improve_with(
    graph: &Graph,
    rects: &BTreeMap<String, Rect>,
    routes: &[Route],
    params: Params,
) -> Vec<Route> {
    improve_until(graph, rects, routes, params, &|| false)
        .expect("a search without a stop signal cannot be interrupted")
}

/// `improve_with` with checkpoints: `stop` is read before every route and between the passes. An interrupted run
/// returns `Stopped` and no partial route set.
pub fn improve_until(
    graph: &Graph,
    rects: &BTreeMap<String, Rect>,
    routes: &[Route],
    params: Params,
    stop: &dyn Fn() -> bool,
) -> Result<Vec<Route>, channel::Stopped> {
    improve_until_counted(
        graph,
        rects,
        routes,
        params,
        stop,
        &mut channel::SearchCounters::default(),
    )
}

/// `improve_until` that also adds the work it performs to `counters`. The counters are updated as the work happens, so
/// an interrupted run keeps the work it had already done.
pub fn improve_until_counted(
    graph: &Graph,
    rects: &BTreeMap<String, Rect>,
    routes: &[Route],
    params: Params,
    stop: &dyn Fn() -> bool,
    counters: &mut channel::SearchCounters,
) -> Result<Vec<Route>, channel::Stopped> {
    improve_until_counted_with_fixed(graph, rects, routes, &[], params, stop, counters)
}

/// `improve_until_counted` with fixed segments: routes that are not re-routed but occupy space. Each candidate of `routes`
/// pays for its crossings with them, including diagonal segments of straight edges. The fixed routes are not in the result.
pub fn improve_until_counted_with_fixed(
    graph: &Graph,
    rects: &BTreeMap<String, Rect>,
    routes: &[Route],
    fixed: &[Route],
    params: Params,
    stop: &dyn Fn() -> bool,
    counters: &mut channel::SearchCounters,
) -> Result<Vec<Route>, channel::Stopped> {
    Ok(simplify(improve_raw(
        graph, rects, routes, fixed, params, stop, counters,
    )?))
}

fn improve_raw(
    graph: &Graph,
    rects: &BTreeMap<String, Rect>,
    routes: &[Route],
    fixed: &[Route],
    params: Params,
    stop: &dyn Fn() -> bool,
    counters: &mut channel::SearchCounters,
) -> Result<Vec<Route>, channel::Stopped> {
    let parents = parent_map(graph);
    let cache = PassObstacles::new(rects, &parents, params);
    let first = improve_pass(
        graph, rects, &parents, &cache, routes, fixed, false, params, stop, counters,
    )?;
    let second = improve_pass(
        graph, rects, &parents, &cache, &first, fixed, true, params, stop, counters,
    )?;
    if stop() {
        return Err(channel::Stopped);
    }
    let routed = repair_with_counted(graph, rects, &second, params, counters);
    if !params.spread {
        return Ok(routed);
    }
    if stop() {
        return Err(channel::Stopped);
    }
    let spread = spread_tracks(graph, rects, &routed, params);
    if stop() {
        return Err(channel::Stopped);
    }
    // The separation builds its groups once, so the moves of one group can bring back an overlap in another. The
    // overlaps that remain are resolved one by one, and only by moves that lower the overlap count (ADR 0005).
    let r = resolve_overlaps(graph, rects, &spread, params);
    Ok(r)
}

/// Rounds of the overlap resolution in one routing run.
const OVERLAP_ROUNDS: usize = 8;

/// The free span of a corridor around a segment: the nearest obstacle boundary on each side (clearance included, the
/// own clearance for the edge's own nodes) over the segment's range. Obstacles that contain the segment's line are
/// ignored: the segment already violates them and cannot be judged by a span.
#[allow(clippy::too_many_arguments)]
fn corridor_span(
    edge: &Edge,
    excluded: &BTreeSet<String>,
    obstacles: &[(String, Rect)],
    info: &NodeInfo<'_>,
    params: Params,
    horizontal_segment: bool,
    line: f64,
    range: (f64, f64),
) -> (f64, f64) {
    let mut floor = f64::NEG_INFINITY;
    let mut ceiling = f64::INFINITY;
    for (id, rect) in obstacles {
        let endpoint = id == &edge.source || edge.target.as_deref() == Some(id.as_str());
        if !(endpoint || !excluded.contains(id.as_str())) {
            continue;
        }
        let outline = obstacle_corners(
            id,
            rect,
            info.get(id.as_str())
                .map_or_else(NodeShape::default, |(_, s, _)| *s),
            corners_in(info, id).as_deref(),
            edge,
            params,
        );
        let mut b = outline.bounds();
        if endpoint && params.own_clearance > 0. {
            b = Rect {
                x: b.x - params.own_clearance,
                y: b.y - params.own_clearance,
                width: b.width + 2. * params.own_clearance,
                height: b.height + 2. * params.own_clearance,
            };
        }
        let (along0, along1, across0, across1) = if horizontal_segment {
            (b.x, b.x + b.width, b.y, b.y + b.height)
        } else {
            (b.y, b.y + b.height, b.x, b.x + b.width)
        };
        if along1.min(range.1) - along0.max(range.0) <= EPS {
            continue;
        }
        if across1 <= line + EPS {
            floor = floor.max(across1);
        } else if across0 >= line - EPS {
            ceiling = ceiling.min(across0);
        }
    }
    (floor, ceiling)
}

/// #229: the nodes of a drawing in a uniform grid over their boxes, so that the overlap resolution tests a route only
/// against the obstacles near it, not against every node. The grid gives a superset of the obstacles that can matter, and
/// each of them is tested exactly as before, so every count and every span is the one the scan over all nodes gives. A box
/// or a query whose two edges on an axis are in either order spans both; one with a NaN edge spans the whole axis (the
/// tests compare with NaN, or drop it in `f64::min`/`max`, so such a box can still count).
struct ObstacleGrid {
    x0: f64,
    y0: f64,
    cell: f64,
    cols: usize,
    rows: usize,
    /// The nodes (by their index in the order of the boxes) whose box, grown by the margin, meets each cell; row-major.
    cells: Vec<Vec<u32>>,
}

impl ObstacleGrid {
    /// Cells per side of the grid at most.
    const SIDE: f64 = 64.;

    /// `boxes`: every node's box already grown by the largest margin an outline of it can have.
    fn new(boxes: &[Bounds]) -> Self {
        let (mut x0, mut y0, mut x1, mut y1) = (
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        );
        for b in boxes {
            for x in [b[0], b[2]].into_iter().filter(|v| v.is_finite()) {
                x0 = x0.min(x);
                x1 = x1.max(x);
            }
            for y in [b[1], b[3]].into_iter().filter(|v| v.is_finite()) {
                y0 = y0.min(y);
                y1 = y1.max(y);
            }
        }
        if !(x0.is_finite() && y0.is_finite() && x1.is_finite() && y1.is_finite()) {
            (x0, y0, x1, y1) = (0., 0., 1., 1.);
        }
        let cell = ((x1 - x0).max(y1 - y0) / Self::SIDE).max(1.);
        let cols = (((x1 - x0) / cell).floor() as usize + 1).min(Self::SIDE as usize + 1);
        let rows = (((y1 - y0) / cell).floor() as usize + 1).min(Self::SIDE as usize + 1);
        let mut grid = ObstacleGrid {
            x0,
            y0,
            cell,
            cols,
            rows,
            cells: vec![Vec::new(); cols * rows],
        };
        for (n, b) in boxes.iter().enumerate() {
            let (c0, c1) = grid.cols_of(b[0], b[2]);
            let (r0, r1) = grid.rows_of(b[1], b[3]);
            for r in r0..=r1 {
                for c in c0..=c1 {
                    grid.cells[r * cols + c].push(n as u32);
                }
            }
        }
        grid
    }

    /// The column of `x`, clamped to the grid: monotone in `x`, so two closed ranges that meet share a column.
    fn col(&self, x: f64) -> usize {
        ((x - self.x0) / self.cell)
            .floor()
            .max(0.)
            .min((self.cols - 1) as f64) as usize
    }

    fn row(&self, y: f64) -> usize {
        ((y - self.y0) / self.cell)
            .floor()
            .max(0.)
            .min((self.rows - 1) as f64) as usize
    }

    /// The columns between the edges `a` and `b` in either order; all of them when one is NaN.
    fn cols_of(&self, a: f64, b: f64) -> (usize, usize) {
        if a.is_nan() || b.is_nan() {
            (0, self.cols - 1)
        } else {
            (self.col(a.min(b)), self.col(a.max(b)))
        }
    }

    /// The rows between the edges `a` and `b` in either order; all of them when one is NaN.
    fn rows_of(&self, a: f64, b: f64) -> (usize, usize) {
        if a.is_nan() || b.is_nan() {
            (0, self.rows - 1)
        } else {
            (self.row(a.min(b)), self.row(a.max(b)))
        }
    }

    /// Calls `f` with every node whose grown box may meet the closed box `b`, the first time `scratch` meets it.
    /// `strip` widens the box across to the whole grid: `Some(true)` all rows (a horizontal segment's corridor), `Some(false)`
    /// all columns.
    fn visit(
        &self,
        b: &Bounds,
        strip: Option<bool>,
        scratch: &mut Stamps,
        mut f: impl FnMut(usize),
    ) {
        let (c0, c1) = if strip == Some(false) {
            (0, self.cols - 1)
        } else {
            self.cols_of(b[0], b[2])
        };
        let (r0, r1) = if strip == Some(true) {
            (0, self.rows - 1)
        } else {
            self.rows_of(b[1], b[3])
        };
        for r in r0..=r1 {
            for c in c0..=c1 {
                for &n in &self.cells[r * self.cols + c] {
                    if scratch.first(n as usize) {
                        f(n as usize);
                    }
                }
            }
        }
    }
}

/// Marks for a scan that meets items more than once: `first` is true the first time an item is met since `next`.
struct Stamps {
    epoch: u64,
    seen: Vec<u64>,
    /// A list to reuse between scans.
    found: Vec<u32>,
}

impl Stamps {
    fn new(items: usize) -> Self {
        Stamps {
            epoch: 0,
            seen: vec![0; items],
            found: Vec::new(),
        }
    }

    fn next(&mut self) {
        self.epoch += 1;
    }

    fn first(&mut self, item: usize) -> bool {
        let new = self.seen[item] != self.epoch;
        self.seen[item] = self.epoch;
        new
    }
}

/// The nodes of the overlap resolution: ids, boxes and shapes in the order of `rects`, and their grid.
struct OverlapNodes<'a> {
    ids: Vec<&'a str>,
    rects: Vec<&'a Rect>,
    shapes: Vec<NodeShape>,
    /// The corners in unit space of a triangle or polygon node (#771), `None` for the others.
    corners: Vec<Option<Vec<(f64, f64)>>>,
    grid: ObstacleGrid,
}

impl<'a> OverlapNodes<'a> {
    fn new(rects: &'a BTreeMap<String, Rect>, info: &NodeInfo<'_>, params: Params) -> Self {
        let ids: Vec<&str> = rects.keys().map(String::as_str).collect();
        let boxes: Vec<&Rect> = rects.values().collect();
        let shapes: Vec<NodeShape> = ids
            .iter()
            .map(|id| info.get(id).map_or_else(NodeShape::default, |(_, s, _)| *s))
            .collect();
        let corners: Vec<Option<Vec<(f64, f64)>>> =
            ids.iter().map(|id| corners_in(info, id)).collect();
        // An outline is the box or its disc, grown by the clearance, or (in a corridor) by the own clearance, never by more:
        // the grid holds the extent of the box and of the outline of its shape on each axis (both edges, in either order),
        // grown by the larger clearance. The pad beyond it absorbs the rounding of those sums: one unit, and a few units in
        // the last place of the coordinates, so it holds at any magnitude. An axis with a NaN edge stays NaN (the whole
        // axis, `ObstacleGrid`).
        let reach = params.clearance.max(params.own_clearance).max(0.);
        let extent = |edges: [f64; 4]| -> (f64, f64) {
            if edges.iter().any(|v| v.is_nan()) {
                return (f64::NAN, f64::NAN);
            }
            let lo = edges.iter().copied().fold(f64::INFINITY, f64::min);
            let hi = edges.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            let pad = reach + 1. + 8. * f64::EPSILON * (lo.abs().max(hi.abs()) + reach);
            (lo - pad, hi + pad)
        };
        let grown: Vec<Bounds> = boxes
            .iter()
            .zip(&shapes)
            .map(|(r, shape)| {
                let o = Outline::of(*shape, r).bounds();
                let (x0, x1) = extent([r.x, r.x + r.width, o.x, o.x + o.width]);
                let (y0, y1) = extent([r.y, r.y + r.height, o.y, o.y + o.height]);
                [x0, y0, x1, y1]
            })
            .collect();
        OverlapNodes {
            ids,
            rects: boxes,
            shapes,
            corners,
            grid: ObstacleGrid::new(&grown),
        }
    }
}

/// The obstacles of one edge for the overlap resolution, built once: the outlines of the nodes it may not cross (its own
/// endpoints and every node that is not excluded for it), in the order of the nodes, as `obstacle` gives them.
struct EdgeObstacles {
    outlines: Vec<Outline>,
    /// The box of each outline as a corridor bounds it: grown by the own clearance for the edge's own nodes.
    spans: Vec<Rect>,
    /// For each node, the index of its outline, or `u32::MAX` for a node the edge may cross.
    slot: Vec<u32>,
    /// The outlines that are discs: always tested, not looked up in the grid.
    discs: Vec<u32>,
}

impl EdgeObstacles {
    fn new(edge: &Edge, info: &NodeInfo<'_>, nodes: &OverlapNodes<'_>, params: Params) -> Self {
        let skip = excluded_with(info, edge);
        let mut built = EdgeObstacles {
            outlines: Vec::new(),
            spans: Vec::new(),
            slot: vec![u32::MAX; nodes.ids.len()],
            discs: Vec::new(),
        };
        for (n, id) in nodes.ids.iter().enumerate() {
            let endpoint = *id == edge.source || edge.target.as_deref() == Some(*id);
            if !(endpoint || !skip.contains(*id)) {
                continue;
            }
            let outline = obstacle_corners(
                id,
                nodes.rects[n],
                nodes.shapes[n],
                nodes.corners[n].as_deref(),
                edge,
                params,
            );
            let mut b = outline.bounds();
            if endpoint && params.own_clearance > 0. {
                b = Rect {
                    x: b.x - params.own_clearance,
                    y: b.y - params.own_clearance,
                    width: b.width + 2. * params.own_clearance,
                    height: b.height + 2. * params.own_clearance,
                };
            }
            let k = built.outlines.len() as u32;
            if matches!(outline, Outline::Disc { .. } | Outline::Poly(_)) {
                built.discs.push(k);
            }
            built.slot[n] = k;
            built.outlines.push(outline);
            built.spans.push(b);
        }
        built
    }

    /// How many of the outlines `route` hits (`hits_outline`), the count a test of every outline gives. A rectangle is hit
    /// only by an axis-parallel segment that runs inside it, so its box meets the segment's box and the grid finds it;
    /// discs and routes with an oblique segment are tested against every outline concerned.
    fn hits(&self, route: &Route, nodes: &OverlapNodes<'_>, scratch: &mut Stamps) -> usize {
        let p = probe(route);
        if route
            .points
            .windows(2)
            .any(|w| !horizontal(&w[0], &w[1]) && !vertical(&w[0], &w[1]))
        {
            return self
                .outlines
                .iter()
                .filter(|o| hits_outline_probe(&p, o))
                .count();
        }
        let mut count = self
            .discs
            .iter()
            .filter(|k| hits_outline_probe(&p, &self.outlines[**k as usize]))
            .count();
        scratch.next();
        for w in route.points.windows(2) {
            let b = [
                w[0].x.min(w[1].x),
                w[0].y.min(w[1].y),
                w[0].x.max(w[1].x),
                w[0].y.max(w[1].y),
            ];
            nodes.grid.visit(&b, None, scratch, |n| {
                let k = self.slot[n];
                if k != u32::MAX {
                    let outline = &self.outlines[k as usize];
                    if matches!(outline, Outline::Rect(_)) && hits_outline_probe(&p, outline) {
                        count += 1;
                    }
                }
            });
        }
        count
    }

    /// The free span of a corridor around a segment: the nearest obstacle boundary on each side (clearance included, the
    /// own clearance for the edge's own nodes) over the segment's range. Obstacles that contain the segment's line are
    /// ignored: the segment already violates them and cannot be judged by a span. The result of `corridor_span`.
    fn corridor(
        &self,
        nodes: &OverlapNodes<'_>,
        scratch: &mut Stamps,
        horizontal_segment: bool,
        line: f64,
        range: (f64, f64),
    ) -> (f64, f64) {
        let mut span = (f64::NEG_INFINITY, f64::INFINITY);
        self.narrow(nodes, scratch, horizontal_segment, line, range, &mut span);
        span
    }

    /// Narrows `span` (floor, ceiling) by the obstacles beside `line` over `range`, as a scan of the outlines in their order
    /// does. Only obstacles that overlap the range along the segment count, and the grid's strip over the range holds all
    /// of them; they are met in the order of the outlines, so the same comparisons run in the same order.
    fn narrow(
        &self,
        nodes: &OverlapNodes<'_>,
        scratch: &mut Stamps,
        horizontal_segment: bool,
        line: f64,
        range: (f64, f64),
        span: &mut (f64, f64),
    ) {
        let strip = if horizontal_segment {
            [range.0, 0., range.1, 0.]
        } else {
            [0., range.0, 0., range.1]
        };
        let mut found = std::mem::take(&mut scratch.found);
        found.clear();
        scratch.next();
        nodes
            .grid
            .visit(&strip, Some(horizontal_segment), scratch, |n| {
                let k = self.slot[n];
                if k != u32::MAX {
                    found.push(k);
                }
            });
        found.sort_unstable();
        let (floor, ceiling) = span;
        for k in &found {
            let b = &self.spans[*k as usize];
            let (along0, along1, across0, across1) = if horizontal_segment {
                (b.x, b.x + b.width, b.y, b.y + b.height)
            } else {
                (b.y, b.y + b.height, b.x, b.x + b.width)
            };
            if along1.min(range.1) - along0.max(range.0) <= EPS {
                continue;
            }
            if across1 <= line + EPS {
                *floor = floor.max(across1);
            } else if across0 >= line - EPS {
                *ceiling = ceiling.min(across0);
            }
        }
        scratch.found = found;
    }
}

/// The obstacles of each route's edge, built when the route is first searched (#229).
struct EdgeObstacleCache<'a, 'b> {
    nodes: &'b OverlapNodes<'a>,
    info: &'b NodeInfo<'a>,
    params: Params,
    built: Vec<Option<std::rc::Rc<EdgeObstacles>>>,
}

impl EdgeObstacleCache<'_, '_> {
    fn of(&mut self, index: usize, edge: &Edge) -> std::rc::Rc<EdgeObstacles> {
        if self.built[index].is_none() {
            self.built[index] = Some(std::rc::Rc::new(EdgeObstacles::new(
                edge,
                self.info,
                self.nodes,
                self.params,
            )));
        }
        self.built[index].clone().expect("built above")
    }
}

/// #156: the axis-parallel segments of routes by their line, so the routes a route shares a segment with (as
/// `shares_segment` decides it: collinear within `EPS`, overlapping by more than `EPS`) are found without comparing it with
/// every route. Kept up to date as routes move (`remove`, `insert`).
#[derive(Default)]
struct SegmentIndex {
    /// Horizontal segments by the floor of their y, vertical ones by the floor of their x: (route, line, from, to). #229: a
    /// segment is listed under every floor its line takes within twice `EPS` (one or two), so a segment within `EPS` of it is
    /// found under the floor of its own line alone.
    horizontal: BTreeMap<i64, Vec<(usize, f64, f64, f64)>>,
    vertical: BTreeMap<i64, Vec<(usize, f64, f64, f64)>>,
}

impl SegmentIndex {
    fn of(routes: &[Route]) -> Self {
        let mut index = SegmentIndex::default();
        for (j, route) in routes.iter().enumerate() {
            index.insert(j, route);
        }
        index
    }

    /// The segments of `route`, each as (horizontal?, line, from, to) the way `shares_probe` compares them: a segment that
    /// is both (shorter than `EPS`) is listed as both; it overlaps nothing by more than `EPS`.
    fn segments(route: &Route) -> impl Iterator<Item = (bool, f64, f64, f64)> + '_ {
        route.points.windows(2).flat_map(|w| {
            let h = horizontal(&w[0], &w[1]).then_some((true, w[0].y, w[0].x, w[1].x));
            let v = vertical(&w[0], &w[1]).then_some((false, w[0].x, w[0].y, w[1].y));
            h.into_iter().chain(v)
        })
    }

    fn key(line: f64) -> i64 {
        line.floor() as i64
    }

    /// The floors under which a segment on `line` is listed.
    fn keys(line: f64) -> std::ops::RangeInclusive<i64> {
        Self::key(line - 2. * EPS)..=Self::key(line + 2. * EPS)
    }

    fn insert(&mut self, j: usize, route: &Route) {
        for (h, line, a, b) in Self::segments(route) {
            let map = if h {
                &mut self.horizontal
            } else {
                &mut self.vertical
            };
            for k in Self::keys(line) {
                map.entry(k).or_default().push((j, line, a, b));
            }
        }
    }

    fn remove(&mut self, j: usize, route: &Route) {
        for (h, line, _, _) in Self::segments(route) {
            let map = if h {
                &mut self.horizontal
            } else {
                &mut self.vertical
            };
            for key in Self::keys(line) {
                if let Some(list) = map.get_mut(&key) {
                    list.retain(|(k, ..)| *k != j);
                }
            }
        }
    }

    /// The routes (ascending, each once) other than those `skip` names that share a segment with `route`.
    fn sharing(&self, route: &Route, skip: impl Fn(usize) -> bool) -> Vec<usize> {
        let overlap =
            |a: f64, b: f64, c: f64, d: f64| a.max(b).min(c.max(d)) - a.min(b).max(c.min(d)) > EPS;
        let mut found = Vec::new();
        for (h, line, a, b) in Self::segments(route) {
            let map = if h { &self.horizontal } else { &self.vertical };
            if let Some(list) = map.get(&Self::key(line)) {
                for &(j, other, c, d) in list {
                    if !skip(j) && (line - other).abs() < EPS && overlap(a, b, c, d) {
                        found.push(j);
                    }
                }
            }
        }
        found.sort_unstable();
        found.dedup();
        found
    }

    /// `sharing(route, skip).len()`, counted with `seen` instead of a sorted list (#229).
    fn sharing_count(
        &self,
        route: &Route,
        seen: &mut Stamps,
        skip: impl Fn(usize) -> bool,
    ) -> usize {
        let overlap =
            |a: f64, b: f64, c: f64, d: f64| a.max(b).min(c.max(d)) - a.min(b).max(c.min(d)) > EPS;
        let mut count = 0;
        seen.next();
        for (h, line, a, b) in Self::segments(route) {
            let map = if h { &self.horizontal } else { &self.vertical };
            if let Some(list) = map.get(&Self::key(line)) {
                for &(j, other, c, d) in list {
                    if !skip(j)
                        && (line - other).abs() < EPS
                        && overlap(a, b, c, d)
                        && seen.first(j)
                    {
                        count += 1;
                    }
                }
            }
        }
        count
    }
}

/// Resolves the exact overlaps that remain after the track separation. An interior segment of an overlapping route moves
/// to another track of its corridor; the move is kept only when the route then overlaps fewer routes, keeps its stub
/// directions and has no more hits on nodes it may not cross. Every kept move lowers the number of overlapping pairs, so
/// the rounds end; what cannot be resolved stays and is reported by the metrics.
fn resolve_overlaps(
    graph: &Graph,
    rects: &BTreeMap<String, Rect>,
    routes: &[Route],
    params: Params,
) -> Vec<Route> {
    let edges: BTreeMap<_, _> = graph.edges.iter().map(|e| (e.id.as_str(), e)).collect();
    let info = parent_map(graph);
    // #229: the nodes in a grid, and each edge's obstacles built once, so that the hits and corridors of the candidates are
    // tested against the nodes near them (the same counts and spans as a test of every node).
    let nodes = OverlapNodes::new(rects, &info, params);
    let mut obstacles = EdgeObstacleCache {
        nodes: &nodes,
        info: &info,
        params,
        built: vec![None; routes.len()],
    };
    let mut scratch = Stamps::new(nodes.ids.len());
    let mut result = routes.to_vec();
    // #156: the routes' bounds, kept up to date as routes move; an overlap is tested only where the bounds meet
    // (`shares_probe` tests them first, so the count is the same).
    let mut bounds: Vec<Bounds> = result.iter().map(route_bounds).collect();
    // #156: a route for which no move was found is not searched again until a route moves near it. Its search depends on
    // the route, its partners and the routes their moves (6 tracks at most) can meet, all inside `region`; a move whose old
    // or new bounds meet that region forgets it. So the result is the one a search every round gives.
    let reach = 6. * params.track + 2. * EPS;
    let grow = |b: &Bounds| [b[0] - reach, b[1] - reach, b[2] + reach, b[3] + reach];
    let mut stuck: Vec<Option<Bounds>> = vec![None; result.len()];
    // The candidate moves of a route at a segment (`shifted_candidates`), kept until the route moves.
    let mut moves: MoveCache = BTreeMap::new();
    // The routes each of those moves shares a segment with, kept until a route moves near them (#229).
    let mut lists: ListCache = BTreeMap::new();
    let forget = |stuck: &mut Vec<Option<Bounds>>, moved: &[Bounds]| {
        for entry in stuck.iter_mut() {
            if entry.is_some_and(|region| moved.iter().any(|b| !apart(&region, b))) {
                *entry = None;
            }
        }
    };
    // The routes sharing a segment, from the segment index (the same count `shares_segment` gives).
    let mut segments = SegmentIndex::of(&result);
    let mut shared = Stamps::new(result.len());
    for _ in 0..OVERLAP_ROUNDS {
        let mut changed = false;
        for index in 0..result.len() {
            if result[index].bundle_of.is_some() || result[index].points.len() < 4 {
                continue;
            }
            if stuck[index].is_some() {
                continue;
            }
            let current = segments.sharing_count(&result[index], &mut shared, |j| {
                j == index || result[j].bundle_of.is_some()
            });
            if current == 0 {
                continue;
            }
            let Some(edge) = edges.get(result[index].id.as_str()) else {
                continue;
            };
            // The obstacles this route may not cross, built once for all its candidates.
            let own = obstacles.of(index, edge);
            let hits_before = own.hits(&result[index], &nodes, &mut scratch);
            let stubs_before = stub_signs(&result[index]);
            let mut best: Option<(usize, f64, Route)> = None;
            for si in 1..result[index].points.len() - 2 {
                let (a, b) = (&result[index].points[si], &result[index].points[si + 1]);
                let horizontal_segment = horizontal(a, b);
                if !horizontal_segment && !vertical(a, b) {
                    continue;
                }
                let line = if horizontal_segment { a.y } else { a.x };
                let range = if horizontal_segment {
                    (a.x.min(b.x), a.x.max(b.x))
                } else {
                    (a.y.min(b.y), a.y.max(b.y))
                };
                let (floor, ceiling) =
                    own.corridor(&nodes, &mut scratch, horizontal_segment, line, range);
                for step in 1..=6 {
                    for sign in [-1., 1.] {
                        let shift = sign * step as f64 * params.track;
                        let target = line + shift;
                        if target < floor - EPS || target > ceiling + EPS {
                            continue;
                        }
                        let mut candidate = result[index].clone();
                        if horizontal_segment {
                            candidate.points[si].y = target;
                            candidate.points[si + 1].y = target;
                        } else {
                            candidate.points[si].x = target;
                            candidate.points[si + 1].x = target;
                        }
                        // #229: the overlap count first, the cheaper test that rejects most candidates; a candidate is
                        // kept only when every test passes, so their order does not change which one is kept.
                        let count = segments.sharing_count(&candidate, &mut shared, |j| {
                            j == index || result[j].bundle_of.is_some()
                        });
                        if count < current
                            && best
                                .as_ref()
                                .is_none_or(|(c, s, _)| (count, shift.abs()) < (*c, *s))
                            && stub_signs(&candidate) == stubs_before
                            && own.hits(&candidate, &nodes, &mut scratch) <= hits_before
                        {
                            best = Some((count, shift.abs(), candidate));
                        }
                    }
                }
            }
            if let Some((_, _, route)) = best {
                moves.retain(|(moved, _), _| *moved != index);
                segments.remove(index, &result[index]);
                segments.insert(index, &route);
                let new = route_bounds(&route);
                forget_lists(&mut lists, &[index], &[bounds[index], new]);
                forget(&mut stuck, &[bounds[index], new]);
                bounds[index] = new;
                result[index] = route;
                changed = true;
            } else if let Some((first, second, partner)) = pair_move(
                &edges,
                &mut obstacles,
                &mut scratch,
                &result,
                index,
                params,
                &mut moves,
                &mut lists,
                &segments,
            ) {
                moves.retain(|(route, _), _| *route != index && *route != partner);
                segments.remove(index, &result[index]);
                segments.remove(partner, &result[partner]);
                segments.insert(index, &first);
                segments.insert(partner, &second);
                let (new_a, new_b) = (route_bounds(&first), route_bounds(&second));
                forget_lists(
                    &mut lists,
                    &[index, partner],
                    &[bounds[index], new_a, bounds[partner], new_b],
                );
                forget(&mut stuck, &[bounds[index], new_a, bounds[partner], new_b]);
                bounds[index] = new_a;
                bounds[partner] = new_b;
                result[index] = first;
                result[partner] = second;
                changed = true;
            } else {
                // No move: remembered with the region its search depends on (the route and its partners, grown).
                let mut region = grow(&bounds[index]);
                for j in segments.sharing(&result[index], |j| {
                    j == index || result[j].bundle_of.is_some()
                }) {
                    let b = grow(&bounds[j]);
                    region = [
                        region[0].min(b[0]),
                        region[1].min(b[1]),
                        region[2].max(b[2]),
                        region[3].max(b[3]),
                    ];
                }
                stuck[index] = Some(region);
            }
        }
        if !changed {
            break;
        }
    }
    result
}

/// Indices of the first pair of collinear, overlapping segments of two routes.
fn first_shared_segments(a: &Route, b: &Route) -> Option<(usize, usize)> {
    let overlap =
        |a: f64, b: f64, c: f64, d: f64| a.max(b).min(c.max(d)) - a.min(b).max(c.min(d)) > EPS;
    for (i, x) in a.points.windows(2).enumerate() {
        for (j, y) in b.points.windows(2).enumerate() {
            let shared = if horizontal(&x[0], &x[1])
                && horizontal(&y[0], &y[1])
                && (x[0].y - y[0].y).abs() < EPS
            {
                overlap(x[0].x, x[1].x, y[0].x, y[1].x)
            } else if vertical(&x[0], &x[1])
                && vertical(&y[0], &y[1])
                && (x[0].x - y[0].x).abs() < EPS
            {
                overlap(x[0].y, x[1].y, y[0].y, y[1].y)
            } else {
                false
            };
            if shared {
                return Some((i, j));
            }
        }
    }
    None
}

/// Moves of a route that could clear an overlap at `near`: the interior segments at and beside it shift by one or two
/// tracks inside their corridor, keep the stub directions and add no node hit. Shifting the segment after a stub
/// changes the stub's length, which is how two facing stubs get out of each other's way.
fn shifted_candidates(
    route: &Route,
    near: usize,
    own: &EdgeObstacles,
    nodes: &OverlapNodes<'_>,
    scratch: &mut Stamps,
    params: Params,
) -> Vec<(f64, Route)> {
    let mut out = Vec::new();
    if route.points.len() < 4 {
        return out;
    }
    let stubs = stub_signs(route);
    let hits = own.hits(route, nodes, scratch);
    let first = near.saturating_sub(1).max(1);
    let last = (near + 1).min(route.points.len() - 3);
    for si in first..=last {
        let (a, b) = (&route.points[si], &route.points[si + 1]);
        let horizontal_segment = horizontal(a, b);
        if !horizontal_segment && !vertical(a, b) {
            continue;
        }
        let line = if horizontal_segment { a.y } else { a.x };
        let range = if horizontal_segment {
            (a.x.min(b.x), a.x.max(b.x))
        } else {
            (a.y.min(b.y), a.y.max(b.y))
        };
        let (floor, ceiling) = own.corridor(nodes, scratch, horizontal_segment, line, range);
        for step in [-2., -1., 1., 2.] {
            let shift = step * params.track;
            let target = line + shift;
            if target < floor - EPS || target > ceiling + EPS {
                continue;
            }
            let mut candidate = route.clone();
            if horizontal_segment {
                candidate.points[si].y = target;
                candidate.points[si + 1].y = target;
            } else {
                candidate.points[si].x = target;
                candidate.points[si + 1].x = target;
            }
            if stub_signs(&candidate) == stubs && own.hits(&candidate, nodes, scratch) <= hits {
                out.push((shift.abs(), candidate));
            }
        }
    }
    out
}

/// A joint move for two overlapping routes when no move of either alone lowers the overlap count: both shift, and the
/// pair is kept only when the overlaps of the two routes, together, drop. Returns the new routes and the partner's index.
/// The candidate moves of route `i` at segment `near`, as `shifted_candidates` gives them (#156).
type MoveCache = BTreeMap<(usize, usize), Vec<(f64, Route)>>;

/// For each move of a route at a segment (`MoveCache`, the current route last), the routes other than bundle members that
/// share a segment with it, from the segment index; ascending, each once (#229). With them, the region they depend on: a
/// route shares a segment with a move only within `EPS` of the move's box, so the box of all the moves, grown, holds every
/// segment that can change a list. The overlap resolution forgets an entry when a route moves into or out of its region,
/// and the entries of the routes that move.
type ListCache = BTreeMap<(usize, usize), (Bounds, Vec<Vec<usize>>)>;

/// The lists of `ListCache` for `moves` of a route whose current route is `current`, with their region.
fn move_partners(
    moves: &[(f64, Route)],
    current: &Route,
    segments: &SegmentIndex,
    result: &[Route],
) -> (Bounds, Vec<Vec<usize>>) {
    let routes = || {
        moves
            .iter()
            .map(|(_, route)| route)
            .chain(std::iter::once(current))
    };
    let b = routes()
        .map(route_bounds)
        .fold(route_bounds(current), |u, b| {
            [
                u[0].min(b[0]),
                u[1].min(b[1]),
                u[2].max(b[2]),
                u[3].max(b[3]),
            ]
        });
    let region = [b[0] - 1., b[1] - 1., b[2] + 1., b[3] + 1.];
    let lists = routes()
        .map(|route| segments.sharing(route, |j| result[j].bundle_of.is_some()))
        .collect();
    (region, lists)
}

/// Forgets the entries of `lists` that a move of the routes `moved` from or to the boxes `boxes` can change.
fn forget_lists(lists: &mut ListCache, moved: &[usize], boxes: &[Bounds]) {
    lists.retain(|(route, _), (region, _)| {
        !moved.contains(route) && boxes.iter().all(|b| apart(region, b))
    });
}

#[allow(clippy::too_many_arguments)]
fn pair_move(
    edges: &BTreeMap<&str, &Edge>,
    obstacles: &mut EdgeObstacleCache<'_, '_>,
    scratch: &mut Stamps,
    result: &[Route],
    index: usize,
    params: Params,
    cache: &mut MoveCache,
    lists: &mut ListCache,
    segments: &SegmentIndex,
) -> Option<(Route, Route, usize)> {
    // #156: overlaps counted from the segment index (the same count `shares_segment` gives). #229: the routes a move shares
    // a segment with are listed once per move (`ListCache`); its count without `index` and a partner is that list without
    // the two.
    let without = |list: &[usize], partner: usize| -> usize {
        list.len()
            - usize::from(list.binary_search(&index).is_ok())
            - usize::from(list.binary_search(&partner).is_ok())
    };
    let edge_a = edges.get(result[index].id.as_str())?;
    // The partners in ascending order, as a scan of all routes would meet them.
    for partner in segments.sharing(&result[index], |j| {
        j == index || result[j].bundle_of.is_some()
    }) {
        let Some(edge_b) = edges.get(result[partner].id.as_str()) else {
            continue;
        };
        let (near_a, near_b) = first_shared_segments(&result[index], &result[partner])?;
        if let std::collections::btree_map::Entry::Vacant(entry) = cache.entry((index, near_a)) {
            let own = obstacles.of(index, edge_a);
            let found = shifted_candidates(
                &result[index],
                near_a,
                &own,
                obstacles.nodes,
                scratch,
                params,
            );
            entry.insert(found);
        }
        if let std::collections::btree_map::Entry::Vacant(entry) = cache.entry((partner, near_b)) {
            let own = obstacles.of(partner, edge_b);
            let found = shifted_candidates(
                &result[partner],
                near_b,
                &own,
                obstacles.nodes,
                scratch,
                params,
            );
            entry.insert(found);
        }
        let moves_a = &cache[&(index, near_a)];
        let moves_b = &cache[&(partner, near_b)];
        // The moves of each route, its current route last at no cost.
        let move_a = |i: usize| -> (f64, &Route) {
            moves_a
                .get(i)
                .map_or((0., &result[index]), |(cost, route)| (*cost, route))
        };
        let move_b = |i: usize| -> (f64, &Route) {
            moves_b
                .get(i)
                .map_or((0., &result[partner]), |(cost, route)| (*cost, route))
        };
        lists
            .entry((index, near_a))
            .or_insert_with(|| move_partners(moves_a, &result[index], segments, result));
        lists
            .entry((partner, near_b))
            .or_insert_with(|| move_partners(moves_b, &result[partner], segments, result));
        // A move's overlaps with the other routes do not depend on the partner's move: counted once per move.
        let counts_a: Vec<usize> = lists[&(index, near_a)]
            .1
            .iter()
            .map(|l| without(l, partner))
            .collect();
        let counts_b: Vec<usize> = lists[&(partner, near_b)]
            .1
            .iter()
            .map(|l| without(l, partner))
            .collect();
        // The current routes are the last moves.
        let before = counts_a[counts_a.len() - 1] + counts_b[counts_b.len() - 1] + 1;
        let mut best: Option<(usize, f64, usize, usize)> = None;
        for (ia, count_a) in counts_a.iter().enumerate() {
            let (cost_a, a) = move_a(ia);
            for (ib, count_b) in counts_b.iter().enumerate() {
                let (cost_b, b) = move_b(ib);
                if cost_a == 0. && cost_b == 0. {
                    continue;
                }
                // The shared segment between the two adds at most one: a pair that cannot win without it is not tested.
                let least = count_a + count_b;
                let cost = cost_a + cost_b;
                if least >= before
                    || best.as_ref().is_some_and(|(n, c, _, _)| {
                        (least, cost).partial_cmp(&(*n, *c)) != Some(std::cmp::Ordering::Less)
                    })
                {
                    continue;
                }
                let between = usize::from(shares_segment(a, b));
                let after = least + between;
                if after < before
                    && best
                        .as_ref()
                        .is_none_or(|(n, c, _, _)| (after, cost) < (*n, *c))
                {
                    best = Some((after, cost, ia, ib));
                }
            }
        }
        if let Some((_, _, ia, ib)) = best {
            return Some((move_a(ia).1.clone(), move_b(ib).1.clone(), partner));
        }
    }
    None
}

/// Direction of the first and last segment, as signs per axis.
fn stub_signs(route: &Route) -> [(i8, i8); 2] {
    let sign = |a: f64| {
        if a > EPS {
            1
        } else if a < -EPS {
            -1
        } else {
            0
        }
    };
    let n = route.points.len();
    let first = (&route.points[0], &route.points[1]);
    let last = (&route.points[n - 2], &route.points[n - 1]);
    [
        (sign(first.1.x - first.0.x), sign(first.1.y - first.0.y)),
        (sign(last.1.x - last.0.x), sign(last.1.y - last.0.y)),
    ]
}

/// Track separation: parallel segments of different routes that lie closer than `track` (but are not
/// the same line) are spread around their mean, in route order. A move is kept only if the route still
/// avoids every foreign node. Port stubs (the first and last two segments) never move.
pub fn spread_tracks(
    graph: &Graph,
    rects: &BTreeMap<String, Rect>,
    routes: &[Route],
    params: Params,
) -> Vec<Route> {
    let edges: BTreeMap<_, _> = graph.edges.iter().map(|e| (e.id.as_str(), e)).collect();
    let mut result = routes.to_vec();
    // (route index, segment index, horizontal?, coordinate, range start, range end)
    let mut segments = Vec::new();
    // For each segment, its two ends: the position along the segment and the side its neighbouring segment turns to
    // (-1 towards lower coordinates across the segment, +1 towards higher, 0 when it does not turn).
    let mut turns: Vec<[(f64, i8); 2]> = Vec::new();
    let side = |from: f64, to: f64| -> i8 {
        if to > from + EPS {
            1
        } else if to < from - EPS {
            -1
        } else {
            0
        }
    };
    for (ri, route) in result.iter().enumerate() {
        if route.bundle_of.is_some() || route.points.len() < 4 {
            continue;
        }
        // Interior segments only: both endpoints of a moved segment must be bend points, not the ports.
        for si in 1..route.points.len() - 2 {
            let (before, a, b, after) = (
                &route.points[si - 1],
                &route.points[si],
                &route.points[si + 1],
                &route.points[si + 2],
            );
            if horizontal(a, b) {
                segments.push((ri, si, true, a.y, a.x.min(b.x), a.x.max(b.x)));
                turns.push([(a.x, side(a.y, before.y)), (b.x, side(b.y, after.y))]);
            } else if vertical(a, b) {
                segments.push((ri, si, false, a.x, a.y.min(b.y), a.y.max(b.y)));
                turns.push([(a.y, side(a.x, before.x)), (b.y, side(b.x, after.x))]);
            }
        }
    }
    // Clusters: chains of segments of different routes that are parallel, overlap and lie within `track`.
    let mut cluster = vec![usize::MAX; segments.len()];
    let mut next = 0;
    for i in 0..segments.len() {
        if cluster[i] != usize::MAX {
            continue;
        }
        cluster[i] = next;
        let mut stack = vec![i];
        while let Some(current) = stack.pop() {
            let (ri, _, hi, ci, li, ui) = segments[current];
            for j in 0..segments.len() {
                let (rj, _, hj, cj, lj, uj) = segments[j];
                if cluster[j] == usize::MAX
                    && ri != rj
                    && hi == hj
                    && (ci - cj).abs() < params.track
                    && ui.min(uj) - li.max(lj) > EPS
                {
                    cluster[j] = next;
                    stack.push(j);
                }
            }
        }
        next += 1;
    }
    let info = parent_map(graph);
    // #229: each edge's obstacles built once, and the nodes in a grid (the same spans and hit counts as a scan of every node).
    let nodes = OverlapNodes::new(rects, &info, params);
    let mut obstacles = EdgeObstacleCache {
        nodes: &nodes,
        info: &info,
        params,
        built: vec![None; result.len()],
    };
    let mut scratch = Stamps::new(nodes.ids.len());
    for group in 0..next {
        let members: Vec<usize> = (0..segments.len())
            .filter(|i| cluster[*i] == group)
            .collect();
        let routes_in: BTreeSet<usize> = members.iter().map(|i| segments[*i].0).collect();
        if routes_in.len() < 2 {
            continue;
        }
        let mean = members.iter().map(|i| segments[*i].3).sum::<f64>() / members.len() as f64;
        // The order across the corridor avoids crossings: of two segments, the one whose turning neighbours would
        // otherwise run through the other goes on the side that spares them. A member's score is the crossings it
        // saves by lying on the lower side of the others; members are sorted by it (ties: route, segment).
        let crossings_if_lower = |lower: usize, upper: usize| -> i64 {
            let (_, _, _, _, lo_u, hi_u) = segments[upper];
            let (_, _, _, _, lo_l, hi_l) = segments[lower];
            let into_upper = turns[lower]
                .iter()
                .filter(|(position, side)| {
                    *side > 0 && *position > lo_u + EPS && *position < hi_u - EPS
                })
                .count();
            let into_lower = turns[upper]
                .iter()
                .filter(|(position, side)| {
                    *side < 0 && *position > lo_l + EPS && *position < hi_l - EPS
                })
                .count();
            (into_upper + into_lower) as i64
        };
        let score = |member: usize| -> i64 {
            members
                .iter()
                .filter(|other| **other != member)
                .map(|other| {
                    crossings_if_lower(*other, member) - crossings_if_lower(member, *other)
                })
                .sum()
        };
        let mut ordered = members.clone();
        ordered.stable_sort_by_key(|i| (-score(*i), segments[*i].0, segments[*i].1));
        // Tracks in that order. Layered: a segment lies above every overlapping segment before it, so the order holds
        // for every overlapping pair. Coloured: the lowest track no overlapping earlier segment holds; it needs fewer
        // tracks but may swap a pair. The layered tracks are used when they fit the corridor.
        let overlap = |a: usize, b: usize| {
            let (_, _, _, _, lo, hi) = segments[a];
            let (_, _, _, _, l, u) = segments[b];
            hi.min(u) - lo.max(l) > EPS
        };
        let mut layered: Vec<usize> = Vec::with_capacity(ordered.len());
        let mut coloured: Vec<usize> = Vec::with_capacity(ordered.len());
        for (position, member) in ordered.iter().enumerate() {
            let earlier: Vec<usize> = (0..position)
                .filter(|e| overlap(*member, ordered[*e]))
                .collect();
            layered.push(earlier.iter().map(|e| layered[*e] + 1).max().unwrap_or(0));
            let taken: BTreeSet<usize> = earlier.iter().map(|e| coloured[*e]).collect();
            coloured.push((0..).find(|k| !taken.contains(k)).unwrap_or(0));
        }
        // The free span of the corridor around the group: the nearest obstacle boundary (clearance included) on each
        // side, over the range of each member. The tracks lie inside it; a group that does not fit stays as it is.
        let mut span = (f64::NEG_INFINITY, f64::INFINITY);
        for member in &ordered {
            let (ri, _, horizontal_segment, _, lo, hi) = segments[*member];
            let Some(edge) = edges.get(result[ri].id.as_str()) else {
                continue;
            };
            obstacles.of(ri, edge).narrow(
                &nodes,
                &mut scratch,
                horizontal_segment,
                mean,
                (lo, hi),
                &mut span,
            );
        }
        let (floor, ceiling) = span;
        let span = ceiling - floor;
        let width = |tracks: &[usize]| tracks.iter().max().map_or(0, |m| *m) as f64 * params.track;
        let (track_of, needed) = if span >= width(&layered) - EPS {
            let needed = width(&layered);
            (layered, needed)
        } else if span >= width(&coloured) - EPS {
            let needed = width(&coloured);
            (coloured, needed)
        } else {
            continue;
        };
        let start = (mean - needed / 2.).max(floor).min(ceiling - needed);
        for (order, member) in ordered.iter().enumerate() {
            let (ri, si, horizontal_segment, _, _, _) = segments[*member];
            let target = start + track_of[order] as f64 * params.track;
            let mut candidate = result[ri].clone();
            if horizontal_segment {
                candidate.points[si].y = target;
                candidate.points[si + 1].y = target;
            } else {
                candidate.points[si].x = target;
                candidate.points[si + 1].x = target;
            }
            // Port stubs keep their direction: a moved bend may not turn a stub back towards its port.
            if stub_signs(&candidate) != stub_signs(&result[ri]) {
                continue;
            }
            // A move is kept only if it adds no hit against nodes the route may not cross.
            let Some(edge) = edges.get(candidate.id.as_str()) else {
                continue;
            };
            let own = obstacles.of(ri, edge);
            if own.hits(&candidate, &nodes, &mut scratch)
                <= own.hits(&result[ri], &nodes, &mut scratch)
            {
                result[ri] = candidate;
            }
        }
    }
    result
}
/// The obstacles of one routing pass, built once (the rects and the routing parameters do not change within a pass; only the
/// excluded nodes and the edge's own ends differ per edge). `body` is a node's true outline (an end of the edge), `grown` the
/// outline with the clearance (any other node). The rail positions and the box boundaries of the nodes are kept sorted, so
/// that an edge needs a merge with its own few values instead of a sort of all of them.
struct PassObstacles<'a> {
    index: BTreeMap<&'a str, usize>,
    body: Vec<Outline>,
    grown: Vec<Outline>,
    body_box: Vec<Bounds>,
    grown_box: Vec<Bounds>,
    /// Per axis (0: horizontal rails, 1: vertical rails): the track positions of every node as a non-end, sorted by
    /// `total_cmp`, with the node's index.
    tracks: [Vec<(f64, usize)>; 2],
    /// Per axis: the box boundaries of every node as a non-end, sorted, with the node's index.
    bounds: [Vec<(f64, usize)>; 2],
}

/// The candidate track positions beside an obstacle (`own`: an end of the edge, whose rails lie beyond the own clearance).
fn obstacle_tracks(o: &Outline, own: bool, vertical: bool, params: Params, out: &mut Vec<f64>) {
    let mut r = o.bounds();
    if own && params.own_clearance > 0. {
        r = Rect {
            x: r.x - params.own_clearance,
            y: r.y - params.own_clearance,
            width: r.width + 2. * params.own_clearance,
            height: r.height + 2. * params.own_clearance,
        };
    }
    out.extend(if vertical {
        [r.x - params.rail_offset, r.x + r.width + params.rail_offset]
    } else {
        [
            r.y - params.rail_offset,
            r.y + r.height + params.rail_offset,
        ]
    });
    // A disc has free corners inside its box: tracks just inside the box reach them.
    if matches!(o, Outline::Disc { .. } | Outline::Poly(_)) {
        out.extend(if vertical {
            [r.x + params.rail_offset, r.x + r.width - params.rail_offset]
        } else {
            [
                r.y + params.rail_offset,
                r.y + r.height - params.rail_offset,
            ]
        });
        // The box edges themselves touch the disc at one point: a track there is free and shorter than one beyond the box.
        out.extend(if vertical {
            [r.x, r.x + r.width]
        } else {
            [r.y, r.y + r.height]
        });
    }
}

/// The box boundaries of an outline on one axis.
fn obstacle_boundaries(o: &Outline, vertical: bool) -> [f64; 2] {
    let r = o.bounds();
    if vertical {
        [r.x, r.x + r.width]
    } else {
        [r.y, r.y + r.height]
    }
}

/// The sorted merge of `base` (without the nodes marked in `gone`) and the sorted `small`. Values equal by `total_cmp` are
/// the same bits, so the result is the sequence a sort of all values gives.
fn merge_without(base: &[(f64, usize)], gone: &[bool], small: &[f64]) -> Vec<f64> {
    let mut out = Vec::with_capacity(base.len() + small.len());
    let mut k = 0;
    for &(value, node) in base {
        if gone[node] {
            continue;
        }
        while k < small.len() && small[k].total_cmp(&value).is_lt() {
            out.push(small[k]);
            k += 1;
        }
        out.push(value);
    }
    out.extend_from_slice(&small[k..]);
    out
}

impl<'a> PassObstacles<'a> {
    fn new(rects: &'a BTreeMap<String, Rect>, info: &NodeInfo<'_>, params: Params) -> Self {
        let mut cache = PassObstacles {
            index: BTreeMap::new(),
            body: Vec::with_capacity(rects.len()),
            grown: Vec::with_capacity(rects.len()),
            body_box: Vec::with_capacity(rects.len()),
            grown_box: Vec::with_capacity(rects.len()),
            tracks: [Vec::new(), Vec::new()],
            bounds: [Vec::new(), Vec::new()],
        };
        let mut scratch: Vec<f64> = Vec::new();
        for (i, (id, r)) in rects.iter().enumerate() {
            let shape = shape_in(info, id);
            let grown = obstacle_with(false, r, shape, params);
            cache.index.insert(id.as_str(), i);
            cache.grown_box.push(rect_bounds(&grown.bounds()));
            // The body of an end is its true outline: a triangle or polygon, whose port lies inside its box (#771).
            let body = match corners_in(info, id) {
                Some(c) => Outline::of_corners(shape, Some(&c), r),
                None => obstacle_with(true, r, shape, params),
            };
            cache.body_box.push(rect_bounds(&body.bounds()));
            for (axis, vertical) in [false, true].into_iter().enumerate() {
                scratch.clear();
                obstacle_tracks(&grown, false, vertical, params, &mut scratch);
                cache.tracks[axis].extend(scratch.iter().map(|v| (*v, i)));
                cache.bounds[axis].extend(
                    obstacle_boundaries(&grown, vertical)
                        .into_iter()
                        .map(|v| (v, i)),
                );
            }
            cache.grown.push(grown);
            cache.body.push(body);
        }
        for list in cache.tracks.iter_mut().chain(cache.bounds.iter_mut()) {
            list.stable_sort_by(|x, y| x.0.total_cmp(&y.0));
        }
        cache
    }
}

/// Best route for one edge among candidate tracks, scored against the obstacles and the occupied routes.
#[allow(clippy::too_many_arguments)]
fn best_route(
    original: &Route,
    edge: &Edge,
    rects: &BTreeMap<String, Rect>,
    parents: &NodeInfo<'_>,
    cache: &PassObstacles<'_>,
    grid: &RouteGrid,
    params: Params,
    counters: &mut channel::SearchCounters,
) -> Route {
    let excluded = excluded_with(parents, edge);
    // Every node is an obstacle except the endpoints' ancestors; the endpoints themselves keep their true body.
    let mut gone = vec![false; cache.body.len()];
    for id in &excluded {
        if let Some(&i) = cache.index.get(id.as_str()) {
            gone[i] = true;
        }
    }
    let mut ends: Vec<usize> = Vec::new();
    for id in [Some(edge.source.as_str()), edge.target.as_deref()]
        .into_iter()
        .flatten()
    {
        if let Some(&i) = cache.index.get(id) {
            if !ends.contains(&i) {
                ends.push(i);
            }
        }
    }
    let start = original.points.first().unwrap();
    let end = original.points.last().unwrap();
    let mut options = vec![original.clone()];
    // Preserve first/last segments and therefore their endpoint directions.
    let stub = |endpoint: &Point, toward: &Point, distance: f64| {
        let dx = toward.x - endpoint.x;
        let dy = toward.y - endpoint.y;
        Point {
            x: endpoint.x
                + if dx.abs() < EPS {
                    0.
                } else {
                    dx.signum() * distance
                },
            y: endpoint.y
                + if dy.abs() < EPS {
                    0.
                } else {
                    dy.signum() * distance
                },
        }
    };
    // Both axes get independent tracks, including offsets from already occupied
    // tracks. Bound the search for the small-view refinement budget.
    let rails = |vertical: bool| {
        let axis = usize::from(vertical);
        let coord = |p: &Point| if vertical { p.x } else { p.y };
        let a = coord(start);
        let b = coord(end);
        // The values of this edge alone (its own ends, the extras, the occupied tracks); the others come sorted from the cache.
        let mut small: Vec<f64> = Vec::new();
        for &i in &ends {
            obstacle_tracks(&cache.body[i], true, vertical, params, &mut small);
        }
        small.extend([a.min(b) - 24., a.max(b) + 24., (a + b) / 2.]);
        for route in grid.active_routes() {
            for w in route.points.windows(2) {
                if (vertical && (w[0].x - w[1].x).abs() < EPS)
                    || (!vertical && (w[0].y - w[1].y).abs() < EPS)
                {
                    let c = coord(&w[0]);
                    small.extend([c - params.track, c + params.track]);
                }
            }
        }
        small.stable_sort_by(|x, y| x.total_cmp(y));
        let mut values = merge_without(&cache.tracks[axis], &gone, &small);
        values.dedup_by(|x, y| (*x - *y).abs() < EPS);
        // Corridor centres: the middle of each free gap between obstacle boundaries, so a route can
        // run in the middle of a corridor instead of hugging a boundary.
        if params.corridors {
            let mut own_bounds: Vec<f64> = ends
                .iter()
                .flat_map(|&i| obstacle_boundaries(&cache.body[i], vertical))
                .collect();
            own_bounds.stable_sort_by(|x, y| x.total_cmp(y));
            let mut boundaries = merge_without(&cache.bounds[axis], &gone, &own_bounds);
            boundaries.dedup_by(|x, y| (*x - *y).abs() < EPS);
            for pair in boundaries.windows(2) {
                if pair[1] - pair[0] > 2. * params.track {
                    values.push((pair[0] + pair[1]) / 2.);
                }
            }
            values.stable_sort_by(|x, y| x.total_cmp(y));
            values.dedup_by(|x, y| (*x - *y).abs() < EPS);
        }
        // The 48 nearest to the ends. The order is total (the values are distinct), so selecting the 48 before sorting them
        // gives the first 48 of a full sort.
        let order = |x: &f64, y: &f64| {
            ((x - a).abs() + (x - b).abs())
                .total_cmp(&((y - a).abs() + (y - b).abs()))
                .then_with(|| ((x - (a + b) / 2.).abs()).total_cmp(&(y - (a + b) / 2.).abs()))
                .then_with(|| x.total_cmp(y))
        };
        if values.len() > 48 {
            values.select_nth_unstable_by(47, order);
            values.truncate(48);
        }
        values.stable_sort_by(order);
        values
    };
    let xs = rails(true);
    let ys = rails(false);
    let stubs = if params.own_clearance > 0. {
        [
            params.own_clearance,
            params.own_clearance + 6.,
            params.own_clearance + 12.,
        ]
    } else {
        [6., 12., 18.]
    };
    for distance in stubs {
        let departure = stub(start, &original.points[1], distance);
        let arrival = stub(end, &original.points[original.points.len() - 2], distance);
        for &y in &ys {
            options.push(clean(Route {
                weight: 1,
                bundle_of: None,
                id: original.id.clone(),
                points: vec![
                    start.clone(),
                    departure.clone(),
                    Point { x: departure.x, y },
                    Point { x: arrival.x, y },
                    arrival.clone(),
                    end.clone(),
                ],
            }));
        }
        for &x in &xs {
            options.push(clean(Route {
                weight: 1,
                bundle_of: None,
                id: original.id.clone(),
                points: vec![
                    start.clone(),
                    departure.clone(),
                    Point { x, y: departure.y },
                    Point { x, y: arrival.y },
                    arrival.clone(),
                    end.clone(),
                ],
            }));
        }
    }
    // With an own clearance, the part of a route between its stubs keeps that clearance from the edge's own nodes. The
    // stubs leave the body by construction, so only the middle is judged; a route that runs along its own node's
    // border is worse than any that does not.
    let zones: Vec<Outline> = if params.own_clearance > 0. {
        rects
            .iter()
            .filter(|(id, _)| *id == &edge.source || edge.target.as_ref() == Some(*id))
            .map(|(id, r)| {
                let c = params.own_clearance;
                // A triangle or polygon keeps the clearance from its outline, not from its box (#771).
                if let Some(corners) = corners_in(parents, id) {
                    return Outline::of_corners(shape_in(parents, id), Some(&corners), r).grown(c);
                }
                let zone = Rect {
                    x: r.x - c,
                    y: r.y - c,
                    width: r.width + 2. * c,
                    height: r.height + 2. * c,
                };
                Outline::of(shape_in(parents, id), &zone)
            })
            .collect()
    } else {
        Vec::new()
    };
    let in_zone = |route: &Route| -> usize {
        if zones.is_empty() || route.points.len() < 4 {
            return 0;
        }
        let inner = Route::new("", route.points[1..route.points.len() - 1].to_vec());
        let middle = probe(&inner);
        zones
            .iter()
            .filter(|z| hits_outline_probe(&middle, z))
            .count()
    };
    // #229: every test of a candidate against an obstacle or a route starts with their boxes (`apart`), so the obstacles and
    // routes whose boxes are apart from the box around all candidates count for none of them. They are left out once; the
    // others keep their order, and every count is the one of the whole lists.
    let reach = options
        .iter()
        .map(route_bounds)
        .fold(route_bounds(original), |u, b| {
            [
                u[0].min(b[0]),
                u[1].min(b[1]),
                u[2].max(b[2]),
                u[3].max(b[3]),
            ]
        });
    let mut obstacles: Vec<&Outline> = (0..cache.grown.len())
        .filter(|i| !gone[*i] && !apart(&reach, &cache.grown_box[*i]))
        .map(|i| &cache.grown[i])
        .collect();
    obstacles.extend(
        ends.iter()
            .filter(|i| !apart(&reach, &cache.body_box[**i]))
            .map(|i| &cache.body[*i]),
    );
    let mut near: Vec<usize> = Vec::new();
    let mut best = original.clone();
    let mut best_zone = in_zone(&best);
    counters.legacy_candidates += 1;
    let mut best_score = score(&probe(&best), &obstacles, grid, &mut near);
    for option in options {
        counters.legacy_candidates += 1;
        let zone = in_zone(&option);
        if zone > best_zone {
            continue;
        }
        if zone < best_zone {
            best_score = score(&probe(&option), &obstacles, grid, &mut near);
            best_zone = zone;
            best = option;
        } else if let Some(candidate) =
            better_score(&probe(&option), &obstacles, grid, &mut near, &best_score)
        {
            best_score = candidate;
            best = option;
        }
    }
    best
}

#[allow(clippy::too_many_arguments)]
fn improve_pass(
    graph: &Graph,
    rects: &BTreeMap<String, Rect>,
    parents: &NodeInfo<'_>,
    cache: &PassObstacles<'_>,
    routes: &[Route],
    fixed: &[Route],
    reserve_later: bool,
    params: Params,
    stop: &dyn Fn() -> bool,
    counters: &mut channel::SearchCounters,
) -> Result<Vec<Route>, channel::Stopped> {
    let edges: BTreeMap<_, _> = graph.edges.iter().map(|e| (e.id.as_str(), e)).collect();
    // Occupied: the routes placed before, the fixed ones, and (second pass) the ones still to come.
    let mut grid = RouteGrid::new(routes.iter().chain(fixed), routes.len() + fixed.len());
    for route in fixed {
        grid.insert(route.clone());
    }
    let mut later: Vec<usize> = Vec::new();
    if reserve_later {
        later = routes.iter().map(|r| grid.insert(r.clone())).collect();
    }
    let mut result: Vec<Route> = Vec::new();
    for (index, original) in routes.iter().enumerate() {
        if stop() {
            return Err(channel::Stopped);
        }
        if reserve_later {
            grid.deactivate(later[index]);
        }
        let edge = edges[original.id.as_str()];
        let best = if original.points.len() < 2 {
            original.clone()
        } else {
            best_route(
                original, edge, rects, parents, cache, &grid, params, counters,
            )
        };
        grid.insert(best.clone());
        result.push(best);
    }
    Ok(result)
}
/// Repair remaining node penetrations with a bounded rectilinear visibility grid.
/// Ancestor interiors are traversable; endpoint bodies are obstacles too.
pub fn repair(graph: &Graph, rects: &BTreeMap<String, Rect>, routes: &[Route]) -> Vec<Route> {
    repair_with(graph, rects, routes, Params::default())
}

pub fn repair_with(
    graph: &Graph,
    rects: &BTreeMap<String, Rect>,
    routes: &[Route],
    params: Params,
) -> Vec<Route> {
    repair_with_counted(
        graph,
        rects,
        routes,
        params,
        &mut channel::SearchCounters::default(),
    )
}

/// `repair_with` that also adds the grid work it performs to `counters`.
pub fn repair_with_counted(
    graph: &Graph,
    rects: &BTreeMap<String, Rect>,
    routes: &[Route],
    params: Params,
    counters: &mut channel::SearchCounters,
) -> Vec<Route> {
    simplify(repair_raw(graph, rects, routes, params, counters))
}

/// Repairs only the `affected` edges of a drawing that continues an earlier one. The other edges keep their route from `kept`;
/// a kept route that now runs into an obstacle is repaired as well, so the result has no node hit that the full repair would
/// have removed. An edge without a kept route counts as affected. The result lists the routes in the order of `seeds`.
pub fn repair_subset_counted(
    graph: &Graph,
    rects: &BTreeMap<String, Rect>,
    seeds: &[Route],
    kept: &[Route],
    affected: &BTreeSet<String>,
    params: Params,
    counters: &mut channel::SearchCounters,
) -> Vec<Route> {
    let kept_by_id: BTreeMap<&str, &Route> = kept.iter().map(|r| (r.id.as_str(), r)).collect();
    let (fresh, old): (Vec<Route>, Vec<Route>) = seeds
        .iter()
        .map(|seed| match kept_by_id.get(seed.id.as_str()) {
            Some(route) if !affected.contains(&seed.id) => (None, Some((*route).clone())),
            _ => (Some(seed.clone()), None),
        })
        .fold((Vec::new(), Vec::new()), |(mut fresh, mut old), (a, b)| {
            fresh.extend(a);
            old.extend(b);
            (fresh, old)
        });
    counters.routes_rerouted += fresh.len();
    counters.routes_kept += old.len();
    let mut done: BTreeMap<String, Route> =
        simplify(repair_raw(graph, rects, &fresh, params, counters))
            .into_iter()
            .map(|r| (r.id.clone(), r))
            .collect();
    done.extend(
        simplify(repair_raw(graph, rects, &old, params, counters))
            .into_iter()
            .map(|r| (r.id.clone(), r)),
    );
    seeds
        .iter()
        .map(|seed| done.remove(&seed.id).unwrap_or_else(|| seed.clone()))
        .collect()
}

pub fn routes_hitting_nodes(
    graph: &Graph,
    rects: &BTreeMap<String, Rect>,
    routes: &[Route],
    params: Params,
) -> usize {
    let counter = NodeHitCounter::new(graph, rects, params);
    routes.iter().filter(|route| counter.hits(route)).count()
}

/// Provisional: `routes_hitting_nodes` for single routes, with the edge map and the parent map built once.
pub struct NodeHitCounter<'a> {
    edges: BTreeMap<&'a str, &'a Edge>,
    info: NodeInfo<'a>,
    rects: &'a BTreeMap<String, Rect>,
    params: Params,
}

impl<'a> NodeHitCounter<'a> {
    pub fn new(graph: &'a Graph, rects: &'a BTreeMap<String, Rect>, params: Params) -> Self {
        Self {
            edges: graph.edges.iter().map(|e| (e.id.as_str(), e)).collect(),
            info: parent_map(graph),
            rects,
            params,
        }
    }

    /// Whether the route (not a bundle's) hits a node it must not.
    pub fn hits(&self, route: &Route) -> bool {
        !self.scan(route, true).is_empty()
    }

    /// Provisional (#749): the nodes the route (not a bundle's) hits and must not, by id.
    pub fn hit_nodes(&self, route: &Route) -> Vec<String> {
        self.scan(route, false)
    }

    fn scan(&self, route: &Route, first_only: bool) -> Vec<String> {
        if route.bundle_of.is_some() {
            return Vec::new();
        }
        let Some(edge) = self.edges.get(route.id.as_str()) else {
            return Vec::new();
        };
        let (info, params) = (&self.info, self.params);
        // An obstacle is its node's box grown by the clearance: a node whose grown box does not meet the route's box cannot be
        // hit, and for most nodes of a large view that decides without building the obstacle or the set of ancestors.
        let grow = params.clearance.max(0.);
        let bounds = route_bounds(route);
        let near: Vec<(&String, &Rect)> = self
            .rects
            .iter()
            .filter(|(_, r)| {
                !apart(
                    &bounds,
                    &[
                        r.x - grow,
                        r.y - grow,
                        r.x + r.width + grow,
                        r.y + r.height + grow,
                    ],
                )
            })
            .collect();
        if near.is_empty() {
            return Vec::new();
        }
        let skip = excluded_with(info, edge);
        let mut hit = near
            .into_iter()
            .filter(|(id, _)| {
                !skip.contains(*id) || *id == &edge.source || edge.target.as_ref() == Some(*id)
            })
            .filter(|(id, r)| {
                hits_outline(
                    route,
                    &obstacle_corners(
                        id,
                        r,
                        shape_in(info, id),
                        corners_in(info, id).as_deref(),
                        edge,
                        params,
                    ),
                )
            })
            .map(|(id, _)| id.clone());
        if first_only {
            hit.next().into_iter().collect()
        } else {
            hit.collect()
        }
    }
}

fn repair_raw(
    graph: &Graph,
    rects: &BTreeMap<String, Rect>,
    routes: &[Route],
    params: Params,
    counters: &mut channel::SearchCounters,
) -> Vec<Route> {
    let edges: BTreeMap<_, _> = graph.edges.iter().map(|e| (e.id.as_str(), e)).collect();
    let info = parent_map(graph);
    let params = Params {
        sparse_last: graph.nodes.iter().any(|n| n.parent_id.is_some()),
        ..params
    };
    // The boxes in id order with their shapes, looked up once for all routes.
    let all: Vec<(&str, &Rect, NodeShape)> = rects
        .iter()
        .map(|(id, r)| (id.as_str(), r, shape_in(&info, id)))
        .collect();
    let position = |id: &str| all.binary_search_by(|(other, _, _)| (*other).cmp(id)).ok();
    let spans = containment_spans(&info);
    let rect_spans: Vec<Option<(usize, usize)>> = rects
        .keys()
        .map(|id| spans.get(id.as_str()).copied())
        .collect();
    let plain: std::cell::OnceCell<Vec<Outline>> = std::cell::OnceCell::new();
    routes
        .iter()
        .map(|route| {
            let Some(edge) = edges.get(route.id.as_str()) else {
                return route.clone();
            };
            // Work budget (`localToggle`): past the limit no obstacles or grids are built for the rest (never set by default).
            if counters.over_limit() {
                return route.clone();
            }
            // Most routes run into nothing: only the nodes whose grown box meets the route's box can be hit, so the obstacles of all
            // the others are built only for a route that does hit one (the grid search needs them all).
            // `in_spans`, with the ends' spans looked up once per route and the span of each box once for all routes.
            let ends: Vec<(&str, Option<(usize, usize)>)> =
                [Some(edge.source.as_str()), edge.target.as_deref()]
                    .into_iter()
                    .flatten()
                    .map(|end| (end, spans.get(end).copied()))
                    .collect();
            let allowed = |id: &str, span: Option<(usize, usize)>| {
                !ends.iter().any(|&(end, inner)| {
                    end == id
                        || matches!(
                            (span, inner),
                            (Some(outer), Some(inner)) if outer.0 < inner.0 && inner.0 <= outer.1
                        )
                }) || id == edge.source
                    || edge.target.as_deref() == Some(id)
            };
            let bounds = route_bounds(route);
            let grow = params.clearance.max(0.);
            let hit = rects
                .iter()
                .zip(&rect_spans)
                // The box test first: it is cheap, and few boxes pass it.
                .filter(|((id, r), span)| {
                    !apart(
                        &bounds,
                        &[
                            r.x - grow,
                            r.y - grow,
                            r.x + r.width + grow,
                            r.y + r.height + grow,
                        ],
                    ) && allowed(id, **span)
                })
                .any(|((id, r), _)| {
                    hits_outline(
                        route,
                        &obstacle_corners(
                            id,
                            r,
                            shape_in(&info, id),
                            corners_in(&info, id).as_deref(),
                            edge,
                            params,
                        ),
                    )
                });
            if !hit {
                return route.clone();
            }
            // The boxes left out (the ends' ancestors) and the ends, by their place in `all`: the boxes are taken by index, not
            // compared with the ids one by one.
            let ends: Vec<usize> = [Some(edge.source.as_str()), edge.target.as_deref()]
                .into_iter()
                .flatten()
                .filter_map(position)
                .collect();
            let skip = excluded_with(&info, edge);
            let left_out: Vec<usize> = skip
                .iter()
                .filter_map(|id| position(id))
                .filter(|i| !ends.contains(i))
                .collect();
            let kept = || {
                all.iter()
                    .enumerate()
                    .filter(|(i, _)| !left_out.contains(i))
            };
            // The outlines of the boxes that are not ends are the same for every route: built once, lazily (#885: they were
            // built again for all boxes by each route that hits one, routes times boxes). Only the ends' are built here.
            let plain = plain.get_or_init(|| {
                all.iter()
                    .map(|(_, r, shape)| obstacle_with(false, r, *shape, params))
                    .collect::<Vec<Outline>>()
            });
            let end_outlines: Vec<(usize, Outline)> = ends
                .iter()
                .map(|&i| {
                    let (id, r, shape) = &all[i];
                    let outline = match corners_in(&info, id) {
                        Some(c) => Outline::of_corners(*shape, Some(&c), r),
                        None => obstacle_with(true, r, *shape, params),
                    };
                    (i, outline)
                })
                .collect();
            let obstacles: Vec<&Outline> = kept()
                .map(|(i, _)| {
                    end_outlines
                        .iter()
                        .find(|(end, _)| *end == i)
                        .map_or(&plain[i], |(_, outline)| outline)
                })
                .collect();
            let own: Vec<bool> = kept().map(|(i, _)| ends.contains(&i)).collect();
            if obstacles.iter().any(|o| hits_outline(route, o)) {
                grid_route(route, &obstacles, &own, params, counters)
                    .unwrap_or_else(|| route.clone())
            } else {
                route.clone()
            }
        })
        .collect()
}

/// A uniform grid over a set of boxes, to find the boxes that meet a query box without looking at all of them. `any_near`
/// tests exactly the boxes `apart` does not separate from the query (closed boxes that touch count as meeting).
struct BoxIndex {
    origin: (f64, f64),
    cell: f64,
    columns: usize,
    rows: usize,
    cells: Vec<Vec<u32>>,
}

impl BoxIndex {
    /// Cells along the longer side: 48 for up to 256 boxes, then 3 per square root of their number, to 192. A fixed 48 left
    /// about 140 boxes in a cell for a view of 3,000 nodes, and almost none of them met the query. Any size gives the same answers.
    fn target_cells(boxes: usize) -> f64 {
        (3. * (boxes as f64).sqrt()).ceil().clamp(48., 192.)
    }

    fn new(boxes: &[Bounds]) -> Self {
        let (mut x0, mut y0, mut x1, mut y1) = (
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        );
        for b in boxes {
            x0 = x0.min(b[0]);
            y0 = y0.min(b[1]);
            x1 = x1.max(b[2]);
            y1 = y1.max(b[3]);
        }
        if boxes.is_empty() || !(x1 - x0).is_finite() || !(y1 - y0).is_finite() {
            return Self {
                origin: (0., 0.),
                cell: 1.,
                columns: 0,
                rows: 0,
                cells: Vec::new(),
            };
        }
        let cell = ((x1 - x0).max(y1 - y0) / Self::target_cells(boxes.len())).max(1.);
        let columns = ((x1 - x0) / cell) as usize + 1;
        let rows = ((y1 - y0) / cell) as usize + 1;
        let mut index = Self {
            origin: (x0, y0),
            cell,
            columns,
            rows,
            cells: vec![Vec::new(); columns * rows],
        };
        for (i, b) in boxes.iter().enumerate() {
            let (c0, c1, r0, r1) = index.span(b);
            for r in r0..=r1 {
                for c in c0..=c1 {
                    index.cells[r * columns + c].push(i as u32);
                }
            }
        }
        index
    }

    /// The cells a closed box covers, clamped to the grid.
    fn span(&self, b: &Bounds) -> (usize, usize, usize, usize) {
        let col = |x: f64| {
            (((x - self.origin.0) / self.cell).floor().max(0.) as usize).min(self.columns - 1)
        };
        let row = |y: f64| {
            (((y - self.origin.1) / self.cell).floor().max(0.) as usize).min(self.rows - 1)
        };
        (col(b[0]), col(b[2]), row(b[1]), row(b[3]))
    }

    /// Whether `test` holds for any box that meets `query`; a box in several cells may be tested again.
    fn any_near(
        &self,
        boxes: &[Bounds],
        query: &Bounds,
        mut test: impl FnMut(usize) -> bool,
    ) -> bool {
        if self.cells.is_empty() {
            return false;
        }
        let (c0, c1, r0, r1) = self.span(query);
        for r in r0..=r1 {
            for c in c0..=c1 {
                for &i in &self.cells[r * self.columns + c] {
                    if !apart(query, &boxes[i as usize]) && test(i as usize) {
                        return true;
                    }
                }
            }
        }
        false
    }
}

fn grid_route(
    route: &Route,
    obstacles: &[&Outline],
    own: &[bool],
    params: Params,
    counters: &mut channel::SearchCounters,
) -> Option<Route> {
    let before = counters.legacy_grid_pops;
    let found = grid_route_search(route, obstacles, own, params, counters);
    *counters
        .legacy_grid_pops_by_route
        .entry(route.id.clone())
        .or_default() += (counters.legacy_grid_pops - before) as usize;
    found
}

fn grid_route_search(
    route: &Route,
    obstacles: &[&Outline],
    own: &[bool],
    params: Params,
    counters: &mut channel::SearchCounters,
) -> Option<Route> {
    let own_clearance = params.own_clearance;
    if route.points.len() < 2 {
        return None;
    }
    let start = route.points.first()?;
    let end = route.points.last()?;
    // The stub leaves the port at least the own clearance, and the lines beside an own node lie beyond it.
    let stub_length = own_clearance.max(6.);
    let stub = |p: &Point, q: &Point| Point {
        x: p.x
            + if (q.x - p.x).abs() < EPS {
                0.
            } else {
                (q.x - p.x).signum() * stub_length
            },
        y: p.y
            + if (q.y - p.y).abs() < EPS {
                0.
            } else {
                (q.y - p.y).signum() * stub_length
            },
    };
    // #156: when the stub runs into an obstacle (a neighbour closer than the stub is long, or a route that reaches its end
    // through the node), the search would give up. Then shorter stubs are tried, toward the route and straight out of the
    // side the port lies on, so a route can still leave through a narrow gap.
    let blocked = |p: &Point, q: &Point| {
        let segment = Route {
            id: String::new(),
            points: vec![p.clone(), q.clone()],
            ..route.clone()
        };
        obstacles.iter().any(|o| hits_outline(&segment, o))
    };
    // The outward direction of the side of an own node that `p` lies on.
    let outward = |p: &Point| -> Option<(f64, f64)> {
        obstacles.iter().zip(own).find_map(|(o, own)| {
            if !own {
                return None;
            }
            let r = o.bounds();
            let near = |u: f64, v: f64| (u - v).abs() < 0.5;
            let inside_x = p.x >= r.x - 0.5 && p.x <= r.x + r.width + 0.5;
            let inside_y = p.y >= r.y - 0.5 && p.y <= r.y + r.height + 0.5;
            if near(p.x, r.x) && inside_y {
                Some((-1., 0.))
            } else if near(p.x, r.x + r.width) && inside_y {
                Some((1., 0.))
            } else if near(p.y, r.y) && inside_x {
                Some((0., -1.))
            } else if near(p.y, r.y + r.height) && inside_x {
                Some((0., 1.))
            } else {
                None
            }
        })
    };
    let end_stub = |p: &Point, toward: &Point, short: bool| {
        let first = stub(p, toward);
        if !blocked(p, &first) {
            return first;
        }
        let along = |length: f64, (dx, dy): (f64, f64)| Point {
            x: p.x + dx * length,
            y: p.y + dy * length,
        };
        let toward_direction = (
            if (toward.x - p.x).abs() < EPS {
                0.
            } else {
                (toward.x - p.x).signum()
            },
            if (toward.y - p.y).abs() < EPS {
                0.
            } else {
                (toward.y - p.y).signum()
            },
        );
        let directions = std::iter::once(toward_direction).chain(outward(p));
        // #203, sparse grid, for a route that runs through a drawn box: a port closer to a neighbour's clearance than 3 units
        // still gets a stub shorter than the gap (the route then runs along the gap), and a port with no room at all leaves
        // along its node's edge (a stub of no length).
        let lengths: &[f64] = if short {
            &[stub_length, 6., 3., 1., 0.25, 0.]
        } else {
            &[stub_length, 6., 3.]
        };
        for &length in lengths {
            for direction in directions.clone() {
                let candidate = along(length, direction);
                if !blocked(p, &candidate) {
                    return candidate;
                }
            }
        }
        first
    };
    let stubs = |short: bool| {
        (
            end_stub(start, &route.points[1], short),
            end_stub(end, &route.points[route.points.len() - 2], short),
        )
    };
    let (a, b) = stubs(false);
    // The grid lines: beside every obstacle (those that meet `window`, when there is one) and at the two ends of the route.
    let lines = |window: Option<&Bounds>| -> (Vec<f64>, Vec<f64>) {
        let mut xs = vec![a.x, b.x];
        let mut ys = vec![a.y, b.y];
        for (index, o) in obstacles.iter().enumerate() {
            let mut r = o.bounds();
            if own.get(index) == Some(&true) && own_clearance > 0. {
                r = Rect {
                    x: r.x - own_clearance,
                    y: r.y - own_clearance,
                    width: r.width + 2. * own_clearance,
                    height: r.height + 2. * own_clearance,
                };
            }
            if window.is_some_and(|w| apart(w, &rect_bounds(&r))) {
                continue;
            }
            xs.extend([r.x - 6., r.x + r.width + 6.]);
            ys.extend([r.y - 6., r.y + r.height + 6.]);
            // A disc's free corners inside its box need grid lines too.
            if matches!(o, Outline::Disc { .. } | Outline::Poly(_)) {
                xs.extend([r.x + 6., r.x + r.width - 6.]);
                ys.extend([r.y + 6., r.y + r.height - 6.]);
            }
        }
        xs.sort_unstable_by(f64::total_cmp);
        xs.dedup();
        ys.sort_unstable_by(f64::total_cmp);
        ys.dedup();
        (xs, ys)
    };
    let (xs, ys) = lines(None);
    if xs.len().checked_mul(ys.len())? <= GRID_LIMIT {
        return search_grid(route, obstacles, start, end, (&a, &b), xs, ys, counters);
    }
    // #203: with `sparse_grid`, the sparse grid of the whole view (`sparse_lines`) is searched first: it has a fraction of
    // the lines and holds a way between the stubs whenever the rectangles leave one. Where it finds none (a disc's free
    // corner may need a line it does not have) or is over its own limit, the windows are searched as without it.
    let sparse = |counters: &mut channel::SearchCounters| -> Option<Route> {
        // The repair also keeps the clearance round the boxes, so a route can be repaired that runs through no drawn box.
        // Only one that does (the obstacles of the other nodes without their clearance) gets the last means of the sparse
        // grid: a stub shorter than the gap at its port, and a line in every channel of no width (boxes that touch, which
        // the layout leaves between siblings), searched only after the first search found no way. Any other route keeps
        // clear of the boxes on both sides or stays as it is.
        let clearance = params.clearance.max(0.);
        let through_a_box = obstacles.iter().enumerate().any(|(i, o)| {
            if clearance == 0. || own.get(i) == Some(&true) {
                return hits_outline(route, o);
            }
            let r = o.bounds();
            let drawn = Rect {
                x: r.x + clearance,
                y: r.y + clearance,
                width: (r.width - 2. * clearance).max(0.),
                height: (r.height - 2. * clearance).max(0.),
            };
            hits_outline(route, &Outline::Rect(drawn))
        });
        let (a, b) = if through_a_box {
            stubs(true)
        } else {
            (a.clone(), b.clone())
        };
        let rounds: &[bool] = if through_a_box {
            &[false, true]
        } else {
            &[false]
        };
        for &touching in rounds {
            let sparse_x = sparse_lines(obstacles, own, own_clearance, true, [a.x, b.x], touching);
            let sparse_y = sparse_lines(obstacles, own, own_clearance, false, [a.y, b.y], touching);
            if sparse_x
                .len()
                .checked_mul(sparse_y.len())
                .is_some_and(|cells| cells <= SPARSE_LIMIT)
            {
                let found =
                    search_turns(route, obstacles, (&a, &b), &sparse_x, &sparse_y, counters);
                if found.is_some() {
                    counters.sparse_grids += 1;
                    return found;
                }
            }
        }
        None
    };
    if params.sparse_grid {
        if let Some(found) = sparse(counters) {
            return Some(found);
        }
    }
    // The whole view gives more grid lines than the search can hold. Before the route is given up, the lines are taken only from
    // the obstacles near it, in windows that grow (the freedom of a step is still tested against every obstacle, so a route found
    // in a window is as valid as one found on the whole grid). Views within the limit never get here or to the sparse grid, so
    // their output is unchanged.
    let around = route_bounds(route);
    for reach in WINDOW_REACH {
        let window = [
            around[0] - reach,
            around[1] - reach,
            around[2] + reach,
            around[3] + reach,
        ];
        let (xs, ys) = lines(Some(&window));
        if xs.len().checked_mul(ys.len())? > GRID_LIMIT {
            break;
        }
        if let Some(found) = search_grid(route, obstacles, start, end, (&a, &b), xs, ys, counters) {
            counters.windowed_grids += 1;
            return Some(found);
        }
    }
    // Provisional (#1146): in a view with containers (`sparse_last`), a route the windows found no way for gets the sparse
    // grid as a last means, as with the option it gets it first. Without this, such a route kept its shape through the boxes
    // (organic areas with containers above about 100 nodes). Routes the windows found a way for are unchanged.
    if !params.sparse_grid && params.sparse_last {
        sparse(counters)
    } else {
        None
    }
}

/// The most grid cells the repair search holds for one route.
const GRID_LIMIT: usize = 120_000;
/// How far around a route's box (layout units) the windows reach, when the whole view gives too many grid lines.
const WINDOW_REACH: [f64; 3] = [120., 480., 1920.];

/// The most cells of the sparse grid (`Params::sparse_grid`).
const SPARSE_LIMIT: usize = 480_000;
/// The cost of a bend on the sparse grid (layout units), as the bus taps' search takes it.
const SPARSE_TURN: f64 = 24.;
/// The distance of a line beyond the outermost box edge, and beside an own node or a disc, as on the full grid.
const SPARSE_MARGIN: f64 = 6.;

/// One coordinate where boxes start or end along an axis; edges closer than `EPS` are one.
struct Edges {
    first: f64,
    last: f64,
    starts: bool,
    ends: bool,
    /// The largest own clearance of an own box that starts here, and of one that ends here.
    start_clearance: f64,
    end_clearance: f64,
}

/// The lines of the sparse grid across the x axis (`vertical`: lines x = const) or the y axis. Between two box edges
/// every position meets the same boxes. Only the gaps from an edge where a box ends to the next edge where one begins get
/// a line: any other gap meets all the boxes of a neighbouring gap and more, so a way along it can be moved there. With
/// the two lines beyond the outermost edges and the lines through the route's `ends`, a grid of these lines holds an
/// orthogonal way between the ends whenever the rectangles leave one through gaps wider than a rounding error (2 `EPS`):
/// boxes that touch more closely leave a channel of no width, which gets no line. A line runs in the middle of its gap,
/// farther from an own node than its clearance where the gap allows it. A disc, and an own node with a clearance, also keep
/// lines beside them as the full grid has them.
fn sparse_lines(
    obstacles: &[&Outline],
    own: &[bool],
    own_clearance: f64,
    vertical: bool,
    ends: [f64; 2],
    touching: bool,
) -> Vec<f64> {
    let mut lines = ends.to_vec();
    // (coordinate, whether a box starts there, own clearance).
    let mut sides: Vec<(f64, bool, f64)> = Vec::with_capacity(2 * obstacles.len());
    for (index, o) in obstacles.iter().enumerate() {
        let r = o.bounds();
        let (low, high) = if vertical {
            (r.x, r.x + r.width)
        } else {
            (r.y, r.y + r.height)
        };
        let clearance = if own.get(index) == Some(&true) {
            own_clearance.max(0.)
        } else {
            0.
        };
        sides.push((low, true, clearance));
        sides.push((high, false, clearance));
        let (outer_low, outer_high) = (low - clearance, high + clearance);
        if clearance > 0. {
            lines.extend([outer_low - SPARSE_MARGIN, outer_high + SPARSE_MARGIN]);
        }
        if matches!(o, Outline::Disc { .. } | Outline::Poly(_)) {
            lines.extend([
                outer_low - SPARSE_MARGIN,
                outer_low + SPARSE_MARGIN,
                outer_high - SPARSE_MARGIN,
                outer_high + SPARSE_MARGIN,
            ]);
        }
    }
    sides.stable_sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut edges: Vec<Edges> = Vec::new();
    for (at, starts, clearance) in sides {
        if edges.last().is_none_or(|e| at - e.first >= EPS) {
            edges.push(Edges {
                first: at,
                last: at,
                starts: false,
                ends: false,
                start_clearance: 0.,
                end_clearance: 0.,
            });
        }
        let e = edges.last_mut().expect("pushed above");
        e.last = at;
        if starts {
            e.starts = true;
            e.start_clearance = e.start_clearance.max(clearance);
        } else {
            e.ends = true;
            e.end_clearance = e.end_clearance.max(clearance);
        }
    }
    if let (Some(first), Some(last)) = (edges.first(), edges.last()) {
        lines.push(first.first - first.start_clearance - SPARSE_MARGIN);
        lines.push(last.last + last.end_clearance + SPARSE_MARGIN);
    }
    if touching {
        // Where a box ends and another begins within `EPS`, the channel between them has no width; a line on the edge
        // is free of both (a segment on a box's edge is not inside it).
        lines.extend(
            edges
                .iter()
                .filter(|e| e.starts && e.ends)
                .map(|e| (e.first + e.last) / 2.),
        );
    }
    for pair in edges.windows(2) {
        let (low, high) = (&pair[0], &pair[1]);
        if !(low.ends && high.starts) {
            continue;
        }
        let middle = (low.last + high.first) / 2.;
        let from = low.last + low.end_clearance;
        let to = high.first - high.start_clearance;
        lines.push(if from <= to {
            middle.clamp(from, to)
        } else {
            middle
        });
    }
    lines.sort_unstable_by(f64::total_cmp);
    lines.dedup();
    lines
}

/// A* over the grid `xs` x `ys` from `a` to `b` that charges `SPARSE_TURN` for every bend, the bends at the two stubs
/// included. A state is a grid point and the axis it is reached along. Equal estimates are taken farthest first, then by
/// state, so the way found depends on the input only.
fn search_turns(
    route: &Route,
    obstacles: &[&Outline],
    (a, b): (&Point, &Point),
    xs: &[f64],
    ys: &[f64],
    counters: &mut channel::SearchCounters,
) -> Option<Route> {
    use std::cmp::Reverse;
    use std::collections::BinaryHeap;
    let start = route.points.first()?;
    let end = route.points.last()?;
    let width = xs.len();
    let count = width.checked_mul(ys.len())?;
    let at = |p: &Point| {
        Some(
            ys.binary_search_by(|v| v.total_cmp(&p.y)).ok()? * width
                + xs.binary_search_by(|v| v.total_cmp(&p.x)).ok()?,
        )
    };
    let source = at(a)?;
    let target = at(b)?;
    let point = |i: usize| Point {
        x: xs[i % width],
        y: ys[i / width],
    };
    let steps = FreeSteps::new(obstacles);
    if !steps.free(start, a) || !steps.free(b, end) {
        return None;
    }
    // Axis 0 is horizontal, 1 vertical.
    let axis = |p: &Point, q: &Point| usize::from((p.y - q.y).abs() >= EPS);
    let (leaving, arriving) = (axis(start, a), axis(b, end));
    let turn = (SPARSE_TURN * 1000.) as u64;
    let states = count.checked_mul(2)?;
    let mut costs = vec![u64::MAX; states];
    let mut parents = vec![u32::MAX; states];
    let mut queue = BinaryHeap::new();
    let goal = point(target);
    let remaining = |i: usize| {
        let p = point(i);
        (((p.x - goal.x).abs() + (p.y - goal.y).abs()) * 1000.)
            .floor()
            .min(u64::MAX as f64) as u64
    };
    let first = 2 * source + leaving;
    costs[first] = 0;
    queue.push(Reverse((remaining(source), Reverse(0u64), first)));
    // The cheapest arrival at the target so far, with the bend into the last stub, and its state.
    let mut best: Option<(u64, usize)> = None;
    while let Some(Reverse((estimate, Reverse(cost), state))) = queue.pop() {
        if best.is_some_and(|(total, _)| estimate >= total) {
            break;
        }
        counters.legacy_grid_pops += 1;
        if counters.over_limit() {
            break;
        }
        if cost != costs[state] {
            continue;
        }
        let (i, along) = (state / 2, state % 2);
        if i == target {
            let total = cost.saturating_add(if along == arriving { 0 } else { turn });
            if best.is_none_or(|(known, _)| total < known) {
                best = Some((total, state));
            }
            continue;
        }
        let p = point(i);
        let neighbors = [
            ((i % width > 0).then(|| i - 1), 0),
            ((i % width + 1 < width).then(|| i + 1), 0),
            ((i >= width).then(|| i - width), 1),
            ((i + width < count).then(|| i + width), 1),
        ];
        for (j, direction) in neighbors {
            let Some(j) = j else { continue };
            let q = point(j);
            let length = (((p.x - q.x).abs() + (p.y - q.y).abs()) * 1000.)
                .ceil()
                .min(u64::MAX as f64) as u64;
            let next = cost
                .saturating_add(length)
                .saturating_add(1)
                .saturating_add(if direction == along { 0 } else { turn });
            let reached = 2 * j + direction;
            if next < costs[reached] && steps.free(&p, &q) {
                costs[reached] = next;
                parents[reached] = state as u32;
                queue.push(Reverse((
                    next.saturating_add(remaining(j)),
                    Reverse(next),
                    reached,
                )));
            }
        }
    }
    let (_, mut state) = best?;
    let mut path = vec![end.clone()];
    loop {
        path.push(point(state / 2));
        if state == first {
            break;
        }
        state = parents[state] as usize;
    }
    path.push(start.clone());
    path.reverse();
    let mut repaired = route.clone();
    repaired.points = path;
    Some(clean(repaired))
}

/// Whether a step of a grid search is free of the obstacles.
struct FreeSteps<'a> {
    obstacles: &'a [&'a Outline],
    boxes: Vec<Bounds>,
    grid: BoxIndex,
}

impl<'a> FreeSteps<'a> {
    fn new(obstacles: &'a [&'a Outline]) -> Self {
        let boxes: Vec<Bounds> = obstacles.iter().map(|o| rect_bounds(&o.bounds())).collect();
        let grid = BoxIndex::new(&boxes);
        FreeSteps {
            obstacles,
            boxes,
            grid,
        }
    }

    /// The same prefilter `hits_outline` applies first, here without building a route for every grid step: only the
    /// obstacles whose box meets the segment's box are tested, so the result is the one a test against all obstacles
    /// gives.
    fn free(&self, p: &Point, q: &Point) -> bool {
        let reach = [p.x.min(q.x), p.y.min(q.y), p.x.max(q.x), p.y.max(q.y)];
        let segment = [p.clone(), q.clone()];
        !self.grid.any_near(&self.boxes, &reach, |i| {
            hits_outline_points(&reach, &segment, self.obstacles[i])
        })
    }
}

/// A* over the grid `xs` x `ys` from `a` to `b`, using the Dijkstra tie order for equal-cost paths.
#[allow(clippy::too_many_arguments)]
fn search_grid(
    route: &Route,
    obstacles: &[&Outline],
    start: &Point,
    end: &Point,
    (a, b): (&Point, &Point),
    xs: Vec<f64>,
    ys: Vec<f64>,
    counters: &mut channel::SearchCounters,
) -> Option<Route> {
    use std::cmp::Reverse;
    use std::collections::BinaryHeap;
    let width = xs.len();
    let count = width.checked_mul(ys.len())?;
    let at = |p: &Point| {
        Some(
            ys.binary_search_by(|v| v.total_cmp(&p.y)).ok()? * width
                + xs.binary_search_by(|v| v.total_cmp(&p.x)).ok()?,
        )
    };
    let source = at(a)?;
    let target = at(b)?;
    let point = |i: usize| Point {
        x: xs[i % width],
        y: ys[i / width],
    };
    let steps = FreeSteps::new(obstacles);
    let free = |p: &Point, q: &Point| steps.free(p, q);
    if !free(start, a) || !free(b, end) {
        return None;
    }
    let mut costs = vec![u64::MAX; count];
    let mut queue = BinaryHeap::new();
    costs[source] = 0;
    let target_point = point(target);
    let remaining_cost = |i: usize| {
        let p = point(i);
        (((p.x - target_point.x).abs() + (p.y - target_point.y).abs()) * 1000.)
            .floor()
            .min(u64::MAX as f64) as u64
    };
    let edge_cost = |p: &Point, q: &Point| {
        (((p.x - q.x).abs() + (p.y - q.y).abs()) * 1000.)
            .ceil()
            .min(u64::MAX as f64) as u64
    };
    queue.push(Reverse((remaining_cost(source), 0u64, source)));
    let mut target_cost = None;
    // Drain the optimal f-score frontier so equal-cost predecessors are available for Dijkstra-compatible reconstruction.
    while let Some(Reverse((estimate, cost, i))) = queue.pop() {
        if target_cost.is_some_and(|best| estimate > best) {
            break;
        }
        counters.legacy_grid_pops += 1;
        if counters.over_limit() {
            break;
        }
        if cost != costs[i] {
            continue;
        }
        if i == target {
            target_cost = Some(cost);
            continue;
        }
        let p = point(i);
        let neighbors = [
            (i % width > 0).then(|| i - 1),
            (i % width + 1 < width).then(|| i + 1),
            (i >= width).then(|| i - width),
            (i + width < count).then(|| i + width),
        ];
        for j in neighbors.into_iter().flatten() {
            let q = point(j);
            let next = cost.saturating_add(edge_cost(&p, &q)).saturating_add(1);
            if next < costs[j] && free(&p, &q) {
                costs[j] = next;
                queue.push(Reverse((next.saturating_add(remaining_cost(j)), next, j)));
            }
        }
    }
    if costs[target] == u64::MAX {
        return None;
    }
    let mut path = vec![end.clone()];
    let mut cursor = target;
    loop {
        path.push(point(cursor));
        if cursor == source {
            break;
        }
        let p = point(cursor);
        let parents = [
            (cursor % width > 0).then(|| cursor - 1),
            (cursor % width + 1 < width).then(|| cursor + 1),
            (cursor >= width).then(|| cursor - width),
            (cursor + width < count).then(|| cursor + width),
        ];
        cursor = parents
            .into_iter()
            .flatten()
            .filter_map(|parent| {
                if costs[parent] == u64::MAX {
                    return None;
                }
                let q = point(parent);
                let candidate = costs[parent]
                    .saturating_add(edge_cost(&q, &p))
                    .saturating_add(1);
                (candidate == costs[cursor] && free(&q, &p)).then_some((costs[parent], parent))
            })
            // Dijkstra's queue takes the first shortest predecessor by (distance, grid index).
            .min()
            .map(|(_, parent)| parent)?;
    }
    path.push(start.clone());
    path.reverse();
    let mut repaired = route.clone();
    repaired.points = path;
    Some(clean(repaired))
}

#[cfg(test)]
mod properties;
#[cfg(test)]
mod tests {
    use super::*;
    fn r(points: &[(f64, f64)]) -> Route {
        Route {
            weight: 1,
            bundle_of: None,
            id: "e".into(),
            points: points.iter().map(|(x, y)| Point { x: *x, y: *y }).collect(),
        }
    }
    #[test]
    fn shares_segment_unbounded_is_shares_segment_without_the_test_of_the_boxes() {
        // The box of the first segment alone lies a rounding error above the other route's box, so the strict test says apart;
        // the box of the whole route does not (it goes down), and the route shares its first segment.
        let low = 52392.704772625075;
        let high = 52392.70477262508;
        let other = r(&[(13055., 46071.), (13055., low), (1040., low)]);
        let first = r(&[(4300., high), (1666., high)]);
        let whole = r(&[(4300., high), (1666., high), (1666., high - 100.)]);
        assert!(!shares_segment(&first, &other));
        assert!(shares_segment_unbounded(&first, &other));
        assert!(shares_segment(&whole, &other));
        assert!(shares_segment_unbounded(&whole, &other));
        assert!(!shares_segment_unbounded(&r(&[(0., 0.), (5., 0.)]), &other));
    }

    #[test]
    fn corridor_search_avoids_staggered_obstacles_and_endpoint_bodies() {
        let a = Rect {
            x: 0.,
            y: 0.,
            width: 10.,
            height: 10.,
        };
        let b = Rect {
            x: 100.,
            y: 0.,
            width: 10.,
            height: 10.,
        };
        let one = Rect {
            x: 25.,
            y: -20.,
            width: 15.,
            height: 50.,
        };
        let two = Rect {
            x: 60.,
            y: -40.,
            width: 15.,
            height: 50.,
        };
        let outlines: Vec<Outline> = [&a, &b, &one, &two]
            .into_iter()
            .map(|r| Outline::Rect(r.clone()))
            .collect();
        let obstacles: Vec<&Outline> = outlines.iter().collect();
        let original = r(&[(10., 5.), (16., 5.), (94., 5.), (100., 5.)]);
        let repaired = grid_route(
            &original,
            &obstacles,
            &[],
            Params::default(),
            &mut channel::SearchCounters::default(),
        )
        .unwrap();
        assert!(obstacles.iter().all(|o| !hits_outline(&repaired, o)));
        assert!(repaired
            .points
            .windows(2)
            .all(|w| horizontal(&w[0], &w[1]) || vertical(&w[0], &w[1])));
        assert!(repaired.points[1].x > 10.);
        assert!(repaired.points[repaired.points.len() - 2].x < 100.);
    }
    /// A view with so many distinct coordinates that the grid of the whole view is over the limit of the search: the route is not given
    /// up, it is found on a grid from the obstacles near it, and still avoids every obstacle (also the far ones).
    #[test]
    fn a_route_is_found_when_the_grid_of_the_whole_view_is_over_the_limit() {
        let mut outlines: Vec<Outline> = [
            (0., 0., 10., 10.),
            (100., 0., 10., 10.),
            (25., -20., 15., 50.),
            (60., -40., 15., 50.),
        ]
        .into_iter()
        .map(|(x, y, width, height)| {
            Outline::Rect(Rect {
                x,
                y,
                width,
                height,
            })
        })
        .collect();
        // Far from the route, 400 boxes at coordinates of their own: 1,600 lines on each axis.
        for i in 0..400 {
            let t = i as f64;
            outlines.push(Outline::Rect(Rect {
                x: 1000. + t * 7.31,
                y: 1000. + t * 5.17,
                width: 3.,
                height: 3.,
            }));
        }
        let obstacles: Vec<&Outline> = outlines.iter().collect();
        let original = r(&[(10., 5.), (16., 5.), (94., 5.), (100., 5.)]);
        let mut counters = channel::SearchCounters::default();
        let params = Params::default();
        let repaired = grid_route(&original, &obstacles, &[], params, &mut counters)
            .expect("the route is found on a window of the grid");
        assert_eq!(counters.windowed_grids, 1);
        assert!(obstacles.iter().all(|o| !hits_outline(&repaired, o)));
        assert!(repaired
            .points
            .windows(2)
            .all(|w| horizontal(&w[0], &w[1]) || vertical(&w[0], &w[1])));
        // Without the far boxes the whole grid is within the limit and no window is used.
        let near: Vec<&Outline> = outlines[..4].iter().collect();
        let mut counters = channel::SearchCounters::default();
        assert!(grid_route(&original, &near, &[], params, &mut counters).is_some());
        assert_eq!(counters.windowed_grids, 0);
    }
    fn boxes(list: &[(f64, f64, f64, f64)]) -> Vec<Outline> {
        list.iter()
            .map(|&(x, y, width, height)| {
                Outline::Rect(Rect {
                    x,
                    y,
                    width,
                    height,
                })
            })
            .collect()
    }

    /// `count` small boxes far from the origin at coordinates of their own, so that the grid of the whole view is over
    /// the limit of the search.
    fn far_boxes(count: usize) -> Vec<Outline> {
        let list: Vec<_> = (0..count)
            .map(|i| {
                let t = i as f64;
                (20_000. + t * 7.31, 20_000. + t * 5.17, 3., 3.)
            })
            .collect();
        boxes(&list)
    }

    fn orthogonal_and_free(route: &Route, obstacles: &[&Outline]) {
        assert!(obstacles.iter().all(|o| !hits_outline(route, o)));
        assert!(route
            .points
            .windows(2)
            .all(|w| horizontal(&w[0], &w[1]) || vertical(&w[0], &w[1])));
    }

    /// #203: over the limit, a way that leaves the windows around the route is found only with the sparse grid (first with the
    /// option, as the last means without it, #1146).
    #[test]
    fn the_sparse_grid_finds_a_way_the_windows_do_not_reach() {
        // A wall between the two ends that reaches 4,000 units to both sides, farther than the widest window, built of
        // overlapping pieces: a window only has the lines of the pieces it meets.
        let mut outlines = boxes(&[(0., 0., 10., 10.), (100., 0., 10., 10.)]);
        let pieces: Vec<_> = (-40..40)
            .map(|i| (50., f64::from(i) * 100., 10., 101.))
            .collect();
        outlines.extend(boxes(&pieces));
        outlines.extend(far_boxes(400));
        let obstacles: Vec<&Outline> = outlines.iter().collect();
        let original = r(&[(10., 5.), (16., 5.), (94., 5.), (100., 5.)]);
        let mut counters = channel::SearchCounters::default();
        // Without the option the sparse grid is the last means in a view with containers (#1146): the same way, after the
        // windows found none; without containers nothing is found.
        assert!(grid_route(&original, &obstacles, &[], Params::default(), &mut counters).is_none());
        let mut last = channel::SearchCounters::default();
        let last_means = Params {
            sparse_last: true,
            ..Params::default()
        };
        let without = grid_route(&original, &obstacles, &[], last_means, &mut last);
        assert_eq!((last.sparse_grids, last.windowed_grids), (1, 0));
        let params = Params {
            sparse_grid: true,
            ..Params::default()
        };
        let found = grid_route(&original, &obstacles, &[], params, &mut counters)
            .expect("a way round the wall");
        assert_eq!((counters.sparse_grids, counters.windowed_grids), (1, 0));
        assert_eq!(without.map(|r| r.points), Some(found.points.clone()));
        orthogonal_and_free(&found, &obstacles);
        assert_eq!(found.points.first(), original.points.first());
        assert_eq!(found.points.last(), original.points.last());
        // Round one end of the wall, with the four bends that takes.
        assert_eq!(found.points.len(), 6, "{:?}", found.points);
    }

    /// #203: a gap narrower than the 6 units the full grid keeps its lines from a box holds a line of the sparse grid.
    #[test]
    fn the_sparse_grid_passes_a_gap_the_full_grid_has_no_line_in() {
        let mut outlines = boxes(&[
            (0., 0., 10., 10.),
            (100., 0., 10., 10.),
            // Two walls with a gap of 4 units between y = 40 and y = 44.
            (50., -4_000., 10., 4_040.),
            (50., 44., 10., 4_000.),
        ]);
        outlines.extend(far_boxes(400));
        let obstacles: Vec<&Outline> = outlines.iter().collect();
        let original = r(&[(10., 5.), (16., 5.), (94., 5.), (100., 5.)]);
        let params = Params {
            sparse_grid: true,
            ..Params::default()
        };
        let mut counters = channel::SearchCounters::default();
        let found = grid_route(&original, &obstacles, &[], params, &mut counters)
            .expect("a way through the gap");
        orthogonal_and_free(&found, &obstacles);
        assert!(
            found.points.windows(2).any(|w| horizontal(&w[0], &w[1])
                && w[0].y > 40.
                && w[0].y < 44.
                && w[0].x.min(w[1].x) < 50.
                && w[0].x.max(w[1].x) > 60.),
            "{:?}",
            found.points
        );
    }

    /// #203: boxes that touch leave a channel of no width; a route with no other way runs along it, on the edge the two
    /// share, and one with a way is not drawn there.
    #[test]
    fn the_sparse_grid_runs_along_a_channel_of_no_width_only_when_it_must() {
        // A room closed all round, cut in two by a wall of two pieces that touch at y = 5.
        let mut outlines = boxes(&[
            (0., 0., 10., 10.),
            (100., 0., 10., 10.),
            (-50., -60., 260., 50.),
            (-50., 20., 260., 50.),
            (-60., -60., 10., 130.),
            (210., -60., 10., 130.),
            (50., -10., 10., 15.),
            (50., 5., 10., 15.),
        ]);
        outlines.extend(far_boxes(400));
        let obstacles: Vec<&Outline> = outlines.iter().collect();
        let original = r(&[(10., 5.), (16., 5.), (94., 5.), (100., 5.)]);
        let params = Params {
            sparse_grid: true,
            ..Params::default()
        };
        let mut counters = channel::SearchCounters::default();
        let found = grid_route(&original, &obstacles, &[], params, &mut counters)
            .expect("a way along the shared edge");
        orthogonal_and_free(&found, &obstacles);
        assert!(
            found.points.windows(2).any(|w| horizontal(&w[0], &w[1])
                && (w[0].y - 5.).abs() < 1e-6
                && w[0].x.min(w[1].x) < 50.
                && w[0].x.max(w[1].x) > 60.),
            "{:?}",
            found.points
        );
        // With a gap of 4 units next to it the route keeps clear of both walls.
        let mut outlines = boxes(&[
            (0., 0., 10., 10.),
            (100., 0., 10., 10.),
            (50., -4_000., 10., 4_040.),
            (50., 44., 10., 4_000.),
        ]);
        outlines.extend(far_boxes(400));
        let obstacles: Vec<&Outline> = outlines.iter().collect();
        let found = grid_route(&original, &obstacles, &[], params, &mut counters).expect("the gap");
        assert!(
            found.points.windows(2).any(|w| horizontal(&w[0], &w[1])
                && w[0].y > 40.
                && w[0].y < 44.
                && w[0].x.min(w[1].x) < 50.
                && w[0].x.max(w[1].x) > 60.),
            "{:?}",
            found.points
        );
    }

    /// #203: a port closer to a neighbour's clearance than the shortest stub still leaves it, by a stub shorter than the
    /// gap; without the option the sparse grid is the last means.
    #[test]
    fn the_sparse_grid_leaves_a_port_in_a_gap_narrower_than_a_stub() {
        // The port at (10, 5) on the right side of the first box; a wall 0.4 units beyond it reaches 3,000 units up and
        // down, so the route has to run along the gap to the end of the wall.
        let mut outlines = boxes(&[
            (0., 0., 10., 10.),
            (100., 0., 10., 10.),
            (10.4, -3_000., 30., 6_000.),
        ]);
        outlines.extend(far_boxes(400));
        let obstacles: Vec<&Outline> = outlines.iter().collect();
        let own: Vec<bool> = (0..obstacles.len()).map(|i| i < 2).collect();
        let original = r(&[(10., 5.), (16., 5.), (94., 5.), (100., 5.)]);
        let mut counters = channel::SearchCounters::default();
        assert!(grid_route(
            &original,
            &obstacles,
            &own,
            Params::default(),
            &mut counters
        )
        .is_none());
        let last_means = Params {
            sparse_last: true,
            ..Params::default()
        };
        let without = grid_route(&original, &obstacles, &own, last_means, &mut counters);
        let params = Params {
            sparse_grid: true,
            ..Params::default()
        };
        let found = grid_route(&original, &obstacles, &own, params, &mut counters)
            .expect("a stub shorter than the gap");
        // Without the option the sparse grid is the last means in a view with containers (#1146): the same route.
        assert_eq!(without.map(|r| r.points), Some(found.points.clone()));
        orthogonal_and_free(&found, &obstacles);
        assert_eq!(found.points.first(), original.points.first());
        assert!(found.points.iter().any(|p| p.y.abs() > 2_999.));
    }

    /// #203: within the limit of the full grid the option changes nothing.
    #[test]
    fn the_sparse_grid_option_does_nothing_within_the_limit() {
        let outlines = boxes(&[
            (0., 0., 10., 10.),
            (100., 0., 10., 10.),
            (25., -20., 15., 50.),
            (60., -40., 15., 50.),
        ]);
        let obstacles: Vec<&Outline> = outlines.iter().collect();
        let original = r(&[(10., 5.), (16., 5.), (94., 5.), (100., 5.)]);
        let search = |sparse_grid| {
            let mut counters = channel::SearchCounters::default();
            let params = Params {
                sparse_grid,
                ..Params::default()
            };
            let found = grid_route(&original, &obstacles, &[], params, &mut counters);
            (found.map(|r| r.points), counters)
        };
        assert_eq!(search(false), search(true));
    }

    /// #203: the sparse grid holds a way exactly when the grid with a line in every gap between box edges, which stands
    /// for every position, holds one. Random overlapping and touching boxes on integer coordinates, with and without a
    /// clearance of the end boxes.
    #[test]
    fn the_sparse_grid_reaches_whatever_every_position_reaches() {
        let mut state: u64 = 203;
        let mut next = move |below: u64| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (state >> 33) % below
        };
        // A line in the middle of every gap, and beyond the outermost edges.
        let every = |obstacles: &[&Outline], vertical: bool, ends: [f64; 2]| {
            let mut edges: Vec<f64> = obstacles
                .iter()
                .flat_map(|o| {
                    let r = o.bounds();
                    if vertical {
                        [r.x, r.x + r.width]
                    } else {
                        [r.y, r.y + r.height]
                    }
                })
                .collect();
            edges.stable_sort_by(f64::total_cmp);
            edges.dedup();
            let mut lines = ends.to_vec();
            lines.extend([edges[0] - 6., edges[edges.len() - 1] + 6.]);
            lines.extend(edges.windows(2).map(|w| (w[0] + w[1]) / 2.));
            lines.stable_sort_by(f64::total_cmp);
            lines.dedup();
            lines
        };
        let (mut found, mut blocked, mut fewer) = (0, 0, 0);
        for round in 0..600 {
            let mut list = vec![(0., 40., 10., 10.), (90., 40., 10., 10.)];
            for _ in 0..8 + next(30) {
                let (x, y) = (next(100) as f64 - 5., next(100) as f64 - 5.);
                let (w, h) = (1 + next(25), 1 + next(25));
                list.push((x, y, w as f64, h as f64));
            }
            let outlines = boxes(&list);
            let obstacles: Vec<&Outline> = outlines.iter().collect();
            let mut own = vec![false; obstacles.len()];
            own[..2].fill(true);
            let clearance = if round % 2 == 0 { 0. } else { 7. };
            let original = r(&[(10., 45.), (11., 45.), (89., 45.), (90., 45.)]);
            let (a, b) = (original.points[1].clone(), original.points[2].clone());
            let mut counters = channel::SearchCounters::default();
            let mut reach = |xs: &[f64], ys: &[f64]| {
                search_turns(&original, &obstacles, (&a, &b), xs, ys, &mut counters)
            };
            let all = reach(
                &every(&obstacles, true, [a.x, b.x]),
                &every(&obstacles, false, [a.y, b.y]),
            );
            let xs = sparse_lines(&obstacles, &own, clearance, true, [a.x, b.x], false);
            let ys = sparse_lines(&obstacles, &own, clearance, false, [a.y, b.y], false);
            let sparse = reach(&xs, &ys);
            assert_eq!(all.is_some(), sparse.is_some(), "round {round}: {list:?}");
            fewer += usize::from(xs.len() < every(&obstacles, true, [a.x, b.x]).len());
            match sparse {
                Some(route) => {
                    orthogonal_and_free(&route, &obstacles);
                    found += 1;
                }
                None => blocked += 1,
            }
        }
        // Both answers occur, and the sparse grid is the smaller one.
        assert!(
            found > 50 && blocked > 50,
            "{found} found, {blocked} blocked"
        );
        assert!(fewer > 500, "{fewer}");
    }

    /// A straight run split at a vertex is one line: a route crossing it exactly at that vertex crosses once. Touching
    /// an end does not cross; a reversal (spike) is kept as drawn; redundant points on a run change nothing.
    #[test]
    fn crossing_at_a_split_vertex_is_found() {
        let whole = r(&[(0., 5.), (10., 5.)]);
        let split = r(&[(0., 5.), (4., 5.), (10., 5.)]);
        let redundant = r(&[(0., 5.), (2., 5.), (4., 5.), (4., 5.), (7., 5.), (10., 5.)]);
        let through_vertex = r(&[(4., 0.), (4., 10.)]);
        assert!(crosses(&whole, &through_vertex));
        assert!(crosses(&split, &through_vertex));
        assert!(crosses(&redundant, &through_vertex));
        let ends_on_run = r(&[(10., 0.), (10., 5.)]);
        assert!(!crosses(&whole, &ends_on_run));
        assert!(!crosses(&split, &ends_on_run));
        let spike = r(&[(0., 5.), (4., 5.), (2., 5.), (10., 5.)]);
        assert!(crosses(&spike, &r(&[(3., 0.), (3., 10.)])));
        let spike_tip = r(&[(0., 5.), (4., 5.), (2., 5.)]);
        assert!(!crosses(&spike_tip, &through_vertex));
        // Known, deliberate difference: the routing decisions (`score`, `route`) still use the drawn points through
        // `crosses_probe`, which misses the crossing at a split vertex. Only the quality values use `crosses`.
        assert!(!crosses_probe(&probe(&split), &probe(&through_vertex)));
    }

    #[test]
    fn detects_interior_crossing_but_not_endpoint() {
        assert!(crosses(
            &r(&[(0., 5.), (10., 5.)]),
            &r(&[(5., 0.), (5., 10.)])
        ));
        assert!(!crosses(
            &r(&[(0., 5.), (5., 5.)]),
            &r(&[(5., 0.), (5., 10.)])
        ));
    }
    #[test]
    fn shared_stretches_are_separate_from_crossings() {
        let a = r(&[(0., 0.), (10., 0.)]);
        let b = r(&[(5., 0.), (15., 0.)]);
        assert!(shares_segment(&a, &b));
        assert!(!crosses(&a, &b));
    }
    #[test]
    fn separates_shared_tracks_on_both_axes() {
        for transpose in [false, true] {
            let mut routes = Vec::new();
            let mut edges = Vec::new();
            for i in 0..6 {
                let y = i as f64 * 10.;
                let mut route = r(&[
                    (0., y),
                    (12., y),
                    (50., y),
                    (50., 100. + y),
                    (88., 100. + y),
                    (100., 100. + y),
                ]);
                route.id = format!("e{i}");
                if transpose {
                    for p in &mut route.points {
                        std::mem::swap(&mut p.x, &mut p.y);
                    }
                }
                edges.push(Edge {
                    id: route.id.clone(),
                    source: format!("a{i}"),
                    target: Some(format!("b{i}")),
                    kind: "calls".into(),
                    weight: None,
                });
                routes.push(route);
            }
            let graph = Graph {
                default_direction: DirectionConstraint::Fixed(Orientation::Lr),
                container_directions: BTreeMap::new(),
                default_strategy: Default::default(),
                container_strategies: Default::default(),
                default_routing: Default::default(),
                container_routing: Default::default(),
                nodes: vec![].into(),
                edges: edges.into(),
                ports: vec![],
                edge_ports: vec![],
                buses: Vec::new(),
                memberships: Default::default(),
            };
            assert!(shares_segment(&routes[0], &routes[1]));
            let result = improve(&graph, &BTreeMap::new(), &routes);
            for (i, route) in result.iter().enumerate() {
                assert_eq!(route.points.first().unwrap().x, routes[i].points[0].x);
                assert_eq!(route.points.first().unwrap().y, routes[i].points[0].y);
                assert_eq!(
                    route.points.last().unwrap().x,
                    routes[i].points.last().unwrap().x
                );
                assert_eq!(
                    route.points.last().unwrap().y,
                    routes[i].points.last().unwrap().y
                );
                assert!(route
                    .points
                    .windows(2)
                    .all(|w| horizontal(&w[0], &w[1]) || vertical(&w[0], &w[1])));
                for other in &result[..i] {
                    assert!(!shares_segment(route, other));
                }
            }
        }
    }
    /// Own clearance (ADR 0005): beyond its stubs, a route keeps the clearance from its own nodes too. A loop under
    /// its node, whose cheapest track lies on the node's border because a foreign node sits just below, is moved away.
    #[test]
    fn a_loop_keeps_the_own_clearance_beyond_its_stubs() {
        let node = |id: &str| Node {
            apex: Default::default(),
            points: None,
            id: id.into(),
            label: id.into(),
            kind: "symbol".into(),
            parent_id: None,
            shape: Default::default(),
        };
        let graph = Graph {
            default_direction: DirectionConstraint::Fixed(Orientation::Lr),
            container_directions: BTreeMap::new(),
            default_strategy: Default::default(),
            container_strategies: Default::default(),
            default_routing: Default::default(),
            container_routing: Default::default(),
            ports: vec![],
            edge_ports: vec![],
            nodes: vec![node("a"), node("f")].into(),
            edges: vec![Edge {
                id: "e".into(),
                kind: "calls".into(),
                source: "a".into(),
                target: Some("a".into()),
                weight: None,
            }]
            .into(),
            buses: Vec::new(),
            memberships: Default::default(),
        };
        let rect = |y: f64| Rect {
            x: 0.,
            y,
            width: 40.,
            height: 40.,
        };
        // The track beyond the inflated foreign node (top 58, clearance 12, track 6) lies at y = 40: the border of `a`.
        let rects = BTreeMap::from([("a".into(), rect(0.)), ("f".into(), rect(58.))]);
        let along = r(&[
            (40., 20.),
            (58., 20.),
            (58., 40.),
            (-18., 40.),
            (-18., 20.),
            (0., 20.),
        ]);
        let params = Params {
            clearance: 12.,
            own_clearance: 12.,
            rail_offset: 6.,
            ..Params::default()
        };
        let improved = improve_with(&graph, &rects, &[along], params);
        let route = &improved[0];
        let n = route.points.len();
        let body = &rects["a"];
        for w in route.points[1..n - 1].windows(2) {
            for step in 0..=10 {
                let t = f64::from(step) / 10.;
                let p = Point {
                    x: w[0].x + (w[1].x - w[0].x) * t,
                    y: w[0].y + (w[1].y - w[0].y) * t,
                };
                let d = (body.x - p.x)
                    .max(0.)
                    .max(p.x - body.x - body.width)
                    .p_hypot((body.y - p.y).max(0.).max(p.y - body.y - body.height));
                assert!(
                    d >= 12. - 1e-6,
                    "{:?} comes within the own clearance of its node",
                    route.points
                );
            }
        }
    }
    /// #156: the segment index finds exactly the routes `shares_segment` finds, on random axis-parallel routes on a coarse
    /// grid (so that many segments are collinear, overlap, touch or are shorter than `EPS`).
    #[test]
    fn the_segment_index_agrees_with_shares_segment() {
        let mut seed: u64 = 12345;
        let mut next = |n: u64| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 33) % n
        };
        let mut routes = Vec::new();
        for i in 0..60 {
            let mut p = Point {
                x: next(12) as f64 * 10.,
                y: next(12) as f64 * 10.,
            };
            let mut points = vec![p.clone()];
            for k in 0..(2 + next(4)) {
                // Alternate the axis; now and then a step shorter than EPS.
                let step = if next(9) == 0 {
                    1e-7
                } else {
                    (next(7) as f64 - 3.) * 10.
                };
                if k % 2 == 0 {
                    p.x += step;
                } else {
                    p.y += step;
                }
                points.push(p.clone());
            }
            routes.push(Route {
                id: format!("r{i}"),
                points,
                weight: 1,
                bundle_of: None,
            });
        }
        let index = SegmentIndex::of(&routes);
        for (i, route) in routes.iter().enumerate() {
            let brute: Vec<usize> = (0..routes.len())
                .filter(|&j| j != i && shares_segment(route, &routes[j]))
                .collect();
            assert_eq!(index.sharing(route, |j| j == i), brute, "route {i}");
        }
    }

    /// #229: an edge's obstacles from the grid give the hit count of a scan over every node and, bit for bit, the corridor of
    /// `corridor_span`, on random nested boxes and discs (some with a negative extent or a NaN edge), routes with short,
    /// touching and oblique segments, and with and without clearances.
    #[test]
    fn the_obstacle_grid_agrees_with_a_scan_of_every_node() {
        let mut seed: u64 = 229;
        let mut next = |n: u64| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 33) % n
        };
        let ids: Vec<String> = (0..40).map(|i| format!("n{i}")).collect();
        let mut graph = two_edge_graph(&ids.iter().map(String::as_str).collect::<Vec<_>>(), &[]);
        let mut rects = BTreeMap::new();
        for (i, node) in graph.nodes.iter_mut().enumerate() {
            let (x, y) = (next(40) as f64 * 10., next(40) as f64 * 10.);
            let (mut x, mut y) = (x, y);
            let (mut w, mut h) = (10. + next(8) as f64 * 10., 10. + next(8) as f64 * 10.);
            // Boxes the runtime refuses but the public API takes: a negative extent (beyond twice any margin) or a NaN
            // edge. The scan still counts some of them, so the grid must find them too.
            match next(10) {
                0 => w = -w,
                1 => h = -h,
                2 => (w, h) = (-w, -h),
                3 => match next(4) {
                    0 => x = f64::NAN,
                    1 => y = f64::NAN,
                    2 => w = f64::NAN,
                    _ => h = f64::NAN,
                },
                _ => {}
            }
            if i >= 30 {
                // A child inside an earlier node.
                node.parent_id = Some(format!("n{}", next(30)));
            }
            if next(4) == 0 {
                node.shape = NodeShape::Circle;
            }
            rects.insert(
                node.id.clone(),
                Rect {
                    x,
                    y,
                    width: w,
                    height: h,
                },
            );
        }
        for e in 0..20 {
            graph.edges.push(Edge {
                id: format!("e{e}"),
                kind: "calls".into(),
                source: format!("n{}", next(40)),
                target: Some(format!("n{}", next(40))),
                weight: None,
            });
        }
        let info = parent_map(&graph);
        for params in [
            Params::default(),
            Params {
                clearance: 4.,
                own_clearance: 8.,
                ..Params::default()
            },
            Params {
                clearance: 6.,
                ..Params::default()
            },
        ] {
            let nodes = OverlapNodes::new(&rects, &info, params);
            let mut scratch = Stamps::new(nodes.ids.len());
            let obstacles: Vec<(String, Rect)> = rects
                .iter()
                .map(|(id, r)| (id.clone(), r.clone()))
                .collect();
            for edge in &graph.edges {
                let own = EdgeObstacles::new(edge, &info, &nodes, params);
                let skip = excluded_with(&info, edge);
                for _ in 0..30 {
                    let mut p = Point {
                        x: next(500) as f64 - 20.,
                        y: next(500) as f64 - 20.,
                    };
                    let mut points = vec![p.clone()];
                    for k in 0..(1 + next(5)) {
                        let step = match next(10) {
                            0 => 1e-7,
                            1 => 0.,
                            _ => (next(41) as f64 - 20.) * 10.,
                        };
                        if next(12) == 0 {
                            // An oblique segment, as a straight edge has.
                            p.x += step;
                            p.y += 7.;
                        } else if k % 2 == 0 {
                            p.x += step;
                        } else {
                            p.y += step;
                        }
                        points.push(p.clone());
                    }
                    let route = Route {
                        id: edge.id.clone(),
                        points,
                        weight: 1,
                        bundle_of: None,
                    };
                    let scan = obstacles
                        .iter()
                        .filter(|(id, rect)| {
                            let endpoint =
                                id == &edge.source || edge.target.as_deref() == Some(id.as_str());
                            (endpoint || !skip.contains(id.as_str()))
                                && hits_outline(
                                    &route,
                                    &obstacle(id, rect, shape_in(&info, id), edge, params),
                                )
                        })
                        .count();
                    assert_eq!(own.hits(&route, &nodes, &mut scratch), scan, "{route:?}");
                    for w in route.points.windows(2) {
                        let horizontal_segment = horizontal(&w[0], &w[1]);
                        let (line, range) = if horizontal_segment {
                            (w[0].y, (w[0].x.min(w[1].x), w[0].x.max(w[1].x)))
                        } else {
                            (w[0].x, (w[0].y.min(w[1].y), w[0].y.max(w[1].y)))
                        };
                        let expected = corridor_span(
                            edge,
                            &skip,
                            &obstacles,
                            &info,
                            params,
                            horizontal_segment,
                            line,
                            range,
                        );
                        let found =
                            own.corridor(&nodes, &mut scratch, horizontal_segment, line, range);
                        assert_eq!(
                            (found.0.to_bits(), found.1.to_bits()),
                            (expected.0.to_bits(), expected.1.to_bits()),
                            "{route:?}"
                        );
                    }
                }
            }
        }
    }

    /// #156: the end of a route lies on the side of its node that faces a neighbour closer than the stub is long. The repair
    /// still finds a way (a shorter stub into the gap) instead of keeping the route through the neighbour.
    #[test]
    fn the_repair_leaves_through_a_gap_narrower_than_the_stub() {
        let graph = two_edge_graph(&["s", "t", "n"], &[("e", "s", "t")]);
        let rect = |x: f64, y: f64, width: f64, height: f64| Rect {
            x,
            y,
            width,
            height,
        };
        // `t` above, `n` 20 below it: grown by the clearance of 12, it leaves a gap of 8, less than the stub of 12. `s` below
        // `n`; the route runs straight up through `n`.
        let rects = BTreeMap::from([
            ("t".into(), rect(0., 0., 200., 50.)),
            ("n".into(), rect(-40., 70., 280., 100.)),
            ("s".into(), rect(60., 300., 80., 40.)),
        ]);
        let through = Route {
            id: "e".into(),
            points: vec![Point { x: 100., y: 300. }, Point { x: 100., y: 50. }],
            weight: 1,
            bundle_of: None,
        };
        assert!(
            hits(&through, &rects["n"]),
            "the start: through the neighbour"
        );
        let params = Params {
            clearance: 12.,
            own_clearance: 12.,
            rail_offset: 6.,
            ..Params::default()
        };
        let repaired = repair_with(&graph, &rects, &[through], params);
        let route = &repaired[0];
        assert!(
            !hits(route, &rects["n"]),
            "around the neighbour: {:?}",
            route.points
        );
        assert_eq!(route.points.first(), Some(&Point { x: 100., y: 300. }));
        assert_eq!(
            route.points.last(),
            Some(&Point { x: 100., y: 50. }),
            "it still ends at its port"
        );
    }

    fn two_edge_graph(nodes: &[&str], edges: &[(&str, &str, &str)]) -> Graph {
        let node = |id: &str| Node {
            apex: Default::default(),
            points: None,
            id: id.into(),
            label: id.into(),
            kind: "symbol".into(),
            parent_id: None,
            shape: Default::default(),
        };
        Graph {
            default_direction: DirectionConstraint::Fixed(Orientation::Lr),
            container_directions: BTreeMap::new(),
            default_strategy: Default::default(),
            container_strategies: Default::default(),
            default_routing: Default::default(),
            container_routing: Default::default(),
            ports: vec![],
            edge_ports: vec![],
            nodes: nodes.iter().map(|id| node(id)).collect(),
            edges: edges
                .iter()
                .map(|(id, source, target)| Edge {
                    id: (*id).into(),
                    kind: "calls".into(),
                    source: (*source).into(),
                    target: Some((*target).into()),
                    weight: None,
                })
                .collect(),
            buses: Vec::new(),
            memberships: Default::default(),
        }
    }

    fn named(id: &str, points: &[(f64, f64)]) -> Route {
        let mut route = r(points);
        route.id = id.into();
        route
    }

    /// Track order avoids crossings: two parallel verticals in one corridor, the second nested inside the first, both
    /// turning to the left at their ends. The nested one goes on the lower side; in route order it would put the outer
    /// one there, and the nested one's two turns would cross it.
    #[test]
    fn nested_tracks_are_ordered_so_that_their_turns_do_not_cross() {
        let graph = two_edge_graph(&["a", "b"], &[("outer", "a", "b"), ("inner", "a", "b")]);
        let routes = [
            named("outer", &[(0., 10.), (100., 10.), (100., 90.), (0., 90.)]),
            named("inner", &[(0., 30.), (100., 30.), (100., 70.), (0., 70.)]),
        ];
        let params = Params {
            spread: true,
            ..Params::default()
        };
        let spread = spread_tracks(&graph, &BTreeMap::new(), &routes, params);
        let x = |id: &str| spread.iter().find(|r| r.id == id).unwrap().points[1].x;
        assert!(
            x("inner") < x("outer"),
            "{} against {}",
            x("inner"),
            x("outer")
        );
        assert!(!crosses(&spread[0], &spread[1]), "{spread:?}");
    }

    /// Two facing stubs on one line: the gap between the nodes holds both only when each is short. No move of one route
    /// alone helps, so the pair moves together.
    #[test]
    fn facing_stubs_on_one_line_are_moved_apart_together() {
        let graph = two_edge_graph(&["a", "b", "c", "d"], &[("e1", "a", "c"), ("e2", "b", "d")]);
        let rect = |x: f64, y: f64| Rect {
            x,
            y,
            width: 40.,
            height: 40.,
        };
        let rects = BTreeMap::from([
            ("a".into(), rect(0., 0.)),
            ("b".into(), rect(0., 70.)),
            ("c".into(), rect(300., 0.)),
            ("d".into(), rect(300., 70.)),
        ]);
        let routes = [
            named(
                "e1",
                &[
                    (20., 40.),
                    (20., 58.),
                    (100., 58.),
                    (100., 20.),
                    (300., 20.),
                ],
            ),
            named(
                "e2",
                &[
                    (20., 70.),
                    (20., 52.),
                    (120., 52.),
                    (120., 90.),
                    (300., 90.),
                ],
            ),
        ];
        assert!(shares_segment(&routes[0], &routes[1]), "the stubs overlap");
        let params = Params {
            clearance: 12.,
            own_clearance: 12.,
            rail_offset: 6.,
            ..Params::default()
        };
        let resolved = resolve_overlaps(&graph, &rects, &routes, params);
        assert!(!shares_segment(&resolved[0], &resolved[1]), "{resolved:?}");
        for route in &resolved {
            let stub = (route.points[1].y - route.points[0].y).abs();
            assert!(stub >= 12. - 1e-6, "{route:?} has a stub of {stub}");
        }
    }

    /// Clearance: a route that grazes a foreign node must leave the margin around it.
    #[test]
    fn clearance_keeps_routes_away_from_foreign_nodes() {
        let graph = Graph {
            default_direction: DirectionConstraint::Fixed(Orientation::Lr),
            container_directions: BTreeMap::new(),
            default_strategy: Default::default(),
            container_strategies: Default::default(),
            default_routing: Default::default(),
            container_routing: Default::default(),
            ports: vec![],
            edge_ports: vec![],
            nodes: ["a", "b", "block"]
                .iter()
                .map(|id| Node {
                    apex: Default::default(),
                    points: None,
                    id: (*id).into(),
                    label: (*id).into(),
                    kind: "symbol".into(),
                    parent_id: None,
                    shape: Default::default(),
                })
                .collect(),
            edges: vec![Edge {
                id: "e".into(),
                kind: "calls".into(),
                source: "a".into(),
                target: Some("b".into()),
                weight: None,
            }]
            .into(),
            buses: Vec::new(),
            memberships: Default::default(),
        };
        let rect = |x: f64, y: f64, width: f64, height: f64| Rect {
            x,
            y,
            width,
            height,
        };
        let rects = BTreeMap::from([
            ("a".into(), rect(0., 0., 10., 10.)),
            ("b".into(), rect(90., 0., 10., 10.)),
            // Block leaves a 2-unit gap above the straight route at y = 5.
            ("block".into(), rect(40., -3., 20., 10.)),
        ]);
        let straight = r(&[(10., 5.), (90., 5.)]);
        let params = Params {
            clearance: 5.,
            ..Params::default()
        };
        let improved = improve_with(&graph, &rects, &[straight], params);
        let margin = rect(40. - 5., -3. - 5., 20. + 10., 10. + 10.);
        assert!(
            !hits(&improved[0], &margin),
            "route still within the clearance of the block"
        );
        assert_eq!(improved[0].points.first().unwrap().x, 10.);
        assert_eq!(improved[0].points.last().unwrap().x, 90.);
    }
    /// Track separation never increases the number of close parallel segments of different routes.
    #[test]
    fn track_separation_does_not_increase_close_parallel_segments() {
        let mut routes = Vec::new();
        let mut edges = Vec::new();
        let mut rects = BTreeMap::new();
        for i in 0..4 {
            let y = 40. + i as f64 * 2.;
            let mut route = r(&[
                (0., y),
                (20., y),
                (20., y + 60.),
                (80., y + 60.),
                (100., y + 60.),
                (120., y + 60.),
            ]);
            route.id = format!("e{i}");
            routes.push(route);
            edges.push(Edge {
                id: format!("e{i}"),
                kind: "calls".into(),
                source: format!("a{i}"),
                target: Some(format!("b{i}")),
                weight: None,
            });
            rects.insert(
                format!("a{i}"),
                Rect {
                    x: -20.,
                    y: y - 5.,
                    width: 20.,
                    height: 10.,
                },
            );
            rects.insert(
                format!("b{i}"),
                Rect {
                    x: 120.,
                    y: y + 55.,
                    width: 20.,
                    height: 10.,
                },
            );
        }
        let graph = Graph {
            default_direction: DirectionConstraint::Fixed(Orientation::Lr),
            container_directions: BTreeMap::new(),
            default_strategy: Default::default(),
            container_strategies: Default::default(),
            default_routing: Default::default(),
            container_routing: Default::default(),
            nodes: vec![].into(),
            edges: edges.into(),
            ports: vec![],
            edge_ports: vec![],
            buses: Vec::new(),
            memberships: Default::default(),
        };
        let close = |list: &[Route]| {
            let mut n = 0;
            for (i, a) in list.iter().enumerate() {
                for b in &list[i + 1..] {
                    for x in a.points.windows(2).filter(|w| horizontal(&w[0], &w[1])) {
                        for y in b.points.windows(2).filter(|w| horizontal(&w[0], &w[1])) {
                            let d = (x[0].y - y[0].y).abs();
                            if d > EPS && d < 8. && x[0].x.max(x[1].x) > y[0].x.min(y[1].x) {
                                n += 1;
                            }
                        }
                    }
                }
            }
            n
        };
        let base = improve_with(
            &graph,
            &rects,
            &routes,
            Params {
                track: 10.,
                ..Params::default()
            },
        );
        let spread = improve_with(
            &graph,
            &rects,
            &routes,
            Params {
                track: 10.,
                spread: true,
                ..Params::default()
            },
        );
        assert!(close(&spread) <= close(&base));
        for (route, before) in spread.iter().zip(&routes) {
            assert_eq!(
                route.points.first().unwrap().y,
                before.points.first().unwrap().y
            );
        }
    }
    #[test]
    fn detours_around_middle_obstacle() {
        let graph = Graph {
            default_direction: DirectionConstraint::Fixed(Orientation::Lr),
            container_directions: BTreeMap::new(),
            default_strategy: Default::default(),
            container_strategies: Default::default(),
            default_routing: Default::default(),
            container_routing: Default::default(),
            ports: vec![],
            edge_ports: vec![],
            nodes: ["a", "b", "block"]
                .iter()
                .map(|id| Node {
                    apex: Default::default(),
                    points: None,
                    id: (*id).into(),
                    label: (*id).into(),
                    kind: "symbol".into(),
                    parent_id: None,
                    shape: Default::default(),
                })
                .collect(),
            edges: vec![Edge {
                id: "e".into(),
                kind: "calls".into(),
                source: "a".into(),
                target: Some("b".into()),
                weight: None,
            }]
            .into(),
            buses: Vec::new(),
            memberships: Default::default(),
        };
        let rects = BTreeMap::from([
            (
                "a".into(),
                Rect {
                    x: 0.,
                    y: 0.,
                    width: 10.,
                    height: 10.,
                },
            ),
            (
                "b".into(),
                Rect {
                    x: 90.,
                    y: 0.,
                    width: 10.,
                    height: 10.,
                },
            ),
            (
                "block".into(),
                Rect {
                    x: 40.,
                    y: 0.,
                    width: 20.,
                    height: 10.,
                },
            ),
        ]);
        let original = r(&[(10., 5.), (20., 5.), (80., 5.), (90., 5.)]);
        assert!(hits(&original, &rects["block"]));
        let improved = improve(&graph, &rects, &[original.clone()]);
        assert!(!hits(&improved[0], &rects["block"]));
        assert_eq!(improved[0].points.first().unwrap().x, 10.);
        assert_eq!(improved[0].points.last().unwrap().x, 90.);
    }
}

/// Re-searches only the routes named in `changed`. Each is scored against the obstacles and against all
/// other current routes, which stay fixed. Used by the placement search for local moves.
pub fn improve_subset(
    graph: &Graph,
    rects: &BTreeMap<String, Rect>,
    routes: &[Route],
    changed: &BTreeSet<String>,
    params: Params,
) -> Vec<Route> {
    improve_subset_counted(
        graph,
        rects,
        routes,
        changed,
        params,
        &mut channel::SearchCounters::default(),
    )
}

/// `improve_subset` that also adds the candidate evaluations it performs to `counters`.
pub fn improve_subset_counted(
    graph: &Graph,
    rects: &BTreeMap<String, Rect>,
    routes: &[Route],
    changed: &BTreeSet<String>,
    params: Params,
    counters: &mut channel::SearchCounters,
) -> Vec<Route> {
    let edges: BTreeMap<_, _> = graph.edges.iter().map(|e| (e.id.as_str(), e)).collect();
    let parents = parent_map(graph);
    let cache = PassObstacles::new(rects, &parents, params);
    let mut result = routes.to_vec();
    let mut grid = RouteGrid::new(routes.iter(), routes.len());
    let mut slots: Vec<usize> = routes.iter().map(|r| grid.insert(r.clone())).collect();
    for index in 0..result.len() {
        let original = result[index].clone();
        let Some(edge) = edges.get(original.id.as_str()) else {
            continue;
        };
        if !changed.contains(&original.id) || original.points.len() < 2 {
            continue;
        }
        grid.deactivate(slots[index]);
        let best = best_route(
            &original, edge, rects, &parents, &cache, &grid, params, counters,
        );
        slots[index] = grid.insert(best.clone());
        result[index] = best;
    }
    result
}

#[cfg(test)]
mod channel_tests {
    use super::channel::{route_channels, ChannelEnd};
    use super::*;
    #[test]
    fn channel_route_avoids_the_margin_and_parallel_routes_take_distinct_tracks() {
        let rect = |x: f64, y: f64, w: f64, h: f64| Rect {
            x,
            y,
            width: w,
            height: h,
        };
        let rects = BTreeMap::from([
            ("a".to_string(), rect(0., 0., 20., 20.)),
            ("b".to_string(), rect(200., 0., 20., 20.)),
            // Block sits on the straight line between a and b.
            ("block".to_string(), rect(90., -10., 40., 30.)),
        ]);
        let nodes = ["a", "b", "block"]
            .iter()
            .map(|id| Node {
                apex: Default::default(),
                points: None,
                id: (*id).into(),
                kind: "symbol".into(),
                label: (*id).into(),
                parent_id: None,
                shape: Default::default(),
            })
            .collect();
        let edges: Vec<Edge> = (0..2)
            .map(|i| Edge {
                id: format!("e{i}"),
                kind: "calls".into(),
                source: "a".into(),
                target: Some("b".into()),
                weight: None,
            })
            .collect();
        let graph = Graph {
            default_direction: DirectionConstraint::Fixed(Orientation::Lr),
            container_directions: BTreeMap::new(),
            default_strategy: Default::default(),
            container_strategies: Default::default(),
            default_routing: Default::default(),
            container_routing: Default::default(),
            ports: vec![],
            edge_ports: vec![],
            nodes,
            edges: edges.into(),
            buses: Vec::new(),
            memberships: Default::default(),
        };
        let ends: Vec<ChannelEnd> = (0..2)
            .map(|i| ChannelEnd {
                edge_id: format!("e{i}"),
                source: "a".into(),
                target: "b".into(),
                start: Point { x: 20., y: 10. },
                depart: Point { x: 34., y: 10. },
                arrive: Point { x: 186., y: 10. },
                end: Point { x: 200., y: 10. },
            })
            .collect();
        let routes = route_channels(&graph, &rects, &ends, 10., 8.);
        for route in &routes {
            assert!(
                !hits(
                    route,
                    &Rect {
                        x: 80.,
                        y: -20.,
                        width: 60.,
                        height: 50.
                    }
                ),
                "route enters the margin of the block"
            );
        }
        // Routes between the same ports must not share a segment: the congestion penalty separates them.
        // The stubs are identical by construction; compare only the routed middle of each path.
        let middle = |r: &Route| Route::new(r.id.clone(), r.points[2..r.points.len() - 2].to_vec());
        assert!(!shares_segment(&middle(&routes[0]), &middle(&routes[1])));
    }
}

#[cfg(test)]
mod simplify_tests {
    use super::*;
    #[test]
    fn spike_onto_the_previous_segment_is_removed() {
        let point = |x: f64, y: f64| Point { x, y };
        // The route leaves its port, doubles back for a stub, then continues.
        let spiked = Route::new(
            "e".to_string(),
            vec![
                point(0., 0.),
                point(6., 0.),
                point(0., 0.),
                point(0., 10.),
                point(20., 10.),
            ],
        );
        let cleaned = simplify(vec![spiked]);
        let coords: Vec<(f64, f64)> = cleaned[0].points.iter().map(|p| (p.x, p.y)).collect();
        assert_eq!(coords, vec![(0., 0.), (0., 10.), (20., 10.)]);
    }
    #[test]
    fn a_real_turn_is_kept() {
        let point = |x: f64, y: f64| Point { x, y };
        let turn = Route::new(
            "e".to_string(),
            vec![point(0., 0.), point(10., 0.), point(10., 10.)],
        );
        assert_eq!(simplify(vec![turn])[0].points.len(), 3);
    }
}

#[cfg(test)]
mod diagonal_crossing_tests {
    use super::*;

    fn route(points: &[(f64, f64)]) -> Route {
        Route {
            id: "r".into(),
            points: points.iter().map(|&(x, y)| Point { x, y }).collect(),
            weight: 1,
            bundle_of: None,
        }
    }

    /// A diagonal straight segment crosses an orthogonal route in their interiors; touching at an endpoint does not count.
    #[test]
    fn a_diagonal_segment_crosses_an_orthogonal_route() {
        let across = route(&[(0., 50.), (100., 50.)]);
        let diagonal = route(&[(20., 0.), (80., 100.)]);
        assert!(crosses(&across, &diagonal));
        let touching = route(&[(0., 50.), (50., 50.)]);
        assert!(!crosses(&touching, &diagonal));
    }
}

#[cfg(test)]
mod contour_acceptance {
    use super::*;

    fn node(id: &str, shape: NodeShape) -> Node {
        Node {
            apex: Default::default(),
            points: None,
            id: id.into(),
            label: id.into(),
            kind: "node".into(),
            parent_id: None,
            shape,
        }
    }

    /// Edge a→b across the box of x. The circle variant is a disc inscribed in that box.
    fn scene(shape: NodeShape) -> (Graph, BTreeMap<String, Rect>) {
        let graph = Graph {
            default_direction: DirectionConstraint::Fixed(Orientation::Lr),
            container_directions: BTreeMap::new(),
            default_strategy: Default::default(),
            container_strategies: BTreeMap::new(),
            default_routing: None,
            container_routing: BTreeMap::new(),
            ports: vec![],
            edge_ports: vec![],
            nodes: vec![
                node("a", NodeShape::Rect),
                node("b", NodeShape::Rect),
                node("x", shape),
            ]
            .into(),
            edges: vec![Edge {
                id: "ab".into(),
                kind: "flow".into(),
                source: "a".into(),
                target: Some("b".into()),
                weight: None,
            }]
            .into(),
            buses: Vec::new(),
            memberships: Default::default(),
        };
        let rects = BTreeMap::from([
            (
                "a".to_string(),
                Rect {
                    x: 0.,
                    y: -5.,
                    width: 20.,
                    height: 20.,
                },
            ),
            (
                "b".to_string(),
                Rect {
                    x: 300.,
                    y: -5.,
                    width: 20.,
                    height: 20.,
                },
            ),
            (
                "x".to_string(),
                Rect {
                    x: 100.,
                    y: 0.,
                    width: 100.,
                    height: 100.,
                },
            ),
        ]);
        (graph, rects)
    }

    /// The route from a's side, into the free top-left corner of x's box, round the top of the box and into b.
    fn corner_route() -> Route {
        Route::new(
            "ab",
            [
                (20., 5.),
                (108., 5.),
                (108., -12.),
                (294., -12.),
                (294., 5.),
                (300., 5.),
            ]
            .iter()
            .map(|&(x, y)| Point { x, y })
            .collect(),
        )
    }

    fn improve(shape: NodeShape, initial: &Route, clearance: f64) -> (Route, Outline) {
        let (graph, rects) = scene(shape);
        let params = Params {
            clearance,
            ..Params::default()
        };
        let out = improve_until_counted_with_fixed(
            &graph,
            &rects,
            std::slice::from_ref(initial),
            &[],
            params,
            &|| false,
            &mut channel::SearchCounters::default(),
        )
        .unwrap();
        let info = parent_map(&graph);
        let outline = obstacle(
            "x",
            &rects["x"],
            shape_in(&info, "x"),
            &graph.edges[0],
            Params::default(),
        );
        (out.into_iter().next().unwrap(), outline)
    }

    /// Free corner: a route through the empty corner of a circle's box is valid for the circle; the same route is not valid
    /// for a rectangle, which blocks it, and the search returns a route that does not enter the rectangle.
    #[test]
    fn a_free_corner_of_a_circle_box_is_passable_and_a_rectangle_blocks_it() {
        let (circle_route, circle) = improve(NodeShape::Circle, &corner_route(), 0.);
        assert!(
            !hits_outline(&circle_route, &circle),
            "circle: {:?}",
            circle_route.points
        );
        let (rect_route, rect) = improve(NodeShape::Rect, &corner_route(), 0.);
        assert!(
            !hits_outline(&rect_route, &rect),
            "rectangle: {:?}",
            rect_route.points
        );
        assert!(hits_outline(
            &corner_route(),
            &Outline::Rect(Rect {
                x: 100.,
                y: 0.,
                width: 100.,
                height: 100.
            })
        ));
    }

    /// Required clearance: a route round a circle keeps the clearance along its whole length.
    #[test]
    fn a_route_round_a_circle_keeps_the_required_clearance() {
        let (route, outline) = improve(NodeShape::Circle, &corner_route(), 9.);
        let inflated = match outline {
            Outline::Disc { x, y, radius } => Outline::Disc {
                x,
                y,
                radius: radius + 9.,
            },
            other => other,
        };
        assert!(!hits_outline(&route, &inflated), "{:?}", route.points);
    }

    fn boxed(id: &str, parent: Option<&str>) -> Node {
        Node {
            apex: Default::default(),
            points: None,
            id: id.into(),
            label: id.into(),
            kind: "node".into(),
            parent_id: parent.map(str::to_string),
            shape: NodeShape::Rect,
        }
    }

    /// Nested containers, absolute boxes: `g` holds `c` (the source); `h` is a sibling of `g` below the route to `d`, which is at the root.
    fn nested() -> (Graph, BTreeMap<String, Rect>) {
        let graph = Graph {
            default_direction: DirectionConstraint::Fixed(Orientation::Lr),
            container_directions: BTreeMap::new(),
            default_strategy: Default::default(),
            container_strategies: BTreeMap::new(),
            default_routing: None,
            container_routing: BTreeMap::new(),
            ports: vec![],
            edge_ports: vec![],
            nodes: vec![
                boxed("g", None),
                boxed("c", Some("g")),
                boxed("h", None),
                boxed("d", None),
            ]
            .into(),
            edges: vec![Edge {
                id: "cd".into(),
                kind: "flow".into(),
                source: "c".into(),
                target: Some("d".into()),
                weight: None,
            }]
            .into(),
            buses: Vec::new(),
            memberships: Default::default(),
        };
        let rects = BTreeMap::from([
            (
                "g".to_string(),
                Rect {
                    x: 0.,
                    y: 0.,
                    width: 200.,
                    height: 300.,
                },
            ),
            (
                "c".to_string(),
                Rect {
                    x: 40.,
                    y: 60.,
                    width: 50.,
                    height: 50.,
                },
            ),
            (
                "h".to_string(),
                Rect {
                    x: 250.,
                    y: 200.,
                    width: 100.,
                    height: 100.,
                },
            ),
            (
                "d".to_string(),
                Rect {
                    x: 420.,
                    y: 100.,
                    width: 50.,
                    height: 50.,
                },
            ),
        ]);
        (graph, rects)
    }

    fn route_points(id: &str, points: &[(f64, f64)]) -> Route {
        Route::new(id, points.iter().map(|&(x, y)| Point { x, y }).collect())
    }

    /// The own container of an edge's endpoint is crossed: a route that leaves `g` through its border, and nothing else, is
    /// not repaired.
    #[test]
    fn a_route_may_leave_its_own_container() {
        let (graph, rects) = nested();
        let leaving = route_points("cd", &[(90., 85.), (230., 85.), (230., 125.), (420., 125.)]);
        let repaired = repair_with_counted(
            &graph,
            &rects,
            std::slice::from_ref(&leaving),
            Params::default(),
            &mut channel::SearchCounters::default(),
        );
        assert_eq!(repaired[0].points, leaving.points);
    }

    /// A sibling container of an endpoint's ancestor is protected: a route through `h` is repaired around it.
    #[test]
    fn a_route_may_not_cross_a_sibling_container() {
        let (graph, rects) = nested();
        let through = route_points(
            "cd",
            &[
                (90., 85.),
                (230., 85.),
                (230., 250.),
                (330., 250.),
                (330., 125.),
                (420., 125.),
            ],
        );
        let repaired = repair_with_counted(
            &graph,
            &rects,
            std::slice::from_ref(&through),
            Params::default(),
            &mut channel::SearchCounters::default(),
        );
        let h = Outline::Rect(rects["h"].clone());
        assert!(!hits_outline(&repaired[0], &h), "{:?}", repaired[0].points);
    }

    /// A circle that grows over a route invalidates it; the search after the change routes around the larger disc.
    #[test]
    fn a_grown_circle_is_routed_around_after_the_change() {
        let graph = Graph {
            default_direction: DirectionConstraint::Fixed(Orientation::Lr),
            container_directions: BTreeMap::new(),
            default_strategy: Default::default(),
            container_strategies: BTreeMap::new(),
            default_routing: None,
            container_routing: BTreeMap::new(),
            ports: vec![],
            edge_ports: vec![],
            nodes: vec![
                Node {
                    apex: Default::default(),
                    points: None,
                    id: "a".into(),
                    label: "a".into(),
                    kind: "node".into(),
                    parent_id: None,
                    shape: NodeShape::Rect,
                },
                Node {
                    apex: Default::default(),
                    points: None,
                    id: "b".into(),
                    label: "b".into(),
                    kind: "node".into(),
                    parent_id: None,
                    shape: NodeShape::Rect,
                },
                Node {
                    apex: Default::default(),
                    points: None,
                    id: "x".into(),
                    label: "x".into(),
                    kind: "node".into(),
                    parent_id: None,
                    shape: NodeShape::Circle,
                },
            ]
            .into(),
            edges: vec![Edge {
                id: "ab".into(),
                kind: "flow".into(),
                source: "a".into(),
                target: Some("b".into()),
                weight: None,
            }]
            .into(),
            buses: Vec::new(),
            memberships: Default::default(),
        };
        let mut rects = BTreeMap::from([
            (
                "a".to_string(),
                Rect {
                    x: 0.,
                    y: -5.,
                    width: 20.,
                    height: 20.,
                },
            ),
            (
                "b".to_string(),
                Rect {
                    x: 300.,
                    y: -5.,
                    width: 20.,
                    height: 20.,
                },
            ),
            (
                "x".to_string(),
                Rect {
                    x: 100.,
                    y: 0.,
                    width: 100.,
                    height: 100.,
                },
            ),
        ]);
        let before = improve_until_counted(
            &graph,
            &rects,
            &[corner_route()],
            Params::default(),
            &|| false,
            &mut channel::SearchCounters::default(),
        )
        .unwrap();
        // The circle grows by 30 on every side: the old route now runs through its new disc.
        rects.insert(
            "x".into(),
            Rect {
                x: 70.,
                y: -30.,
                width: 160.,
                height: 160.,
            },
        );
        let grown = Outline::of(NodeShape::Circle, &rects["x"]);
        assert!(
            hits_outline(&before[0], &grown),
            "the change must matter for this test"
        );
        let after = improve_until_counted(
            &graph,
            &rects,
            &before,
            Params::default(),
            &|| false,
            &mut channel::SearchCounters::default(),
        )
        .unwrap();
        assert!(!hits_outline(&after[0], &grown), "{:?}", after[0].points);
    }
}

#[cfg(test)]
mod search_corner_tests {
    use super::*;

    fn scene(shape: NodeShape) -> (Graph, BTreeMap<String, Rect>) {
        let node = |id: &str, shape: NodeShape| Node {
            apex: Default::default(),
            points: None,
            id: id.into(),
            label: id.into(),
            kind: "node".into(),
            parent_id: None,
            shape,
        };
        let graph = Graph {
            default_direction: DirectionConstraint::Fixed(Orientation::Lr),
            container_directions: BTreeMap::new(),
            default_strategy: Default::default(),
            container_strategies: BTreeMap::new(),
            default_routing: None,
            container_routing: BTreeMap::new(),
            ports: vec![],
            edge_ports: vec![],
            nodes: vec![
                node("a", NodeShape::Rect),
                node("b", NodeShape::Rect),
                node("x", shape),
            ]
            .into(),
            edges: vec![Edge {
                id: "ab".into(),
                kind: "flow".into(),
                source: "a".into(),
                target: Some("b".into()),
                weight: None,
            }]
            .into(),
            buses: Vec::new(),
            memberships: Default::default(),
        };
        let rects = BTreeMap::from([
            (
                "a".to_string(),
                Rect {
                    x: 0.,
                    y: -5.,
                    width: 20.,
                    height: 20.,
                },
            ),
            (
                "b".to_string(),
                Rect {
                    x: 300.,
                    y: -5.,
                    width: 20.,
                    height: 20.,
                },
            ),
            (
                "x".to_string(),
                Rect {
                    x: 100.,
                    y: 0.,
                    width: 100.,
                    height: 100.,
                },
            ),
        ]);
        (graph, rects)
    }

    /// From a naive start straight through the middle of the box, the search finds a route along the top of the box, where
    /// the disc only touches: it does not enter the disc, and it is shorter than the route round the box that a rectangle
    /// gets in the same scene. The search proposes the box edge as a track for discs only, so the comparison is between the
    /// candidate sets the shapes get, not only between the shapes themselves.
    #[test]
    fn the_search_finds_the_free_top_of_a_circle_box_by_itself() {
        let naive = Route::new(
            "ab",
            vec![Point { x: 20., y: 5. }, Point { x: 300., y: 5. }],
        );
        let run = |shape: NodeShape| {
            let (graph, rects) = scene(shape);
            let out = improve_until_counted(
                &graph,
                &rects,
                std::slice::from_ref(&naive),
                Params::default(),
                &|| false,
                &mut channel::SearchCounters::default(),
            )
            .unwrap();
            let disc = Outline::of(NodeShape::Circle, &rects["x"]);
            (out.into_iter().next().unwrap(), disc)
        };
        let (circle, disc) = run(NodeShape::Circle);
        assert!(!hits_outline(&circle, &disc), "{:?}", circle.points);
        assert!(
            circle.points.iter().any(|p| p.y == 0.),
            "the route uses the box top: {:?}",
            circle.points
        );
        let (rectangle, _) = run(NodeShape::Rect);
        assert!(
            length(&circle) < length(&rectangle),
            "circle {} rectangle {}",
            length(&circle),
            length(&rectangle)
        );
    }

    /// Work budget (`localToggle`): with the router's limit passed, `repair_raw` draws nothing more (no obstacles, no grid) and
    /// returns the routes as they are; without a limit the same route is repaired round the box.
    #[test]
    fn repair_stops_when_the_step_limit_is_passed() {
        let (graph, rects) = scene(NodeShape::Rect);
        let through = Route::new(
            "ab",
            [(20., 5.), (300., 5.)]
                .iter()
                .map(|&(x, y)| Point { x, y })
                .collect(),
        );
        let params = Params::default();
        let mut free = channel::SearchCounters::default();
        let drawn = repair_raw(&graph, &rects, &[through.clone()], params, &mut free);
        assert_ne!(drawn[0].points, through.points);
        assert!(free.legacy_grid_pops > 0);
        // A limit of zero with a step already taken: the route is left alone and no grid is searched.
        let mut limited = channel::SearchCounters::default();
        limited.expansions = 1;
        limited.step_limit = Some(0);
        assert!(limited.over_limit());
        let kept = repair_raw(&graph, &rects, &[through.clone()], params, &mut limited);
        assert_eq!(kept[0].points, through.points);
        assert_eq!(limited.legacy_grid_pops, 0);
        // A grid search started over the limit stops at its first pop.
        let outline = obstacle_with(false, &rects["x"], NodeShape::Rect, params);
        let mut at_limit = channel::SearchCounters::default();
        at_limit.step_limit = Some(0);
        let found = grid_route(&through, &[&outline], &[false], params, &mut at_limit);
        assert!(found.is_none());
        assert!(at_limit.legacy_grid_pops <= 1);
    }
}

#[cfg(test)]
mod route_grid_tests {
    use super::*;

    /// A seeded sequence (no dependency): the same routes on every platform.
    fn next(state: &mut u64) -> u64 {
        *state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        *state >> 33
    }

    /// `BoxIndex::any_near` lists every box that meets the query, whatever the cell size (it follows the number of boxes).
    #[test]
    fn the_box_index_finds_every_box_that_meets_a_query_for_any_count() {
        let mut state = 7u64;
        for count in [1usize, 40, 300, 700, 5000] {
            let boxes: Vec<Bounds> = (0..count)
                .map(|_| {
                    // Mostly small boxes in a cluster, some large ones and a far outlier.
                    let (x, y) = (
                        (next(&mut state) % 400) as f64,
                        (next(&mut state) % 400) as f64,
                    );
                    let size = if next(&mut state) % 10 == 0 { 150. } else { 6. };
                    [x, y, x + size, y + size]
                })
                .chain([[5000., 5000., 5010., 5010.]])
                .collect();
            let index = BoxIndex::new(&boxes);
            for _ in 0..200 {
                let (x, y) = (
                    (next(&mut state) % 600) as f64 - 50.,
                    (next(&mut state) % 600) as f64 - 50.,
                );
                let query = [
                    x,
                    y,
                    x + (next(&mut state) % 60) as f64,
                    y + (next(&mut state) % 60) as f64,
                ];
                let expect: Vec<usize> = (0..boxes.len())
                    .filter(|&i| !apart(&query, &boxes[i]))
                    .collect();
                let mut seen = Vec::new();
                index.any_near(&boxes, &query, |i| {
                    seen.push(i);
                    false
                });
                seen.sort_unstable();
                seen.dedup();
                assert_eq!(seen, expect, "{count} boxes, query {query:?}");
            }
        }
    }

    fn random_route(id: usize, state: &mut u64) -> Route {
        fn at(state: &mut u64) -> f64 {
            (next(state) % 60) as f64 * 10. + (next(state) % 3) as f64 * 5e-7
        }
        let mut points = vec![Point {
            x: at(state),
            y: at(state),
        }];
        for _ in 0..(2 + next(state) % 5) {
            let last = points.last().unwrap().clone();
            // Mostly axis-parallel segments, some diagonal ones, some long.
            points.push(match next(state) % 5 {
                0 => Point {
                    x: at(state),
                    y: at(state),
                },
                1 | 2 => Point {
                    x: at(state),
                    y: last.y,
                },
                _ => Point {
                    x: last.x,
                    y: at(state),
                },
            });
        }
        Route::new(&format!("r{id}"), points)
    }

    /// The pairs counted through the grid equal the pairs counted over all `active` routes; returns the number of pairs.
    fn agree(grid: &RouteGrid, active: &[&Route], candidates: &[Route]) -> usize {
        let mut near = Vec::new();
        let mut pairs = 0;
        for candidate in candidates {
            let p = probe(candidate);
            grid.near(&candidate.points, &mut near);
            let all =
                |f: fn(&Probe, &Probe) -> bool| active.iter().filter(|r| f(&p, &probe(r))).count();
            let via = |f: fn(&Probe, &Probe) -> bool| {
                near.iter().filter(|s| f(&p, &grid.probe(**s))).count()
            };
            assert_eq!(
                (via(shares_probe), via(crosses_probe)),
                (all(shares_probe), all(crosses_probe))
            );
            pairs += all(shares_probe) + all(crosses_probe);
            let mut sorted = near.clone();
            sorted.sort_unstable();
            sorted.dedup();
            assert_eq!(sorted.len(), near.len(), "a route is listed once");
        }
        pairs
    }

    fn routes_and_candidates(n: usize, state: &mut u64) -> (Vec<Route>, Vec<Route>) {
        (
            (0..n).map(|i| random_route(i, state)).collect(),
            (0..n).map(|i| random_route(1000 + i, state)).collect(),
        )
    }

    fn shifted(route: &Route, by: f64, scale: f64) -> Route {
        let points = route
            .points
            .iter()
            .map(|p| Point {
                x: p.x * scale + by,
                y: p.y * scale + by,
            })
            .collect();
        Route::new(&route.id, points)
    }

    #[test]
    fn the_grid_lists_every_route_that_shares_or_crosses() {
        let mut state = 7_u64;
        let (routes, candidates) = routes_and_candidates(300, &mut state);
        for count in [1, 40, 300, 100_000] {
            let mut grid = RouteGrid::new(routes.iter(), count);
            for r in &routes {
                grid.insert(r.clone());
            }
            let all: Vec<&Route> = routes.iter().collect();
            assert!(
                agree(&grid, &all, &candidates) > 100,
                "real shares and crossings"
            );
        }
        // A route out of use is not listed.
        let mut grid = RouteGrid::new(routes.iter(), 300);
        for r in &routes {
            grid.insert(r.clone());
        }
        let mut near = Vec::new();
        grid.deactivate(0);
        grid.near(&routes[0].points, &mut near);
        assert!(!near.contains(&0));
    }

    #[test]
    fn routes_and_candidates_outside_the_bounds_are_clamped_not_lost() {
        let mut state = 11_u64;
        let (routes, candidates) = routes_and_candidates(200, &mut state);
        // The grid spans the first routes; the others (and the candidates) lie far outside, on every side.
        let mut grid = RouteGrid::new(routes[..50].iter(), 200);
        let mut all = Vec::new();
        for (i, r) in routes.iter().enumerate() {
            let r = match i % 4 {
                0 => r.clone(),
                1 => shifted(r, -900., 1.),
                2 => shifted(r, 400., 3.),
                _ => shifted(r, -5000., 0.2),
            };
            grid.insert(r.clone());
            all.push(r);
        }
        let candidates: Vec<Route> = candidates
            .iter()
            .enumerate()
            .map(|(i, c)| {
                shifted(
                    c,
                    [-900., 400., -5000., 0.][i % 4],
                    [1., 3., 0.2, 1.][i % 4],
                )
            })
            .collect();
        let refs: Vec<&Route> = all.iter().collect();
        assert!(agree(&grid, &refs, &candidates) > 20);
    }

    #[test]
    fn routes_on_one_line_have_a_grid_of_zero_width() {
        let mut state = 13_u64;
        let line = |id: usize, state: &mut u64| {
            let a = (next(state) % 40) as f64 * 10.;
            let b = (next(state) % 40) as f64 * 10.;
            Route::new(
                &format!("l{id}"),
                vec![Point { x: 5., y: a }, Point { x: 5., y: b }],
            )
        };
        let routes: Vec<Route> = (0..100).map(|i| line(i, &mut state)).collect();
        let candidates: Vec<Route> = (0..100).map(|i| line(500 + i, &mut state)).collect();
        let mut grid = RouteGrid::new(routes.iter(), 100);
        for r in &routes {
            grid.insert(r.clone());
        }
        let refs: Vec<&Route> = routes.iter().collect();
        assert!(agree(&grid, &refs, &candidates) > 20);
    }

    #[test]
    fn a_segment_over_many_cells_is_listed_for_every_query() {
        let mut state = 17_u64;
        let (mut routes, candidates) = routes_and_candidates(100, &mut state);
        // A diagonal over the whole extent covers every cell of a 128 x 128 grid.
        routes.push(Route::new(
            "long",
            vec![Point { x: 0., y: 0. }, Point { x: 590., y: 590. }],
        ));
        let mut grid = RouteGrid::new(routes.iter(), 100_000);
        for r in &routes {
            grid.insert(r.clone());
        }
        assert!(
            grid.always.contains(&100),
            "the long route is on the always list"
        );
        let refs: Vec<&Route> = routes.iter().collect();
        agree(&grid, &refs, &candidates);
        // The long route crosses some candidates, and is found.
        let found = candidates
            .iter()
            .any(|c| crosses_probe(&probe(c), &probe(routes.last().unwrap())));
        assert!(found);
    }

    #[test]
    fn a_route_taken_out_and_put_back_changed_is_found_where_it_is_now() {
        let mut state = 19_u64;
        let (routes, candidates) = routes_and_candidates(150, &mut state);
        let mut grid = RouteGrid::new(routes.iter(), 150);
        let mut slots: Vec<usize> = routes.iter().map(|r| grid.insert(r.clone())).collect();
        let mut current = routes.clone();
        for i in (0..150).step_by(3) {
            grid.deactivate(slots[i]);
            current[i] = shifted(&routes[i], 37., 1.);
            slots[i] = grid.insert(current[i].clone());
        }
        let refs: Vec<&Route> = current.iter().collect();
        assert!(agree(&grid, &refs, &candidates) > 20);
        assert_eq!(grid.active_routes().count(), 150);
    }
}
