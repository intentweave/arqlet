//! Provisional diagnostic (ADR 0035 draft, #257): the border contract of every container, read out of the layered plans, and
//! the comparison of two such readings (before and after a patch). Nothing here is used by a layout pass or written to any
//! output; it exists for tests and measurements (`crates/runtime/examples/border_contract.rs`).
//!
//! A container's *content* is its flow, its ranks without the border and side nodes (order included), its chains and its
//! reversed links. Its *contract* is its border and side nodes by rank and order, as edge ids: where the edges that cross its
//! border sit. A container is *stable* when its content and contract are equal before and after, and so are those of every
//! container below it: its inside could then stay physically fixed as a block. Ids and ordinals only, no floats.
use crate::layered_plan::{AreaPlan, LayeredPlans};
use std::collections::{BTreeMap, BTreeSet};

/// A border node (`b`) or side node (`s`) of an area, by edge.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BorderEntry {
    pub side: bool,
    pub edge: String,
}

/// The reading of one area's plan: content and contract.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AreaContract {
    pub vertical: bool,
    pub reversed: bool,
    /// The ranks without border and side nodes, in order; ranks left empty by that are dropped.
    pub ranks: Vec<Vec<String>>,
    pub chains: BTreeMap<(String, String), Vec<String>>,
    pub reversed_links: BTreeSet<(String, String)>,
    /// By rank index, the border and side nodes of that rank in order.
    pub border: Vec<(usize, Vec<BorderEntry>)>,
}

impl AreaContract {
    /// The content alone (flow, ranks, chains, reversed links).
    pub fn content(&self) -> impl PartialEq + '_ {
        (
            self.vertical,
            self.reversed,
            &self.ranks,
            &self.chains,
            &self.reversed_links,
        )
    }

    /// The content with the order inside a rank ignored: the membership of the ranks.
    pub fn membership(&self) -> impl PartialEq {
        let ranks: Vec<BTreeSet<String>> = self
            .ranks
            .iter()
            .map(|r| r.iter().cloned().collect())
            .collect();
        (self.vertical, self.reversed, ranks, self.chains.clone())
    }
}

/// Reads the contract of one area's plan.
pub fn contract_of(plan: &AreaPlan) -> AreaContract {
    let skip: BTreeSet<&String> = plan.borders.values().chain(plan.sides.values()).collect();
    let by_dummy: BTreeMap<&String, BorderEntry> = plan
        .borders
        .iter()
        .map(|(e, d)| (d, (false, e)))
        .chain(plan.sides.iter().map(|(e, d)| (d, (true, e))))
        .map(|(d, (side, e))| {
            (
                d,
                BorderEntry {
                    side,
                    edge: e.clone(),
                },
            )
        })
        .collect();
    let ranks = plan
        .ranks
        .iter()
        .map(|r| {
            r.iter()
                .filter(|e| !skip.contains(e))
                .cloned()
                .collect::<Vec<_>>()
        })
        .filter(|r| !r.is_empty())
        .collect();
    let border = plan
        .ranks
        .iter()
        .enumerate()
        .map(|(i, r)| {
            (
                i,
                r.iter()
                    .filter_map(|e| by_dummy.get(e).cloned())
                    .collect::<Vec<_>>(),
            )
        })
        .filter(|(_, r)| !r.is_empty())
        .collect();
    AreaContract {
        vertical: plan.vertical,
        reversed: plan.reversed,
        ranks,
        chains: plan.chains.clone(),
        reversed_links: plan.reversed_links.clone(),
        border,
    }
}

/// The contracts of all areas of a layout's plans, by area (`"<root>"` for the top level).
pub fn contracts(plans: &LayeredPlans) -> BTreeMap<String, AreaContract> {
    plans
        .iter()
        .map(|(area, plan)| (area.clone(), contract_of(plan)))
        .collect()
}

/// What two readings share. Only areas present in both are compared; the root is counted like any other.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Stability {
    pub compared: usize,
    pub content: BTreeSet<String>,
    pub membership: BTreeSet<String>,
    pub contract: BTreeSet<String>,
    /// Content and contract equal.
    pub both: BTreeSet<String>,
    /// `both`, and the same for every area below (by `parent_of`).
    pub subtree: BTreeSet<String>,
}

/// Compares two readings. `parent_of` gives every node's area (`"<root>"` for the top level), as `hierarchical_sweep` takes
/// it; an area's own id is a node there, so the areas below `A` are those whose chain of parents reaches `A`.
pub fn compare(
    before: &BTreeMap<String, AreaContract>,
    after: &BTreeMap<String, AreaContract>,
    parent_of: &BTreeMap<String, String>,
) -> Stability {
    let mut s = Stability::default();
    for (area, b) in before {
        let Some(a) = after.get(area) else { continue };
        s.compared += 1;
        let same_content = b.content() == a.content();
        let same_contract = b.border == a.border;
        if same_content {
            s.content.insert(area.clone());
        }
        if b.membership() == a.membership() {
            s.membership.insert(area.clone());
        }
        if same_contract {
            s.contract.insert(area.clone());
        }
        if same_content && same_contract {
            s.both.insert(area.clone());
        }
    }
    // An area that is not stable spoils every area above it. Areas present on one side only count as changed.
    let mut spoiled: BTreeSet<&str> = BTreeSet::new();
    for area in before.keys().chain(after.keys()) {
        if s.both.contains(area) {
            continue;
        }
        let mut cur = Some(area.as_str());
        while let Some(c) = cur {
            if !spoiled.insert(c) && c != area.as_str() {
                break;
            }
            cur = parent_of.get(c).map(String::as_str);
        }
    }
    s.subtree = s
        .both
        .iter()
        .filter(|a| !spoiled.contains(a.as_str()))
        .cloned()
        .collect();
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use arqlet_model::{Graph, LayoutOptions};

    fn ids(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    /// Root with the containers C and D; C holds c1 -> c2 and an edge leaving by a border node, D holds d1 -> d2.
    fn plans(extra_in_c: bool) -> (LayeredPlans, BTreeMap<String, String>) {
        let mut plans = LayeredPlans::new();
        plans.insert(
            "<root>".into(),
            AreaPlan {
                ranks: vec![ids(&["C", "D"])],
                ..Default::default()
            },
        );
        let mut c_ranks = vec![ids(&["c1"]), ids(&["c2", "b1"])];
        if extra_in_c {
            c_ranks[1].insert(1, "c3".into());
        }
        plans.insert(
            "C".into(),
            AreaPlan {
                ranks: c_ranks,
                chains: BTreeMap::from([(("c1".into(), "c2".into()), vec![])]),
                borders: BTreeMap::from([("e1".into(), "b1".into())]),
                ..Default::default()
            },
        );
        plans.insert(
            "D".into(),
            AreaPlan {
                ranks: vec![ids(&["d1"]), ids(&["d2"])],
                chains: BTreeMap::from([(("d1".into(), "d2".into()), vec![])]),
                ..Default::default()
            },
        );
        let parent_of = [("C", "<root>"), ("D", "<root>"), ("<root>", "<root>")]
            .into_iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect();
        (plans, parent_of)
    }

    #[test]
    fn the_same_plans_give_an_identical_contract_and_everything_is_stable() {
        let (p, parent_of) = plans(false);
        let (a, b) = (contracts(&p), contracts(&p));
        assert_eq!(a, b);
        let s = compare(&a, &b, &parent_of);
        assert_eq!(s.compared, 3);
        assert_eq!(s.subtree.len(), 3);
        // The border node is read as a contract entry, not as content.
        assert_eq!(a["C"].ranks, vec![ids(&["c1"]), ids(&["c2"])]);
        assert_eq!(
            a["C"].border,
            vec![(
                1,
                vec![BorderEntry {
                    side: false,
                    edge: "e1".into()
                }]
            )]
        );
    }

    #[test]
    fn a_patch_inside_a_container_leaves_the_untouched_container_stable() {
        let (before, parent_of) = plans(false);
        let (after, _) = plans(true);
        let s = compare(&contracts(&before), &contracts(&after), &parent_of);
        assert!(!s.content.contains("C"));
        // The border lanes of C did not move (the border node keeps its rank; only c3 joined the rank).
        assert!(s.membership.is_empty() || !s.membership.contains("C"));
        assert!(s.both.contains("D") && s.subtree.contains("D"));
        // C changed, so the root (which holds C's box) is not stable as a block either.
        assert!(!s.subtree.contains("C") && !s.subtree.contains("<root>"));
        assert!(s.content.contains("<root>"));
    }

    fn graph() -> Graph {
        let mut nodes = vec![];
        let mut edges = vec![];
        for p in 0..4 {
            nodes.push(serde_json::json!({"id": format!("p{p}"), "kind": "k", "label": "p"}));
            for f in 0..3 {
                let f = format!("p{p}f{f}");
                nodes.push(serde_json::json!({"id": f, "kind": "k", "label": "f", "parentId": format!("p{p}")}));
                for s in 0..4 {
                    nodes.push(serde_json::json!({"id": format!("{f}s{s}"), "kind": "k", "label": "s", "parentId": f}));
                    if s > 0 {
                        edges.push(serde_json::json!({"id": format!("{f}e{s}"), "kind": "e",
                            "source": format!("{f}s{}", s - 1), "target": format!("{f}s{s}")}));
                    }
                }
            }
            if p > 0 {
                edges.push(serde_json::json!({"id": format!("x{p}"), "kind": "e",
                    "source": format!("p{}f0s0", p - 1), "target": format!("p{p}f1s3")}));
            }
        }
        serde_json::from_value(serde_json::json!({"nodes": nodes, "edges": edges})).unwrap()
    }

    fn parents(g: &Graph) -> BTreeMap<String, String> {
        g.nodes
            .iter()
            .map(|n| {
                (
                    n.id.clone(),
                    n.parent_id.clone().unwrap_or_else(|| "<root>".into()),
                )
            })
            .collect()
    }

    #[test]
    fn a_real_layout_is_read_the_same_twice_and_when_four_threads_read_it_at_once() {
        // The layout core takes no thread count (it is synchronous); the runtime's `threads` only runs independent jobs side by
        // side. So the check is that concurrent runs of the layout give the contract of a serial one.
        let g = graph();
        let options = LayoutOptions::default();
        let read = || contracts(&crate::layered_plans(&g, &options));
        let one = read();
        assert!(one.len() > 4);
        assert_eq!(one, read());
        let concurrent: Vec<_> = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..4).map(|_| scope.spawn(read)).collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        });
        for c in &concurrent {
            assert_eq!(&one, c);
        }
        let s = compare(&one, &concurrent[0], &parents(&g));
        assert_eq!(s.subtree.len(), one.len());
    }

    #[test]
    fn a_patch_in_one_file_leaves_untouched_containers_stable_where_the_plan_stays_stable() {
        let g = graph();
        let options = LayoutOptions::default();
        let before = contracts(&crate::layered_plans(&g, &options));
        let mut patched = g.clone();
        let mut value = serde_json::to_value(&patched).unwrap();
        value["nodes"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!({"id": "new", "kind": "k", "label": "n", "parentId": "p0f0"}));
        value["edges"].as_array_mut().unwrap().push(
            serde_json::json!({"id": "enew", "kind": "e", "source": "new", "target": "p0f0s1"}),
        );
        patched = serde_json::from_value(value).unwrap();
        let after = contracts(&crate::layered_plans(&patched, &options));
        let s = compare(&before, &after, &parents(&patched));
        // The patched file changed, and so did the areas above it.
        assert!(
            !s.subtree.contains("p0f0")
                && !s.subtree.contains("p0")
                && !s.subtree.contains("<root>")
        );
        // Membership of the untouched areas is kept in this plan; the order is the part that may move (ADR 0035), so only
        // the membership is asserted for every untouched area.
        for area in before.keys() {
            if area != "p0f0" && area != "p0" && area != "<root>" {
                assert!(s.membership.contains(area), "{area}");
            }
        }
    }
}
