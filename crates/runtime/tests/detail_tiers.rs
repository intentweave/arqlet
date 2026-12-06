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
/// is a weight of a route or inside a box (a view without hub references).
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
    if snapshot["hubRefs"].as_array().is_none_or(|h| h.is_empty()) {
        assert_eq!(weight + inside, total, "every edge is counted once");
    }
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
