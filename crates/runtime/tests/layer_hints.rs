//! Provisional (#773): `layerHints` puts leaves in the first or the last layer of their container, in every direction.
use serde_json::{json, Value};

fn run(request: Value) -> Value {
    serde_json::from_str(&arqlet_runtime::dispatch(&request.to_string())).unwrap()
}

fn node(id: &str, parent: Option<&str>) -> Value {
    json!({"id": id, "kind": "symbol", "parentId": parent, "label": id})
}

fn edge(id: &str, s: &str, t: &str) -> Value {
    json!({"id": id, "kind": "flow", "source": s, "target": t})
}

/// A module `m` of a dataflow: two inputs, a cycle of three steps, a parallel edge, a self-loop, two outputs, an edge back into
/// an input and an edge back out of an output; and `outer` with a container `inner` of its own.
fn graph(direction: &str) -> Value {
    let mut nodes = vec![
        node("m", None),
        node("outer", None),
        node("inner", Some("outer")),
    ];
    for id in ["in1", "in2", "a", "b", "c", "o1", "o2"] {
        nodes.push(node(id, Some("m")));
    }
    for id in ["x", "y", "z"] {
        nodes.push(node(id, Some("inner")));
    }
    nodes.push(node("w", Some("outer")));
    let edges = vec![
        edge("e1", "in1", "a"),
        edge("e2", "in2", "a"),
        edge("e3", "a", "b"),
        edge("e4", "a", "b"),
        edge("e5", "b", "c"),
        edge("e6", "c", "a"),
        edge("e7", "c", "o1"),
        edge("e8", "b", "o2"),
        edge("e9", "c", "in1"),
        edge("e10", "o1", "a"),
        edge("e11", "b", "b"),
        edge("e12", "x", "y"),
        edge("e13", "y", "z"),
        edge("e14", "z", "x"),
        edge("e15", "w", "y"),
        edge("e16", "z", "w"),
    ];
    json!({"nodes": nodes, "edges": edges, "defaultDirection": direction})
}

fn hints() -> Value {
    json!({"layerHints": {"in1": "first", "in2": "first", "o1": "last", "o2": "last",
        "x": "last", "w": "first"}})
}

fn import(graph: &Value, options: Value) -> Value {
    let reply = run(json!({"op": "import", "graph": graph, "limit": 1000, "options": options}));
    assert_eq!(reply["ok"], true, "{reply}");
    reply["snapshot"].clone()
}

fn on(snapshot: &Value, mut request: Value) -> Value {
    request["snapshot"] = snapshot.clone();
    request["expectedRevision"] = snapshot["revision"].clone();
    request["expectedLayoutVersion"] = json!(snapshot["layoutVersion"].as_u64().unwrap_or(0));
    run(request)
}

fn ranks(snapshot: &Value, area: &str) -> Vec<Vec<String>> {
    serde_json::from_value(snapshot["layeredPlans"][area]["ranks"].clone()).unwrap()
}

fn layer(snapshot: &Value, area: &str, id: &str) -> usize {
    ranks(snapshot, area)
        .iter()
        .position(|r| r.iter().any(|x| x == id))
        .unwrap_or_else(|| panic!("{id} in no layer of {area}"))
}

fn first_and_last(snapshot: &Value, area: &str, children: &[&str]) -> (usize, usize) {
    let layers: Vec<usize> = children.iter().map(|c| layer(snapshot, area, c)).collect();
    (*layers.iter().min().unwrap(), *layers.iter().max().unwrap())
}

fn holds(snapshot: &Value) {
    let m = ["in1", "in2", "a", "b", "c", "o1", "o2"];
    let (low, high) = first_and_last(snapshot, "m", &m);
    let plan = ranks(snapshot, "m");
    assert_eq!(layer(snapshot, "m", "in1"), low, "{plan:?}");
    assert_eq!(layer(snapshot, "m", "in2"), low, "{plan:?}");
    assert_eq!(layer(snapshot, "m", "o1"), high, "{plan:?}");
    assert_eq!(layer(snapshot, "m", "o2"), high, "{plan:?}");
    for middle in ["a", "b", "c"] {
        let l = layer(snapshot, "m", middle);
        assert!(l > low && l <= high, "{middle}: {plan:?}");
    }
    let (low, high) = first_and_last(snapshot, "inner", &["x", "y", "z"]);
    assert_eq!(layer(snapshot, "inner", "x"), high);
    assert!(low < high);
    let (low, _) = first_and_last(snapshot, "outer", &["inner", "w"]);
    assert_eq!(layer(snapshot, "outer", "w"), low);
    // The edges keep their direction.
    let edges: Vec<(String, String)> = snapshot["graph"]["edges"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            (
                e["source"].as_str().unwrap().into(),
                e["target"].as_str().unwrap().into(),
            )
        })
        .collect();
    assert!(edges.contains(&("c".into(), "in1".into())));
    assert!(edges.contains(&("o1".into(), "a".into())));
    assert_eq!(snapshot["routes"].as_array().unwrap().len(), 16);
    assert!(snapshot["geometryIssues"]
        .as_array()
        .is_none_or(|i| i.is_empty()));
}

/// Where a node stands along the flow, so that a smaller number is earlier in every direction.
fn along(snapshot: &Value, id: &str, direction: &str) -> f64 {
    let b = &snapshot["boxes"][id];
    let (x, y) = (b["x"].as_f64().unwrap(), b["y"].as_f64().unwrap());
    let (w, h) = (b["width"].as_f64().unwrap(), b["height"].as_f64().unwrap());
    match direction {
        "tb" => y + h / 2.,
        "bt" => -(y + h / 2.),
        "lr" => x + w / 2.,
        _ => -(x + w / 2.),
    }
}

#[test]
fn first_and_last_hold_in_every_direction_and_in_nested_containers() {
    for direction in ["tb", "lr", "bt", "rl"] {
        let snapshot = import(&graph(direction), hints());
        holds(&snapshot);
        let at = |id: &str| along(&snapshot, id, direction);
        for other in ["a", "b", "c", "o1", "o2"] {
            assert!(at("in1") < at(other), "{direction}: in1 before {other}");
        }
        for other in ["in1", "in2", "a", "b", "c"] {
            assert!(
                at("o1") >= at(other) - 1e-9,
                "{direction}: o1 after {other}"
            );
        }
        assert!((at("in1") - at("in2")).abs() < 1e-9, "{direction}");
        assert!((at("o1") - at("o2")).abs() < 1e-9, "{direction}");
    }
}

#[test]
fn hints_are_set_by_configure_and_an_empty_map_changes_nothing() {
    let plain = import(&graph("tb"), json!({}));
    assert!(plain["options"].get("layerHints").is_none());
    let same = on(
        &plain,
        json!({"op": "configure", "options": {"layerHints": {}}}),
    );
    assert_eq!(same["ok"], true, "{same}");
    assert!(same["snapshot"]["options"].get("layerHints").is_none());
    assert_eq!(same["snapshot"]["boxes"], plain["boxes"]);
    let hinted = on(&plain, json!({"op": "configure", "options": hints()}));
    assert_eq!(hinted["ok"], true, "{hinted}");
    holds(&hinted["snapshot"]);
    let fresh = import(&graph("tb"), hints());
    // A change of options continues the drawing it changes (a warm start), so the border nodes of the edges that cross a
    // container may differ from an import; the layers of the module `m` are the same.
    for area in ["m"] {
        let layers = |s: &Value| -> Vec<Vec<String>> {
            ranks(s, area)
                .into_iter()
                .map(|mut r| {
                    r.sort();
                    r
                })
                .collect()
        };
        assert_eq!(layers(&hinted["snapshot"]), layers(&fresh), "{area}");
    }
}

#[test]
fn a_hint_on_a_container_an_unknown_node_or_both_ends_is_refused() {
    let plain = import(&graph("tb"), json!({}));
    for (wrong, why) in [
        (json!({"m": "first"}), "container"),
        (json!({"inner": "last"}), "container"),
        (json!({"nowhere": "first"}), "unknown"),
        (json!({"a": "both"}), "unknown value"),
        (json!({"a": ["first", "last"]}), "both"),
    ] {
        let reply = on(
            &plain,
            json!({"op": "configure", "options": {"layerHints": wrong}}),
        );
        assert_eq!(reply["ok"], false, "{why}: {reply}");
    }
}

#[test]
fn a_hint_in_a_container_that_is_not_layered_is_named_and_changes_nothing() {
    let mut g = graph("tb");
    g["edges"] = json!([edge("e1", "in1", "a"), edge("e2", "a", "b")]);
    g["nodes"] = json!([
        node("m", None),
        node("in1", Some("m")),
        node("a", Some("m")),
        node("b", Some("m"))
    ]);
    g["containerStrategies"] = json!({"m": "tree"});
    let plain = import(&g, json!({}));
    let hinted = import(&g, json!({"layerHints": {"in1": "first"}}));
    assert_eq!(hinted["boxes"], plain["boxes"]);
    let notes = hinted["layoutDiagnostics"].to_string();
    assert!(notes.contains("Layer hint of in1 ignored"), "{notes}");
}

#[test]
fn the_hints_survive_a_patch_a_toggle_and_a_refinement() {
    let snapshot = import(&graph("tb"), hints());
    let added = node("extra", Some("m"));
    let patched = on(
        &snapshot,
        json!({"op": "patch", "patch": {"nodes": [added.clone()], "edges": [edge("e17", "b", "extra")]}}),
    );
    assert_eq!(patched["ok"], true, "{patched}");
    let mut changed = graph("tb");
    changed["nodes"].as_array_mut().unwrap().push(added);
    changed["edges"]
        .as_array_mut()
        .unwrap()
        .push(edge("e17", "b", "extra"));
    let fresh = import(&changed, hints());
    let patched = &patched["snapshot"];
    assert_eq!(patched["layeredPlans"], fresh["layeredPlans"]);
    assert_eq!(patched["boxes"], fresh["boxes"]);
    assert_eq!(patched["routes"], fresh["routes"]);
    assert_eq!(layer(patched, "m", "in1"), 0);

    let closed = on(&snapshot, json!({"op": "toggle", "nodeId": "outer"}));
    assert_eq!(closed["ok"], true, "{closed}");
    let opened = on(
        &closed["snapshot"],
        json!({"op": "toggle", "nodeId": "outer"}),
    );
    assert_eq!(opened["ok"], true, "{opened}");
    holds(&opened["snapshot"]);
    assert_eq!(opened["snapshot"]["boxes"], snapshot["boxes"]);

    let refined = on(&snapshot, json!({"op": "refine", "threads": 1}));
    assert_eq!(refined["ok"], true, "{refined}");
    let refined = &refined["snapshot"];
    assert_eq!(refined["options"]["layerHints"], hints()["layerHints"]);
    holds(refined);
    let again = on(&snapshot, json!({"op": "refine", "threads": 4}));
    assert_eq!(again["snapshot"], *refined);
}

/// #1007: a cycle behind a `first` node is broken where it is entered, not at the first id: `start -> z -> a -> z` ranks `z`
/// before `a` (id order alone would take `a` first and turn the edge `z -> a`), and the link `a -> z` is the one turned.
#[test]
fn a_cycle_is_broken_where_it_is_entered() {
    let g = json!({"nodes": [node("start", None), node("a", None), node("z", None), node("end", None)],
        "edges": [edge("e1", "start", "z"), edge("e2", "z", "a"), edge("e3", "a", "z"), edge("e4", "a", "end")],
        "defaultDirection": "lr"});
    let s = import(&g, json!({"layerHints": {"start": "first", "end": "last"}}));
    let in_plan = |a: &str, b: &str| layer(&s, "<root>", a) < layer(&s, "<root>", b);
    assert!(
        in_plan("start", "z") && in_plan("z", "a") && in_plan("a", "end"),
        "{:?}",
        ranks(&s, "<root>")
    );
    let reversed = &s["layeredPlans"]["<root>"]["reversedLinks"];
    assert_eq!(reversed, &json!([{"source": "a", "target": "z"}]));
}
