//! Provisional (#855 step 2, option B, `focusHoldRanks`): the ranks of a layered area keep the places the drawing it continues
//! gave them along the flow. Each rank starts at its old place or later (a lower bound), never earlier, so a set that grows
//! does not pull the ranks back together. The bound is applied inside the arrangement, after the channels have their widths
//! and before anything is routed or placed across the flow: no placed box is moved afterwards. A rank that the new members push
//! further, because their edges need more tracks, is named in the layout diagnostics.
use crate::id;
use arqlet_model::{Graph, Rect, Snapshot};
use std::collections::BTreeMap;

const ROOT: &str = "<root>";
/// What counts as a move: below it a rank is where it was (the grid and the float arithmetic).
const EPS: f64 = 1e-6;
/// The smallest move that is reported.
const REPORT: f64 = 0.5;

/// The start along the flow of every node of `graph` that stands in the same container as in `drawing`, with the axis of
/// that container's flow. Areas that flow against their axis are left out (their drawing is mirrored).
pub(crate) fn floors(graph: &Graph, drawing: &Snapshot) -> BTreeMap<String, (bool, f64)> {
    let before: BTreeMap<&str, Option<&str>> = drawing
        .graph
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n.parent_id.as_deref()))
        .collect();
    let mut out = BTreeMap::new();
    for n in &graph.nodes {
        if before.get(n.id.as_str()) != Some(&n.parent_id.as_deref()) {
            continue;
        }
        let (Some(r), Some(plan)) = (
            drawing.boxes.get(&n.id),
            drawing
                .layered_plans
                .get(n.parent_id.as_deref().unwrap_or(ROOT)),
        ) else {
            continue;
        };
        if plan.reversed {
            continue;
        }
        out.insert(
            n.id.clone(),
            (plan.vertical, if plan.vertical { r.y } else { r.x }),
        );
    }
    out
}

fn along(r: &Rect, vertical: bool) -> f64 {
    if vertical {
        r.y
    } else {
        r.x
    }
}

/// Moves the ranks of an arranged area (`levels`, in flow order) on along the flow so that each starts at its lower bound
/// at the earliest; the ranks after a moved one move with it. Returns how far the last rank moved: the area grows by it.
pub(crate) fn apply(
    placed: &mut BTreeMap<String, Rect>,
    levels: &[&Vec<id::Id>],
    vertical: bool,
    floors: &BTreeMap<String, (bool, f64)>,
) -> f64 {
    let mut shift = 0.;
    let mut shifts = vec![0.; levels.len()];
    for (k, ids) in levels.iter().enumerate() {
        let start = ids
            .iter()
            .filter_map(|id| placed.get(id.as_str()))
            .map(|r| along(r, vertical))
            .fold(f64::INFINITY, f64::min);
        let floor = ids
            .iter()
            .filter_map(|id| floors.get(id.as_str()))
            .filter(|(v, _)| *v == vertical)
            .map(|(_, at)| *at)
            .fold(f64::NEG_INFINITY, f64::max);
        if start.is_finite() && floor.is_finite() && floor > start + shift + EPS {
            shift = floor - start;
        }
        shifts[k] = shift;
    }
    if shift == 0. {
        return 0.;
    }
    for (k, ids) in levels.iter().enumerate() {
        for id in ids.iter() {
            if let Some(r) = placed.get_mut(id.as_str()) {
                if vertical {
                    r.y += shifts[k];
                } else {
                    r.x += shifts[k];
                }
            }
        }
    }
    shift
}

/// The ranks of the drawing that start later than their lower bound, one line each, in the order of the areas and ranks:
/// the answer to "which bands grew, and by how much".
pub(crate) fn report(drawing: &Snapshot, floors: &BTreeMap<String, (bool, f64)>) -> Vec<String> {
    let mut lines = Vec::new();
    for (area, plan) in &drawing.layered_plans {
        for (k, rank) in plan.ranks.iter().enumerate() {
            let floor = rank
                .iter()
                .filter_map(|id| floors.get(id))
                .filter(|(v, _)| *v == plan.vertical)
                .map(|(_, at)| *at)
                .fold(f64::NEG_INFINITY, f64::max);
            let start = rank
                .iter()
                .filter_map(|id| drawing.boxes.get(id))
                .map(|r| along(r, plan.vertical))
                .fold(f64::INFINITY, f64::min);
            if floor.is_finite() && start.is_finite() && start > floor + REPORT {
                lines.push(format!(
                    "focusHoldRanks: rank {k} of {area} starts {:.1} further along the flow than the bound it held (a rank was added or its channel needed more room)",
                    start - floor
                ));
            }
        }
    }
    lines
}
