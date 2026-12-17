//! Provisional (#296, ADR 0034 addendum): the option `naming` of an overview, how a community is named.
//!
//! Unset: after its most connected member (what every overview did before). `"hubs-excluded"`, `"parent"` and
//! `"property:<key>"` are read here and applied to the labels of the clusters after the layout; they never change the
//! clusters or their places. The option is part of the hierarchy key (only when given, so the key of a request without it is the
//! one it was), and of the result cache's key through the request's options.
use arqlet_layout::overview::{self, naming::NamingRule, Hierarchy, Hubs};
use arqlet_model::Graph;
use serde_json::Value;

/// The share of the most linked children of a container `hubs-excluded` takes for hubs when the request names none.
pub(super) const DEFAULT_HUB_SHARE: f64 = 0.05;

/// A naming rule as the request gives it.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Rule {
    HubsExcluded,
    Parent,
    /// A node property: `kind`, `label` or `parentId` (the overview reads the graph, not the host's payload).
    Property(String),
}

/// The rule `options.naming` gives, `None` when it is not there. A rule that is not one of the three is refused.
pub(super) fn rule_of(v: &Value) -> Result<Option<Rule>, String> {
    let Some(value) = v["options"].get("naming").filter(|n| !n.is_null()) else {
        return Ok(None);
    };
    let text = value.as_str().ok_or(
        "Overview option naming must be \"hubs-excluded\", \"parent\" or \"property:<key>\"",
    )?;
    match text {
        "hubs-excluded" => Ok(Some(Rule::HubsExcluded)),
        "parent" => Ok(Some(Rule::Parent)),
        _ => match text.strip_prefix("property:") {
            Some(key @ ("kind" | "label" | "parentId")) => Ok(Some(Rule::Property(key.into()))),
            Some(key) => Err(format!(
                "Overview option naming property:{key} is not available: the overview names by a property of the graph's nodes (kind, label or parentId), not by the host's payload"
            )),
            None => Err(format!(
                "Overview option naming \"{text}\" is not a rule: use \"hubs-excluded\", \"parent\" or \"property:<key>\""
            )),
        },
    }
}

/// The request's `hubs` (those `hierarchy_of` leaves out of the clustering), as the layout reads them.
pub(super) fn hubs(v: &Value) -> Result<Hubs, String> {
    match v["options"].get("hubs") {
        Some(h) => {
            let hubs: arqlet_model::CommunityHubs = serde_json::from_value(h.clone())
                .map_err(|e| format!("Overview option hubs must be {{minLinks?, nodes?}}: {e}"))?;
            Ok(crate::hubs_of(&hubs))
        }
        None => Ok(Hubs::default()),
    }
}

/// The name of a source node: its label, else its id.
fn name_of(graph: &Graph, i: usize) -> String {
    let node = &graph.nodes[i];
    if node.label.is_empty() {
        node.id.clone()
    } else {
        node.label.clone()
    }
}

/// Provisional (#908): the hierarchy of a lens of parent rows, which replaces the graph's `parentId` for the rules that read it: the
/// parent of each node of the graph (and of the groups) as an index, in the nodes of `grouped`.
pub(super) struct LensTree<'a> {
    pub parents: &'a [Option<usize>],
    pub grouped: &'a super::Grouped,
}

/// The labels of the clusters the overview added, under `rule` (`None`: the default naming). `source` is the graph the
/// overview was made from: the hierarchy's first `h.real` nodes are its nodes, then the groups and references the lens added,
/// which have no source node (and so no value). `hubs` are the request's own, else the share `DEFAULT_HUB_SHARE`.
pub(super) fn cluster_labels(
    h: &Hierarchy,
    labels: &[&str],
    rule: Option<&Rule>,
    source: &Graph,
    lens: Option<&LensTree>,
    hubs: &Hubs,
) -> Vec<String> {
    let Some(rule) = rule else {
        return overview::cluster_labels(h, labels);
    };
    let known = source.nodes.len().min(h.real);
    match rule {
        Rule::HubsExcluded => {
            let default = Hubs {
                top: Some(DEFAULT_HUB_SHARE),
                ..Hubs::default()
            };
            let hub = overview::naming::hub_flags(h, if hubs.is_empty() { &default } else { hubs });
            overview::cluster_labels_with(h, labels, &NamingRule::HubsExcluded { hub: &hub })
        }
        Rule::Parent | Rule::Property(_) => {
            let by_id = id_index(source);
            let value = |i: usize| -> Option<String> {
                if i >= known {
                    return None;
                }
                value_of(rule, source, &by_id, i, lens)
            };
            overview::cluster_labels_with(h, labels, &NamingRule::MostCommon { value: &value })
        }
    }
}

/// The index of every source node by id (the last of equal ids, as the model resolves them), to find a parent.
pub(super) fn id_index(source: &Graph) -> std::collections::BTreeMap<&str, usize> {
    source
        .nodes
        .iter()
        .enumerate()
        .map(|(i, n)| (n.id.as_str(), i))
        .collect()
}

/// The value of source node `i` under a rule that is a partition (`parent`, `property:<key>`), `None` for another rule or no value.
pub(super) fn value_of(
    rule: &Rule,
    source: &Graph,
    by_id: &std::collections::BTreeMap<&str, usize>,
    i: usize,
    lens: Option<&LensTree>,
) -> Option<String> {
    let node = &source.nodes[i];
    if let (Some(lens), Rule::Parent | Rule::Property(_)) = (lens, rule) {
        // The lens's own parent, a group of the rows (named by its label): not the graph's `parentId`.
        let parent = lens
            .parents
            .get(i)
            .copied()
            .flatten()
            .map(|p| lens.grouped.node(p));
        return match rule {
            Rule::Parent => parent.map(|p| {
                if p.label.is_empty() {
                    p.id.clone()
                } else {
                    p.label.clone()
                }
            }),
            Rule::Property(key) if key == "kind" => Some(node.kind.clone()),
            Rule::Property(key) if key == "label" => Some(name_of(source, i)),
            _ => parent.map(|p| p.id.clone()),
        };
    }
    match rule {
        Rule::Parent => node.parent_id.as_deref().map(|p| {
            by_id
                .get(p)
                .map_or_else(|| p.to_string(), |&at| name_of(source, at))
        }),
        Rule::Property(key) => match key.as_str() {
            "kind" => Some(node.kind.clone()),
            "label" => Some(name_of(source, i)),
            _ => node.parent_id.clone(),
        },
        Rule::HubsExcluded => None,
    }
}
