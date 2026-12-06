//! Provisional (#460, step 1): the `edges` budget of the level of detail divides a flat level into communities
//! (`levelOfDetail.edgesBindCommunities`), so that the first view draws no more routes than it allows, and every edge of
//! the source stays counted in an aggregate.
use arqlet_model::{Graph, LayoutOptions};
use arqlet_runtime::dispatch;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

struct Rng(u64);
impl Rng {
    fn next(&mut self, bound: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.0 >> 33) as usize) % bound.max(1)
    }
}

/// `packages` flat nodes in tight groups of eight (`degree` links each, most inside the group), a few edges across, plus a
/// self-loop, a parallel edge and an unresolved edge.
fn flat(packages: usize, degree: usize, seed: u64) -> Value {
    let mut rng = Rng(seed);
    let nodes: Vec<Value> = (0..packages)
        .map(|p| json!({"id": format!("p{p:03}"), "kind": "package", "label": format!("p{p}")}))
        .collect();
    let mut edges = Vec::new();
    for p in 0..packages {
        for k in 0..degree {
            let q = if rng.next(100) < 80 {
                p / 8 * 8 + rng.next(8)
            } else {
                rng.next(packages)
            } % packages;
            edges.push(json!({"id": format!("e{p}-{k}"), "kind": "calls", "source": format!("p{p:03}"), "target": format!("p{q:03}")}));
        }
    }
    edges.push(json!({"id": "loop", "kind": "calls", "source": "p000", "target": "p000"}));
    edges.push(json!({"id": "twin", "kind": "calls", "source": "p001", "target": "p002"}));
    edges.push(json!({"id": "twin2", "kind": "calls", "source": "p001", "target": "p002"}));
    edges.push(json!({"id": "loose", "kind": "calls", "source": "p003", "target": null}));
    json!({"nodes": nodes, "edges": edges})
}

fn level(edges: usize, bind: bool) -> Value {
    let mut level = json!({"edges": edges});
    if bind {
        level["edgesBindCommunities"] = json!(true);
    }
    json!({"levelOfDetail": level, "liftEdges": true})
}

fn import(graph: &Value, options: &Value) -> Value {
    let answer: Value = serde_json::from_str(&dispatch(
        &json!({"op": "import", "graph": graph, "limit": 10000, "options": options}).to_string(),
    ))
    .unwrap();
    assert_eq!(answer["ok"], json!(true), "{}", answer["error"]);
    answer["snapshot"].clone()
}

fn scene_routes(snapshot: &Value) -> Vec<Value> {
    let answer: Value = serde_json::from_str(&dispatch(
        &json!({"op": "scene", "snapshot": snapshot}).to_string(),
    ))
    .unwrap();
    answer["scene"]["routes"].as_array().unwrap().clone()
}

/// What the view stands for: every edge of the source with both ends resolved is either a route of the scene (its weights
/// counted) or lies inside one collapsed box. Returns (routes drawn, weight of the routes, edges hidden inside a box).
fn accounting(graph: &Value, snapshot: &Value) -> (usize, usize, usize) {
    let source: Graph = serde_json::from_value(graph.clone()).unwrap();
    let options: LayoutOptions = serde_json::from_value(snapshot["options"].clone()).unwrap();
    let view = arqlet_runtime::structured(&source, &options).unwrap();
    let parent: BTreeMap<&str, Option<&str>> = view
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n.parent_id.as_deref()))
        .collect();
    let collapsed: BTreeSet<&str> = snapshot["collapsedIds"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c.as_str().unwrap())
        .collect();
    // The outermost collapsed container above a node, or the node.
    let unit = |id: &str| {
        let mut shown = id;
        let mut at = Some(id);
        while let Some(x) = at {
            if collapsed.contains(x) {
                shown = x;
            }
            at = parent[x];
        }
        shown.to_string()
    };
    let mut inside = 0;
    let mut total = 0;
    for e in &source.edges {
        let Some(target) = e.target.as_deref() else {
            continue;
        };
        total += 1;
        let (a, b) = (unit(&e.source), unit(target));
        if a == b && collapsed.contains(a.as_str()) {
            inside += 1;
        }
    }
    let routes = scene_routes(snapshot);
    let weight: usize = routes
        .iter()
        .map(|r| {
            r["weight"].as_u64().unwrap_or(1) as usize
                + r["backWeight"].as_u64().unwrap_or(0) as usize
        })
        .sum();
    assert_eq!(weight + inside, total, "every edge is counted once");
    (routes.len(), weight, inside)
}

#[test]
fn a_dense_flat_level_is_divided_until_its_routes_fit_the_budget() {
    let graph = flat(120, 8, 7);
    let off = import(&graph, &level(200, false));
    let (routes_off, _, _) = accounting(&graph, &off);
    assert!(
        routes_off > 200,
        "the budget does not bind without the option: {routes_off}"
    );
    assert!(off["options"].get("communities").is_none());
    let on = import(&graph, &level(200, true));
    let (routes, weight, inside) = accounting(&graph, &on);
    assert!(routes <= 200, "{routes} routes");
    assert!(on["options"]["communities"].as_u64().unwrap() >= 2);
    assert!(on["collapsedIds"].as_array().unwrap().len() > 1);
    // Nothing is dropped: the weights of the routes and the edges inside the boxes are the source's resolved edges.
    assert_eq!(
        weight + inside,
        graph["edges"].as_array().unwrap().len() - 1
    );
    // The communities are containers of the view only: the source graph is the one imported.
    assert_eq!(
        on["sourceGraph"]["nodes"].as_array().map(Vec::len),
        Some(120)
    );
}

#[test]
fn without_the_option_or_where_the_level_fits_the_view_is_unchanged() {
    let graph = flat(60, 4, 3);
    // Option omitted from the serialized options when off.
    let off = import(&graph, &level(40, false));
    assert!(off["options"]["levelOfDetail"]
        .get("edgesBindCommunities")
        .is_none());
    // A budget the flat level fits already: the same view with or without it.
    let loose_off = import(&graph, &level(100_000, false));
    let loose_on = import(&graph, &level(100_000, true));
    for key in ["graph", "boxes", "routes", "collapsedIds"] {
        assert_eq!(loose_off[key], loose_on[key], "{key}");
    }
    // A choice of no division is stored as a threshold that divides nothing (the widest container), so that an import of a
    // changed graph with these options does not search again.
    assert_eq!(loose_on["options"]["communities"], json!(60));
    // Own communities are kept.
    let mut own = level(40, true);
    own["communities"] = json!(30);
    assert_eq!(import(&graph, &own)["options"]["communities"], json!(30));
}

#[test]
fn the_division_and_its_refinement_are_the_same_for_any_thread_count() {
    let graph = flat(80, 6, 11);
    let snapshot = import(&graph, &level(120, true));
    assert_eq!(snapshot, import(&graph, &level(120, true)));
    let refine = |threads: u32| -> Value {
        serde_json::from_str(&dispatch(
            &json!({"op": "refine", "snapshot": snapshot, "threads": threads,
                "expectedRevision": snapshot["revision"],
                "expectedLayoutVersion": snapshot["layoutVersion"].as_u64().unwrap_or(0)})
            .to_string(),
        ))
        .unwrap()
    };
    let (one, four) = (refine(1), refine(4));
    assert_eq!(one["ok"], json!(true), "{}", one["error"]);
    assert_eq!(one["snapshot"], four["snapshot"]);
}

/// Over random graphs: the routes never exceed those of the view without the option; every edge is counted; and when a
/// view is still over the budget, no threshold of `communities` gives one within it.
#[test]
fn random_graphs_fit_the_budget_whenever_a_division_can_and_lose_no_edge() {
    let mut rng = Rng(99);
    let mut fitted = 0;
    for case in 0..14 {
        let packages = 24 + rng.next(40);
        let degree = 2 + rng.next(6);
        let graph = flat(packages, degree, 1000 + case);
        let budget = 15 + rng.next(60);
        let off = import(&graph, &level(budget, false));
        let on = import(&graph, &level(budget, true));
        let (routes_off, _, _) = accounting(&graph, &off);
        let (routes, _, _) = accounting(&graph, &on);
        assert!(routes <= routes_off, "case {case}: {routes} > {routes_off}");
        if routes <= budget {
            fitted += 1;
            continue;
        }
        for t in 2..packages {
            let mut options = level(budget, false);
            options["communities"] = json!(t);
            let (routes_t, _, _) = accounting(&graph, &import(&graph, &options));
            assert!(
                routes_t > budget || routes_t >= routes,
                "case {case}: communities {t} gives {routes_t} routes within {budget}, the option {routes}"
            );
        }
    }
    assert!(
        fitted >= 5,
        "the generator is meant to be divisible: {fitted}"
    );
}

fn change(snapshot: &Value, mut request: Value) -> Value {
    request["snapshot"] = snapshot.clone();
    request["expectedRevision"] = snapshot["revision"].clone();
    request["expectedLayoutVersion"] = snapshot["layoutVersion"].clone();
    let answer: Value = serde_json::from_str(&dispatch(&request.to_string())).unwrap();
    assert_eq!(answer["ok"], json!(true), "{}", answer["error"]);
    answer["snapshot"].clone()
}

#[test]
fn with_the_option_off_or_without_edges_the_import_is_what_it_was() {
    let graph = flat(90, 6, 5);
    // The flag false is the flag absent, whole snapshot.
    let absent = import(&graph, &level(120, false));
    let mut explicit = level(120, false);
    explicit["levelOfDetail"]["edgesBindCommunities"] = json!(false);
    assert_eq!(absent, import(&graph, &explicit));
    // Only `nodes` set, with the flag on: nothing to bind, the same snapshot as with it off.
    let nodes_only = |bind: bool| {
        let mut lod = json!({"nodes": 30});
        if bind {
            lod["edgesBindCommunities"] = json!(true);
        }
        let mut snapshot = import(&graph, &json!({"levelOfDetail": lod, "liftEdges": true}));
        if let Some(lod) = snapshot["options"]["levelOfDetail"].as_object_mut() {
            lod.remove("edgesBindCommunities");
        }
        snapshot
    };
    assert_eq!(nodes_only(false), nodes_only(true));
    assert_eq!(nodes_only(true)["options"]["communities"], json!(30));
}

#[test]
fn nodes_and_edges_together_fit_both_budgets() {
    let graph = flat(120, 8, 21);
    let mut options = level(150, true);
    options["levelOfDetail"]["nodes"] = json!(60);
    let on = import(&graph, &options);
    let (routes, weight, inside) = accounting(&graph, &on);
    assert!(routes <= 150, "{routes} routes");
    assert!(on["graph"]["nodes"].as_array().unwrap().len() <= 60);
    assert_eq!(
        weight + inside,
        graph["edges"].as_array().unwrap().len() - 1
    );
}

/// Packages of directories of files, a flat top level, with cycles, a self-loop and parallel edges across the levels.
fn nested(packages: usize, seed: u64) -> Value {
    let mut rng = Rng(seed);
    let mut nodes = Vec::new();
    let mut files = Vec::new();
    for p in 0..packages {
        nodes.push(json!({"id": format!("p{p:03}"), "kind": "package", "label": format!("p{p}")}));
        for d in 0..2 {
            nodes.push(json!({"id": format!("p{p:03}d{d}"), "kind": "dir", "label": "d", "parentId": format!("p{p:03}")}));
            for f in 0..3 {
                let id = format!("p{p:03}d{d}f{f}");
                nodes.push(json!({"id": id, "kind": "file", "label": "f", "parentId": format!("p{p:03}d{d}")}));
                files.push((p, id));
            }
        }
    }
    let mut edges = Vec::new();
    for (i, (p, source)) in files.iter().enumerate() {
        for k in 0..4 {
            let other = if rng.next(100) < 75 {
                (p / 8 * 8 + rng.next(8)) * 6 + rng.next(6)
            } else {
                rng.next(files.len())
            } % files.len();
            edges.push(json!({"id": format!("e{i}-{k}"), "kind": "calls", "source": source, "target": files[other].1}));
        }
    }
    // A cycle across packages, a self-loop and a parallel pair.
    for (id, a, b) in [
        ("c1", 0, 7),
        ("c2", 7, 0),
        ("l", 3, 3),
        ("w1", 4, 9),
        ("w2", 4, 9),
    ] {
        edges.push(json!({"id": id, "kind": "calls", "source": files[a].1, "target": files[b].1}));
    }
    json!({"nodes": nodes, "edges": edges})
}

#[test]
fn a_nested_hierarchy_with_cycles_is_divided_and_loses_no_edge() {
    let graph = nested(72, 4);
    let off = import(&graph, &level(120, false));
    let on = import(&graph, &level(120, true));
    let (routes_off, _, _) = accounting(&graph, &off);
    let (routes, weight, inside) = accounting(&graph, &on);
    assert!(routes_off > 120, "{routes_off}");
    assert!(routes <= 120, "{routes}");
    assert_eq!(weight + inside, graph["edges"].as_array().unwrap().len());
    assert!(on["options"]["communities"].as_u64().unwrap() >= 2);
}

#[test]
fn a_bounded_import_measures_the_view_it_shows() {
    let graph = flat(120, 8, 13);
    // Fewer nodes than the graph has: the view is built of a selection, divided by its own partition.
    for limit in [30, 50, 80] {
        let run = |options: &Value| -> Value {
            let answer: Value = serde_json::from_str(&dispatch(
                &json!({"op": "import", "graph": graph, "limit": limit, "options": options})
                    .to_string(),
            ))
            .unwrap();
            assert_eq!(answer["ok"], json!(true), "{}", answer["error"]);
            answer["snapshot"].clone()
        };
        let off = run(&level(60, false));
        let on = run(&level(60, true));
        let drawn_off = scene_routes(&off).len();
        let drawn = scene_routes(&on).len();
        assert!(drawn <= drawn_off, "limit {limit}: {drawn} > {drawn_off}");
        // The routes the view draws are the edges of its graph: the budget holds where a division makes it hold.
        assert_eq!(drawn, on["graph"]["edges"].as_array().unwrap().len());
        // The choice is the best of the candidates, each measured on the view it makes: the undivided one and the thresholds
        // from just under the widest container, halved (a selection of the limit is divided by its own partition, so the
        // budget may hold for none of them).
        let mut best = drawn_off;
        let mut t = 119;
        loop {
            let mut options = level(60, false);
            options["communities"] = json!(t);
            best = best.min(scene_routes(&run(&options)).len());
            if drawn <= 60 && best <= 60 || t <= 2 {
                break;
            }
            t = (t / 2).max(2);
        }
        assert!(
            drawn <= best,
            "limit {limit}: {drawn} routes, a candidate gives {best}"
        );
    }
}

#[test]
fn a_toggle_a_patch_and_a_new_import_keep_the_threshold() {
    let graph = flat(120, 8, 7);
    let on = import(&graph, &level(200, true));
    let threshold = on["options"]["communities"].clone();
    assert!(threshold.as_u64().unwrap() >= 2);
    let community = on["graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["kind"] == "community")
        .expect("a community")["id"]
        .clone();
    let opened = change(&on, json!({"op": "toggle", "nodeId": community}));
    assert_eq!(opened["options"]["communities"], threshold);
    let patched = change(
        &opened,
        json!({"op": "patch", "patch": {
            "nodes": [{"id": "pnew", "kind": "package", "label": "new"}],
            "edges": [{"id": "enew", "kind": "calls", "source": "pnew", "target": "p001"}]}}),
    );
    assert_eq!(patched["options"]["communities"], threshold);
    // An import of the changed graph with the snapshot's options divides with the same threshold and does not search again.
    let mut changed = graph.clone();
    changed["nodes"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": "pnew", "kind": "package", "label": "new"}));
    let again = import(&changed, &patched["options"]);
    assert_eq!(again["options"]["communities"], threshold);
    // The same for a view that fit without a division: its threshold divides nothing and stays.
    let fit = import(&graph, &level(100_000, true));
    let stored = fit["options"]["communities"].clone();
    assert!(stored.as_u64().unwrap() >= 3);
    assert_eq!(
        import(&changed, &fit["options"])["options"]["communities"],
        stored
    );
}

#[test]
fn a_view_over_a_shared_source_answers_what_a_session_answers() {
    use arqlet_runtime::shared_views::SharedViewStore;
    let graph = flat(100, 6, 17);
    for limit in [40u64, 500] {
        let options = level(90, true);
        let store = SharedViewStore::default();
        let opened: Value =
            serde_json::from_str(&store.open_source(&json!({"graph": graph}).to_string())).unwrap();
        let source = opened["source"].as_u64().unwrap();
        let view: Value = serde_json::from_str(&store.open_view(
            source,
            &json!({"limit": limit, "options": options}).to_string(),
        ))
        .unwrap();
        assert_eq!(view["ok"], json!(true), "{view}");
        let mut session = arqlet_runtime::engine_session::EngineSession::new();
        let imported: Value = serde_json::from_str(
            &session.run(
                &json!({"op": "import", "graph": graph, "limit": limit, "options": options})
                    .to_string(),
            ),
        )
        .unwrap();
        assert_eq!(imported["ok"], json!(true), "{imported}");
        let strip = |mut v: Value| {
            for key in ["sourceRevision", "caughtUp", "view", "viewKey"] {
                v.as_object_mut().unwrap().remove(key);
            }
            v
        };
        assert_eq!(
            strip(view.clone()),
            strip(imported.clone()),
            "limit {limit}"
        );
        if limit >= 500 {
            let scene: Value =
                serde_json::from_str(&session.run(&json!({"op": "scene"}).to_string())).unwrap();
            let routes = scene["scene"]["routes"].as_array().unwrap().len();
            assert!(routes <= 90, "{routes} routes");
        }
        let first = imported["snapshot"]["collapsedIds"][0].clone();
        for step in [
            json!({"op": "scene"}),
            json!({"op": "toggle", "nodeId": first}),
        ] {
            let a: Value = serde_json::from_str(
                &store.view_run(view["view"].as_u64().unwrap(), &step.to_string()),
            )
            .unwrap();
            let b: Value = serde_json::from_str(&session.run(&step.to_string())).unwrap();
            assert_eq!(strip(a), strip(b), "limit {limit}, step {step}");
        }
    }
}
