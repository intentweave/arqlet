//! #1150 (provisional): rows belong to a named compartment, and a request folds or unfolds it. A folded compartment shows
//! one header row in place of its rows, the box gets smaller, and a port bound to a row of it sits on the header. Requests
//! and answers go through `dispatch`; the expected answers are geometric facts on the scene and a fresh request that gives
//! the same fold.
use arqlet_runtime::dispatch;
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};

/// Row height 20 and the gap between rows 4 (`ROW_GAP`): a fold of n rows into one saves (n - 1) * 24.
const ROW_STEP: f64 = 24.;

fn call(request: Value) -> Value {
    serde_json::from_str(&dispatch(&request.to_string())).unwrap()
}

fn graph() -> Value {
    let node = |id: &str| json!({"id": id, "kind": "class", "label": id});
    let edge =
        |id: &str, s: &str, t: &str| json!({"id": id, "kind": "uses", "source": s, "target": t});
    json!({
        "nodes": [node("cls"), node("a"), node("b"), node("c"), node("d"), node("e")],
        "edges": [edge("e1", "a", "cls"), edge("e2", "cls", "b"), edge("e3", "e", "cls"),
                  edge("e4", "b", "c"), edge("e5", "c", "d")],
        "ports": [
            {"id": "p1", "nodeId": "cls", "side": "left", "offset": 0.5, "row": "a2"},
            {"id": "p2", "nodeId": "cls", "side": "left", "offset": 0.5, "row": "a3"},
            {"id": "p3", "nodeId": "cls", "side": "right", "offset": 0.5, "row": "o1"},
        ],
        "edgePorts": [
            {"edgeId": "e1", "sourcePort": null, "targetPort": "p1"},
            {"edgeId": "e3", "sourcePort": null, "targetPort": "p2"},
            {"edgeId": "e2", "sourcePort": "p3", "targetPort": null},
        ],
    })
}

fn row(id: &str, compartment: Option<&str>) -> Value {
    let mut r = json!({"id": id, "label": id, "width": 120, "height": 20});
    if let Some(c) = compartment {
        r["compartment"] = json!(c);
    }
    r
}

fn rows() -> Value {
    json!({"cls": [row("name", None), row("a1", Some("attributes")), row("a2", Some("attributes")),
                   row("a3", Some("attributes")), row("o1", Some("operations")), row("o2", Some("operations"))]})
}

fn options(folded: Value) -> Value {
    let mut o = json!({"nodeRows": rows()});
    if !folded.is_null() {
        o["foldedCompartments"] = folded;
    }
    o
}

fn import(options: Value) -> Value {
    let a = call(json!({"op": "import", "graph": graph(), "limit": 40, "options": options}));
    assert_eq!(a["ok"], true, "{a}");
    a["snapshot"].clone()
}

fn on(snapshot: &Value, request: Value) -> Value {
    let mut r = request;
    r["snapshot"] = snapshot.clone();
    r["expectedRevision"] = snapshot["revision"].clone();
    r["expectedLayoutVersion"] = snapshot["layoutVersion"].clone();
    call(r)
}

fn fold(snapshot: &Value, folds: Value) -> Value {
    on(
        snapshot,
        json!({"op": "measure", "foldCompartments": folds}),
    )
}

fn scene(snapshot: &Value) -> Value {
    call(json!({"op": "scene", "snapshot": snapshot}))["scene"].clone()
}

fn node<'a>(scene: &'a Value, id: &str) -> &'a Value {
    scene["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["id"] == id)
        .unwrap()
}

fn num(v: &Value, k: &str) -> f64 {
    v[k].as_f64().unwrap()
}

fn row_ids(scene: &Value) -> Vec<String> {
    node(scene, "cls")["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["id"].as_str().unwrap().to_string())
        .collect()
}

fn port<'a>(scene: &'a Value, id: &str) -> &'a Value {
    scene["ports"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == id)
        .unwrap()
}

fn row_of<'a>(scene: &'a Value, id: &str) -> &'a Value {
    node(scene, "cls")["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == id)
        .unwrap()
}

/// The port lies on the row's vertical extent, on the box's edge at `side`.
fn on_row(scene: &Value, port_id: &str, row_id: &str) {
    let p = &port(scene, port_id)["position"];
    let r = &row_of(scene, row_id)["bounds"];
    let (y, top, bottom) = (num(p, "y"), num(r, "y"), num(r, "y") + num(r, "height"));
    assert!(
        y > top - 1e-6 && y < bottom + 1e-6,
        "{port_id} at {y} not on {row_id} {top}..{bottom}"
    );
}

/// The largest move of any box other than `cls` between two scenes.
fn others_moved(before: &Value, after: &Value) -> f64 {
    let mut worst = 0f64;
    for n in before["nodes"].as_array().unwrap() {
        let id = n["id"].as_str().unwrap();
        if id == "cls" {
            continue;
        }
        let m = node(after, id);
        worst = worst
            .max((num(&n["bounds"], "x") - num(&m["bounds"], "x")).abs())
            .max((num(&n["bounds"], "y") - num(&m["bounds"], "y")).abs());
    }
    worst
}

#[test]
fn without_compartments_nothing_is_added_to_the_output() {
    let s = import(options(Value::Null));
    assert!(s["options"].get("foldedCompartments").is_none());
    let rows_json = node(&scene(&s), "cls")["rows"].to_string();
    assert!(!rows_json.contains("folded"), "{rows_json}");
}

#[test]
fn a_fold_shows_one_header_row_and_the_box_gets_smaller() {
    let open = import(options(Value::Null));
    let before = scene(&open);
    assert_eq!(row_ids(&before), ["name", "a1", "a2", "a3", "o1", "o2"]);
    let folded = fold(&open, json!({"cls": {"attributes": true}}));
    assert_eq!(folded["ok"], true, "{folded}");
    let after = scene(&folded["snapshot"]);
    assert_eq!(
        row_ids(&after),
        ["name", "compartment:attributes", "o1", "o2"]
    );
    let header = row_of(&after, "compartment:attributes");
    assert_eq!(header["label"], "attributes (3)");
    assert_eq!(header["folded"], true);
    assert_eq!(header["compartment"], "attributes");
    assert!(row_of(&after, "o1").get("folded").is_none());
    let (h0, h1) = (
        num(&node(&before, "cls")["bounds"], "height"),
        num(&node(&after, "cls")["bounds"], "height"),
    );
    assert!((h0 - h1 - 2. * ROW_STEP).abs() < 1e-6, "{h0} -> {h1}");
    assert!(folded["snapshot"]["revision"].as_u64() >= open["revision"].as_u64());
    assert!(folded["snapshot"]["layoutVersion"].as_u64() > open["layoutVersion"].as_u64());
}

#[test]
fn ports_of_a_folded_row_move_to_the_header_and_edges_keep_their_direction() {
    let open = import(options(Value::Null));
    let before = scene(&open);
    on_row(&before, "p1", "a2");
    on_row(&before, "p2", "a3");
    let folded = fold(&open, json!({"cls": {"attributes": true}}))["snapshot"].clone();
    let after = scene(&folded);
    // Both ports of the compartment share the header and are told apart on it; the one on an operation keeps its row.
    on_row(&after, "p1", "compartment:attributes");
    on_row(&after, "p2", "compartment:attributes");
    on_row(&after, "p3", "o1");
    assert_ne!(
        num(&port(&after, "p1")["position"], "y"),
        num(&port(&after, "p2")["position"], "y")
    );
    for (id, source, target) in [("e1", "a", "cls"), ("e2", "cls", "b"), ("e3", "e", "cls")] {
        let route = after["routes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"] == id)
            .unwrap();
        assert_eq!(
            (route["source"].as_str(), route["target"].as_str()),
            (Some(source), Some(target)),
            "{id}"
        );
    }
}

#[test]
fn unfolding_restores_the_rows_ports_and_box() {
    let open = import(options(Value::Null));
    let before = scene(&open);
    let folded = fold(
        &open,
        json!({"cls": {"attributes": true, "operations": true}}),
    );
    assert_eq!(folded["ok"], true, "{folded}");
    assert_eq!(
        row_ids(&scene(&folded["snapshot"])),
        ["name", "compartment:attributes", "compartment:operations"]
    );
    let again = fold(
        &folded["snapshot"],
        json!({"cls": {"attributes": false, "operations": false}}),
    );
    assert_eq!(again["ok"], true, "{again}");
    assert!(again["snapshot"]["options"]
        .get("foldedCompartments")
        .is_none());
    let after = scene(&again["snapshot"]);
    assert_eq!(row_ids(&after), row_ids(&before));
    assert_eq!(
        node(&after, "cls")["bounds"]["height"],
        node(&before, "cls")["bounds"]["height"]
    );
    on_row(&after, "p1", "a2");
    on_row(&after, "p2", "a3");
    on_row(&after, "p3", "o1");
}

#[test]
fn a_fold_is_the_same_drawing_as_a_fresh_request_with_the_fold() {
    let open = import(options(Value::Null));
    let folded = scene(&fold(&open, json!({"cls": {"attributes": true}}))["snapshot"]);
    let fresh = scene(&import(options(json!({"cls": ["attributes"]}))));
    assert_eq!(row_ids(&folded), row_ids(&fresh));
    for id in ["compartment:attributes", "name", "o2"] {
        assert_eq!(row_of(&folded, id)["label"], row_of(&fresh, id)["label"]);
    }
    assert_eq!(
        num(&node(&folded, "cls")["bounds"], "height"),
        num(&node(&fresh, "cls")["bounds"], "height")
    );
    assert_eq!(
        num(&node(&folded, "cls")["bounds"], "width"),
        num(&node(&fresh, "cls")["bounds"], "width")
    );
}

#[test]
fn other_boxes_move_by_the_height_the_box_gives_up_at_most() {
    let open = import(options(Value::Null));
    let before = scene(&open);
    let after = scene(
        &fold(
            &open,
            json!({"cls": {"attributes": true, "operations": true}}),
        )["snapshot"],
    );
    let moved = others_moved(&before, &after);
    let freed = num(&node(&before, "cls")["bounds"], "height")
        - num(&node(&after, "cls")["bounds"], "height");
    eprintln!("compartments: the box gives up {freed}, the other boxes move at most {moved}");
    // The tolerance measured: the layout is placed again from the old positions, and no other box moves by more than the
    // height the folded box gave up (72 here; the largest move measured is 14).
    assert!(moved <= freed, "{moved} for {freed}");
}

#[test]
fn refusals_name_the_node_the_compartment_and_the_stale_revision() {
    let open = import(options(Value::Null));
    for (folds, what) in [
        (json!({"cls": {"nope": true}}), "Unknown compartment nope"),
        (
            json!({"a": {"attributes": true}}),
            "Unknown compartment attributes of node a",
        ),
        (
            json!({"zzz": {"attributes": true}}),
            "Unknown compartment attributes of node zzz",
        ),
    ] {
        let a = fold(&open, folds);
        assert_eq!(a["ok"], false, "{a}");
        assert!(a["error"].as_str().unwrap().contains(what), "{a}");
    }
    let mut stale = json!({"op": "measure", "foldCompartments": {"cls": {"attributes": true}}});
    stale["snapshot"] = open.clone();
    stale["expectedRevision"] = json!(open["revision"].as_u64().unwrap() + 5);
    stale["expectedLayoutVersion"] = open["layoutVersion"].clone();
    assert_eq!(call(stale)["ok"], false);
    // A fresh request that folds what the rows lack is refused as well.
    let bad = call(
        json!({"op": "import", "graph": graph(), "limit": 40, "options": options(json!({"cls": ["nope"]}))}),
    );
    assert_eq!(bad["ok"], false, "{bad}");
}

#[test]
fn a_session_folds_and_unfolds_and_refinement_is_the_same_for_any_thread_count() {
    let mut s = EngineSession::new();
    let a = s.run_value(
        &json!({"op": "import", "graph": graph(), "limit": 40, "options": options(Value::Null)}),
    );
    assert_eq!(a["ok"], true, "{a}");
    let folded =
        s.run_value(&json!({"op": "measure", "foldCompartments": {"cls": {"attributes": true}}}));
    assert_eq!(folded["ok"], true, "{folded}");
    let scene_of = |s: &mut EngineSession| s.run_value(&json!({"op": "scene"}))["scene"].clone();
    assert_eq!(
        row_ids(&scene_of(&mut s)),
        ["name", "compartment:attributes", "o1", "o2"]
    );
    // Refinement of the folded drawing, at one and at four threads.
    let open = import(options(json!({"cls": ["attributes"]})));
    let refined = |threads: u64| {
        let a = on(&open, json!({"op": "refine", "threads": threads}));
        assert_eq!(a["ok"], true, "{a}");
        serde_json::to_string(&scene(&a["snapshot"])).unwrap()
    };
    assert_eq!(refined(1), refined(4));
    let back =
        s.run_value(&json!({"op": "measure", "foldCompartments": {"cls": {"attributes": false}}}));
    assert_eq!(back["ok"], true, "{back}");
    assert_eq!(
        row_ids(&scene_of(&mut s)),
        ["name", "a1", "a2", "a3", "o1", "o2"]
    );
}
