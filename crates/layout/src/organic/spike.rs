//! Provisional spike (ADR 0056, `organicMethod`): two placements of a fresh organic area that plan the room before the
//! repair. Pure and deterministic: fixed index order everywhere, no `f64` transcendental calls, no `usize` products that
//! can overflow.
//!
//! - `reserved`: after the default stress and force continuation, sweeps of a batch push along the normal of every box
//!   that a straight edge crosses (`edge_push`) alternate with the separation of overlapping boxes, until no chord hits a
//!   box or `RESERVE_SWEEPS` are used.
//! - `constructive`: no simulation. (1) coarse picture by pivot MDS on hop distances from farthest-point pivots (Brandes
//!   and Pich, "Eigensolver methods for progressive multidimensional scaling of large data", GD 2006; Harel and Koren,
//!   "Graph drawing by high-dimensional embedding", GD 2002, for the pivot idea); (2) communities by label propagation
//!   (Raghavan, Albert and Kumara, 2007) in index order, split along the longer axis of the coarse picture above
//!   `max(12, 2 sqrt n)` members; (3) each community's boxes on grid cells whose pitch is the largest box of the community
//!   plus the gap, a member going to the free cell nearest its rank position in the coarse picture; (4) the community
//!   rectangles at their coarse centroids, scaled to their size, then separated.

use super::{edge_push, pivot_coordinates, separate_overlaps, sparse_targets, GAP};
use std::collections::{BTreeMap, BTreeSet};

/// The most sweeps of `reserved`.
pub(super) const RESERVE_SWEEPS: usize = 100;

const PUSH_TAIL: f64 = 1.;

/// Sweeps of batch pushes off straight edges, each followed by the separation of overlapping boxes. Returns the sweeps used.
pub(super) fn reserve_sweeps(
    x: &mut [(f64, f64)],
    edges: &[(usize, usize)],
    ends: &[((f64, f64), (f64, f64))],
    extent: &[(f64, f64)],
    fixed: &[bool],
) -> usize {
    let max_extent = extent.iter().map(|&(w, h)| w.max(h)).fold(0., f64::max);
    let mut used = 0;
    for _ in 0..RESERVE_SWEEPS {
        let mut v = vec![(0., 0.); x.len()];
        edge_push(x, &mut v, edges, ends, extent, fixed, max_extent);
        // A push below one unit is the geometric tail of a box that nearly clears its edge: not worth a sweep.
        if v.iter()
            .all(|d| d.0.abs() < PUSH_TAIL && d.1.abs() < PUSH_TAIL)
        {
            break;
        }
        used += 1;
        for (p, d) in x.iter_mut().zip(&v) {
            p.0 += d.0;
            p.1 += d.1;
        }
        separate_overlaps(x, extent, fixed);
    }
    used
}

/// The communities by label propagation: every node starts with its own label and takes, in index order, the most frequent
/// label among its neighbours (the smallest on a tie), at most 10 rounds. Groups ordered by their smallest member.
fn communities(n: usize, adjacent: &[Vec<usize>]) -> Vec<Vec<usize>> {
    let mut label: Vec<usize> = (0..n).collect();
    for _ in 0..10 {
        let mut changed = false;
        for i in 0..n {
            let mut count: BTreeMap<usize, usize> = BTreeMap::new();
            for &j in &adjacent[i] {
                *count.entry(label[j]).or_insert(0) += 1;
            }
            let best =
                count
                    .iter()
                    .fold(None, |best: Option<(usize, usize)>, (&l, &c)| match best {
                        Some((_, bc)) if bc >= c => best,
                        _ => Some((l, c)),
                    });
            if let Some((l, _)) = best {
                if l != label[i] {
                    label[i] = l;
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
    let mut groups: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for i in 0..n {
        groups.entry(label[i]).or_default().push(i);
    }
    let mut groups: Vec<Vec<usize>> = groups.into_values().collect();
    groups.sort_by_key(|g| g[0]);
    groups
}

/// Splits a group above `cap` members at the median of the longer axis of its coarse coordinates, recursively.
fn split(group: Vec<usize>, coords: &[(f64, f64)], cap: usize, out: &mut Vec<Vec<usize>>) {
    if group.len() <= cap {
        out.push(group);
        return;
    }
    let span = |f: fn(&(f64, f64)) -> f64| {
        let lo = group
            .iter()
            .map(|&i| f(&coords[i]))
            .fold(f64::MAX, f64::min);
        let hi = group
            .iter()
            .map(|&i| f(&coords[i]))
            .fold(f64::MIN, f64::max);
        hi - lo
    };
    let by_x = span(|c| c.0) >= span(|c| c.1);
    let mut sorted = group;
    sorted.sort_by(|&a, &b| {
        let (ka, kb) = if by_x {
            (coords[a].0, coords[b].0)
        } else {
            (coords[a].1, coords[b].1)
        };
        ka.total_cmp(&kb).then(a.cmp(&b))
    });
    let upper = sorted.split_off(sorted.len() / 2);
    split(sorted, coords, cap, out);
    split(upper, coords, cap, out);
}

/// The coarse coordinates of a group as shares of the grid, one scale for both axes (the picture keeps its proportions).
fn uniform_shares(c: &[(f64, f64)], cols: usize, rows: usize) -> (Vec<f64>, Vec<f64>) {
    let (lo, hi) = c.iter().fold(
        ((f64::MAX, f64::MAX), (f64::MIN, f64::MIN)),
        |(lo, hi), p| {
            (
                (lo.0.min(p.0), lo.1.min(p.1)),
                (hi.0.max(p.0), hi.1.max(p.1)),
            )
        },
    );
    let (sx, sy) = ((hi.0 - lo.0).max(1e-9), (hi.1 - lo.1).max(1e-9));
    let scale = (cols as f64 / sx).min(rows as f64 / sy);
    let (mx, my) = ((lo.0 + hi.0) / 2., (lo.1 + hi.1) / 2.);
    (
        c.iter()
            .map(|p| ((p.0 - mx) * scale + cols as f64 / 2.) / cols as f64)
            .collect(),
        c.iter()
            .map(|p| ((p.1 - my) * scale + rows as f64 / 2.) / rows as f64)
            .collect(),
    )
}

/// The centres of the boxes `extent` of an area with the links `links`, placed without simulation.
pub(super) fn constructive_positions(
    ids: &[String],
    links: &BTreeSet<(String, String)>,
    extent: &[(f64, f64)],
) -> Vec<(f64, f64)> {
    let n = ids.len();
    if n == 1 {
        return vec![(0., 0.)];
    }
    let index: BTreeMap<&str, usize> = ids
        .iter()
        .enumerate()
        .map(|(i, id)| (id.as_str(), i))
        .collect();
    let mut adjacent = vec![Vec::new(); n];
    for (a, b) in links {
        let (i, j) = (index[a.as_str()], index[b.as_str()]);
        if i != j {
            adjacent[i].push(j);
            adjacent[j].push(i);
        }
    }
    let targets = sparse_targets(ids, links);
    let coords = pivot_coordinates(n, &targets.pivots, |i, q| targets.pivot_dist[q][i]);
    // Communities, then the oversized ones split along the coarse picture.
    let cap = 12usize.max((2. * (n as f64).sqrt()).ceil() as usize);
    let mut groups = Vec::new();
    for group in communities(n, &adjacent) {
        split(group, &coords, cap, &mut groups);
    }
    groups.sort_by_key(|g| g[0]);
    // Each group on its own grid; positions relative to the group's centre.
    let mut local = vec![(0., 0.); n];
    let mut boxes: Vec<(f64, f64)> = Vec::with_capacity(groups.len());
    for group in &groups {
        let m = group.len();
        let cell_w = group.iter().map(|&i| extent[i].0).fold(0., f64::max) + GAP;
        let cell_h = group.iter().map(|&i| extent[i].1).fold(0., f64::max) + GAP;
        let cols = (m as f64).sqrt().ceil() as usize;
        let rows = m.div_ceil(cols);
        let (fx, fy) = uniform_shares(
            &group.iter().map(|&i| coords[i]).collect::<Vec<_>>(),
            cols,
            rows,
        );
        let mut taken = vec![false; cols * rows];
        // Members nearest the middle of the group's picture choose first, so that the rim takes what is left.
        let mut order: Vec<usize> = (0..m).collect();
        let off = |k: usize| (fx[k] - 0.5).abs() + (fy[k] - 0.5).abs();
        order.sort_by(|&a, &b| off(a).total_cmp(&off(b)).then(a.cmp(&b)));
        for k in order {
            let (tx, ty) = (fx[k] * cols as f64, fy[k] * rows as f64);
            let mut best: Option<(f64, usize)> = None;
            for cell in 0..cols * rows {
                if taken[cell] {
                    continue;
                }
                let (cx, cy) = ((cell % cols) as f64 + 0.5, (cell / cols) as f64 + 0.5);
                let d = (cx - tx) * (cx - tx) + (cy - ty) * (cy - ty);
                if best.is_none_or(|(bd, _)| d < bd) {
                    best = Some((d, cell));
                }
            }
            let cell = best.map_or(0, |b| b.1);
            taken[cell] = true;
            local[group[k]] = (
                ((cell % cols) as f64 + 0.5 - cols as f64 / 2.) * cell_w,
                ((cell / cols) as f64 + 0.5 - rows as f64 / 2.) * cell_h,
            );
        }
        boxes.push((cols as f64 * cell_w, rows as f64 * cell_h));
    }
    // The group rectangles at their coarse centroids, scaled by area (see below).
    let g = groups.len();
    let mut centre: Vec<(f64, f64)> = groups
        .iter()
        .map(|grp| {
            let (sx, sy) = grp
                .iter()
                .fold((0., 0.), |(a, b), &i| (a + coords[i].0, b + coords[i].1));
            (sx / grp.len() as f64, sy / grp.len() as f64)
        })
        .collect();
    if g > 1 {
        // Area first: the scale gives the bounding box of the centroids twice the area of the group rectangles, so the
        // separation has little to move; a degenerate (collinear) picture is taken as a square a tenth of its length wide.
        let (lo, hi) = centre.iter().fold(
            ((f64::MAX, f64::MAX), (f64::MIN, f64::MIN)),
            |(lo, hi), c| {
                (
                    (lo.0.min(c.0), lo.1.min(c.1)),
                    (hi.0.max(c.0), hi.1.max(c.1)),
                )
            },
        );
        let (bw, bh) = (hi.0 - lo.0, hi.1 - lo.1);
        let longest = bw.max(bh);
        let wanted: f64 = 2. * boxes.iter().map(|b| b.0 * b.1).sum::<f64>();
        let scale = if longest > 1e-9 {
            (wanted / (bw * bh).max(0.01 * longest * longest)).sqrt()
        } else {
            1.
        };
        for c in centre.iter_mut() {
            *c = (c.0 * scale, c.1 * scale);
        }
        let none = vec![false; g];
        for _ in 0..30 {
            let before = centre.clone();
            separate_overlaps(&mut centre, &boxes, &none);
            if before == centre {
                break;
            }
        }
    } else {
        centre[0] = (0., 0.);
    }
    let mut x = vec![(0., 0.); n];
    for (gi, group) in groups.iter().enumerate() {
        for &i in group {
            x[i] = (centre[gi].0 + local[i].0, centre[gi].1 + local[i].1);
        }
    }
    x
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ring(n: usize) -> (Vec<String>, BTreeSet<(String, String)>) {
        let ids: Vec<String> = (0..n).map(|i| format!("n{i:03}")).collect();
        let links = (0..n)
            .map(|i| (ids[i].clone(), ids[(i + 1) % n].clone()))
            .collect();
        (ids, links)
    }

    #[test]
    fn constructive_places_boxes_apart_and_the_same_way_twice() {
        for n in [1, 2, 7, 40, 120] {
            let (ids, links) = ring(n);
            let extent = vec![(180., 54.); n];
            let x = constructive_positions(&ids, &links, &extent);
            assert_eq!(x, constructive_positions(&ids, &links, &extent));
            for i in 0..n {
                for j in i + 1..n {
                    let apart = (x[i].0 - x[j].0).abs() >= 180. || (x[i].1 - x[j].1).abs() >= 54.;
                    assert!(apart, "n={n}: {i} and {j} overlap");
                }
            }
        }
    }

    #[test]
    fn communities_keep_two_separate_cliques_apart() {
        let mut adjacent = vec![Vec::new(); 8];
        let mut link = |a: usize, b: usize| {
            adjacent[a].push(b);
            adjacent[b].push(a);
        };
        for a in 0..4 {
            for b in a + 1..4 {
                link(a, b);
                link(a + 4, b + 4);
            }
        }
        assert_eq!(
            communities(8, &adjacent),
            vec![vec![0, 1, 2, 3], vec![4, 5, 6, 7]]
        );
    }
}
