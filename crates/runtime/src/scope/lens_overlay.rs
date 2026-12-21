//! Provisional (#650, ADR 0049 section 5a): `openOverlay`, the scene of an overlay without the whole model resident.
//!
//! An **overlay** is a layout of the whole model that the host made earlier: the grouping tree with a box for every node, and
//! the aggregated edges between groups with their counts (`links`, each edge lifted to the outermost differing containers of
//! its ends). The scene is a cut through that tree: the top-level groups always, and the children of every group named in
//! `expand` (with its ancestors). Places and counts are the overlay's; the engine lays out and moves nothing.
//!
//! What the overlay lacks (kind, label, adjacency) comes by the demand protocol of `openScope`: the first demand names the
//! top-level ids, opening a group demands the children of that group, nothing deeper. The blocks are certified like those of a
//! scope and checked against the overlay (an id the store lacks, another parent: `blockMismatch`). A request or block of
//! another revision than the overlay's is `stale`. With `graph` in the request the content is that resident model and nothing
//! is demanded; the answer is the same. Pure: no state between requests (the session form is `lens_overlay_session`).
//!
//! Options, all omitted by default (#836): `realEdges: true` draws an edge of a visible child of an open group to a node outside
//! that group from the child (not from the container: the edge's own ends, shown as the nodes that show them), taken from the
//! adjacency the demand already loads (`real` on the scene edge counts them); `withPayload: true` puts the payload of the shown
//! nodes on them, from the blocks (`payload: {nodes: {id: P}}`, demanded with `payload: true`) or, with a resident `graph`, from the
//! request's `payload: {nodes: {id: P}}`.
use super::*;
use arqlet_model::StableSort;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OverlayNode {
    id: String,
    #[serde(default)]
    parent_id: Option<String>,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

#[derive(Deserialize)]
struct Link {
    source: String,
    target: String,
    count: u64,
}

/// The overlay as read: the nodes in the order given, the parent of each by index, and the children of each ordered by id.
struct Tree {
    revision: Value,
    nodes: Vec<OverlayNode>,
    index: BTreeMap<String, usize>,
    parent: Vec<Option<usize>>,
    children: Vec<Vec<usize>>,
    below: Vec<usize>,
    /// Levels below the roots (a root has 0), and the node indices ordered by depth, roots first.
    depth: Vec<usize>,
    by_depth: Vec<usize>,
    links: Option<Vec<Link>>,
}

fn bad(message: String) -> Value {
    refusal("overlay", message)
}

fn stale(overlay_revision: &Value, other: &Value, what: &str) -> Value {
    let mut e = refusal(
        "stale",
        format!("the {what} is for revision {other}, the overlay was made at {overlay_revision}"),
    );
    e["storeRevision"] = overlay_revision.clone();
    e
}

/// The revision of an overlay and which of its nodes have children, after the whole overlay is checked (the session form validates
/// before it holds anything).
pub(super) fn describe(overlay: &Value) -> Result<(Value, BTreeMap<String, bool>), Value> {
    let tree = parse_tree(overlay)?;
    let has = tree
        .nodes
        .iter()
        .enumerate()
        .map(|(i, n)| (n.id.clone(), !tree.children[i].is_empty()))
        .collect();
    Ok((tree.revision, has))
}

fn parse_tree(overlay: &Value) -> Result<Tree, Value> {
    #[derive(Deserialize)]
    struct Raw {
        #[serde(default)]
        revision: Value,
        nodes: Vec<OverlayNode>,
        #[serde(default)]
        links: Option<Vec<Link>>,
    }
    let raw: Raw = serde_json::from_value(overlay.clone())
        .map_err(|e| bad(format!("the overlay is malformed: {e}")))?;
    if raw.revision.is_null() {
        return Err(bad("the overlay needs a revision".into()));
    }
    let mut index = BTreeMap::new();
    for (i, n) in raw.nodes.iter().enumerate() {
        if index.insert(n.id.clone(), i).is_some() {
            return Err(bad(format!("node {} is twice in the overlay", n.id)));
        }
        if n.width < 0.0 || n.height < 0.0 {
            return Err(bad(format!("node {} has a negative size", n.id)));
        }
    }
    let mut parent = Vec::with_capacity(raw.nodes.len());
    let mut children = vec![Vec::new(); raw.nodes.len()];
    for (i, n) in raw.nodes.iter().enumerate() {
        let up = match n.parent_id.as_deref() {
            None => None,
            Some(p) => Some(*index.get(p).ok_or_else(|| {
                bad(format!(
                    "node {} names parent {p}, which is not in the overlay",
                    n.id
                ))
            })?),
        };
        if let Some(u) = up {
            children[u].push(i);
        }
        parent.push(up);
    }
    // Depth once for every node (a walk up stops at the first node with a depth; a node met again on the walk is a cycle), then
    // the descendants counted from the deepest level up: linear in the nodes.
    let n = raw.nodes.len();
    let mut depth = vec![usize::MAX; n];
    let mut on_walk = vec![false; n];
    for i in 0..n {
        let mut walk = Vec::new();
        let mut at = Some(i);
        while let Some(a) = at.filter(|a| depth[*a] == usize::MAX) {
            if std::mem::replace(&mut on_walk[a], true) {
                return Err(bad(format!(
                    "node {} is in a cycle of parents",
                    raw.nodes[a].id
                )));
            }
            walk.push(a);
            at = parent[a];
        }
        let mut d = at.map_or(0, |u| depth[u] + 1);
        for a in walk.into_iter().rev() {
            depth[a] = d;
            d += 1;
        }
    }
    let mut by_depth: Vec<usize> = (0..n).collect();
    by_depth.stable_sort_by_key(|i| depth[*i]);
    let mut below = vec![0usize; n];
    for i in by_depth.iter().rev() {
        if let Some(u) = parent[*i] {
            below[u] += below[*i] + 1;
        }
    }
    for list in &mut children {
        list.stable_sort_by(|a, b| raw.nodes[*a].id.cmp(&raw.nodes[*b].id));
    }
    for l in raw.links.iter().flatten() {
        for end in [&l.source, &l.target] {
            if !index.contains_key(end) {
                return Err(bad(format!(
                    "a link names {end}, which is not in the overlay"
                )));
            }
        }
        if l.count == 0 {
            return Err(bad(format!(
                "the link {} to {} has no count",
                l.source, l.target
            )));
        }
    }
    Ok(Tree {
        revision: raw.revision,
        nodes: raw.nodes,
        index,
        parent,
        children,
        below,
        depth,
        by_depth,
        links: raw.links,
    })
}

impl Tree {
    /// The ends an edge between `s` and `t` attaches to: the outermost differing containers (a container and its own descendant:
    /// the container and the child on the path; a self-loop: the node twice). Climbs by depth: no path is built.
    fn attach(&self, s: usize, t: usize) -> (usize, usize) {
        if s == t {
            return (s, s);
        }
        let up = |i: usize| self.parent[i].expect("a node below the root has a parent");
        let (mut a, mut b) = (s, t);
        let (mut last_a, mut last_b) = (None, None);
        while self.depth[a] > self.depth[b] {
            last_a = Some(a);
            a = up(a);
        }
        while self.depth[b] > self.depth[a] {
            last_b = Some(b);
            b = up(b);
        }
        if a == b {
            // One end is an ancestor of the other: it stays, and the other is the child on the path.
            return (last_a.unwrap_or(a), last_b.unwrap_or(b));
        }
        while self.parent[a] != self.parent[b] {
            a = up(a);
            b = up(b);
        }
        (a, b)
    }
}

pub(crate) fn open_overlay_response(v: &Value) -> Value {
    match run(v) {
        Ok(v) | Err(v) => v,
    }
}

/// An optional boolean of the request: absent or null is false.
fn flag(v: &Value, key: &str) -> Result<bool, Value> {
    match v.get(key).filter(|x| !x.is_null()) {
        None => Ok(false),
        Some(b) => b
            .as_bool()
            .ok_or_else(|| refusal(key, format!("{key} must be true or false"))),
    }
}

pub(super) fn run(v: &Value) -> Result<Value, Value> {
    let tree = parse_tree(&v["overlay"])?;
    let real = flag(v, "realEdges")?;
    let with_payload = flag(v, "withPayload")?;
    if let Some(r) = v.get("revision").filter(|r| !r.is_null()) {
        if *r != tree.revision {
            return Err(stale(&tree.revision, r, "request"));
        }
    }
    let resident = match v.get("graph").filter(|g| !g.is_null()) {
        Some(g) => Some(
            serde_json::from_value::<Graph>(g.clone())
                .map_err(|e| refusal("graph", e.to_string()))?,
        ),
        None => None,
    };
    // Without links the whole model must be there to lift them: said before any demand.
    if tree.links.is_none() && resident.is_none() {
        return Err(bad(
            "an overlay needs `links` unless the request carries the whole model".into(),
        ));
    }
    // The groups to open: with their ancestors; a node without children is named and ignored; an unknown id is refused.
    let mut open = vec![false; tree.nodes.len()];
    let mut ignored: Vec<&str> = Vec::new();
    let names: Vec<&str> = match v.get("expand").filter(|e| !e.is_null()) {
        None => Vec::new(),
        Some(list) => list
            .as_array()
            .and_then(|l| l.iter().map(Value::as_str).collect())
            .ok_or_else(|| refusal("expand", "expand must be a list of ids".into()))?,
    };
    for id in names {
        let i = *tree
            .index
            .get(id)
            .ok_or_else(|| refusal("expand", format!("{id} is not in the overlay")))?;
        if tree.children[i].is_empty() {
            ignored.push(id);
            continue;
        }
        // Up to the first ancestor that is open already: every node is marked once.
        let mut at = Some(i);
        while let Some(a) = at.filter(|a| !open[*a]) {
            open[a] = true;
            at = tree.parent[a];
        }
    }
    ignored.sort_unstable();
    ignored.dedup();
    let mut visible = vec![false; tree.nodes.len()];
    for i in 0..tree.nodes.len() {
        visible[i] = tree.parent[i].is_none_or(|p| open[p]);
    }

    // The content of the visible nodes: the resident model, or the blocks, or the demand for what the blocks lack.
    let wanted: Vec<usize> = (0..tree.nodes.len()).filter(|i| visible[*i]).collect();
    let mut loaded_counts = None;
    let mut payloads: BTreeMap<String, Value> = BTreeMap::new();
    let (content, edges): (BTreeMap<String, Node>, Vec<Edge>) = match resident {
        Some(g) => {
            let mut nodes = BTreeMap::new();
            for n in g.nodes.into_iter() {
                if let Some(twice) = nodes.insert(n.id.clone(), n) {
                    return Err(refusal(
                        "graph",
                        format!("node {} is twice in the graph", twice.id),
                    ));
                }
            }
            if with_payload {
                if let Some(map) = v["payload"]["nodes"].as_object() {
                    payloads = map.iter().map(|(k, p)| (k.clone(), p.clone())).collect();
                }
            }
            (nodes, g.edges.to_vec())
        }
        None => {
            let blocks = parse_blocks(v)?;
            let mut revision = Some(tree.revision.clone());
            let mut loaded = load_blocks(&blocks, &mut revision).map_err(|mut e| {
                if e["error"] == "stale" {
                    e["storeRevision"] = tree.revision.clone();
                }
                e
            })?;
            let need: Vec<String> = wanted
                .iter()
                .map(|i| tree.nodes[*i].id.clone())
                .filter(|id| {
                    !loaded.missing.contains(id)
                        && (!loaded.adjacency.contains_key(id)
                            || (with_payload && !loaded.payload_stated.contains(id)))
                })
                .collect();
            if !need.is_empty() {
                let max_demand = v["maxDemand"].as_u64().map_or(DEFAULT_MAX_DEMAND, |m| {
                    usize::try_from(m).unwrap_or(usize::MAX)
                });
                let round = v["round"].as_u64().unwrap_or(0);
                let mut demand = chunked_adjacency_demand(need, round, max_demand);
                if with_payload {
                    demand["demand"]["blocks"][0]["payload"] = json!(true);
                }
                return Err(demand);
            }
            loaded_counts = Some(json!({"nodes": loaded.nodes.len(), "edges": loaded.edges.len()}));
            if with_payload {
                payloads = std::mem::take(&mut loaded.payload);
            }
            (loaded.nodes, loaded.edges.into_values().collect())
        }
    };
    let content_code = if loaded_counts.is_some() {
        "blockMismatch"
    } else {
        "graph"
    };
    for i in &wanted {
        let o = &tree.nodes[*i];
        let n = content.get(&o.id).ok_or_else(|| {
            refusal(
                content_code,
                format!("the overlay names {}, the store does not have it", o.id),
            )
        })?;
        if n.parent_id != o.parent_id {
            return Err(refusal(
                content_code,
                format!(
                    "node {} has another parent in the store than in the overlay",
                    o.id
                ),
            ));
        }
    }

    // The links: the overlay's, or lifted from the resident model's edges.
    let lifted: Vec<(usize, usize, u64)>;
    let links: Vec<(usize, usize, u64)> = match &tree.links {
        Some(l) => l
            .iter()
            .map(|l| (tree.index[&l.source], tree.index[&l.target], l.count))
            .collect(),
        None => {
            let mut count: BTreeMap<(usize, usize), u64> = BTreeMap::new();
            for e in &edges {
                let (Some(s), Some(t)) = (
                    tree.index.get(&e.source),
                    e.target.as_ref().and_then(|t| tree.index.get(t)),
                ) else {
                    continue;
                };
                let ends = tree.attach(*s, *t);
                let c = count.entry(ends).or_default();
                *c = c.saturating_add(1);
            }
            lifted = count.into_iter().map(|((s, t), c)| (s, t, c)).collect();
            lifted
        }
    };

    // Provisional (#836): the blocks carry real edges; the overlay's counts may not be below what they lift to (they may be above:
    // the blocks hold only the edges of the shown nodes).
    if loaded_counts.is_some() && tree.links.is_some() {
        let mut given: BTreeMap<(usize, usize), u64> = BTreeMap::new();
        for (s, t, c) in &links {
            let k = given.entry((*s, *t)).or_default();
            *k = k.saturating_add(*c);
        }
        let mut carried: BTreeMap<(usize, usize), u64> = BTreeMap::new();
        for e in &edges {
            if let (Some(s), Some(t)) = (
                tree.index.get(&e.source),
                e.target.as_ref().and_then(|t| tree.index.get(t)),
            ) {
                *carried.entry(tree.attach(*s, *t)).or_default() += 1;
            }
        }
        for ((s, t), c) in carried {
            if given.get(&(s, t)).copied().unwrap_or(0) < c {
                return Err(bad(format!(
                    "the overlay counts {} edges from {} to {}, the blocks carry {c} that lift to it",
                    given.get(&(s, t)).copied().unwrap_or(0),
                    tree.nodes[s].id,
                    tree.nodes[t].id
                )));
            }
        }
    }
    // The scene: a link between visible nodes is an edge; inside one closed visible node it is counted there.
    // The visible node each node shows as, once for all: roots first, so the parent's is known.
    let mut shown = vec![0usize; tree.nodes.len()];
    for i in &tree.by_depth {
        shown[*i] = if visible[*i] {
            *i
        } else {
            shown[tree.parent[*i].expect("a hidden node has a parent")]
        };
    }
    let rep = |i: usize| shown[i];
    // Provisional (#836): the real edges of a visible child of an open group to a node outside that group are drawn from the nodes that
    // show their ends; each is taken out of the link it was lifted into. The edges are those the blocks carry (every edge of a
    // visible node) or the resident model's.
    let mut real_pairs: BTreeMap<(usize, usize), u64> = BTreeMap::new();
    let mut links = links;
    if real {
        let under = |mut y: usize, group: usize| {
            while tree.depth[y] > tree.depth[group] {
                y = tree.parent[y].expect("a node below the root has a parent");
            }
            y == group
        };
        let outside =
            |x: usize, y: usize| visible[x] && tree.parent[x].is_some_and(|p| !under(y, p));
        let mut take: BTreeMap<(usize, usize), u64> = BTreeMap::new();
        for e in &edges {
            let (Some(&s), Some(&t)) = (
                tree.index.get(&e.source),
                e.target.as_ref().and_then(|t| tree.index.get(t)),
            ) else {
                continue;
            };
            if outside(s, t) || outside(t, s) {
                *take.entry(tree.attach(s, t)).or_default() += 1;
                *real_pairs.entry((rep(s), rep(t))).or_default() += 1;
            }
        }
        for l in links.iter_mut() {
            if let Some(k) = take.get_mut(&(l.0, l.1)) {
                let n = (*k).min(l.2);
                l.2 -= n;
                *k -= n;
            }
        }
        links.retain(|l| l.2 > 0);
    }
    let mut scene_edges: BTreeMap<(&str, &str), u64> = BTreeMap::new();
    let mut inside = vec![0u64; tree.nodes.len()];
    let mut real_count: BTreeMap<(&str, &str), u64> = BTreeMap::new();
    for ((rs, rt), c) in real_pairs {
        let key = (tree.nodes[rs].id.as_str(), tree.nodes[rt].id.as_str());
        *scene_edges.entry(key).or_default() += c;
        real_count.insert(key, c);
    }
    for (s, t, c) in links {
        let (rs, rt) = (rep(s), rep(t));
        if rs != rt || (s == t && visible[s]) {
            let k = scene_edges
                .entry((tree.nodes[rs].id.as_str(), tree.nodes[rt].id.as_str()))
                .or_default();
            *k = k.saturating_add(c);
        } else {
            inside[rs] = inside[rs].saturating_add(c);
        }
    }
    let mut by_id = wanted.clone();
    by_id.stable_sort_by(|a, b| tree.nodes[*a].id.cmp(&tree.nodes[*b].id));
    let nodes: Vec<Value> = by_id
        .iter()
        .map(|i| {
            let (o, n) = (&tree.nodes[*i], &content[&tree.nodes[*i].id]);
            let mut j = json!({"id": o.id, "kind": n.kind, "label": n.label,
                "x": o.x, "y": o.y, "width": o.width, "height": o.height});
            if let Some(p) = &o.parent_id {
                j["parentId"] = json!(p);
            }
            if tree.below[*i] > 0 {
                j["below"] = json!(tree.below[*i]);
            }
            if open[*i] {
                j["open"] = json!(true);
            }
            if inside[*i] > 0 {
                j["edgesInside"] = json!(inside[*i]);
            }
            if let Some(p) = payloads.get(&o.id) {
                j["payload"] = p.clone();
            }
            j
        })
        .collect();
    let closed = wanted
        .iter()
        .filter(|i| !tree.children[**i].is_empty() && !open[**i])
        .count();
    let mut answer = json!({
        "ok": true, "op": "openOverlay",
        "overlay": {"revision": tree.revision, "nodes": tree.nodes.len()},
        "nodes": nodes,
        "edges": scene_edges.iter().map(|((s, t), c)| {
            let mut e = json!({"id": format!("{}:{s}>{t}", s.len()), "source": s, "target": t, "count": c});
            if let Some(r) = real_count.get(&(*s, *t)) {
                e["real"] = json!(r);
            }
            e
        }).collect::<Vec<_>>(),
        "detail": {"tier": "overlay", "nodesDrawn": wanted.len(), "total": tree.nodes.len(),
            "membersHidden": tree.nodes.len() - wanted.len(), "groupsClosed": closed},
    });
    if !ignored.is_empty() {
        answer["expandIgnored"] = json!(ignored);
    }
    if let Some(l) = loaded_counts {
        answer["loaded"] = l;
    }
    Ok(answer)
}
