//! `localPatch` in plain layered views (ADR 0040 step 4, #431, #257): edges across containers, nodes that are gone, and
//! properties only, laid out in place (no box moves, so the border contract of every container holds). Everything else
//! declines with its reason and is the default result byte for byte.
use crate::local_patch::{
    apply, assert_valid, declined, default_of, graph, hard, hits, is_local, json_of, local_note,
    patch_of, routes_json, Rng,
};
use arqlet_model::{GraphPatch, LayoutOptions, Snapshot};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

fn plain_options(local_patch: bool) -> LayoutOptions {
    LayoutOptions {
        local_patch,
        ..LayoutOptions::default()
    }
}

fn plain(local_patch: bool) -> Snapshot {
    arqlet_runtime::import_graph_with(graph(), 1000, &plain_options(local_patch)).expect("import")
}

fn crossings_bends(s: &Snapshot) -> (usize, usize) {
    let m = arqlet_layout::published_metrics(s).expect("metrics");
    (m.crossings, m.bends)
}

/// A declined patch is the default result, byte for byte.
fn assert_default(r: &Snapshot, s: &Snapshot, p: &GraphPatch, what: &str) {
    let off = default_of(s, p);
    assert_eq!(r.boxes, off.boxes, "{what}");
    assert_eq!(routes_json(r), routes_json(&off), "{what}");
    assert_eq!(json_of(&r.graph), json_of(&off.graph), "{what}");
    assert_eq!(
        json_of(&r.resolved_ports),
        json_of(&off.resolved_ports),
        "{what}"
    );
}

#[test]
fn off_by_default_a_plain_view_takes_the_layout() {
    let s = plain(false);
    let r = apply(
        &s,
        &patch_of(
            json!({"edges": [{"id": "ne", "kind": "calls", "source": "p0f0s0", "target": "p3f1s0"}]}),
        ),
    )
    .unwrap();
    assert!(local_note(&r).is_none(), "{:?}", r.layout_diagnostics);
    assert!(!json_of(&r.options).contains("localPatch"));
}

/// An edge across containers, an edge inside a file, a removed edge and a removed node are laid out in place: no box moves, the
/// routes of edges whose ends have no new edge stay as they were (the border contract of every container on the way), the
/// others are valid.
#[test]
fn edges_across_containers_are_laid_out_in_place() {
    let s = plain(true);
    assert!(!s.options.lifts_edges());
    for (what, p) in [
        (
            "edge across packages",
            json!({"edges": [{"id": "ne", "kind": "calls", "source": "p0f0s0", "target": "p3f1s0"}]}),
        ),
        (
            "edge across files",
            json!({"edges": [{"id": "ne", "kind": "calls", "source": "p2f0s1", "target": "p2f2s2"}]}),
        ),
        (
            "edge in a file",
            json!({"edges": [{"id": "ne", "kind": "calls", "source": "p0f0s0", "target": "p0f0s3"}]}),
        ),
        (
            "self-loop",
            json!({"edges": [{"id": "ne", "kind": "calls", "source": "p4f1s2", "target": "p4f1s2"}]}),
        ),
        (
            "parallel to an edge across packages",
            json!({"edges": [{"id": "ne", "kind": "calls", "source": "p0f0s1", "target": "p1f2s2"}]}),
        ),
        (
            "against the flow (a cycle)",
            json!({"edges": [{"id": "ne", "kind": "calls", "source": "p1f2s2", "target": "p0f0s1"}]}),
        ),
        (
            "edge re-ended across containers",
            json!({"changeEdges": [{"id": "x0", "target": "p5f0s0"}]}),
        ),
        (
            "removed edge across packages",
            json!({"removeEdges": ["x0"]}),
        ),
        ("removed self-loop", json!({"removeEdges": ["loop"]})),
        ("removed parallel edge", json!({"removeEdges": ["y0"]})),
        (
            "edge re-ended at the source (the old end loses its port)",
            json!({"changeEdges": [{"id": "z0", "source": "p0f1s1"}]}),
        ),
        ("removed node", json!({"removeNodes": ["p2f1s1"]})),
        ("removed file", json!({"removeNodes": ["p2f1"]})),
        (
            "removed every function of a file (a box now)",
            json!({"removeNodes": ["p2f1s0", "p2f1s1", "p2f1s2", "p2f1s3"]}),
        ),
    ] {
        let patch = patch_of(p);
        let r = apply(&s, &patch).unwrap();
        assert!(
            is_local(&r),
            "{what}: {:?}",
            declined(&r).or(local_note(&r))
        );
        assert!(
            local_note(&r).unwrap().starts_with("Local patch: in place"),
            "{what}"
        );
        assert_valid(&r, what);
        assert_eq!(
            (r.revision, r.layout_version),
            (s.revision + 1, s.layout_version + 1)
        );
        // No box moves.
        for (id, b) in &r.boxes {
            assert_eq!(Some(b), s.boxes.get(id), "{what}: box of {id}");
        }
        // The routes of edges at no node with a new edge are the routes before (the contract of the borders they cross).
        let new_ends: BTreeSet<&str> = r
            .graph
            .edges
            .iter()
            .filter(|e| {
                s.graph.edges.iter().find(|o| o.id == e.id).is_none_or(|o| {
                    (o.source.as_str(), o.target.as_deref())
                        != (e.source.as_str(), e.target.as_deref())
                })
            })
            .flat_map(|e| [Some(e.source.as_str()), e.target.as_deref()])
            .flatten()
            .collect();
        let before: BTreeMap<&str, String> = s
            .routes
            .iter()
            .map(|x| (x.id.as_str(), json_of(&x.points)))
            .collect();
        // (A route that shared a line with another before may step aside by a track: best effort, a few at most.)
        let (mut same, mut apart) = (0, 0);
        for e in r.graph.edges.iter() {
            let at_new = new_ends.contains(e.source.as_str())
                || e.target.as_deref().is_some_and(|t| new_ends.contains(t));
            if at_new {
                continue;
            }
            let route = r.routes.iter().find(|x| x.id == e.id).unwrap();
            if Some(&json_of(&route.points)) == before.get(e.id.as_str()) {
                same += 1;
            } else {
                apart += 1;
            }
        }
        assert!(
            same > 40 && apart * 10 <= same,
            "{what}: {same} routes kept, {apart} not"
        );
        // A removal leaves every other route exactly as it was.
        if what.starts_with("removed") {
            assert_eq!(apart, 0, "{what}: routes that moved");
        }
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

/// The weight of an edge moves nothing in a layered drawing (no phase reads it): the drawing is kept, the route weighs what its
/// edge weighs now, a cleared weight leaves no trace, and a fresh layout of the patched graph has the geometry of the drawing.
#[test]
fn a_weight_change_in_a_plain_view_keeps_the_drawing() {
    let s = plain(true);
    let r = apply(
        &s,
        &patch_of(
            json!({"changeEdges": [{"id": "x0", "weight": 5}, {"id": "p0f0e1", "kind": "uses"}]}),
        ),
    )
    .unwrap();
    assert_eq!(
        local_note(&r).as_deref(),
        Some("Local patch: the view did not change, the drawing is kept")
    );
    assert_eq!(r.boxes, s.boxes);
    assert_eq!(
        routes_json(&r).replace(",\"weight\":5", ""),
        routes_json(&s)
    );
    assert_eq!(r.routes.iter().find(|x| x.id == "x0").unwrap().weight, 5);
    assert_eq!(
        r.graph
            .edges
            .iter()
            .find(|e| e.id == "p0f0e1")
            .unwrap()
            .kind,
        "uses"
    );
    // The default path has the same route weights.
    let off = default_of(
        &s,
        &patch_of(json!({"changeEdges": [{"id": "x0", "weight": 5}]})),
    );
    assert_eq!(off.routes.iter().find(|x| x.id == "x0").unwrap().weight, 5);
    // Cleared again: back to 1.
    let back = apply(
        &r,
        &patch_of(json!({"changeEdges": [{"id": "x0", "weight": null}]})),
    )
    .unwrap();
    assert!(is_local(&back));
    assert!(back.routes.iter().all(|x| x.weight == 1));
    assert_eq!(routes_json(&back), routes_json(&s));
    // No weight moves a box or a route in a fresh layout either.
    let mut weighted = graph();
    for e in weighted.edges.iter_mut() {
        e.weight = Some(1 + (e.id.len() as u32 % 7));
    }
    let heavy = arqlet_runtime::import_graph_with(weighted, 1000, &plain_options(false)).unwrap();
    assert_eq!(heavy.boxes, s.boxes);
    let geometry =
        |x: &Snapshot| -> Vec<String> { x.routes.iter().map(|r| json_of(&r.points)).collect() };
    assert_eq!(geometry(&heavy), geometry(&s));
}

/// What this path does not do is the default's, byte for byte, and says why (every reason of `plain_patch_layout` and of the
/// completion).
#[test]
fn what_it_cannot_do_is_declined_with_the_default_result() {
    let s = plain(true);
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for (what, want, p) in [
        (
            "a node was added",
            "a node was added",
            json!({"nodes": [{"id": "n1", "kind": "fn", "label": "n1", "parentId": "p0f0"}],
                   "edges": [{"id": "ne", "kind": "calls", "source": "n1", "target": "p3f1s0"}]}),
        ),
        (
            "a node moved",
            "moved to another container",
            json!({"changeNodes": [{"id": "p0f0s0", "parentId": "p1f1"}]}),
        ),
        (
            "a node changed its shape",
            "changed its size",
            json!({"changeNodes": [{"id": "p0f0s0", "shape": "circle"}]}),
        ),
    ] {
        let patch = patch_of(p);
        let r = apply(&s, &patch).unwrap();
        let reason = declined(&r).unwrap_or_else(|| panic!("{what}: {:?}", local_note(&r)));
        assert!(reason.contains(want), "{what}: {reason}");
        seen.insert(want.to_string());
        assert_default(&r, &s, &patch, what);
    }
    // The work budget: nothing may be taken.
    let patch = patch_of(
        json!({"edges": [{"id": "ne", "kind": "calls", "source": "p0f0s0", "target": "p3f1s0"}]}),
    );
    let used = {
        let r = apply(&s, &patch).unwrap();
        assert!(is_local(&r));
        let note = local_note(&r).unwrap();
        let tail = note.rsplit(", ").next().unwrap().to_string();
        tail.split_whitespace()
            .next()
            .unwrap()
            .parse::<u64>()
            .unwrap()
    };
    assert!(used > 1, "the edge searches");
    for limit in [0u64, 1, used - 1] {
        arqlet_layout::set_local_toggle_budget_total(Some(limit));
        let r = apply(&s, &patch);
        arqlet_layout::set_local_toggle_budget_total(None);
        let r = r.unwrap();
        let reason = declined(&r).expect("declined");
        assert!(reason.contains("work budget"), "{reason}");
        assert_default(&r, &s, &patch, "work budget");
    }
    arqlet_layout::set_local_toggle_budget_total(Some(used));
    let exact = apply(&s, &patch).unwrap();
    arqlet_layout::set_local_toggle_budget_total(None);
    assert!(is_local(&exact));
    // Bundles, pins and a hub that the patch creates.
    let mut bundled = s.clone();
    bundled.options.bundling = arqlet_model::Bundling::Complete;
    let r = apply(&bundled, &patch).unwrap();
    assert!(
        declined(&r).unwrap().contains("pins, bundles"),
        "{:?}",
        declined(&r)
    );
    let mut pinned = s.clone();
    pinned
        .options
        .pins
        .insert("p0".into(), arqlet_model::Point { x: 0., y: 0. });
    let r = apply(&pinned, &patch).unwrap();
    assert!(
        declined(&r).unwrap().contains("pins, bundles"),
        "{:?}",
        declined(&r)
    );
    let mut hubs = s.clone();
    hubs.options.hub_refs = Some(2);
    let r = apply(&hubs, &patch).unwrap();
    assert!(declined(&r).is_some(), "{:?}", local_note(&r));
    // A drawing without plans (another pipeline) and a view that is not single pass.
    let mut no_plans = s.clone();
    no_plans.layered_plans.clear();
    let r = apply(&no_plans, &patch).unwrap();
    assert!(
        declined(&r).unwrap().contains("no layered plans"),
        "{:?}",
        declined(&r)
    );
    let mut other = s.clone();
    other.options.single_pass = false;
    let r = apply(&other, &patch).unwrap();
    assert!(
        declined(&r).unwrap().contains("single pass"),
        "{:?}",
        declined(&r)
    );
}

/// The source of a random stream in a plain view.
struct Model {
    parent: BTreeMap<String, Option<String>>,
    edges: BTreeMap<String, (String, String)>,
    next: usize,
}

impl Model {
    fn of(g: &arqlet_model::Graph) -> Model {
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
        let parents: BTreeSet<&str> = self.parent.values().flatten().map(String::as_str).collect();
        self.parent
            .keys()
            .filter(|k| !parents.contains(k.as_str()))
            .cloned()
            .collect()
    }
    /// One random write (and the model after it): mostly edges across containers, some that cannot be local.
    fn write(&mut self, rng: &mut Rng) -> Option<Value> {
        self.next += 1;
        let t = self.next;
        let leaves = self.leaves();
        let pick = |v: &[String], rng: &mut Rng| v[rng.next(v.len())].clone();
        match rng.next(13) {
            0..=3 => {
                let a = pick(&leaves, rng);
                // One in eight is a self-loop.
                let b = if rng.next(8) == 0 {
                    a.clone()
                } else {
                    pick(&leaves, rng)
                };
                let id = format!("we{t}");
                self.edges.insert(id.clone(), (a.clone(), b.clone()));
                Some(json!({"edges": [{"id": id, "kind": "calls", "source": a, "target": b}]}))
            }
            4 => {
                // Parallel to an existing edge.
                let ids: Vec<String> = self.edges.keys().cloned().collect();
                let (a, b) = self.edges[&pick(&ids, rng)].clone();
                let id = format!("wp{t}");
                self.edges.insert(id.clone(), (a.clone(), b.clone()));
                Some(json!({"edges": [{"id": id, "kind": "calls", "source": a, "target": b}]}))
            }
            5 | 6 => {
                let ids: Vec<String> = self.edges.keys().cloned().collect();
                if ids.is_empty() {
                    return None;
                }
                let id = pick(&ids, rng);
                self.edges.remove(&id);
                Some(json!({"removeEdges": [id]}))
            }
            7 => {
                let id = pick(&leaves, rng);
                self.parent.remove(&id);
                self.edges.retain(|_, (a, b)| *a != id && *b != id);
                Some(json!({"removeNodes": [id]}))
            }
            8 => {
                let ids: Vec<String> = self.edges.keys().cloned().collect();
                let id = pick(&ids, rng);
                Some(json!({"changeEdges": [{"id": id, "weight": 1 + rng.next(9)}]}))
            }
            9 => {
                let id = pick(&leaves, rng);
                Some(json!({"changeNodes": [{"id": id, "label": format!("l{t}")}]}))
            }
            10 => {
                // An edge re-ended.
                let ids: Vec<String> = self.edges.keys().cloned().collect();
                let id = pick(&ids, rng);
                let b = pick(&leaves, rng);
                self.edges.get_mut(&id).unwrap().1 = b.clone();
                Some(json!({"changeEdges": [{"id": id, "target": b}]}))
            }
            11 => {
                let containers: Vec<String> = self
                    .parent
                    .keys()
                    .filter(|k| !leaves.contains(k))
                    .cloned()
                    .collect();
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
            _ => {
                let containers: Vec<String> = self
                    .parent
                    .keys()
                    .filter(|k| !leaves.contains(k))
                    .cloned()
                    .collect();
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

#[derive(Default, Debug)]
struct Tally {
    local: usize,
    kept: usize,
    declined: usize,
    reasons: BTreeMap<String, usize>,
    /// crossings and bends of the local drawings and of what the default path draws for the same writes
    local_cb: (usize, usize),
    fresh_cb: (usize, usize),
}

/// Random write streams in a plain view (edges across containers, self-loops, parallel edges, cycles, nodes that go, weights,
/// re-ended edges; nodes that are added or moved decline): the local result passes G1 to G4 against the default path's result
/// of the same write and the drawing before, a declined write is that default result byte for byte, and over the stream
/// crossings and bends stay within 5 % of the default path's (G5).
#[test]
fn random_plain_streams_pass_the_gates_or_decline_to_the_default() {
    let mut all = Tally::default();
    for seed in 0..16u64 {
        let g = graph();
        let mut s =
            arqlet_runtime::import_graph_with(g.clone(), 1000, &plain_options(true)).unwrap();
        let mut model = Model::of(&g);
        let mut rng = Rng(seed * 7919 + 13);
        for step in 0..10 {
            let Some(w) = model.write(&mut rng) else {
                continue;
            };
            let what = format!("seed {seed} step {step}: {w}");
            let p = patch_of(w);
            let r = match apply(&s, &p) {
                Ok(r) => r,
                Err(_) => break,
            };
            let off = default_of(&s, &p);
            assert_valid(&r, &what);
            if let Some(reason) = declined(&r) {
                all.declined += 1;
                let key: String = reason.chars().take_while(|c| !c.is_ascii_digit()).collect();
                *all.reasons.entry(key).or_default() += 1;
                assert_default(&r, &s, &p, &format!("{what}: {reason}"));
            } else if local_note(&r).is_some_and(|n| n.contains("did not change")) {
                all.kept += 1;
                assert_eq!(r.boxes, s.boxes, "{what}");
            } else {
                all.local += 1;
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
                    "{what}: hard violations {} against {} (default) and {} (before): {:?}",
                    hard(&r),
                    hard(&off),
                    hard(&s),
                    local_note(&r)
                );
                let (l, f) = (crossings_bends(&r), crossings_bends(&off));
                all.local_cb = (all.local_cb.0 + l.0, all.local_cb.1 + l.1);
                all.fresh_cb = (all.fresh_cb.0 + f.0, all.fresh_cb.1 + f.1);
            }
            s = r;
        }
    }
    eprintln!("plain streams: {all:?}");
    assert!(all.local > 60, "{all:?}");
    assert!(all.declined > 0, "{all:?}");
    // G5 over the local patches of the stream (the default path's drawings are re-planned each time, so they are not
    // the same drawing as the local one: the chain of the driver measures drift against a fresh import).
    assert!(
        all.local_cb.0 * 100 <= all.fresh_cb.0 * 105 + 100
            && all.local_cb.1 * 100 <= all.fresh_cb.1 * 105 + 100,
        "{all:?}"
    );
}

/// Any `threads` value gives the same answer, for a chain of local patches (native; WASM is serial and is checked by the
/// platform parity run).
#[test]
fn the_plain_answer_does_not_depend_on_threads() {
    let mut s = serde_json::to_value(plain(true)).unwrap();
    for patch in [
        json!({"edges": [{"id": "ne", "kind": "calls", "source": "p0f0s0", "target": "p3f1s0"}]}),
        json!({"removeEdges": ["x1"]}),
        json!({"changeEdges": [{"id": "z2", "weight": 3}]}),
        json!({"edges": [{"id": "nl", "kind": "calls", "source": "p4f1s2", "target": "p4f1s2"}]}),
    ] {
        let call = |threads: u64| -> Value {
            let r = json!({"op": "patch", "snapshot": s, "threads": threads, "patch": patch,
                "expectedRevision": s["revision"], "expectedLayoutVersion": s["layoutVersion"]});
            serde_json::from_str(&arqlet_runtime::dispatch(&r.to_string())).unwrap()
        };
        let (one, four) = (call(1), call(4));
        assert_eq!(one["ok"], true, "{one}");
        assert!(one["snapshot"]["layoutDiagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d.as_str().unwrap().starts_with("Local patch")));
        assert_eq!(one, four);
        s = one["snapshot"].clone();
    }
}

/// A stale request is refused as for every patch.
#[test]
fn a_stale_plain_request_is_refused() {
    let s = plain(true);
    let p = patch_of(json!({"removeEdges": ["x0"]}));
    assert!(
        arqlet_runtime::patch::patch_snapshot(&s, s.revision + 1, s.layout_version, &p).is_err()
    );
    assert!(
        arqlet_runtime::patch::patch_snapshot(&s, s.revision, s.layout_version + 1, &p).is_err()
    );
}

/// An edge's kind and weight are read by the other strategies (`octilinear_arrange`, the per-container layout), and a view
/// that hides kinds or measures labels reads them for what it shows: a write that only changes them keeps the drawing only
/// where the layered pipeline alone made it. Elsewhere it is declined, and the result is the default's.
#[test]
fn a_kind_or_weight_change_under_other_options_is_declined() {
    let cases: Vec<(&str, Box<dyn Fn(&mut LayoutOptions)>)> = vec![
        ("octilinear", Box::new(|o| o.octilinear_refine = true)),
        ("force directed", Box::new(|o| o.force_directed = true)),
        (
            "separate containers",
            Box::new(|o| o.separate_containers = true),
        ),
        (
            "hidden edge kinds",
            Box::new(|o| o.hidden.edge_kinds = vec!["uses".into()]),
        ),
        (
            "hidden node kinds",
            Box::new(|o| o.hidden.node_kinds = vec!["nothing".into()]),
        ),
        ("node budget", Box::new(|o| o.visible_node_budget = 500)),
        (
            "partial",
            Box::new(|o| {
                o.partial.insert("p0".into(), vec!["p0f0".into()]);
            }),
        ),
    ];
    for (what, set) in cases {
        let mut options = plain_options(true);
        set(&mut options);
        let Ok(s) = arqlet_runtime::import_graph_with(graph(), 1000, &options) else {
            continue;
        };
        for p in [
            json!({"changeEdges": [{"id": "x0", "kind": "uses"}]}),
            json!({"changeEdges": [{"id": "x0", "weight": 7}]}),
        ] {
            let patch = patch_of(p);
            let r = apply(&s, &patch).unwrap();
            let reason = declined(&r)
                .unwrap_or_else(|| panic!("{what}: kept the drawing: {:?}", r.layout_diagnostics));
            assert!(!reason.is_empty(), "{what}");
            assert_default(&r, &s, &patch, what);
        }
    }
}

/// A node with another shape changes its kind: the box does not move, so the drawing is kept (shape and size are the node's,
/// not its kind's). A bus root is valid or declined.
#[test]
fn a_kind_change_of_a_shaped_or_bus_node_is_valid_or_declined() {
    let mut g = graph();
    g.nodes.iter_mut().find(|n| n.id == "p1f1s1").unwrap().shape = arqlet_model::NodeShape::Circle;
    let s = arqlet_runtime::import_graph_with(g, 1000, &plain_options(true)).unwrap();
    let patch = patch_of(json!({"changeNodes": [{"id": "p1f1s1", "kind": "service"}]}));
    let r = apply(&s, &patch).unwrap();
    assert_eq!(r.boxes, s.boxes);
    assert_valid(&r, "shaped node");
    let mut bus = plain(true);
    bus.options.bus_roots = vec!["p0f0s0".into()];
    let patch = patch_of(json!({"changeNodes": [{"id": "p0f0s0", "kind": "bus"}]}));
    let r = apply(&bus, &patch).unwrap();
    assert_eq!(hits(&r), 0);
    if declined(&r).is_some() {
        assert_default(&r, &bus, &patch, "bus root");
    }
}

/// After an in-place patch the stored plans hold nothing of what went: no removed node, no border or side of a removed edge, no
/// chain of a link no edge joins. Every later operation (a toggle, a `localToggle`, a refine, a full patch) then gives a valid
/// drawing as it does on a fresh layout of the same graph.
#[test]
fn the_plans_after_an_in_place_removal_hold_nothing_that_went() {
    let s = plain(true);
    let mut at = s.clone();
    let writes = [
        json!({"removeEdges": ["x0", "y1", "loop"]}),
        json!({"removeNodes": ["p2f1s1"]}),
        json!({"removeNodes": ["p3f2"]}),
        json!({"changeEdges": [{"id": "z4", "target": "p0f2s3"}]}),
        json!({"edges": [{"id": "ne", "kind": "calls", "source": "p0f0s0", "target": "p3f1s0"}]}),
    ];
    for p in writes {
        at = apply(&at, &patch_of(p)).unwrap();
        assert!(is_local(&at), "{:?}", at.layout_diagnostics);
    }
    let nodes: BTreeSet<&str> = at.graph.nodes.iter().map(|n| n.id.as_str()).collect();
    let edges: BTreeSet<&str> = at.graph.edges.iter().map(|e| e.id.as_str()).collect();
    for (area, plan) in &at.layered_plans {
        let virtuals: BTreeSet<&str> = plan.dummies.keys().map(String::as_str).collect();
        for edge in plan.borders.keys().chain(plan.sides.keys()) {
            assert!(edges.contains(edge.as_str()), "{area}: border of {edge}");
        }
        for rank in &plan.ranks {
            for x in rank {
                assert!(
                    nodes.contains(x.as_str()) || virtuals.contains(x.as_str()),
                    "{area}: {x} in a rank"
                );
            }
        }
        for c in &plan.chains {
            for x in [&c.source, &c.target] {
                assert!(
                    nodes.contains(x.as_str()) || virtuals.contains(x.as_str()),
                    "{area}: chain end {x}"
                );
            }
        }
    }
    // The same graph laid out fresh.
    let source = at.source_graph.as_deref().unwrap_or(&at.graph).clone();
    let fresh = arqlet_runtime::import_graph_with(source, 1000, &plain_options(false)).unwrap();
    let (a_hard, f_hard) = (hard(&at), hard(&fresh));
    assert!(a_hard <= f_hard.max(hard(&s)), "{a_hard} against {f_hard}");
    assert_eq!(hits(&at), 0);
    // G1 to G4 of every result, and for the operations that keep the view (refine, a full patch) crossings and bends that stay near
    // those of the drawing they started from (the in-place drawing is not a redraw: it has more crossings than a fresh layout of
    // the same graph, 20 against 8 here, and so has the default path's own warm chain, 11).
    let (base_c, base_b) = crossings_bends(&at);
    let both = |f: &dyn Fn(&Snapshot) -> Snapshot, what: &str, keeps_view: bool| {
        let (x, y) = (f(&at), f(&fresh));
        assert_valid(&x, what);
        assert_valid(&y, what);
        assert_eq!(hits(&x), 0, "{what}");
        assert_eq!(hits(&y), 0, "{what}");
        assert!(
            hard(&x) <= hard(&y).max(a_hard),
            "{what}: {} against {}",
            hard(&x),
            hard(&y)
        );
        if keeps_view {
            let (xc, xb) = crossings_bends(&x);
            assert!(
                xc * 100 <= (base_c + 1) * 112 + 100 && xb * 100 <= (base_b + 1) * 112 + 100,
                "{what}: crossings {xc} (before {base_c}), bends {xb} ({base_b})"
            );
        }
        assert_eq!(x.routes.len(), y.routes.len(), "{what}");
    };
    both(
        &|z| {
            let closed =
                arqlet_runtime::toggle_container(z, z.revision, z.layout_version, "p1").unwrap();
            arqlet_runtime::toggle_container(&closed, closed.revision, closed.layout_version, "p1")
                .unwrap()
        },
        "toggle",
        false,
    );
    both(
        &|z| {
            let mut z = z.clone();
            z.options.local_toggle = true;
            arqlet_runtime::toggle_container(&z, z.revision, z.layout_version, "p5").unwrap()
        },
        "localToggle",
        false,
    );
    both(
        &|z| arqlet_runtime::refine_snapshot_with(z, z.revision, z.layout_version, 1).unwrap(),
        "refine",
        true,
    );
    both(
        &|z| {
            let mut z = z.clone();
            z.options.local_patch = false;
            apply(
                &z,
                &patch_of(
                    json!({"edges": [{"id": "fp", "kind": "calls", "source": "p1f0s0", "target": "p4f2s1"}]}),
                ),
            )
            .unwrap()
        },
        "full patch",
        true,
    );
}
