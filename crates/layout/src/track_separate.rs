//! Provisional (#1072, `LayoutOptions::separate_tracks`): moves apart the tracks of different routes that run side by side
//! closer than `RUN_GAP` over at least `RUN_LENGTH` (inner segments of orthogonal routes, so that the segments before and
//! after it only get longer or shorter). The track of one route moves away from the other to `RUN_GAP` (the other route's
//! track is tried when that fails). A move is kept when the route has no more crossings (shared-endpoint ones included),
//! line-node hits, shared lines, near-node segments or bends, fewer near-parallel runs (measured with a track distance of
//! `RUN_GAP`) and its segments before and after the track keep their direction and at least `STUB` or their old length.
//! At most `BUDGET` moves are measured.
use crate::track_uncross::{across, conflicts, crossings, orientations, set_across, with_points};
use arqlet_model::{Point, Snapshot};
use arqlet_scene::geom::{dist, EPS};
use arqlet_scene::metrics::{RUN_GAP, RUN_LENGTH};
use std::collections::BTreeSet;

/// The distance the track moves to: a little more than `RUN_GAP`, so that the rounding of the sum cannot leave it short.
const TARGET: f64 = RUN_GAP + 0.1;
/// Segments next to a moved track keep at least this length, or their old length when it was shorter.
const STUB: f64 = 12.;
/// Rounds over all pairs: a move can make another possible.
const ROUNDS: usize = 3;
/// Moves measured at most per call.
const BUDGET: usize = 4000;

/// The length over which the parallel segments `a` and `b` (both horizontal or both vertical) overlap.
fn overlap(a: (&Point, &Point), b: (&Point, &Point), horizontal: bool) -> f64 {
    let range = |s: (&Point, &Point)| {
        let (p, q) = if horizontal {
            (s.0.x, s.1.x)
        } else {
            (s.0.y, s.1.y)
        };
        (p.min(q), p.max(q))
    };
    let (x, y) = (range(a), range(b));
    (x.1.min(y.1) - x.0.max(y.0)).max(0.)
}

/// Whether the segments next to the moved track `i` keep their direction and their length (`STUB` at least, or as before).
fn keeps_neighbours(old: &[Point], new: &[Point], i: usize) -> bool {
    [i - 1, i + 1].into_iter().all(|k| {
        let (a, b) = (&old[k], &old[k + 1]);
        let (c, d) = (&new[k], &new[k + 1]);
        let dot = (b.x - a.x) * (d.x - c.x) + (b.y - a.y) * (d.y - c.y);
        dot > 0. && dist(c, d) >= dist(a, b).min(STUB)
    })
}

/// The crossing points of the route `mover` with every other route (the conflicts of the metric count partners, not points).
fn crossing_points(drawing: &arqlet_scene::metrics::Drawing, mover: usize) -> usize {
    drawing
        .edges
        .iter()
        .enumerate()
        .filter(|&(k, _)| k != mover)
        .map(|(_, e)| crossings(&drawing.edges[mover].points, &e.points))
        .sum()
}

/// Moves tracks apart as the module comment says. Returns the number of moves kept.
pub(crate) fn separate_tracks(snapshot: &mut Snapshot) -> usize {
    // A drawing the scene pulls taut (a routing style) is not the routes as built.
    if snapshot.graph.default_routing.is_some() || !snapshot.graph.container_routing.is_empty() {
        return 0;
    }
    let mut drawing = crate::published_drawing(snapshot);
    drawing.track_spacing = RUN_GAP;
    // The quality gate counts the members of a bus like any other routes: so does this pass.
    drawing.buses.clear();
    let boxes: Vec<(f64, f64, f64, f64)> = drawing
        .edges
        .iter()
        .map(|e| {
            e.points.iter().fold(
                (f64::MAX, f64::MAX, f64::MIN, f64::MIN),
                |(x0, y0, x1, y1), p| (x0.min(p.x), y0.min(p.y), x1.max(p.x), y1.max(p.y)),
            )
        })
        .collect();
    // The pairs of routes whose boxes are within `RUN_GAP` of each other, in the order of the edges.
    let mut pairs: Vec<(usize, usize)> = Vec::new();
    let mut by_x: Vec<usize> = (0..boxes.len()).collect();
    by_x.sort_by(|&a, &b| boxes[a].0.total_cmp(&boxes[b].0).then(a.cmp(&b)));
    for (k, &a) in by_x.iter().enumerate() {
        for &b in &by_x[k + 1..] {
            if boxes[b].0 > boxes[a].2 + RUN_GAP {
                break;
            }
            if boxes[b].1 <= boxes[a].3 + RUN_GAP && boxes[a].1 <= boxes[b].3 + RUN_GAP {
                pairs.push((a.min(b), a.max(b)));
            }
        }
    }
    pairs.sort_unstable();
    let mut measured = 0;
    let mut kept = 0;
    for _ in 0..ROUNDS {
        let mut progress = false;
        for &(a, b) in &pairs {
            if measured >= BUDGET {
                break;
            }
            let (Some(oa), Some(ob)) = (
                orientations(&drawing.edges[a].points),
                orientations(&drawing.edges[b].points),
            ) else {
                continue;
            };
            let runs = near_runs(&drawing.edges[a].points, &drawing.edges[b].points, &oa, &ob);
            for (i, j, horizontal) in runs {
                // The gap may have changed by an earlier move.
                let (va, vb) = (
                    across(&drawing.edges[a].points, i, horizontal),
                    across(&drawing.edges[b].points, j, horizontal),
                );
                let gap = (va - vb).abs();
                if gap < EPS || gap >= RUN_GAP {
                    continue;
                }
                let sign = if va > vb { 1. } else { -1. };
                for (mover, at, other) in [(a, i, vb), (b, j, va)] {
                    let away = if mover == a { sign } else { -sign };
                    let to = other + away * TARGET;
                    let old = drawing.edges[mover].points.clone();
                    let mut new = old.clone();
                    set_across(&mut new, at, horizontal, to);
                    if !keeps_neighbours(&old, &new, at) {
                        continue;
                    }
                    let id = drawing.edges[mover].id.clone();
                    let Some(before) = conflicts(&drawing, &id) else {
                        continue;
                    };
                    measured += 1;
                    let points_before = crossing_points(&drawing, mover);
                    drawing.edges[mover].points = new;
                    let better = crossing_points(&drawing, mover) <= points_before
                        && conflicts(&drawing, &id).is_some_and(|after| {
                            after[..4].iter().zip(&before[..4]).all(|(x, y)| x <= y)
                                && after[4] < before[4]
                                && after[5] <= before[5]
                        });
                    if better {
                        kept += 1;
                        progress = true;
                        break;
                    }
                    drawing.edges[mover].points = old;
                    if measured >= BUDGET {
                        break;
                    }
                }
            }
        }
        if !progress || measured >= BUDGET {
            break;
        }
    }
    if kept == 0 {
        return 0;
    }
    // The shared metric does not see everything the engine reports (a route through the header of a container): with a new
    // conflict of that kind nothing is changed.
    let known: BTreeSet<(String, String)> = crate::labels::route_node_conflicts(snapshot)
        .into_iter()
        .collect();
    let trial = with_points(snapshot, &drawing);
    if crate::labels::route_node_conflicts(&trial)
        .into_iter()
        .any(|c| !known.contains(&c))
    {
        return 0;
    }
    *snapshot = trial;
    kept
}

/// The inner segments (`i` of the first route, `j` of the second, and whether they are horizontal) of two routes that run side
/// by side closer than `RUN_GAP`, not on one line, over at least `RUN_LENGTH`.
fn near_runs(p: &[Point], q: &[Point], op: &[bool], oq: &[bool]) -> Vec<(usize, usize, bool)> {
    let mut runs = Vec::new();
    for i in 1..op.len().saturating_sub(1) {
        for j in 1..oq.len().saturating_sub(1) {
            if op[i] != oq[j] {
                continue;
            }
            let horizontal = op[i];
            let gap = (across(p, i, horizontal) - across(q, j, horizontal)).abs();
            if gap > EPS
                && gap < RUN_GAP
                && overlap((&p[i], &p[i + 1]), (&q[j], &q[j + 1]), horizontal) >= RUN_LENGTH
            {
                runs.push((i, j, horizontal));
            }
        }
    }
    runs
}
