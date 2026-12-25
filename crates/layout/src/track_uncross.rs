//! Provisional (#1022, `LayoutOptions::uncross_tracks`): removes crossings of two routes at a shared end node that the track
//! order of the channels left in. Two orthogonal routes with the same end node that cross are tried with the track
//! coordinates of up to `MAX_SWAPS` pairs of their parallel inner segments exchanged (the routes keep their shape, so their
//! bends do not change). A candidate is screened by the crossings of the two routes with all routes, and the best few are
//! checked with the shared metric: they are kept only when the conflicts of both routes (with every partner) are fewer in
//! crossings and not more in any earlier objective of `DEFAULT_OBJECTIVES` (line-node hits, shared lines, near-node
//! segments) nor in near-parallel runs and bends. Only candidates that remove a crossing of the pair itself are counted against
//! the other routes.
use arqlet_model::StableSort;
use arqlet_model::{Point, Snapshot};
use arqlet_scene::metrics::{
    route_conflicts, route_conflicts_replaced, ConflictIndex, DrawEdge, Drawing, RouteConflicts,
};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::hash::{BuildHasherDefault, Hasher};

/// A cheap hasher for the cache keys of `improve` (the cache is private, so the order of its entries never shows).
#[derive(Default)]
struct Mix(u64);
impl Hasher for Mix {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0 ^ u64::from(b)).wrapping_mul(0x100000001b3);
        }
    }
    fn write_u128(&mut self, v: u128) {
        let x = (v as u64) ^ ((v >> 64) as u64).wrapping_mul(0x9e3779b97f4a7c15);
        self.0 = (x ^ (x >> 29)).wrapping_mul(0xbf58476d1ce4e5b9);
        self.0 ^= self.0 >> 32;
    }
}

const EPS: f64 = 1e-9;
/// Pairs of segments exchanged at most in one candidate.
const MAX_SWAPS: usize = 3;
/// Candidates screened per pair at most (the sets of one exchange first, then of two, then of three).
const BUDGET: usize = 1200;
/// Candidates per pair (best by crossings) that are checked with the shared metric.
const CHECKED: usize = 6;
/// Rounds over all pairs: an exchange can make another possible.
const ROUNDS: usize = 3;
/// How far from the two routes another route can still have a conflict with them (near-parallel and near-node runs).
const REACH: f64 = 24.;

fn cross(a: &Point, b: &Point, c: &Point, d: &Point) -> bool {
    let o = |p: &Point, q: &Point, r: &Point| (q.x - p.x) * (r.y - p.y) - (q.y - p.y) * (r.x - p.x);
    let (d1, d2, d3, d4) = (o(a, b, c), o(a, b, d), o(c, d, a), o(c, d, b));
    ((d1 > EPS && d2 < -EPS) || (d1 < -EPS && d2 > EPS))
        && ((d3 > EPS && d4 < -EPS) || (d3 < -EPS && d4 > EPS))
}

/// The crossings of two orthogonal routes (`op`, `oq` their orientations), counted up to `limit + 1`: parallel segments do not
/// cross.
fn crossings_ortho(p: &[Point], op: &[bool], q: &[Point], oq: &[bool], limit: usize) -> usize {
    let mut n = 0;
    for (a, &ha) in p.windows(2).zip(op) {
        for (b, &hb) in q.windows(2).zip(oq) {
            if ha != hb && cross(&a[0], &a[1], &b[0], &b[1]) {
                n += 1;
                if n > limit {
                    return n;
                }
            }
        }
    }
    n
}

pub(crate) fn crossings(p: &[Point], q: &[Point]) -> usize {
    crossings_upto(p, q, usize::MAX)
}

/// The crossings of two routes, counted only up to `limit + 1` (more is not told apart).
fn crossings_upto(p: &[Point], q: &[Point], limit: usize) -> usize {
    let mut n = 0;
    for a in p.windows(2) {
        for b in q.windows(2) {
            if cross(&a[0], &a[1], &b[0], &b[1]) {
                n += 1;
                if n > limit {
                    return n;
                }
            }
        }
    }
    n
}

fn bbox(p: &[Point]) -> (f64, f64, f64, f64) {
    p.iter().fold(
        (
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        ),
        |b, q| (b.0.min(q.x), b.1.min(q.y), b.2.max(q.x), b.3.max(q.y)),
    )
}

/// Per segment: `Some(true)` for a horizontal one, `Some(false)` for a vertical one; `None` when the route is not orthogonal
/// or has a segment without length.
pub(crate) fn orientations(p: &[Point]) -> Option<Vec<bool>> {
    p.windows(2)
        .map(|w| {
            let (dx, dy) = ((w[0].x - w[1].x).abs(), (w[0].y - w[1].y).abs());
            match (dx < EPS, dy < EPS) {
                (false, true) => Some(true),
                (true, false) => Some(false),
                _ => None,
            }
        })
        .collect()
}

/// `Some(true)` for a horizontal segment, `Some(false)` for a vertical one, `None` for any other.
fn axis(w: &[Point]) -> Option<bool> {
    let (dx, dy) = ((w[0].x - w[1].x).abs(), (w[0].y - w[1].y).abs());
    match (dx < EPS, dy < EPS) {
        (false, true) => Some(true),
        (true, false) => Some(false),
        _ => None,
    }
}

/// The coordinate across segment `i` (the `y` of a horizontal one, the `x` of a vertical one).
pub(crate) fn across(p: &[Point], i: usize, horizontal: bool) -> f64 {
    if horizontal {
        p[i].y
    } else {
        p[i].x
    }
}

pub(crate) fn set_across(p: &mut [Point], i: usize, horizontal: bool, value: f64) {
    for q in &mut p[i..i + 2] {
        if horizontal {
            q.y = value;
        } else {
            q.x = value;
        }
    }
}

/// The route without repeated and collinear points.
pub(crate) fn simplified(p: Vec<Point>) -> Vec<Point> {
    let mut out: Vec<Point> = Vec::with_capacity(p.len());
    for q in p {
        if out
            .last()
            .is_some_and(|l| (l.x - q.x).abs() < EPS && (l.y - q.y).abs() < EPS)
        {
            continue;
        }
        while out.len() >= 2 {
            let (a, b) = (&out[out.len() - 2], &out[out.len() - 1]);
            let collinear = ((a.x - b.x).abs() < EPS && (b.x - q.x).abs() < EPS)
                || ((a.y - b.y).abs() < EPS && (b.y - q.y).abs() < EPS);
            if !collinear {
                break;
            }
            out.pop();
        }
        out.push(q);
    }
    out
}

/// Whether the first and the last segment of `new` keep the direction they had in `old`: a port stub never turns back.
pub(crate) fn keeps_stubs(old: &[Point], new: &[Point]) -> bool {
    let same = |a: &Point, b: &Point, c: &Point, d: &Point| {
        (b.x - a.x) * (d.x - c.x) >= -EPS && (b.y - a.y) * (d.y - c.y) >= -EPS && {
            // The same axis and the same sign.
            ((b.x - a.x).abs() < EPS) == ((d.x - c.x).abs() < EPS)
                && (b.x - a.x) * (d.x - c.x) + (b.y - a.y) * (d.y - c.y) > 0.
        }
    };
    let (n, m) = (old.len(), new.len());
    same(&old[0], &old[1], &new[0], &new[1])
        && same(&old[n - 2], &old[n - 1], &new[m - 2], &new[m - 1])
}

/// The conflicts of a route against everything, in the order of the objectives: hits, shared lines, near-node segments,
/// crossings, near-parallel runs, bends.
pub(crate) fn conflicts(drawing: &Drawing, id: &str) -> Option<[usize; 6]> {
    Some(counts(&route_conflicts(drawing, id).ok()?))
}

fn counts(c: &RouteConflicts) -> [usize; 6] {
    [
        c.line_node_hits.len() + c.container_traversals.len(),
        c.shared_lines.len(),
        c.hugging.len() + c.container_hugging.len(),
        c.crossings.len() + c.shared_endpoint_crossings.len(),
        c.near_parallel.len(),
        c.bends,
    ]
}

/// The measurements of the passes that move one route at a time and keep or undo the move (#1160: `separateTracks`,
/// `spreadPorts`, `keepPortsOffCorners`), prepared once for the drawing: `conflicts` and `crossing_points` give what the
/// functions of the same name give on the working drawing, without checking and rebuilding every route per candidate. The
/// working drawing and this measure change together, through `set`.
pub(crate) struct Measure<'a> {
    index: ConflictIndex<'a>,
    /// The bounding box of each route as drawn (min x, min y, max x, max y).
    boxes: Vec<(f64, f64, f64, f64)>,
}

impl<'a> Measure<'a> {
    /// `base` is the drawing as the pass starts (a copy that the pass does not change).
    pub(crate) fn new(base: &'a Drawing) -> Self {
        Measure {
            index: ConflictIndex::new(base),
            boxes: base.edges.iter().map(|e| bbox(&e.points)).collect(),
        }
    }

    /// The route number `at` is drawn along `points` from now on.
    pub(crate) fn set(&mut self, at: usize, points: &[Point]) {
        self.index.set_points(at, points);
        self.boxes[at] = bbox(points);
    }

    /// The conflicts of the route `id`, as `conflicts` gives them.
    pub(crate) fn conflicts(&self, id: &str) -> Option<[usize; 6]> {
        Some(counts(&self.index.route_conflicts(id).ok()?))
    }

    /// The crossing points of the route `mover` with every other route of `edges` (the working drawing's).
    pub(crate) fn crossing_points(&self, edges: &[DrawEdge], mover: usize) -> usize {
        // Segments whose boxes are apart by more than a rounding error do not cross.
        const APART: f64 = 1e-6;
        let apart = |a: (f64, f64, f64, f64), b: (f64, f64, f64, f64)| {
            a.0 > b.2 + APART || b.0 > a.2 + APART || a.1 > b.3 + APART || b.1 > a.3 + APART
        };
        let p = &edges[mover].points;
        let m = self.boxes[mover];
        let mut n = 0;
        // Only routes with a segment near one of the mover can cross it (#1231).
        for k in self.index.routes_near(p, APART) {
            let e = &edges[k];
            if k == mover || apart(m, self.boxes[k]) {
                continue;
            }
            for a in p.windows(2) {
                let ab = bbox(a);
                if apart(ab, self.boxes[k]) {
                    continue;
                }
                for b in e.points.windows(2) {
                    if !apart(ab, bbox(b)) && cross(&a[0], &a[1], &b[0], &b[1]) {
                        n += 1;
                    }
                }
            }
        }
        n
    }
}

/// The conflicts of the two routes against everything, in the order of the objectives (hits, shared lines, near-node
/// segments, crossings, near-parallel runs, bends), before and after their points are replaced.
type Conflicts = [[usize; 6]; 2];
fn conflicts_replaced(
    drawing: &Drawing,
    ids: [&str; 2],
    new: [&[Point]; 2],
) -> Option<(Conflicts, Conflicts)> {
    let (before, after) =
        route_conflicts_replaced(drawing, &ids, &[(ids[0], new[0]), (ids[1], new[1])]).ok()?;
    let of = |c: &arqlet_scene::metrics::RouteConflicts| {
        [
            c.line_node_hits.len() + c.container_traversals.len(),
            c.shared_lines.len(),
            c.hugging.len() + c.container_hugging.len(),
            c.crossings.len() + c.shared_endpoint_crossings.len(),
            c.near_parallel.len(),
            c.bends,
        ]
    };
    Some((
        [of(&before[0]), of(&before[1])],
        [of(&after[0]), of(&after[1])],
    ))
}

/// One accepted exchange: the edges and the points they had before.
struct Move {
    a: usize,
    b: usize,
    old: (Vec<Point>, Vec<Point>),
}

/// Exchanges the tracks of crossing routes at a shared end node (module comment). Returns the number of routes changed.
pub(crate) fn uncross_tracks(snapshot: &mut Snapshot) -> usize {
    // A drawing the scene pulls taut (a routing style) is not the routes as built.
    if snapshot.graph.default_routing.is_some() || !snapshot.graph.container_routing.is_empty() {
        return 0;
    }
    let mut drawing = crate::published_drawing(snapshot);
    // The members of an inferred net count like any other routes (#1137; explicit buses and fans stay as they were): a net is
    // drawn after this pass, and only where it adds no detour. Counting their crossings as free let an exchange stand that
    // made a route run up and back, which the net, drawn apart again, could not undo; so the pass is the same with `trunks`
    // on and off.
    drawing.buses = snapshot
        .graph
        .effective_buses()
        .iter()
        .map(|b| b.edges.clone())
        .collect();
    let mut at_node: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (i, e) in drawing.edges.iter().enumerate() {
        if e.source == e.target || orientations(&e.points).is_none_or(|o| o.len() < 3) {
            continue;
        }
        at_node.entry(e.source.as_str()).or_default().push(i);
        at_node.entry(e.target.as_str()).or_default().push(i);
    }
    let pairs: BTreeSet<(usize, usize)> = at_node
        .values()
        .flat_map(|list| {
            list.iter()
                .flat_map(|&a| list.iter().filter(move |&&b| a < b).map(move |&b| (a, b)))
        })
        .collect();
    let mut moves: Vec<Move> = Vec::new();
    // How often a route was changed, and the state of both routes when a pair was last tried in vain.
    let mut stamp = vec![0usize; drawing.edges.len()];
    let mut failed: BTreeMap<(usize, usize), (usize, usize)> = BTreeMap::new();
    for _ in 0..ROUNDS {
        let mut progress = false;
        for &(a, b) in &pairs {
            if crossings(&drawing.edges[a].points, &drawing.edges[b].points) == 0
                || failed.get(&(a, b)) == Some(&(stamp[a], stamp[b]))
            {
                continue;
            }
            let found = improve(&drawing, a, b);
            if found.is_none() {
                failed.insert((a, b), (stamp[a], stamp[b]));
            }
            if let Some((pa, pb)) = found {
                stamp[a] += 1;
                stamp[b] += 1;
                let old = (
                    std::mem::replace(&mut drawing.edges[a].points, pa),
                    std::mem::replace(&mut drawing.edges[b].points, pb),
                );
                moves.push(Move { a, b, old });
                progress = true;
            }
        }
        if !progress {
            break;
        }
    }
    if moves.is_empty() {
        return 0;
    }
    // The shared metric does not see everything the engine reports (a route through the header of a container): moves whose
    // routes would run through a node they did not run through are taken back, with every move after the first of them.
    let known: BTreeSet<(String, String)> = crate::labels::route_node_conflicts(snapshot)
        .into_iter()
        .collect();
    let mut kept = moves.len();
    loop {
        let trial = with_points(snapshot, &drawing);
        let bad: BTreeSet<String> = crate::labels::route_node_conflicts(&trial)
            .into_iter()
            .filter(|c| !known.contains(c))
            .map(|(edge, _)| edge)
            .collect();
        if bad.is_empty() {
            *snapshot = trial;
            break;
        }
        let first = moves[..kept]
            .iter()
            .position(|m| {
                bad.contains(&drawing.edges[m.a].id) || bad.contains(&drawing.edges[m.b].id)
            })
            .unwrap_or(0);
        for m in moves[first..kept].iter().rev() {
            drawing.edges[m.a].points = m.old.0.clone();
            drawing.edges[m.b].points = m.old.1.clone();
        }
        kept = first;
        if kept == 0 {
            return 0;
        }
    }
    let changed: BTreeSet<usize> = moves[..kept].iter().flat_map(|m| [m.a, m.b]).collect();
    changed.len()
}

/// The snapshot with the routes of `drawing` that differ from its own.
pub(crate) fn with_points(snapshot: &Snapshot, drawing: &Drawing) -> Snapshot {
    let by_id: BTreeMap<&str, &DrawEdge> =
        drawing.edges.iter().map(|e| (e.id.as_str(), e)).collect();
    let mut out = snapshot.clone();
    for route in &mut out.routes {
        if let Some(edge) = by_id.get(route.id.as_str()) {
            route.points = edge.points.clone();
        }
    }
    out
}

/// A better pair of routes for the edges `a` and `b` of `drawing`, if one is found.
fn improve(drawing: &Drawing, a: usize, b: usize) -> Option<(Vec<Point>, Vec<Point>)> {
    let (ea, eb) = (&drawing.edges[a], &drawing.edges[b]);
    let (oa, ob) = (orientations(&ea.points)?, orientations(&eb.points)?);
    // A segment next to one of its own axis (a route not yet simplified) is not exchanged: moving it would slant the neighbour.
    let lone = |o: &[bool], i: usize| o[i - 1] != o[i] && o[i + 1] != o[i];
    let mut pairs: Vec<(usize, usize)> = Vec::new();
    for (i, &hi) in oa.iter().enumerate().take(oa.len() - 1).skip(1) {
        for (j, &hj) in ob.iter().enumerate().take(ob.len() - 1).skip(1) {
            if hi == hj
                && lone(&oa, i)
                && lone(&ob, j)
                && (across(&ea.points, i, hi) - across(&eb.points, j, hj)).abs() > EPS
            {
                pairs.push((i, j));
            }
        }
    }
    // The routes that can meet the two (their bounding boxes meet the hull of both).
    let (x0, y0, x1, y1) = {
        let (p, q) = (bbox(&ea.points), bbox(&eb.points));
        (p.0.min(q.0), p.1.min(q.1), p.2.max(q.2), p.3.max(q.3))
    };
    let others: Vec<&DrawEdge> = drawing
        .edges
        .iter()
        .enumerate()
        .filter(|&(k, e)| {
            k != a && k != b && {
                let r = bbox(&e.points);
                r.0 <= x1 + REACH && r.2 >= x0 - REACH && r.1 <= y1 + REACH && r.3 >= y0 - REACH
            }
        })
        .map(|(_, e)| e)
        .collect();
    // The segments of those routes with their boxes; a segment of a candidate is counted against them once (the same segment
    // comes up in many candidates). A crossing needs overlapping boxes, so the count is the one of the routes' crossings.
    // Horizontal segments of the routes (sorted by their `y`), vertical ones (sorted by their `x`) and the rest (sorted by the
    // left edge, with the running maximum of the right edges). An axis-parallel segment meets the perpendicular ones in a range
    // of the sorted order and the rest as before; two parallel ones do not cross.
    type Seg<'a> = ([f64; 4], &'a Point, &'a Point);
    let mut horizontal: Vec<Seg> = Vec::new();
    let mut vertical: Vec<Seg> = Vec::new();
    let mut rest: Vec<Seg> = Vec::new();
    for w in others.iter().flat_map(|e| e.points.windows(2)) {
        let b = bbox(w);
        let seg = ([b.0, b.1, b.2, b.3], &w[0], &w[1]);
        match axis(w) {
            Some(true) => horizontal.push(seg),
            Some(false) => vertical.push(seg),
            None => rest.push(seg),
        }
    }
    horizontal.sort_by(|a, b| a.0[1].total_cmp(&b.0[1]));
    vertical.sort_by(|a, b| a.0[0].total_cmp(&b.0[0]));
    rest.sort_by(|a, b| a.0[0].total_cmp(&b.0[0]));
    let right: Vec<f64> = rest
        .iter()
        .scan(f64::NEG_INFINITY, |m, s| {
            *m = m.max(s.0[2]);
            Some(*m)
        })
        .collect();
    let meets = |b: &[f64; 4], r: &(f64, f64, f64, f64)| {
        b[0] <= r.2 && b[2] >= r.0 && b[1] <= r.3 && b[3] >= r.1
    };
    let count_others = |w: &[Point]| -> usize {
        let r = bbox(w);
        let lo = right.partition_point(|&m| m < r.0);
        let hi = rest.partition_point(|s| s.0[0] <= r.2);
        let mut n = rest[lo..hi.max(lo)]
            .iter()
            .filter(|(b, c, d)| meets(b, &r) && cross(&w[0], &w[1], c, d))
            .count();
        // The perpendicular segments: a vertical one lies within `EPS` of its left edge.
        let (list, key, from, to): (&[Seg], usize, f64, f64) = match axis(w) {
            Some(true) => (&vertical, 0, r.0, r.2),
            Some(false) => (&horizontal, 1, r.1, r.3),
            None => (&[], 0, 0., 0.),
        };
        if axis(w).is_none() {
            n += horizontal
                .iter()
                .chain(&vertical)
                .filter(|(b, c, d)| meets(b, &r) && cross(&w[0], &w[1], c, d))
                .count();
        } else {
            let lo = list.partition_point(|s| s.0[key] < from - EPS);
            let hi = list.partition_point(|s| s.0[key] <= to);
            n += list[lo..hi.max(lo)]
                .iter()
                .filter(|(b, c, d)| meets(b, &r) && cross(&w[0], &w[1], c, d))
                .count();
        }
        n
    };
    // The counts of the segments the routes have now; a candidate changes few of them.
    let counts = [&ea.points, &eb.points].map(|p| {
        p.windows(2)
            .map(|w| count_others(w))
            .collect::<Vec<usize>>()
    });
    // A segment of a candidate is fixed by the exchanges at itself and at its two neighbours (the neighbours' ends move with
    // it): the count is cached by the route, the segment and those three states (0 for none, else the partner's index + 1).
    let mut cache: HashMap<u128, usize, BuildHasherDefault<Mix>> = HashMap::default();
    let mut total = |p: &[Point], q: &[Point], states: [&[u32]; 2], own_now: usize, stop: usize| {
        // Counts up to `stop` (more is not told apart: only totals below `base` are used).
        let mut n = own_now;
        for (r, route) in [p, q].into_iter().enumerate() {
            let st = states[r];
            for (k, w) in route.windows(2).enumerate() {
                let at = |i: usize| st.get(i).copied().unwrap_or(0);
                let s3 = [if k > 0 { at(k - 1) } else { 0 }, at(k), at(k + 1)];
                n += if s3[0] | s3[1] | s3[2] == 0 {
                    counts[r][k]
                } else {
                    let key = (u128::from(s3[0]) << 96)
                        | (u128::from(s3[1]) << 64)
                        | (u128::from(s3[2]) << 32)
                        | ((k as u128) << 1)
                        | r as u128;
                    *cache.entry(key).or_insert_with(|| count_others(w))
                };
                if n >= stop {
                    return n;
                }
            }
        }
        n
    };
    let own = crossings(&ea.points, &eb.points);
    let base = total(&ea.points, &eb.points, [&[], &[]], own, usize::MAX);
    let mut found: Vec<(usize, Vec<Point>, Vec<Point>)> = Vec::new();
    // The sets of disjoint exchanges of one size, in a fixed order; `visit` says whether to go on.
    fn walk(
        start: usize,
        size: usize,
        pairs: &[(usize, usize)],
        chosen: &mut Vec<(usize, usize)>,
        visit: &mut dyn FnMut(&[(usize, usize)]) -> bool,
    ) -> bool {
        if chosen.len() == size {
            return visit(chosen);
        }
        for k in start..pairs.len() {
            let (i, j) = pairs[k];
            if chosen.iter().any(|&(x, y)| x == i || y == j) {
                continue;
            }
            chosen.push((i, j));
            let more = walk(k + 1, size, pairs, chosen, visit);
            chosen.pop();
            if !more {
                return false;
            }
        }
        true
    }
    let mut screened = 0usize;
    let (mut pa, mut pb) = (Vec::new(), Vec::new());
    let (mut sa, mut sb) = (vec![0u32; oa.len()], vec![0u32; ob.len()]);
    'sizes: for size in 1..=MAX_SWAPS {
        let mut chosen: Vec<(usize, usize)> = Vec::new();
        let more = walk(0, size, &pairs, &mut chosen, &mut |set| {
            screened += 1;
            pa.clone_from(&ea.points);
            pb.clone_from(&eb.points);
            sa.iter_mut().for_each(|x| *x = 0);
            sb.iter_mut().for_each(|x| *x = 0);
            for &(i, j) in set {
                let h = oa[i];
                let (va, vb) = (across(&ea.points, i, h), across(&eb.points, j, h));
                set_across(&mut pa, i, h, vb);
                set_across(&mut pb, j, h, va);
                sa[i] = j as u32 + 1;
                sb[j] = i as u32 + 1;
            }
            // The aim is the crossing of the pair itself; the others are counted for the candidates that remove some of it.
            let now = crossings_ortho(&pa, &oa, &pb, &ob, own);
            if now > own {
                return screened < BUDGET;
            }
            let count = total(&pa, &pb, [&sa, &sb], now, base);
            if count < base {
                found.push((count, pa.clone(), pb.clone()));
            }
            screened < BUDGET
        });
        if !more {
            break 'sizes;
        }
    }
    // Fewest crossings first; the order of discovery breaks ties (the sort is stable).
    if found.is_empty() {
        return None;
    }
    found.stable_sort_by_key(|f| f.0);
    let sum = |x: &[usize; 6], y: &[usize; 6]| -> [usize; 6] {
        let mut s = [0; 6];
        for k in 0..6 {
            s[k] = x[k] + y[k];
        }
        s
    };
    for (_, pa, pb) in found.into_iter().take(CHECKED) {
        if !keeps_stubs(&ea.points, &pa) || !keeps_stubs(&eb.points, &pb) {
            continue;
        }
        let (pa, pb) = (simplified(pa), simplified(pb));
        // Conflicts of the two routes depend on the nodes and on the routes near them only: a drawing of those.
        let reach: [&[Point]; 4] = [&ea.points, &eb.points, &pa, &pb];
        // The boxes of the segments of the old and the new routes; a route is near when a segment of it lies within `REACH`.
        let boxes: Vec<(f64, f64, f64, f64)> =
            reach.iter().flat_map(|p| p.windows(2).map(bbox)).collect();
        let near_edges: Vec<&DrawEdge> = others
            .iter()
            .copied()
            .filter(|e| {
                e.points.windows(2).any(|w| {
                    let o = bbox(w);
                    boxes.iter().any(|b| {
                        o.0 <= b.2 + REACH
                            && o.2 >= b.0 - REACH
                            && o.1 <= b.3 + REACH
                            && o.3 >= b.1 - REACH
                    })
                })
            })
            .collect();
        let ends: BTreeSet<&str> = [ea, eb]
            .into_iter()
            .chain(near_edges.iter().copied())
            .flat_map(|e| [e.source.as_str(), e.target.as_str()])
            .collect();
        let reach_boxes: Vec<(f64, f64, f64, f64)> = reach.iter().map(|p| bbox(p)).collect();
        let sub = Drawing {
            // Every container (a parent must be there), the ends of the routes and the leaves they can reach.
            nodes: drawing
                .nodes
                .iter()
                .filter(|n| {
                    n.container
                        || ends.contains(n.id.as_str())
                        || reach_boxes.iter().any(|b| {
                            n.x <= b.2 + REACH
                                && n.x + n.width >= b.0 - REACH
                                && n.y <= b.3 + REACH
                                && n.y + n.height >= b.1 - REACH
                        })
                })
                .cloned()
                .collect(),
            edges: [ea, eb]
                .into_iter()
                .chain(near_edges.iter().copied())
                .cloned()
                .collect(),
            track_spacing: drawing.track_spacing,
            buses: drawing.buses.clone(),
        };
        let Some(([ba, bb], [na, nb])) = conflicts_replaced(&sub, [&ea.id, &eb.id], [&pa, &pb])
        else {
            continue;
        };
        let was = sum(&ba, &bb);
        let now = sum(&na, &nb);
        // Crossings strictly fewer, every other conflict not more.
        if now[3] < was[3] && (0..6).all(|k| k == 3 || now[k] <= was[k]) {
            return Some((pa, pb));
        }
    }
    None
}
