//! Provisional (#712): label rectangles for the groups and leaves of an overview (the request's `labels: {place: true, ...}`).
//!
//! The label of a node is its label from the data (`Overview::labels`) as one or more lines, sized as for `fields.text` (#725): 7 units
//! per character, 15 per line and 4 padding on each side at font size 12, in proportion for another `font.size`; a host that measured
//! its text gives the size in `measure` (by node id). A node with an empty label and no measure gets none.
//!
//! Nodes are taken by priority, highest first: the shallower node (a group before what it holds), then the larger shape (`r`), then
//! the earlier in `ids`. A node takes the first free place of its candidates; a place is free when its rectangle overlaps no label
//! placed before it, the edge labels of `options.edgeLabels` included (touching is not overlapping).
//!
//! - A group (a node with children in the answer): inside its disc, all four corners within the radius; from the top downwards, at
//!   the middle, then shifted sideways. A first pass avoids the discs of the group's children, a second pass does not.
//! - A leaf (also a container the cut left collapsed): inside its box when it has one and the label fits, else beside the shape:
//!   below, above, right, left, then farther out by the label's height. Only labels are checked, not the shapes of other nodes.
//!
//! A label that finds no place is dropped when the request allows it (`drop: true`) and listed in `labelsDropped` with the reason
//! `no room`, lowest priority first; else the request is refused.
use arqlet_model::StableSort;
use arqlet_model::{Overview, OverviewLabelDropped, OverviewLabels, PlacedLabel, Rect};
use serde_json::Value;
use std::collections::BTreeMap;

const CHAR_WIDTH: f64 = 7.;
const LINE_HEIGHT: f64 = 15.;
const PAD: f64 = 4.;
/// The font size those three are for.
const BASE_SIZE: f64 = 12.;
/// The most a label's side or the font size may be: as for `options.edgeLabels`.
const MAX_SIDE: f64 = 10000.;
/// The most places a group's label tries downwards.
const MAX_ROWS: usize = 40;

pub(super) struct Request {
    size: f64,
    measure: BTreeMap<String, (f64, f64)>,
    drop: bool,
}

/// The `labels` of a request (`None` when it has none or `place` is false), or the reason it is refused.
pub(super) fn of(v: &Value) -> Result<Option<Request>, String> {
    let Some(value) = v.get("labels").filter(|l| !l.is_null()) else {
        return Ok(None);
    };
    let spec: OverviewLabels = serde_json::from_value(value.clone()).map_err(|e| {
        format!("Overview labels must be {{place, font?: {{size}}, measure?: {{id: {{width, height}}}}, drop?}}: {e}")
    })?;
    if !spec.place {
        return Ok(None);
    }
    let size = match spec.font {
        Some(f) if f.size.is_finite() && f.size > 0. && f.size <= MAX_SIDE => f.size,
        Some(_) => {
            return Err(format!(
                "Overview labels.font.size must be above 0 and at most {MAX_SIDE}"
            ))
        }
        None => BASE_SIZE,
    };
    let mut measure = BTreeMap::new();
    for (id, s) in spec.measure.unwrap_or_default() {
        if ![s.width, s.height]
            .iter()
            .all(|side| side.is_finite() && *side > 0. && *side <= MAX_SIDE)
        {
            return Err(format!(
                "Overview labels.measure: the size of {id} must be above 0 and at most {MAX_SIDE}"
            ));
        }
        measure.insert(id, (s.width, s.height));
    }
    Ok(Some(Request {
        size,
        measure,
        drop: spec.drop.unwrap_or(false),
    }))
}

/// A set of rectangles with a grid over them, for the overlap test.
struct Placed {
    cell: f64,
    rects: Vec<Rect>,
    grid: BTreeMap<(i64, i64), Vec<usize>>,
}

impl Placed {
    fn cells(&self, r: &Rect) -> impl Iterator<Item = (i64, i64)> {
        let c = self.cell;
        let (x0, x1) = (
            (r.x / c).floor() as i64,
            ((r.x + r.width) / c).floor() as i64,
        );
        let (y0, y1) = (
            (r.y / c).floor() as i64,
            ((r.y + r.height) / c).floor() as i64,
        );
        (x0..=x1).flat_map(move |x| (y0..=y1).map(move |y| (x, y)))
    }

    fn free(&self, r: &Rect) -> bool {
        !self.cells(r).any(|k| {
            self.grid
                .get(&k)
                .is_some_and(|l| l.iter().any(|&i| overlap(r, &self.rects[i])))
        })
    }

    fn add(&mut self, r: Rect) {
        let at = self.rects.len();
        for k in self.cells(&r).collect::<Vec<_>>() {
            self.grid.entry(k).or_default().push(at);
        }
        self.rects.push(r);
    }
}

fn overlap(a: &Rect, b: &Rect) -> bool {
    a.x < b.x + b.width && b.x < a.x + a.width && a.y < b.y + b.height && b.y < a.y + a.height
}

/// Whether the box touches the disc.
fn touches(rect: &Rect, cx: f64, cy: f64, radius: f64) -> bool {
    let nearest_x = cx.clamp(rect.x, rect.x + rect.width);
    let nearest_y = cy.clamp(rect.y, rect.y + rect.height);
    let (dx, dy) = (cx - nearest_x, cy - nearest_y);
    dx * dx + dy * dy < radius * radius
}

/// Whether all four corners of the box lie within the disc.
fn inside(rect: &Rect, cx: f64, cy: f64, radius: f64) -> bool {
    [rect.x, rect.x + rect.width].iter().all(|&px| {
        [rect.y, rect.y + rect.height]
            .iter()
            .all(|&py| (px - cx) * (px - cx) + (py - cy) * (py - cy) <= radius * radius)
    })
}

fn rect_at(c: (f64, f64), (w, h): (f64, f64)) -> Rect {
    Rect {
        x: super::round(c.0 - w / 2.),
        y: super::round(c.1 - h / 2.),
        width: w,
        height: h,
    }
}

/// Places the labels of the nodes of `o` (after the cut: the arrays are those of the answer) and fills `placed_labels` and
/// `labels_dropped`. Refuses when a label finds no room and the request does not allow dropping.
pub(super) fn place(req: &Request, o: &mut Overview) -> Result<(), String> {
    let n = o.ids.len();
    let scale = req.size / BASE_SIZE;
    // The size of each node's label; none for a node without text, or without a shape.
    let size_of = |i: usize| -> Option<(f64, f64)> {
        if !(o.r[i] > 0.) {
            return None;
        }
        if let Some(&(w, h)) = req.measure.get(&o.ids[i]) {
            return Some((w, h));
        }
        let text = &o.labels[i];
        if text.is_empty() {
            return None;
        }
        let letters = text
            .split('\n')
            .map(|l| l.chars().count())
            .max()
            .unwrap_or(0);
        let lines = text.split('\n').count();
        Some((
            super::round((letters as f64 * CHAR_WIDTH + 2. * PAD) * scale),
            super::round((lines as f64 * LINE_HEIGHT + 2. * PAD) * scale),
        ))
    };
    let mut children: Vec<Vec<usize>> = vec![Vec::new(); n];
    for (i, &p) in o.parent.iter().enumerate() {
        if let Ok(p) = usize::try_from(p) {
            if p < n {
                children[p].push(i);
            }
        }
    }
    // Depth: the steps up to a root (a parent chain is a tree; the step count is bounded all the same).
    let mut depth: Vec<u32> = vec![u32::MAX; n];
    for i in 0..n {
        let mut chain = Vec::new();
        let mut at = i;
        let above = loop {
            if depth[at] != u32::MAX {
                break Some(depth[at]);
            }
            chain.push(at);
            match usize::try_from(o.parent[at]).ok().filter(|&p| p < n) {
                Some(p) if chain.len() <= n => at = p,
                _ => break None,
            }
        };
        let mut d = above.map_or(0, |d| d.saturating_add(1));
        for &c in chain.iter().rev() {
            depth[c] = d;
            d = d.saturating_add(1);
        }
    }
    let mut items: Vec<(usize, (f64, f64))> =
        (0..n).filter_map(|i| size_of(i).map(|s| (i, s))).collect();
    items.stable_sort_by(|a, b| {
        depth[a.0]
            .cmp(&depth[b.0])
            .then(o.r[b.0].total_cmp(&o.r[a.0]))
            .then(a.0.cmp(&b.0))
    });

    let existing: Vec<Rect> = o
        .placed_labels
        .iter()
        .flatten()
        .map(|l| l.bounds.clone())
        .collect();
    let widest = items
        .iter()
        .map(|(_, (w, h))| w.max(*h))
        .chain(existing.iter().map(|r| r.width.max(r.height)))
        .fold(64., f64::max);
    let mut placed = Placed {
        cell: widest,
        rects: Vec::new(),
        grid: BTreeMap::new(),
    };
    for r in existing {
        placed.add(r);
    }

    let mut out: Vec<PlacedLabel> = o.placed_labels.take().unwrap_or_default();
    let mut failed: Vec<usize> = Vec::new();
    for &(i, size) in &items {
        let (cx, cy, r) = (o.x[i], o.y[i], o.r[i]);
        let group = !children[i].is_empty();
        let found = if group {
            let mut found = None;
            let candidates = group_candidates((cx, cy), r, size);
            'passes: for avoid in [true, false] {
                for c in &candidates {
                    let rect = rect_at(*c, size);
                    if !inside(&rect, cx, cy, r) || !placed.free(&rect) {
                        continue;
                    }
                    if avoid
                        && children[i]
                            .iter()
                            .any(|&k| touches(&rect, o.x[k], o.y[k], o.r[k]))
                    {
                        continue;
                    }
                    found = Some(rect);
                    break 'passes;
                }
            }
            found
        } else {
            let half = match (&o.box_width, &o.box_height) {
                (Some(w), Some(h)) if w[i] > 0. && h[i] > 0. => (w[i] / 2., h[i] / 2.),
                _ => (r, r),
            };
            leaf_candidates((cx, cy), half, size, half != (r, r))
                .iter()
                .map(|c| rect_at(*c, size))
                .find(|rect| placed.free(rect))
        };
        match found {
            Some(rect) => {
                placed.add(rect.clone());
                out.push(PlacedLabel {
                    id: o.ids[i].clone(),
                    kind: if group { "group" } else { "leaf" }.into(),
                    text: o.labels[i].clone(),
                    bounds: rect,
                    anchor: None,
                    edges: Vec::new(),
                });
            }
            None => failed.push(i),
        }
    }
    if !failed.is_empty() && !req.drop {
        return Err(format!(
            "Overview labels: no room for the label of {} ({} in all); allow dropping with labels.drop",
            o.ids[failed[0]],
            failed.len()
        ));
    }
    // Lowest priority first.
    let dropped: Vec<OverviewLabelDropped> = failed
        .iter()
        .rev()
        .map(|&i| OverviewLabelDropped {
            id: o.ids[i].clone(),
            reason: "no room".into(),
        })
        .collect();
    o.placed_labels = Some(out);
    o.labels_dropped = (!dropped.is_empty()).then_some(dropped);
    Ok(())
}

/// The centres inside a disc to try, best first: rows from the top down, each at the middle and then shifted sideways. The caller
/// checks that the rectangle lies inside the disc.
fn group_candidates((cx, cy): (f64, f64), r: f64, (w, h): (f64, f64)) -> Vec<(f64, f64)> {
    let (hw, hh) = (w / 2., h / 2.);
    let inner = r * r - hw * hw;
    if inner <= 0. {
        return Vec::new();
    }
    let reach = inner.sqrt() - hh;
    if reach < 0. {
        return Vec::new();
    }
    let step = hh.max(1.);
    let mut out = Vec::new();
    let mut dy = 0.5;
    for _ in 0..MAX_ROWS {
        let oy = -reach + dy;
        if oy > reach {
            break;
        }
        out.push((cx, cy + oy));
        for k in 1..=3 {
            let ox = hw * f64::from(k);
            out.push((cx + ox, cy + oy));
            out.push((cx - ox, cy + oy));
        }
        dy += step;
    }
    out
}

/// The centres to try for a leaf with half extents `(sw, sh)`, best first: inside the box (`boxed` and the label fits), then below,
/// above, right and left of the shape, each at two more distances.
fn leaf_candidates(
    (cx, cy): (f64, f64),
    (sw, sh): (f64, f64),
    (w, h): (f64, f64),
    boxed: bool,
) -> Vec<(f64, f64)> {
    let mut out = Vec::new();
    if boxed && w <= 2. * sw && h <= 2. * sh {
        out.push((cx, cy));
    }
    for k in 0..3 {
        let d = 2. + f64::from(k) * h;
        out.push((cx, cy + sh + h / 2. + d));
        out.push((cx, cy - sh - h / 2. - d));
        out.push((cx + sw + w / 2. + d, cy));
        out.push((cx - sw - w / 2. - d, cy));
    }
    out
}
