//! Provisional (#490): the node budget of an overview. Which nodes of a hierarchy a first picture shows when it may show at
//! most `budget` of them, and the wrap of a level with more members than that.
//!
//! The rule is a function of the hierarchy and the request alone (no clock, no thread count), so every host and every
//! thread count cuts the same way:
//!
//! 1. A container named in `expand` is open, with all its ancestors, whatever the budget says (the explicit drill-down).
//! 2. The rest is opened level by level from the top. Within a level the candidates come largest first (most nodes below
//!    them, ties by index); a container opens when its children still fit into the budget, else it stays collapsed and the
//!    next candidate is tried (a smaller one may fit).
//! 3. A container that is shown and not open is *collapsed*: it is one disc, and what lies below it is left out.
//!
//! `wrap_roots` handles the top level: with more roots than the budget the largest ones stay and the others become the
//! members of one added container (`REST_ID`), which the next request opens by naming it in `expand`.

use super::Hierarchy;
use arqlet_model::StableSort;
use std::collections::BTreeMap;

/// The id of the container that holds the roots a budget left out (`wrap_roots`).
pub const REST_ID: &str = "cut:rest";

/// What a budget shows of a hierarchy.
#[derive(Clone, Debug)]
pub struct Cut {
    /// A container whose children are shown (the root is not listed: it always is).
    pub open: Vec<bool>,
    /// Whether a node is part of the picture: a root, or a child of an open container.
    pub shown: Vec<bool>,
    /// How many nodes lie below each node (all depths).
    pub below: Vec<u32>,
}

/// The number of nodes below every node, by an explicit walk (no recursion: hierarchies can be deep).
pub fn below(h: &Hierarchy) -> Vec<u32> {
    let n = h.ids.len();
    let mut order: Vec<usize> = Vec::with_capacity(n);
    let mut stack: Vec<usize> = h.roots.iter().rev().copied().collect();
    while let Some(i) = stack.pop() {
        order.push(i);
        stack.extend(h.children[i].iter().rev());
    }
    let mut count = vec![0u32; n];
    for &i in order.iter().rev() {
        if let Some(p) = h.parent[i] {
            count[p] = count[p].saturating_add(count[i].saturating_add(1));
        }
    }
    count
}

/// The nodes a picture of at most `budget` shows (`forced`: the containers `expand` names). `budget` counts the shown nodes;
/// forced containers may take it over, and then nothing else opens.
pub fn cut(h: &Hierarchy, budget: usize, forced: &[usize]) -> Cut {
    let n = h.ids.len();
    let below = below(h);
    let mut open = vec![false; n];
    for &f in forced {
        let mut at = Some(f);
        while let Some(i) = at {
            if open[i] {
                break;
            }
            if !h.children[i].is_empty() {
                open[i] = true;
            }
            at = h.parent[i];
        }
    }
    let mut shown_count = h.roots.len();
    for i in 0..n {
        if open[i] {
            shown_count += h.children[i].len();
        }
    }
    let mut level: Vec<usize> = h.roots.clone();
    while !level.is_empty() {
        let mut candidates: Vec<usize> = level
            .iter()
            .copied()
            .filter(|&i| !open[i] && !h.children[i].is_empty())
            .collect();
        candidates.stable_sort_by(|&a, &b| below[b].cmp(&below[a]).then(a.cmp(&b)));
        for i in candidates {
            let cost = h.children[i].len();
            if shown_count.saturating_add(cost) <= budget {
                open[i] = true;
                shown_count += cost;
            }
        }
        level = level
            .iter()
            .filter(|&&i| open[i])
            .flat_map(|&i| h.children[i].iter().copied())
            .collect();
    }
    let mut shown = vec![false; n];
    for &r in &h.roots {
        shown[r] = true;
    }
    for i in 0..n {
        if open[i] {
            for &c in &h.children[i] {
                shown[c] = true;
            }
        }
    }
    Cut { open, shown, below }
}

/// `h` with every root but the `keep` largest (by nodes below, ties by index) moved into one added container `REST_ID`, a new
/// last node (kind of an added cluster, so it counts after `real`). Its links are those of the root level among the moved
/// roots; the root level's links to them are merged into links to it. `None` when there are no more than `keep` roots, or an
/// id `REST_ID` is already taken.
pub fn wrap_roots(h: &Hierarchy, keep: usize) -> Option<Hierarchy> {
    if h.roots.len() <= keep || h.ids.iter().any(|id| id == REST_ID) {
        return None;
    }
    let old_n = h.ids.len();
    let below = below(h);
    let mut ranked: Vec<usize> = h.roots.clone();
    ranked.stable_sort_by(|&a, &b| below[b].cmp(&below[a]).then(a.cmp(&b)));
    let mut kept = vec![false; old_n];
    for &r in ranked.iter().take(keep) {
        kept[r] = true;
    }
    let (kept_roots, moved): (Vec<usize>, Vec<usize>) = h.roots.iter().partition(|&&r| kept[r]);
    let mut in_rest = vec![false; old_n];
    for &m in &moved {
        in_rest[m] = true;
    }
    let map = |i: usize| if in_rest[i] { old_n } else { i };
    let mut out = h.clone();
    out.ids.tail.push(REST_ID.to_string());
    out.parent.push(None);
    for &m in &moved {
        out.parent[m] = Some(old_n);
    }
    out.children.push(moved.clone());
    out.roots = kept_roots;
    out.roots.push(old_n);
    // The links of the root level: among the moved roots they belong to the new container, the others are merged.
    let root_links = &h.links[old_n];
    let mut inside: Vec<(usize, usize, f64)> = Vec::new();
    let mut merged: BTreeMap<(usize, usize), f64> = BTreeMap::new();
    for &(a, b, w) in root_links {
        let (ma, mb) = (map(a), map(b));
        if ma == old_n && mb == old_n {
            inside.push((a, b, w));
        } else {
            *merged.entry((ma.min(mb), ma.max(mb))).or_insert(0.) += w;
        }
    }
    out.links.truncate(old_n);
    out.links.push(inside);
    out.links
        .push(merged.into_iter().map(|((a, b), w)| (a, b, w)).collect());
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::overview::hierarchy;
    use arqlet_model::Graph;
    use serde_json::json;

    /// Three folders with 4, 2 and 1 leaves, and one lone root.
    fn graph() -> Graph {
        let mut nodes = vec![];
        for id in ["a", "b", "c", "z"] {
            nodes.push(json!({"id": id, "kind": "k", "label": id, "parentId": null}));
        }
        for (parent, n) in [("a", 4), ("b", 2), ("c", 1)] {
            for i in 0..n {
                let id = format!("{parent}{i}");
                nodes.push(json!({"id": id, "kind": "k", "label": id, "parentId": parent}));
            }
        }
        let edge =
            |id: &str, s: &str, t: &str| json!({"id": id, "kind": "e", "source": s, "target": t});
        serde_json::from_value(json!({
            "nodes": nodes,
            "edges": [edge("e1", "a0", "b0"), edge("e2", "b1", "c0"), edge("e3", "z", "a1")],
        }))
        .unwrap()
    }

    fn shown_ids(h: &Hierarchy, c: &Cut) -> Vec<String> {
        (0..h.ids.len())
            .filter(|&i| c.shown[i])
            .map(|i| h.ids[i].clone())
            .collect()
    }

    #[test]
    fn a_budget_opens_the_largest_containers_that_fit() {
        let g = graph();
        let h = hierarchy(&g);
        // 4 roots shown. Opening a (4 children) fits 8; b (2) would make 10 > 8: stays collapsed; c (1) fits: 9 > 8, no.
        let c = cut(&h, 8, &[]);
        assert_eq!(shown_ids(&h, &c).len(), 8);
        assert!(c.open[0] && !c.open[1] && !c.open[2]);
        // The same for any number of calls: no state.
        assert_eq!(cut(&h, 8, &[]).shown, c.shown);
        // A budget below the roots opens nothing and shows the roots only.
        let c = cut(&h, 1, &[]);
        assert_eq!(shown_ids(&h, &c), ["a", "b", "c", "z"]);
        // Everything fits.
        let c = cut(&h, 100, &[]);
        assert_eq!(shown_ids(&h, &c).len(), h.ids.len());
    }

    #[test]
    fn equal_containers_open_in_index_order() {
        let nodes: Vec<_> = (0..3)
            .map(|i| json!({"id": format!("p{i}"), "kind": "k", "label": "p", "parentId": null}))
            .chain((0..3).flat_map(|i| {
                (0..2).map(move |c| json!({"id": format!("p{i}c{c}"), "kind": "k", "label": "c", "parentId": format!("p{i}")}))
            }))
            .collect();
        let g: Graph = serde_json::from_value(json!({"nodes": nodes, "edges": []})).unwrap();
        let h = hierarchy(&g);
        // 3 roots + room for exactly one container's 2 children: the lowest index wins the tie.
        let c = cut(&h, 5, &[]);
        assert!(c.open[0] && !c.open[1] && !c.open[2]);
        // With room for two, the first two.
        let c = cut(&h, 7, &[]);
        assert!(c.open[0] && c.open[1] && !c.open[2]);
    }

    #[test]
    fn expand_opens_beyond_the_budget_with_its_ancestors() {
        let g = graph();
        let h = hierarchy(&g);
        let b = h.ids.iter().position(|id| id == "b").unwrap();
        let c = cut(&h, 1, &[b]);
        assert!(c.open[b]);
        assert_eq!(shown_ids(&h, &c), ["a", "b", "c", "z", "b0", "b1"]);
        assert_eq!(c.below[0], 4);
    }

    #[test]
    fn wrapping_keeps_the_largest_roots_and_merges_the_links() {
        let g = graph();
        let h = hierarchy(&g);
        let w = wrap_roots(&h, 2).unwrap();
        assert_eq!(w.ids[w.ids.len() - 1], REST_ID);
        // a (4 below) and b (2 below) stay; c and z move.
        let names: Vec<&str> = w.roots.iter().map(|&r| w.ids[r].as_str()).collect();
        assert_eq!(names, ["a", "b", REST_ID]);
        let rest = w.ids.len() - 1;
        assert_eq!(w.children[rest].len(), 2);
        assert_eq!(w.links.len(), w.ids.len() + 1);
        // a-b (e1) stays; b-c becomes b-rest; z-a becomes a-rest.
        let root = &w.links[w.ids.len()];
        assert!(root.contains(&(0, 1, 1.)));
        assert!(root.contains(&(1, rest, 1.)));
        assert!(root.contains(&(0, rest, 1.)));
        assert!(wrap_roots(&h, 4).is_none());
    }
}
