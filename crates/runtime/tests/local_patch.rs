//! `localPatch` (provisional, ADR 0040, #431): a `patch` in a view that lifts its edges continues the earlier drawing. Off by
//! default (then nothing changes). Step 1: a patch that changes no geometry keeps the drawing.
use arqlet_model::{Graph, GraphPatch, LayoutOptions, LevelOfDetail, Snapshot};
use arqlet_runtime::patch::{patch_snapshot, LOCAL_PATCH_PROPERTY_ONLY};
use serde_json::{json, Value};

/// Six packages of three files of four functions: calls in a file, between files, a cycle over the packages, a self-loop and
/// parallel edges (the graph of `local_toggle.rs`).
pub(crate) fn graph() -> Graph {
    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    for p in 0..6 {
        nodes.push(json!({"id": format!("p{p}"), "kind": "package", "label": format!("p{p}")}));
        for f in 0..3 {
            let file = format!("p{p}f{f}");
            nodes.push(
                json!({"id": file, "kind": "file", "label": file, "parentId": format!("p{p}")}),
            );
            for s in 0..4 {
                nodes.push(json!({"id": format!("{file}s{s}"), "kind": "fn", "label": format!("s{s}"), "parentId": file}));
                if s > 0 {
                    edges.push(json!({"id": format!("{file}e{s}"), "kind": "calls",
                        "source": format!("{file}s{}", s - 1), "target": format!("{file}s{s}")}));
                }
            }
            if f > 0 {
                edges.push(json!({"id": format!("p{p}g{f}"), "kind": "calls",
                    "source": format!("p{p}f{}s3", f - 1), "target": format!("{file}s0")}));
            }
        }
        let next = (p + 1) % 6;
        edges.push(json!({"id": format!("x{p}"), "kind": "calls",
            "source": format!("p{p}f0s1"), "target": format!("p{next}f2s2")}));
        edges.push(json!({"id": format!("y{p}"), "kind": "calls",
            "source": format!("p{p}f0s1"), "target": format!("p{next}f2s2")}));
        edges.push(json!({"id": format!("z{p}"), "kind": "calls",
            "source": format!("p{p}f1s0"), "target": format!("p{}f1s1", (p + 2) % 6)}));
    }
    edges.push(json!({"id": "loop", "kind": "calls", "source": "p0f0s0", "target": "p0f0s0"}));
    serde_json::from_value(json!({"nodes": nodes, "edges": edges})).unwrap()
}

/// A level-of-detail view (depth 1: the packages open, the files closed; `liftEdgesFrom: 0` so that these small graphs take the
/// local paths).
pub(crate) fn options(local_patch: bool) -> LayoutOptions {
    LayoutOptions {
        level_of_detail: Some(LevelOfDetail {
            depth: Some(1),
            ..LevelOfDetail::default()
        }),
        lift_edges_from: Some(0),
        local_patch,
        ..LayoutOptions::default()
    }
}

pub(crate) fn import(local_patch: bool) -> Snapshot {
    arqlet_runtime::import_graph_with(graph(), 1000, &options(local_patch)).expect("import")
}

pub(crate) fn patch_of(v: Value) -> GraphPatch {
    serde_json::from_value(v).expect("patch")
}

pub(crate) fn apply(s: &Snapshot, p: &GraphPatch) -> Result<Snapshot, String> {
    patch_snapshot(s, s.revision, s.layout_version, p)
}

pub(crate) fn note(s: &Snapshot, start: &str) -> Option<String> {
    s.layout_diagnostics
        .iter()
        .find(|d| d.starts_with(start))
        .cloned()
}

#[test]
fn off_by_default_and_omitted() {
    let s = import(false);
    let json = serde_json::to_value(&s.options).unwrap();
    assert!(json.get("localPatch").is_none());
    let on = serde_json::to_value(&import(true).options).unwrap();
    assert_eq!(on["localPatch"], true);
    // Off, a property patch lays the view out as before.
    let r = apply(
        &s,
        &patch_of(json!({"changeNodes": [{"id": "p0f0s0", "label": "renamed"}]})),
    )
    .unwrap();
    assert!(note(&r, "Local patch").is_none());
}

#[test]
fn property_only_keeps_the_drawing() {
    let s = import(true);
    // A label of a function in a closed file (not in the view), the label and kind of a visible package.
    let p = patch_of(json!({"changeNodes": [
        {"id": "p0f0s0", "label": "renamed"}, {"id": "p1", "label": "package one", "kind": "pkg"}]}));
    let r = apply(&s, &p).unwrap();
    assert_eq!(
        note(&r, "Local patch").as_deref(),
        Some(LOCAL_PATCH_PROPERTY_ONLY)
    );
    // The geometry is the earlier one, byte for byte.
    assert_eq!(r.boxes, s.boxes);
    assert_eq!(
        serde_json::to_string(&r.routes).unwrap(),
        serde_json::to_string(&s.routes).unwrap()
    );
    assert_eq!(r.collapsed_ids, s.collapsed_ids);
    // The properties are new, in the view and in the source graph.
    let view = |s: &Snapshot, id: &str| s.graph.nodes.iter().find(|n| n.id == id).cloned();
    assert_eq!(view(&r, "p1").unwrap().label, "package one");
    assert_eq!(view(&r, "p1").unwrap().kind, "pkg");
    assert!(view(&r, "p0f0s0").is_none());
    let source = r.source_graph.as_deref().unwrap();
    let n = source.nodes.iter().find(|n| n.id == "p0f0s0").unwrap();
    assert_eq!(n.label, "renamed");
    // Both counters advance (every accepted patch), and the earlier revision is the base.
    assert_eq!(r.revision, s.revision + 1);
    assert_eq!(r.base_revision, Some(s.revision));
    assert_eq!(r.layout_version, s.layout_version + 1);
    // The next patch builds on it, and a stale request is still refused.
    assert!(patch_snapshot(&r, s.revision, s.layout_version, &p).is_err());
    let again = apply(
        &r,
        &patch_of(json!({"changeNodes": [{"id": "p1", "label": "again"}]})),
    )
    .unwrap();
    assert_eq!(again.revision, s.revision + 2);
    assert_eq!(
        again
            .layout_diagnostics
            .iter()
            .filter(|d| d.starts_with("Local patch"))
            .count(),
        1
    );
    // What the default path draws for the same change has the same view graph (the labels do not move anything here).
    let whole = apply(&import(false), &p).unwrap();
    assert_eq!(whole.graph.nodes, r.graph.nodes);
}

#[test]
fn what_changes_geometry_takes_the_layout() {
    let s = import(true);
    for p in [
        // A shape, a move, an edge kind: not properties only.
        json!({"changeNodes": [{"id": "p0f0s0", "shape": "circle"}]}),
        json!({"changeNodes": [{"id": "p0f0s0", "parentId": "p1f0"}]}),
        json!({"changeEdges": [{"id": "p0f0e1", "kind": "other"}]}),
        // A kind a view derives its containers from.
        json!({"changeNodes": [{"id": "p0f0s0", "kind": "community"}]}),
        // An id the graph does not have is refused as ever.
        json!({"changeNodes": [{"id": "nope", "label": "x"}]}),
    ] {
        let p = patch_of(p);
        if let Ok(r) = apply(&s, &p) {
            assert_ne!(
                note(&r, "Local patch").as_deref(),
                Some(LOCAL_PATCH_PROPERTY_ONLY)
            );
        }
    }
    // A circle's diameter follows its label: a visible circle is laid out again.
    let circles = arqlet_runtime::import_graph_with(
        serde_json::from_value(json!({"nodes": [{"id": "a", "kind": "k", "label": "a", "shape": "circle"},
            {"id": "b", "kind": "k", "label": "b"}], "edges": [{"id": "e", "kind": "k", "source": "a", "target": "b"}]}))
        .unwrap(),
        100,
        &LayoutOptions {
            local_patch: true,
            ..LayoutOptions::default()
        },
    )
    .unwrap();
    let r = apply(
        &circles,
        &patch_of(
            json!({"changeNodes": [{"id": "a", "label": "a much longer label than before"}]}),
        ),
    )
    .unwrap();
    assert_ne!(
        note(&r, "Local patch").as_deref(),
        Some(LOCAL_PATCH_PROPERTY_ONLY)
    );
}

pub(crate) fn local_note(s: &Snapshot) -> Option<String> {
    note(s, "Local patch")
}

pub(crate) fn is_local(s: &Snapshot) -> bool {
    local_note(s).is_some_and(|n| !n.starts_with("Local patch declined"))
}

pub(crate) fn declined(s: &Snapshot) -> Option<String> {
    note(s, "Local patch declined")
}

/// The patch without the option, on the same drawing: what the default path draws.
pub(crate) fn default_of(s: &Snapshot, p: &GraphPatch) -> Snapshot {
    patch_off(s, p).expect("default patch")
}

pub(crate) fn patch_off(s: &Snapshot, p: &GraphPatch) -> Result<Snapshot, String> {
    let mut off = s.clone();
    off.options.local_patch = false;
    apply(&off, p)
}

/// A local drawing is a valid one: one route per resolved edge, orthogonal, between the ports of its edge.
pub(crate) fn assert_valid(s: &Snapshot, what: &str) {
    let routed = s.graph.edges.iter().filter(|e| e.target.is_some()).count();
    assert_eq!(s.routes.len(), routed, "{what}: a route for each edge");
    for r in &s.routes {
        for w in r.points.windows(2) {
            let d = |a: f64, b: f64| (a - b).abs();
            assert!(
                d(w[0].x, w[1].x) < 1e-6 || d(w[0].y, w[1].y) < 1e-6,
                "{what}: slanted route {}",
                r.id
            );
        }
        for (end, at) in [("source", r.points.first()), ("target", r.points.last())] {
            let port = s
                .resolved_ports
                .iter()
                .find(|p| p.edge_id == r.id && p.endpoint == end)
                .unwrap_or_else(|| panic!("{what}: no port for {}", r.id));
            let at = at.unwrap();
            assert!(
                (at.x - port.position.x).abs() < 1e-6 && (at.y - port.position.y).abs() < 1e-6,
                "{what}: route {} not at its {end} port",
                r.id
            );
        }
    }
}

pub(crate) fn hard(s: &Snapshot) -> usize {
    let m = arqlet_layout::published_metrics(s).expect("metrics");
    arqlet_layout::hard_violations(&m, s.options.required_clearance.is_some())
}

pub(crate) fn hits(s: &Snapshot) -> usize {
    arqlet_layout::published_metrics(s)
        .expect("metrics")
        .line_node_hits
}

pub(crate) fn json_of<T: serde::Serialize>(v: &T) -> String {
    serde_json::to_string(v).unwrap()
}

pub(crate) fn routes_json(s: &Snapshot) -> String {
    serde_json::to_string(&s.routes).unwrap()
}

#[test]
fn a_local_patch_builds_on_the_touched_area() {
    let s = import(true);
    // A node and an edge in an open package, an edge between two packages that exist already, a removed edge, a removed
    // container, a node at the top: all continue the drawing.
    for (p, what) in [
        (
            json!({"nodes": [{"id": "n1", "kind": "fn", "label": "n1", "parentId": "p0"}],
                   "edges": [{"id": "ne", "kind": "calls", "source": "n1", "target": "p0f1s0"}]}),
            "node and edge in a package",
        ),
        (
            json!({"edges": [{"id": "ne", "kind": "calls", "source": "p0f0s0", "target": "p3f1s0"}]}),
            "edge across packages",
        ),
        (json!({"removeEdges": ["x0"]}), "removed edge"),
        (json!({"removeNodes": ["p2f1"]}), "removed file"),
        (
            json!({"nodes": [{"id": "top", "kind": "fn", "label": "top"}]}),
            "node at the top",
        ),
    ] {
        let p = patch_of(p);
        let r = apply(&s, &p).unwrap();
        assert!(is_local(&r), "{what}: {:?}", r.layout_diagnostics);
        assert_valid(&r, what);
        assert_eq!(r.revision, s.revision + 1);
        assert_eq!(r.layout_version, s.layout_version + 1);
        // The next patch continues from it.
        let again = apply(&r, &patch_of(json!({"removeEdges": ["y1"]}))).unwrap();
        assert!(
            is_local(&again),
            "{what}: next {:?}",
            again.layout_diagnostics
        );
        assert_valid(&again, what);
    }
}

#[test]
fn a_write_the_view_does_not_show_keeps_the_drawing() {
    let s = import(true);
    // A node in a closed file with an edge to a function of another package: the packages are joined already.
    let p = patch_of(
        json!({"nodes": [{"id": "n1", "kind": "fn", "label": "n1", "parentId": "p0f0"}],
        "edges": [{"id": "ne", "kind": "calls", "source": "n1", "target": "p1f1s0"}]}),
    );
    let r = apply(&s, &p).unwrap();
    assert_eq!(
        local_note(&r).as_deref(),
        Some("Local patch: the view did not change, the drawing is kept")
    );
    assert_eq!(r.boxes, s.boxes);
    // The routes are the earlier ones; the lifted route of the new edge weighs one more.
    let points = |s: &Snapshot| json_of(&s.routes.iter().map(|x| &x.points).collect::<Vec<_>>());
    assert_eq!(points(&r), points(&s));
    let weight = |s: &Snapshot, id: &str| s.routes.iter().find(|x| x.id == id).unwrap().weight;
    let changed: Vec<(&str, usize, usize)> = r
        .routes
        .iter()
        .map(|x| (x.id.as_str(), weight(&s, &x.id), x.weight))
        .filter(|(_, a, b)| a != b)
        .collect();
    assert_eq!(changed.len(), 1, "{changed:?}");
    assert_eq!(changed[0].2, changed[0].1 + 1);
    let source = r.source_graph.as_deref().unwrap();
    assert!(source.nodes.iter().any(|n| n.id == "n1"));
    assert!(source.edges.iter().any(|e| e.id == "ne"));
}

#[test]
fn what_it_cannot_continue_is_declined_with_the_default_result() {
    let s = import(true);
    // A view that does not lift its edges continues in place only (step 4): a node that is new is declined, with the reason.
    let plain = arqlet_runtime::import_graph_with(
        graph(),
        1000,
        &LayoutOptions {
            local_patch: true,
            ..LayoutOptions::default()
        },
    )
    .unwrap();
    let p =
        patch_of(json!({"nodes": [{"id": "n1", "kind": "fn", "label": "n1", "parentId": "p0f0"}]}));
    let r = apply(&plain, &p).unwrap();
    assert!(
        declined(&r).unwrap().contains("a node was added"),
        "{:?}",
        r.layout_diagnostics
    );
    let off = default_of(&plain, &p);
    assert_eq!(r.boxes, off.boxes);
    assert_eq!(routes_json(&r), routes_json(&off));
    assert_eq!(json_of(&r.graph), json_of(&off.graph));
    let _ = &s;
}

#[test]
fn a_stale_request_is_refused() {
    let s = import(true);
    let p = patch_of(json!({"removeEdges": ["x0"]}));
    let r = apply(&s, &p).unwrap();
    assert!(patch_snapshot(&r, s.revision, s.layout_version, &p).is_err());
    assert!(patch_snapshot(&r, r.revision, s.layout_version, &p).is_err());
}

#[test]
fn the_answer_does_not_depend_on_threads() {
    let s = serde_json::to_value(import(true)).unwrap();
    let call = |threads: u64| -> Value {
        let r = json!({"op": "patch", "snapshot": s, "threads": threads,
            "patch": {"nodes": [{"id": "n1", "kind": "fn", "label": "n1", "parentId": "p0"}],
                      "edges": [{"id": "ne", "kind": "calls", "source": "n1", "target": "p0f1s0"}]},
            "expectedRevision": s["revision"], "expectedLayoutVersion": s["layoutVersion"]});
        serde_json::from_str(&arqlet_runtime::dispatch(&r.to_string())).unwrap()
    };
    let (one, four) = (call(1), call(4));
    assert_eq!(one["ok"], true, "{one}");
    assert!(one["snapshot"]["layoutDiagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .any(|d| d.as_str().unwrap().starts_with("Local patch:")));
    assert_eq!(one, four);
}

pub(crate) struct Rng(pub u64);
impl Rng {
    pub(crate) fn next(&mut self, bound: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.0 >> 33) as usize) % bound.max(1)
    }
}

/// The source of a random stream: what the next write may name.
struct Model {
    parent: std::collections::BTreeMap<String, Option<String>>,
    edges: std::collections::BTreeMap<String, (String, String)>,
    next: usize,
}

impl Model {
    fn of(g: &Graph) -> Model {
        Model {
            parent: g
                .nodes
                .iter()
                .map(|n| (n.id.clone(), n.parent_id.clone()))
                .collect(),
            edges: g
                .edges
                .iter()
                .filter_map(|e| Some((e.id.clone(), (e.source.clone(), e.target.clone()?))))
                .collect(),
            next: 0,
        }
    }
    fn leaves(&self) -> Vec<String> {
        let parents: std::collections::BTreeSet<&str> =
            self.parent.values().flatten().map(String::as_str).collect();
        self.parent
            .keys()
            .filter(|k| !parents.contains(k.as_str()))
            .cloned()
            .collect()
    }
    /// One random write (and the model after it).
    fn write(&mut self, rng: &mut Rng) -> Option<Value> {
        self.next += 1;
        let t = self.next;
        let leaves = self.leaves();
        let containers: Vec<String> = self
            .parent
            .keys()
            .filter(|k| !leaves.contains(k))
            .cloned()
            .collect();
        let pick = |v: &[String], rng: &mut Rng| v[rng.next(v.len())].clone();
        match rng.next(10) {
            0 | 1 => {
                // A node with an edge to a leaf (the container is any, closed or open in the view).
                let at = pick(&containers, rng);
                let to = pick(&leaves, rng);
                let id = format!("w{t}");
                self.parent.insert(id.clone(), Some(at.clone()));
                self.edges
                    .insert(format!("{id}e"), (id.clone(), to.clone()));
                Some(
                    json!({"nodes": [{"id": id, "kind": "fn", "label": id, "parentId": at}],
                    "edges": [{"id": format!("{id}e"), "kind": "calls", "source": id, "target": to}]}),
                )
            }
            2 | 3 => {
                let (a, b) = (pick(&leaves, rng), pick(&leaves, rng));
                let id = format!("we{t}");
                self.edges.insert(id.clone(), (a.clone(), b.clone()));
                Some(json!({"edges": [{"id": id, "kind": "calls", "source": a, "target": b}]}))
            }
            4 => {
                let ids: Vec<String> = self.edges.keys().cloned().collect();
                if ids.is_empty() {
                    return None;
                }
                let id = pick(&ids, rng);
                self.edges.remove(&id);
                Some(json!({"removeEdges": [id]}))
            }
            5 => {
                // A leaf and what hangs on it.
                let id = pick(&leaves, rng);
                self.parent.remove(&id);
                self.edges.retain(|_, (a, b)| *a != id && *b != id);
                Some(json!({"removeNodes": [id]}))
            }
            6 => {
                let id = pick(&leaves, rng);
                Some(json!({"changeNodes": [{"id": id, "label": format!("l{t}")}]}))
            }
            7 => {
                let id = format!("top{t}");
                self.parent.insert(id.clone(), None);
                Some(json!({"nodes": [{"id": id, "kind": "fn", "label": id}]}))
            }
            _ => {
                // A leaf moves to another container (a reparent; a leaf is no ancestor of the container).
                let id = pick(&leaves, rng);
                let to = pick(&containers, rng);
                if self.parent[&id].as_deref() == Some(to.as_str()) {
                    return None;
                }
                self.parent.insert(id.clone(), Some(to.clone()));
                Some(json!({"changeNodes": [{"id": id, "parentId": to}]}))
            }
        }
    }
}

/// A reparent (a node that moves to another open container) is a local patch: the area it left and the one it joined are laid
/// out again, the areas above push.
#[test]
fn a_reparent_between_open_containers_is_local() {
    let s = import(true);
    let mut local = 0;
    for f in 0..3 {
        for p in 0..6 {
            for q in 0..6 {
                if p == q {
                    continue;
                }
                let (file, package) = (format!("p{p}f{f}s0"), format!("p{q}"));
                let p = patch_of(json!({"changeNodes": [{"id": file, "parentId": package}]}));
                let r = assert_local_or_default(&s, &p, &file);
                if is_local(&r) {
                    local += 1;
                    assert_ne!(r.boxes, s.boxes);
                }
            }
        }
    }
    assert!(local > 0, "no reparent was local");
}

/// What a family of random write streams did.
#[derive(Default, Debug)]
struct Stream {
    local: usize,
    kept: usize,
    declined: usize,
    reparent_local: usize,
    reasons: std::collections::BTreeMap<String, usize>,
}

/// The views the streams run in: levels of detail (packages open; files open), communities of the top level with the packages
/// beside them, and the detail tier `auto` (a target that divides nothing, and one that sets `hubRefs`, which declines).
fn stream_cases() -> Vec<(String, Graph, LayoutOptions)> {
    let mut cases = Vec::new();
    for depth in [1usize, 2] {
        let mut o = options(true);
        o.level_of_detail.as_mut().unwrap().depth = Some(depth);
        cases.push((format!("depth {depth}"), graph(), o));
    }
    cases.push((
        "communities".into(),
        community_graph(),
        community_options(false),
    ));
    for target in [3u64, 8] {
        let mut o = community_options(true);
        o.level_of_detail.as_mut().unwrap().detail_target_ms = Some(target);
        cases.push((format!("auto {target}"), community_graph(), o));
    }
    let mut full = community_options(false);
    full.level_of_detail.as_mut().unwrap().detail = Some(arqlet_model::detail::DetailTier::Full);
    cases.push(("full".into(), community_graph(), full));
    cases
}

/// Provisional property test (style of the routing and view property tests, #385, #423): over random write streams (a reparent
/// among them) in the views of `stream_cases` the local result passes the gates against what the default path draws for the
/// same write on the same drawing, and a patch that declines is that default result, byte for byte. The tier's report of the
/// first view stays as the default path leaves it.
#[test]
fn random_streams_pass_the_gates_or_decline_to_the_default() {
    let mut all = Stream::default();
    for (name, g, o) in stream_cases() {
        let mut here = Stream::default();
        for seed in 0..12u64 {
            let mut s = arqlet_runtime::import_graph_with(g.clone(), 1000, &o).unwrap();
            let mut model = Model::of(&g);
            let mut rng = Rng(seed * 7919 + name.len() as u64);
            for step in 0..8 {
                let Some(w) = model.write(&mut rng) else {
                    continue;
                };
                let what = format!("{name} seed {seed} step {step}: {w}");
                let reparent = w
                    .get("changeNodes")
                    .is_some_and(|c| c[0].get("parentId").is_some());
                let p = patch_of(w);
                let r = match apply(&s, &p) {
                    Ok(r) => r,
                    // A write the graph refuses is the default path's refusal too.
                    Err(e) => {
                        assert!(
                            patch_off(&s, &p).is_err(),
                            "{what}: refused only with the option: {e}"
                        );
                        break;
                    }
                };
                let off = default_of(&s, &p);
                assert_valid(&r, &what);
                if let Some(reason) = declined(&r) {
                    here.declined += 1;
                    let key: String = reason.chars().take_while(|c| !c.is_ascii_digit()).collect();
                    *here.reasons.entry(key).or_default() += 1;
                    assert_eq!(r.boxes, off.boxes, "{what}: {reason}");
                    assert_eq!(routes_json(&r), routes_json(&off), "{what}: {reason}");
                    assert_eq!(json_of(&r.graph), json_of(&off.graph), "{what}");
                    assert_eq!(
                        json_of(&r.resolved_ports),
                        json_of(&off.resolved_ports),
                        "{what}"
                    );
                    assert_eq!(json_of(&r.detail), json_of(&off.detail), "{what}");
                } else if local_note(&r).is_some_and(|n| n.contains("did not change")) {
                    here.kept += 1;
                    assert_eq!(r.boxes, s.boxes, "{what}");
                    assert_eq!(json_of(&r.detail), json_of(&s.detail), "{what}");
                } else if is_local(&r) {
                    here.local += 1;
                    here.reparent_local += usize::from(reparent);
                    // The report describes the first view of the import: as the default path leaves it.
                    assert_eq!(json_of(&r.detail), json_of(&off.detail), "{what}");
                    // G1, G2, G4 against the fresh layout of the same view (and the drawing before).
                    assert!(
                        hits(&r) <= hits(&off).max(hits(&s)),
                        "{what}: line-node hits"
                    );
                    assert!(
                        r.geometry_issues.len()
                            <= off.geometry_issues.len().max(s.geometry_issues.len()),
                        "{what}: geometry issues"
                    );
                    assert!(
                        hard(&r) <= hard(&off).max(hard(&s)),
                        "{what}: hard violations {} against {} (fresh) and {} (before): {:?} / {:?}",
                        hard(&r),
                        hard(&off),
                        hard(&s),
                        arqlet_layout::published_metrics(&r).unwrap(),
                        arqlet_layout::published_metrics(&off).unwrap()
                    );
                }
                s = r;
            }
        }
        eprintln!("{name}: {here:?}");
        all.local += here.local;
        all.kept += here.kept;
        all.declined += here.declined;
        all.reparent_local += here.reparent_local;
    }
    // The streams exercise all three outcomes, a reparent among the local ones.
    assert!(all.local > 40, "{all:?}");
    assert!(all.kept > 0, "{all:?}");
    assert!(all.reparent_local > 0, "{all:?}");
}

fn steps_of(note: &str) -> u64 {
    let tail = note.rsplit(", ").next().unwrap();
    tail.split_whitespace().next().unwrap().parse().unwrap()
}

/// The work budget of ADR 0037 holds for a patch too: over it the patch declines (with the reason) and is the default result;
/// the steps are the same in every run.
#[test]
fn a_patch_over_its_work_budget_declines_to_the_default() {
    let mut options = options(true);
    options.level_of_detail.as_mut().unwrap().depth = Some(2);
    let s = arqlet_runtime::import_graph_with(graph(), 1000, &options).unwrap();
    // A patch whose construction searches (a few edges between functions of different files).
    let mut found = None;
    for k in 0..12 {
        let p = patch_of(json!({"edges": [
            {"id": "te", "kind": "calls", "source": format!("p0f0s{}", k % 4), "target": format!("p{}f2s{}", k % 6, (k + 1) % 4)},
            {"id": "te2", "kind": "calls", "source": format!("p1f1s{}", k % 4), "target": format!("p{}f0s{}", (k + 2) % 6, k % 4)}]}));
        let r = apply(&s, &p).unwrap();
        if let Some(note) = local_note(&r).filter(|n| n.starts_with("Local patch: ")) {
            if steps_of(&note) > 1 {
                found = Some((p, note));
                break;
            }
        }
    }
    let (p, note) = found.expect("a patch that takes steps");
    assert_eq!(local_note(&apply(&s, &p).unwrap()), Some(note.clone()));
    let used = steps_of(&note);
    let off = default_of(&s, &p);
    for limit in [0u64, 1, used - 1] {
        arqlet_layout::set_local_toggle_budget_total(Some(limit));
        let r = apply(&s, &p);
        arqlet_layout::set_local_toggle_budget_total(None);
        let r = r.unwrap();
        let reason = declined(&r).expect("declined");
        assert!(reason.contains("work budget"), "{reason}");
        assert_eq!(r.boxes, off.boxes);
        assert_eq!(routes_json(&r), routes_json(&off));
    }
    arqlet_layout::set_local_toggle_budget_total(Some(used));
    let exact = apply(&s, &p).unwrap();
    arqlet_layout::set_local_toggle_budget_total(None);
    assert!(is_local(&exact));
}

/// A local result is a valid drawing that passes the gates; a declined one is the default result byte for byte; one that kept the
/// drawing is the earlier geometry.
fn assert_local_or_default(s: &Snapshot, p: &GraphPatch, what: &str) -> Snapshot {
    let r = apply(s, p).unwrap();
    let off = default_of(s, p);
    assert_valid(&r, what);
    if let Some(reason) = declined(&r) {
        assert_eq!(r.boxes, off.boxes, "{what}: {reason}");
        assert_eq!(routes_json(&r), routes_json(&off), "{what}: {reason}");
    } else if local_note(&r).is_some_and(|n| n.contains("kept")) {
        assert_eq!(r.boxes, s.boxes, "{what}");
    } else {
        assert!(hits(&r) <= hits(&off).max(hits(s)), "{what}: hits");
        assert!(
            r.geometry_issues.len() <= off.geometry_issues.len().max(s.geometry_issues.len()),
            "{what}: geometry issues"
        );
        assert!(hard(&r) <= hard(&off).max(hard(s)), "{what}: hard");
    }
    r
}

fn small_graph() -> Graph {
    serde_json::from_value(json!({"nodes": [
        {"id": "a", "kind": "pkg", "label": "a"},
        {"id": "a1", "kind": "fn", "label": "a1", "parentId": "a"},
        {"id": "b", "kind": "pkg", "label": "b"},
        {"id": "b1", "kind": "fn", "label": "b1", "parentId": "b"},
        {"id": "b2", "kind": "fn", "label": "b2", "parentId": "b"},
        {"id": "c", "kind": "pkg", "label": "c"},
        {"id": "c1", "kind": "fn", "label": "c1", "parentId": "c"}],
        "edges": [{"id": "e1", "kind": "calls", "source": "a", "target": "b"},
                  {"id": "e2", "kind": "calls", "source": "b", "target": "c"},
                  {"id": "e3", "kind": "calls", "source": "b1", "target": "b2"}]}))
    .unwrap()
}

fn small(local_patch: bool) -> Snapshot {
    arqlet_runtime::import_graph_with(
        small_graph(),
        100,
        &LayoutOptions {
            level_of_detail: Some(LevelOfDetail {
                depth: Some(99),
                ..LevelOfDetail::default()
            }),
            lift_edges_from: Some(0),
            local_patch,
            ..LayoutOptions::default()
        },
    )
    .unwrap()
}

#[test]
fn removing_the_last_child_of_a_container() {
    let s = small(true);
    // `a` has one child: its removal leaves a container without content (a leaf of the view).
    let r = assert_local_or_default(&s, &patch_of(json!({"removeNodes": ["a1"]})), "last child");
    assert!(r.graph.nodes.iter().any(|n| n.id == "a"));
    assert!(!r.graph.nodes.iter().any(|n| n.id == "a1"));
    // And the container with two children loses them one after the other.
    let r = assert_local_or_default(&s, &patch_of(json!({"removeNodes": ["b1"]})), "one of two");
    assert_local_or_default(
        &r,
        &patch_of(json!({"removeNodes": ["b2"]})),
        "then the last",
    );
}

#[test]
fn a_weight_or_kind_change_of_an_edge_keeps_the_drawing_and_the_weights_follow() {
    let s = small(true);
    let r = apply(
        &s,
        &patch_of(json!({"changeEdges": [{"id": "e3", "weight": 5, "kind": "uses"}]})),
    )
    .unwrap();
    assert_eq!(
        local_note(&r).as_deref(),
        Some("Local patch: the view did not change, the drawing is kept")
    );
    assert_eq!(r.boxes, s.boxes);
    let e = r.graph.edges.iter().find(|e| e.id == "e3").unwrap();
    assert_eq!((e.weight, e.kind.as_str()), (Some(5), "uses"));
    // The route weighs what the edge weighs now (not the weight it had).
    let route = r.routes.iter().find(|x| x.id == "e3").unwrap();
    let before = s.routes.iter().find(|x| x.id == "e3").unwrap();
    assert_eq!(route.weight, 5);
    assert_ne!(route.weight, before.weight);
    assert_eq!(
        json_of(&r.routes.iter().map(|x| &x.points).collect::<Vec<_>>()),
        json_of(&s.routes.iter().map(|x| &x.points).collect::<Vec<_>>())
    );
    // The default path's route weight is the same.
    let off = default_of(
        &s,
        &patch_of(json!({"changeEdges": [{"id": "e3", "weight": 5, "kind": "uses"}]})),
    );
    assert_eq!(off.routes.iter().find(|x| x.id == "e3").unwrap().weight, 5);
}

#[test]
fn a_kind_the_view_derives_from_is_not_a_property_only_patch() {
    let mut options = LayoutOptions {
        level_of_detail: Some(LevelOfDetail {
            depth: Some(99),
            kinds: vec!["special".into()],
            ..LevelOfDetail::default()
        }),
        lift_edges_from: Some(0),
        local_patch: true,
        ..LayoutOptions::default()
    };
    let s = arqlet_runtime::import_graph_with(small_graph(), 100, &options).unwrap();
    for kind in ["special", "community", "group", "rest"] {
        let p = patch_of(json!({"changeNodes": [{"id": "b1", "kind": kind}]}));
        if let Ok(r) = apply(&s, &p) {
            assert_ne!(
                note(&r, "Local patch").as_deref(),
                Some(LOCAL_PATCH_PROPERTY_ONLY),
                "{kind}"
            );
        }
    }
    // A node that already has such a kind is not property-only either, whatever it changes to.
    // A view that hides by kind keeps no node's kind to itself.
    options.level_of_detail = Some(LevelOfDetail {
        depth: Some(99),
        ..LevelOfDetail::default()
    });
    options.hidden.node_kinds = vec!["secret".into()];
    let h = arqlet_runtime::import_graph_with(small_graph(), 100, &options).unwrap();
    let r = apply(
        &h,
        &patch_of(json!({"changeNodes": [{"id": "b1", "kind": "secret"}]})),
    )
    .unwrap();
    assert_ne!(
        note(&r, "Local patch").as_deref(),
        Some(LOCAL_PATCH_PROPERTY_ONLY)
    );
}

#[test]
fn a_node_the_consumer_sized_from_its_label_is_laid_out_again() {
    let mut options = options(true);
    options.node_sizes.insert(
        "p0f0s0".into(),
        arqlet_model::NodeSize {
            width: 120.,
            height: 40.,
        },
    );
    let s = arqlet_runtime::import_graph_with(graph(), 1000, &options).unwrap();
    let p = patch_of(json!({"changeNodes": [{"id": "p0f0s0", "label": "a much longer label"}]}));
    let r = apply(&s, &p).unwrap();
    assert_ne!(
        note(&r, "Local patch").as_deref(),
        Some(LOCAL_PATCH_PROPERTY_ONLY)
    );
    // Another node of the same view is still property-only.
    let q = patch_of(json!({"changeNodes": [{"id": "p0f0s1", "label": "other"}]}));
    assert_eq!(
        note(&apply(&s, &q).unwrap(), "Local patch").as_deref(),
        Some(LOCAL_PATCH_PROPERTY_ONLY)
    );
    // Labels measured for an edge or a port of the node count too.
    let mut with_label = options.clone();
    with_label.node_sizes.clear();
    with_label.edge_labels.insert(
        "p0f0s1:out".into(),
        arqlet_model::LabelSpec {
            text: "x".into(),
            width: 10.,
            height: 10.,
            anchor: false,
        },
    );
    let l = arqlet_runtime::import_graph_with(graph(), 1000, &with_label).unwrap();
    assert_ne!(
        note(&apply(&l, &q).unwrap(), "Local patch").as_deref(),
        Some(LOCAL_PATCH_PROPERTY_ONLY)
    );
}

#[test]
fn a_property_only_result_survives_a_save_and_a_restore() {
    let s = import(true);
    let r = apply(
        &s,
        &patch_of(json!({"changeNodes": [{"id": "p1", "label": "renamed"}]})),
    )
    .unwrap();
    assert_eq!(
        note(&r, "Local patch").as_deref(),
        Some(LOCAL_PATCH_PROPERTY_ONLY)
    );
    let restored: Snapshot = serde_json::from_str(&serde_json::to_string(&r).unwrap()).unwrap();
    let next = patch_of(
        json!({"nodes": [{"id": "n1", "kind": "fn", "label": "n1", "parentId": "p0"}],
        "edges": [{"id": "ne", "kind": "calls", "source": "n1", "target": "p0f1s0"}]}),
    );
    let (a, b) = (apply(&r, &next).unwrap(), apply(&restored, &next).unwrap());
    assert!(is_local(&a), "{:?}", a.layout_diagnostics);
    assert_eq!(json_of(&a), json_of(&b));
    assert_eq!(
        a.graph.nodes.iter().find(|n| n.id == "p1").unwrap().label,
        "renamed"
    );
}

#[test]
fn several_deferred_patches_are_one_local_layout() {
    use arqlet_runtime::engine_session::EngineSession;
    let mut session = EngineSession::new();
    let graph = serde_json::to_value(graph()).unwrap();
    let imported = session.run_value(&json!({"op": "import", "graph": graph, "limit": 1000,
        "options": {"levelOfDetail": {"depth": 1}, "liftEdgesFrom": 0, "localPatch": true}, "scene": false}));
    assert_eq!(imported["ok"], true, "{imported}");
    for p in [
        json!({"nodes": [{"id": "n1", "kind": "fn", "label": "n1", "parentId": "p0"}],
               "edges": [{"id": "ne", "kind": "calls", "source": "n1", "target": "p0f1s0"}]}),
        json!({"changeNodes": [{"id": "p1", "label": "renamed"}]}),
        json!({"removeEdges": ["x0"]}),
    ] {
        let r = session.run_value(&json!({"op": "patch", "patch": p, "layout": "defer"}));
        assert_eq!(r["ok"], true, "{r}");
    }
    let exported = session.run_value(&json!({"op": "export"}));
    let snapshot: Snapshot = serde_json::from_value(exported["snapshot"].clone()).unwrap();
    assert_valid(&snapshot, "deferred");
    assert_eq!(snapshot.revision, 3);
    assert!(
        local_note(&snapshot).is_some(),
        "{:?}",
        snapshot.layout_diagnostics
    );
    let source = snapshot.source_graph.as_deref().unwrap();
    assert!(source.nodes.iter().any(|n| n.id == "n1"));
    assert!(source
        .nodes
        .iter()
        .any(|n| n.id == "p1" && n.label == "renamed"));
    assert!(!source.edges.iter().any(|e| e.id == "x0"));
}

/// Four tight groups of 15 functions at the top level (a ring with chords, one call between neighbouring groups), and three
/// packages of three files of three functions with calls to the groups: with `communities: 30` the top level is divided into
/// its communities (the packages stay containers of their own, inside or beside them).
pub(crate) fn community_graph() -> Graph {
    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    for g in 0..4 {
        for k in 0..15 {
            let id = format!("g{g}n{k}");
            nodes.push(json!({"id": id, "kind": "fn", "label": id}));
            edges.push(json!({"id": format!("r{g}_{k}"), "kind": "calls", "source": id, "target": format!("g{g}n{}", (k + 1) % 15)}));
            if k % 3 == 0 {
                edges.push(json!({"id": format!("c{g}_{k}"), "kind": "calls", "source": id, "target": format!("g{g}n{}", (k + 7) % 15)}));
            }
        }
        edges.push(json!({"id": format!("x{g}"), "kind": "calls", "source": format!("g{g}n4"), "target": format!("g{}n4", (g + 1) % 4)}));
    }
    for p in 0..3 {
        nodes.push(json!({"id": format!("z{p}"), "kind": "package", "label": format!("z{p}")}));
        for f in 0..3 {
            let file = format!("z{p}f{f}");
            nodes.push(
                json!({"id": file, "kind": "file", "label": file, "parentId": format!("z{p}")}),
            );
            for s in 0..3 {
                nodes.push(json!({"id": format!("{file}s{s}"), "kind": "fn", "label": format!("s{s}"), "parentId": file}));
                if s > 0 {
                    edges.push(json!({"id": format!("{file}e{s}"), "kind": "calls", "source": format!("{file}s{}", s - 1), "target": format!("{file}s{s}")}));
                }
            }
        }
        edges.push(json!({"id": format!("zg{p}"), "kind": "calls", "source": format!("z{p}f0s0"), "target": format!("g{p}n2")}));
        edges.push(json!({"id": format!("zh{p}"), "kind": "calls", "source": format!("g{p}n9"), "target": format!("z{p}f2s1")}));
    }
    serde_json::from_value(json!({"nodes": nodes, "edges": edges})).unwrap()
}

pub(crate) fn community_options(auto: bool) -> LayoutOptions {
    let mut o = LayoutOptions {
        level_of_detail: Some(LevelOfDetail::default()),
        communities: 30,
        local_patch: true,
        lift_edges_from: Some(0),
        ..LayoutOptions::default()
    };
    if auto {
        o.communities = 0;
        let l = o.level_of_detail.as_mut().unwrap();
        l.detail = Some(arqlet_model::detail::DetailTier::Auto);
        l.detail_target_ms = Some(1);
    }
    o
}

/// Views with communities and with the detail tier `auto` (#460): a write that leaves the community partition as it was is a
/// local patch (the community containers are areas like any other) and keeps the tier's report of the first view; one that
/// changes the partition declines with that reason and is the default result.
#[test]
fn views_with_communities_and_detail_tiers_continue_when_the_partition_stays() {
    for (name, o) in [
        ("communities", community_options(false)),
        ("auto 8", {
            let mut o = community_options(true);
            o.level_of_detail.as_mut().unwrap().detail_target_ms = Some(8);
            o
        }),
    ] {
        let s = arqlet_runtime::import_graph_with(community_graph(), 1000, &o).unwrap();
        // A node with two calls into a package: no community changes.
        let stays = patch_of(
            json!({"nodes": [{"id": "nn", "kind": "fn", "label": "nn", "parentId": "z0f1"}],
            "edges": [{"id": "nne", "kind": "calls", "source": "nn", "target": "z1f0s0"}]}),
        );
        let r = assert_local_or_default(&s, &stays, name);
        assert!(!r.layout_diagnostics.is_empty());
        assert_eq!(
            json_of(&r.detail),
            json_of(&s.detail),
            "{name}: the report is kept"
        );
        assert_eq!(
            json_of(&r.detail),
            json_of(&default_of(&s, &stays).detail),
            "{name}"
        );
        // A write that moves nodes between communities.
        if name == "communities" {
            let moves = patch_of(
                json!({"edges": [{"id": "ne", "kind": "calls", "source": "g0n0", "target": "g1n4"}]}),
            );
            let r = assert_local_or_default(&s, &moves, name);
            let reason = declined(&r).expect("the partition changed");
            assert!(reason.contains("partition changed"), "{name}: {reason}");
        }
    }
}

/// A patch that creates a hub (`hubRefs` set, no hub in the drawing) declines: the layout would turn the hub's edges in untouched
/// areas into references without laying those areas out again. The result is the default path's, byte for byte.
#[test]
fn a_patch_that_creates_a_hub_declines_to_the_default() {
    let mut o = options(true);
    o.level_of_detail.as_mut().unwrap().depth = Some(2);
    o.hub_refs = Some(8);
    let s = arqlet_runtime::import_graph_with(graph(), 1000, &o).unwrap();
    assert!(s.hub_refs.is_empty(), "no hub before");
    let nodes: Vec<Value> = (0..9)
        .map(|i| json!({"id": format!("h{i}"), "kind": "fn", "label": "h", "parentId": "p0f0"}))
        .collect();
    let edges: Vec<Value> = (0..9)
        .map(|i| json!({"id": format!("he{i}"), "kind": "calls", "source": format!("h{i}"), "target": "p0f0s0"}))
        .collect();
    let p = patch_of(json!({"nodes": nodes, "edges": edges}));
    let r = apply(&s, &p).unwrap();
    let reason = declined(&r).expect("declined");
    assert!(reason.contains("creates a hub"), "{reason}");
    let off = default_of(&s, &p);
    assert!(!off.hub_refs.is_empty(), "the default path makes the hub");
    assert_eq!(r.boxes, off.boxes);
    assert_eq!(routes_json(&r), routes_json(&off));
    assert_eq!(json_of(&r.hub_refs), json_of(&off.hub_refs));
    // A patch that stays below the threshold is not declined for it.
    let small = patch_of(
        json!({"nodes": [{"id": "h0", "kind": "fn", "label": "h", "parentId": "p0f0"}],
        "edges": [{"id": "he0", "kind": "calls", "source": "h0", "target": "p0f0s0"}]}),
    );
    let r = apply(&s, &small).unwrap();
    assert!(
        !declined(&r).is_some_and(|d| d.contains("hub")),
        "{:?}",
        declined(&r)
    );
}

/// Threads 1 and 4 give the same answer in a view with communities and in one with the detail tier `auto`.
#[test]
fn the_answer_does_not_depend_on_threads_with_communities_and_tiers() {
    for (name, o) in [
        ("communities", community_options(false)),
        ("auto", {
            let mut o = community_options(true);
            o.level_of_detail.as_mut().unwrap().detail_target_ms = Some(8);
            o
        }),
    ] {
        let s = serde_json::to_value(
            arqlet_runtime::import_graph_with(community_graph(), 1000, &o).unwrap(),
        )
        .unwrap();
        let call = |threads: u64| -> Value {
            let r = json!({"op": "patch", "snapshot": s, "threads": threads,
                "patch": {"nodes": [{"id": "nn", "kind": "fn", "label": "nn", "parentId": "z0f1"}],
                          "edges": [{"id": "nne", "kind": "calls", "source": "nn", "target": "z1f0s0"}]},
                "expectedRevision": s["revision"], "expectedLayoutVersion": s["layoutVersion"]});
            serde_json::from_str(&arqlet_runtime::dispatch(&r.to_string())).unwrap()
        };
        let (one, four) = (call(1), call(4));
        assert_eq!(one["ok"], true, "{name}: {one}");
        assert!(one["snapshot"]["layoutDiagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d.as_str().unwrap().starts_with("Local patch:")));
        assert_eq!(one, four, "{name}");
    }
}

/// A reparent in a view with communities, with a self-loop and parallel edges at the moved nodes.
#[test]
fn a_reparent_in_a_view_with_communities_keeps_loops_and_parallel_edges() {
    let mut g = community_graph();
    let extra: Graph = serde_json::from_value(json!({"nodes": [], "edges": [
        {"id": "lp1", "kind": "calls", "source": "z0f0s0", "target": "z0f0s0"},
        {"id": "pa1", "kind": "calls", "source": "z0f0s1", "target": "z1f0s0"},
        {"id": "pa2", "kind": "calls", "source": "z0f0s1", "target": "z1f0s0"},
        {"id": "pa3", "kind": "calls", "source": "z1f0s0", "target": "z0f0s1"}]}))
    .unwrap();
    g.edges.extend(extra.edges);
    let s = arqlet_runtime::import_graph_with(g, 1000, &community_options(false)).unwrap();
    let mut local = 0;
    for (leaf, to) in [
        ("z0f0s0", "z1"),
        ("z1f0s0", "z2"),
        ("z2f0s0", "z0"),
        ("z0f0s1", "z2"),
        ("z0f2", "z1"),
        ("z2f1", "z0"),
        ("z1f2", "z2"),
        ("z0f0s2", "z0f1"),
    ] {
        let p = patch_of(json!({"changeNodes": [{"id": leaf, "parentId": to}]}));
        let r = assert_local_or_default(&s, &p, leaf);
        local += usize::from(is_local(&r));
    }
    // In a view with communities these mostly decline (a gate, or the partition): the result is then the default one, and every
    // outcome is a valid drawing (`assert_local_or_default`). `local` is not required here.
    let _ = local;
    // A self-loop and parallel edges at the moved functions of the small graph (`p0f0s0` has the loop, `p0f0s1` and `p1f0s1` the
    // parallel pair `x0`, `y0` and its target `p1f2s2`): local reparents among open containers.
    let s = import(true);
    let mut local = 0;
    for (leaf, to) in [
        ("p0f0s0", "p1"),
        ("p0f0s0", "p2"),
        ("p0f0s1", "p3"),
        ("p0f0s1", "p1"),
        ("p1f2s2", "p0"),
        ("p1f2s2", "p4"),
    ] {
        let p = patch_of(json!({"changeNodes": [{"id": leaf, "parentId": to}]}));
        let r = assert_local_or_default(&s, &p, leaf);
        local += usize::from(is_local(&r));
    }
    assert!(local > 0, "no reparent was local");
}

/// A collapsed community gets a member and keeps its id (only its label counts the members): a local patch.
#[test]
fn a_community_that_gets_a_member_keeps_its_id() {
    let s = arqlet_runtime::import_graph_with(community_graph(), 1000, &community_options(false))
        .unwrap();
    let communities = |s: &Snapshot| -> std::collections::BTreeMap<String, String> {
        s.graph
            .nodes
            .iter()
            .filter(|n| n.kind == "community")
            .map(|n| (n.id.clone(), n.label.clone()))
            .collect()
    };
    let before = communities(&s);
    let mut found = false;
    for g in 0..4 {
        for k in 0..15 {
            let target = format!("g{g}n{k}");
            let p = patch_of(
                json!({"nodes": [{"id": "member", "kind": "fn", "label": "member"}],
                "edges": [{"id": "m1", "kind": "calls", "source": "member", "target": target},
                          {"id": "m2", "kind": "calls", "source": "member", "target": format!("g{g}n{}", (k + 1) % 15)}]}),
            );
            let r = assert_local_or_default(&s, &p, &target);
            let after = communities(&r);
            if is_local(&r)
                && after.keys().eq(before.keys())
                && after.iter().any(|(id, l)| before[id] != *l)
            {
                found = true;
            }
        }
    }
    assert!(found, "no write grew a community and kept the partition");
}

/// The clearance gate: a patch whose new route would run within the required clearance of a box declines with that reason
/// and is the default result.
#[test]
fn a_new_route_within_the_clearance_of_a_box_declines_to_the_default() {
    let mut options = options(true);
    options.level_of_detail.as_mut().unwrap().depth = Some(2);
    let s = arqlet_runtime::import_graph_with(graph(), 1000, &options).unwrap();
    // A function moved to a file of another package: the repaired route of its edge runs along the box it left (found by search).
    let patch = patch_of(json!({"changeNodes": [{"id": "p0f1s0", "parentId": "p1f2"}]}));
    let r = assert_local_or_default(&s, &patch, "clearance");
    let reason = declined(&r).expect("declined");
    assert!(reason.contains("within the clearance"), "{reason}");
}
