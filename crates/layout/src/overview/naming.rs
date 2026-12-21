//! Provisional (#296, ADR 0034 addendum): the rules that name a community other than after its most connected member.
//!
//! Pure and deterministic: every tie goes to the smaller index (members) or the smaller text (values); nothing here reads a
//! clock, a thread count or a hash order.
use super::{Hierarchy, Hubs};
use arqlet_model::StableSort;
use std::collections::BTreeMap;

/// How `cluster_labels_with` names a community (a hub with its satellites is named as before under every rule).
pub enum NamingRule<'a> {
    /// After the most connected member (the default).
    MostConnected,
    /// After the most connected member that is not a hub: `hub[i]` says whether graph node `i` is one (see `hub_flags`);
    /// when every member is one, as `MostConnected`.
    HubsExcluded { hub: &'a [bool] },
    /// After the most common value of `value` (by graph node index) among the members, with its share; as `MostConnected`
    /// when no member has a value.
    MostCommon {
        value: &'a dyn Fn(usize) -> Option<String>,
    },
}

/// The most common value among `members` and how many of them have it: ties go to the smaller text.
pub(super) fn most_common(
    members: &[usize],
    value: &dyn Fn(usize) -> Option<String>,
) -> Option<(String, usize)> {
    let mut count: BTreeMap<String, usize> = BTreeMap::new();
    for &m in members {
        if let Some(v) = value(m) {
            *count.entry(v).or_insert(0) += 1;
        }
    }
    let mut best: Option<(String, usize)> = None;
    for (v, c) in count {
        // BTreeMap order is by text, so the first of the largest counts is the smaller text.
        if best.as_ref().is_none_or(|(_, b)| c > *b) {
            best = Some((v, c));
        }
    }
    best
}

/// `value (62 %)`: the share of `count` in `total` as a whole percent, rounded half up (in `u64`: `usize` is 32-bit in WASM).
pub(super) fn with_share(value: &str, count: usize, total: usize) -> String {
    let pct = (count as u64 * 100 + total as u64 / 2) / (total.max(1) as u64);
    format!("{value} ({pct} %)")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_most_common_value_wins_and_a_tie_goes_to_the_smaller_text() {
        let v = ["b", "a", "b", "a", "c"];
        let value = |i: usize| Some(v[i].to_string());
        // a and b twice each: the smaller text, whatever the order of the members.
        assert_eq!(most_common(&[0, 1, 2, 3, 4], &value), Some(("a".into(), 2)));
        assert_eq!(most_common(&[4, 3, 2, 1, 0], &value), Some(("a".into(), 2)));
        assert_eq!(most_common(&[0, 2, 4], &value), Some(("b".into(), 2)));
        // Members without a value count for nothing; no value at all gives none.
        let some = |i: usize| (i != 1).then(|| v[i].to_string());
        assert_eq!(most_common(&[0, 1, 3], &some), Some(("a".into(), 1)));
        assert_eq!(most_common(&[1], &some), None);
    }

    #[test]
    fn the_share_is_a_whole_percent_rounded_half_up() {
        assert_eq!(with_share("x", 5, 8), "x (63 %)");
        assert_eq!(with_share("x", 1, 3), "x (33 %)");
        assert_eq!(with_share("x", 2, 3), "x (67 %)");
        assert_eq!(with_share("x", 3, 3), "x (100 %)");
        assert_eq!(with_share("x", 1, 200), "x (1 %)");
    }
}

/// Which graph nodes (the first `h.real`) are hubs of their container, as `container_clusters` decides when it leaves them
/// out of the clustering: named in `hubs.nodes`, with at least `min_links` links to the other children of their container
/// (by edge weight), or among the `top` share of the container's linked children. The container is the nearest ancestor that
/// is a graph node (not a cluster the overview added), so the answer is the same on the hierarchy before and after
/// clustering. Empty `hubs` flag nothing.
pub fn hub_flags(h: &Hierarchy, hubs: &Hubs) -> Vec<bool> {
    let real = h.real;
    let mut flags = vec![false; real];
    if hubs.is_empty() {
        return flags;
    }
    // The container of a graph node as before the clustering.
    let owner = |mut i: usize| -> Option<usize> {
        while let Some(p) = h.parent[i] {
            if p < real {
                return Some(p);
            }
            i = p;
        }
        None
    };
    // Root first: the ancestors that are graph nodes, then the node.
    let chain = |i: usize| -> Vec<usize> {
        let mut up = vec![i];
        let mut at = i;
        while let Some(p) = owner(at) {
            up.push(p);
            at = p;
        }
        up.reverse();
        up
    };
    let mut strength = vec![0.; real];
    for (&(a, b), &w) in h.edges.iter().zip(&h.weights) {
        if a == b || a >= real || b >= real {
            continue;
        }
        let (ca, cb) = (chain(a), chain(b));
        let common = ca.iter().zip(&cb).take_while(|(x, y)| x == y).count();
        // An edge between a container and its own descendant counts nowhere.
        if let (Some(&x), Some(&y)) = (ca.get(common), cb.get(common)) {
            strength[x] += w;
            strength[y] += w;
        }
    }
    let mut members: BTreeMap<Option<usize>, Vec<usize>> = BTreeMap::new();
    for i in 0..real {
        members.entry(owner(i)).or_default().push(i);
    }
    for list in members.values() {
        for &k in list {
            flags[k] = hubs.nodes.contains(&h.ids[k].to_string())
                || hubs.min_links.is_some_and(|min| strength[k] >= min);
        }
        if let Some(share) = hubs.top.filter(|s| *s > 0.) {
            let mut linked: Vec<usize> =
                list.iter().copied().filter(|&k| strength[k] > 0.).collect();
            linked.stable_sort_by(|&a, &b| strength[b].total_cmp(&strength[a]).then(a.cmp(&b)));
            let take = ((linked.len() as f64 * share.min(1.)).ceil() as usize)
                .max(1)
                .min(linked.len());
            for &k in &linked[..take] {
                flags[k] = true;
            }
        }
    }
    flags
}
