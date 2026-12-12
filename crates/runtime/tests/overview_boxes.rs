//! Provisional (#532, ADR 0034 section 14, the first step): `leafShape: "box"` draws the leaves of the overview as boxes without ports or
//! rows. The expected edges and sizes are written by hand from the graph below, not taken from a second run of the engine.
use arqlet_runtime::dispatch;
use arqlet_runtime::engine_session::EngineSession;
use arqlet_runtime::overview::OverviewSession;
use arqlet_runtime::shared_views::SharedViewStore;
use serde_json::{json, Value};
use std::collections::BTreeMap;

/// A container `c` of `a`, `b`, `d`, `e`, a root `o` beside it; `a->b` twice, `b->a`, the cycle `a, b, d`, the self-loop `e->e`
/// and `a->o`: seven edges.
fn graph() -> Value {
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

fn request(extra: Value) -> Value {
    let mut r = json!({"op": "overview", "graph": graph(), "options": {"communities": 0}});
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

fn ids(o: &Value) -> Vec<String> {
    o["ids"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i.as_str().unwrap().to_string())
        .collect()
}

fn at(o: &Value, id: &str) -> usize {
    ids(o)
        .iter()
        .position(|i| i == id)
        .unwrap_or_else(|| panic!("{id} is not shown"))
}

/// The edges of an answer as (source id, target id) with their weight (1 without `edgeWeight`).
fn edges(o: &Value) -> BTreeMap<(String, String), u64> {
    let names = ids(o);
    let mut out = BTreeMap::new();
    for (k, p) in o["edges"].as_array().unwrap().chunks(2).enumerate() {
        let pair = (
            names[p[0].as_u64().unwrap() as usize].clone(),
            names[p[1].as_u64().unwrap() as usize].clone(),
        );
        let weight = o.get("edgeWeight").map_or(1, |w| w[k].as_u64().unwrap());
        assert!(
            out.insert(pair.clone(), weight).is_none(),
            "{pair:?} appears twice"
        );
    }
    out
}

fn expected() -> BTreeMap<(String, String), u64> {
    [
        ("a", "b", 2),
        ("b", "a", 1),
        ("b", "d", 1),
        ("d", "a", 1),
        ("e", "e", 1),
        ("a", "o", 1),
    ]
    .into_iter()
    .map(|(s, t, w)| ((s.to_string(), t.to_string()), w))
    .collect()
}

fn half_diagonal(w: f64, h: f64) -> f64 {
    (((w * w + h * h).sqrt() / 2.) * 100.).round() / 100.
}

#[test]
fn leaves_are_boxes_of_the_default_size_and_containers_stay_discs() {
    let o = answer(&request(json!({"leafShape": "box"})));
    for leaf in ["a", "b", "d", "e", "o"] {
        let i = at(&o, leaf);
        assert_eq!(o["boxWidth"][i], 40.0, "{leaf}");
        assert_eq!(o["boxHeight"][i], 24.0, "{leaf}");
        assert_eq!(
            o["r"][i].as_f64().unwrap(),
            half_diagonal(40., 24.),
            "{leaf}"
        );
    }
    let c = at(&o, "c");
    assert_eq!(o["boxWidth"][c], 0.0);
    assert_eq!(o["boxHeight"][c], 0.0);
    assert_eq!(o["stats"]["overlaps"], 0);
    // No routed drawing: only the overview's own arrays (straight edges are index pairs).
    for key in ["routes", "ports", "rows", "points", "bends"] {
        assert!(o.get(key).is_none(), "{key}");
    }
    // Another size.
    let o = answer(&request(
        json!({"leafShape": "box", "options": {"communities": 0, "boxWidth": 60, "boxHeight": 10}}),
    ));
    let a = at(&o, "a");
    assert_eq!(
        (o["boxWidth"][a].as_f64(), o["boxHeight"][a].as_f64()),
        (Some(60.), Some(10.))
    );
    assert_eq!(o["r"][a].as_f64().unwrap(), half_diagonal(60., 10.));
}

#[test]
fn edges_keep_direction_and_parallel_edges_become_one_with_a_count() {
    let o = answer(&request(json!({"leafShape": "box"})));
    assert_eq!(edges(&o), expected());
    assert_eq!(o["stats"]["edges"], 6);
    assert_eq!(edges(&o).values().sum::<u64>(), 7);
    // Threads do not change the answer.
    assert_eq!(
        answer(&request(json!({"leafShape": "box", "threads": 4}))),
        o
    );
}

#[test]
fn an_edge_out_of_a_shut_container_keeps_its_direction() {
    let o = answer(&request(json!({"leafShape": "box", "nodeBudget": 2})));
    assert_eq!(ids(&o).len(), 2);
    let e = edges(&o);
    assert_eq!(
        e.get(&("c".to_string(), "o".to_string())),
        Some(&1),
        "{e:?}"
    );
    assert_eq!(e.len(), 1, "{e:?}");
    assert_eq!(o["boxWidth"][at(&o, "c")], 0.0);
    assert_eq!(o["boxWidth"][at(&o, "o")], 40.0);
}

#[test]
fn explicit_edge_data_false_is_honoured() {
    let o = answer(&request(json!({"leafShape": "box", "edgeData": false})));
    assert!(o.get("edgeWeight").is_none() && o.get("edgeKind").is_none());
    assert_eq!(
        edges(&o).keys().collect::<Vec<_>>(),
        expected().keys().collect::<Vec<_>>()
    );
}

#[test]
fn unset_disc_and_null_answer_as_before() {
    let plain = answer(&request(json!({})));
    assert_eq!(answer(&request(json!({"leafShape": "disc"}))), plain);
    assert_eq!(answer(&request(json!({"leafShape": null}))), plain);
    for key in ["boxWidth", "boxHeight", "edgeWeight", "edgeKind"] {
        assert!(plain.get(key).is_none(), "{key}");
    }
    // Without the option the seven edges stay seven.
    assert_eq!(plain["edges"].as_array().unwrap().len(), 14);
    assert_eq!(plain["stats"]["edges"], 7);
}

#[test]
fn a_session_opens_a_container_as_boxes_and_directions_outside_carry() {
    let mut session = EngineSession::new();
    let first = session.run_value(&request(json!({"nodeBudget": 2})));
    assert_eq!(first["ok"], true, "{first}");
    let before = first["overview"].clone();
    let second = session.run_value(
        &json!({"op": "overview", "options": {"communities": 0}, "leafShape": "box",
        "nodeBudget": 2, "expand": ["c"], "start": {"carry": true}}),
    );
    assert_eq!(second["ok"], true, "{second}");
    let after = &second["overview"];
    assert_eq!(edges(after), expected());
    // The level packs again, as `expand` does for discs, so places are not held exactly (the container grows): what is carried is the
    // direction from the container to the node outside, and the nodes stay apart.
    let (b_o, a_o) = (at(&before, "o"), at(after, "o"));
    let (b_c, a_c) = (at(&before, "c"), at(after, "c"));
    let angle = |o: &Value, c: usize, n: usize| {
        (o["y"][n].as_f64().unwrap() - o["y"][c].as_f64().unwrap())
            .atan2(o["x"][n].as_f64().unwrap() - o["x"][c].as_f64().unwrap())
    };
    let diff = angle(&before, b_c, b_o) - angle(after, a_c, a_o);
    // Wrapped into [-pi, pi): near the cut of atan2 the raw difference is about 2 pi for a tiny turn.
    let turned = ((diff + std::f64::consts::PI).rem_euclid(2. * std::f64::consts::PI)
        - std::f64::consts::PI)
        .abs();
    assert!(turned < 0.05, "o turned by {turned} rad around c");
    // Members lie inside the disc of `c`; no two overlap.
    assert_eq!(after["stats"]["overlaps"], 0);
    for m in ["a", "b", "d", "e"] {
        let i = at(after, m);
        let d = (after["x"][i].as_f64().unwrap() - after["x"][a_c].as_f64().unwrap())
            .hypot(after["y"][i].as_f64().unwrap() - after["y"][a_c].as_f64().unwrap());
        assert!(
            d + after["r"][i].as_f64().unwrap() <= after["r"][a_c].as_f64().unwrap() + 0.05,
            "{m}"
        );
        assert_eq!(after["boxWidth"][i], 40.0);
    }
}

#[test]
fn boxes_continue_from_the_places_of_a_disc_overview() {
    let mut session = EngineSession::new();
    let first = session.run_value(&request(json!({})));
    assert_eq!(first["ok"], true);
    let ask = json!({"op": "overview", "options": {"communities": 0}, "leafShape": "box", "start": {"carry": true}});
    let second = session.run_value(&ask);
    assert_eq!(second["ok"], true, "{second}");
    let o = &second["overview"];
    assert_eq!(edges(o), expected());
    assert_eq!(o["stats"]["overlaps"], 0);
    // A session of its own that did the same agrees.
    let mut other = EngineSession::new();
    other.run_value(&request(json!({})));
    let again = other.run_value(&ask);
    assert_eq!(&again["overview"], o);
}

#[test]
fn a_lens_view_answers_as_a_session_with_the_lens() {
    let lenses = json!({"pair": {"groups": {"a": ["g"], "b": ["g"], "d": ["h"], "e": ["h"]}}});
    let store = SharedViewStore::default();
    let opened: Value = serde_json::from_str(
        &store.open_source(&json!({"graph": graph(), "lenses": lenses}).to_string()),
    )
    .unwrap();
    assert_eq!(opened["ok"], true, "{opened}");
    let source = opened["source"].as_u64().unwrap();
    let view: Value = serde_json::from_str(&store.open_view(source, r#"{"lens":"pair"}"#)).unwrap();
    assert_eq!(view["ok"], true, "{view}");
    let view = view["view"].as_u64().unwrap();
    let ask = json!({"op": "overview", "options": {"communities": 0}, "leafShape": "box"});
    let mut got: Value = serde_json::from_str(&store.view_run(view, &ask.to_string())).unwrap();
    assert_eq!(got["ok"], true, "{got}");
    for key in ["sourceRevision", "viewKey", "caughtUp"] {
        got.as_object_mut().unwrap().remove(key);
    }
    let mut session = OverviewSession::default();
    let mut request = ask.clone();
    request["lens"] = json!("pair");
    request["lenses"] = lenses;
    request["graph"] = graph();
    let mut want = session.run(&request, 1);
    for a in [&mut got, &mut want] {
        a["overview"]["version"] = Value::Null;
    }
    assert_eq!(got, want);
    let o = &got["overview"];
    assert_eq!(o["boxWidth"][at(o, "a")], 40.0);
    assert_eq!(edges(o)[&("a".to_string(), "b".to_string())], 2);
}

#[test]
fn bad_requests_are_refused_with_the_key_named() {
    let refused = |extra: Value, key: &str| {
        let r = run(&request(extra));
        assert_eq!(r["ok"], false, "{r}");
        assert!(r["error"].as_str().unwrap().contains(key), "{r}");
    };
    refused(json!({"leafShape": "square"}), "leafShape");
    refused(json!({"leafShape": 3}), "leafShape");
    refused(
        json!({"leafShape": "box", "options": {"boxWidth": 0}}),
        "boxWidth",
    );
    refused(
        json!({"leafShape": "box", "options": {"boxHeight": "x"}}),
        "boxHeight",
    );
    refused(json!({"options": {"boxWidth": 10}}), "boxWidth");
    refused(
        json!({"leafShape": "box", "options": {"nodeRadius": 5}}),
        "nodeRadius",
    );
    refused(json!({"leafShape": "box", "edgeIds": true}), "edgeIds");
}

#[test]
fn a_node_budget_keeps_direction_and_counts_on_a_wider_case() {
    // A container `c` of `m0..m5` in a ring with a parallel pair and a self-loop, and `o` outside.
    let node = |id: &str, parent: Option<&str>| json!({"id": id, "kind": "fn", "label": id, "parentId": parent});
    let edge =
        |id: &str, s: &str, t: &str| json!({"id": id, "kind": "call", "source": s, "target": t});
    let mut nodes = vec![node("c", None), node("o", None)];
    for i in 0..6 {
        nodes.push(node(&format!("m{i}"), Some("c")));
    }
    let list = vec![
        edge("x0", "m0", "m1"),
        edge("x1", "m0", "m1"),
        edge("x2", "m1", "m2"),
        edge("x3", "m2", "m3"),
        edge("x4", "m3", "m4"),
        edge("x5", "m4", "m5"),
        edge("x6", "m5", "m0"),
        edge("x7", "m2", "o"),
        edge("x8", "m3", "o"),
        edge("x9", "o", "m5"),
        edge("x10", "m4", "m4"),
    ];
    let g = json!({"nodes": nodes, "edges": list});
    let ask = |budget: Option<u64>| {
        let mut r = json!({"op": "overview", "graph": g, "options": {"communities": 0}, "leafShape": "box"});
        if let Some(b) = budget {
            r["nodeBudget"] = json!(b);
        }
        answer(&r)
    };
    let key = |a: &str, b: &str| (a.to_string(), b.to_string());
    // Whole: the weights add up to the 11 edges, the parallel pair is one with 2 and the self-loop stays one.
    let whole = ask(None);
    let w = edges(&whole);
    assert_eq!(w.values().sum::<u64>(), 11);
    assert_eq!(w[&key("m0", "m1")], 2);
    assert_eq!(w[&key("m4", "m4")], 1);
    assert_eq!(whole["stats"]["edges"].as_u64().unwrap() as usize, w.len());
    // Shut: the two edges from members to `o` are one edge c->o with 2, `o->m5` is o->c, the inner ones are inside `c`.
    let shut = ask(Some(2));
    assert_eq!(ids(&shut).len(), 2);
    let s = edges(&shut);
    assert_eq!(s.get(&key("c", "o")), Some(&2), "{s:?}");
    assert_eq!(s.get(&key("o", "c")), Some(&1), "{s:?}");
    assert_eq!(shut["stats"]["edges"].as_u64().unwrap() as usize, s.len());
}

#[test]
fn threads_one_and_four_answer_byte_identically() {
    for extra in [
        json!({"leafShape": "box"}),
        json!({"leafShape": "box", "nodeBudget": 2}),
        json!({"leafShape": "box", "edgeData": false}),
    ] {
        let mut one = extra.clone();
        one["threads"] = json!(1);
        let mut four = extra.clone();
        four["threads"] = json!(4);
        assert_eq!(
            dispatch(&request(one).to_string()),
            dispatch(&request(four).to_string()),
            "{extra}"
        );
    }
}

#[test]
fn positions_only_after_another_leaf_shape_answers_full_data() {
    let mut session = EngineSession::new();
    let first = session.run_value(&request(json!({"edgeData": true})));
    assert_eq!(first["ok"], true, "{first}");
    let ask = json!({"op": "overview", "options": {"communities": 0},
        "leafShape": "box", "edgeData": true, "positionsOnly": true, "start": {"carry": true}});
    let second = session.run_value(&ask);
    assert_eq!(second["ok"], true, "{second}");
    let o = &second["overview"];
    assert!(o.get("positionsOnly").is_none(), "{o}");
    assert_eq!(edges(o), expected());
    assert_eq!(o["boxWidth"][at(o, "a")], 40.0);
    // The same leaf shape again may answer positions only.
    let third = session.run_value(&ask);
    assert_eq!(third["overview"]["positionsOnly"], true, "{third}");
}
