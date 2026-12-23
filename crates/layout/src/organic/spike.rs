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
use arqlet_model::StableSort;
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
    groups.stable_sort_by_key(|g| g[0]);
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
    sorted.stable_sort_by(|&a, &b| {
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

/// The rounds of pairwise separation of the group rectangles.
const GROUP_ROUNDS: usize = 30;

/// Whether two of the rectangles (centres and extents) overlap by more than rounding: a sweep over the left edges.
fn rects_overlap(centre: &[(f64, f64)], boxes: &[(f64, f64)]) -> bool {
    let mut order: Vec<usize> = (0..centre.len()).collect();
    let left = |i: usize| centre[i].0 - boxes[i].0 / 2.;
    order.stable_sort_by(|&a, &b| left(a).total_cmp(&left(b)).then(a.cmp(&b)));
    for (k, &i) in order.iter().enumerate() {
        let right = centre[i].0 + boxes[i].0 / 2.;
        for &j in &order[k + 1..] {
            if left(j) >= right - 1e-6 {
                break;
            }
            let (dy, hy) = (
                (centre[i].1 - centre[j].1).abs(),
                (boxes[i].1 + boxes[j].1) / 2.,
            );
            if dy < hy - 1e-6 {
                return true;
            }
        }
    }
    false
}

/// Guaranteed fallback: the rectangles on shelves (rows) in the order of their centres (top to bottom, then left to right),
/// `GAP` apart, each row as wide as about the square root of twice the total area. Disjoint by construction.
fn shelf_pack(centre: &mut [(f64, f64)], boxes: &[(f64, f64)]) {
    let mut order: Vec<usize> = (0..centre.len()).collect();
    order.stable_sort_by(|&a, &b| {
        centre[a]
            .1
            .total_cmp(&centre[b].1)
            .then(centre[a].0.total_cmp(&centre[b].0))
            .then(a.cmp(&b))
    });
    let area: f64 = boxes.iter().map(|b| b.0 * b.1).sum();
    let widest = boxes.iter().map(|b| b.0).fold(0., f64::max);
    let row_width = (2. * area).sqrt().max(widest);
    let (mut x, mut y, mut row_height) = (0., 0., 0f64);
    for i in order {
        if x > 0. && x + boxes[i].0 > row_width {
            x = 0.;
            y += row_height + GAP;
            row_height = 0.;
        }
        centre[i] = (x + boxes[i].0 / 2., y + boxes[i].1 / 2.);
        x += boxes[i].0 + GAP;
        row_height = row_height.max(boxes[i].1);
    }
}

/// The group rectangles apart: `rounds` of pairwise separation, then the shelf packing when any two still overlap.
fn place_groups(centre: &mut [(f64, f64)], boxes: &[(f64, f64)], rounds: usize) {
    let none = vec![false; centre.len()];
    for _ in 0..rounds {
        let before = centre.to_vec();
        separate_overlaps(centre, boxes, &none);
        if before == centre {
            break;
        }
    }
    if rects_overlap(centre, boxes) {
        shelf_pack(centre, boxes);
    }
}

/// Fewer bends (ADR 0056, step 3): the cells of a group improved by moves and swaps, in index order, while the cost falls.
/// An edge between two members costs the Manhattan distance of their cells, and 1.5 more when the cells share neither
/// a row nor a column (an orthogonal route between them bends); a link to a node of another group costs the distance to
/// a point just outside the grid in that node's direction (its coarse position relative to the group's), so the member
/// stays on the side where its link leaves. At most `STRAIGHTEN_PASSES` passes.
const STRAIGHTEN_PASSES: usize = 8;

/// A member tries the cells within this Chebyshev distance of its own: the work of a group is at most
/// `STRAIGHTEN_PASSES * members * 49 * degree`, whatever the size of the group.
const STRAIGHTEN_REACH: usize = 3;

#[allow(clippy::too_many_arguments)]
fn straighten(
    group: &[usize],
    adjacent: &[Vec<usize>],
    coords: &[(f64, f64)],
    gid: &[usize],
    gi: usize,
    cols: usize,
    rows: usize,
    cell_of: &mut [usize],
) {
    let m = group.len();
    if m < 2 {
        return;
    }
    let slot: BTreeMap<usize, usize> = group.iter().enumerate().map(|(k, &i)| (i, k)).collect();
    let centre = {
        let (sx, sy) = group
            .iter()
            .fold((0., 0.), |(a, b), &i| (a + coords[i].0, b + coords[i].1));
        (sx / m as f64, sy / m as f64)
    };
    let reach = cols.max(rows) as f64;
    // Per member: the other members it links to, and the outside points of its other links.
    let mut inner: Vec<Vec<usize>> = vec![Vec::new(); m];
    let mut outer: Vec<Vec<(f64, f64)>> = vec![Vec::new(); m];
    for (k, &i) in group.iter().enumerate() {
        for &j in &adjacent[i] {
            if gid[j] == gi {
                inner[k].push(slot[&j]);
            } else {
                let (dx, dy) = (coords[j].0 - centre.0, coords[j].1 - centre.1);
                let len = (dx * dx + dy * dy).sqrt().max(1e-9);
                outer[k].push((
                    cols as f64 / 2. + dx / len * reach,
                    rows as f64 / 2. + dy / len * reach,
                ));
            }
        }
    }
    let xy = |c: usize| ((c % cols) as f64 + 0.5, (c / cols) as f64 + 0.5);
    let pair = |a: usize, b: usize| {
        let (p, q) = (xy(a), xy(b));
        let bend = if a % cols != b % cols && a / cols != b / cols {
            1.5
        } else {
            0.
        };
        (p.0 - q.0).abs() + (p.1 - q.1).abs() + bend
    };
    // The cost of member k in cell c, the member `skip` (the swap partner) taken to be in cell `at`.
    let cost = |cell_of: &[usize], k: usize, c: usize, skip: usize, at: usize| -> f64 {
        let mut sum = 0.;
        for &o in &inner[k] {
            if o != k {
                sum += pair(c, if o == skip { at } else { cell_of[o] });
            }
        }
        let p = xy(c);
        for &(ox, oy) in &outer[k] {
            sum += (p.0 - ox).abs() + (p.1 - oy).abs();
        }
        sum
    };
    let mut occupant = vec![usize::MAX; cols * rows];
    for (k, &c) in cell_of.iter().enumerate() {
        occupant[c] = k;
    }
    for _ in 0..STRAIGHTEN_PASSES {
        let mut moved = false;
        for k in 0..m {
            let here = cell_of[k];
            let mut best = (-1e-9, here);
            for c in 0..cols * rows {
                if c == here
                    || (c % cols).abs_diff(here % cols) > STRAIGHTEN_REACH
                    || (c / cols).abs_diff(here / cols) > STRAIGHTEN_REACH
                {
                    continue;
                }
                let k2 = occupant[c];
                let delta = if k2 == usize::MAX {
                    cost(cell_of, k, c, usize::MAX, 0) - cost(cell_of, k, here, usize::MAX, 0)
                } else {
                    cost(cell_of, k, c, k2, here) + cost(cell_of, k2, here, k, c)
                        - cost(cell_of, k, here, k2, c)
                        - cost(cell_of, k2, c, k, here)
                };
                if delta < best.0 {
                    best = (delta, c);
                }
            }
            if best.1 != here {
                let c = best.1;
                let k2 = occupant[c];
                cell_of[k] = c;
                occupant[c] = k;
                occupant[here] = k2;
                if k2 != usize::MAX {
                    cell_of[k2] = here;
                }
                moved = true;
            }
        }
        if !moved {
            break;
        }
    }
}

/// Component packing (ADR 0056, step 1): the rectangles of the connected components on shelves, `GAP` apart, the tallest
/// first (rank space: every offset is fixed before any box is placed, and no box is moved afterwards). A row is as wide as
/// about the square root of `PACK_SLACK` times the total area, and at least as wide as the widest rectangle. Returns the
/// top-left corner of each rectangle.
const PACK_SLACK: f64 = 1.4;

fn pack_components(rect: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let mut order: Vec<usize> = (0..rect.len()).collect();
    order.stable_sort_by(|&a, &b| {
        rect[b]
            .1
            .total_cmp(&rect[a].1)
            .then(rect[b].0.total_cmp(&rect[a].0))
            .then(a.cmp(&b))
    });
    let area: f64 = rect.iter().map(|r| (r.0 + GAP) * (r.1 + GAP)).sum();
    let widest = rect.iter().map(|r| r.0).fold(0., f64::max);
    let row_width = (PACK_SLACK * area).sqrt().max(widest);
    let mut corner = vec![(0., 0.); rect.len()];
    let (mut x, mut y, mut row_height) = (0., 0., 0f64);
    for i in order {
        if x > 0. && x + rect[i].0 > row_width {
            x = 0.;
            y += row_height + GAP;
            row_height = 0.;
        }
        corner[i] = (x, y);
        x += rect[i].0 + GAP;
        row_height = row_height.max(rect[i].1);
    }
    corner
}

/// The centres of the boxes `extent` of an area with the links `links`, placed without simulation. An area of several
/// connected components has each component placed on its own and the component rectangles packed (`pack_components`);
/// one component is placed as a whole.
#[cfg(test)]
pub(super) fn constructive_positions(
    ids: &[String],
    links: &BTreeSet<(String, String)>,
    extent: &[(f64, f64)],
) -> Vec<(f64, f64)> {
    constructive_cells(ids, links, extent).0
}

/// A cell of the grid of a group: the group (unique in the area), the row and the column in it.
pub(super) type Cell = [u32; 3];

/// As `constructive_positions`, and the cell of every box (ADR 0056, #398: the ports take the sides that face along the grid).
pub(super) fn constructive_cells(
    ids: &[String],
    links: &BTreeSet<(String, String)>,
    extent: &[(f64, f64)],
) -> (Vec<(f64, f64)>, Vec<Cell>) {
    let n = ids.len();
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
    // Components in order of their smallest member (breadth-first from the lowest unvisited index).
    let mut comp = vec![usize::MAX; n];
    let mut members: Vec<Vec<usize>> = Vec::new();
    for start in 0..n {
        if comp[start] != usize::MAX {
            continue;
        }
        let c = members.len();
        comp[start] = c;
        let mut list = vec![start];
        let mut at = 0;
        while at < list.len() {
            let i = list[at];
            at += 1;
            for &j in &adjacent[i] {
                if comp[j] == usize::MAX {
                    comp[j] = c;
                    list.push(j);
                }
            }
        }
        list.sort_unstable();
        members.push(list);
    }
    if members.len() <= 1 {
        return constructive_connected(ids, links, extent);
    }
    let mut cells: Vec<Cell> = vec![[0; 3]; n];
    let mut next_group = 0u32;
    let mut sub_links: Vec<BTreeSet<(String, String)>> = vec![BTreeSet::new(); members.len()];
    for (a, b) in links {
        let c = comp[index[a.as_str()]];
        if comp[index[b.as_str()]] == c {
            sub_links[c].insert((a.clone(), b.clone()));
        }
    }
    let mut local: Vec<Vec<(f64, f64)>> = Vec::with_capacity(members.len());
    let mut rect: Vec<(f64, f64)> = Vec::with_capacity(members.len());
    let mut origin: Vec<(f64, f64)> = Vec::with_capacity(members.len());
    for (c, list) in members.iter().enumerate() {
        let sub_ids: Vec<String> = list.iter().map(|&i| ids[i].clone()).collect();
        let sub_extent: Vec<(f64, f64)> = list.iter().map(|&i| extent[i]).collect();
        let (pos, sub_cells) = if list.len() == 1 {
            (vec![(0., 0.)], vec![[0; 3]])
        } else {
            constructive_connected(&sub_ids, &sub_links[c], &sub_extent)
        };
        let groups_here = sub_cells.iter().map(|c| c[0]).max().map_or(0, |g| g + 1);
        for (k, &i) in list.iter().enumerate() {
            cells[i] = [
                sub_cells[k][0] + next_group,
                sub_cells[k][1],
                sub_cells[k][2],
            ];
        }
        next_group += groups_here;
        let (mut lo, mut hi) = ((f64::MAX, f64::MAX), (f64::MIN, f64::MIN));
        for (p, e) in pos.iter().zip(&sub_extent) {
            lo = (lo.0.min(p.0 - e.0 / 2.), lo.1.min(p.1 - e.1 / 2.));
            hi = (hi.0.max(p.0 + e.0 / 2.), hi.1.max(p.1 + e.1 / 2.));
        }
        rect.push((hi.0 - lo.0, hi.1 - lo.1));
        origin.push(lo);
        local.push(pos);
    }
    let corner = pack_components(&rect);
    let mut x = vec![(0., 0.); n];
    for (c, list) in members.iter().enumerate() {
        for (k, &i) in list.iter().enumerate() {
            x[i] = (
                corner[c].0 + local[c][k].0 - origin[c].0,
                corner[c].1 + local[c][k].1 - origin[c].1,
            );
        }
    }
    (x, cells)
}

/// Step 2 (fewer bends): from this many links per node (percent, distinct pairs) the channels between the cells of the grid
/// are `DENSE_CHANNEL` times the gap. Fitted on the five dense inputs of the corpus together with the port sides that face
/// along the grid (`ports::grid_sides`): 1.5 gave 23,116 bends at 6.3 to 6.7 area per node box, 2.0 gives 24,086 at 7.4 to
/// 7.9 and brings one more input (d1000) below the default's bends (benchmarks/results/organic-pack-bends-398-20261219.md).
const DENSE_CHANNEL_LINKS_PERCENT: usize = 150;
const DENSE_CHANNEL: f64 = 2.0;

/// One connected area placed as a whole (see `constructive_positions`).
fn constructive_connected(
    ids: &[String],
    links: &BTreeSet<(String, String)>,
    extent: &[(f64, f64)],
) -> (Vec<(f64, f64)>, Vec<Cell>) {
    let n = ids.len();
    if n == 1 {
        return (vec![(0., 0.)], vec![[0; 3]]);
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
    groups.stable_sort_by_key(|g| g[0]);
    let mut gid = vec![0usize; n];
    for (gi, group) in groups.iter().enumerate() {
        for &i in group {
            gid[i] = gi;
        }
    }
    // Channels between the grid cells: wider in a dense area, where the routes would else detour around the boxes (ADR 0056,
    // step 2). The links are distinct pairs, as in `auto_dense`.
    let pairs: usize = adjacent
        .iter()
        .map(|a| a.iter().collect::<BTreeSet<_>>().len())
        .sum::<usize>()
        / 2;
    let channel = if pairs * 100 >= n * DENSE_CHANNEL_LINKS_PERCENT {
        GAP * DENSE_CHANNEL
    } else {
        GAP
    };
    // Each group on its own grid; positions relative to the group's centre.
    let mut local = vec![(0., 0.); n];
    let mut cells: Vec<Cell> = vec![[0; 3]; n];
    let mut boxes: Vec<(f64, f64)> = Vec::with_capacity(groups.len());
    for (gi, group) in groups.iter().enumerate() {
        let m = group.len();
        let cell_w = group.iter().map(|&i| extent[i].0).fold(0., f64::max) + channel;
        let cell_h = group.iter().map(|&i| extent[i].1).fold(0., f64::max) + channel;
        let cols = (m as f64).sqrt().ceil() as usize;
        let rows = m.div_ceil(cols);
        let (fx, fy) = uniform_shares(
            &group.iter().map(|&i| coords[i]).collect::<Vec<_>>(),
            cols,
            rows,
        );
        let mut taken = vec![false; cols * rows];
        let mut cell_of = vec![0usize; m];
        // Members nearest the middle of the group's picture choose first, so that the rim takes what is left.
        let mut order: Vec<usize> = (0..m).collect();
        let off = |k: usize| (fx[k] - 0.5).abs() + (fy[k] - 0.5).abs();
        order.stable_sort_by(|&a, &b| off(a).total_cmp(&off(b)).then(a.cmp(&b)));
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
            cell_of[k] = cell;
        }
        straighten(
            group,
            &adjacent,
            &coords,
            &gid,
            gi,
            cols,
            rows,
            &mut cell_of,
        );
        for (k, &cell) in cell_of.iter().enumerate() {
            cells[group[k]] = [gi as u32, (cell / cols) as u32, (cell % cols) as u32];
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
        place_groups(&mut centre, &boxes, GROUP_ROUNDS);
    } else {
        centre[0] = (0., 0.);
    }
    let mut x = vec![(0., 0.); n];
    for (gi, group) in groups.iter().enumerate() {
        for &i in group {
            x[i] = (centre[gi].0 + local[i].0, centre[gi].1 + local[i].1);
        }
    }
    (x, cells)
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
    fn auto_takes_dense_areas_of_a_hundred_children_and_no_others() {
        let links = |n: usize, m: usize| -> BTreeSet<(String, String)> {
            (0..m)
                .map(|i| {
                    // Circulant offsets 1 and 37 (a ring with crossing chords): not planar, so that the planar test of `auto` does not apply.
                    let offset = [1, 37, 13, 29][i / n % 4];
                    (
                        format!("a{:04}", i % n),
                        format!("a{:04}", (i % n + offset) % n),
                    )
                })
                .collect()
        };
        assert!(!super::super::links_are_planar(&links(100, 150)));
        assert!(super::super::auto_dense(100, &links(100, 150)));
        assert!(!super::super::auto_dense(100, &links(100, 149)));
        assert!(!super::super::auto_dense(99, &links(99, 400)));
        // Loops are not links: a ring of 100 written in both directions has 100 distinct pairs and one component.
        let (_, ring_links) = ring(100);
        let both: BTreeSet<(String, String)> = ring_links
            .iter()
            .flat_map(|(a, b)| [(a.clone(), b.clone()), (b.clone(), a.clone())])
            .collect();
        assert!(!super::super::auto_dense(100, &both));
    }

    #[test]
    fn components_are_packed_apart_in_a_bounded_area() {
        // 40 chains of 3 and 30 isolated nodes, boxes of two sizes; the same answer twice.
        let n = 150;
        let ids: Vec<String> = (0..n).map(|i| format!("n{i:03}")).collect();
        let mut links = BTreeSet::new();
        for c in 0..40 {
            for k in 0..2 {
                links.insert((ids[3 * c + k].clone(), ids[3 * c + k + 1].clone()));
            }
        }
        let extent: Vec<(f64, f64)> = (0..n)
            .map(|i| if i % 5 == 0 { (240., 72.) } else { (180., 54.) })
            .collect();
        let x = constructive_positions(&ids, &links, &extent);
        assert_eq!(x, constructive_positions(&ids, &links, &extent));
        no_overlap(&x, &extent, 0.);
        let (mut lo, mut hi) = ((f64::MAX, f64::MAX), (f64::MIN, f64::MIN));
        for (p, e) in x.iter().zip(&extent) {
            lo = (lo.0.min(p.0 - e.0 / 2.), lo.1.min(p.1 - e.1 / 2.));
            hi = (hi.0.max(p.0 + e.0 / 2.), hi.1.max(p.1 + e.1 / 2.));
        }
        let boxes: f64 = extent.iter().map(|e| e.0 * e.1).sum();
        let area = (hi.0 - lo.0) * (hi.1 - lo.1) / boxes;
        assert!(area < 4., "area per node box {area}");
    }

    #[test]
    fn a_dense_component_has_wider_channels_than_a_sparse_one() {
        // The least gap between two boxes that overlap in y (the same row of the grid).
        let row_gap = |x: &[(f64, f64)], e: (f64, f64)| {
            let mut least = f64::MAX;
            for i in 0..x.len() {
                for j in 0..x.len() {
                    if i != j && (x[i].1 - x[j].1).abs() < 1. && x[j].0 > x[i].0 {
                        least = least.min(x[j].0 - x[i].0 - e.0);
                    }
                }
            }
            least
        };
        let n = 30;
        let ids: Vec<String> = (0..n).map(|i| format!("n{i:03}")).collect();
        let extent = vec![(180., 54.); n];
        let sparse = (0..n - 1)
            .map(|i| (ids[i].clone(), ids[i + 1].clone()))
            .collect();
        let dense = (0..n)
            .flat_map(|i| [1, 2, 5].map(|d| (i, (i + d) % n)))
            .map(|(i, j)| (ids[i].clone(), ids[j].clone()))
            .collect();
        let s = row_gap(&constructive_positions(&ids, &sparse, &extent), (180., 54.));
        let d = row_gap(&constructive_positions(&ids, &dense, &extent), (180., 54.));
        assert!((s - GAP).abs() < 1e-6, "{s}");
        assert!((d - DENSE_CHANNEL * GAP).abs() < 1e-6, "{d}");
    }

    #[test]
    fn a_very_wide_and_a_very_tall_component_are_packed_apart() {
        let mut rect = vec![(3000., 60.), (60., 3000.)];
        rect.extend(std::iter::repeat((180., 54.)).take(20));
        let corner = pack_components(&rect);
        for i in 0..rect.len() {
            for j in i + 1..rect.len() {
                let apart = corner[i].0 + rect[i].0 <= corner[j].0
                    || corner[j].0 + rect[j].0 <= corner[i].0
                    || corner[i].1 + rect[i].1 <= corner[j].1
                    || corner[j].1 + rect[j].1 <= corner[i].1;
                assert!(apart, "{i} and {j} overlap");
            }
        }
        assert_eq!(corner, pack_components(&rect));
    }

    #[test]
    fn auto_takes_areas_in_many_pieces() {
        // `n` children in `k` chains of equal length: `k` components.
        let chains = |n: usize, k: usize| -> BTreeSet<(String, String)> {
            let len = n / k;
            (0..n)
                .filter(|i| (i + 1) % len != 0)
                .map(|i| (format!("n{i:03}"), format!("n{:03}", i + 1)))
                .collect()
        };
        assert!(super::super::auto_dense(100, &chains(100, 50)));
        // The edge of the rule: one component per 10 children.
        assert!(super::super::auto_dense(100, &chains(100, 10)));
        assert!(!super::super::auto_dense(100, &chains(100, 5)));
        assert!(!super::super::auto_dense(100, &chains(100, 1)));
        // Isolated children are components too; fewer than 100 children are never taken.
        assert!(super::super::auto_dense(100, &BTreeSet::new()));
        assert!(!super::super::auto_dense(99, &BTreeSet::new()));
    }

    fn no_overlap(x: &[(f64, f64)], extent: &[(f64, f64)], grid: f64) {
        let snap = |v: f64| {
            if grid > 0. {
                (v / grid).round() * grid
            } else {
                v
            }
        };
        let rect = |i: usize| {
            (
                snap(x[i].0 - extent[i].0 / 2.),
                snap(x[i].1 - extent[i].1 / 2.),
            )
        };
        for i in 0..x.len() {
            for j in i + 1..x.len() {
                let (a, b) = (rect(i), rect(j));
                let apart = a.0 + extent[i].0 <= b.0
                    || b.0 + extent[j].0 <= a.0
                    || a.1 + extent[i].1 <= b.1
                    || b.1 + extent[j].1 <= a.1;
                assert!(apart, "{i} and {j} overlap (grid {grid})");
            }
        }
    }

    /// `groups` cliques of `size` nodes, joined in a chain by one link each, boxes of three sizes.
    fn cliques(
        groups: usize,
        size: usize,
    ) -> (Vec<String>, BTreeSet<(String, String)>, Vec<(f64, f64)>) {
        let n = groups * size;
        let ids: Vec<String> = (0..n).map(|i| format!("n{i:04}")).collect();
        let mut links = BTreeSet::new();
        for g in 0..groups {
            for a in 0..size {
                for b in a + 1..size {
                    links.insert((ids[g * size + a].clone(), ids[g * size + b].clone()));
                }
            }
            if g + 1 < groups {
                links.insert((ids[g * size].clone(), ids[(g + 1) * size].clone()));
            }
        }
        let extent = (0..n)
            .map(|i| [(180., 54.), (96., 40.), (260., 90.)][i % 3])
            .collect();
        (ids, links, extent)
    }

    #[test]
    fn five_to_fifty_groups_are_placed_without_overlap_on_any_grid() {
        for groups in [5, 12, 30, 50] {
            let (ids, links, extent) = cliques(groups, 6);
            let x = constructive_positions(&ids, &links, &extent);
            for grid in [0., 8., 24.] {
                no_overlap(&x, &extent, grid);
            }
        }
    }

    #[test]
    fn the_shelf_pack_is_the_fallback_when_the_rounds_run_out() {
        // All rectangles on one centre and no round of separation: only the fallback can part them.
        let boxes: Vec<(f64, f64)> = (0..40)
            .map(|i| (100. + 7. * (i % 5) as f64, 60. + 11. * (i % 3) as f64))
            .collect();
        let mut centre = vec![(0., 0.); 40];
        place_groups(&mut centre, &boxes, 0);
        assert!(!rects_overlap(&centre, &boxes));
        let mut again = vec![(0., 0.); 40];
        place_groups(&mut again, &boxes, 0);
        assert_eq!(centre, again);
    }

    #[test]
    fn loops_parallel_links_components_and_one_node_are_placed() {
        let ids: Vec<String> = (0..9).map(|i| format!("n{i}")).collect();
        let mut links = BTreeSet::new();
        // A loop, a link and its reverse (parallel in a set of pairs), a path, and isolated nodes n6..n8.
        links.insert((ids[0].clone(), ids[0].clone()));
        links.insert((ids[0].clone(), ids[1].clone()));
        links.insert((ids[1].clone(), ids[0].clone()));
        links.insert((ids[2].clone(), ids[3].clone()));
        links.insert((ids[3].clone(), ids[4].clone()));
        links.insert((ids[4].clone(), ids[5].clone()));
        let extent = vec![(180., 54.); 9];
        let x = constructive_positions(&ids, &links, &extent);
        assert!(x.iter().all(|p| p.0.is_finite() && p.1.is_finite()));
        no_overlap(&x, &extent, 8.);
        let one = constructive_positions(&ids[..1], &BTreeSet::new(), &extent[..1]);
        assert_eq!(one, vec![(0., 0.)]);
        let looped = BTreeSet::from([(ids[0].clone(), ids[0].clone())]);
        assert_eq!(
            constructive_positions(&ids[..1], &looped, &extent[..1]),
            vec![(0., 0.)]
        );
    }

    #[test]
    fn auto_counts_distinct_pairs_not_directions() {
        let n = 100;
        let ring: BTreeSet<(String, String)> = (0..n)
            .flat_map(|i| {
                let (a, b) = (format!("a{i:03}"), format!("a{:03}", (i + 1) % n));
                [(a.clone(), b.clone()), (b, a)]
            })
            .collect();
        // 200 directed pairs, 100 distinct ones: one link per child, not two.
        assert_eq!(ring.len(), 200);
        assert!(!super::super::auto_dense(n, &ring));
    }

    /// Measurement, not a check (`cargo test --profile fast -p arqlet-layout -- --ignored --nocapture bound_at_ten`): the whole
    /// constructive placement of 10,000 nodes with 40,000 links (mean degree 8), and one group of the largest size
    /// (`2 sqrt n` = 200 members) with 20 links per member, the worst case of `straighten`.
    #[test]
    #[ignore]
    fn bound_at_ten_thousand_nodes() {
        let n = 10_000usize;
        let ids: Vec<String> = (0..n).map(|i| format!("n{i:05}")).collect();
        let mut s: u64 = 722;
        let mut next = |m: usize| {
            s = (s * 1103515245 + 12345) % 2147483648;
            ((s * m as u64) / 2147483648) as usize
        };
        let links: BTreeSet<(String, String)> = (0..4 * n)
            .map(|i| {
                let a = i % n;
                (ids[a].clone(), ids[(a + 1 + next(40)) % n].clone())
            })
            .collect();
        let extent = vec![(180., 54.); n];
        let started = std::time::Instant::now();
        let x = constructive_positions(&ids, &links, &extent);
        eprintln!(
            "constructive, 10000 nodes, {} links: {:?}",
            links.len(),
            started.elapsed()
        );
        assert_eq!(x.len(), n);
        let m = 200usize;
        let group: Vec<usize> = (0..m).collect();
        let mut adjacent = vec![Vec::new(); m];
        for i in 0..m {
            for _ in 0..10 {
                let j = next(m);
                if j != i {
                    adjacent[i].push(j);
                    adjacent[j].push(i);
                }
            }
        }
        let coords: Vec<(f64, f64)> = (0..m).map(|i| ((i % 15) as f64, (i / 15) as f64)).collect();
        let gid = vec![0usize; m];
        let mut cell_of: Vec<usize> = (0..m).collect();
        let started = std::time::Instant::now();
        straighten(&group, &adjacent, &coords, &gid, 0, 15, 14, &mut cell_of);
        eprintln!(
            "straighten, one group of {m} with mean degree 20: {:?}",
            started.elapsed()
        );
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
