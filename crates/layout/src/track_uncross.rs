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
use arqlet_scene::metrics::{route_conflicts, route_conflicts_of, DrawEdge, Drawing};
use std::collections::{BTreeMap, BTreeSet, HashMap};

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
    let c = route_conflicts(drawing, id).ok()?;
    Some([
        c.line_node_hits.len() + c.container_traversals.len(),
        c.shared_lines.len(),
        c.hugging.len() + c.container_hugging.len(),
        c.crossings.len() + c.shared_endpoint_crossings.len(),
        c.near_parallel.len(),
        c.bends,
    ])
}

/// The conflicts of two routes in one validation, each as in [`conflicts`].
fn conflicts_pair(drawing: &Drawing, ids: [&str; 2]) -> Option<[[usize; 6]; 2]> {
    let list = route_conflicts_of(drawing, &ids).ok()?;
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
    Some([of(&list[0]), of(&list[1])])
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
    let mut pairs: Vec<(usize, usize)> = Vec::new();
    for (i, &hi) in oa.iter().enumerate().take(oa.len() - 1).skip(1) {
        for (j, &hj) in ob.iter().enumerate().take(ob.len() - 1).skip(1) {
            if hi == hj && (across(&ea.points, i, hi) - across(&eb.points, j, hj)).abs() > EPS {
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
    let mut segments: Vec<([f64; 4], &Point, &Point)> = others
        .iter()
        .flat_map(|e| e.points.windows(2))
        .map(|w| {
            let b = bbox(w);
            ([b.0, b.1, b.2, b.3], &w[0], &w[1])
        })
        .collect();
    // Sorted by the left edge; `right[i]` is the largest right edge up to `i`, so the segments that can meet a box lie in a
    // range found by two binary searches.
    segments.sort_by(|a, b| a.0[0].total_cmp(&b.0[0]));
    let right: Vec<f64> = segments
        .iter()
        .scan(f64::NEG_INFINITY, |m, s| {
            *m = m.max(s.0[2]);
            Some(*m)
        })
        .collect();
    let count_others = |w: &[Point]| -> usize {
        let r = bbox(w);
        let lo = right.partition_point(|&m| m < r.0);
        let hi = segments.partition_point(|s| s.0[0] <= r.2);
        segments[lo..hi.max(lo)]
            .iter()
            .filter(|(b, c, d)| {
                b[0] <= r.2
                    && b[2] >= r.0
                    && b[1] <= r.3
                    && b[3] >= r.1
                    && cross(&w[0], &w[1], c, d)
            })
            .count()
    };
    // The counts of the segments the routes have now; a candidate changes few of them.
    let counts = [&ea.points, &eb.points].map(|p| {
        p.windows(2)
            .map(|w| count_others(w))
            .collect::<Vec<usize>>()
    });
    let mut cache: HashMap<[u64; 4], usize> = HashMap::new();
    let mut total = |p: &[Point], q: &[Point], own_now: usize| {
        let mut n = own_now;
        for (r, route) in [p, q].into_iter().enumerate() {
            let old = if r == 0 { &ea.points } else { &eb.points };
            for (k, w) in route.windows(2).enumerate() {
                if k < counts[r].len()
                    && route.len() == old.len()
                    && w[0] == old[k]
                    && w[1] == old[k + 1]
                {
                    n += counts[r][k];
                    continue;
                }
                let key = [
                    w[0].x.to_bits(),
                    w[0].y.to_bits(),
                    w[1].x.to_bits(),
                    w[1].y.to_bits(),
                ];
                n += *cache.entry(key).or_insert_with(|| count_others(w));
            }
        }
        n
    };
    let own = crossings(&ea.points, &eb.points);
    let base = total(&ea.points, &eb.points, own);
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
    'sizes: for size in 1..=MAX_SWAPS {
        let mut chosen: Vec<(usize, usize)> = Vec::new();
        let more = walk(0, size, &pairs, &mut chosen, &mut |set| {
            screened += 1;
            let (mut pa, mut pb) = (ea.points.clone(), eb.points.clone());
            for &(i, j) in set {
                let h = oa[i];
                let (va, vb) = (across(&ea.points, i, h), across(&eb.points, j, h));
                set_across(&mut pa, i, h, vb);
                set_across(&mut pb, j, h, va);
            }
            // The aim is the crossing of the pair itself; the others are counted for the candidates that remove some of it.
            let now = crossings_upto(&pa, &pb, own);
            if now > own {
                return screened < BUDGET;
            }
            let count = total(&pa, &pb, now);
            if count < base {
                found.push((count, pa, pb));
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
    // The segments' boxes of every route near the pair are looked at per candidate: a route is near when a segment of it
    // lies within `REACH` of a segment of the old or the new routes.
    let near = |old: &[&[Point]], other: &DrawEdge| -> bool {
        let boxes: Vec<(f64, f64, f64, f64)> = old
            .iter()
            .flat_map(|p| p.windows(2).map(|w| bbox(w)))
            .collect();
        other.points.windows(2).any(|w| {
            let o = bbox(w);
            boxes.iter().any(|b| {
                o.0 <= b.2 + REACH && o.2 >= b.0 - REACH && o.1 <= b.3 + REACH && o.3 >= b.1 - REACH
            })
        })
    };
    for (_, pa, pb) in found.into_iter().take(CHECKED) {
        if !keeps_stubs(&ea.points, &pa) || !keeps_stubs(&eb.points, &pb) {
            continue;
        }
        let (pa, pb) = (simplified(pa), simplified(pb));
        // Conflicts of the two routes depend on the nodes and on the routes near them only: a drawing of those.
        let reach: [&[Point]; 4] = [&ea.points, &eb.points, &pa, &pb];
        let near_edges: Vec<&DrawEdge> =
            others.iter().copied().filter(|e| near(&reach, e)).collect();
        let ends: BTreeSet<&str> = [ea, eb]
            .into_iter()
            .chain(near_edges.iter().copied())
            .flat_map(|e| [e.source.as_str(), e.target.as_str()])
            .collect();
        let reach_boxes: Vec<(f64, f64, f64, f64)> = reach.iter().map(|p| bbox(p)).collect();
        let mut sub = Drawing {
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
        let Some([ba, bb]) = conflicts_pair(&sub, [&ea.id, &eb.id]) else {
            continue;
        };
        let was = sum(&ba, &bb);
        sub.edges[0].points = pa.clone();
        sub.edges[1].points = pb.clone();
        let Some([na, nb]) = conflicts_pair(&sub, [&ea.id, &eb.id]) else {
            continue;
        };
        let now = sum(&na, &nb);
        // Crossings strictly fewer, every other conflict not more.
        if now[3] < was[3] && (0..6).all(|k| k == 3 || now[k] <= was[k]) {
            return Some((pa, pb));
        }
    }
    None
}
