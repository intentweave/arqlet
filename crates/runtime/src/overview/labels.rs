//! Provisional (#714): label boxes for the drawn edges of an overview (`options.edgeLabels`, edge id to `{text, width, height}`).
//!
//! An overview draws an edge as a straight line between the discs of its two nodes. The label of an edge is a box of the size the host
//! gives, centred on the middle of the visible segment (from one disc's border to the other's). If that place is taken it tries other
//! points of the segment, then the same points shifted to either side of the line; a place is free when the box touches neither end's
//! disc nor a label placed before it. Edges are taken in input order. A self-loop's label goes above its disc, then below, right and
//! left. A label that finds no place is named in `labelsOmitted` (ids in ascending order). Only the two ends' discs are checked, not
//! every disc of the drawing: a label may lie over a third node, as the line may. Labels of edges that are not drawn (not in the
//! graph, unresolved, or folded into a collapsed container) are not placed and not listed.
use arqlet_model::math::PortableMath;
use arqlet_model::StableSort;
use arqlet_model::{LabelSpec, PlacedLabel, Rect};
use serde_json::Value;
use std::collections::BTreeMap;

/// The most a label's width or height may be: as in the layered import.
const MAX_SIDE: f64 = 10000.;

/// The `edgeLabels` of a request (`None` when it has none), or the reason it is refused.
pub(super) fn of(v: &Value) -> Result<Option<BTreeMap<String, LabelSpec>>, String> {
    let Some(value) = v["options"].get("edgeLabels").filter(|l| !l.is_null()) else {
        return Ok(None);
    };
    let specs: BTreeMap<String, LabelSpec> =
        serde_json::from_value(value.clone()).map_err(|e| {
            format!("Overview option edgeLabels must map edge ids to {{text, width, height}}: {e}")
        })?;
    for (id, s) in &specs {
        if ![s.width, s.height]
            .iter()
            .all(|side| side.is_finite() && *side > 0. && *side <= MAX_SIDE)
        {
            return Err(format!(
                "Overview option edgeLabels: the label of {id} must be a size above 0 and at most {MAX_SIDE}"
            ));
        }
    }
    Ok(Some(specs))
}

/// One drawn edge: its id and the indexes of its ends.
pub(super) struct Drawn<'a> {
    pub id: &'a str,
    pub ends: (usize, usize),
}

/// The boxes of the labelled edges among `edges`, and the ids of those that found no place. `x`, `y` and `r` are the centres and
/// radii of the nodes.
pub(super) fn place(
    specs: &BTreeMap<String, LabelSpec>,
    edges: &[Drawn],
    x: &[f64],
    y: &[f64],
    r: &[f64],
) -> (Vec<PlacedLabel>, Vec<String>) {
    let mut placed: Vec<PlacedLabel> = Vec::new();
    let mut omitted: Vec<String> = Vec::new();
    for edge in edges {
        let Some(spec) = specs.get(edge.id) else {
            continue;
        };
        let (a, b) = edge.ends;
        let free = |c: &(f64, f64)| {
            let rect = Rect {
                x: c.0 - spec.width / 2.,
                y: c.1 - spec.height / 2.,
                width: spec.width,
                height: spec.height,
            };
            let clear_of_disc = |i: usize| !touches(&rect, x[i], y[i], r[i]);
            clear_of_disc(a)
                && clear_of_disc(b)
                && !placed.iter().any(|p| overlap(&rect, &p.bounds))
        };
        let found = candidates(edge.ends, spec, x, y, r)
            .into_iter()
            .find(free)
            .map(|c| Rect {
                x: super::round(c.0 - spec.width / 2.),
                y: super::round(c.1 - spec.height / 2.),
                width: spec.width,
                height: spec.height,
            });
        match found {
            Some(bounds) => placed.push(PlacedLabel {
                id: edge.id.to_string(),
                kind: "edge".into(),
                text: spec.text.clone(),
                bounds,
                anchor: None,
                edges: Vec::new(),
            }),
            None => omitted.push(edge.id.to_string()),
        }
    }
    omitted.stable_sort();
    omitted.dedup();
    (placed, omitted)
}

/// The centres to try, best first.
fn candidates(
    (a, b): (usize, usize),
    spec: &LabelSpec,
    x: &[f64],
    y: &[f64],
    r: &[f64],
) -> Vec<(f64, f64)> {
    let (half_w, half_h) = (spec.width / 2., spec.height / 2.);
    if a == b {
        let (dx, dy) = (half_w + r[a] + 2., half_h + r[a] + 2.);
        return vec![
            (x[a], y[a] - dy),
            (x[a], y[a] + dy),
            (x[a] + dx, y[a]),
            (x[a] - dx, y[a]),
        ];
    }
    let (dx, dy) = (x[b] - x[a], y[b] - y[a]);
    let length = dx.p_hypot(dy);
    // No visible segment: the discs touch or lie on each other.
    if !length.is_finite() || length <= r[a] + r[b] {
        return Vec::new();
    }
    let (ux, uy) = (dx / length, dy / length);
    let (from, to) = (r[a], length - r[b]);
    // The distance the box needs from the line to clear it on one side: its half extent across the line, and a little more.
    let across = uy.abs() * half_w + ux.abs() * half_h + 2.;
    let mut out = Vec::new();
    for t in [0.5, 0.4, 0.6, 0.3, 0.7, 0.25, 0.75] {
        let along = from + (to - from) * t;
        let (cx, cy) = (x[a] + ux * along, y[a] + uy * along);
        for side in [0., 1., -1.] {
            out.push((cx - uy * across * side, cy + ux * across * side));
        }
    }
    out
}

/// Whether the box touches the disc.
fn touches(rect: &Rect, cx: f64, cy: f64, radius: f64) -> bool {
    let nearest_x = cx.clamp(rect.x, rect.x + rect.width);
    let nearest_y = cy.clamp(rect.y, rect.y + rect.height);
    let (dx, dy) = (cx - nearest_x, cy - nearest_y);
    dx * dx + dy * dy < radius * radius
}

fn overlap(a: &Rect, b: &Rect) -> bool {
    a.x < b.x + b.width && b.x < a.x + a.width && a.y < b.y + b.height && b.y < a.y + a.height
}
