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
        Some(n) => Err(format!(
            "The container {} of lens {name} is the id of a node of the graph: a host container is not a node",
            n.id
        )),
        None => Ok(()),
    }
}

/// The rows of `old` without the removed ones, with the given ones, as a merge of sorted rows (an id given in the delta replaces the
/// old row; a node row of no parent is no row). A delta that lists an id twice (in `nodes` or in `containers`) is refused, as the
/// full definition is.
pub(crate) fn merged(old: &LensParents, delta: &LensParentsDelta) -> Result<LensParents, String> {
    let mut nodes = delta.nodes.clone();
    nodes.stable_sort();
    if let Some(w) = nodes.windows(2).find(|w| w[0].0 == w[1].0) {
        return Err(format!("The node {} has two parent rows", w[0].0));
    }
    let mut containers = delta.containers.clone();
    containers.stable_sort();
    if let Some(w) = containers.windows(2).find(|w| w[0].0 == w[1].0) {
        return Err(format!("The container {} has two rows", w[0].0));
    }
    let gone_nodes: HashSet<&str> = delta.remove_nodes.iter().map(String::as_str).collect();
    let gone_containers: HashSet<&str> =
        delta.remove_containers.iter().map(String::as_str).collect();
    let out_nodes = merge(&old.nodes, nodes, |r| &r.0, &gone_nodes)
        .into_iter()
        .filter(|(_, parent)| parent.is_some())
        .collect();
    let out_containers = merge(&old.containers, containers, |r| &r.0, &gone_containers);
    Ok(LensParents {
        nodes: out_nodes,
        containers: out_containers,
    })
}

/// A merge of the sorted `old` (without the ids in `gone`) and the sorted `added`; an id in both is the added one.
fn merge<T: Clone>(
    old: &[T],
    added: Vec<T>,
    id: impl Fn(&T) -> &String,
    gone: &HashSet<&str>,
) -> Vec<T> {
    let mut out = Vec::with_capacity(old.len() + added.len());
    let mut added = added.into_iter().peekable();
    for row in old {
        while let Some(next) = added.next_if(|a| id(a) < id(row)) {
            out.push(next);
        }
        if let Some(same) = added.next_if(|a| id(a) == id(row)) {
            out.push(same);
        } else if !gone.contains(id(row).as_str()) {
            out.push(row.clone());
        }
    }
    out.extend(added);
    out
}

/// The check of the lens a `parentsDelta` made: its rows as rows (parents are containers, no cycle, a node or container once), the
/// rest of the definition as a lens, and the containers the delta adds against the whole graph.
pub(crate) fn check_delta(
    name: &str,
    changed: &crate::views::LensDef,
    delta: &LensParentsDelta,
    graph: &Graph,
) -> Result<(), String> {
    let rows = changed
        .rows()
        .ok_or_else(|| format!("The lens {name} has no parents"))?;
    expand_rows(rows, false).map_err(|e| format!("Overview lens {name}: {e}"))?;
    let rest = changed.rest_value();
    if rest.get("groups").is_some_and(|g| !g.is_null())
        || rest["options"].get("groups").is_some_and(|g| !g.is_null())
    {
        return Err(format!(
            "Overview lens {name} gives groups and parents; give one of them"
        ));
    }
    crate::overview::check_lens_owned(name, rest)?;
    clash(name, delta.containers.iter().map(|c| c.0.as_str()), graph)
}
