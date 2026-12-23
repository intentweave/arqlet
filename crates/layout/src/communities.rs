//! Provisional: communities as containers of the view (option `communities`). The cluster overview's communities
//! (`overview::with_communities`) become nodes of kind `community` that hold their members, so the structured layout can
//! collapse and open them like any container. The result is a derived graph for the view projection; the source graph
//! the runtime keeps is never changed.
use crate::overview::{hierarchy, with_communities_within, Budget, Detection, Hubs};
use arqlet_model::{Graph, Node};
use std::borrow::Cow;
use std::collections::BTreeMap;

/// The node kind of the containers this adds.
pub const COMMUNITY_KIND: &str = "community";

/// The node kind of the containers given groups add (`with_given_groups`).
pub const GROUP_KIND: &str = "group";

/// The prefix of their ids: `group:<container>:<path>` (the container `#` for the top level, the path joined by `/`).
pub const GROUP_PREFIX: &str = "group:";

/// The node kind of the containers a grouping priority adds for the groups that own nodes (`with_grouping_priority`).
pub const MEMBERSHIP_KIND: &str = "membership";

/// The prefix of their ids: `membership:<dimension>/<group>`.
pub const MEMBERSHIP_PREFIX: &str = arqlet_model::grouping::CONTAINER_PREFIX;

/// Provisional (ADR 0022 §2, M1): `graph` as a grouping priority projects it. Every node moves to its owner
/// (`arqlet_model::grouping::owners`): a node owned by the parent hierarchy keeps its container; a node owned by a group
/// of a dimension moves into a container `membership:<dimension>/<group>` of kind `membership`, labelled with the group's
/// label, nested along the dimension's `parent` links and placed at the top level; a node no criterion assigns moves to
/// the top level. A container of the source that the projection empties — no child left, no edge of its own — is left
/// out of the view: its structure is then a soft one, drawn as hulls. The default priority returns the graph as it is.
/// Only the view sees the result; the canonical graph and its `parentId` never change.
pub fn with_grouping_priority(
    graph: &Graph,
    priority: &[arqlet_model::GroupingCriterion],
) -> Result<Graph, String> {
    use arqlet_model::grouping::{self, Owner};
    if grouping::is_default(priority) {
        return Ok(graph.clone());
    }
    let ownership = grouping::owners(graph, priority);
    let taken: std::collections::BTreeSet<&str> =
        graph.nodes.iter().map(|n| n.id.as_str()).collect();
    let container_id = grouping::container_id;

    // Every group's parent, per dimension, so the walk up below costs a lookup per step, not a scan of the groups.
    let parents: BTreeMap<&str, BTreeMap<&str, Option<&str>>> = graph
        .memberships
        .dimensions
        .iter()
        .map(|d| {
            let of = d
                .groups
                .iter()
                .map(|g| (g.id.as_str(), g.parent.as_deref()))
                .collect();
            (d.id.as_str(), of)
        })
        .collect();
    // Whether a group is considered: its criterion's `consider` lists it, or the criterion lists none.
    let considered = |dimension: &str, group: &str| -> bool {
        priority
            .iter()
            .find(|c| c.by == dimension)
            .is_none_or(|c| grouping::considers(c, group))
    };
    // The nearest considered ancestor of a group: the container a considered group nests in. Bounded like every walk up here.
    let considered_parent = |dimension: &str, group: &str| -> Option<String> {
        let parent_of = parents.get(dimension)?;
        let mut at = parent_of.get(group).copied().flatten();
        let mut walked = 0usize;
        while let Some(p) = at {
            if considered(dimension, p) {
                return Some(p.to_string());
            }
            walked += 1;
            if walked > parent_of.len() {
                return None;
            }
            at = parent_of.get(p).copied().flatten();
        }
        None
    };
    // The groups that own a node, with their considered ancestors in the dimension: they become containers. A walk stops at a
    // group met already (its ancestors are in), and after as many steps as the dimension has groups (a cycle, refused
    // earlier). A group the criterion does not consider is passed over, never made a container.
    let mut needed: std::collections::BTreeSet<(String, String)> = Default::default();
    // The groups of a first criterion drawn as lanes (M4a) are bands of the top level, not containers.
    let in_lanes = |dimension: &str| {
        priority.first().is_some_and(|c| {
            c.by == dimension && c.render == arqlet_model::GroupingRendering::Lanes
        })
    };
    for owner in ownership.owners.values() {
        if let Owner::Group { dimension, group } = owner {
            if in_lanes(dimension) {
                continue;
            }
            let Some(parent_of) = parents.get(dimension.as_str()) else {
                continue;
            };
            let mut at = Some(group.as_str());
            let mut walked = 0usize;
            while let Some(g) = at {
                if walked > parent_of.len() {
                    break;
                }
                if considered(dimension, g) && !needed.insert((dimension.clone(), g.to_string())) {
                    break;
                }
                walked += 1;
                at = parent_of.get(g).copied().flatten();
            }
        }
    }
    // In the declared order of dimensions and groups, so the view is deterministic.
    let mut added = Vec::new();
    for d in &graph.memberships.dimensions {
        for g in &d.groups {
            if !needed.contains(&(d.id.clone(), g.id.clone())) {
                continue;
            }
            let id = container_id(&d.id, &g.id);
            if taken.contains(id.as_str()) {
                return Err(format!(
                    "A node of the graph has the id of a membership group: {id}"
                ));
            }
            added.push(Node {
                apex: Default::default(),
                points: None,
                id,
                kind: MEMBERSHIP_KIND.into(),
                label: if g.label.is_empty() {
                    g.id.clone()
                } else {
                    g.label.clone()
                },
                parent_id: considered_parent(&d.id, &g.id).map(|p| container_id(&d.id, &p)),
                shape: Default::default(),
            });
        }
    }

    let mut out = graph.clone();
    for node in &mut out.nodes {
        node.parent_id = match ownership.owners.get(&node.id) {
            Some(Owner::Parent(parent)) => parent.clone(),
            Some(Owner::Group { dimension, .. }) if in_lanes(dimension) => None,
            Some(Owner::Group { dimension, group }) => Some(container_id(dimension, group)),
            Some(Owner::Unassigned) | None => None,
        };
    }
    // A source container the projection emptied, and that no edge names, is not a box of this view.
    let was_container: std::collections::BTreeSet<&str> = graph
        .nodes
        .iter()
        .filter_map(|n| n.parent_id.as_deref())
        .collect();
    let has_child: std::collections::BTreeSet<String> = out
        .nodes
        .iter()
        .filter_map(|n| n.parent_id.clone())
        .collect();
    let in_edges: std::collections::BTreeSet<&str> = graph
        .edges
        .iter()
        .flat_map(|e| std::iter::once(e.source.as_str()).chain(e.target.as_deref()))
        .collect();
    out.nodes.retain(|n| {
        !(was_container.contains(n.id.as_str())
            && !has_child.contains(&n.id)
            && !in_edges.contains(n.id.as_str()))
    });
    out.nodes.extend(added);
    Ok(out)
}

/// Provisional (#1115): the ids of the lanes `lanes` marks in `graph`: a container named in `lanes.containers` or of a kind in
/// `lanes.kinds` whose parent is no lane.
pub fn swimlane_ids(
    graph: &Graph,
    lanes: &arqlet_model::Swimlanes,
) -> std::collections::BTreeSet<String> {
    let parents: std::collections::BTreeSet<&str> = graph
        .nodes
        .iter()
        .filter_map(|n| n.parent_id.as_deref())
        .collect();
    let marked = |n: &Node| {
        parents.contains(n.id.as_str())
            && (lanes.containers.contains(&n.id) || lanes.kinds.contains(&n.kind))
    };
    let marked_ids: std::collections::BTreeSet<&str> = graph
        .nodes
        .iter()
        .filter(|n| marked(n))
        .map(|n| n.id.as_str())
        .collect();
    // A lane inside a lane stays a container.
    let is_lane = |n: &Node| {
        marked(n)
            && !n
                .parent_id
                .as_deref()
                .is_some_and(|p| marked_ids.contains(p))
    };
    graph
        .nodes
        .iter()
        .filter(|n| is_lane(n))
        .map(|n| n.id.clone())
        .collect()
}

/// Provisional (#1115, `swimlanes`): `graph` with its lanes taken out of the tree. A lane is a container named in
/// `lanes.containers` or of a kind in `lanes.kinds` that has children and whose parent is no lane; its children become the
/// children of its pool (the lane's parent), and the lane is a group of the membership dimension `swimlanes`
/// (`arqlet_model::grouping::SWIM_DIMENSION`) that has those children as members. The groups follow the pools' lane order
/// (the data's, or `lanes.order[pool]` with `<root>` for the top level; a lane the order does not name follows the named
/// ones). The pool is then one layered area over all its lanes' nodes, and the layout cuts its orders into bands by lane
/// (`lanes::of_area`). An edge that ends at a lane is refused. Only the view sees the result.
///
/// Provisional (#1115, collapsing): a lane of `collapsed` (lane ids) that has members is a container
/// `membership:swimlanes/<lane>` of kind `lane` in its pool, that holds the members and is the lane's only member, so the
/// projection collapses it like any container (one aggregate node in the stripe, edges to other lanes aggregated). A lane of
/// `collapsed` without members, or that is no lane, is left open.
pub fn with_swimlanes(
    graph: &Graph,
    lanes: &arqlet_model::Swimlanes,
    collapsed: &[String],
) -> Result<Graph, String> {
    use arqlet_model::grouping::SWIM_DIMENSION;
    let lane_set = swimlane_ids(graph, lanes);
    let lane_ids: std::collections::BTreeSet<&str> = lane_set.iter().map(String::as_str).collect();
    let is_lane = |n: &Node| lane_set.contains(&n.id);
    if graph.memberships.dimension(SWIM_DIMENSION).is_some() {
        return Err(format!(
            "The graph has a membership dimension {SWIM_DIMENSION:?}, which swimlanes uses"
        ));
    }
    for e in &graph.edges {
        for end in std::iter::once(e.source.as_str()).chain(e.target.as_deref()) {
            if lane_ids.contains(end) {
                return Err(format!(
                    "swimlanes: edge {} ends at the lane {end}; a lane is a band, not a node",
                    e.id
                ));
            }
        }
    }
    if lane_ids.is_empty() {
        return Ok(graph.clone());
    }
    // The lanes of each pool in the data's order, then in the order given.
    let mut pools: BTreeMap<String, Vec<&Node>> = BTreeMap::new();
    for n in graph.nodes.iter().filter(|n| is_lane(n)) {
        let pool = n.parent_id.clone().unwrap_or_else(|| "<root>".to_string());
        pools.entry(pool).or_default().push(n);
    }
    for (pool, list) in &mut pools {
        if let Some(order) = lanes.order.get(pool) {
            let place = |n: &&Node| {
                order
                    .iter()
                    .position(|id| *id == n.id)
                    .unwrap_or(order.len())
            };
            list.sort_by_key(place);
        }
    }
    let lane_parent: BTreeMap<&str, Option<&str>> = graph
        .nodes
        .iter()
        .filter(|n| is_lane(n))
        .map(|n| (n.id.as_str(), n.parent_id.as_deref()))
        .collect();
    let mut out = graph.clone();
    out.nodes.retain(|n| !lane_ids.contains(n.id.as_str()));
    let boxes: BTreeMap<&str, String> = collapsed
        .iter()
        .filter(|l| lane_ids.contains(l.as_str()))
        .map(|l| {
            (
                l.as_str(),
                arqlet_model::grouping::container_id(SWIM_DIMENSION, l),
            )
        })
        .collect();
    if let Some(b) = boxes
        .values()
        .find(|b| graph.nodes.iter().any(|n| n.id == **b))
    {
        return Err(format!(
            "A node of the graph has the id {b} of the box of a collapsed lane"
        ));
    }
    let mut members: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for n in &mut out.nodes {
        let Some(lane) = n.parent_id.clone() else {
            continue;
        };
        if let Some(&pool) = lane_parent.get(lane.as_str()) {
            members.entry(lane.clone()).or_default().push(n.id.clone());
            n.parent_id = match boxes.get(lane.as_str()) {
                Some(b) => Some(b.clone()),
                None => pool.map(str::to_string),
            };
        }
    }
    let mut added = Vec::new();
    for (lane, boxed) in &boxes {
        if !members.contains_key(*lane) {
            continue;
        }
        let n = graph.nodes.iter().find(|n| n.id == *lane).expect("a lane");
        added.push(Node {
            apex: Default::default(),
            points: None,
            id: boxed.clone(),
            kind: LANE_KIND.into(),
            label: n.label.clone(),
            parent_id: n.parent_id.clone(),
            shape: Default::default(),
        });
        // The box stands in the lane of the group, instead of the members.
        members.insert(lane.to_string(), vec![boxed.clone()]);
    }
    out.nodes.extend(added);
    let groups = pools
        .values()
        .flatten()
        .map(|n| arqlet_model::MembershipGroup {
            id: n.id.clone(),
            label: n.label.clone(),
            members: members.get(n.id.as_str()).cloned().unwrap_or_default(),
            ..Default::default()
        })
        .collect();
    out.memberships
        .dimensions
        .push(arqlet_model::MembershipDimension {
            id: SWIM_DIMENSION.to_string(),
            label: "Swimlanes".to_string(),
            groups,
        });
    Ok(out)
}

/// The node kind of the containers a collapsed lane becomes (`with_collapsed_lanes`).
pub const LANE_KIND: &str = "lane";

/// Provisional (#727): `graph` (as `with_grouping_priority` projects it, the first criterion drawn as lanes) with each lane of
/// `collapsed` (group ids of the first criterion's dimension) as a container `membership:<dimension>/<group>` of kind `lane`
/// that holds the top level nodes the lane owns, so the projection can collapse it like any container. The container is a
/// member of its group, so it stands in the lane of the group. A lane that owns no node is left out. No lane is collapsed:
/// the graph as it is.
pub fn with_collapsed_lanes(
    graph: &Graph,
    priority: &[arqlet_model::GroupingCriterion],
    collapsed: &[String],
) -> Result<Graph, String> {
    use arqlet_model::grouping::{self, Owner};
    let Some(first) = priority
        .first()
        .filter(|c| !collapsed.is_empty() && c.render == arqlet_model::GroupingRendering::Lanes)
    else {
        return Ok(graph.clone());
    };
    let ownership = grouping::owners(graph, priority);
    let taken: std::collections::BTreeSet<&str> =
        graph.nodes.iter().map(|n| n.id.as_str()).collect();
    let mut out = graph.clone();
    let mut added = Vec::new();
    for lane in collapsed {
        let id = grouping::container_id(&first.by, lane);
        if taken.contains(id.as_str()) {
            return Err(format!(
                "A node of the graph has the id of a membership group: {id}"
            ));
        }
        let mut any = false;
        for node in out.nodes.iter_mut().filter(|n| n.parent_id.is_none()) {
            if let Some(Owner::Group { dimension, group }) = ownership.owners.get(&node.id) {
                if *dimension == first.by && group == lane {
                    node.parent_id = Some(id.clone());
                    any = true;
                }
            }
        }
        let Some(group) = out
            .memberships
            .dimensions
            .iter_mut()
            .find(|d| d.id == first.by)
            .and_then(|d| d.groups.iter_mut().find(|g| g.id == *lane))
            .filter(|_| any)
        else {
            continue;
        };
        group.members.push(id.clone());
        added.push(Node {
            apex: Default::default(),
            points: None,
            id,
            kind: LANE_KIND.into(),
            label: if group.label.is_empty() {
                group.id.clone()
            } else {
                group.label.clone()
            },
            parent_id: None,
            shape: Default::default(),
        });
    }
    out.nodes.extend(added);
    Ok(out)
}

/// The node kind of the containers that gather the children a partly shown container does not show (`with_partial`).
pub const REST_KIND: &str = "rest";

/// The prefix of their ids: `rest:<container>`.
pub const REST_PREFIX: &str = "rest:";

/// `graph` with every container of `partial` shown in part: its children not listed move into a container
/// `rest:<container>` of kind `rest`, labelled `+N more`, after the graph's nodes. A container the graph does not have,
/// or one whose children are all listed, is left as it is.
pub fn with_partial(
    graph: &Graph,
    partial: &BTreeMap<String, Vec<String>>,
) -> Result<Graph, String> {
    if partial.is_empty() {
        return Ok(graph.clone());
    }
    let mut out = graph.clone();
    let mut added = Vec::new();
    for (container, shown) in partial {
        let rest = format!("{REST_PREFIX}{container}");
        if graph.nodes.iter().any(|n| n.id == rest) {
            return Err(format!("A node of the graph has the id of a rest: {rest}"));
        }
        let hidden: Vec<usize> = out
            .nodes
            .iter()
            .enumerate()
            .filter(|(_, n)| {
                n.parent_id.as_deref() == Some(container.as_str()) && !shown.contains(&n.id)
            })
            .map(|(i, _)| i)
            .collect();
        if hidden.is_empty() || !graph.nodes.iter().any(|n| &n.id == container) {
            continue;
        }
        for &i in &hidden {
            out.nodes[i].parent_id = Some(rest.clone());
        }
        added.push(Node {
            apex: Default::default(),
            points: None,
            id: rest,
            kind: REST_KIND.into(),
            label: format!("+{} more", hidden.len()),
            parent_id: Some(container.clone()),
            shape: Default::default(),
        });
    }
    out.nodes.extend(added);
    Ok(out)
}

/// `graph` with the groups the data gives (node id → path of group names inside the node's container) as containers of
/// kind `group`, nested along each path and labelled with their name, after the graph's nodes. A node keeps its place
/// in the source graph's container when it has no path. Ids the graph does not have are ignored; a group whose id a
/// node of the graph already has is refused.
pub fn with_given_groups(
    graph: &Graph,
    groups: &BTreeMap<String, Vec<String>>,
) -> Result<Graph, String> {
    let steps: BTreeMap<String, Vec<GroupStep>> = groups
        .iter()
        .map(|(id, path)| (id.clone(), path.iter().map(|n| (None, n.clone())).collect()))
        .collect();
    with_identified_groups(graph, &steps, false)
}

/// The node kind and the id of the container that `with_focus_block` adds.
pub const FOCUS_KIND: &str = "focus";
pub const FOCUS_ID: &str = "focus:block";

/// Provisional (#855, option `focusBlock`): `graph` with the top-level nodes among `members` as the children of one container
/// (`FOCUS_ID`, kind `focus`, open). The container is one element of the root area, so the single-pass arrangement reserves
/// its space before placing the others: no other node can stand inside the area of the set. `None` when fewer than two
/// members are top-level nodes of the graph (nothing to gather), or a node has the container's id.
pub fn with_focus_block(graph: &Graph, members: &[String]) -> Option<Graph> {
    let mut held = 0;
    let mut out = graph.clone();
    for n in &mut out.nodes {
        if n.parent_id.is_none() && members.contains(&n.id) {
            n.parent_id = Some(FOCUS_ID.into());
            held += 1;
        }
        if n.id == FOCUS_ID {
            return None;
        }
    }
    if held < 2 {
        return None;
    }
    out.nodes.push(Node {
        apex: Default::default(),
        points: None,
        id: FOCUS_ID.into(),
        kind: FOCUS_KIND.into(),
        label: String::new(),
        parent_id: None,
        shape: Default::default(),
    });
    Some(out)
}

/// Provisional (#355): one step of a path: the group's own id (else derived from the path) and its label.
pub type GroupStep = (Option<String>, String);

/// `with_given_groups` with paths whose steps may carry an id of their own (the id of the group node, verbatim; a step
/// without one gets `group:<container>:<names joined by />`), and, with `compress`, a chain of groups that each hold only
/// the next group shown as one group: the label joins the names with `/`, the id is the innermost's. A given id that a
/// node of the graph has, or that is used with another container, parent group or label, is refused.
pub fn with_identified_groups(
    graph: &Graph,
    groups: &BTreeMap<String, Vec<GroupStep>>,
    compress: bool,
) -> Result<Graph, String> {
    with_group_references(graph, groups, &BTreeMap::new(), compress, false).map(|(graph, _)| graph)
}

/// The kind of a reference (provisional, ADR 0034, #376): the other place of a node that is in several groups.
pub const REFERENCE_KIND: &str = "reference";
/// The id prefix of a reference: `ref:<group id>:<node id>`, each part with `\` and `:` escaped by a `\`, so the id
/// names exactly one (group, node) pair whatever the ids contain.
pub const REFERENCE_PREFIX: &str = "ref:";

fn escape_part(part: &str) -> String {
    part.replace('\\', "\\\\").replace(':', "\\:")
}

/// The id of the reference of `node` in `group`.
pub fn reference_id(group: &str, node: &str) -> String {
    format!(
        "{REFERENCE_PREFIX}{}:{}",
        escape_part(group),
        escape_part(node)
    )
}

/// The (group id, node id) a reference id names; `None` for an id that is not of the form of `reference_id`.
pub fn parse_reference(id: &str) -> Option<(String, String)> {
    let rest = id.strip_prefix(REFERENCE_PREFIX)?;
    let (mut parts, mut current, mut chars) = (Vec::new(), String::new(), rest.chars());
    while let Some(c) = chars.next() {
        match c {
            '\\' => current.push(chars.next()?),
            ':' => parts.push(std::mem::take(&mut current)),
            c => current.push(c),
        }
    }
    parts.push(current);
    let [group, node]: [String; 2] = parts.try_into().ok()?;
    Some((group, node))
}

/// A reference of a node that is in several groups (provisional, ADR 0034, #376): the leaf `id` in `group`, which
/// refers to `node` (the primary place).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupReference {
    pub id: String,
    pub node: String,
    pub group: String,
}

/// `with_identified_groups` with multiple membership: `groups` holds each node's primary path and `others` the further
/// paths of nodes in several groups (each non-empty). Every further path gets a leaf of kind `reference` (id
/// `ref:<last group id>:<node id>`, labelled like the node) in the path's last group, after the graph's nodes and
/// before the groups, with no edge: the node's edges stay at the primary place. A node in one group twice, a further
/// path without a group, a node of `others` with no primary path and a node of the graph whose id starts with `ref:`
/// are refused. Without `others` the result is that of `with_identified_groups`, node for node.
pub fn with_group_references(
    graph: &Graph,
    groups: &BTreeMap<String, Vec<GroupStep>>,
    others: &BTreeMap<String, Vec<Vec<GroupStep>>>,
    compress: bool,
    attribute: bool,
) -> Result<(Graph, Vec<GroupReference>), String> {
    group_references(graph, groups, others, compress, attribute, false)
}

/// Provisional (#908): `with_group_references` for groups that are the whole hierarchy (a lens of parent rows): the graph's own
/// `parentId` does not enter. Every group is a top container, and a node without a group is at the top. The graph is not changed
/// first (no copy of it is made to clear its `parentId`).
pub fn with_detached_group_references(
    graph: &Graph,
    groups: &BTreeMap<String, Vec<GroupStep>>,
    others: &BTreeMap<String, Vec<Vec<GroupStep>>>,
    compress: bool,
    attribute: bool,
) -> Result<(Graph, Vec<GroupReference>), String> {
    group_references(graph, groups, others, compress, attribute, true)
}

fn group_references(
    graph: &Graph,
    groups: &BTreeMap<String, Vec<GroupStep>>,
    others: &BTreeMap<String, Vec<Vec<GroupStep>>>,
    compress: bool,
    attribute: bool,
    detach: bool,
) -> Result<(Graph, Vec<GroupReference>), String> {
    if groups.is_empty() && others.is_empty() {
        let mut out = graph.clone();
        if detach {
            out.nodes.iter_mut().for_each(|n| n.parent_id = None);
        }
        return Ok((out, Vec::new()));
    }
    let taken: std::collections::BTreeSet<&str> =
        graph.nodes.iter().map(|n| n.id.as_str()).collect();
    if !others.is_empty() {
        if let Some(n) = graph
            .nodes
            .iter()
            .find(|n| n.id.starts_with(REFERENCE_PREFIX))
        {
            return Err(format!(
                "A node of the graph has an id that starts with {REFERENCE_PREFIX}, which references use: {}",
                n.id
            ));
        }
    }
    let mut out = graph.clone();
    // id → index into `added`, to check that a group used again is the same group.
    let mut made: BTreeMap<String, usize> = BTreeMap::new();
    let mut added: Vec<Node> = Vec::new();
    let mut references: Vec<GroupReference> = Vec::new();
    let mut leaves: Vec<Node> = Vec::new();
    // Provisional (#464, ADR 0034 section 15): the places (node id, last group) of the nodes that have references, in list order;
    // and, when edges are attributed, the primary group of every node that is in a group.
    let mut places: BTreeMap<String, Vec<(String, Option<String>)>> = BTreeMap::new();
    let mut primary_group: BTreeMap<String, Option<String>> = BTreeMap::new();
    let mut multi: Vec<(String, Vec<String>)> = Vec::new();
    // The groups of one path, nested in `container`; the id of the last one.
    let mut walk = |container: Option<String>,
                    path: &[GroupStep]|
     -> Result<Option<String>, String> {
        let base = container.clone().unwrap_or_else(|| "#".into());
        let mut parent = container;
        let names: Vec<&str> = path.iter().map(|(_, n)| n.as_str()).collect();
        for (depth, (own, name)) in path.iter().enumerate() {
            let id = match own {
                Some(id) => id.clone(),
                None => format!("{GROUP_PREFIX}{base}:{}", names[..=depth].join("/")),
            };
            if taken.contains(id.as_str()) {
                return Err(format!("A node of the graph has the id of a group: {id}"));
            }
            if own.is_some()
                && (id.is_empty()
                    || id.starts_with(GROUP_PREFIX)
                    || id.starts_with("community:")
                    || id.starts_with(REST_PREFIX)
                    || id.starts_with(REFERENCE_PREFIX))
            {
                return Err(format!(
                    "A group id of its own must not be empty or one the engine makes (group:, community:, rest:, ref:): {id:?}"
                ));
            }
            match made.get(&id) {
                None => {
                    made.insert(id.clone(), added.len());
                    added.push(Node {
                        apex: Default::default(),
                        points: None,
                        id: id.clone(),
                        kind: GROUP_KIND.into(),
                        label: name.clone(),
                        parent_id: parent.clone(),
                        shape: Default::default(),
                    });
                }
                Some(&i) => {
                    if added[i].parent_id != parent || added[i].label != *name {
                        return Err(format!(
                            "The group {id} is used with another container, parent group or label"
                        ));
                    }
                }
            }
            parent = Some(id);
        }
        Ok(parent)
    };
    for node in &mut out.nodes {
        let Some(path) = groups.get(&node.id).filter(|p| !p.is_empty()) else {
            if others.contains_key(&node.id) {
                return Err(format!(
                    "The node {} is in several groups but its first path has no group (the primary place)",
                    node.id
                ));
            }
            if detach {
                node.parent_id = None;
            }
            continue;
        };
        let container = if detach { None } else { node.parent_id.clone() };
        let primary = walk(container.clone(), path)?;
        if attribute {
            primary_group.insert(node.id.clone(), primary.clone());
        }
        if let Some(paths) = others.get(&node.id) {
            let mut held = vec![primary.clone()];
            let mut mine = vec![(node.id.clone(), primary.clone())];
            for path in paths {
                if path.is_empty() {
                    return Err(format!(
                        "The node {} has a further path without a group",
                        node.id
                    ));
                }
                let group = walk(container.clone(), path)?;
                if held.contains(&group) {
                    return Err(format!(
                        "The node {} is listed twice in the group {}",
                        node.id,
                        group.as_deref().unwrap_or_default()
                    ));
                }
                held.push(group.clone());
                let group = group.unwrap_or_default();
                let id = reference_id(&group, &node.id);
                mine.push((id.clone(), Some(group.clone())));
                leaves.push(Node {
                    apex: Default::default(),
                    points: None,
                    id: id.clone(),
                    kind: REFERENCE_KIND.into(),
                    label: node.label.clone(),
                    parent_id: Some(group.clone()),
                    shape: Default::default(),
                });
                references.push(GroupReference {
                    id,
                    node: node.id.clone(),
                    group,
                });
            }
            multi.push((node.id.clone(), held.iter().flatten().cloned().collect()));
            if attribute {
                places.insert(node.id.clone(), mine);
            }
        }
        node.parent_id = primary;
    }
    out.nodes.extend(leaves);
    // Provisional (#464, ADR 0034 section 15): a reference in an ancestor or a descendant group of another place of the node is refused.
    for (node, groups) in &multi {
        for (i, a) in groups.iter().enumerate() {
            for b in &groups[i + 1..] {
                let (up, down) = if group_above(&added, &made, a, b) {
                    (a, b)
                } else if group_above(&added, &made, b, a) {
                    (b, a)
                } else {
                    continue;
                };
                return Err(format!(
                    "The node {node} is in the group {down} and in {up}, which holds it: a place in an ancestor or a descendant group of another place of the node is refused"
                ));
            }
        }
    }
    if attribute && !places.is_empty() {
        attribute_edges(&mut out, &added, &made, &places, &primary_group);
    }
    if compress {
        compress_chains(&out.nodes, &mut added);
    }
    out.nodes.extend(added);
    Ok((out, references))
}

/// Whether the group `above` is a proper ancestor of the group `below` (both made by `with_group_references`).
fn group_above(added: &[Node], made: &BTreeMap<String, usize>, above: &str, below: &str) -> bool {
    let mut at = made.get(below).and_then(|&i| added[i].parent_id.as_deref());
    while let Some(id) = at {
        if id == above {
            return true;
        }
        at = made.get(id).and_then(|&i| added[i].parent_id.as_deref());
    }
    false
}

/// The groups from the outermost to `group` itself.
fn group_chain<'a>(
    added: &'a [Node],
    made: &BTreeMap<String, usize>,
    group: Option<&'a str>,
) -> Vec<&'a str> {
    let mut chain = Vec::new();
    let mut at = group;
    while let Some(id) = at {
        let Some(&i) = made.get(id) else { break };
        chain.push(added[i].id.as_str());
        at = added[i].parent_id.as_deref();
    }
    chain.reverse();
    chain
}

/// Provisional (#464, ADR 0034 section 15): moves the ends of edges onto references. An edge is drawn between one place of each
/// end: the pair whose deepest common group is deepest, ties to the earlier place of the source, then of the target (the
/// primary is the first place, so an edge stays at the primary unless a reference is strictly deeper). Each edge is moved,
/// never copied; the source stays the source; a self-loop stays at the primary.
fn attribute_edges(
    out: &mut Graph,
    added: &[Node],
    made: &BTreeMap<String, usize>,
    places: &BTreeMap<String, Vec<(String, Option<String>)>>,
    primary_group: &BTreeMap<String, Option<String>>,
) {
    // A place: its node id (the node or a reference) and the groups above it, outermost first.
    type Place = (String, Vec<String>);
    let chain = |group: Option<&str>| -> Vec<String> {
        group_chain(added, made, group)
            .into_iter()
            .map(str::to_string)
            .collect()
    };
    let mut held: BTreeMap<&str, Vec<Place>> = BTreeMap::new();
    for (node, list) in places {
        held.insert(
            node.as_str(),
            list.iter()
                .map(|(id, group)| (id.clone(), chain(group.as_deref())))
                .collect(),
        );
    }
    let single = |node: &str| -> Vec<Place> {
        vec![(
            node.to_string(),
            chain(primary_group.get(node).and_then(|g| g.as_deref())),
        )]
    };
    for edge in out.edges.iter_mut() {
        let Some(target) = edge.target.clone() else {
            continue;
        };
        if edge.source == target
            || !(held.contains_key(edge.source.as_str()) || held.contains_key(target.as_str()))
        {
            continue;
        }
        let from = held
            .get(edge.source.as_str())
            .cloned()
            .unwrap_or_else(|| single(&edge.source));
        let to = held
            .get(target.as_str())
            .cloned()
            .unwrap_or_else(|| single(&target));
        let mut best: Option<(usize, usize, usize)> = None;
        for (i, a) in from.iter().enumerate() {
            for (j, b) in to.iter().enumerate() {
                let depth = a.1.iter().zip(&b.1).take_while(|(x, y)| x == y).count();
                if best.is_none_or(|(d, _, _)| depth > d) {
                    best = Some((depth, i, j));
                }
            }
        }
        if let Some((_, i, j)) = best {
            edge.source = from[i].0.clone();
            edge.target = Some(to[j].0.clone());
        }
    }
}

/// Merges every group whose only child is a group into that child (outer groups come first in `added`, so a chain
/// accumulates its label on the way in).
fn compress_chains(nodes: &[Node], added: &mut Vec<Node>) {
    let mut children: BTreeMap<&str, usize> = BTreeMap::new();
    for n in nodes.iter().chain(added.iter()) {
        if let Some(p) = &n.parent_id {
            *children.entry(p.as_str()).or_insert(0) += 1;
        }
    }
    let single: std::collections::BTreeSet<String> = added
        .iter()
        .filter(|g| children.get(g.id.as_str()) == Some(&1))
        .map(|g| g.id.clone())
        .collect();
    drop(children);
    let at: BTreeMap<String, usize> = added
        .iter()
        .enumerate()
        .map(|(i, g)| (g.id.clone(), i))
        .collect();
    let mut gone = vec![false; added.len()];
    for i in 0..added.len() {
        let Some(p) = added[i].parent_id.clone() else {
            continue;
        };
        if !single.contains(&p) {
            continue;
        }
        let Some(&pi) = at.get(&p) else { continue };
        let (label, up) = (added[pi].label.clone(), added[pi].parent_id.clone());
        added[i].label = format!("{label}/{}", added[i].label);
        added[i].parent_id = up;
        gone[pi] = true;
    }
    let mut keep = gone.iter().map(|g| !g);
    added.retain(|_| keep.next().unwrap_or(true));
}

/// `graph` with the communities of every container that has more than `threshold` children (`with_communities`) as
/// containers of kind `community`, after the graph's nodes. Each is labelled after its most strongly connected member
/// (the node below it with the most edges, ties to the earlier node), with the number of the others: `parse +11`; the
/// one that gathers children without links is `unlinked (12)`.
/// `threshold` 0, or a graph without communities, returns the graph as it is.
pub fn with_community_containers(graph: &Graph, threshold: usize) -> Result<Graph, String> {
    with_community_containers_except(graph, threshold, &Hubs::default(), &Detection::default())
}

/// Provisional: the labels of the clusters `with_community_containers_except` adds, from what they depend on: `parent`
/// (by index: the `real` nodes of the graph first, then the clusters, each with its container or cluster), the edges
/// per graph node by weight (`degree`: self-loops once, unresolved edges not at all), the clusters' ids (the one that
/// gathers children without links is named for what it is) and the name of a graph node (its label, else its id). A
/// cluster is named after the best connected node below it (ties to the earlier node) with the number of the others:
/// `parse +11`.
pub fn community_cluster_labels(
    real: usize,
    parent: &[Option<usize>],
    degree: &[usize],
    cluster_ids: &[&str],
    node_name: &dyn Fn(usize) -> String,
) -> Vec<String> {
    let total = real + cluster_ids.len();
    let (below, best) = below_and_best(real, total, parent, degree);
    (real..total)
        .map(|cluster| {
            let name = best[cluster].map_or_else(|| "community".to_string(), node_name);
            // The gathering of the children without links is named for what it is.
            if cluster_ids[cluster - real].ends_with(":unlinked") {
                format!("unlinked ({})", below[cluster])
            } else if below[cluster] > 1 {
                format!("{name} +{}", below[cluster] - 1)
            } else {
                name
            }
        })
        .collect()
}

/// For every cluster (the entries of `parent` from `real` on) the number of graph nodes below it and the best connected of them (the
/// most edges by `degree`, ties to the earlier node). One pass over the containment from the leaves up, each node read once and
/// merged into its parent; walking up from every node reads the whole chain of every one of them (#551). The answer is the walk's.
fn below_and_best(
    real: usize,
    total: usize,
    parent: &[Option<usize>],
    degree: &[usize],
) -> (Vec<usize>, Vec<Option<usize>>) {
    let mut count: Vec<usize> = vec![0; total];
    let mut best: Vec<Option<usize>> = vec![None; total];
    let mut children: Vec<usize> = vec![0; total];
    for p in parent.iter().take(total).flatten() {
        children[*p] += 1;
    }
    for n in 0..real {
        count[n] = 1;
        best[n] = Some(n);
    }
    let mut ready: Vec<usize> = (0..total).filter(|&n| children[n] == 0).collect();
    let mut head = 0;
    while head < ready.len() {
        let n = ready[head];
        head += 1;
        if let Some(p) = parent[n] {
            count[p] += count[n];
            // The better of the two; equal degrees go to the earlier node.
            best[p] = match (best[p], best[n]) {
                (Some(a), Some(b)) => Some(
                    if degree[b] > degree[a] || (degree[b] == degree[a] && b < a) {
                        b
                    } else {
                        a
                    },
                ),
                (a, b) => a.or(b),
            };
            children[p] -= 1;
            if children[p] == 0 {
                ready.push(p);
            }
        }
    }
    // A cluster is not a node of the graph: its own entry counted none of itself.
    let below = (0..total)
        .map(|n| if n < real { 0 } else { count[n] })
        .collect();
    (below, best)
}

/// `with_community_containers`, leaving the `hubs` out of Louvain (`with_communities_except`): a hub stays a direct
/// child of its container instead of pulling the others into one community. `detection` chooses the algorithm and the
/// resolution (#237; the default: Louvain at 1).
pub fn with_community_containers_except(
    graph: &Graph,
    threshold: usize,
    hubs: &Hubs,
    detection: &Detection,
) -> Result<Graph, String> {
    with_community_containers_cow(Cow::Borrowed(graph), threshold, hubs, detection)
        .map(Cow::into_owned)
}

/// Whether some container, or the top level, has more than `threshold` children: only those can be divided. Reads the
/// parents by position (an interned table, no copy of an id), as `overview::hierarchy` does, so it counts the same children.
fn has_container_over(graph: &Graph, threshold: usize) -> bool {
    let index = arqlet_model::ids::IdIndex::last(graph.nodes.iter().map(|n| n.id.as_str()));
    let mut children = vec![0usize; graph.nodes.len()];
    let mut roots = 0usize;
    for node in &graph.nodes {
        match node.parent_id.as_deref().and_then(|p| index.get(p)) {
            Some(p) => children[p] += 1,
            None => roots += 1,
        }
    }
    roots > threshold || children.iter().any(|&c| c > threshold)
}

/// `with_community_containers_except` for a graph that may stay as it is (provisional, #262): the graph itself, not a copy
/// of it, when nothing is divided (no container has more than `threshold` children, or Louvain finds nothing to
/// split). The same graph as the owned function returns, which clones it in that case.
pub fn with_community_containers_cow<'a>(
    graph: Cow<'a, Graph>,
    threshold: usize,
    hubs: &Hubs,
    detection: &Detection,
) -> Result<Cow<'a, Graph>, String> {
    if threshold == 0 || !has_container_over(&graph, threshold) {
        return Ok(graph);
    }
    let h = with_communities_within(
        hierarchy(&graph),
        threshold,
        hubs,
        detection,
        &mut Budget::unlimited(),
    )?;
    if h.ids.len() == h.real {
        return Ok(graph);
    }
    let graph: &Graph = &graph;
    // Edges per graph node (by weight): self-loops count once, unresolved edges not at all.
    let index = arqlet_model::ids::IdIndex::last(graph.nodes.iter().map(|n| n.id.as_str()));
    let mut degree = vec![0usize; h.real];
    for edge in &graph.edges {
        let Some(target) = edge.target.as_deref() else {
            continue;
        };
        if let (Some(a), Some(b)) = (index.get(edge.source.as_str()), index.get(target)) {
            // By weight: an edge standing for several counts as many (saturating: 32-bit in WASM).
            degree[a] = degree[a].saturating_add(edge.count());
            if b != a {
                degree[b] = degree[b].saturating_add(edge.count());
            }
        }
    }
    let mut out = graph.clone();
    for (i, node) in out.nodes.iter_mut().enumerate() {
        node.parent_id = h.parent[i].map(|p| h.ids[p].clone());
    }
    let cluster_ids: Vec<&str> = h.ids.iter().skip(h.real).map(String::as_str).collect();
    let labels = community_cluster_labels(h.real, &h.parent, &degree, &cluster_ids, &|b| {
        let node = &graph.nodes[b];
        if node.label.is_empty() {
            node.id.clone()
        } else {
            node.label.clone()
        }
    });
    for (k, label) in labels.into_iter().enumerate() {
        let cluster = h.real + k;
        out.nodes.push(Node {
            apex: Default::default(),
            points: None,
            id: h.ids[cluster].clone(),
            kind: COMMUNITY_KIND.into(),
            label,
            parent_id: h.parent[cluster].map(|p| h.ids[p].clone()),
            shape: Default::default(),
        });
    }
    Ok(Cow::Owned(out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::overview::COMMUNITY_PREFIX;

    /// (#551) The one pass over the containment gives what walking up from every node gives: the count below each cluster and the
    /// best connected node (ties to the earlier), on random forests of nodes and clusters with equal degrees often.
    #[test]
    fn below_and_best_equal_the_walk_up_from_every_node() {
        let mut seed = 12345u64;
        let mut next = |bound: usize| -> usize {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((seed >> 33) as usize) % bound.max(1)
        };
        for round in 0..300 {
            let real = 1 + next(40);
            let clusters = next(12);
            let total = real + clusters;
            // A parent has a higher place in a shuffled order than its children, so there is no cycle; the order of the indices is random.
            let mut order: Vec<usize> = (0..total).collect();
            for i in (1..total).rev() {
                order.swap(i, next(i + 1));
            }
            let mut parent: Vec<Option<usize>> = vec![None; total];
            for k in 0..total {
                let n = order[k];
                // Clusters have a container; graph nodes that are parents are real containers or clusters.
                if k + 1 < total && (n >= real || next(4) != 0) {
                    let up = order[k + 1 + next(total - k - 1)];
                    parent[n] = Some(up);
                }
            }
            let degree: Vec<usize> = (0..real).map(|_| next(4)).collect();
            let mut below_ref = vec![0usize; total];
            let mut best_ref: Vec<Option<usize>> = vec![None; total];
            for node in 0..real {
                let mut up = parent[node];
                while let Some(cluster) = up {
                    if cluster >= real {
                        below_ref[cluster] += 1;
                        if best_ref[cluster].is_none_or(|b| degree[node] > degree[b]) {
                            best_ref[cluster] = Some(node);
                        }
                    }
                    up = parent[cluster];
                }
            }
            let (below, best) = below_and_best(real, total, &parent, &degree);
            for c in real..total {
                assert_eq!(below[c], below_ref[c], "round {round}, cluster {c}");
                assert_eq!(best[c], best_ref[c], "round {round}, cluster {c}");
            }
        }
    }

    /// A file of 40 functions in four groups of ten: each group a ring with chords, one edge between neighbouring groups.
    fn grouped() -> Graph {
        let mut nodes = vec![
            serde_json::json!({"id": "file", "kind": "file", "label": "file", "parentId": null}),
        ];
        let mut edges = Vec::new();
        for g in 0..4 {
            for k in 0..10 {
                let id = format!("g{g}n{k}");
                nodes.push(serde_json::json!({"id": id, "kind": "function", "label": format!("f{g}_{k}"), "parentId": "file"}));
                edges.push(serde_json::json!({"id": format!("r{g}_{k}"), "kind": "calls", "source": id, "target": format!("g{g}n{}", (k + 1) % 10)}));
                if k % 2 == 0 {
                    edges.push(serde_json::json!({"id": format!("c{g}_{k}"), "kind": "calls", "source": id, "target": format!("g{g}n{}", (k + 5) % 10)}));
                }
            }
            // The hub of each group: three more edges inside it.
            for k in [2, 4, 6] {
                edges.push(serde_json::json!({"id": format!("h{g}_{k}"), "kind": "calls", "source": format!("g{g}n0"), "target": format!("g{g}n{k}")}));
            }
            edges.push(serde_json::json!({"id": format!("x{g}"), "kind": "calls", "source": format!("g{g}n3"), "target": format!("g{}n3", (g + 1) % 4)}));
        }
        serde_json::from_value(serde_json::json!({"nodes": nodes, "edges": edges})).unwrap()
    }

    /// Nothing to divide: the graph itself comes back (no copy), and what is divided is what the owned function gives.
    #[test]
    fn the_cow_function_borrows_what_it_does_not_divide() {
        let graph = grouped();
        let (hubs, detection) = (Hubs::default(), Detection::default());
        // 41 nodes, no container over 1000 children: nothing divided.
        let same =
            with_community_containers_cow(Cow::Borrowed(&graph), 1000, &hubs, &detection).unwrap();
        assert!(matches!(same, Cow::Borrowed(_)));
        let owned = with_community_containers_except(&graph, 1000, &hubs, &detection).unwrap();
        assert_eq!(
            serde_json::to_string(&*same).unwrap(),
            serde_json::to_string(&owned).unwrap()
        );
        // A threshold the file's children exceed: divided, and both functions agree.
        let cow =
            with_community_containers_cow(Cow::Borrowed(&graph), 8, &hubs, &detection).unwrap();
        let owned = with_community_containers_except(&graph, 8, &hubs, &detection).unwrap();
        assert_eq!(
            serde_json::to_string(&*cow).unwrap(),
            serde_json::to_string(&owned).unwrap()
        );
        assert!(owned.nodes.len() > graph.nodes.len());
        assert!(matches!(cow, Cow::Owned(_)));
    }

    #[test]
    fn communities_become_containers_named_after_their_best_connected_member() {
        let graph = grouped();
        let out = with_community_containers(&graph, 20).unwrap();
        arqlet_model::validate(&out).unwrap();
        let added: Vec<&Node> = out
            .nodes
            .iter()
            .filter(|n| n.kind == COMMUNITY_KIND)
            .collect();
        assert_eq!(
            added.len(),
            4,
            "{:?}",
            added.iter().map(|n| &n.id).collect::<Vec<_>>()
        );
        for community in &added {
            assert!(community.id.starts_with(COMMUNITY_PREFIX));
            assert_eq!(community.parent_id.as_deref(), Some("file"));
            let members: Vec<&Node> = out
                .nodes
                .iter()
                .filter(|n| n.parent_id.as_deref() == Some(community.id.as_str()))
                .collect();
            assert_eq!(members.len(), 10);
            let group = &members[0].id[..2];
            assert!(
                members.iter().all(|n| n.id.starts_with(group)),
                "one group per community"
            );
            // The hub n0 has the most edges.
            assert_eq!(community.label, format!("f{}_0 +9", &group[1..]));
        }
        // Edges and the source's other nodes are unchanged; only parents moved.
        assert_eq!(out.edges.len(), graph.edges.len());
        assert_eq!(out.nodes.len(), graph.nodes.len() + 4);
    }

    #[test]
    fn given_groups_become_nested_containers_and_louvain_divides_only_what_is_still_large() {
        let graph = grouped();
        // Groups 0 and 1 are one domain ("core"), split into their two files; group 2 is "io"; group 3 has no path.
        let mut groups = BTreeMap::new();
        for g in 0..3 {
            for k in 0..10 {
                let path = match g {
                    0 => vec!["core".to_string(), "a.rs".to_string()],
                    1 => vec!["core".to_string(), "b.rs".to_string()],
                    _ => vec!["io".to_string()],
                };
                groups.insert(format!("g{g}n{k}"), path);
            }
        }
        groups.insert("unknown".into(), vec!["x".into()]);
        let out = with_given_groups(&graph, &groups).unwrap();
        arqlet_model::validate(&out).unwrap();
        let group = |id: &str| out.nodes.iter().find(|n| n.id == id).unwrap();
        assert_eq!(group("group:file:core").parent_id.as_deref(), Some("file"));
        assert_eq!(
            group("group:file:core/a.rs").parent_id.as_deref(),
            Some("group:file:core")
        );
        assert_eq!(group("group:file:core/a.rs").label, "a.rs");
        assert_eq!(
            group("g0n3").parent_id.as_deref(),
            Some("group:file:core/a.rs")
        );
        assert_eq!(group("g2n3").parent_id.as_deref(), Some("group:file:io"));
        assert_eq!(
            group("g3n3").parent_id.as_deref(),
            Some("file"),
            "no path: stays where it was"
        );
        assert_eq!(out.nodes.iter().filter(|n| n.kind == GROUP_KIND).count(), 4);
        // Louvain afterwards: "file" now has 3 groups and 10 functions (13 children), below 20; nothing more is added.
        let both = with_community_containers(&out, 20).unwrap();
        assert_eq!(both.nodes.len(), out.nodes.len());
    }

    #[test]
    fn a_partly_shown_container_gathers_the_others_in_a_rest() {
        let graph = grouped();
        let partial = BTreeMap::from([(
            "file".to_string(),
            vec!["g0n0".to_string(), "g2n5".to_string()],
        )]);
        let out = with_partial(&graph, &partial).unwrap();
        arqlet_model::validate(&out).unwrap();
        let node = |id: &str| out.nodes.iter().find(|n| n.id == id).unwrap();
        assert_eq!(node("g0n0").parent_id.as_deref(), Some("file"));
        assert_eq!(node("g2n5").parent_id.as_deref(), Some("file"));
        assert_eq!(node("g1n1").parent_id.as_deref(), Some("rest:file"));
        assert_eq!(node("rest:file").label, "+38 more");
        assert_eq!(node("rest:file").kind, REST_KIND);
        // Every child shown, or an unknown container: nothing to gather.
        let all: Vec<String> = graph
            .nodes
            .iter()
            .filter(|n| n.parent_id.is_some())
            .map(|n| n.id.clone())
            .collect();
        let none = with_partial(&graph, &BTreeMap::from([("file".to_string(), all)])).unwrap();
        assert_eq!(none.nodes.len(), graph.nodes.len());
        let unknown =
            with_partial(&graph, &BTreeMap::from([("nope".to_string(), vec![])])).unwrap();
        assert_eq!(unknown.nodes.len(), graph.nodes.len());
    }

    #[test]
    fn a_group_id_that_a_node_has_is_refused() {
        let mut graph = grouped();
        graph.nodes.push(Node {
            apex: Default::default(),
            points: None,
            id: "group:file:core".into(),
            kind: "x".into(),
            label: "x".into(),
            parent_id: None,
            shape: Default::default(),
        });
        let groups = BTreeMap::from([("g0n0".to_string(), vec!["core".to_string()])]);
        assert!(with_given_groups(&graph, &groups).is_err());
    }

    #[test]
    fn below_the_threshold_or_off_the_graph_is_returned_as_it_is() {
        let graph = grouped();
        let json = |g: &Graph| serde_json::to_string(g).unwrap();
        assert_eq!(
            json(&with_community_containers(&graph, 0).unwrap()),
            json(&graph)
        );
        assert_eq!(
            json(&with_community_containers(&graph, 40).unwrap()),
            json(&graph)
        );
    }
}
