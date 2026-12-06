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
    assert!(loose_on["options"].get("communities").is_none());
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
