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
//! The obstacles a route can meet are found through a uniform grid over the discs, built once per answer (`Grid`): a route tests the
//! shapes whose cells its segments pass, not every child of the containers it lies in. The candidates come back in the order of
//! the full scan (parent's place among the holders, then index), so the search and its tie-breaks are the same as without the grid.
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
    grid: Grid,
}

/// Most cells per side of the grid, and most cells a shape is listed in (a bigger one is kept in `big` and tested by every query).
const GRID_SIDE: usize = 512;
const BIG_CELLS: usize = 64;
/// The grown box of a shape, so that nothing within `MARGIN` of its disc is missed (rounding of the cell numbers).
const GRID_PAD: f64 = MARGIN + 1e-6;

/// Uniform grid over the boxes of the discs, grown by `GRID_PAD`. A query gives a superset of the shapes whose disc comes within
/// `MARGIN` of a segment; the caller applies the exact test.
struct Grid {
    min: Point,
    cell: f64,
    side: [usize; 2],
    cells: Vec<Vec<u32>>,
    big: Vec<u32>,
}

impl Grid {
    /// A grid over the discs `(id, x, y, r)`; a disc with a negative radius (a shape cut from the answer) is left out.
    fn new(discs: &[(u32, f64, f64, f64)]) -> Grid {
        let n = discs.len();
        let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
        for &(_, x, y, r) in discs.iter().filter(|d| d.3 >= 0.) {
            let r = r + GRID_PAD;
            lo = [lo[0].min(x - r), lo[1].min(y - r)];
            hi = [hi[0].max(x + r), hi[1].max(y + r)];
        }
        if !lo.iter().chain(&hi).all(|v| v.is_finite()) {
            return Grid {
                min: [0.; 2],
                cell: 1.,
                side: [1, 1],
                cells: vec![Vec::new()],
                big: discs.iter().filter(|d| d.3 >= 0.).map(|d| d.0).collect(),
            };
        }
        let per_side = ((n as f64).sqrt().ceil() as usize).clamp(1, GRID_SIDE);
        let cell = ((hi[0] - lo[0]).max(hi[1] - lo[1]) / per_side as f64).max(1e-9);
        let side = [0, 1].map(|d| (((hi[d] - lo[d]) / cell) as usize + 1).min(GRID_SIDE + 1));
        let mut grid = Grid {
            min: lo,
            cell,
            side,
            cells: vec![Vec::new(); side[0] * side[1]],
            big: Vec::new(),
        };
        for &(id, x, y, r) in discs.iter().filter(|d| d.3 >= 0.) {
            let r = r + GRID_PAD;
            let (x0, x1) = grid.range(0, x - r, x + r);
            let (y0, y1) = grid.range(1, y - r, y + r);
            if (x1 - x0 + 1) * (y1 - y0 + 1) > BIG_CELLS {
                grid.big.push(id);
                continue;
            }
            for y in y0..=y1 {
                for x in x0..=x1 {
                    grid.cells[y * side[0] + x].push(id);
                }
            }
        }
        grid
    }

    /// The cells (first, last) along axis `d` that the interval touches.
    fn range(&self, d: usize, a: f64, b: f64) -> (usize, usize) {
        let at = |v: f64| {
            (((v - self.min[d]) / self.cell).floor().max(0.) as usize).min(self.side[d] - 1)
        };
        (at(a), at(b))
    }

    /// Pushes the shapes that may come within `MARGIN` of the segment `u`-`v` onto `out` (with repeats, unsorted).
    fn near(&self, u: Point, v: Point, out: &mut Vec<u32>) {
        out.extend_from_slice(&self.big);
        let (x0, x1) = self.range(0, u[0].min(v[0]), u[0].max(v[0]));
        let (y0, y1) = self.range(1, u[1].min(v[1]), u[1].max(v[1]));
        for y in y0..=y1 {
            for x in x0..=x1 {
                out.extend_from_slice(&self.cells[y * self.side[0] + x]);
            }
        }
    }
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
    let discs: Vec<(u32, f64, f64, f64)> =
        (0..n).map(|i| (i as u32, o.x[i], o.y[i], o.r[i])).collect();
    let grid = Grid::new(&discs);
    let shapes = Shapes { o, grid };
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
    // The candidates are the children of the holders and of the top level, but a, b and the holders; `rank` is the place of
    // their parent in that list, the order of the full scan (rank, then index).
    let rank = |k: usize| -> Option<usize> {
        if k == a || k == b || holders.binary_search(&k).is_ok() {
            return None;
        }
        match s.parent(k) {
            None => Some(holders.len()),
            Some(p) => holders.binary_search(&p).ok(),
        }
    };
    // The candidates whose disc may come within MARGIN of a segment of `points`, in that order, each once.
    let near = |points: &[Point]| -> Vec<usize> {
        let mut raw: Vec<u32> = Vec::new();
        for w in points.windows(2) {
            s.grid.near(w[0], w[1], &mut raw);
        }
        let mut keyed: Vec<(usize, usize)> = raw
            .into_iter()
            .filter_map(|k| rank(k as usize).map(|r| (r, k as usize)))
            .collect();
        keyed.sort_unstable();
        keyed.dedup();
        keyed.into_iter().map(|(_, k)| k).collect()
    };
    // What covers an end cannot be avoided; it is not searched, only counted.
    let avoidable = |k: usize| {
        let c = s.centre(k);
        let reach = s.o.r[k] + MARGIN;
        dist(c, p) >= reach && dist(c, q) >= reach
    };
    let mut in_search: Vec<usize> = near(&[p, q])
        .into_iter()
        .filter(|&k| {
            avoidable(k) && segment_distance(s.centre(k), p, q) < s.o.r[k] + MARGIN - SLACK
        })
        .collect();
    let mut path = vec![p, q];
    for _ in 0..ROUNDS {
        if in_search.is_empty() {
            break;
        }
        let Some(found) = shortest(s, &in_search, p, q) else {
            break;
        };
        path = found;
        let run_into: Vec<usize> = near(&path)
            .into_iter()
            .filter(|&k| avoidable(k))
            .filter(|k| !in_search.contains(k))
            .filter(|&k| touches(s, &path, k, MARGIN))
            .collect();
        if run_into.is_empty() {
            break;
        }
        in_search.extend(run_into);
    }
    let is_blocked = near(&path).into_iter().any(|k| touches(s, &path, k, 0.));
    (path, is_blocked)
}

/// Whether a segment of `path` comes closer to the shape `k` than its radius plus `margin`.
fn touches(s: &Shapes, path: &[Point], k: usize, margin: f64) -> bool {
    let reach = s.o.r[k] + margin - SLACK;
    path.windows(2)
        .any(|w| segment_distance(s.centre(k), w[0], w[1]) < reach)
}

/// The shortest path from `p` to `q` that keeps clear of the inflated discs of `search`, through the corners of their octagons.
fn shortest(s: &Shapes, search: &[usize], p: Point, q: Point) -> Option<Vec<Point>> {
    let t = 2f64.sqrt() - 1.;
    let mut nodes: Vec<Point> = vec![p, q];
    for &k in search {
        let (c, r) = (s.centre(k), s.o.r[k] + MARGIN);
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
            nodes.push([c[0] + dx * r, c[1] + dy * r]);
        }
    }
    // The inflated discs of the search, with their boxes, so that most segments are cleared by a comparison.
    let discs: Vec<(Point, f64)> = search
        .iter()
        .map(|&k| (s.centre(k), s.o.r[k] + MARGIN - SLACK))
        .collect();
    // The disc that blocked the last segment is tested first: neighbouring segments are mostly blocked by the same one (the test
    // is all-or-nothing, so the order of the discs does not change the answer).
    let last = std::cell::Cell::new(0usize);
    let blocks = |&(c, reach): &(Point, f64), u: Point, v: Point| {
        !((c[0] + reach <= u[0].min(v[0])
            || c[0] - reach >= u[0].max(v[0])
            || c[1] + reach <= u[1].min(v[1])
            || c[1] - reach >= u[1].max(v[1]))
            || segment_distance(c, u, v) >= reach)
    };
    let clear = |u: Point, v: Point| {
        if discs.get(last.get()).is_some_and(|d| blocks(d, u, v)) {
            return false;
        }
        match discs.iter().position(|d| blocks(d, u, v)) {
            Some(j) => {
                last.set(j);
                false
            }
            None => true,
        }
    };
    // A*: the straight distance to `q` never overestimates, so the first time `q` is taken its path is the shortest.
    let m = nodes.len();
    let mut best = vec![f64::INFINITY; m];
    let mut from = vec![usize::MAX; m];
    let mut done = vec![false; m];
    best[0] = 0.;
    loop {
        let Some(u) = (0..m)
            .filter(|&i| !done[i] && best[i].is_finite())
            .min_by(|&i, &j| {
                (best[i] + dist(nodes[i], q))
                    .total_cmp(&(best[j] + dist(nodes[j], q)))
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
            if done[v] {
                continue;
            }
            let d = best[u] + dist(nodes[u], nodes[v]);
            if d < best[v] && clear(nodes[u], nodes[v]) {
                best[v] = d;
                from[v] = u;
            }
        }
    }
    let mut path = vec![nodes[1]];
    let mut at = 1;
    while at != 0 {
        at = from[at];
        path.push(nodes[at]);
    }
    path.reverse();
    Some(path)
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

#[cfg(test)]
mod tests {
    use super::*;

    fn lcg(seed: &mut u64) -> u64 {
        *seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        *seed >> 33
    }

    /// The grid never skips a disc that the full scan would find within `MARGIN` of a segment, also when the segment runs along
    /// a cell border, touches a disc's inflated edge exactly, or ends exactly on a border.
    #[test]
    fn the_grid_misses_no_disc_within_the_margin() {
        let mut seed = 7u64;
        for (count, extent) in [(1usize, 10u64), (5, 20), (300, 100), (1000, 400)] {
            let discs: Vec<(u32, f64, f64, f64)> = (0..count)
                .map(|i| {
                    let (x, y) = (lcg(&mut seed) % extent, lcg(&mut seed) % extent);
                    let r = (lcg(&mut seed) % 8) as f64 * 0.5;
                    (i as u32, x as f64, y as f64, r)
                })
                .collect();
            let grid = Grid::new(&discs);
            let mut segments: Vec<(Point, Point)> = Vec::new();
            for _ in 0..400 {
                let pick = |s: &mut u64| (lcg(s) % extent) as f64;
                segments.push((
                    [pick(&mut seed), pick(&mut seed)],
                    [pick(&mut seed), pick(&mut seed)],
                ));
            }
            // Along and across the cell borders, and exactly at the inflated edge of a disc (distance r + MARGIN).
            for k in 0..=grid.side[0] {
                let b = grid.min[0] + k as f64 * grid.cell;
                segments.push(([b, grid.min[1]], [b, grid.min[1] + extent as f64]));
                segments.push(([b - 3., b], [b + 3., b]));
            }
            for &(_, x, y, r) in &discs {
                let d = r + MARGIN;
                segments.push(([x - 5., y + d], [x + 5., y + d]));
                segments.push(([x + d, y - 5.], [x + d, y + 5.]));
                segments.push(([x - d, y], [x - d, y]));
            }
            for (u, v) in segments {
                let mut found = Vec::new();
                grid.near(u, v, &mut found);
                for &(id, x, y, r) in &discs {
                    if segment_distance([x, y], u, v) <= r + MARGIN {
                        assert!(
                            found.contains(&id),
                            "disc {id} at ({x}, {y}) r {r} is within the margin of {u:?}-{v:?} but not found ({count} discs)"
                        );
                    }
                }
            }
        }
    }
}
