//! Provisional (#1231): which of many numbered boxes come near a place, without comparing with every one. An answer is a
//! superset (the caller keeps its exact test), in ascending order of the numbers: it cannot change a result or an order.
use std::collections::BTreeMap;

/// A box: (min x, min y, max x, max y).
pub(crate) type Bounds = (f64, f64, f64, f64);

const CELL: f64 = 512.;
/// A box over more cells than this is not put into them: it is near everything.
const MAX_CELLS: i64 = 1024;
/// Added to the margin of a question, far above the rounding of the callers' `x <= y + margin`.
const SLACK: f64 = 1.;

/// The columns and rows of the cells a box touches, or `None` when it cannot or should not be listed cell by cell.
fn cells(b: Bounds, margin: f64) -> Option<(i64, i64, i64, i64)> {
    let cell = |v: f64| {
        let c = (v / CELL).floor();
        (c.abs() < 1e12).then_some(c as i64)
    };
    let (x0, y0) = (cell(b.0 - margin)?, cell(b.1 - margin)?);
    let (x1, y1) = (cell(b.2 + margin)?, cell(b.3 + margin)?);
    ((x1 - x0 + 1).saturating_mul(y1 - y0 + 1) <= MAX_CELLS).then_some((x0, y0, x1, y1))
}

/// Boxes by number; one number may have several boxes.
#[derive(Default)]
pub(crate) struct BoxGrid {
    cells: BTreeMap<(i64, i64), Vec<u32>>,
    /// The numbers with a box outside the cells.
    always: Vec<u32>,
    /// Numbers are below this.
    len: usize,
}

impl BoxGrid {
    pub(crate) fn new(len: usize) -> Self {
        BoxGrid {
            len,
            ..BoxGrid::default()
        }
    }

    pub(crate) fn insert(&mut self, id: usize, b: Bounds) {
        let id = id as u32;
        match cells(b, 0.) {
            Some((x0, y0, x1, y1)) => {
                for x in x0..=x1 {
                    for y in y0..=y1 {
                        self.cells.entry((x, y)).or_default().push(id);
                    }
                }
            }
            None => self.always.push(id),
        }
    }

    /// Takes away one box inserted as `(id, b)`.
    pub(crate) fn remove(&mut self, id: usize, b: Bounds) {
        let id = id as u32;
        let drop = |list: &mut Vec<u32>| {
            if let Some(at) = list.iter().position(|&i| i == id) {
                list.swap_remove(at);
            }
        };
        match cells(b, 0.) {
            Some((x0, y0, x1, y1)) => {
                for x in x0..=x1 {
                    for y in y0..=y1 {
                        if let Some(list) = self.cells.get_mut(&(x, y)) {
                            drop(list);
                        }
                    }
                }
            }
            None => drop(&mut self.always),
        }
    }

    /// The numbers with a box that may come within `margin` of one of `boxes`, ascending and once each.
    pub(crate) fn near(&self, boxes: impl Iterator<Item = Bounds>, margin: f64) -> Vec<usize> {
        let mut found = vec![0u64; self.len.div_ceil(64)];
        let mut mark = |list: &[u32]| {
            for &id in list {
                found[id as usize / 64] |= 1 << (id % 64);
            }
        };
        mark(&self.always);
        for b in boxes {
            let Some((x0, y0, x1, y1)) = cells(b, margin + SLACK) else {
                return (0..self.len).collect();
            };
            for x in x0..=x1 {
                for (_, list) in self.cells.range((x, y0)..=(x, y1)) {
                    mark(list);
                }
            }
        }
        let mut out = Vec::new();
        for (word, &bits) in found.iter().enumerate() {
            let mut bits = bits;
            while bits != 0 {
                out.push(word * 64 + bits.trailing_zeros() as usize);
                bits &= bits - 1;
            }
        }
        out
    }
}
