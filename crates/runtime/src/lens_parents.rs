//! Provisional (#908, #909): a lens defined by parent rows.
//!
//! `parents: {nodes: [[nodeId, parentId|null]], containers: [[containerId, parentId|null, label]]}` is the hierarchy of a host
//! whose containers are not nodes of the source graph. The registry keeps the rows (sorted by id, so one hierarchy has one text
//! and one key whatever the order or the way it was built); a request reads them as the `groups` of the same hierarchy (a path of
//! `{id, label}` steps per node), so the answers are those of `groups`. The paths exist for the length of the request only.
//!
//! A node row of a node that has a `parentId` in the source graph is refused (by node id): the lens hierarchy would have to
//! replace the source's, and `groups` nests inside it. Use a graph without `parentId` for these nodes.
use arqlet_model::{Graph, LensParents, LensParentsDelta};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap};

const SHAPE: &str =
    "A lens's parents must be {nodes: [[id, parentId]], containers: [[id, parentId, label]]}";

/// The rows of a lens definition, sorted by id (a definition without `parents` is unchanged). Refuses a row that is given twice.
pub(crate) fn normalize(definition: &mut Value) -> Result<(), String> {
    let Some(raw) = definition.get("parents").filter(|p| !p.is_null()) else {
        return Ok(());
    };
    let mut rows: LensParents =
        serde_json::from_value(raw.clone()).map_err(|e| format!("{SHAPE}: {e}"))?;
    rows.nodes.sort();
    rows.containers.sort();
    if let Some(w) = rows.nodes.windows(2).find(|w| w[0].0 == w[1].0) {
        return Err(format!("The node {} has two parent rows", w[0].0));
    }
    if let Some(w) = rows.containers.windows(2).find(|w| w[0].0 == w[1].0) {
        return Err(format!("The container {} has two rows", w[0].0));
    }
    definition["parents"] = serde_json::to_value(rows).map_err(|e| e.to_string())?;
    Ok(())
}

/// The `groups` of the rows: node id to its path of `{id, label}` steps from the top container. With the graph, a node row of a node
/// that has a `parentId` there is refused. Without `build` the rows are only checked (a registry check needs no paths: the answer is
/// `Null`).
pub(crate) fn expand(parents: &Value, graph: Option<&Graph>, build: bool) -> Result<Value, String> {
    let rows: LensParents =
        serde_json::from_value(parents.clone()).map_err(|e| format!("{SHAPE}: {e}"))?;
    let mut containers: HashMap<&str, (&Option<String>, &str)> = HashMap::new();
    for (id, parent, label) in &rows.containers {
        if containers.insert(id, (parent, label)).is_some() {
            return Err(format!("The container {id} has two rows"));
        }
    }
    let mut seen: BTreeSet<&str> = BTreeSet::new();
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
    if let Some(graph) = graph {
        let listed: BTreeSet<&str> = rows.nodes.iter().map(|(n, _)| n.as_str()).collect();
        if let Some(n) = graph
            .nodes
            .iter()
            .find(|n| n.parent_id.is_some() && listed.contains(n.id.as_str()))
        {
            return Err(format!(
                "The lens gives node {} a parent row, and the graph gives it a parentId: a lens's parents do not replace the graph's",
                n.id
            ));
        }
    }
    Ok(if build {
        Value::Object(groups)
    } else {
        Value::Null
    })
}

/// The definition after a `parentsDelta` entry: the rows of `old` without the removed ones, with the given ones.
pub(crate) fn apply_delta(name: &str, old: Option<Value>, delta: &Value) -> Result<Value, String> {
    let delta: LensParentsDelta = serde_json::from_value(delta.clone()).map_err(|e| {
        format!("The parentsDelta of lens {name} must be {{nodes?, removeNodes?, containers?, removeContainers?}}: {e}")
    })?;
    let mut definition = old.ok_or_else(|| {
        format!("The lens {name} is not registered: a parentsDelta changes a registered lens")
    })?;
    let current = definition
        .get("parents")
        .filter(|p| !p.is_null())
        .ok_or_else(|| {
            format!("The lens {name} has no parents: a parentsDelta changes a lens defined by parent rows")
        })?;
    let rows: LensParents = serde_json::from_value(current.clone()).map_err(|e| e.to_string())?;
    let mut nodes: BTreeMap<String, Option<String>> = rows.nodes.into_iter().collect();
    let mut containers: BTreeMap<String, (Option<String>, String)> = rows
        .containers
        .into_iter()
        .map(|(i, p, l)| (i, (p, l)))
        .collect();
    for id in &delta.remove_nodes {
        nodes.remove(id);
    }
    for id in &delta.remove_containers {
        containers.remove(id);
    }
    nodes.extend(delta.nodes);
    containers.extend(delta.containers.into_iter().map(|(i, p, l)| (i, (p, l))));
    definition["parents"] = serde_json::to_value(LensParents {
        nodes: nodes.into_iter().collect(),
        containers: containers
            .into_iter()
            .map(|(i, (p, l))| (i, p, l))
            .collect(),
    })
    .map_err(|e| e.to_string())?;
    Ok(definition)
}
