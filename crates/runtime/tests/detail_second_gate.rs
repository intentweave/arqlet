//! Provisional (#481, step 3 of #460): the second detail gate, `levelOfDetail.detailSecondGate`. After the ordering the layout
//! counts the crossings X and the boxes B and estimates `2.8 us * X + 0.37 ms * B` (`detail::second_estimate_us`), before the
//! plan and the channel growth. Over the target it warns (`warn`) or, with the tier `auto`, stops and prepares the view again
//! with a tighter target (`simplify`). Off by default: the options without it change nothing. The decision depends on counts
//! alone, so the answers are the same on every run.
use arqlet_model::detail;
use arqlet_runtime::dispatch;
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};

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

/// `packages` flat nodes in tight groups of eight (`degree` links each, most inside the group), a few edges across.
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
    // A self-loop, a parallel edge and an unresolved edge: none is an edge case to add later.
    edges.push(json!({"id": "loop", "kind": "calls", "source": "p000", "target": "p000"}));
    edges.push(json!({"id": "twin", "kind": "calls", "source": "p001", "target": "p002"}));
    edges.push(json!({"id": "twin2", "kind": "calls", "source": "p001", "target": "p002"}));
    edges.push(json!({"id": "loose", "kind": "calls", "source": "p003", "target": null}));
    json!({"nodes": nodes, "edges": edges})
}

fn options(tier: &str, target_ms: u64, gate: Option<&str>) -> Value {
    let mut level = json!({"detail": tier, "detailTargetMs": target_ms});
    if let Some(gate) = gate {
        level["detailSecondGate"] = json!(gate);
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

/// The drawing of a snapshot: what the gate must not change where it only warns.
fn drawing(snapshot: &Value) -> Value {
    json!({"graph": snapshot["graph"], "boxes": snapshot["boxes"], "routes": snapshot["routes"]})
}

fn second(snapshot: &Value) -> &Value {
    &snapshot["detail"]["second"]
}

fn notes(snapshot: &Value) -> Vec<String> {
    snapshot["layoutDiagnostics"]
        .as_array()
        .map(|d| {
            d.iter()
                .filter_map(|n| n.as_str())
                .filter(|n| n.starts_with("Detail second gate:"))
                .map(String::from)
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn off_it_leaves_no_trace_and_the_default_answer_is_unchanged() {
    let graph = flat(300, 3, 11);
    let plain = import(&graph, &json!({"liftEdges": true}));
    assert!(plain.get("detail").is_none_or(Value::is_null));
    let tier = import(&graph, &options("auto", 250, None));
    assert!(
        second(&tier).is_null(),
        "no second report without the option"
    );
    assert!(
        !tier["options"].to_string().contains("detailSecondGate"),
        "the option is omitted when off"
    );
    assert!(notes(&tier).is_empty());
    // The same options give the same bytes.
    assert_eq!(
        tier.to_string(),
        import(&graph, &options("auto", 250, None)).to_string()
    );
}

#[test]
fn warn_reports_the_counts_and_keeps_the_drawing() {
    let graph = flat(1200, 2, 11);
    let off = import(&graph, &options("auto", 105, None));
    let warned = import(&graph, &options("auto", 105, Some("warn")));
    assert_eq!(drawing(&off), drawing(&warned), "warn only reports");
    let s = second(&warned);
    let (crossings, boxes) = (
        s["crossings"].as_u64().unwrap(),
        s["boxes"].as_u64().unwrap(),
    );
    assert!(crossings > 0 && boxes > 0);
    let us = detail::second_estimate_us(crossings, boxes);
    assert_eq!(s["estimateMs"], json!(us.div_ceil(1000)));
    assert_eq!(s["firstEstimateMs"], warned["detail"]["estimateMs"]);
    let first_us = detail::estimate_us(
        warned["detail"]["boxes"].as_u64().unwrap(),
        warned["detail"]["drawnRoutes"].as_u64().unwrap(),
    );
    assert_eq!(s["underPredicted"], json!(us > first_us));
    // This view is within the first gate's target and over the second's: the first estimate was too low.
    assert!(warned["detail"]["withinTarget"] == json!(true));
    assert_eq!(s["action"], json!("warned"));
    assert!(us > 105_000, "{us}");
    assert_eq!(notes(&warned).len(), 1, "{:?}", notes(&warned));
    assert!(notes(&warned)[0].contains("over the target of 105 ms"));
    // A target above the second estimate: within, and no note.
    let within = import(&graph, &options("auto", 400, Some("warn")));
    assert_eq!(second(&within)["action"], json!("within"));
    assert!(notes(&within).is_empty());
}

#[test]
fn simplify_prepares_the_view_again_with_a_tighter_target_and_records_the_users() {
    let graph = flat(1200, 2, 11);
    let warned = import(&graph, &options("auto", 105, Some("warn")));
    let simple = import(&graph, &options("auto", 105, Some("simplify")));
    let s = second(&simple);
    assert_eq!(s["action"], json!("simplified"), "{s}");
    // What the gate stopped at is the warned view's figure, and the new view is within the target by the second estimate.
    assert_eq!(s["stoppedEstimateMs"], second(&warned)["estimateMs"]);
    assert_eq!(s["stoppedCrossings"], second(&warned)["crossings"]);
    assert!(s["stoppedEstimateMs"].as_u64().unwrap() > 105);
    let us = detail::second_estimate_us(
        s["crossings"].as_u64().unwrap(),
        s["boxes"].as_u64().unwrap(),
    );
    assert!(us <= 105_000, "{us}");
    assert!(
        simple["detail"]["drawnRoutes"].as_u64() < warned["detail"]["drawnRoutes"].as_u64(),
        "a simpler view: {} routes against {}",
        simple["detail"]["drawnRoutes"],
        warned["detail"]["drawnRoutes"]
    );
    // The snapshot records the user's target and gate, not the tightened ones.
    assert_eq!(simple["detail"]["targetMs"], json!(105));
    let level = &simple["options"]["levelOfDetail"];
    assert_eq!(level["detailTargetMs"], json!(105));
    assert_eq!(level["detailSecondGate"], json!("simplify"));
    assert!(notes(&simple).is_empty(), "{:?}", notes(&simple));
    // Deterministic: the same counts, the same decision, the same bytes.
    assert_eq!(
        simple.to_string(),
        import(&graph, &options("auto", 105, Some("simplify"))).to_string()
    );
}

#[test]
fn simplify_that_cannot_get_within_the_target_warns_and_says_what_it_tried() {
    // 900 packages: the simpler view is still over 105 ms by the second estimate.
    let graph = flat(900, 2, 11);
    let simple = import(&graph, &options("auto", 105, Some("simplify")));
    let s = second(&simple);
    assert_eq!(s["action"], json!("warned"), "{s}");
    assert!(s["stoppedEstimateMs"].as_u64().unwrap() > 105);
    assert!(s["estimateMs"].as_u64().unwrap() > 105);
    let all = notes(&simple);
    assert_eq!(all.len(), 1, "{all:?}");
    assert!(all[0].contains("a simpler view was tried"), "{}", all[0]);
}

#[test]
fn the_tier_full_only_warns_whatever_the_gate_asks() {
    let graph = flat(1200, 2, 11);
    let warn = import(&graph, &options("full", 105, Some("warn")));
    let simplify = import(&graph, &options("full", 105, Some("simplify")));
    assert_eq!(
        drawing(&warn),
        drawing(&simplify),
        "full detail is never coarsened"
    );
    assert_eq!(second(&warn), second(&simplify));
    assert!(second(&simplify)["stoppedEstimateMs"].is_null());
}

#[test]
fn a_gate_without_a_tier_is_ignored() {
    let graph = flat(300, 3, 11);
    let level = json!({"levelOfDetail": {"detailSecondGate": "warn"}, "liftEdges": true});
    let snapshot = import(&graph, &level);
    assert!(second(&snapshot).is_null());
    assert!(notes(&snapshot).is_empty());
}

fn ok(answer: Value) -> Value {
    assert_eq!(answer["ok"], json!(true), "{}", answer["error"]);
    answer
}

/// `flat` with the first eight packages inside a container, so that a toggle has something to fold.
fn with_container(packages: usize) -> Value {
    let mut graph = flat(packages, 2, 11);
    for node in graph["nodes"].as_array_mut().unwrap().iter_mut().take(8) {
        node["parentId"] = json!("box");
    }
    graph["nodes"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": "box", "kind": "package", "label": "box"}));
    graph
}

#[test]
fn simplify_stops_only_the_first_layout_of_an_import_not_a_toggle_an_add_or_a_deferred_layout() {
    let graph = with_container(1200);
    let opts = options("auto", 105, Some("simplify"));
    let mut s = EngineSession::new();
    ok(s.run_value(
        &json!({"op": "import", "graph": graph, "limit": 10000, "options": opts, "scene": false}),
    ));
    let first = ok(s.run_value(&json!({"op": "export"})))["snapshot"].clone();
    // The import itself is prepared again: the gate is live where it is meant to be.
    assert!(
        !second(&first)["stoppedEstimateMs"].is_null(),
        "{} {}",
        first["detail"],
        first["layoutDiagnostics"]
    );
    assert!(!first["options"].to_string().contains("secondGateStop"));
    // A toggle, an add and a full recompute that have no earlier drawing never come back as the gate's error.
    for request in [
        json!({"op": "toggle", "nodeId": "box"}),
        json!({"op": "toggle", "nodeId": "box"}),
        json!({"op": "patch", "patch": {"nodes": [{"id": "added", "kind": "package", "label": "added"}],
            "edges": [{"id": "ae", "kind": "calls", "source": "added", "target": "p100"}]}}),
    ] {
        let answer = s.run_value(&request);
        // A toggle may be refused for its own reasons (the tier folded that container); never with the gate's error.
        let error = answer["error"].as_str().unwrap_or_default();
        assert!(!error.contains("second gate"), "{request}: {error}");
        if request["op"] == "patch" {
            assert_eq!(answer["ok"], json!(true), "{request}: {error}");
        }
    }
    // A deferred import: the layout is made by the first request that needs the drawing, with the same gate.
    let mut deferred = EngineSession::new();
    ok(deferred.run_value(&json!({"op": "layoutMode", "mode": "onDemand"})));
    ok(deferred.run_value(
        &json!({"op": "import", "graph": graph, "limit": 10000, "options": opts, "scene": false}),
    ));
    ok(deferred.run_value(&json!({"op": "scene"})));
    let toggled = deferred.run_value(&json!({"op": "toggle", "nodeId": "box"}));
    assert!(!toggled["error"]
        .as_str()
        .unwrap_or_default()
        .contains("second gate"));
}

#[test]
fn the_second_report_and_its_refinement_are_the_same_for_any_thread_count() {
    let graph = flat(300, 3, 11);
    for gate in ["warn", "simplify"] {
        let snapshot = import(&graph, &options("auto", 40, Some(gate)));
        assert!(second(&snapshot).is_object(), "{gate}");
        assert_eq!(snapshot, import(&graph, &options("auto", 40, Some(gate))));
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
        assert_eq!(one["snapshot"], four["snapshot"], "{gate}");
        assert_eq!(
            second(&one["snapshot"]),
            second(&snapshot),
            "{gate}: the report survives the refinement"
        );
    }
}
