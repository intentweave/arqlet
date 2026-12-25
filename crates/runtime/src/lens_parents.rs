//! Provisional (#908, #909): a lens defined by parent rows.
//!
//! `parents: {nodes: [[nodeId, parentId|null]], containers: [[containerId, parentId|null, label]]}` is the hierarchy of a host
//! whose containers are not nodes of the source graph. The registry keeps the rows typed and sorted by id (`LensDef`; a node row
//! of no parent is no row: the node is at the top), so one hierarchy has one key whatever the order or the way it was built. A
//! request reads them as the `groups` of the same hierarchy (a path of `{id, label}` steps per node), so the answers are those of
//! `groups`; the paths exist for the length of one build only.
//!
//! Beside a graph whose nodes have a `parentId`, the rows replace it in that lens: a node without a row is at the top of the lens,
//! whatever its `parentId` (the groups are built detached from it, `with_detached_group_references`); the source graph and the
//! other lenses are unchanged. `groups` still nests inside the graph's containers.
use arqlet_model::StableSort;
use arqlet_model::{Graph, LensParents, LensParentsDelta};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

const SHAPE: &str =
    "A lens's parents must be {nodes: [[id, parentId]], containers: [[id, parentId, label]]}";

/// The rows sorted by id, without the node rows of no parent; `None` when a node or a container is given twice.
pub(crate) fn normalized(mut rows: LensParents) -> Option<LensParents> {
    rows.nodes.stable_sort();
    rows.containers.stable_sort();
    if rows.nodes.windows(2).any(|w| w[0].0 == w[1].0)
        || rows.containers.windows(2).any(|w| w[0].0 == w[1].0)
    {
        return None;
    }
    rows.nodes.retain(|(_, parent)| parent.is_some());
    Some(rows)
}

/// The `groups` of the rows: node id to its path of `{id, label}` steps from the top container.
/// Without `build` the rows are only checked (a registry check needs no paths: the answer is
/// `Null`).
pub(crate) fn expand(parents: &Value, build: bool) -> Result<Value, String> {
    let rows: LensParents =
        serde_json::from_value(parents.clone()).map_err(|e| format!("{SHAPE}: {e}"))?;
    expand_rows(&rows, build)
}

/// `expand` of typed rows.
pub(crate) fn expand_rows(rows: &LensParents, build: bool) -> Result<Value, String> {
    let mut containers: HashMap<&str, (&Option<String>, &str)> = HashMap::new();
    for (id, parent, label) in &rows.containers {
        if containers.insert(id, (parent, label)).is_some() {
            return Err(format!("The container {id} has two rows"));
        }
    }
    let mut seen: HashSet<&str> = HashSet::new();
    if let Some((id, _)) = rows.nodes.iter().find(|(id, _)| !seen.insert(id)) {
        return Err(format!("The node {id} has two parent rows"));
    }
    if let Some((id, _)) = rows
        .nodes
        .iter()
        .find(|(id, _)| containers.contains_key(id.as_str()))
    {
        return Err(format!(
            "The id {id} is a container of the lens and a node row: a host container is not a node of the graph"
        ));
    }
    let mut paths: HashMap<String, Vec<Value>> = HashMap::new();
    // The path of a container: its ancestors' steps and its own (a chain walked up once; a cycle is refused).
    let mut path_of = |id: &str| -> Result<Vec<Value>, String> {
        let mut chain: Vec<&str> = Vec::new();
        let mut at = Some(id);
        let mut base: Vec<Value> = Vec::new();
        while let Some(c) = at {
            if let Some(known) = paths.get(c) {
                base = known.clone();
                break;
            }
            if chain.len() > containers.len() {
                return Err(format!("The container {id} is its own ancestor"));
            }
            let (parent, _) = containers
                .get(c)
                .ok_or_else(|| format!("The parent {c} is not a container of the lens"))?;
            chain.push(c);
            at = parent.as_deref();
        }
        for c in chain.into_iter().rev() {
            base.push(json!({"id": c, "label": containers[c].1}));
            paths.insert(c.to_string(), base.clone());
        }
        Ok(base)
    };
    for (id, _, _) in &rows.containers {
        path_of(id)?;
    }
    let mut groups = serde_json::Map::new();
    for (node, parent) in &rows.nodes {
        let Some(parent) = parent else { continue };
        if build {
            let path =
                path_of(parent).map_err(|e| format!("The parent row of node {node}: {e}"))?;
            groups.insert(node.clone(), Value::Array(path));
        } else if !containers.contains_key(parent.as_str()) {
            return Err(format!(
                "The parent row of node {node}: The parent {parent} is not a container of the lens"
            ));
        }
    }
    Ok(if build {
        Value::Object(groups)
    } else {
        Value::Null
    })
}

/// A container with the id of a node of the graph is refused (the whole graph, so a lens with a `subgraph` is checked as well).
/// Each node is looked up in the (small) set of the containers: no table of the graph's ids is made.
pub(crate) fn clash<'a>(
    name: &str,
    containers: impl Iterator<Item = &'a str>,
    graph: &Graph,
) -> Result<(), String> {
    let ids: HashSet<&str> = containers.collect();
    if ids.is_empty() {
        return Ok(());
    }
    match graph.nodes.iter().find(|n| ids.contains(n.id.as_str())) {
        Some(n) => Err(clashes(name, &n.id)),
        None => Ok(()),
    }
}

/// The check of the lens a `parentsDelta` made: its rows as rows (parents are containers, no cycle, a node or container once), the
/// rest of the definition as a lens, and the containers the delta adds against the whole graph. `node_at` is the position of a node
/// id in `graph`.
///
/// Provisional (#1134): the rows are checked by what the delta names (`LensRows::fits`); only a delta that does not fit is checked
/// as all rows, for the refusal a full definition would get.
pub(crate) fn check_delta(
    name: &str,
    changed: &crate::views::LensDef,
    delta: &LensParentsDelta,
    graph: &Graph,
    node_at: impl Fn(&str) -> Option<usize>,
) -> Result<(), String> {
    let rows = changed
        .rows()
        .ok_or_else(|| format!("The lens {name} has no parents"))?;
    if !rows.fits(delta) {
        expand_rows(&rows.to_parents(), false).map_err(|e| format!("Overview lens {name}: {e}"))?;
    }
    let rest = changed.rest_value();
    if rest.get("groups").is_some_and(|g| !g.is_null())
        || rest["options"].get("groups").is_some_and(|g| !g.is_null())
    {
        return Err(format!(
            "Overview lens {name} gives groups and parents; give one of them"
        ));
    }
    crate::overview::check_lens_owned(name, rest)?;
    // The first clash in the graph's order, as `clash` names it.
    match delta.containers.iter().filter_map(|c| node_at(&c.0)).min() {
        Some(at) => Err(clashes(name, &graph.nodes[at].id)),
        None => Ok(()),
    }
}

fn clashes(name: &str, id: &str) -> String {
    format!(
        "The container {id} of lens {name} is the id of a node of the graph: a host container is not a node"
    )
}
