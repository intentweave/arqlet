//! Provisional (view details): the `details` operation. What the engine knows about a node or an edge of the current
//! view and the host cannot see in the scene: the containers above a node, what a collapsed box holds, the box that shows
//! a hidden node, and for a drawn line the edges of the source graph it stands for in either direction. Domain attributes
//! stay with the host, which looks them up by id. Read only: the snapshot is not changed.
use crate::guard::Steps;
use crate::reads::Reads;
use crate::trace::{answered, kept_reads, navigable, CacheRef, ViewMap};
use arqlet_model::math::PortableMath;
use arqlet_model::{
    DetailsAnswer, EdgeDetails, GraphRead, LineDetails, NodeDetails, Rect, Snapshot,
};
use serde_json::{json, Value};
use std::collections::BTreeMap;

/// How many edge ids a line's details list in each direction unless the request says otherwise (`limit`).
const DEFAULT_LIMIT: usize = 50;

pub fn details_response(v: &Value) -> Value {
    match details_answer(v).and_then(|answer| answered(&answer)) {
        Ok(result) => result,
        Err(error) => json!({"ok": false, "error": error}),
    }
}

/// The details of the request `v` (`nodeId` or `edgeId`, optional `limit`) on a snapshot the caller holds (a session's).
pub fn details_on(snapshot: &Snapshot, v: &Value) -> Result<Value, String> {
    details_on_with(snapshot, v, None)
}

/// `details_on` with the session's content (ADR 0023, R1): the node's or edge's properties, and the content's revision.
pub fn details_on_with(
    snapshot: &Snapshot,
    v: &Value,
    content: Option<&crate::content::Content>,
) -> Result<Value, String> {
    details_with(snapshot, v, content, None)
}

/// `details_on_with` for a session (#352): answered from the structures the session keeps (`reads`) where it can, so that the
/// cost follows the answer (and the view) and not the graph; the answer is the one `details_on_with` gives.
pub fn details_cached(
    snapshot: &Snapshot,
    v: &Value,
    content: &crate::content::Content,
    cache: &mut crate::query::QueryCache,
) -> Result<Value, String> {
    // The groupings of a node under a grouping priority and properties loaded on demand read the whole graph (see `details_with`).
    let whole_path = content.loaded.is_some()
        || (v["nodeId"].is_string()
            && !arqlet_model::grouping::is_default(&snapshot.options.grouping_priority));
    if !crate::trace::compact_serves(snapshot, cache, whole_path) {
        return Ok(crate::graph_form::refusal(Some("details")));
    }
    details_with(snapshot, v, Some(content), Some(CacheRef::Mut(cache)))
}

/// Provisional (#353): `details_cached` on a cache several reads share; `None` when the cache would first have to build something
/// or the session loads properties on demand (the caller then takes the exclusive way).
pub fn details_shared(
    snapshot: &Snapshot,
    v: &Value,
    content: &crate::content::Content,
    cache: &crate::query::QueryCache,
) -> Option<Result<Value, String>> {
    let whole = v["nodeId"].is_string()
        && !arqlet_model::grouping::is_default(&snapshot.options.grouping_priority);
    if content.loaded.is_some() || !(whole || crate::trace::shared_ready(snapshot, cache)) {
        return None;
    }
    Some(details_with(
        snapshot,
        v,
        Some(content),
        Some(CacheRef::Shared(cache)),
    ))
}

fn details_with(
    snapshot: &Snapshot,
    v: &Value,
    content: Option<&crate::content::Content>,
    cache: Option<CacheRef<'_>>,
) -> Result<Value, String> {
    // The groupings of a node under a grouping priority need the owners of the whole graph (`groupings`).
    let whole = v["nodeId"].is_string()
        && !arqlet_model::grouping::is_default(&snapshot.options.grouping_priority);
    let reads = kept_reads(snapshot, cache.filter(|_| !whole));
    // Provisional (#278): on a session that loads properties on demand, the properties of the element are asked for first.
    if let Some(content) = content.filter(|c| c.loaded.is_some()) {
        if let Some(demand) = demand_of(snapshot, v, content, reads.as_ref())? {
            return Ok(demand);
        }
    }
    details_answer_with(snapshot, v, content, reads.as_ref()).and_then(|answer| answered(&answer))
}

/// The demand of a `details` request: every property of the node or edge, when it is in the source graph and not loaded.
fn demand_of(
    snapshot: &Snapshot,
    v: &Value,
    content: &crate::content::Content,
    reads: Option<&Reads>,
) -> Result<Option<Value>, String> {
    let loaded = content.loaded.as_ref();
    let missing = |nodes: bool, id: &str| loaded.is_some_and(|l| !l.row_loaded(nodes, id));
    let has_node = |id: &str| match reads {
        Some(r) => r.node(id).is_some(),
        None => crate::reads::graph_of(snapshot)
            .node_iter()
            .any(|n| n.id == id),
    };
    let has_edge = |id: &str| match reads {
        Some(r) => r.edge(id).is_some(),
        None => crate::reads::graph_of(snapshot)
            .edge_iter()
            .any(|e| e.id == id),
    };
    if let Some(id) = v["nodeId"].as_str() {
        if has_node(id) && missing(true, id) {
            return crate::demand::answer("details", vec![], vec![id.into()], vec![], 0, v)
                .map(Some);
        }
    }
    if let Some(id) = v["edgeId"].as_str() {
        if has_edge(id) && missing(false, id) {
            return crate::demand::answer("details", vec![], vec![], vec![id.into()], 0, v)
                .map(Some);
        }
    }
    Ok(None)
}

/// The answer of a `details` request that carries its snapshot.
pub fn details_answer(v: &Value) -> Result<DetailsAnswer, String> {
    let snapshot: Snapshot =
        serde_json::from_value(v["snapshot"].clone()).map_err(|e| e.to_string())?;
    details_answer_on(&snapshot, v)
}

/// The typed answer of `details_on`. `edgeId` may name a drawn line (`route`) or an edge of the source graph (`edge`, with
/// the line that carries it as `route`), or both when the edge is drawn as itself.
pub fn details_answer_on(snapshot: &Snapshot, v: &Value) -> Result<DetailsAnswer, String> {
    details_answer_on_with(snapshot, v, None)
}

/// `details_answer_on` with the session's content.
pub fn details_answer_on_with(
    snapshot: &Snapshot,
    v: &Value,
    content: Option<&crate::content::Content>,
) -> Result<DetailsAnswer, String> {
    details_answer_with(snapshot, v, content, None)
}

fn details_answer_with(
    snapshot: &Snapshot,
    v: &Value,
    content: Option<&crate::content::Content>,
    reads: Option<&Reads>,
) -> Result<DetailsAnswer, String> {
    let node_id = v["nodeId"].as_str();
    let edge_id = v["edgeId"].as_str();
    if node_id.is_some() == edge_id.is_some() {
        return Err("Details need either nodeId or edgeId".into());
    }
    let limit = match v.get("limit") {
        None | Some(Value::Null) => DEFAULT_LIMIT,
        Some(l) => l
            .as_u64()
            .ok_or("Details limit must be a whole number")?
            .min(usize::MAX as u64) as usize,
    };
    // Provisional (#353): the work budget (`maxSteps`, `overBudget`): the nodes below a node and the edges a line is checked for count
    // one step each; a cut answer has the counts so far. The cancel flag is looked at in the same loops.
    let budget = crate::guard::ReadBudget::of(v, "Details")?;
    let steps = Steps::new(budget);
    // The whole-graph functions need the graph (with buses as nodes); a read from the session's structures reads the chunks in
    // place and never makes it (#521, d2).
    let navigable = reads.is_none().then(|| navigable(snapshot));
    let canonical: Option<&arqlet_model::Graph> = navigable.as_ref().map(|n| n.as_ref());
    let map = match reads {
        Some(reads) => ViewMap::kept(snapshot, reads)?,
        None => ViewMap::new(
            snapshot,
            canonical.expect("the graph of a whole-graph read"),
        )?,
    };
    let mut answer = DetailsAnswer::default();
    if let Some(id) = node_id {
        let mut node = match reads {
            Some(reads) => node_details_kept(snapshot, reads, &map, id, &steps)?,
            None => node_details(
                snapshot,
                canonical.expect("the graph of a whole-graph read"),
                &map,
                id,
                &steps,
            )?,
        };
        if let Some(properties) = content.and_then(|c| c.node(id)) {
            node.properties = properties;
        }
        answer.node = Some(node);
    }
    if let Some(id) = edge_id {
        let edge = match reads {
            Some(reads) => reads.edge(id).map(|e| reads.graph.edge(e)),
            None => canonical
                .expect("the graph of a whole-graph read")
                .edges
                .iter()
                .find(|e| e.id == id)
                .map(std::borrow::Cow::Borrowed),
        };
        let carried = edge.as_ref().and_then(|_| map.route_of(id, &None));
        answer.edge = edge.as_ref().map(|e| EdgeDetails {
            id: e.id.clone(),
            kind: e.kind.clone(),
            source: e.source.clone(),
            target: e.target.clone(),
            route: carried.clone(),
            properties: content.and_then(|c| c.edge(&e.id)).unwrap_or_default(),
        });
        // The line asked for, else the one that carries the edge.
        let line = if map.drawn.contains_key(id) || snapshot.routes.iter().any(|r| r.id == id) {
            Some(id.to_string())
        } else {
            carried
        };
        answer.route = match line {
            Some(line) => route_details(snapshot, canonical, &map, &line, limit, reads, &steps),
            None => None,
        };
        if answer.edge.is_none() && answer.route.is_none() {
            return Err(format!("Unknown edge: {id}"));
        }
    }
    answer.content_revision = content.filter(|c| !c.is_empty()).map(|c| c.revision);
    answer.truncated = steps.finish("Details")?;
    Ok(answer)
}

/// `node_details` from the session's structures (#352); the view's structure is the source graph's, so there are no groupings.
fn node_details_kept(
    snapshot: &Snapshot,
    reads: &Reads,
    map: &ViewMap,
    id: &str,
    steps: &Steps,
) -> Result<NodeDetails, String> {
    let at = reads
        .node(id)
        .ok_or_else(|| format!("Unknown node: {id}"))?;
    let node = reads.graph.node(at as usize);
    let (incoming, outgoing) = reads.degree(at);
    let shown_as = map.owner(id);
    let bounds = shown_as.as_deref().and_then(|s| absolute(snapshot, s));
    Ok(NodeDetails {
        id: node.id.clone(),
        kind: node.kind.clone(),
        label: node.label.clone(),
        parents: reads.parents(at),
        shown_as,
        bounds,
        collapsed: snapshot.collapsed_ids.iter().any(|c| c == id),
        children: reads.children(at),
        descendants: reads.descendants(at, steps),
        incoming,
        outgoing,
        properties: BTreeMap::new(),
        groupings: Vec::new(),
        place: None,
    })
}

fn node_details(
    snapshot: &Snapshot,
    canonical: &arqlet_model::Graph,
    map: &ViewMap,
    id: &str,
    steps: &Steps,
) -> Result<NodeDetails, String> {
    let node = canonical
        .nodes
        .iter()
        .find(|n| n.id == id)
        .ok_or_else(|| format!("Unknown node: {id}"))?;
    let parent_of: BTreeMap<&str, &str> = canonical
        .nodes
        .iter()
        .filter_map(|n| Some((n.id.as_str(), n.parent_id.as_deref()?)))
        .collect();
    let mut parents = Vec::new();
    let mut at = parent_of.get(id).copied();
    // Bounded by the node count, so that a malformed parent cycle cannot loop.
    while let Some(p) = at {
        if parents.len() > canonical.nodes.len() {
            break;
        }
        parents.push(p.to_string());
        at = parent_of.get(p).copied();
    }
    parents.reverse();
    let mut children_of: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (child, parent) in &parent_of {
        children_of.entry(parent).or_default().push(child);
    }
    let children = children_of.get(id).map_or(0, Vec::len);
    let mut descendants = 0usize;
    let mut stack: Vec<&str> = children_of.get(id).cloned().unwrap_or_default();
    while let Some(n) = stack.pop() {
        if !steps.spend(1) {
            break;
        }
        descendants += 1;
        if descendants > canonical.nodes.len() {
            break;
        }
        stack.extend(children_of.get(n).map(Vec::as_slice).unwrap_or(&[]));
    }
    let incoming = canonical
        .edges
        .iter()
        .filter(|e| e.target.as_deref() == Some(id))
        .count();
    let outgoing = canonical.edges.iter().filter(|e| e.source == id).count();
    let shown_as = map.owner(id);
    let bounds = shown_as.as_deref().and_then(|s| absolute(snapshot, s));
    Ok(NodeDetails {
        id: node.id.clone(),
        kind: node.kind.clone(),
        label: node.label.clone(),
        parents,
        shown_as,
        bounds,
        collapsed: snapshot.collapsed_ids.iter().any(|c| c == id),
        children,
        descendants,
        incoming,
        outgoing,
        properties: BTreeMap::new(),
        groupings: groupings(canonical, &snapshot.options.grouping_priority, &node.id),
        place: None,
    })
}

/// The groups of node `id` per criterion of a non-default grouping priority (ADR 0022 §7), in the order of the ranks:
/// for `parent` its container in the source, for a dimension every group that lists it (declared order); the one that
/// owns it in the view marked. Empty under the default priority.
fn groupings(
    canonical: &arqlet_model::Graph,
    priority: &[arqlet_model::GroupingCriterion],
    id: &str,
) -> Vec<arqlet_model::NodeGrouping> {
    use arqlet_model::grouping::{self, Owner, PARENT};
    if grouping::is_default(priority) {
        return Vec::new();
    }
    let ownership = grouping::owners(canonical, priority);
    let owner = ownership.owners.get(id);
    let mut out = Vec::new();
    for criterion in priority {
        if criterion.by == PARENT {
            let parent = canonical
                .nodes
                .iter()
                .find(|n| n.id == id)
                .and_then(|n| n.parent_id.clone());
            if let Some(parent) = parent {
                out.push(arqlet_model::NodeGrouping {
                    owner: matches!(owner, Some(Owner::Parent(Some(p))) if *p == parent),
                    by: PARENT.into(),
                    group: parent,
                });
            }
            continue;
        }
        let Some(d) = canonical.memberships.dimension(&criterion.by) else {
            continue;
        };
        for g in d
            .groups
            .iter()
            .filter(|g| g.members.iter().any(|m| m == id))
        {
            out.push(arqlet_model::NodeGrouping {
                owner: matches!(owner, Some(Owner::Group { dimension, group })
                    if *dimension == criterion.by && *group == g.id),
                by: criterion.by.clone(),
                group: g.id.clone(),
            });
        }
    }
    out
}

/// The bounds of visible node `id` in the scene's coordinates: its box plus the boxes of the nodes above it (as the scene
/// computes them).
fn absolute(snapshot: &Snapshot, id: &str) -> Option<Rect> {
    let parent_of: BTreeMap<&str, Option<&str>> = snapshot
        .graph
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n.parent_id.as_deref()))
        .collect();
    let mut rect = snapshot.boxes.get(id)?.clone();
    let mut at = parent_of.get(id).copied().flatten();
    let mut steps = 0usize;
    while let Some(p) = at {
        steps += 1;
        if steps > parent_of.len() {
            break;
        }
        let b = snapshot.boxes.get(p)?;
        rect.x += b.x;
        rect.y += b.y;
        at = parent_of.get(p).copied().flatten();
    }
    Some(rect)
}

fn route_details(
    snapshot: &Snapshot,
    canonical: Option<&arqlet_model::Graph>,
    map: &ViewMap,
    id: &str,
    limit: usize,
    reads: Option<&Reads>,
    steps: &Steps,
) -> Option<LineDetails> {
    let route = snapshot.routes.iter().find(|r| r.id == id);
    let source_edge = |id: &str| match reads {
        Some(reads) => reads.edge(id).map(|e| reads.graph.edge(e)),
        None => canonical
            .expect("the graph of a whole-graph read")
            .edges
            .iter()
            .find(|e| e.id == id)
            .map(std::borrow::Cow::Borrowed),
    };
    let (source, target) = map.drawn.get(id).cloned().or_else(|| {
        // A line without a drawn edge of its id (a hub stub): the ends of the source edge as the view shows them.
        let e = source_edge(id)?;
        Some((map.owner(&e.source)?, map.owner(e.target.as_deref()?)?))
    })?;
    let kind = snapshot
        .graph
        .edges
        .iter()
        .find(|e| e.id == id)
        .map(std::borrow::Cow::Borrowed)
        .or_else(|| source_edge(id))
        .map(|e| e.kind.clone())
        .unwrap_or_default();
    let points = route.map(|r| r.points.as_slice()).unwrap_or(&[]);
    let length: f64 = points
        .windows(2)
        .map(|w| (w[1].x - w[0].x).p_hypot(w[1].y - w[0].y))
        .sum();
    // A bend: an inner point where the line changes direction.
    let bends = points
        .windows(3)
        .filter(|w| {
            let (ax, ay) = (w[1].x - w[0].x, w[1].y - w[0].y);
            let (bx, by) = (w[2].x - w[1].x, w[2].y - w[1].y);
            ax * by - ay * bx != 0.0 && (ax != 0.0 || ay != 0.0) && (bx != 0.0 || by != 0.0)
        })
        .count();
    let bundled = snapshot
        .routes
        .iter()
        .filter(|r| r.bundle_of.as_deref() == Some(id))
        .map(|r| r.id.clone())
        .collect();
    // The edges of the source graph it carries, by the direction of their visible ends.
    let (mut edges, mut opposite) = (Vec::new(), Vec::new());
    let (mut edge_count, mut opposite_count) = (0usize, 0usize);
    // The edges a line carries have an end in the box of each of its ends (or are the line's own edge): of the whole list, only
    // those at the nodes of these boxes are asked (#352), in the list's order.
    let candidates: Vec<std::borrow::Cow<arqlet_model::Edge>> = match reads {
        None => canonical
            .expect("the graph of a whole-graph read")
            .edges
            .iter()
            .map(std::borrow::Cow::Borrowed)
            .collect(),
        Some(reads) => {
            let lifted = snapshot.options.lifts_edges();
            let mut at: Vec<u32> = map.region(reads, &source, lifted);
            at.extend(map.region(reads, &target, lifted));
            let mut edges = reads.edges_at(at);
            edges.extend(reads.edge(id));
            edges.sort_unstable();
            edges.dedup();
            edges
                .into_iter()
                .map(|e| reads.graph.edge(e))
                .collect::<Vec<_>>()
        }
    };
    for e in candidates {
        if !steps.spend(1) {
            break;
        }
        if map.route_of(&e.id, &None).as_deref() != Some(id) {
            continue;
        }
        // (#387) In a view that lifts edges the line's end can be a container above the box that shows the edge's end.
        let forth = map.owner(&e.source).as_deref() == Some(source.as_str())
            || map.up(&e.source).any(|x| *x == *source);
        let (list, count) = if forth {
            (&mut edges, &mut edge_count)
        } else {
            (&mut opposite, &mut opposite_count)
        };
        *count += 1;
        if list.len() < limit {
            list.push(e.id.clone());
        }
    }
    Some(LineDetails {
        id: id.to_string(),
        kind,
        source,
        target,
        length,
        bends,
        weight: route.map_or(1, |r| r.weight),
        bundle_of: route.and_then(|r| r.bundle_of.clone()),
        bundled,
        edges,
        edge_count,
        opposite,
        opposite_count,
    })
}
