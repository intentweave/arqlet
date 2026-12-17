//! Provisional (#886): what changed since a revision of the source, as marks. `changesSince` with `marks: true` answers the
//! nodes and edges that were added, changed or removed since the sequence `since`, by id (sorted bytewise), from the change groups
//! after it: nothing of the graph is read, so the cost follows the size of the change, not of the graph.
//!
//! The groups name what a write said; what a removal took with it they do not (the nodes below a removed node, the edges at
//! removed nodes). A write that removes nodes therefore records those ids beside its group (`Cascade`, found against the graph the
//! write was made on: one pass over it, only for a write that removes nodes and only once a host has asked for marks, so other hosts
//! pay nothing). The marks net out a sequence of writes:
//! added then removed is nothing; removed then added, or changed, is changed; added then changed is added; changed then removed is
//! removed. A property change (`set`, `unset` of a payload) marks the id changed. A removed item is listed by id only: its last
//! geometry is in the scene the host drew before (`sceneDiff` of the view controller names it the same way).
//!
//! `clear` and `dropKeys` of the content name no id, so a write that has them records the ids whose properties it took (also only once
//! marks were asked for). `loaded` and `evict` are not data changes and mark nothing: they say what the session holds in memory of
//! content its host keeps (loading and giving back), not what the content is.
//!
//! What a write took along is kept beside the change group, in a budget of its own (`MARKS_MAX_BYTES` in the change log), not in the
//! log's: a large removal cannot make the log forget its groups. One that does not fit is dropped, and its range refused for marks only.
//!
//! Not netted by value: an item changed and changed back is still marked changed, and a payload on an id the graph does not
//! have marks it (the content model keeps such properties).
use arqlet_model::read::GraphRef;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};

/// Why what a write took along was not recorded: marks over a range with such a group are refused, by this reason.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Unknown {
    /// The write was made before a host asked for marks (the first request arms the recording).
    NotArmed,
    /// The session held no graph to find it in, or only the compact base (which has no node table to walk).
    NoGraph,
    /// It was more than the log keeps for marks (`MARKS_MAX_BYTES`), or the log gave it up to stay within that.
    TooLarge,
}

impl Unknown {
    fn reason(self) -> &'static str {
        match self {
            Unknown::NotArmed => "a write in this range removed nodes or content before marks were asked for, so what it took along was not recorded (ask for marks at the baseline: the first request arms the recording)",
            Unknown::NoGraph => "a write in this range removed nodes in a session that holds no flat graph (none, or the compact base), so what it took along could not be found",
            Unknown::TooLarge => "a write in this range took along more than the log keeps for marks (it is kept apart from the change log, within a budget of its own), so it was not kept: the marks of this range are refused, the change groups themselves are all still held",
        }
    }
}

/// What a write took with it, besides the ids it names: the nodes and edges a removal of nodes took along, and the nodes and edges
/// whose properties a `clear` or `dropKeys` of the content took. Kept beside the change group, outside the change log's own budget.
#[derive(Clone, Debug, Default)]
pub struct Cascade {
    /// The nodes below a removed node.
    pub nodes: Vec<String>,
    /// The edges at a removed node (or below it).
    pub edges: Vec<String>,
    /// The nodes that lost properties to a `clear` or `dropKeys`.
    pub content_nodes: Vec<String>,
    /// The edges that lost properties to a `clear` or `dropKeys`.
    pub content_edges: Vec<String>,
    /// Why they were not found, if so: marks over this group are refused.
    pub unknown: Option<Unknown>,
}

type NodeRow<'a> = (&'a str, Option<&'a str>);
type EdgeRow<'a> = (&'a str, &'a str, Option<&'a str>);

impl Cascade {
    /// The heap the ids hold (estimated).
    pub fn heap(&self) -> usize {
        self.nodes
            .iter()
            .chain(&self.edges)
            .chain(&self.content_nodes)
            .chain(&self.content_edges)
            .map(|s| s.len() + 32)
            .sum()
    }

    /// A cascade that says why it is not known.
    pub fn unknown(why: Unknown) -> Cascade {
        Cascade {
            unknown: Some(why),
            ..Default::default()
        }
    }

    /// The cascade of `patch` (the JSON of a `GraphPatch`) on `graph`: empty without `removeNodes`. `graph` is the graph before the
    /// write, or the reason there is none to read.
    pub fn of(patch: &Value, graph: Result<GraphRef<'_>, Unknown>) -> Cascade {
        let named: HashSet<&str> = strings(&patch["removeNodes"]).collect();
        if named.is_empty() {
            return Cascade::default();
        }
        let graph = match graph {
            Ok(graph) => graph,
            Err(why) => return Cascade::unknown(why),
        };
        let (nodes, edges): (Vec<NodeRow>, Vec<EdgeRow>) = match graph {
            GraphRef::Flat(g) => (
                g.nodes
                    .iter()
                    .map(|n| (n.id.as_str(), n.parent_id.as_deref()))
                    .collect(),
                g.edges
                    .iter()
                    .map(|e| (e.id.as_str(), e.source.as_str(), e.target.as_deref()))
                    .collect(),
            ),
            GraphRef::Chunked(g) => (
                g.nodes()
                    .iter()
                    .map(|n| (n.id.as_str(), n.parent_id.as_deref()))
                    .collect(),
                g.edges()
                    .iter()
                    .map(|e| (e.id.as_str(), e.source.as_str(), e.target.as_deref()))
                    .collect(),
            ),
        };
        let parent: HashMap<&str, Option<&str>> = nodes.iter().copied().collect();
        let gone: HashSet<&str> = nodes
            .iter()
            .filter(|(id, _)| {
                let mut at = Some(*id);
                while let Some(x) = at {
                    if named.contains(x) {
                        return true;
                    }
                    at = parent.get(x).copied().flatten();
                }
                false
            })
            .map(|(id, _)| *id)
            .collect();
        Cascade {
            nodes: gone
                .iter()
                .filter(|id| !named.contains(**id))
                .map(|s| s.to_string())
                .collect(),
            edges: edges
                .iter()
                .filter(|(_, s, t)| gone.contains(s) || t.is_some_and(|t| gone.contains(t)))
                .map(|(id, _, _)| id.to_string())
                .collect(),
            ..Default::default()
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum State {
    Added,
    Changed,
    Removed,
}

/// The marks of one kind of item, netted over the writes in order.
#[derive(Default)]
struct Side(BTreeMap<String, State>);

impl Side {
    fn add(&mut self, id: &str) {
        let next = match self.0.get(id) {
            Some(State::Removed) => State::Changed,
            _ => State::Added,
        };
        self.0.insert(id.to_string(), next);
    }
    fn change(&mut self, id: &str) {
        if !matches!(self.0.get(id), Some(State::Added | State::Removed)) {
            self.0.insert(id.to_string(), State::Changed);
        }
    }
    fn remove(&mut self, id: &str) {
        if self.0.get(id) == Some(&State::Added) {
            self.0.remove(id);
        } else {
            self.0.insert(id.to_string(), State::Removed);
        }
    }
    fn answer(&self) -> Value {
        let of = |state| -> Vec<&String> {
            self.0
                .iter()
                .filter(|(_, s)| **s == state)
                .map(|(id, _)| id)
                .collect()
        };
        json!({"added": of(State::Added), "changed": of(State::Changed), "removed": of(State::Removed)})
    }
}

fn strings(v: &Value) -> impl Iterator<Item = &str> {
    v.as_array().into_iter().flatten().filter_map(Value::as_str)
}

fn ids(v: &Value) -> impl Iterator<Item = &str> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|i| i["id"].as_str())
}

/// The marks of the groups, in order, as `{nodes, edges}`; an error when a group's cascade is unknown.
pub fn marks<'a>(groups: impl Iterator<Item = (&'a Value, &'a Cascade)>) -> Result<Value, String> {
    let (mut nodes, mut edges) = (Side::default(), Side::default());
    for (group, cascade) in groups {
        if let Some(why) = cascade.unknown {
            return Err(why.reason().into());
        }
        let patch = &group["patch"];
        // The order a patch applies in: changes, removals (with what they take), additions.
        for id in ids(&patch["changeNodes"]) {
            nodes.change(id);
        }
        for id in ids(&patch["changeEdges"]) {
            edges.change(id);
        }
        for id in strings(&patch["removeNodes"]).chain(cascade.nodes.iter().map(String::as_str)) {
            nodes.remove(id);
        }
        for id in strings(&patch["removeEdges"]).chain(cascade.edges.iter().map(String::as_str)) {
            edges.remove(id);
        }
        for id in ids(&patch["nodes"]) {
            nodes.add(id);
        }
        // An edge without a target is left out by the patch, as at an import.
        for e in patch["edges"].as_array().into_iter().flatten() {
            if let (Some(id), false) = (e["id"].as_str(), e["target"].is_null()) {
                edges.add(id);
            }
        }
        let payload = &group["payload"];
        for (part, side) in [("nodes", &mut nodes), ("edges", &mut edges)] {
            for kind in ["set", "unset"] {
                for id in payload[kind][part]
                    .as_object()
                    .into_iter()
                    .flat_map(|m| m.keys())
                {
                    side.change(id);
                }
            }
        }
        // `clear` and `dropKeys` name no id: the rows they took were found when the write was made.
        for id in &cascade.content_nodes {
            nodes.change(id);
        }
        for id in &cascade.content_edges {
            edges.change(id);
        }
    }
    Ok(json!({"nodes": nodes.answer(), "edges": edges.answer()}))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The reason a range is refused is the reason the group has, not always "before marks were asked for".
    #[test]
    fn each_unknown_cascade_gives_its_own_reason() {
        let group = json!({"patch": {"removeNodes": ["a"]}});
        let reason = |why| {
            let cascade = Cascade::of(&group["patch"], Err(why));
            marks([(&group, &cascade)].into_iter()).unwrap_err()
        };
        assert!(reason(Unknown::NotArmed).contains("before marks were asked for"));
        assert!(reason(Unknown::NoGraph).contains("no flat graph"));
        assert!(!reason(Unknown::NoGraph).contains("before marks were asked for"));
        assert!(reason(Unknown::TooLarge).contains("budget of its own"));
    }
}
