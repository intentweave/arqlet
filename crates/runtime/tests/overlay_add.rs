//! #708 (provisional): `overlayAdd` shows what a filter hides without moving what is on screen, `closeGaps` closes only the room
//! of the hidden nodes it names. Requests and answers through `dispatch`, the five acceptance criteria of the issue.
use arqlet_runtime::dispatch;
use serde_json::{json, Value};
use std::collections::BTreeMap;

fn call(request: Value) -> Value {
    serde_json::from_str(&dispatch(&request.to_string())).unwrap()
}

fn ok(response: Value) -> Value {
    assert_eq!(response["ok"], true, "{response}");
    response["snapshot"].clone()
}

fn scene(snapshot: &Value) -> Value {
    let response = call(json!({"op": "scene", "snapshot": snapshot}));
    assert_eq!(response["ok"], true, "{response}");
    response["scene"].clone()
}

/// The scene as text, without the layout version that counts the change.
fn scene_text(snapshot: &Value) -> String {
    let mut s = scene(snapshot);
    s.as_object_mut().unwrap().remove("layoutVersion");
    s.to_string()
}

fn on(snapshot: &Value, op: &str, key: &str, names: Value) -> Value {
    call(json!({"op": op, "snapshot": snapshot, key: names,
        "expectedRevision": snapshot["revision"], "expectedLayoutVersion": snapshot["layoutVersion"]}))
}

fn bounds(scene: &Value) -> BTreeMap<String, Value> {
    scene["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| (n["id"].as_str().unwrap().to_string(), n["bounds"].clone()))
        .collect()
}

fn routes(scene: &Value) -> BTreeMap<String, Value> {
    scene["routes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| (r["id"].as_str().unwrap().to_string(), r["points"].clone()))
        .collect()
}

/// People who know each other (a cycle, a self-loop, parallel edges) and the institutions they work at (the aspect that is
/// hidden and added).
fn people() -> Value {
    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    for p in 0..6 {
        nodes.push(json!({"id": format!("p{p}"), "kind": "person", "label": format!("p{p}")}));
        edges.push(json!({"id": format!("k{p}"), "kind": "knows", "source": format!("p{p}"), "target": format!("p{}", (p + 1) % 6)}));
    }
    edges.push(json!({"id": "k6", "kind": "knows", "source": "p0", "target": "p3"}));
    edges.push(json!({"id": "k7", "kind": "knows", "source": "p0", "target": "p3"}));
    edges.push(json!({"id": "loop", "kind": "knows", "source": "p2", "target": "p2"}));
    for i in 0..3 {
        nodes.push(json!({"id": format!("i{i}"), "kind": "institution", "label": format!("i{i}")}));
    }
    for (n, (p, i)) in [(0, 0), (1, 0), (2, 1), (3, 1), (4, 2), (5, 2), (1, 2)]
        .iter()
        .enumerate()
    {
        edges.push(json!({"id": format!("w{n}"), "kind": "worksAt", "source": format!("p{p}"), "target": format!("i{i}")}));
    }
    json!({"nodes": nodes, "edges": edges})
}

fn imported(graph: Value) -> Value {
    ok(call(json!({"op": "import", "graph": graph, "limit": 100})))
}

fn hide_aspect(snapshot: &Value) -> Value {
    ok(on(
        snapshot,
        "filter",
        "hide",
        json!({"edgeKinds": ["worksAt"], "nodeKinds": ["institution"], "compact": true}),
    ))
}

const ASPECT: fn() -> Value = || json!({"edgeKinds": ["worksAt"], "nodeKinds": ["institution"]});

/// Criterion 1: what was on screen has the same geometry, the new items have places, the answer lists them.
#[test]
fn an_overlay_add_keeps_what_is_on_screen_and_places_the_new_items() {
    let full = imported(people());
    let compact = hide_aspect(&full);
    let before = scene(&compact);
    assert!(!bounds(&before).contains_key("i0"));
    let added = ok(on(&compact, "overlayAdd", "show", ASPECT()));
    let after = scene(&added);
    let (was, now) = (bounds(&before), bounds(&after));
    for (id, b) in &was {
        assert_eq!(&now[id], b, "{id} keeps its place");
    }
    let (was_routes, now_routes) = (routes(&before), routes(&after));
    for (id, points) in &was_routes {
        assert_eq!(&now_routes[id], points, "{id} keeps its route");
    }
    for i in ["i0", "i1", "i2"] {
        assert!(now.contains_key(i), "{i} has a place");
    }
    for w in 0..7 {
        assert!(now_routes.contains_key(&format!("w{w}")), "w{w} is drawn");
    }
    assert_eq!(
        after["conflicts"],
        Value::Null,
        "no route through a node, no overlap"
    );
    // The answer lists what was added, and how many boxes kept their place.
    let report = &added["overlay"]["report"];
    assert_eq!(report["op"], "add");
    assert_eq!(report["addedNodes"], json!(["i0", "i1", "i2"]));
    assert_eq!(
        report["addedEdges"],
        json!(["w0", "w1", "w2", "w3", "w4", "w5", "w6"])
    );
    assert_eq!(report["boxes"], was.len());
    assert_eq!(report["kept"], was.len());
    assert_eq!(report["moved"], 0);
    // Nothing is hidden any more; the revision stays and the layout version counts the change.
    assert!(added["options"].get("hidden").is_none());
    assert_eq!(added["revision"], compact["revision"]);
    assert_eq!(
        added["layoutVersion"].as_u64().unwrap(),
        compact["layoutVersion"].as_u64().unwrap() + 1
    );
}

/// An edge kind alone: edges between boxes that are on screen, routed around what stays.
#[test]
fn an_edge_kind_is_added_between_boxes_on_screen() {
    let node = |id: &str| json!({"id": id, "kind": "step", "label": id});
    let edge = |id: &str, kind: &str, s: &str, t: &str| json!({"id": id, "kind": kind, "source": s, "target": t});
    let graph = json!({"nodes": [node("a"), node("b"), node("c"), node("d")],
        "edges": [edge("ab", "next", "a", "b"), edge("bc", "next", "b", "c"), edge("cd", "next", "c", "d"),
                  edge("ac", "see", "a", "c")]});
    let full = imported(graph);
    let compact = ok(on(
        &full,
        "filter",
        "hide",
        json!({"edgeKinds": ["see"], "compact": true}),
    ));
    let before = scene(&compact);
    let added = ok(on(
        &compact,
        "overlayAdd",
        "show",
        json!({"edgeKinds": ["see"]}),
    ));
    let after = scene(&added);
    assert_eq!(bounds(&before), bounds(&after));
    for (id, points) in routes(&before) {
        assert_eq!(routes(&after)[&id], points, "{id} keeps its route");
    }
    assert!(routes(&after).contains_key("ac"));
    assert_eq!(added["overlay"]["report"]["addedNodes"], json!([]));
    assert_eq!(added["overlay"]["report"]["addedEdges"], json!(["ac"]));
    assert_eq!(added["overlay"]["report"]["moved"], 0);
}

/// Criterion 2: hiding again gives the scene before the add, byte for byte (the layout version counts the change).
#[test]
fn hiding_again_gives_the_scene_before_the_add() {
    let full = imported(people());
    let compact = hide_aspect(&full);
    let added = ok(on(&compact, "overlayAdd", "show", ASPECT()));
    let again = ok(on(
        &added,
        "filter",
        "hide",
        json!({"edgeKinds": ["worksAt"], "nodeKinds": ["institution"], "compact": true}),
    ));
    assert_eq!(scene_text(&again), scene_text(&compact));
    assert_eq!(
        again["layoutVersion"].as_u64().unwrap(),
        added["layoutVersion"].as_u64().unwrap() + 1
    );
    assert!(again.get("overlay").is_none());
    // An edit after the add ends the claim on the earlier drawing: the filter lays out as it always does.
    let patched = ok(call(json!({"op": "patch", "snapshot": added,
        "patch": {"nodes": [{"id": "z", "kind": "person", "label": "z"}]},
        "expectedRevision": added["revision"], "expectedLayoutVersion": added["layoutVersion"]})));
    let later = ok(on(
        &patched,
        "filter",
        "hide",
        json!({"edgeKinds": ["worksAt"], "nodeKinds": ["institution"], "compact": true}),
    ));
    assert!(later.get("overlay").is_none());
}

/// Criterion 3: a request for an older revision or layout version is refused and nothing is applied.
#[test]
fn a_stale_overlay_request_is_refused() {
    let full = imported(people());
    let compact = hide_aspect(&full);
    let mut stale = json!({"op": "overlayAdd", "snapshot": compact, "show": ASPECT(),
        "expectedRevision": compact["revision"], "expectedLayoutVersion": compact["layoutVersion"].as_u64().unwrap() + 5});
    let refused = call(stale.clone());
    assert_eq!(refused["ok"], false);
    assert!(refused["error"].as_str().unwrap().contains("Stale"));
    stale["expectedLayoutVersion"] = compact["layoutVersion"].clone();
    stale["expectedRevision"] = json!(compact["revision"].as_u64().unwrap() + 1);
    assert_eq!(call(stale)["ok"], false);
    let gaps = call(
        json!({"op": "closeGaps", "snapshot": compact, "gaps": {"nodes": ["p0"]},
        "expectedRevision": compact["revision"], "expectedLayoutVersion": 99}),
    );
    assert_eq!(gaps["ok"], false);
}

/// Criterion 4: a kind or node the graph does not have is refused with the name; so is a request that names nothing.
#[test]
fn an_unknown_kind_is_refused_with_the_kind_named() {
    let full = imported(people());
    let compact = hide_aspect(&full);
    for (names, named) in [
        (json!({"nodeKinds": ["planet"]}), "planet"),
        (json!({"edgeKinds": ["orbits"]}), "orbits"),
        (json!({"nodes": ["nowhere"]}), "nowhere"),
    ] {
        let refused = on(&compact, "overlayAdd", "show", names);
        assert_eq!(refused["ok"], false, "{refused}");
        assert!(
            refused["error"].as_str().unwrap().contains(named),
            "{refused}"
        );
    }
    assert_eq!(on(&compact, "overlayAdd", "show", json!({}))["ok"], false);
    assert_eq!(
        on(&compact, "overlayAdd", "show", json!({"compact": true}))["ok"],
        false,
        "a key the request does not know"
    );
    assert_eq!(
        call(json!({"op": "overlayAdd", "snapshot": compact,
        "expectedRevision": compact["revision"], "expectedLayoutVersion": compact["layoutVersion"]}))
            ["ok"],
        false
    );
}

/// Without `compact` the hidden kept their room: showing them moves nothing either, and lists them.
#[test]
fn an_add_after_a_filter_that_kept_the_room() {
    let full = imported(people());
    let hidden = ok(on(
        &full,
        "filter",
        "hide",
        json!({"edgeKinds": ["worksAt"], "nodeKinds": ["institution"]}),
    ));
    let before = scene(&hidden);
    let added = ok(on(
        &hidden,
        "overlayAdd",
        "show",
        json!({"nodeKinds": ["institution"]}),
    ));
    let after = scene(&added);
    for (id, b) in bounds(&before) {
        assert_eq!(
            after["nodes"]
                .as_array()
                .unwrap()
                .iter()
                .find(|n| n["id"] == id.as_str())
                .unwrap()["bounds"],
            b
        );
    }
    assert_eq!(
        added["overlay"]["report"]["addedNodes"],
        json!(["i0", "i1", "i2"])
    );
    // The worksAt edges are still hidden.
    assert!(!routes(&after).contains_key("w0"));
    assert_eq!(
        added["options"]["hidden"],
        json!({"edgeKinds": ["worksAt"]})
    );
}

/// A node that would join a box on screen would make it grow: refused with the reason, nothing applied.
#[test]
fn a_node_that_joins_a_box_on_screen_is_refused() {
    let mut graph = people();
    graph["nodes"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": "r0", "kind": "room", "label": "r0", "parentId": "i0"}));
    let full = imported(graph);
    let compact = ok(on(
        &full,
        "filter",
        "hide",
        json!({"nodeKinds": ["room"], "compact": true}),
    ));
    let refused = on(
        &compact,
        "overlayAdd",
        "show",
        json!({"nodeKinds": ["room"]}),
    );
    assert_eq!(refused["ok"], false, "{refused}");
    assert!(
        refused["error"].as_str().unwrap().contains("r0"),
        "{refused}"
    );
}

/// A chain with two nodes that are hidden, each alone in its place along the flow.
fn chain() -> Value {
    let ids = ["a", "x", "b", "y", "c", "d"];
    let nodes: Vec<Value> = ids
        .iter()
        .map(|id| json!({"id": id, "kind": if *id == "x" || *id == "y" { "tmp" } else { "step" }, "label": id}))
        .collect();
    let edges: Vec<Value> = ids
        .windows(2)
        .map(|w| json!({"id": format!("{}{}", w[0], w[1]), "kind": "next", "source": w[0], "target": w[1]}))
        .chain([json!({"id": "bd", "kind": "next", "source": "b", "target": "d"})])
        .collect();
    json!({"nodes": nodes, "edges": edges})
}

/// Criterion 5: a close-the-gaps request that names a gap moves only the boxes behind it and reports how many kept their place.
#[test]
fn closing_a_named_gap_moves_only_the_boxes_behind_it() {
    let full = imported(chain());
    let hidden = ok(on(&full, "filter", "hide", json!({"nodes": ["x", "y"]})));
    let before = scene(&hidden);
    let closed = ok(on(&hidden, "closeGaps", "gaps", json!({"nodes": ["x"]})));
    let after = scene(&closed);
    let (was, now) = (bounds(&before), bounds(&after));
    assert_eq!(
        was.keys().collect::<Vec<_>>(),
        now.keys().collect::<Vec<_>>()
    );
    // Along the flow: the boxes before the gap stay, the boxes behind it move, by the same amount.
    let report = &closed["overlay"]["report"];
    assert_eq!(report["op"], "closeGaps");
    assert_eq!(report["closed"], json!(["x"]));
    let moved: Vec<&String> = was.keys().filter(|id| was[*id] != now[*id]).collect();
    assert_eq!(report["moved"], moved.len());
    assert_eq!(report["boxes"], was.len());
    assert_eq!(report["kept"], was.len() - moved.len());
    assert!(
        was["a"] == now["a"],
        "the box in front of the gap keeps its place"
    );
    for id in ["b", "c", "d"] {
        assert_ne!(was[id], now[id], "{id} is behind the gap");
        let (w, n) = (&was[id], &now[id]);
        assert_eq!(w["width"], n["width"], "{id} keeps its size");
        assert_eq!(w["height"], n["height"]);
    }
    // The room of y stays: its gap was not named.
    assert_eq!(closed["options"]["hidden"]["closed"], json!(["x"]));
    assert_eq!(closed["options"]["hidden"]["nodes"], json!(["x", "y"]));
    assert!(!now.contains_key("x") && !now.contains_key("y"));
    // The routes between the boxes that stay in step are shifted with them.
    let (r0, r1) = (routes(&before), routes(&after));
    assert!(!r1.contains_key("ax") && !r1.contains_key("xb"));
    assert_eq!(
        r0["cd"].as_array().unwrap().len(),
        r1["cd"].as_array().unwrap().len()
    );
    // Nothing else is wrong with the drawing.
    assert_eq!(after["conflicts"], Value::Null);
    // Showing everything again lays the view out in full: no box stays missing.
    let shown = ok(on(&closed, "filter", "hide", json!({})));
    assert_eq!(bounds(&scene(&shown)).len(), 6);
}

/// A gap that is not hidden, a gap of an edge kind, a node the graph lacks, and a view with nothing to close are refused.
#[test]
fn close_gaps_refuses_what_has_no_gap() {
    let full = imported(chain());
    let hidden = ok(on(&full, "filter", "hide", json!({"nodes": ["x"]})));
    for (names, named) in [
        (json!({"nodes": ["a"]}), "a is not hidden"),
        (json!({"nodes": ["nowhere"]}), "nowhere"),
        (json!({"edgeKinds": ["next"]}), "edgeKinds"),
        (json!({"nodeKinds": ["tmp"]}), "tmp"),
        (json!({}), "nothing is named"),
    ] {
        let refused = on(&hidden, "closeGaps", "gaps", names);
        assert_eq!(refused["ok"], false, "{refused}");
        assert!(
            refused["error"].as_str().unwrap().contains(named),
            "{refused}"
        );
    }
    let compact = ok(on(
        &full,
        "filter",
        "hide",
        json!({"nodes": ["x"], "compact": true}),
    ));
    assert_eq!(
        on(&compact, "closeGaps", "gaps", json!({"nodes": ["x"]}))["ok"],
        false
    );
}

/// A gap that shares its place with another box along both axes does not close, and the refusal names the box.
#[test]
fn a_gap_that_shares_its_place_does_not_close() {
    let node = |id: &str, kind: &str| json!({"id": id, "kind": kind, "label": id});
    let edge =
        |id: &str, s: &str, t: &str| json!({"id": id, "kind": "n", "source": s, "target": t});
    // A fan of four boxes between a and d: closing the room of one of them shares its place with the others along the flow, and
    // with a or d across it unless it stands at an end.
    let children = ["b", "c", "e", "f"];
    let mut refusals = Vec::new();
    for hide in children {
        let nodes: Vec<Value> = ["a", "d"]
            .iter()
            .chain(children.iter())
            .map(|id| node(id, if *id == hide { "tmp" } else { "s" }))
            .collect();
        let edges: Vec<Value> = children
            .iter()
            .flat_map(|c| {
                [
                    edge(&format!("a{c}"), "a", c),
                    edge(&format!("{c}d"), c, "d"),
                ]
            })
            .collect();
        let full = imported(json!({"nodes": nodes, "edges": edges}));
        let hidden = ok(on(&full, "filter", "hide", json!({"nodes": [hide]})));
        let answer = on(&hidden, "closeGaps", "gaps", json!({"nodes": [hide]}));
        if answer["ok"] == false {
            refusals.push(answer["error"].as_str().unwrap().to_string());
        }
    }
    assert!(
        !refusals.is_empty(),
        "a box in the middle of the fan cannot close"
    );
    for r in &refusals {
        assert!(r.contains("shares the place"), "{r}");
    }
}

/// `filter` does not take the engine's own key.
#[test]
fn filter_refuses_the_closed_key() {
    let full = imported(chain());
    let refused = on(
        &full,
        "filter",
        "hide",
        json!({"nodes": ["x"], "closed": ["x"]}),
    );
    assert_eq!(refused["ok"], false);
}
