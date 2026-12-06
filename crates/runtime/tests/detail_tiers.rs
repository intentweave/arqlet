//! Provisional (#460, step 2): the detail tiers of `levelOfDetail.detail`. The tier `auto` coarsens a view until the
//! estimated layout time (`arqlet_model::detail::estimate_us`, from boxes and routes) is within the target; `full` keeps the
//! view and reports the estimate. Every edge stays accounted for, and the options off change nothing.
use arqlet_model::{detail, Graph, LayoutOptions};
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

fn options(detail: Option<&str>, target_ms: Option<u64>) -> Value {
    let mut level = json!({});
    if let Some(d) = detail {
        level["detail"] = json!(d);
    }
    if let Some(t) = target_ms {
        level["detailTargetMs"] = json!(t);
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

/// Returns (routes drawn, weight of the routes, edges hidden inside a box) and checks that every resolved edge of the source
/// is a weight of a route, inside a box or a stub of a hub reference.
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
    let (mut inside, mut total) = (0, 0);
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
    // The edges drawn as stubs to a hub are reachable (named, listed) and keep their logical direction: the stub sits at the end
    // that is not the hub, outgoing when the edge runs from it. The view's graph no longer holds them; the source does (the
    // aggregate stands under the id of one of its edges), and `aggregateWeights` says what the aggregate stands for.
    let by_id: BTreeMap<&str, &arqlet_model::Edge> =
        source.edges.iter().map(|e| (e.id.as_str(), e)).collect();
    let mut stubs = 0;
    for stub in snapshot["hubRefs"].as_array().into_iter().flatten() {
        let id = stub["edge"].as_str().unwrap();
        let edge = by_id
            .get(id)
            .expect("the stub's edge is an edge of the source");
        let (node, hub) = (
            stub["node"].as_str().unwrap(),
            stub["hub"].as_str().unwrap(),
        );
        let (a, b) = (unit(&edge.source), unit(edge.target.as_deref().unwrap()));
        if stub["outgoing"] == json!(true) {
            assert_eq!((a.as_str(), b.as_str()), (node, hub), "{stub}");
        } else {
            assert_eq!((a.as_str(), b.as_str()), (hub, node), "{stub}");
        }
        stubs += match snapshot["options"]["aggregateWeights"].get(id) {
            Some(w) => (w["forward"].as_u64().unwrap() + w["backward"].as_u64().unwrap()) as usize,
            None => 1,
        };
    }
    assert_eq!(weight + inside + stubs, total, "every edge is counted once");
    (routes.len(), weight, inside)
}

fn within(snapshot: &Value) -> bool {
    snapshot["detail"]["withinTarget"] == json!(true)
}

#[test]
fn auto_brings_a_dense_view_under_the_target_and_counts_every_edge() {
    let graph = flat(150, 14, 3);
    let snapshot = import(&graph, &options(Some("auto"), None));
    let d = &snapshot["detail"];
    assert_eq!(d["tier"], json!("auto"));
    assert_eq!(d["targetMs"], json!(250));
    assert!(d["estimateMs"].as_u64().unwrap() <= 250, "{d}");
    assert!(within(&snapshot));
    assert_eq!(d["simplified"], json!(true));
    assert!(d["communities"].as_u64().unwrap() >= 2, "{d}");
    // 150 packages with 14 links each, a twin pair and a self-loop; the unresolved edge is not counted.
    assert_eq!(d["sourceEdges"], json!(150 * 14 + 3));
    assert_eq!(d["warnSlowMs"], json!(5000));
    assert_eq!(d["warnMinutesMs"], json!(60000));
    assert!(d.get("warning").is_none());
    let (routes, _, inside) = accounting(&graph, &snapshot);
    assert_eq!(routes + d["hubRefs"].as_u64().unwrap() as usize, routes);
    assert_eq!(d["drawnRoutes"].as_u64().unwrap() as usize, routes);
    assert_eq!(snapshot["routes"].as_array().unwrap().len(), routes);
    assert!(inside > 0);
    // The estimate is the model's own function of the view's boxes and routes.
    let boxes = d["boxes"].as_u64().unwrap();
    assert_eq!(
        d["estimateMs"].as_u64().unwrap(),
        detail::estimate_us(boxes, routes as u64).div_ceil(1000)
    );
    // The target is configurable: a looser one keeps more of the view.
    let loose = import(&graph, &options(Some("auto"), Some(2000)));
    assert_eq!(loose["detail"]["targetMs"], json!(2000));
    assert!(within(&loose));
    assert!(
        loose["detail"]["drawnRoutes"].as_u64().unwrap() >= d["drawnRoutes"].as_u64().unwrap(),
        "a looser target does not draw fewer routes"
    );
}

#[test]
fn a_view_within_the_target_is_not_simplified() {
    let graph = flat(24, 2, 5);
    let snapshot = import(&graph, &options(Some("auto"), None));
    let d = &snapshot["detail"];
    assert!(within(&snapshot));
    assert_eq!(d["communities"], json!(0), "{d}");
    assert_eq!(d["hubRefs"], json!(0));
    assert_eq!(d["boxes"], json!(24));
    // The twin edges merge into one route; the self-loop is inside nothing and still drawn.
    accounting(&graph, &snapshot);
}

#[test]
fn full_keeps_the_view_and_reports_the_estimate() {
    let graph = flat(40, 3, 9);
    let full = import(&graph, &options(Some("full"), None));
    let d = &full["detail"];
    assert_eq!(d["tier"], json!("full"));
    assert_eq!(d["simplified"], json!(false));
    assert_eq!(d["hubRefs"], json!(0));
    assert_eq!(d["communities"], json!(0));
    let off = import(&graph, &options(None, None));
    assert!(off.get("detail").is_none(), "no option, no report");
    // The same snapshot otherwise (the report and the option itself are the differences).
    let mut a = full.clone();
    a.as_object_mut().unwrap().remove("detail");
    a["options"]["levelOfDetail"]
        .as_object_mut()
        .unwrap()
        .remove("detail");
    assert_eq!(a, off);
}

#[test]
fn full_warns_where_the_estimate_calls_for_it() {
    // The warning is a function of the estimate alone.
    let report = |boxes, routes| {
        detail::DetailReport::new(detail::DetailTier::Full, 250, boxes, routes, routes).warning
    };
    assert_eq!(report(100, 500), None);
    assert_eq!(report(100, 8_000), Some(detail::DetailWarning::Slow));
    assert_eq!(report(2_592, 21_902), Some(detail::DetailWarning::Minutes));
}

#[test]
fn the_options_off_leave_the_snapshot_without_a_trace() {
    let graph = flat(60, 4, 2);
    let off = import(
        &graph,
        &json!({"levelOfDetail": {"edges": 80}, "liftEdges": true}),
    );
    assert!(off.get("detail").is_none());
    let text = off["options"].to_string();
    assert!(!text.contains("detail"), "{text}");
}

#[test]
fn the_choice_and_its_refinement_are_the_same_for_any_thread_count() {
    let graph = flat(90, 8, 11);
    let snapshot = import(&graph, &options(Some("auto"), None));
    assert_eq!(snapshot, import(&graph, &options(Some("auto"), None)));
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
    // Edits keep the report of the first view.
    assert_eq!(one["snapshot"]["detail"], snapshot["detail"]);
}

fn change(snapshot: &Value, mut request: Value) -> Value {
    request["snapshot"] = snapshot.clone();
    request["expectedRevision"] = snapshot["revision"].clone();
    request["expectedLayoutVersion"] = snapshot["layoutVersion"].clone();
    let answer: Value = serde_json::from_str(&dispatch(&request.to_string())).unwrap();
    assert_eq!(answer["ok"], json!(true), "{}", answer["error"]);
    answer
}

#[test]
fn a_patch_in_a_tiered_view_declines_the_local_path_and_keeps_the_choice() {
    let graph = flat(120, 10, 4);
    let mut opts = options(Some("auto"), None);
    opts["localPatch"] = json!(true);
    let snapshot = import(&graph, &opts);
    assert!(within(&snapshot));
    let patch = json!({"op": "patch", "patch": {"edges": [
        {"id": "extra", "kind": "calls", "source": "p010", "target": "p090"}]}});
    let answer = change(&snapshot, patch);
    let text = answer.to_string();
    assert!(
        !text.contains("Local patch: continued") && !text.contains("local patch applied"),
        "{text}"
    );
    // The partition the import chose is the one the patched view keeps.
    assert_eq!(
        answer["snapshot"]["options"]["communities"],
        snapshot["options"]["communities"]
    );
}

/// Over random flat graphs and targets: the tier is within the target whenever some threshold of `communities` gives a view
/// that is (the oracle measures each by importing with it and the tier `full`), it never does worse than the view without
/// division, and no edge is lost.
#[test]
fn random_graphs_fit_the_target_whenever_a_division_can_and_lose_no_edge() {
    let mut rng = Rng(77);
    let (mut fitted, mut divided) = (0, 0);
    for case in 0..12 {
        let packages = 30 + rng.next(50);
        let degree = 3 + rng.next(9);
        let target = [15u64, 40, 120, 250][rng.next(4)];
        let graph = flat(packages, degree, 500 + case);
        let auto = import(&graph, &options(Some("auto"), Some(target)));
        let d = &auto["detail"];
        assert_eq!(d["targetMs"], json!(target));
        let estimate_us = detail::estimate_us(
            d["boxes"].as_u64().unwrap(),
            d["drawnRoutes"].as_u64().unwrap(),
        );
        assert_eq!(d["withinTarget"], json!(estimate_us <= target * 1000));
        assert_eq!(
            auto["hubRefs"].as_array().map_or(0, |h| h.len()) as u64,
            d["hubRefs"].as_u64().unwrap()
        );
        accounting(&graph, &auto);
        if within(&auto) {
            fitted += 1;
            divided += (d["communities"].as_u64().unwrap() > 0) as usize;
            continue;
        }
        // Over the target: no division fits either (hub references only come after them).
        for t in std::iter::once(0).chain(2..packages) {
            let mut opts = options(Some("full"), None);
            if t > 0 {
                opts["communities"] = json!(t);
            }
            let full = import(&graph, &opts);
            assert!(
                !within_ms(&full, target),
                "case {case}: communities {t} fits {target} ms, the tier does not"
            );
        }
    }
    assert!(
        fitted >= 6,
        "the generator is meant to be divisible: {fitted}"
    );
    assert!(divided >= 1, "some case needs a division: {divided}");
}

fn within_ms(snapshot: &Value, target: u64) -> bool {
    snapshot["detail"]["estimateMs"].as_u64().unwrap() <= target
}

#[test]
fn a_bounded_import_reports_the_view_it_shows() {
    let graph = flat(200, 12, 8);
    let answer: Value = serde_json::from_str(&dispatch(
        &json!({"op": "import", "graph": graph, "limit": 60, "options": options(Some("auto"), None)})
            .to_string(),
    ))
    .unwrap();
    assert_eq!(answer["ok"], json!(true), "{}", answer["error"]);
    let d = &answer["snapshot"]["detail"];
    assert!(d["boxes"].as_u64().unwrap() <= 60 + 1, "{d}");
    assert!(d["estimateMs"].as_u64().unwrap() <= 250);
}

fn nested(packages: usize, files: usize) -> Value {
    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    for p in 0..packages {
        nodes.push(json!({"id": format!("p{p}"), "kind": "package", "label": format!("p{p}")}));
        for f in 0..files {
            nodes.push(json!({"id": format!("p{p}f{f}"), "kind": "file", "label": "f", "parentId": format!("p{p}")}));
        }
    }
    for p in 0..packages {
        for f in 0..files {
            let q = (p + 1) % packages;
            // A parallel pair and a loop on each file, one edge across packages.
            for k in 0..2 {
                edges.push(json!({"id": format!("a{p}-{f}-{k}"), "kind": "calls", "source": format!("p{p}f{f}"), "target": format!("p{q}f{f}")}));
            }
            edges.push(json!({"id": format!("l{p}-{f}"), "kind": "calls", "source": format!("p{p}f{f}"), "target": format!("p{p}f{f}")}));
        }
    }
    json!({"nodes": nodes, "edges": edges})
}

#[test]
fn simplified_says_only_what_the_tier_added() {
    // Parallel edges merge into one route in a lifted view; that is not the tier's doing.
    let graph = nested(4, 3);
    for tier in ["full", "auto"] {
        let snapshot = import(&graph, &options(Some(tier), None));
        let d = &snapshot["detail"];
        assert!(within(&snapshot), "{tier}: {d}");
        assert!(
            d["drawnRoutes"].as_u64().unwrap() < d["sourceEdges"].as_u64().unwrap(),
            "{tier}: parallel edges merge: {d}"
        );
        assert_eq!(d["simplified"], json!(false), "{tier}: {d}");
        accounting(&graph, &snapshot);
        // The options' own depth, kinds and communities are theirs.
        for own in [json!({"depth": 0}), json!({"kinds": ["package"]})] {
            let mut opts = options(Some(tier), None);
            for (k, v) in own.as_object().unwrap() {
                opts["levelOfDetail"][k] = v.clone();
            }
            let snapshot = import(&graph, &opts);
            assert!(!snapshot["collapsedIds"].as_array().unwrap().is_empty());
            assert_eq!(
                snapshot["detail"]["simplified"],
                json!(false),
                "{tier} {own}"
            );
        }
    }
    let flat_graph = flat(150, 14, 3);
    let mut own = options(Some("auto"), None);
    own["communities"] = json!(30);
    let snapshot = import(&flat_graph, &own);
    assert!(snapshot["detail"]["communities"].as_u64().unwrap() > 0);
    assert_eq!(snapshot["detail"]["simplified"], json!(false));
    // A division the tier chose is its own.
    let dense = import(&flat(150, 14, 3), &options(Some("auto"), None));
    assert_eq!(dense["detail"]["simplified"], json!(true));
}

#[test]
fn a_huge_target_ends_and_keeps_the_whole_view() {
    let graph = flat(40, 3, 9);
    for target in [u64::MAX, u64::MAX / 1000, 1u64 << 60] {
        let snapshot = import(&graph, &options(Some("auto"), Some(target)));
        let d = &snapshot["detail"];
        assert!(within(&snapshot), "{d}");
        assert_eq!(d["targetMs"], json!(target));
        assert_eq!(d["communities"], json!(0));
        assert_eq!(d["simplified"], json!(false));
    }
}

#[test]
fn the_tiers_choice_is_kept_beside_the_options_own_and_decided_again_for_a_new_target() {
    let graph = flat(150, 14, 3);
    let mut opts = options(Some("auto"), None);
    opts["levelOfDetail"]["edges"] = json!(5000);
    let snapshot = import(&graph, &opts);
    let level = &snapshot["options"]["levelOfDetail"];
    // The derived budget is not stored; the user's is; the tier's division is recorded as its own.
    assert_eq!(level["edges"], json!(5000));
    assert!(level.get("nodes").is_none(), "{level}");
    let chosen = &level["detailChosen"];
    assert_eq!(chosen["communities"], snapshot["options"]["communities"]);
    // The same options again give the same choice (a re-import keeps it by deciding it again).
    let same = import(&graph, &snapshot["options"]);
    assert_eq!(same["detail"], snapshot["detail"]);
    assert_eq!(
        same["options"]["communities"],
        snapshot["options"]["communities"]
    );
    assert_eq!(
        same["options"]["levelOfDetail"],
        snapshot["options"]["levelOfDetail"]
    );
    assert_eq!(same["options"]["hubRefs"], snapshot["options"]["hubRefs"]);
    // A looser target in those options is honoured: the earlier division is not mistaken for the user's.
    let mut loose = snapshot["options"].clone();
    loose["levelOfDetail"]["detailTargetMs"] = json!(5000);
    let again = import(&graph, &loose);
    assert_eq!(again["detail"]["targetMs"], json!(5000));
    assert!(
        again["detail"]["drawnRoutes"].as_u64().unwrap()
            >= snapshot["detail"]["drawnRoutes"].as_u64().unwrap()
    );
    assert!(within(&again));
    // Edits keep the options, the choice and the report; a restore of the first view does too.
    let community = snapshot["graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["kind"] == "community")
        .expect("a community")["id"]
        .clone();
    let intent: Value = serde_json::from_str(&dispatch(
        &json!({"op": "intent", "snapshot": snapshot}).to_string(),
    ))
    .unwrap();
    let opened =
        change(&snapshot, json!({"op": "toggle", "nodeId": community}))["snapshot"].clone();
    assert_eq!(
        opened["options"]["levelOfDetail"],
        snapshot["options"]["levelOfDetail"]
    );
    assert_eq!(
        opened["options"]["communities"],
        snapshot["options"]["communities"]
    );
    assert_eq!(opened["detail"], snapshot["detail"]);
    let restored = change(
        &opened,
        json!({"op": "restore", "intent": intent["intent"]}),
    )["snapshot"]
        .clone();
    assert_eq!(
        restored["options"]["levelOfDetail"],
        snapshot["options"]["levelOfDetail"]
    );
    assert_eq!(
        restored["options"]["communities"],
        snapshot["options"]["communities"]
    );
    assert_eq!(restored["detail"], snapshot["detail"]);
    assert_eq!(restored["collapsedIds"], snapshot["collapsedIds"]);
}

#[test]
fn a_view_over_a_shared_source_answers_what_a_session_answers() {
    use arqlet_runtime::shared_views::SharedViewStore;
    let graph = flat(100, 8, 17);
    for limit in [40u64, 500] {
        let options = options(Some("auto"), Some(120));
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
        // A session's answer has no snapshot: the report is a field of the answer itself.
        assert!(imported["detail"].is_object(), "limit {limit}");
        assert_eq!(imported["detail"]["tier"], json!("auto"));
    }
}

#[test]
fn explicit_communities_hub_references_and_the_bind_option_are_the_options_own() {
    let graph = flat(150, 14, 3);
    // Own communities: no search over thresholds; the choice recorded is not the tier's.
    let mut own = options(Some("auto"), None);
    own["communities"] = json!(30);
    let snapshot = import(&graph, &own);
    assert_eq!(snapshot["options"]["communities"], json!(30));
    assert!(snapshot["options"]["levelOfDetail"]
        .get("detailChosen")
        .is_none_or(|c| c.get("communities").is_none()));
    accounting(&graph, &snapshot);
    // Own hub references count in the cost: the stubs are not routes.
    let mut hubs = options(Some("auto"), None);
    hubs["hubRefs"] = json!(20);
    let snapshot = import(&graph, &hubs);
    let d = &snapshot["detail"];
    let stubs = snapshot["hubRefs"].as_array().map_or(0, |h| h.len());
    assert!(stubs > 0);
    assert_eq!(d["hubRefs"].as_u64().unwrap() as usize, stubs);
    assert_eq!(
        snapshot["routes"].as_array().unwrap().len(),
        d["drawnRoutes"].as_u64().unwrap() as usize
    );
    assert_eq!(snapshot["options"]["hubRefs"], json!(20));
    accounting(&graph, &snapshot);
    // `edgesBindCommunities` is not used with `auto`.
    let mut bind = options(Some("auto"), None);
    bind["levelOfDetail"]["edges"] = json!(60);
    let without = import(&graph, &bind);
    bind["levelOfDetail"]["edgesBindCommunities"] = json!(true);
    let mut with = import(&graph, &bind);
    with["options"]["levelOfDetail"]
        .as_object_mut()
        .unwrap()
        .remove("edgesBindCommunities");
    assert_eq!(with, without);
}

#[test]
fn hub_stubs_the_tier_adds_are_reachable_and_in_logical_direction() {
    // A target no division can meet: the edges of the hubs are stubs.
    let graph = flat(150, 14, 3);
    let mut found = 0;
    for target in [2u64, 4, 8, 16] {
        let snapshot = import(&graph, &options(Some("auto"), Some(target)));
        let d = &snapshot["detail"];
        accounting(&graph, &snapshot);
        if d["hubRefs"].as_u64().unwrap() > 0 {
            found += 1;
            assert_eq!(d["simplified"], json!(true));
            assert!(snapshot["options"]["levelOfDetail"]["detailChosen"]["hubRefs"].is_u64());
            assert_eq!(
                snapshot["hubRefs"].as_array().unwrap().len() as u64,
                d["hubRefs"].as_u64().unwrap()
            );
        }
    }
    assert!(found >= 1, "some target needs hub references");
}

#[test]
fn source_edges_count_the_selection_of_a_bounded_import() {
    let graph = flat(200, 12, 8);
    let total = 200 * 12 + 3;
    let answer: Value = serde_json::from_str(&dispatch(
        &json!({"op": "import", "graph": graph, "limit": 60, "options": options(Some("full"), None)})
            .to_string(),
    ))
    .unwrap();
    assert_eq!(answer["ok"], json!(true), "{}", answer["error"]);
    let snapshot = &answer["snapshot"];
    assert!(snapshot["sourceBounded"].is_u64(), "the import is bounded");
    let selected = snapshot["sourceGraph"]["edges"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| !e["target"].is_null())
        .count();
    let d = &snapshot["detail"];
    assert_eq!(d["sourceEdges"].as_u64().unwrap() as usize, selected);
    assert!((selected as usize) < total);
}
