//! Provisional (ADR 0034, #356): named lenses (`lenses`, `lens`) in one request or one overview session.
use arqlet_runtime::dispatch;
use arqlet_runtime::overview::OverviewSession;
use serde_json::{json, Value};

fn graph() -> Value {
    let nodes: Vec<Value> = ["a", "b", "c", "d", "e"]
        .iter()
        .map(|id| json!({"id": id, "kind": "fn", "label": id, "parentId": null}))
        .collect();
    json!({"nodes": nodes, "edges": [
        {"id": "ab", "kind": "call", "source": "a", "target": "b"},
        {"id": "cd", "kind": "call", "source": "c", "target": "d"},
        {"id": "ae", "kind": "call", "source": "a", "target": "e"}]})
}

fn folders() -> Value {
    json!({"a": ["src"], "b": ["src"], "c": ["lib"], "d": ["lib"], "e": ["lib"]})
}

fn modules() -> Value {
    json!({"a": [{"id": "m:1", "label": "one"}], "b": [{"id": "m:2"}], "c": [{"id": "m:2"}],
           "d": [{"id": "m:1", "label": "one"}], "e": [{"id": "m:2"}]})
}

fn lenses() -> Value {
    json!({"folders": {"groups": folders()}, "modules": {"groups": modules()}})
}

fn stateless(request: Value) -> Value {
    serde_json::from_str(&dispatch(&request.to_string())).unwrap()
}

fn fresh(groups: Value) -> Value {
    stateless(
        json!({"op": "overview", "graph": graph(), "options": {"communities": 0, "groups": groups}}),
    )
}

#[test]
fn a_lens_is_its_groups() {
    for (name, groups) in [("folders", folders()), ("modules", modules())] {
        let by_lens = stateless(
            json!({"op": "overview", "graph": graph(), "lenses": lenses(), "lens": name,
            "options": {"communities": 0}}),
        );
        assert_eq!(by_lens["ok"], true, "{by_lens}");
        assert_eq!(by_lens, fresh(groups));
    }
}

#[test]
fn a_lens_is_groups_options_and_representation_together() {
    let preset: Value = serde_json::from_str(include_str!("../../../presets/auto.json")).unwrap();
    let mut config = preset["configSet"].clone();
    config["overview"] = json!({"rules": {"group": "collapsed"}});
    let lens = json!({"groups": modules(), "options": {"communities": 0, "gap": 12.0},
        "configSet": config, "intent": {"decisions": {"m:1": "collapsed"}}});
    let by_lens =
        stateless(json!({"op": "overview", "graph": graph(), "lenses": {"x": lens}, "lens": "x"}));
    assert_eq!(by_lens["ok"], true, "{by_lens}");
    let spelled = stateless(json!({"op": "overview", "graph": graph(),
        "options": {"communities": 0, "gap": 12.0, "groups": modules()},
        "configSet": config, "intent": {"decisions": {"m:1": "collapsed"}}}));
    assert_eq!(by_lens, spelled);
    // The request's other options merge; a key both give is refused.
    let merged = stateless(
        json!({"op": "overview", "graph": graph(), "lenses": {"x": lens}, "lens": "x",
        "options": {"padding": 3.0}}),
    );
    assert_eq!(merged["ok"], true, "{merged}");
    for clash in [
        json!({"options": {"gap": 1.0}}),
        json!({"options": {"groups": {}}}),
        json!({"intent": {"decisions": {}}}),
        json!({"configSet": config.clone()}),
    ] {
        let mut request =
            json!({"op": "overview", "graph": graph(), "lenses": {"x": lens}, "lens": "x"});
        for (k, v) in clash.as_object().unwrap() {
            request[k] = v.clone();
        }
        let r = stateless(request);
        assert_eq!(r["ok"], false, "{r}");
        assert!(
            r["error"]
                .as_str()
                .unwrap()
                .contains("give it in one place"),
            "{r}"
        );
    }
}

#[test]
fn a_bare_groups_definition_is_not_a_lens() {
    let r = stateless(
        json!({"op": "overview", "graph": graph(), "lenses": {"x": folders()}, "lens": "x"}),
    );
    assert_eq!(r["ok"], false);
    assert!(r["error"].as_str().unwrap().contains("not a lens"), "{r}");
}

#[test]
fn lenses_without_a_lens_change_nothing() {
    let plain =
        stateless(json!({"op": "overview", "graph": graph(), "options": {"communities": 0}}));
    let with = stateless(
        json!({"op": "overview", "graph": graph(), "lenses": lenses(), "options": {"communities": 0}}),
    );
    assert_eq!(plain, with);
}

#[test]
fn a_session_switches_without_the_graph() {
    let mut session = OverviewSession::default();
    let options = json!({"communities": 0});
    let first = session.run(
        &json!({"op": "overview", "graph": graph(), "lenses": lenses(), "lens": "folders", "options": options}),
        1,
    );
    assert_eq!(first, fresh(folders()));
    let mut ask = |lens: &str| {
        session.run(
            &json!({"op": "overview", "lens": lens, "options": {"communities": 0}}),
            1,
        )
    };
    let b = ask("modules");
    assert_eq!(b, fresh(modules()));
    assert_eq!(ask("folders"), fresh(folders()));
    // The same lens again continues on its clusters, with the same ids and parents.
    let again = ask("modules");
    assert_eq!(again["overview"]["ids"], b["overview"]["ids"]);
    assert_eq!(again["overview"]["parent"], b["overview"]["parent"]);
}

#[test]
fn a_switch_can_carry_places() {
    let mut session = OverviewSession::default();
    let first = session.run(
        &json!({"op": "overview", "graph": graph(), "lenses": lenses(), "lens": "folders", "options": {"communities": 0}}),
        1,
    );
    assert_eq!(first["ok"], true);
    let carried = session.run(
        &json!({"op": "overview", "lens": "modules", "options": {"communities": 0}, "start": {"carry": true}}),
        1,
    );
    assert_eq!(carried["ok"], true, "{carried}");
    assert_eq!(
        carried["overview"]["ids"],
        fresh(modules())["overview"]["ids"]
    );
}

#[test]
fn a_bad_lens_is_refused_and_changes_nothing() {
    let mut session = OverviewSession::default();
    let request = json!({"op": "overview", "graph": graph(), "lenses": lenses(), "lens": "folders", "options": {"communities": 0}});
    let first = session.run(&request, 1);
    for bad in [
        json!({"op": "overview", "lens": "nope", "options": {"communities": 0}}),
        json!({"op": "overview", "lens": 3}),
        json!({"op": "overview", "lens": "folders", "options": {"groups": {}}}),
        json!({"op": "overview", "lenses": {"bad": {"filter": {}}}, "lens": "bad"}),
        json!({"op": "overview", "lenses": [1]}),
    ] {
        let r = session.run(&bad, 1);
        assert_eq!(r["ok"], false, "{r}");
    }
    let after = session.run(
        &json!({"op": "overview", "lens": "folders", "options": {"communities": 0}}),
        1,
    );
    assert_eq!(after, first);
}

#[test]
fn a_lens_with_options_that_are_not_an_object_is_refused_as_such() {
    for options in [json!(3), json!(null)] {
        let r = stateless(
            json!({"op": "overview", "graph": graph(), "lenses": lenses(), "lens": "folders", "options": options}),
        );
        assert_eq!(r["ok"], false);
        assert!(
            r["error"]
                .as_str()
                .unwrap()
                .contains("options must be an object"),
            "{r}"
        );
    }
    // `groups: null` with a lens is refused too (one source of groups).
    let r = stateless(
        json!({"op": "overview", "graph": graph(), "lenses": lenses(), "lens": "folders",
        "options": {"groups": null}}),
    );
    assert_eq!(r["ok"], false, "{r}");
}

#[test]
fn a_focus_keeps_its_node_where_it_was() {
    let mut session = OverviewSession::default();
    let at = |o: &Value, id: &str| {
        let i = o["ids"]
            .as_array()
            .unwrap()
            .iter()
            .position(|x| x == id)
            .unwrap();
        (o["x"][i].clone(), o["y"][i].clone())
    };
    let first = session.run(
        &json!({"op": "overview", "graph": graph(), "lenses": lenses(), "lens": "folders", "options": {"communities": 0}}),
        1,
    );
    let switched = session.run(
        &json!({"op": "overview", "lens": "modules", "focus": "d", "options": {"communities": 0}}),
        1,
    );
    assert_eq!(switched["ok"], true, "{switched}");
    assert_eq!(at(&switched["overview"], "d"), at(&first["overview"], "d"));
    // Deterministic: the same switch again from the same state gives the same answer.
    let mut other = OverviewSession::default();
    other.run(
        &json!({"op": "overview", "graph": graph(), "lenses": lenses(), "lens": "folders", "options": {"communities": 0}}),
        1,
    );
    let again = other.run(
        &json!({"op": "overview", "lens": "modules", "focus": "d", "options": {"communities": 0}}),
        4,
    );
    assert_eq!(again, switched);
    let r = session.run(&json!({"op": "overview", "lens": "folders", "focus": "nope", "options": {"communities": 0}}), 1);
    assert_eq!(r["ok"], false);
    // Without earlier places a focus is refused.
    let r = stateless(
        json!({"op": "overview", "graph": graph(), "focus": "a", "options": {"communities": 0}}),
    );
    assert_eq!(r["ok"], false);
}

#[test]
fn a_depth_cuts_the_paths_of_a_lens() {
    let deep =
        json!({"a": ["x", "y", "z"], "b": ["x", "y", "w"], "c": ["x", "v"], "d": ["u"], "e": []});
    let lens = |depth: Value| json!({"deep": {"groups": deep, "depth": depth}});
    let by_lens = |depth: Value| {
        stateless(
            json!({"op": "overview", "graph": graph(), "lenses": lens(depth), "lens": "deep", "options": {"communities": 0}}),
        )
    };
    let cut = |groups: Value| fresh(groups);
    assert_eq!(
        by_lens(json!(2)),
        cut(json!({"a": ["x", "y"], "b": ["x", "y"], "c": ["x", "v"], "d": ["u"], "e": []}))
    );
    assert_eq!(
        by_lens(json!(1)),
        cut(json!({"a": ["x"], "b": ["x"], "c": ["x"], "d": ["u"], "e": []}))
    );
    assert_eq!(by_lens(json!(0)), cut(json!({})));
    // A depth beyond the deepest path changes nothing.
    assert_eq!(by_lens(json!(9)), cut(deep.clone()));
    let r = by_lens(json!(-1));
    assert_eq!(r["ok"], false, "{r}");
}

/// A graph of `n` nodes in blocks, for two lenses of two levels each.
fn blocks(n: usize) -> (Value, Value) {
    let nodes: Vec<Value> = (0..n)
        .map(|i| json!({"id": format!("n{i}"), "kind": "fn", "label": format!("n{i}"), "parentId": null}))
        .collect();
    let edges: Vec<Value> = (0..n)
        .flat_map(|i| [(i + 1) % n, (i * 7 + 3) % n].into_iter().map(move |j| (i, j)))
        .filter(|(i, j)| i != j)
        .enumerate()
        .map(|(k, (i, j))| json!({"id": format!("e{k}"), "kind": "call", "source": format!("n{i}"), "target": format!("n{j}")}))
        .collect();
    let lens = |a: usize, b: usize| {
        let groups: serde_json::Map<String, Value> = (0..n)
            .map(|i| {
                (
                    format!("n{i}"),
                    json!([format!("g{}", i / a), format!("g{}.{}", i / a, i / b)]),
                )
            })
            .collect();
        json!({"groups": groups})
    };
    (
        json!({"nodes": nodes, "edges": edges}),
        json!({"coarse": lens(20, 5), "other": lens(15, 3)}),
    )
}

#[test]
fn an_anchored_focus_keeps_its_node_through_two_levels_for_any_thread_count() {
    let (graph, lenses) = blocks(60);
    let first = |threads| {
        let mut s = OverviewSession::default();
        let a = s.run(&json!({"op": "overview", "graph": graph, "lenses": lenses, "lens": "coarse", "options": {"communities": 0}}), threads);
        let b = s.run(&json!({"op": "overview", "lens": "other", "focus": "n17", "options": {"communities": 0}}), threads);
        (a, b)
    };
    let (a, b) = first(1);
    assert_eq!(b["ok"], true, "{b}");
    let at = |o: &Value| {
        let i = o["ids"]
            .as_array()
            .unwrap()
            .iter()
            .position(|x| x == "n17")
            .unwrap();
        (o["x"][i].clone(), o["y"][i].clone())
    };
    assert_eq!(at(&b["overview"]), at(&a["overview"]));
    assert_eq!(first(4), (a, b));
}

#[test]
fn a_focus_reports_whether_it_was_held() {
    let (graph, lenses) = blocks(60);
    let mut s = OverviewSession::default();
    let a = s.run(&json!({"op": "overview", "graph": graph, "lenses": lenses, "lens": "coarse", "options": {"communities": 0}}), 1);
    assert!(a["overview"].get("focusHeld").is_none());
    let b = s.run(
        &json!({"op": "overview", "lens": "other", "focus": "n17", "options": {"communities": 0}}),
        1,
    );
    assert_eq!(b["overview"]["focusHeld"], true);
    assert!(b["overview"].get("focusDisplacement").is_none());
    // Places by id without `carry`: nothing is carried to hold the focus, so it is placed fresh and the answer says so.
    let o = &a["overview"];
    let nodes: serde_json::Map<String, Value> = o["ids"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
        .map(|(i, id)| {
            let mut p = json!({"x": o["x"][i], "y": o["y"][i], "r": o["r"][i]});
            if o["parent"][i].as_i64().unwrap() >= 0 {
                p["parent"] = o["ids"][o["parent"][i].as_u64().unwrap() as usize].clone();
            }
            (id.as_str().unwrap().to_string(), p)
        })
        .collect();
    let fresh = stateless(json!({"op": "overview", "graph": graph,
        "options": {"communities": 0, "groups": lenses["other"]["groups"]},
        "start": {"nodes": nodes}, "focus": "n17"}));
    assert_eq!(fresh["ok"], true, "{fresh}");
    let f = &fresh["overview"];
    let at = |o: &Value| {
        let i = o["ids"]
            .as_array()
            .unwrap()
            .iter()
            .position(|x| x == "n17")
            .unwrap();
        (o["x"][i].as_f64().unwrap(), o["y"][i].as_f64().unwrap())
    };
    let ((fx, fy), (ox, oy)) = (at(f), at(o));
    let d = (fx - ox).hypot(fy - oy);
    assert_eq!(f["focusHeld"], d <= 0.02);
    assert_eq!(f.get("focusDisplacement").is_some(), d > 0.02);
    assert!(
        d > 0.02,
        "this switch moves the focus when nothing is carried: {d}"
    );
}

#[test]
fn a_null_depth_is_no_depth() {
    let with = |depth: Value| {
        stateless(
            json!({"op": "overview", "graph": graph(), "lenses": {"x": {"groups": folders(), "depth": depth}},
            "lens": "x", "options": {"communities": 0}}),
        )
    };
    assert_eq!(with(json!(null)), fresh(folders()));
}
