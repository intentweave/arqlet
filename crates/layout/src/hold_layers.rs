//! Provisional (#855 step 2, `focusHoldLayers`): the members of a layered area that the drawing being continued had keep their
//! layer (rank) when the set grows. Only new nodes get layers: each takes the place among the placed neighbours with the fewest
//! links against the flow, then the least span, in a layer that exists or one before the first or after the last, so no old
//! layer is renumbered relative to another. A link that then runs against the flow is turned for the layout like any link of
//! the cycle break and keeps its direction in the output. Two old nodes that held one layer and are now linked cannot both keep
//! it: the later one in id order is released. Whoever ends in another layer than before is named in the layout diagnostics.
use arqlet_model::{Graph, Snapshot};
use std::collections::{BTreeMap, BTreeSet};

const ROOT: &str = "<root>";

/// The layer of every node that stands in the same container as in `drawing`, counted from the first layer that holds a node
/// of that container (the layers of border and side nodes before it are not counted).
pub(crate) fn held(graph: &Graph, drawing: &Snapshot) -> BTreeMap<String, usize> {
    let before: BTreeMap<&str, Option<&str>> = drawing
        .graph
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n.parent_id.as_deref()))
        .collect();
    let mut out = BTreeMap::new();
    for (area, plan) in &drawing.layered_plans {
        let parent = (area != ROOT).then_some(area.as_str());
        let mine = |id: &str| before.get(id) == Some(&parent);
        let Some(first) = plan
            .ranks
            .iter()
            .position(|rank| rank.iter().any(|id| mine(id)))
        else {
            continue;
        };
        for (k, rank) in plan.ranks.iter().enumerate().skip(first) {
            for id in rank.iter().filter(|id| mine(id)) {
                out.insert(id.clone(), k - first);
            }
        }
    }
    // Only a node that stands in the same container in the graph being laid out.
    let now: BTreeMap<&str, Option<&str>> = graph
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n.parent_id.as_deref()))
        .collect();
    out.retain(|id, _| now.get(id.as_str()) == before.get(id.as_str()));
    out
}

/// Gives the nodes `ids` (in id order; `outgoing` and `incoming` list each node's links by position) the layers of `held`
/// where they have one, and the other nodes layers beside them; `ranks` holds the layers of the ordinary assignment, which
/// seeds a part of the area that no old node touches. Returns the layers, dense from 0, or `None` when no node is held.
pub(crate) fn apply(
    ids: &[&String],
    outgoing: &[Vec<usize>],
    incoming: &[Vec<usize>],
    held: &BTreeMap<String, usize>,
    ranks: &BTreeMap<String, usize>,
) -> Option<BTreeMap<String, usize>> {
    let n = ids.len();
    let mut rank: Vec<Option<i64>> = ids
        .iter()
        .map(|id| held.get(id.as_str()).map(|&r| r as i64))
        .collect();
    if rank.iter().all(Option::is_none) {
        return None;
    }
    // Two linked old nodes in one layer: the later one is released.
    for a in 0..n {
        for &b in &outgoing[a] {
            if let (Some(x), Some(y)) = (rank[a], rank[b]) {
                if x == y {
                    rank[a.max(b)] = None;
                }
            }
        }
    }
    let mut pending: Vec<usize> = (0..n).filter(|&i| rank[i].is_none()).collect();
    while !pending.is_empty() {
        let before = pending.len();
        let mut later = Vec::new();
        for &i in &pending {
            let nearby: Vec<(i64, bool)> = incoming[i]
                .iter()
                .filter_map(|&j| rank[j].map(|r| (r, true)))
                .chain(
                    outgoing[i]
                        .iter()
                        .filter_map(|&j| rank[j].map(|r| (r, false))),
                )
                .collect();
            if nearby.is_empty() {
                later.push(i);
                continue;
            }
            rank[i] = Some(place(&rank, &nearby));
        }
        pending = later;
        if pending.len() == before {
            // A part that no placed node touches: the first of it takes its ordinary layer.
            let i = pending.remove(0);
            rank[i] = Some(ranks[ids[i].as_str()] as i64);
        }
    }
    let rank: Vec<i64> = rank.into_iter().map(|r| r.unwrap_or(0)).collect();
    let used: BTreeSet<i64> = rank.iter().copied().collect();
    let dense: BTreeMap<i64, usize> = used.into_iter().enumerate().map(|(k, r)| (r, k)).collect();
    Some(
        ids.iter()
            .zip(&rank)
            .map(|(id, r)| ((*id).clone(), dense[r]))
            .collect(),
    )
}

/// The layer for a node whose placed neighbours stand at `nearby` (layer, whether the link comes from the neighbour to the
/// node): not a neighbour's layer, the fewest links against the flow, then the least span, then the earliest.
fn place(rank: &[Option<i64>], nearby: &[(i64, bool)]) -> i64 {
    let low = rank.iter().flatten().min().copied().unwrap_or(0);
    let high = rank.iter().flatten().max().copied().unwrap_or(0);
    let taken: BTreeSet<i64> = nearby.iter().map(|&(r, _)| r).collect();
    (low - 1..=high + 1)
        .filter(|r| !taken.contains(r))
        .min_by_key(|&r| {
            let against = nearby
                .iter()
                .filter(|&&(at, from)| if from { at > r } else { at < r })
                .count();
            let span: i64 = nearby.iter().map(|&(at, _)| (at - r).abs()).sum();
            (against, span, r)
        })
        .unwrap_or(high + 1)
}

/// The nodes that did not keep their layer, one line each: the answer to "who could not stay". A shift of all old layers of an
/// area together (a new layer before the first) is not a move.
pub(crate) fn report(drawing: &Snapshot, now: &Snapshot) -> Vec<String> {
    let kept = held(&now.graph, drawing);
    let parents: BTreeMap<&str, Option<&str>> = now
        .graph
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n.parent_id.as_deref()))
        .collect();
    let mut lines = Vec::new();
    for (area, plan) in &now.layered_plans {
        let parent = (area != ROOT).then_some(area.as_str());
        let at: Vec<(&String, i64)> = plan
            .ranks
            .iter()
            .enumerate()
            .flat_map(|(k, r)| r.iter().map(move |id| (id, k as i64)))
            .filter(|(id, _)| kept.contains_key(id.as_str()) && parents.get(id.as_str()) == Some(&parent))
            .collect();
        // The shift all old nodes of the area share: the most common difference (the smallest on a tie).
        let mut count: BTreeMap<i64, usize> = BTreeMap::new();
        for (id, k) in &at {
            *count.entry(k - kept[id.as_str()] as i64).or_default() += 1;
        }
        let Some((&shift, _)) = count
            .iter()
            .max_by_key(|(d, c)| (**c, std::cmp::Reverse(**d)))
        else {
            continue;
        };
        for (id, k) in at {
            let was = kept[id.as_str()] as i64;
            if k - shift != was {
                lines.push(format!(
                    "focusHoldLayers: {id} of {area} could not keep its layer {was}: it stands in layer {} (its links need it)",
                    k - shift
                ));
            }
        }
    }
    lines
}
