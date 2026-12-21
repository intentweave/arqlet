//! The forces of the organic force refinement as functions over plain arrays, shared by the refinement (`organic`) and the
//! force simulation (`simulation`, ADR 0060). Each adds to the velocities `v` of the nodes at the positions `x`; nothing
//! here moves a node. Provisional.

use crate::spatial::SpatialHash;

/// Springs on the edges toward `distance` (as d3's link force: strength 1 / smaller degree, biased towards the endpoint of
/// smaller degree), on the positions the velocities predict. `alpha` is the temperature (a caller's own strength is a factor
/// of it). With `ends` (one per edge, else empty) the springs take the edges where they end, at those offsets from the
/// centres.
pub(crate) fn link_force(
    x: &[(f64, f64)],
    v: &mut [(f64, f64)],
    edges: &[(usize, usize)],
    ends: &[((f64, f64), (f64, f64))],
    degree: &[usize],
    distance: f64,
    alpha: f64,
) {
    for (k, &(a, b)) in edges.iter().enumerate() {
        let (oa, ob) = ends.get(k).copied().unwrap_or(((0., 0.), (0., 0.)));
        let dx = x[b].0 + ob.0 + v[b].0 - x[a].0 - oa.0 - v[a].0;
        let dy = x[b].1 + ob.1 + v[b].1 - x[a].1 - oa.1 - v[a].1;
        let l = (dx * dx + dy * dy).sqrt();
        if l == 0. {
            continue;
        }
        let strength = 1. / degree[a].min(degree[b]).max(1) as f64;
        let k = (l - distance) / l * alpha * strength;
        let (fx, fy) = (dx * k, dy * k);
        let bias = degree[a] as f64 / (degree[a] + degree[b]) as f64;
        v[b].0 -= fx * bias;
        v[b].1 -= fy * bias;
        v[a].0 += fx * (1. - bias);
        v[a].1 += fy * (1. - bias);
    }
}

/// Collision of the boxes (`extent` is width and height) with the clearance `gap` on the predicted positions: `strength` of
/// the overlap each, along the smaller axis; a fixed node does not move. `max_extent` is the largest side of any box.
pub(crate) fn collide_force(
    x: &[(f64, f64)],
    v: &mut [(f64, f64)],
    extent: &[(f64, f64)],
    fixed: &[bool],
    gap: f64,
    strength: f64,
    max_extent: f64,
) {
    let n = x.len();
    let predicted: Vec<(f64, f64)> = (0..n).map(|i| (x[i].0 + v[i].0, x[i].1 + v[i].1)).collect();
    let spatial = SpatialHash::new(&predicted, (max_extent + gap).max(1.));
    let mut near = Vec::new();
    for i in 0..n {
        // The candidates after `i` within one cell on each axis, in index order (the hash does not change in this pass).
        spatial.neighbors_after(predicted[i], i, &mut near);
        for &j in &near {
            let dx = predicted[j].0 - predicted[i].0;
            let dy = predicted[j].1 - predicted[i].1;
            let ox = (extent[i].0 + extent[j].0) / 2. + gap - dx.abs();
            let oy = (extent[i].1 + extent[j].1) / 2. + gap - dy.abs();
            if ox <= 0. || oy <= 0. {
                continue;
            }
            let (si, sj) = match (fixed[i], fixed[j]) {
                (true, true) => continue,
                (true, false) => (0., 1.),
                (false, true) => (1., 0.),
                (false, false) => (0.5, 0.5),
            };
            if ox <= oy {
                let sign = if dx < 0. || (dx == 0. && i > j) {
                    -1.
                } else {
                    1.
                };
                v[i].0 -= sign * ox * si * strength;
                v[j].0 += sign * ox * sj * strength;
            } else {
                let sign = if dy < 0. || (dy == 0. && i > j) {
                    -1.
                } else {
                    1.
                };
                v[i].1 -= sign * oy * si * strength;
                v[j].1 += sign * oy * sj * strength;
            }
        }
    }
}
