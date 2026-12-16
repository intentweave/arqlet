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
}
