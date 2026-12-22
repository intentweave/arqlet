//! Provisional (#1042): routes for the edges of an overview (`options.edgeRoutes: "detour"`).
//!
//! Without the option a host draws a straight line between two centres, which crosses discs and boxes that have nothing to do
//! with the edge. With it the answer carries one polyline per drawn edge (and per reference, from the reference to the node it
//! refers to): the shortest path of straight pieces from the source's centre to the target's centre that keeps `MARGIN` clear of
//! every disc or box that is in the way.
//!
//! What is in the way for an edge from `a` to `b`: the children of every container that holds `a` or `b` (and of the top level)
//! that are neither `a` nor `b` nor such a container. A container's disc is one obstacle (what it holds is inside it), a
//! container that holds an end is not (the edge starts inside it). An obstacle that already covers an end's centre (siblings that
//! overlap) cannot be avoided and is left out of the search; the route is then counted in `blocked` if it touches it.
//!
//! The search is a visibility graph on the octagons that circumscribe the inflated discs (eight corners each, no trigonometry:
//! the corners are `(±R, ±tR)` and `(±tR, ±R)` with `t = tan(pi/8) = sqrt(2) - 1`, so the result is the same on every platform).
//! It starts with the obstacles the straight line meets and adds the ones a detour runs into, a few rounds at most. Crossings
//! between routes are not minimised here; they are measured (`benchmarks/results/overview-routes-*.md`).
//!
//! A self-loop is a small loop inside its own shape. Edges between the same two nodes (either direction) share one route, reversed
//! for the opposite direction. Pure, sequential and in the order of the edges, so the answer is the same for any `threads`.

use super::round;
use arqlet_model::{Overview, OverviewEdgeRoutes, OverviewRoutes, RouteSet};
use serde_json::Value;
use std::collections::HashMap;

/// The clearance kept from the discs and boxes in the way, in the units of the overview's coordinates.
const MARGIN: f64 = 1.0;
/// Rounds of "search, then look for obstacles the detour ran into"; a route that has not settled by then is counted as blocked.
const ROUNDS: usize = 12;
/// The route is kept away from a circle by this much less than its radius before it counts as touching it (rounding of the
/// tangent pieces along an octagon's side).
const SLACK: f64 = 1e-7;

/// The value of `options.edgeRoutes` (`"none"` is false, `"detour"` true), or the reason it is refused.
pub(super) fn option(value: &Value) -> Result<bool, String> {
    match serde_json::from_value::<OverviewEdgeRoutes>(value.clone()) {
        Ok(OverviewEdgeRoutes::None) => Ok(false),
        Ok(OverviewEdgeRoutes::Detour) => Ok(true),
        Err(_) => Err("Overview option edgeRoutes must be \"none\" or \"detour\"".into()),
    }
}

/// Whether the request asks for routes.
pub(super) fn of(v: &Value) -> Result<bool, String> {
    match v["options"].get("edgeRoutes") {
        Some(value) if !value.is_null() => option(value),
        _ => Ok(false),
    }
}

type Point = [f64; 2];

struct Shapes<'a> {
    o: &'a Overview,
    /// The children of each node, and (last) of the top level.
    children: Vec<Vec<usize>>,
}

impl Shapes<'_> {
    fn parent(&self, i: usize) -> Option<usize> {
        usize::try_from(self.o.parent[i]).ok()
    }

    /// The containers above `i`, nearest first.
    fn above(&self, i: usize) -> Vec<usize> {
        let mut out = Vec::new();
        let mut at = self.parent(i);
        while let Some(p) = at {
            out.push(p);
            at = self.parent(p);
        }
        out
    }

    fn centre(&self, i: usize) -> Point {
        [self.o.x[i], self.o.y[i]]
    }
}

/// The routes of the edges and references of `o`.
pub(super) fn attach(o: &Overview) -> OverviewRoutes {
    let n = o.ids.len();
    let mut children = vec![Vec::new(); n + 1];
    for i in 0..n {
        children[usize::try_from(o.parent[i]).unwrap_or(n)].push(i);
    }
    let shapes = Shapes { o, children };
    let mut cache: HashMap<(usize, usize), (Vec<Point>, bool)> = HashMap::new();
    let mut blocked = 0u32;
    let mut route_of = |a: usize, b: usize| -> Vec<Point> {
        let (lo, hi) = (a.min(b), a.max(b));
        let (points, is_blocked) = cache
            .entry((lo, hi))
            .or_insert_with(|| route(&shapes, lo, hi))
            .clone();
        blocked += u32::from(is_blocked);
        if a <= b {
            points
        } else {
            points.into_iter().rev().collect()
        }
    };
    let edges = set_of(
        o.edges
            .chunks_exact(2)
            .map(|e| route_of(e[0] as usize, e[1] as usize)),
    );
    let references = o.references.as_ref().map(|r| {
        set_of(
            r.reference
                .iter()
                .zip(&r.of)
                .map(|(&a, &b)| route_of(a as usize, b as usize)),
        )
    });
    OverviewRoutes {
        routing: "detour".into(),
        margin: MARGIN,
        edges,
        references,
        blocked,
    }
}

fn set_of(routes: impl Iterator<Item = Vec<Point>>) -> RouteSet {
    let mut set = RouteSet {
        starts: vec![0],
        points: Vec::new(),
    };
    for r in routes {
        for p in r {
            set.points.extend([round(p[0]), round(p[1])]);
        }
        set.starts.push((set.points.len() / 2) as u32);
    }
    set
}

/// The route from `a` to `b` (`a <= b`), and whether it still touches something that is not an end's.
fn route(s: &Shapes, a: usize, b: usize) -> (Vec<Point>, bool) {
    let (p, q) = (s.centre(a), s.centre(b));
    if a == b {
        // Inside its own shape, so that it touches no other.
        let r = s.o.r[a];
        return (
            vec![
                p,
                [p[0] + 0.8 * r, p[1] - 0.4 * r],
                [p[0] + 0.8 * r, p[1] + 0.4 * r],
                p,
            ],
            false,
        );
    }
    let (above_a, above_b) = (s.above(a), s.above(b));
    let mut holders: Vec<usize> = above_a.iter().chain(&above_b).copied().collect();
    holders.sort_unstable();
    holders.dedup();
    let top = s.children.len() - 1;
    let mut candidates: Vec<usize> = Vec::new();
    for &c in holders.iter().chain(std::iter::once(&top)) {
        candidates.extend(
            s.children[c]
                .iter()
                .copied()
                .filter(|&k| k != a && k != b && holders.binary_search(&k).is_err()),
        );
    }
    // What covers an end cannot be avoided; it is not searched, only counted.
    let avoidable: Vec<usize> = candidates
        .iter()
        .copied()
        .filter(|&k| {
            let c = s.centre(k);
            let reach = s.o.r[k] + MARGIN;
            dist(c, p) >= reach && dist(c, q) >= reach
        })
        .collect();
    let mut in_search: Vec<usize> = avoidable
        .iter()
        .copied()
        .filter(|&k| segment_distance(s.centre(k), p, q) < s.o.r[k] + MARGIN - SLACK)
        .collect();
    let mut path = vec![p, q];
    let mut search = Search::new(p, q);
    for &k in &in_search {
        search.add(s, k);
    }
    for _ in 0..ROUNDS {
        if in_search.is_empty() {
            break;
        }
        let Some(found) = search.shortest() else {
            break;
        };
        path = found;
        let run_into: Vec<usize> = avoidable
            .iter()
            .copied()
            .filter(|k| !in_search.contains(k))
            .filter(|&k| touches(s, &path, k, MARGIN))
            .collect();
        if run_into.is_empty() {
            break;
        }
        for &k in &run_into {
            search.add(s, k);
        }
        in_search.extend(run_into);
    }
    let is_blocked = candidates.iter().any(|&k| touches(s, &path, k, 0.));
    (path, is_blocked)
}

/// Whether a segment of `path` comes closer to the shape `k` than its radius plus `margin`.
fn touches(s: &Shapes, path: &[Point], k: usize, margin: f64) -> bool {
    let reach = s.o.r[k] + margin - SLACK;
    path.windows(2)
        .any(|w| segment_distance(s.centre(k), w[0], w[1]) < reach)
}

/// The visibility graph of one route, kept across its rounds (#1082): the discs only grow from round to round, so a pair that was
/// blocked stays blocked, and a pair that was clear needs only the discs added since.
struct Search {
    q: Point,
    /// The inflated discs, in the order they were added.
    discs: Vec<(Point, f64)>,
    /// `p`, `q`, then the eight corners of each disc.
    nodes: Vec<Point>,
    /// Distance of each node to `q`.
    h: Vec<f64>,
    /// A corner inside another disc is blocked from every other point (any segment that ends in it meets that disc), so it can
    /// never be on a path: it is never reached.
    dead: Vec<bool>,
    /// Per ordered pair `(u, v)` at `u * stride + v`: 0 not tested, `BLOCKED`, or 1 + the number of discs it was found clear of.
    seen: Vec<u16>,
    stride: usize,
    /// The disc that blocked the last segment is tested first: neighbouring segments are mostly blocked by the same one (the
    /// test is all-or-nothing, so the order of the discs does not change the answer).
    last: usize,
}

const BLOCKED: u16 = u16::MAX;

fn blocks(&(c, reach): &(Point, f64), u: Point, v: Point) -> bool {
    !((c[0] + reach <= u[0].min(v[0])
        || c[0] - reach >= u[0].max(v[0])
        || c[1] + reach <= u[1].min(v[1])
        || c[1] - reach >= u[1].max(v[1]))
        || segment_distance(c, u, v) >= reach)
}

impl Search {
    fn new(p: Point, q: Point) -> Self {
        Search {
            q,
            discs: Vec::new(),
            nodes: vec![p, q],
            h: vec![dist(p, q), 0.],
            dead: vec![false, false],
            seen: Vec::new(),
            stride: 0,
            last: 0,
        }
    }

    /// Adds the inflated disc of `k` and the corners of its octagon (eight corners each, `t = tan(pi/8)`).
    fn add(&mut self, s: &Shapes, k: usize) {
        let t = 2f64.sqrt() - 1.;
        let (c, r) = (s.centre(k), s.o.r[k] + MARGIN);
        self.discs.push((c, r - SLACK));
        let new = self.discs.len() - 1;
        for (dx, dy) in [
            (1., t),
            (t, 1.),
            (-t, 1.),
            (-1., t),
            (-1., -t),
            (-t, -1.),
            (t, -1.),
            (1., -t),
        ] {
            let corner = [c[0] + dx * r, c[1] + dy * r];
            let buried = self
                .discs
                .iter()
                .enumerate()
                .any(|(j, &(cj, reach))| j != new && dist(cj, corner) < reach - 1e-9);
            self.nodes.push(corner);
            self.h.push(dist(corner, self.q));
            self.dead.push(buried);
        }
        let (cj, reach) = self.discs[new];
        for i in 2..self.nodes.len() - 8 {
            if dist(cj, self.nodes[i]) < reach - 1e-9 {
                self.dead[i] = true;
            }
        }
        let m = self.nodes.len();
        if m > self.stride {
            let stride = m.max(self.stride * 2);
            let mut seen = vec![0u16; stride * stride];
            for u in 0..self.stride {
                let (from, to) = (u * self.stride, u * stride);
                seen[to..to + self.stride].copy_from_slice(&self.seen[from..from + self.stride]);
            }
            self.seen = seen;
            self.stride = stride;
        }
    }

    /// Whether the segment from node `u` to node `v` keeps clear of every disc.
    fn clear(&mut self, u: usize, v: usize) -> bool {
        let at = u * self.stride + v;
        let known = self.seen[at];
        if known == BLOCKED {
            return false;
        }
        let from = usize::from(known.saturating_sub(1));
        let (a, b) = (self.nodes[u], self.nodes[v]);
        if self.last >= from && self.discs.get(self.last).is_some_and(|d| blocks(d, a, b)) {
            self.seen[at] = BLOCKED;
            return false;
        }
        match self.discs[from..].iter().position(|d| blocks(d, a, b)) {
            Some(j) => {
                self.last = from + j;
                self.seen[at] = BLOCKED;
                false
            }
            None => {
                self.seen[at] = u16::try_from(self.discs.len() + 1).unwrap_or(BLOCKED - 1);
                true
            }
        }
    }

    /// The shortest path from `p` to `q` through the corners.
    fn shortest(&mut self) -> Option<Vec<Point>> {
        // A*: the straight distance to `q` never overestimates, so the first time `q` is taken its path is the shortest.
        let m = self.nodes.len();
        let mut best = vec![f64::INFINITY; m];
        let mut from = vec![usize::MAX; m];
        let mut done = vec![false; m];
        best[0] = 0.;
        loop {
            let h = &self.h;
            let Some(u) = (0..m)
                .filter(|&i| !done[i] && best[i].is_finite())
                .min_by(|&i, &j| {
                    (best[i] + h[i])
                        .total_cmp(&(best[j] + h[j]))
                        .then(i.cmp(&j))
                })
            else {
                return None;
            };
            if u == 1 {
                break;
            }
            done[u] = true;
            for v in 0..m {
                if done[v] || self.dead[v] {
                    continue;
                }
                let d = best[u] + dist(self.nodes[u], self.nodes[v]);
                if d < best[v] && self.clear(u, v) {
                    best[v] = d;
                    from[v] = u;
                }
            }
        }
        let mut path = vec![self.nodes[1]];
        let mut at = 1;
        while at != 0 {
            at = from[at];
            path.push(self.nodes[at]);
        }
        path.reverse();
        Some(path)
    }
}

fn dist(a: Point, b: Point) -> f64 {
    ((a[0] - b[0]) * (a[0] - b[0]) + (a[1] - b[1]) * (a[1] - b[1])).sqrt()
}

/// The distance from `c` to the segment `u`-`v`.
fn segment_distance(c: Point, u: Point, v: Point) -> f64 {
    let (dx, dy) = (v[0] - u[0], v[1] - u[1]);
    let len2 = dx * dx + dy * dy;
    let t = if len2 > 0. {
        (((c[0] - u[0]) * dx + (c[1] - u[1]) * dy) / len2).clamp(0., 1.)
    } else {
        0.
    };
    dist(c, [u[0] + t * dx, u[1] + t * dy])
}
