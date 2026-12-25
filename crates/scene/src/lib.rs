//! Geometry constraints independent of layout and rendering.
use arqlet_model::StableSort;
use arqlet_model::*;
use std::collections::{BTreeMap, BTreeSet};
mod box_grid;
pub mod geom;
pub mod hull;
pub mod metrics;
mod nets;
pub mod open_ends;
pub mod quality;
pub mod realize;
mod scene;
pub use nets::{SceneBranch, SceneNet, SceneNetEdge};
pub use scene::{
    build_corner_scene, build_scene, Scene, SceneBusLine, SceneConflict, SceneFields, SceneHubRef,
    SceneHull, SceneMark, SceneMembershipReport, SceneNode, ScenePreview, ScenePreviewNode,
    ScenePreviewRoute, SceneRoute, SceneRow, SceneTap, SceneTapEdge, MARKS_ABOVE_PIECES,
};

#[derive(Clone, Copy)]
pub struct GeometryRules {
    pub gap: f64,
    pub padding: f64,
    pub header: f64,
}
impl Default for GeometryRules {
    fn default() -> Self {
        Self {
            gap: 12.,
            padding: 12.,
            header: 36.,
        }
    }
}
fn issue(kind: &str, ids: Vec<String>, message: &str) -> GeometryIssue {
    GeometryIssue {
        kind: kind.into(),
        node_ids: ids,
        message: message.into(),
    }
}
/// All unrelated nodes are tested, not just siblings. Ancestor containment is intentional.
pub fn validate_geometry(
    graph: &Graph,
    boxes: &BTreeMap<String, Rect>,
    rules: GeometryRules,
) -> Vec<GeometryIssue> {
    let mut issues = Vec::new();
    if [rules.gap, rules.padding, rules.header]
        .iter()
        .any(|v| !v.is_finite() || *v < 0.)
    {
        return vec![issue(
            "invalid_rules",
            vec![],
            "Geometry rules must be finite and nonnegative",
        )];
    }
    if let Err(e) = validate(graph) {
        return vec![issue("invalid_graph", vec![], &e)];
    }
    for n in &graph.nodes {
        match boxes.get(&n.id) {
            None => issues.push(issue(
                "missing_rectangle",
                vec![n.id.clone()],
                "Node has no rectangle",
            )),
            Some(r)
                if ![r.x, r.y, r.width, r.height].iter().all(|v| v.is_finite())
                    || r.width <= 0.
                    || r.height <= 0. =>
            {
                issues.push(issue(
                    "invalid_rectangle",
                    vec![n.id.clone()],
                    "Rectangle must be finite and have positive size",
                ))
            }
            _ => {}
        }
    }
    let known: BTreeSet<&str> = graph.nodes.iter().map(|n| n.id.as_str()).collect();
    for id in boxes.keys() {
        if !known.contains(id.as_str()) {
            issues.push(issue(
                "unknown_rectangle",
                vec![id.clone()],
                "Rectangle has no graph node",
            ));
        }
    }
    if issues
        .iter()
        .any(|i| i.kind == "missing_rectangle" || i.kind == "invalid_rectangle")
    {
        return issues;
    }
    // The graph is valid here (ids are unique, every parent is a node, no parent cycle), so a node's index stands for its id.
    // The walks up the parents run over indices, with no string comparison and no set of ancestor ids per node: a chain of
    // nested containers costs the sum of the depths in additions, not in comparisons and memory (#806).
    let index: BTreeMap<&str, usize> = graph
        .nodes
        .iter()
        .enumerate()
        .map(|(i, n)| (n.id.as_str(), i))
        .collect();
    let up: Vec<Option<usize>> = graph
        .nodes
        .iter()
        .map(|n| n.parent_id.as_deref().and_then(|p| index.get(p).copied()))
        .collect();
    let own: Vec<&Rect> = graph.nodes.iter().map(|n| &boxes[&n.id]).collect();
    let mut absolute: Vec<Rect> = Vec::with_capacity(graph.nodes.len());
    for (i, n) in graph.nodes.iter().enumerate() {
        let r = own[i];
        let mut a = r.clone();
        let mut parent = up[i];
        while let Some(p) = parent {
            a.x += own[p].x;
            a.y += own[p].y;
            parent = up[p];
        }
        if ![a.x, a.y, a.x + a.width, a.y + a.height]
            .iter()
            .all(|v| v.is_finite())
        {
            issues.push(issue(
                "coordinate_overflow",
                vec![n.id.clone()],
                "Absolute coordinates overflow",
            ));
        }
        absolute.push(a);
        if let (Some(parent), Some(p)) = (&n.parent_id, up[i]) {
            let container = own[p];
            // A container that holds a membership group during the layout (ADR 0022 M3b) has no title row, and never
            // leaves the layout.
            let header = if parent.starts_with(arqlet_model::HOLDING_PREFIX) {
                rules.padding
            } else {
                rules.header
            };
            // A circle container holds its children inside its disc (less the padding), below the header.
            let outside = if graph.nodes[p].shape == arqlet_model::NodeShape::Circle {
                r.y < header - 1e-6
                    || arqlet_model::outline::Outline::of(n.shape, r).overshoot_beyond_disc(
                        container.width / 2.,
                        container.height / 2.,
                        container.width.min(container.height) / 2. - rules.padding,
                    ) > 1e-6
            } else {
                r.x < rules.padding - 1e-6
                    || r.y < header - 1e-6
                    || r.x + r.width > container.width - rules.padding + 1e-6
                    || r.y + r.height > container.height - rules.padding + 1e-6
            };
            if outside {
                issues.push(issue(
                    "container_bounds",
                    vec![n.id.clone(), parent.clone()],
                    "Child intrudes into header/padding or extends beyond its container",
                ));
            }
        }
    }
    if issues.iter().any(|i| i.kind == "coordinate_overflow") {
        return issues;
    }
    // The outline of each node: a rectangle, or the disc of a circle, which can come closer to a neighbour in its box corners.
    // By node index; the ancestry is looked up only for the pairs that come too close.
    let outlines: Vec<arqlet_model::outline::Outline> = graph
        .nodes
        .iter()
        .enumerate()
        .map(|(i, n)| arqlet_model::outline::Outline::of(n.shape, &absolute[i]))
        .collect();
    let mut work = 0usize;
    for (i, j) in unrelated_near_pairs(&up, &outlines, rules.gap, &mut work) {
        let (a, b) = (&graph.nodes[i], &graph.nodes[j]);
        let (x, y) = (&outlines[i], &outlines[j]);
        if arqlet_model::outline::collides(x, y) {
            issues.push(issue(
                "node_overlap",
                vec![a.id.clone(), b.id.clone()],
                "Unrelated node rectangles overlap",
            ));
        } else if arqlet_model::outline::within(x, y, rules.gap - 1e-6) {
            issues.push(issue(
                "minimum_gap",
                vec![a.id.clone(), b.id.clone()],
                "Node separation is smaller than the required clearance",
            ));
        }
    }
    issues
}
/// The pairs `(i, j)`, `i < j`, in order, of nodes that lie in no ancestor relation and whose outlines collide or come closer
/// than `gap` (the pairs that `collides` or `within` accept; the rest are not returned). `up` is the parent index of each
/// node. A dual walk down the containment: two subtrees whose boxes are apart (by more than the clearance) are not entered, so
/// a valid layout costs a number of steps linear in the nodes, however deep they nest (#806; the old loop tested all pairs).
/// `work` counts the steps. Iterative: no recursion along the depth.
fn unrelated_near_pairs(
    up: &[Option<usize>],
    outlines: &[arqlet_model::outline::Outline],
    gap: f64,
    work: &mut usize,
) -> Vec<(usize, usize)> {
    use arqlet_model::outline::{collides, within};
    let n = up.len();
    let mut children: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut roots: Vec<usize> = Vec::new();
    for (i, parent) in up.iter().enumerate() {
        match *parent {
            Some(p) => children[p].push(i),
            None => roots.push(i),
        }
    }
    // The box of each node, and of its whole subtree, as (x0, y0, x1, y1).
    let own: Vec<[f64; 4]> = outlines
        .iter()
        .map(|o| {
            let b = o.bounds();
            [b.x, b.y, b.x + b.width, b.y + b.height]
        })
        .collect();
    let mut subtree = own.clone();
    let mut order: Vec<usize> = Vec::with_capacity(n);
    let mut walk = roots.clone();
    while let Some(at) = walk.pop() {
        order.push(at);
        walk.extend(children[at].iter().copied());
    }
    for &at in order.iter().rev() {
        if let Some(p) = up[at] {
            let c = subtree[at];
            let t = &mut subtree[p];
            t[0] = t[0].min(c[0]);
            t[1] = t[1].min(c[1]);
            t[2] = t[2].max(c[2]);
            t[3] = t[3].max(c[3]);
        }
    }
    // Boxes farther apart than the clearance on one axis hold no pair that collides or comes within it (the margin covers the
    // rounding of the distances of discs).
    let reach = gap.max(0.) + 1e-3;
    let apart = |a: &[f64; 4], b: &[f64; 4]| {
        a[0] - b[2] > reach || b[0] - a[2] > reach || a[1] - b[3] > reach || b[1] - a[3] > reach
    };
    let mut found: Vec<(usize, usize)> = Vec::new();
    // Entries: the node `a` (alone, or with its subtree) against the subtree of `b`; a and b are in no ancestor relation.
    let mut stack: Vec<(usize, bool, usize)> = Vec::new();
    // Siblings, by a sweep over the x ranges of their subtrees, give the first pairs.
    let mut lists: Vec<&[usize]> = vec![&roots];
    lists.extend(children.iter().map(|c| c.as_slice()));
    for list in lists {
        let mut sorted: Vec<usize> = list.to_vec();
        sorted.stable_sort_by(|&p, &q| subtree[p][0].total_cmp(&subtree[q][0]));
        for (k, &p) in sorted.iter().enumerate() {
            for &q in &sorted[k + 1..] {
                *work += 1;
                if subtree[q][0] - subtree[p][2] > reach {
                    break;
                }
                stack.push((p, true, q));
            }
        }
    }
    while let Some((a, whole, b)) = stack.pop() {
        *work += 1;
        let abox = if whole { &subtree[a] } else { &own[a] };
        if apart(abox, &subtree[b]) {
            continue;
        }
        let (x, y) = (&outlines[a], &outlines[b]);
        if collides(x, y) || within(x, y, gap - 1e-6) {
            found.push((a.min(b), a.max(b)));
        }
        if whole {
            for &ca in &children[a] {
                stack.push((ca, true, b));
            }
        }
        for &cb in &children[b] {
            stack.push((a, false, cb));
        }
    }
    found.sort_unstable();
    found
}
#[cfg(test)]
mod tests {
    use super::*;
    fn node(id: &str, parent: Option<&str>) -> Node {
        Node {
            apex: Default::default(),
            points: None,
            id: id.into(),
            label: id.into(),
            kind: "node".into(),
            parent_id: parent.map(str::to_string),
            shape: Default::default(),
        }
    }
    fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
        Rect {
            x,
            y,
            width: w,
            height: h,
        }
    }
    #[test]
    fn valid_nesting_is_not_collision() {
        let g = Graph {
            default_direction: DirectionConstraint::Fixed(Orientation::Lr),
            container_directions: BTreeMap::new(),
            default_strategy: Default::default(),
            container_strategies: Default::default(),
            default_routing: Default::default(),
            container_routing: Default::default(),
            ports: vec![],
            edge_ports: vec![],
            nodes: vec![node("root", None), node("child", Some("root"))].into(),
            edges: vec![].into(),
            buses: Vec::new(),
            memberships: Default::default(),
        };
        let b = BTreeMap::from([
            ("root".into(), rect(0., 0., 200., 150.)),
            ("child".into(), rect(20., 40., 50., 50.)),
        ]);
        assert!(validate_geometry(&g, &b, GeometryRules::default()).is_empty());
    }
    #[test]
    fn catches_cross_branch_overlap() {
        let g = Graph {
            default_direction: DirectionConstraint::Fixed(Orientation::Lr),
            container_directions: BTreeMap::new(),
            default_strategy: Default::default(),
            container_strategies: Default::default(),
            default_routing: Default::default(),
            container_routing: Default::default(),
            ports: vec![],
            edge_ports: vec![],
            nodes: vec![
                node("a", None),
                node("b", None),
                node("x", Some("a")),
                node("y", Some("b")),
            ]
            .into(),
            edges: vec![].into(),
            buses: Vec::new(),
            memberships: Default::default(),
        };
        let b = BTreeMap::from([
            ("a".into(), rect(0., 0., 200., 200.)),
            ("b".into(), rect(10., 0., 200., 200.)),
            ("x".into(), rect(20., 40., 50., 50.)),
            ("y".into(), rect(20., 40., 50., 50.)),
        ]);
        assert!(validate_geometry(&g, &b, GeometryRules::default())
            .iter()
            .any(|i| i.kind == "node_overlap" && i.node_ids == vec!["x", "y"]));
    }
    #[test]
    fn reports_header_and_clearance() {
        let g = Graph {
            default_direction: DirectionConstraint::Fixed(Orientation::Lr),
            container_directions: BTreeMap::new(),
            default_strategy: Default::default(),
            container_strategies: Default::default(),
            default_routing: Default::default(),
            container_routing: Default::default(),
            ports: vec![],
            edge_ports: vec![],
            nodes: vec![
                node("root", None),
                node("a", Some("root")),
                node("b", Some("root")),
            ]
            .into(),
            edges: vec![].into(),
            buses: Vec::new(),
            memberships: Default::default(),
        };
        let b = BTreeMap::from([
            ("root".into(), rect(0., 0., 300., 200.)),
            ("a".into(), rect(20., 20., 50., 50.)),
            ("b".into(), rect(75., 40., 50., 50.)),
        ]);
        let issues = validate_geometry(&g, &b, GeometryRules::default());
        assert!(issues.iter().any(|i| i.kind == "container_bounds"));
        assert!(issues.iter().any(|i| i.kind == "minimum_gap"));
    }
    #[test]
    fn exact_clearance_is_valid() {
        let g = Graph {
            default_direction: DirectionConstraint::Fixed(Orientation::Lr),
            container_directions: BTreeMap::new(),
            default_strategy: Default::default(),
            container_strategies: Default::default(),
            default_routing: Default::default(),
            container_routing: Default::default(),
            ports: vec![],
            edge_ports: vec![],
            nodes: vec![node("a", None), node("b", None)].into(),
            edges: vec![].into(),
            buses: Vec::new(),
            memberships: Default::default(),
        };
        let b = BTreeMap::from([
            ("a".into(), rect(0., 0., 50., 50.)),
            ("b".into(), rect(62., 0., 50., 50.)),
        ]);
        assert!(validate_geometry(&g, &b, GeometryRules::default()).is_empty());
    }
    #[test]
    fn missing_and_nonfinite_are_diagnostic() {
        let g = Graph {
            default_direction: DirectionConstraint::Fixed(Orientation::Lr),
            container_directions: BTreeMap::new(),
            default_strategy: Default::default(),
            container_strategies: Default::default(),
            default_routing: Default::default(),
            container_routing: Default::default(),
            ports: vec![],
            edge_ports: vec![],
            nodes: vec![node("a", None), node("b", None)].into(),
            edges: vec![].into(),
            buses: Vec::new(),
            memberships: Default::default(),
        };
        let b = BTreeMap::from([("a".into(), rect(f64::NAN, 0., 50., 50.))]);
        assert_eq!(validate_geometry(&g, &b, GeometryRules::default()).len(), 2);
    }
    /// The pairs the old all-pairs loop reported: unrelated nodes whose outlines collide or come within the gap.
    fn all_pairs(
        up: &[Option<usize>],
        outlines: &[arqlet_model::outline::Outline],
        gap: f64,
    ) -> Vec<(usize, usize)> {
        let related = |mut a: usize, b: usize| loop {
            match up[a] {
                Some(p) if p == b => return true,
                Some(p) => a = p,
                None => return false,
            }
        };
        let mut out = Vec::new();
        for i in 0..up.len() {
            for j in i + 1..up.len() {
                let (x, y) = (&outlines[i], &outlines[j]);
                if (arqlet_model::outline::collides(x, y)
                    || arqlet_model::outline::within(x, y, gap - 1e-6))
                    && !related(i, j)
                    && !related(j, i)
                {
                    out.push((i, j));
                }
            }
        }
        out
    }
    #[test]
    fn near_pairs_equal_all_pairs_on_random_layouts() {
        use arqlet_model::outline::Outline;
        let mut seed = 12345u64;
        let mut next = move |m: u64| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 33) % m
        };
        for round in 0..200 {
            let n = 2 + next(40) as usize;
            let up: Vec<Option<usize>> = (0..n)
                .map(|i| {
                    if i == 0 || next(4) == 0 {
                        None
                    } else {
                        Some(next(i as u64) as usize)
                    }
                })
                .collect();
            let outlines: Vec<Outline> = (0..n)
                .map(|_| {
                    let (x, y) = (next(120) as f64, next(120) as f64);
                    if next(3) == 0 {
                        Outline::Disc {
                            x,
                            y,
                            radius: 3. + next(20) as f64,
                        }
                    } else {
                        Outline::Rect(rect(x, y, 5. + next(40) as f64, 5. + next(40) as f64))
                    }
                })
                .collect();
            for gap in [0., 12.] {
                let mut work = 0;
                assert_eq!(
                    unrelated_near_pairs(&up, &outlines, gap, &mut work),
                    all_pairs(&up, &outlines, gap),
                    "round {round}, gap {gap}"
                );
            }
        }
    }
    /// A chain of nested containers each holding one leaf, laid out with no overlap: the pair search takes a number of steps
    /// linear in the nodes, not their square (#806).
    #[test]
    fn near_pairs_on_a_deep_chain_cost_linear_work() {
        use arqlet_model::outline::Outline;
        let depth = 2_000usize;
        let mut up = Vec::new();
        let mut outlines = Vec::new();
        for i in 0..depth {
            // Container i: parent of the previous container's chain; boxes absolute, shrinking by 1 per level on the right.
            up.push(if i == 0 { None } else { Some(2 * (i - 1)) });
            outlines.push(Outline::Rect(rect(
                i as f64,
                i as f64,
                10_000.,
                10_000. - 2. * i as f64,
            )));
            // The leaf sits at the far left below the header, the next container starts to its right.
            up.push(Some(2 * i));
            outlines.push(Outline::Rect(rect(i as f64 + 1., i as f64 + 1., 0.5, 0.5)));
        }
        // The leaves are inside their containers; make the next container start right of the leaf.
        for i in 1..depth {
            outlines[2 * i] = Outline::Rect(rect(
                i as f64 + 100.,
                i as f64 + 100.,
                9_000.,
                9_000. - 2. * i as f64,
            ));
        }
        let mut work = 0;
        let pairs = unrelated_near_pairs(&up, &outlines, 12., &mut work);
        assert_eq!(pairs, all_pairs(&up, &outlines, 12.));
        assert!(work < 40 * up.len(), "work {work} for {} nodes", up.len());
    }
}
