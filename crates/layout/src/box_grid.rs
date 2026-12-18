//! A uniform grid over boxes (provisional): the boxes near a region without a scan of all of them.

use arqlet_model::Rect;
use std::collections::BTreeMap;

/// A uniform grid over boxes, to find those near a region without scanning all of them.
pub(crate) struct BoxGrid<'a> {
    pub(crate) ids: Vec<&'a str>,
    pub(crate) rects: Vec<&'a Rect>,
    cells: BTreeMap<(i64, i64), Vec<u32>>,
    /// Boxes that cover many cells (containers): always candidates.
    large: Vec<u32>,
}

impl<'a> BoxGrid<'a> {
    const CELL: f64 = 256.;
    const MANY: i64 = 64;

    fn cell(v: f64) -> i64 {
        (v / Self::CELL).floor() as i64
    }

    pub(crate) fn new(absolute: &'a BTreeMap<String, Rect>) -> Self {
        let mut grid = BoxGrid {
            ids: Vec::new(),
            rects: Vec::new(),
            cells: BTreeMap::new(),
            large: Vec::new(),
        };
        for (id, r) in absolute {
            let i = grid.ids.len() as u32;
            grid.ids.push(id.as_str());
            grid.rects.push(r);
            let (x0, x1) = (Self::cell(r.x), Self::cell(r.x + r.width));
            let (y0, y1) = (Self::cell(r.y), Self::cell(r.y + r.height));
            if (x1 - x0 + 1).saturating_mul(y1 - y0 + 1) > Self::MANY {
                grid.large.push(i);
                continue;
            }
            for cx in x0..=x1 {
                for cy in y0..=y1 {
                    grid.cells.entry((cx, cy)).or_default().push(i);
                }
            }
        }
        grid
    }

    /// The indices (ascending, so in the order of the ids) of the boxes that may meet the region: a superset of those that
    /// do.
    pub(crate) fn near(&self, x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<u32> {
        let mut out = self.large.clone();
        let (cx0, cx1) = (Self::cell(x0), Self::cell(x1));
        let (cy0, cy1) = (Self::cell(y0), Self::cell(y1));
        if (cx1 - cx0 + 1).saturating_mul(cy1 - cy0 + 1) > 4096 {
            return (0..self.ids.len() as u32).collect();
        }
        for cx in cx0..=cx1 {
            for cy in cy0..=cy1 {
                if let Some(v) = self.cells.get(&(cx, cy)) {
                    out.extend_from_slice(v);
                }
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    }

    /// As `near` for the segment from `(ax, ay)` to `(bx, by)` grown by `margin`: only the boxes in the cells the segment
    /// passes through, not those of its bounding box (a long diagonal segment's box holds most of the drawing). A superset of
    /// the boxes that meet the segment, in the same order.
    pub(crate) fn near_segment(&self, ax: f64, ay: f64, bx: f64, by: f64, margin: f64) -> Vec<u32> {
        let (x0, x1) = (ax.min(bx) - margin, ax.max(bx) + margin);
        let (cx0, cx1) = (Self::cell(x0), Self::cell(x1));
        let (cy0, cy1) = (
            Self::cell(ay.min(by) - margin),
            Self::cell(ay.max(by) + margin),
        );
        if (cx1 - cx0 + 1).saturating_mul(cy1 - cy0 + 1) <= 4 || cx1 - cx0 > 4096 {
            return self.near(x0, ay.min(by) - margin, x1, ay.max(by) + margin);
        }
        let mut out = self.large.clone();
        let (dx, dy) = (bx - ax, by - ay);
        for cx in cx0..=cx1 {
            // The part of the segment inside this column of cells (the column widened by the margin); its y range, widened.
            let lo = (cx as f64 * Self::CELL - margin).max(ax.min(bx));
            let hi = ((cx + 1) as f64 * Self::CELL + margin).min(ax.max(bx));
            let (ylo, yhi) = if dx == 0. || lo > hi {
                (ay.min(by), ay.max(by))
            } else {
                let (ya, yb) = (ay + (lo - ax) / dx * dy, ay + (hi - ax) / dx * dy);
                (ya.min(yb), ya.max(yb))
            };
            let (c0, c1) = (
                Self::cell(ylo - margin - 1e-6).max(cy0),
                Self::cell(yhi + margin + 1e-6).min(cy1),
            );
            for cy in c0..=c1 {
                if let Some(v) = self.cells.get(&(cx, cy)) {
                    out.extend_from_slice(v);
                }
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A k x k lattice of boxes, 100 apart (#885).
    fn lattice(k: usize) -> BTreeMap<String, Rect> {
        (0..k * k)
            .map(|i| {
                let (cx, cy) = ((i % k) as f64, (i / k) as f64);
                let rect = Rect {
                    x: cx * 100.,
                    y: cy * 100.,
                    width: 60.,
                    height: 40.,
                };
                (format!("n{i:06}"), rect)
            })
            .collect()
    }

    /// The boxes a long diagonal segment is tested against: the cells it passes, not those of its bounding box. The count
    /// grows with the length of the segment (the lattice's side), not with the number of boxes; before (#885) every straight
    /// edge of a drawing met all boxes of its bounding box, so the findings of a drawing cost edges x nodes.
    #[test]
    fn a_segment_meets_the_boxes_along_it_not_those_of_its_bounding_box() {
        let mut counts = Vec::new();
        for k in [20usize, 40, 80] {
            let boxes = lattice(k);
            let grid = BoxGrid::new(&boxes);
            let far = k as f64 * 100.;
            let (ax, ay, bx, by) = (-10., -10., far, far * 0.9);
            let along = grid.near_segment(ax, ay, bx, by, 1.);
            let boxed = grid.near(ax - 1., ay - 1., bx + 1., by + 1.);
            // A superset of the boxes the segment passes through (sampled along it), in ascending order.
            assert!(along.windows(2).all(|w| w[0] < w[1]));
            for step in 0..=20_000 {
                let t = step as f64 / 20_000.;
                let (x, y) = (ax + t * (bx - ax), ay + t * (by - ay));
                for (k, r) in grid.rects.iter().enumerate() {
                    if x > r.x && x < r.x + r.width && y > r.y && y < r.y + r.height {
                        assert!(along.contains(&(k as u32)), "box {k} at t = {t}");
                    }
                }
            }
            counts.push((k, along.len(), boxed.len()));
        }
        // Pinned: linear in the side of the lattice against its square.
        assert_eq!(counts, [(20, 112, 400), (40, 237, 1560), (80, 475, 6000)]);
    }
}
