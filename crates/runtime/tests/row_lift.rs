//! #1153 (provisional, ADR 0061): `liftRow` draws an edge from a row's port to the node the row names, `dropRow` takes it
//! away, and the boxes keep their places. Requests and answers go through `dispatch` and a session; the expected answers are
//! geometric facts on the scene and the first answer itself.
use arqlet_runtime::dispatch;
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};

fn call(request: Value) -> Value {
    serde_json::from_str(&dispatch(&request.to_string())).unwrap()
}

fn graph() -> Value {
    let node = |id: &str| json!({"id": id, "kind": "class", "label": id});
    let edge =
        |id: &str, s: &str, t: &str| json!({"id": id, "kind": "uses", "source": s, "target": t});
    json!({
        "nodes": [node("Order"), node("Line"), node("Customer"), node("Shop"), node("Item"), node("Stock")],
        "edges": [edge("e1", "Shop", "Order"), edge("e2", "Order", "Customer"),
                  edge("e3", "Line", "Item"), edge("e4", "Item", "Stock")],
    })
}

fn rows() -> Value {
    let row = |id: &str, target: Option<&str>| {
        let mut r = json!({"id": id, "label": id, "width": 120, "height": 20});
        if let Some(t) = target {
            r["target"] = json!(t);
        }
        r
    };
    json!({"Order": [row("id", None), row("lines", Some("Line")), row("owner", Some("Order")),
                     row("ghost", Some("Nowhere"))]})
}

fn import(options: Value) -> Value {
    let mut o = options;
    o["nodeRows"] = rows();
    let a = call(json!({"op": "import", "graph": graph(), "limit": 40, "options": o}));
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

fn lift(snapshot: &Value, row: &str, edge: Value) -> Value {
    on(
        snapshot,
        json!({"op": "liftRow", "nodeId": "Order", "rowId": row, "edge": edge}),
    )
}

fn drop_row(snapshot: &Value, row: &str) -> Value {
    on(
        snapshot,
        json!({"op": "dropRow", "nodeId": "Order", "rowId": row}),
    )
}

/// The collection: one edge, a label at its end.
fn lines() -> Value {
    json!({"id": "has-lines", "kind": "has",
           "endLabels": {"target": {"text": "lines 0..*", "width": 70, "height": 14}}})
}

fn scene(snapshot: &Value) -> Value {
    call(json!({"op": "scene", "snapshot": snapshot}))["scene"].clone()
}

fn find<'a>(list: &'a Value, id: &str) -> &'a Value {
    list.as_array()
        .unwrap()
        .iter()
        .find(|x| x["id"] == id)
        .unwrap_or_else(|| panic!("{id} in {list}"))
}

/// The snapshot without the numbers every accepted edit advances.
fn drawing(snapshot: &Value) -> String {
    let mut s = snapshot.clone();
    let o = s.as_object_mut().unwrap();
    for k in ["revision", "layoutVersion", "baseRevision"] {
        o.remove(k);
    }
    s.to_string()
}

#[test]
fn lift_draws_one_edge_from_the_row_and_keeps_every_box() {
    let first = import(json!({}));
    let a = lift(&first, "lines", lines());
    assert_eq!(a["ok"], true, "{a}");
    assert_eq!(a["moved"], json!([]), "{a}");
    assert_eq!(a["added"], json!([]));
    assert_eq!(a["removed"], json!([]));
    assert!(a.get("declined").is_none(), "{a}");
    let after = &a["snapshot"];
    assert_eq!(
        after["revision"].as_u64(),
        first["revision"].as_u64().map(|r| r + 1)
    );
    assert_eq!(
        after["boxes"], first["boxes"],
        "no box moved or changed its size"
    );
    let (was, now) = (scene(&first), scene(after));
    let route = find(&now["routes"], "has-lines");
    assert_eq!(
        (&route["source"], &route["target"]),
        (&json!("Order"), &json!("Line"))
    );
    // The edge starts on the row.
    let row = &find(&find(&now["nodes"], "Order")["rows"], "lines")["bounds"];
    let y = route["points"][0]["y"].as_f64().unwrap();
    let top = row["y"].as_f64().unwrap();
    assert!(
        y >= top && y <= top + row["height"].as_f64().unwrap(),
        "{y} on {row}"
    );
    let end = find(&now["labels"], "has-lines#target");
    assert_eq!(end["text"], "lines 0..*");
    // Routes away from the two boxes are as they were.
    for id in ["e4"] {
        assert_eq!(find(&was["routes"], id), find(&now["routes"], id));
    }
}

#[test]
fn lift_then_drop_gives_the_first_answer() {
    for options in [json!({}), json!({"direction": "tb"})] {
        let first = import(options);
        let lifted = lift(&first, "lines", lines())["snapshot"].clone();
        let a = drop_row(&lifted, "lines");
        assert_eq!(a["ok"], true, "{a}");
        assert_eq!(a["moved"], json!([]), "{a}");
        assert_eq!(drawing(&a["snapshot"]), drawing(&first));
        assert_eq!(scene(&a["snapshot"])["routes"], scene(&first)["routes"]);
    }
}

#[test]
fn a_member_of_its_own_type_is_a_self_loop() {
    let first = import(json!({}));
    let a = lift(
        &first,
        "owner",
        json!({"id": "self", "kind": "has",
        "label": {"text": "owner", "width": 40, "height": 14}}),
    );
    assert_eq!(a["ok"], true, "{a}");
    let route = scene(&a["snapshot"]);
    assert_eq!(find(&route["routes"], "self")["target"], "Order");
    let back = drop_row(&a["snapshot"], "owner");
    assert_eq!(back["ok"], true, "{back}");
    assert_eq!(back["snapshot"]["graph"], first["graph"]);
}

#[test]
fn refusals_change_nothing() {
    let first = import(json!({}));
    let edge = json!({"id": "n", "kind": "has"});
    for (row, edge, want) in [
        ("nope", edge.clone(), "Unknown row nope of node Order"),
        ("id", edge.clone(), "has no target"),
        ("ghost", edge.clone(), "not a node of the graph: Nowhere"),
        (
            "lines",
            json!({"id": "e2", "kind": "has"}),
            "An edge with this id exists: e2",
        ),
    ] {
        let a = lift(&first, row, edge);
        assert_eq!(a["ok"], false, "{a}");
        assert!(a["error"].as_str().unwrap().contains(want), "{a}");
        assert!(a.get("snapshot").is_none());
    }
    let a = drop_row(&first, "lines");
    assert!(
        a["error"].as_str().unwrap().contains("is not lifted"),
        "{a}"
    );
    let lifted = lift(&first, "lines", edge)["snapshot"].clone();
    let twice = lift(&lifted, "lines", json!({"id": "m", "kind": "has"}));
    assert!(
        twice["error"].as_str().unwrap().contains("lifted already"),
        "{twice}"
    );
    // Stale revision and layout version, as for the other edits.
    for (revision, version) in [(1, 0), (0, 1)] {
        let a = call(
            json!({"op": "liftRow", "nodeId": "Order", "rowId": "lines", "edge": lines(),
            "snapshot": first,
            "expectedRevision": first["revision"].as_u64().unwrap() + revision,
            "expectedLayoutVersion": first["layoutVersion"].as_u64().unwrap() + version}),
        );
        assert_eq!(a["ok"], false, "{a}");
    }
}

#[test]
fn a_drawing_that_cannot_be_continued_says_why() {
    let first = import(json!({"bundling": "complete"}));
    let a = lift(&first, "lines", lines());
    assert_eq!(a["ok"], true, "{a}");
    assert!(a["declined"].as_str().unwrap().contains("bundles"), "{a}");
    assert!(a["moved"].is_array(), "{a}");
}

#[test]
fn a_session_gives_the_answers_of_dispatch_and_keeps_its_state_on_a_refusal() {
    let mut session = EngineSession::default();
    let imported = session.run(
        &json!({"op": "import", "graph": graph(), "limit": 40, "options": {"nodeRows": rows()}})
            .to_string(),
    );
    assert!(imported.contains("\"ok\":true"), "{imported}");
    let ask = |session: &mut EngineSession, r: Value| -> Value {
        serde_json::from_str(&session.run(&r.to_string())).unwrap()
    };
    let scene0 = ask(&mut session, json!({"op": "scene"}))["scene"].clone();
    let refused = ask(
        &mut session,
        json!({"op": "liftRow", "nodeId": "Order", "rowId": "id", "edge": lines()}),
    );
    assert_eq!(refused["ok"], false);
    assert_eq!(ask(&mut session, json!({"op": "scene"}))["scene"], scene0);
    let lifted = ask(
        &mut session,
        json!({"op": "liftRow", "nodeId": "Order", "rowId": "lines", "edge": lines(), "scene": true}),
    );
    assert_eq!(lifted["ok"], true, "{lifted}");
    let stateless = lift(&import(json!({})), "lines", lines());
    assert_eq!(lifted["scene"], scene(&stateless["snapshot"]));
    assert_eq!(lifted["kept"], stateless["kept"]);
    let dropped = ask(
        &mut session,
        json!({"op": "dropRow", "nodeId": "Order", "rowId": "lines", "scene": true}),
    );
    assert_eq!(dropped["ok"], true, "{dropped}");
    assert_eq!(dropped["scene"]["routes"], scene0["routes"]);
    assert_eq!(dropped["scene"]["nodes"], scene0["nodes"]);
}

/// What a session kept from its reads before a lift must not answer after it: every read is that of a session that loads the
/// lifted snapshot, and a write after the lift gives the same graph.
#[test]
fn a_session_with_warm_reads_answers_as_a_fresh_one_after_a_lift() {
    let ask = |session: &mut EngineSession, r: &Value| -> Value {
        serde_json::from_str(&session.run(&r.to_string())).unwrap()
    };
    let reads = [
        json!({"op": "details", "nodeId": "Order"}),
        json!({"op": "find", "query": "Line"}),
        json!({"op": "neighbourhood", "nodeId": "Order"}),
        json!({"op": "trace", "nodeId": "Order", "direction": "both"}),
        json!({"op": "exportRows", "limit": 1000}),
        json!({"op": "query", "query": "MATCH (a)-[r]->(b) RETURN a.id, r.id, b.id"}),
        json!({"op": "digest"}),
        json!({"op": "scene"}),
    ];
    let mut session = EngineSession::default();
    let first = ask(
        &mut session,
        &json!({"op": "import", "graph": graph(), "limit": 40, "options": {"nodeRows": rows()}}),
    );
    assert_eq!(first["ok"], true, "{first}");
    let since = ask(&mut session, &json!({"op": "changesSince", "sequence": 0}));
    assert_eq!(since["ok"], true, "{since}");
    let writes = [
        json!({"op": "liftRow", "nodeId": "Order", "rowId": "lines", "edge": lines()}),
        json!({"op": "patch", "patch": {"nodes": [{"id": "New", "kind": "class", "label": "New"}],
            "edges": [{"id": "e9", "kind": "uses", "source": "New", "target": "Order"}]}}),
        json!({"op": "dropRow", "nodeId": "Order", "rowId": "lines"}),
        json!({"op": "patch", "patch": {"removeEdges": ["e9"]}}),
    ];
    for write in &writes {
        for read in &reads {
            ask(&mut session, read);
        }
        let done = ask(&mut session, write);
        assert_eq!(done["ok"], true, "{write} {done}");
        let answers: Vec<Value> = reads.iter().map(|r| ask(&mut session, r)).collect();
        let snapshot = ask(&mut session, &json!({"op": "export"}))["snapshot"].clone();
        let mut fresh = EngineSession::default();
        let loaded = ask(&mut fresh, &json!({"op": "load", "snapshot": snapshot}));
        assert_eq!(loaded["ok"], true, "{loaded}");
        for (read, mine) in reads.iter().zip(&answers) {
            assert_eq!(mine, &ask(&mut fresh, read), "after {write}: {read}");
        }
        if write["op"] == "liftRow" {
            assert!(
                answers[4].to_string().contains("has-lines"),
                "{}",
                answers[4]
            );
        }
    }
    // The change log cannot say a lift: a replica from before it is told to take the whole graph again.
    let since = ask(&mut session, &json!({"op": "changesSince", "sequence": 0}));
    assert_eq!(since["resync"], true, "{since}");
}
