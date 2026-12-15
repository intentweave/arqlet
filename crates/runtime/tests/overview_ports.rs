//! Provisional (#532, ADR 0034 section 14, the second step): `leafShape: "ports"` draws the leaves of the overview as boxes sized by their
//! rows, with the graph's declared ports on the box sides and the edges attached to them. The expected values are written by hand from the
//! graph below and the model's constants (ROW_PADDING 10, ROW_GAP 4), not taken from a run of the engine.
use arqlet_runtime::dispatch;
use arqlet_runtime::engine_session::EngineSession;
use arqlet_runtime::overview::OverviewSession;
use arqlet_runtime::shared_views::SharedViewStore;
use serde_json::{json, Value};

/// The graph of the boxes tests (a container `c` of `a`, `b`, `d`, `e`, a root `o`; seven edges) with ports and bindings.
fn graph() -> Value {
    let mut g = plain_graph();
    g["ports"] = json!([
        {"id": "pa1", "nodeId": "a", "side": "right", "offset": 0.5, "row": "r1"},
        {"id": "pa2", "nodeId": "a", "side": "right", "offset": 0.5, "row": "r2"},
        {"id": "pb1", "nodeId": "b", "side": "left", "offset": 0.25},
        {"id": "pd1", "nodeId": "d", "side": "top", "offset": 0.5},
    ]);
    g["edgePorts"] = json!([
        {"edgeId": "e1", "sourcePort": "pa1", "targetPort": "pb1"},
        {"edgeId": "e2", "sourcePort": "pa2", "targetPort": "pb1"},
        {"edgeId": "e5", "targetPort": "pa1"},
        {"edgeId": "e7", "sourcePort": "pa2"},
    ]);
    g
}

fn plain_graph() -> Value {
    let node = |id: &str, parent: Option<&str>| json!({"id": id, "kind": "fn", "label": id, "parentId": parent});
    let edge =
        |id: &str, s: &str, t: &str| json!({"id": id, "kind": "call", "source": s, "target": t});
    json!({
        "nodes": [node("c", None), node("a", Some("c")), node("b", Some("c")), node("d", Some("c")),
                  node("e", Some("c")), node("o", None)],
        "edges": [edge("e1", "a", "b"), edge("e2", "a", "b"), edge("e3", "b", "a"), edge("e4", "b", "d"),
                  edge("e5", "d", "a"), edge("e6", "e", "e"), edge("e7", "a", "o")],
    })
}

fn rows() -> Value {
    json!({
        "a": [{"id": "r1", "width": 80, "height": 20}, {"id": "r2", "width": 100, "height": 20}],
        "b": [{"id": "r3", "width": 20, "height": 4}],
    })
}

fn request(extra: Value) -> Value {
    let mut r = json!({"op": "overview", "graph": graph(), "options": {"communities": 0},
        "leafShape": "ports", "nodeRows": rows()});
    for (k, v) in extra.as_object().unwrap() {
        r[k] = v.clone();
    }
    r
}

fn run(request: &Value) -> Value {
    serde_json::from_str(&dispatch(&request.to_string())).unwrap()
}

fn answer(request: &Value) -> Value {
    let response = run(request);
    assert_eq!(response["ok"], true, "{response}");
    response["overview"].clone()
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|i| i.as_str().unwrap().to_string())
        .collect()
}

fn ids(o: &Value) -> Vec<String> {
    strings(&o["ids"])
}

fn at(o: &Value, id: &str) -> usize {
    ids(o)
        .iter()
        .position(|i| i == id)
        .unwrap_or_else(|| panic!("{id} is not shown"))
}

fn num(v: &Value) -> f64 {
    v.as_f64().unwrap()
}

type Edge = (String, String, String, String, u64);

/// The edges of an answer as (source, target, source port, target port, weight), `-` for no port, sorted.
fn edges(o: &Value) -> Vec<Edge> {
    let names = ids(o);
    let ports = o
        .get("ports")
        .map(|p| strings(&p["ids"]))
        .unwrap_or_default();
    let port = |column: &str, k: usize| -> String {
        match o.get("ports") {
            None => "-".into(),
            Some(p) => match p[column][k].as_i64().unwrap() {
                -1 => "-".into(),
                i => ports[i as usize].clone(),
            },
        }
    };
    let mut out: Vec<Edge> = o["edges"]
        .as_array()
        .unwrap()
        .chunks(2)
        .enumerate()
        .map(|(k, p)| {
            (
                names[p[0].as_u64().unwrap() as usize].clone(),
                names[p[1].as_u64().unwrap() as usize].clone(),
                port("edgeSource", k),
                port("edgeTarget", k),
                o.get("edgeWeight").map_or(1, |w| w[k].as_u64().unwrap()),
            )
        })
        .collect();
    out.sort();
    out
}

fn edge(s: &str, t: &str, sp: &str, tp: &str, w: u64) -> Edge {
    (s.into(), t.into(), sp.into(), tp.into(), w)
}

fn half_diagonal(w: f64, h: f64) -> f64 {
    (((w * w + h * h).sqrt() / 2.) * 100.).round() / 100.
}

// Criterion 1.
#[test]
fn boxes_are_sized_by_their_rows() {
    let o = answer(&request(json!({})));
    let sizes = [
        ("a", 120., 64.),
        ("b", 40., 24.),
        ("d", 40., 24.),
        ("e", 40., 24.),
        ("o", 40., 24.),
    ];
    for (leaf, w, h) in sizes {
        let i = at(&o, leaf);
        assert_eq!(num(&o["boxWidth"][i]), w, "{leaf}");
        assert_eq!(num(&o["boxHeight"][i]), h, "{leaf}");
        assert_eq!(num(&o["r"][i]), half_diagonal(w, h), "{leaf}");
    }
    assert_eq!(num(&o["r"][at(&o, "a")]), 68.0);
    assert_eq!(num(&o["boxWidth"][at(&o, "c")]), 0.);
    assert_eq!(num(&o["boxHeight"][at(&o, "c")]), 0.);
    assert_eq!(o["stats"]["overlaps"], 0);
    // Leaves without rows take the option's size; a leaf with rows does not.
    let o = answer(&request(
        json!({"options": {"communities": 0, "boxWidth": 60, "boxHeight": 10}}),
    ));
    for leaf in ["d", "e", "o"] {
        let i = at(&o, leaf);
        assert_eq!(
            (num(&o["boxWidth"][i]), num(&o["boxHeight"][i])),
            (60., 10.)
        );
    }
    let a = at(&o, "a");
    assert_eq!(
        (num(&o["boxWidth"][a]), num(&o["boxHeight"][a])),
        (120., 64.)
    );
}

// Criterion 2.
#[test]
fn declared_ports_sit_on_the_box_sides() {
    let o = answer(&request(json!({})));
    let p = &o["ports"];
    assert_eq!(strings(&p["ids"]), ["pa1", "pa2", "pb1", "pd1"]);
    assert_eq!(strings(&p["side"]), ["right", "right", "left", "top"]);
    let centre = |id: &str| {
        let i = at(&o, id);
        (num(&o["x"][i]), num(&o["y"][i]))
    };
    let owner: Vec<&str> = p["node"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| o["ids"][n.as_u64().unwrap() as usize].as_str().unwrap())
        .collect();
    assert_eq!(owner, ["a", "a", "b", "d"]);
    let (a, b, d) = (centre("a"), centre("b"), centre("d"));
    let want = [
        (a.0 + 60., a.1 - 12.),
        (a.0 + 60., a.1 + 12.),
        (b.0 - 20., b.1 - 6.),
        (d.0, d.1 - 12.),
    ];
    for (k, (x, y)) in want.into_iter().enumerate() {
        assert!((num(&p["x"][k]) - x).abs() <= 0.011, "x of port {k}");
        assert!((num(&p["y"][k]) - y).abs() <= 0.011, "y of port {k}");
    }
}

// Criterion 3.
#[test]
fn edges_attach_to_ports_and_keep_direction() {
    let o = answer(&request(json!({})));
    let want = vec![
        edge("a", "b", "pa1", "pb1", 1),
        edge("a", "b", "pa2", "pb1", 1),
        edge("a", "o", "pa2", "-", 1),
        edge("b", "a", "-", "-", 1),
        edge("b", "d", "-", "-", 1),
        edge("d", "a", "-", "pa1", 1),
        edge("e", "e", "-", "-", 1),
    ];
    assert_eq!(edges(&o), want);
    assert_eq!(o["stats"]["edges"], 7);
    assert_eq!(edges(&o).iter().map(|e| e.4).sum::<u64>(), 7);
    // Without bindings the parallel pair is one edge with weight 2, as at level 2.
    let mut g = graph();
    g["edgePorts"] = json!([]);
    let o = answer(&request(json!({"graph": g})));
    assert_eq!(edges(&o).len(), 6);
    assert!(edges(&o).contains(&edge("a", "b", "-", "-", 2)));
    assert!(o["ports"]["edgeSource"]
        .as_array()
        .unwrap()
        .iter()
        .all(|p| p == -1));
    // The same request for any number of threads.
    assert_eq!(
        answer(&request(json!({"threads": 4}))),
        answer(&request(json!({"threads": 1})))
    );
}

// Criterion 4 (a).
#[test]
fn rows_of_the_default_size_give_the_boxes_arrangement() {
    let default_rows: Value = ["a", "b", "d", "e", "o"]
        .iter()
        .map(|n| {
            (
                n.to_string(),
                json!([{"id": "r", "width": 20, "height": 4}]),
            )
        })
        .collect::<serde_json::Map<_, _>>()
        .into();
    let g = plain_graph();
    let level2 = answer(&request(
        json!({"graph": g, "leafShape": "box", "nodeRows": null}),
    ));
    let mut level3 = answer(&request(json!({"graph": g, "nodeRows": default_rows})));
    // The whole answer (the rows of #830 apart), and no `ports` without a declared port.
    level3.as_object_mut().unwrap().remove("rows");
    assert_eq!(level3, level2);
    // A graph with plain ports and no bindings: the whole answer minus `ports`.
    let mut with_ports = plain_graph();
    with_ports["ports"] = json!([
        {"id": "pb1", "nodeId": "b", "side": "left", "offset": 0.25},
        {"id": "pd1", "nodeId": "d", "side": "top", "offset": 0.5},
    ]);
    let level2 = answer(&request(
        json!({"graph": with_ports, "leafShape": "box", "nodeRows": null}),
    ));
    let mut level3 = answer(&request(
        json!({"graph": with_ports, "nodeRows": default_rows}),
    ));
    assert!(level3["ports"]["ids"].as_array().unwrap().len() == 2);
    level3.as_object_mut().unwrap().remove("ports");
    level3.as_object_mut().unwrap().remove("rows");
    assert_eq!(level3, level2);
}

// Criterion 4 (b). A relation between two runs (carried against fresh), not a value written by hand.
#[test]
fn boxes_carry_into_ports_and_rows() {
    let mut session = EngineSession::new();
    let first = session.run_value(&request(json!({"leafShape": "box", "nodeRows": null})));
    assert_eq!(first["ok"], true, "{first}");
    let before = first["overview"].clone();
    let ask = json!({"op": "overview", "options": {"communities": 0}, "leafShape": "ports",
        "nodeRows": rows(), "start": {"carry": true}});
    let second = session.run_value(&ask);
    assert_eq!(second["ok"], true, "{second}");
    let after = &second["overview"];
    assert_eq!(ids(after), ids(&before));
    assert_eq!(after["stats"]["overlaps"], 0);
    let c = at(after, "c");
    for m in ["a", "b", "d", "e"] {
        let i = at(after, m);
        let d = (num(&after["x"][i]) - num(&after["x"][c]))
            .hypot(num(&after["y"][i]) - num(&after["y"][c]));
        assert!(d + num(&after["r"][i]) <= num(&after["r"][c]) + 0.05, "{m}");
    }
    // Continuity is not worse than a layout from nothing.
    let moved = |o: &Value| -> f64 {
        ["b", "d", "e"]
            .iter()
            .map(|m| {
                let (i, j) = (at(o, m), at(&before, m));
                (num(&o["x"][i]) - num(&before["x"][j]))
                    .hypot(num(&o["y"][i]) - num(&before["y"][j]))
            })
            .sum()
    };
    let fresh = answer(&request(json!({})));
    assert!(
        moved(after) <= moved(&fresh) + 1e-9,
        "{} > {}",
        moved(after),
        moved(&fresh)
    );
}

// Criterion 5.
#[test]
fn unset_disc_and_box_are_unchanged_and_without_ports() {
    let plain = answer(&json!({"op": "overview", "graph": graph(), "options": {"communities": 0}}));
    assert_eq!(
        answer(
            &json!({"op": "overview", "graph": graph(), "options": {"communities": 0}, "leafShape": "disc"})
        ),
        plain
    );
    assert!(plain.get("ports").is_none() && plain.get("boxWidth").is_none());
    let boxes = answer(
        &json!({"op": "overview", "graph": graph(), "options": {"communities": 0}, "leafShape": "box"}),
    );
    assert!(boxes.get("ports").is_none());
    // A graph without ports and without rows: level 3 is the boxes answer.
    let g = plain_graph();
    let plain_boxes = answer(
        &json!({"op": "overview", "graph": g, "options": {"communities": 0}, "leafShape": "box"}),
    );
    let plain_ports = answer(
        &json!({"op": "overview", "graph": g, "options": {"communities": 0}, "leafShape": "ports"}),
    );
    assert_eq!(plain_ports, plain_boxes);
}

// Criterion 6.
#[test]
fn a_session_and_a_lens_view_answer_as_dispatch_does() {
    let direct = answer(&request(json!({})));
    let mut session = EngineSession::new();
    let got = session.run_value(&request(json!({})));
    assert_eq!(got["overview"], direct);
    let lenses = json!({"pair": {"groups": {"a": ["g"], "b": ["g"], "d": ["h"], "e": ["h"]}}});
    let store = SharedViewStore::default();
    let opened: Value = serde_json::from_str(
        &store.open_source(&json!({"graph": graph(), "lenses": lenses}).to_string()),
    )
    .unwrap();
    assert_eq!(opened["ok"], true, "{opened}");
    let source = opened["source"].as_u64().unwrap();
    let view: Value = serde_json::from_str(&store.open_view(source, r#"{"lens":"pair"}"#)).unwrap();
    let view = view["view"].as_u64().unwrap();
    let ask = json!({"op": "overview", "options": {"communities": 0}, "leafShape": "ports", "nodeRows": rows()});
    let mut got: Value = serde_json::from_str(&store.view_run(view, &ask.to_string())).unwrap();
    assert_eq!(got["ok"], true, "{got}");
    for key in ["sourceRevision", "viewKey", "caughtUp"] {
        got.as_object_mut().unwrap().remove(key);
    }
    let mut want_request = ask.clone();
    want_request["lens"] = json!("pair");
    want_request["lenses"] = lenses;
    want_request["graph"] = graph();
    let mut want = OverviewSession::default().run(&want_request, 1);
    for a in [&mut got, &mut want] {
        a["overview"]["version"] = Value::Null;
    }
    assert_eq!(got, want);
    let o = &got["overview"];
    assert_eq!(strings(&o["ports"]["ids"]), ["pa1", "pa2", "pb1", "pd1"]);
    assert_eq!(num(&o["boxWidth"][at(o, "a")]), 120.);
}

// Criterion 7.
#[test]
fn bad_requests_are_refused_with_the_key_or_id_named() {
    let refused = |extra: Value, what: &str| {
        let r = run(&request(extra));
        assert_eq!(r["ok"], false, "{r}");
        assert!(r["error"].as_str().unwrap().contains(what), "{r}");
    };
    refused(
        json!({"nodeRows": {"zz": [{"id": "r", "width": 1, "height": 1}]}}),
        "zz",
    );
    refused(
        json!({"nodeRows": {"c": [{"id": "r", "width": 1, "height": 1}]}}),
        "c",
    );
    refused(
        json!({"nodeRows": {"d": [{"id": "r", "width": 0, "height": 1}]}}),
        "d",
    );
    refused(
        json!({"nodeRows": {"d": [{"id": "r", "width": 1, "height": -1}]}}),
        "height",
    );
    refused(
        json!({"nodeRows": {"d": [{"id": "r", "width": 1, "height": 1}, {"id": "r", "width": 1, "height": 1}]}}),
        "r",
    );
    // A row port on the top, and a row port to a row the node does not have.
    let mut top = graph();
    top["ports"][0]["side"] = json!("top");
    refused(json!({"graph": top}), "pa1");
    let mut missing = graph();
    missing["ports"][0]["row"] = json!("nope");
    refused(json!({"graph": missing}), "pa1");
    refused(
        json!({"options": {"communities": 0, "nodeRadius": 5}}),
        "nodeRadius",
    );
    refused(json!({"edgeIds": true}), "edgeIds");
}

// Criterion 7, the cut.
#[test]
fn a_shut_container_lifts_its_edges_without_ports() {
    let mut g = graph();
    g["ports"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": "po", "nodeId": "o", "side": "left", "offset": 0.5}));
    g["edgePorts"][3]["targetPort"] = json!("po");
    let o = answer(&request(json!({"graph": g, "nodeBudget": 2})));
    assert_eq!(ids(&o).len(), 2);
    assert_eq!(strings(&o["ports"]["ids"]), ["po"]);
    assert_eq!(edges(&o), vec![edge("c", "o", "-", "-", 1)]);
    // Opened, the port is on the edge again.
    let o = answer(&request(
        json!({"graph": g, "nodeBudget": 2, "expand": ["c"]}),
    ));
    assert!(
        edges(&o).contains(&edge("a", "o", "pa2", "po", 1)),
        "{:?}",
        edges(&o)
    );
}

fn raw_edges(o: &Value) -> Vec<(String, String, i64, i64, u64)> {
    let names = ids(o);
    o["edges"]
        .as_array()
        .unwrap()
        .chunks(2)
        .enumerate()
        .map(|(k, p)| {
            (
                names[p[0].as_u64().unwrap() as usize].clone(),
                names[p[1].as_u64().unwrap() as usize].clone(),
                o["ports"]["edgeSource"][k].as_i64().unwrap(),
                o["ports"]["edgeTarget"][k].as_i64().unwrap(),
                o.get("edgeWeight").map_or(1, |w| w[k].as_u64().unwrap()),
            )
        })
        .collect()
}

#[test]
fn a_row_port_on_a_leaf_without_rows_is_a_plain_side_port_and_never_refuses() {
    let mut g = graph();
    g["ports"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": "pd2", "nodeId": "d", "side": "left", "offset": 0.25, "row": "x"}));
    // `d` has no rows in `nodeRows` (not filled yet): the port sits at its offset on the left side of the default box.
    let o = answer(&request(json!({"graph": g})));
    let k = strings(&o["ports"]["ids"])
        .iter()
        .position(|p| p == "pd2")
        .unwrap();
    let i = at(&o, "d");
    assert!((num(&o["ports"]["x"][k]) - (num(&o["x"][i]) - 20.)).abs() <= 0.011);
    assert!((num(&o["ports"]["y"][k]) - (num(&o["y"][i]) - 12. + 6.)).abs() <= 0.011);
    // Hidden by a cut, it does not refuse either.
    answer(&request(json!({"graph": g, "nodeBudget": 2})));
    // A leaf with an empty list of rows is a default box too.
    let o = answer(&request(
        json!({"graph": g, "nodeRows": {"d": [], "a": rows()["a"]}}),
    ));
    assert_eq!(num(&o["boxWidth"][at(&o, "d")]), 40.);
    // A row port on a leaf that has rows and not that row is refused, naming the port.
    let r = run(&request(
        json!({"graph": g, "nodeRows": {"d": [{"id": "y", "width": 5, "height": 5}], "a": rows()["a"]}}),
    ));
    assert_eq!(r["ok"], false);
    assert!(r["error"].as_str().unwrap().contains("pd2"), "{r}");
}

#[test]
fn a_port_of_another_node_is_refused_and_the_overview_would_not_attach_it() {
    let mut g = graph();
    // `e1` runs a -> b; `pd1` is on `d`. The graph validation refuses it (the overview's own check, giving -1, is a second line).
    g["edgePorts"][0] = json!({"edgeId": "e1", "sourcePort": "pd1", "targetPort": "pb1"});
    let r = run(&request(json!({"graph": g})));
    assert_eq!(r["ok"], false, "{r}");
    assert!(r["error"].as_str().unwrap().contains("another node"), "{r}");
}

#[test]
fn edges_with_one_pair_of_ports_keep_the_order_of_their_first_edge() {
    let mut g = graph();
    g["edgePorts"][0] = json!({"edgeId": "e1", "sourcePort": "pa2", "targetPort": "pb1"});
    g["edgePorts"][1] = json!({"edgeId": "e2", "sourcePort": "pa1", "targetPort": "pb1"});
    let o = answer(&request(json!({"graph": g})));
    let ports = strings(&o["ports"]["ids"]);
    let ab: Vec<(String, String)> = raw_edges(&o)
        .into_iter()
        .filter(|e| e.0 == "a" && e.1 == "b")
        .map(|e| (ports[e.2 as usize].clone(), ports[e.3 as usize].clone()))
        .collect();
    // pa2 comes first although pa1 is listed first among the ports.
    assert_eq!(
        ab,
        [
            ("pa2".to_string(), "pb1".to_string()),
            ("pa1".to_string(), "pb1".to_string())
        ]
    );
}

#[test]
fn parallel_edges_on_one_pair_of_ports_are_one_edge_with_a_count() {
    let mut g = graph();
    g["edgePorts"][1] = json!({"edgeId": "e2", "sourcePort": "pa1", "targetPort": "pb1"});
    let o = answer(&request(json!({"graph": g})));
    assert!(
        edges(&o).contains(&edge("a", "b", "pa1", "pb1", 2)),
        "{:?}",
        edges(&o)
    );
    assert_eq!(edges(&o).iter().map(|e| e.4).sum::<u64>(), 7);
}

#[test]
fn a_self_loop_attaches_to_its_port() {
    let mut g = graph();
    g["ports"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": "pe", "nodeId": "e", "side": "bottom", "offset": 0.5}));
    g["edgePorts"]
        .as_array_mut()
        .unwrap()
        .push(json!({"edgeId": "e6", "sourcePort": "pe", "targetPort": "pe"}));
    let o = answer(&request(json!({"graph": g})));
    assert!(
        edges(&o).contains(&edge("e", "e", "pe", "pe", 1)),
        "{:?}",
        edges(&o)
    );
}

#[test]
fn a_port_offset_outside_the_side_never_gives_a_non_finite_place() {
    let mut g = graph();
    g["ports"][2]["offset"] = json!(1e300);
    let r = run(&request(json!({"graph": g})));
    if r["ok"] == true {
        let p = &r["overview"]["ports"];
        for k in ["x", "y"] {
            assert!(p[k]
                .as_array()
                .unwrap()
                .iter()
                .all(|v| v.as_f64().is_some_and(f64::is_finite)));
        }
    } else {
        assert!(r["error"].as_str().unwrap().contains("pb1"), "{r}");
    }
}

#[test]
fn positions_only_is_answered_whole_at_level_3() {
    let ask = request(json!({"positionsOnly": true}));
    let o = answer(&ask);
    assert!(o.get("positionsOnly").is_none());
    assert_eq!(strings(&o["ports"]["ids"]).len(), 4);
    let mut session = EngineSession::new();
    assert_eq!(session.run_value(&request(json!({})))["ok"], true);
    let again = session.run_value(
        &json!({"op": "overview", "options": {"communities": 0}, "leafShape": "ports",
        "nodeRows": rows(), "positionsOnly": true, "start": {"carry": true}}),
    );
    assert_eq!(again["ok"], true, "{again}");
    assert!(again["overview"].get("positionsOnly").is_none());
    assert_eq!(strings(&again["overview"]["ports"]["ids"]).len(), 4);
}

#[test]
fn boxes_then_ports_then_boxes_in_one_session() {
    let mut session = EngineSession::new();
    assert_eq!(
        session.run_value(&request(json!({"leafShape": "box", "nodeRows": null})))["ok"],
        true
    );
    let carry = |extra: Value| {
        let mut r =
            json!({"op": "overview", "options": {"communities": 0}, "start": {"carry": true}});
        for (k, v) in extra.as_object().unwrap() {
            r[k] = v.clone();
        }
        r
    };
    let ports = session.run_value(&carry(json!({"leafShape": "ports", "nodeRows": rows()})));
    assert_eq!(ports["ok"], true, "{ports}");
    assert_eq!(edges(&ports["overview"]).len(), 7);
    let boxes = session.run_value(&carry(json!({"leafShape": "box"})));
    assert_eq!(boxes["ok"], true, "{boxes}");
    let o = &boxes["overview"];
    assert!(o.get("ports").is_none());
    assert_eq!(num(&o["boxWidth"][at(o, "a")]), 40.);
    assert_eq!(edges(o).len(), 6);
    assert!(edges(o).contains(&edge("a", "b", "-", "-", 2)));
}
