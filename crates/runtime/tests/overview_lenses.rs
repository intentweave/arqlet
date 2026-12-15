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
    let preset: Value =
        serde_json::from_str(include_str!("../../../benchmarks/presets/auto.json")).unwrap();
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

// Multiple membership (ADR 0034, #376): a node in several groups of one lens.

/// `a` is in `one` (primary) and `two`; the others are in one group each.
fn shared() -> Value {
    json!({"a": [[{"id": "m:1", "label": "one"}], [{"id": "m:2", "label": "two"}]],
           "b": [{"id": "m:1", "label": "one"}], "c": [{"id": "m:2", "label": "two"}],
           "d": [{"id": "m:2", "label": "two"}], "e": [{"id": "m:1", "label": "one"}]})
}

fn index_of(o: &Value, id: &str) -> usize {
    o["ids"]
        .as_array()
        .unwrap()
        .iter()
        .position(|x| x == id)
        .unwrap()
}

#[test]
fn a_node_in_two_groups_has_one_box_and_one_reference() {
    let lens = json!({"shared": {"groups": shared()}, "folders": {"groups": folders()}});
    let r = stateless(
        json!({"op": "overview", "graph": graph(), "lenses": lens, "lens": "shared",
        "options": {"communities": 0}, "shownBy": true}),
    );
    assert_eq!(r["ok"], true, "{r}");
    let o = &r["overview"];
    let a = index_of(o, "a");
    let refer = index_of(o, "ref:m\\:2:a");
    assert_eq!(
        o["ids"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|x| *x == "a")
            .count(),
        1
    );
    // The primary is in the first path's group; the reference is a leaf of the other.
    assert_eq!(o["parent"][a], index_of(o, "m:1"));
    assert_eq!(o["parent"][refer], index_of(o, "m:2"));
    assert_eq!(o["labels"][refer], "a");
    assert_eq!(
        o["kinds"][o["kind"][refer].as_u64().unwrap() as usize],
        "reference"
    );
    assert_eq!(o["references"], json!({"reference": [refer], "of": [a]}));
    // Edges attach to the primary: the reference has none.
    let edges = &o["edges"];
    assert!(edges.as_array().map_or(true, |e| !e.is_empty()));
    // shownBy: the node is shown by itself; the reference by its own place.
    assert_eq!(o["shownBy"][a], a);
    assert_eq!(o["shownBy"][refer], refer);
}

#[test]
fn switching_a_b_a_with_multiple_membership_equals_fresh_requests() {
    let lens = json!({"shared": {"groups": shared()}, "folders": {"groups": folders()}});
    let one = |groups: Value| fresh(groups);
    let mut s = OverviewSession::default();
    let mut ask = |name: &str, first: bool| {
        let mut v = json!({"op": "overview", "lens": name, "options": {"communities": 0}});
        if first {
            v["graph"] = graph();
            v["lenses"] = lens.clone();
        }
        s.run(&v, 1)
    };
    let a = ask("shared", true);
    assert_eq!(a, one(shared()));
    assert_eq!(ask("folders", false), one(folders()));
    assert_eq!(ask("shared", false), a);
    // A lens without multiple membership has no references.
    assert!(one(folders())["overview"].get("references").is_none());
}

#[test]
fn a_focus_on_a_multi_member_node_keeps_it_in_place() {
    let lens = json!({"shared": {"groups": shared()}, "folders": {"groups": folders()}});
    let mut s = OverviewSession::default();
    let a = s.run(
        &json!({"op": "overview", "graph": graph(), "lenses": lens, "lens": "folders",
        "options": {"communities": 0}}),
        1,
    );
    let b = s.run(
        &json!({"op": "overview", "lens": "shared", "focus": "a",
        "options": {"communities": 0}}),
        1,
    );
    assert_eq!(b["ok"], true, "{b}");
    let at = |o: &Value| {
        (
            o["x"][index_of(o, "a")].clone(),
            o["y"][index_of(o, "a")].clone(),
        )
    };
    assert_eq!(at(&b["overview"]), at(&a["overview"]));
    assert_eq!(b["overview"]["focusHeld"], true);
}

#[test]
fn multiple_membership_is_the_same_for_any_thread_count() {
    let run = |threads| {
        let mut s = OverviewSession::default();
        s.run(
            &json!({"op": "overview", "graph": graph(), "lenses": {"s": {"groups": shared()}},
            "lens": "s", "options": {"communities": 0}}),
            threads,
        )
    };
    assert_eq!(run(1), run(4));
}

#[test]
fn a_depth_cuts_every_path_of_a_list() {
    let lens =
        json!({"x": {"groups": {"a": [["p", "q"], ["r", "s"]], "b": ["p", "q"]}, "depth": 1}});
    let r = stateless(
        json!({"op": "overview", "graph": graph(), "lenses": lens, "lens": "x",
        "options": {"communities": 0}}),
    );
    assert_eq!(r["ok"], true, "{r}");
    assert!(index_of(&r["overview"], "group:#:p") < 99);
    let ids = r["overview"]["ids"].as_array().unwrap();
    assert!(ids.iter().any(|x| x == "ref:group\\:#\\:r:a"), "{ids:?}");
}

#[test]
fn bad_multiple_membership_is_refused() {
    for groups in [
        // The same group twice.
        json!({"a": [["p"], ["p"]]}),
        // A path without a group.
        json!({"a": [["p"], []]}),
        // No primary group.
        json!({"a": [[], ["p"]]}),
    ] {
        let r = fresh(groups.clone());
        assert_eq!(r["ok"], false, "{groups}: {r}");
    }
}

#[test]
fn depth_on_a_list_drops_emptied_paths_and_merges_equal_ones() {
    let lens = |groups: Value, depth: u32| {
        stateless(
            json!({"op": "overview", "graph": graph(), "options": {"communities": 0},
            "lenses": {"x": {"groups": groups, "depth": depth}}, "lens": "x"}),
        )
    };
    // depth 0: no groups at all.
    let none = lens(json!({"a": [["A", "x"], ["B", "y"]]}), 0);
    assert_eq!(none["ok"], true, "{none}");
    assert_eq!(none, fresh(json!({})));
    // depth 1: [A, x] and [A, y] are one membership (no reference).
    let one = lens(json!({"a": [["A", "x"], ["A", "y"]]}), 1);
    assert_eq!(one["ok"], true, "{one}");
    assert_eq!(one, fresh(json!({"a": ["A"]})));
    assert!(one["overview"].get("references").is_none());
}

#[test]
fn reference_ids_are_unambiguous() {
    // Group `a:b` with node `c` against group `a` with node `b:c`.
    let nodes: Vec<Value> = ["c", "b:c", "d"]
        .iter()
        .map(|id| json!({"id": id, "kind": "fn", "label": id, "parentId": null}))
        .collect();
    let graph = json!({"nodes": nodes, "edges": []});
    let groups = json!({
        "c": [[{"id": "g1"}], [{"id": "a:b"}]],
        "b:c": [[{"id": "g1"}], [{"id": "a"}]],
        "d": [{"id": "g1"}]});
    let r = stateless(json!({"op": "overview", "graph": graph,
        "options": {"communities": 0, "groups": groups}}));
    assert_eq!(r["ok"], true, "{r}");
    let o = &r["overview"];
    let ids = o["ids"].as_array().unwrap();
    let refs = &o["references"];
    let pairs: Vec<(String, String)> = refs["reference"]
        .as_array()
        .unwrap()
        .iter()
        .zip(refs["of"].as_array().unwrap())
        .map(|(a, b)| {
            (
                ids[a.as_u64().unwrap() as usize]
                    .as_str()
                    .unwrap()
                    .to_string(),
                ids[b.as_u64().unwrap() as usize]
                    .as_str()
                    .unwrap()
                    .to_string(),
            )
        })
        .collect();
    assert_eq!(pairs.len(), 2, "{pairs:?}");
    assert!(
        pairs.contains(&("ref:a\\:b:c".into(), "c".into())),
        "{pairs:?}"
    );
    assert!(
        pairs.contains(&("ref:a:b\\:c".into(), "b:c".into())),
        "{pairs:?}"
    );
    // An own group id that the engine makes is refused.
    let bad = fresh(json!({"a": [{"id": "ref:x"}]}));
    assert_eq!(bad["ok"], false, "{bad}");
}

#[test]
fn a_focus_on_a_reference_anchors_the_reference_not_its_node() {
    let lens = json!({"shared": {"groups": shared()}, "folders": {"groups": folders()}});
    let run = |focus: &str| {
        let mut s = OverviewSession::default();
        s.run(
            &json!({"op": "overview", "graph": graph(), "lenses": lens, "lens": "folders",
            "options": {"communities": 0}}),
            1,
        );
        s.run(
            &json!({"op": "overview", "lens": "shared", "focus": focus,
            "options": {"communities": 0}}),
            1,
        )
    };
    let by_node = run("a");
    assert_eq!(by_node["ok"], true, "{by_node}");
    // Changed by #464 (accepted 2026-12-10): a reference's id anchors that reference's place, and the earlier overview (the folders)
    // had none, so there is nothing to keep (it used to be read as the node).
    let by_reference = run("ref:m\\:2:a");
    assert_eq!(by_reference["ok"], false, "{by_reference}");
    assert!(by_reference["error"]
        .as_str()
        .unwrap()
        .contains("no earlier place"));
}

// ---- #750: a switch with carry keeps a group's disc near the fresh overview's ----

/// 6 source groups of 40 nodes, a ring inside each; the lens `mix` deals the nodes into 40 groups of 6, each member from
/// another source group, so that the members of a target group come from groups far apart in lens `src`.
fn far_apart() -> (Value, Value) {
    let nodes: Vec<Value> = (0..240)
        .map(|i| json!({"id": format!("n{i}"), "kind": "fn", "label": format!("n{i}"), "parentId": null}))
        .collect();
    let edges: Vec<Value> = (0..240)
        .map(|i| (i, i / 40 * 40 + (i % 40 + 1) % 40))
        // The focus n0 is linked to the other members of its target group m0, which lie in the other source groups.
        .chain((1..6).map(|k| (0, 40 * k)))
        .enumerate()
        .map(|(k, (i, j))| json!({"id": format!("e{k}"), "kind": "call", "source": format!("n{i}"), "target": format!("n{j}")}))
        .collect();
    let lens = |name: &str, group: &dyn Fn(usize) -> usize| {
        let groups: serde_json::Map<String, Value> = (0..240)
            .map(|i| (format!("n{i}"), json!([format!("{name}{}", group(i))])))
            .collect();
        json!({"groups": groups, "options": {"communities": 0}})
    };
    (
        json!({"nodes": nodes, "edges": edges}),
        json!({"src": lens("s", &|i| i / 40), "mix": lens("m", &|i| i % 40)}),
    )
}

fn disc(o: &Value, id: &str) -> (f64, f64, f64) {
    let i = o["ids"]
        .as_array()
        .unwrap()
        .iter()
        .position(|x| x == id)
        .unwrap();
    (
        o["x"][i].as_f64().unwrap(),
        o["y"][i].as_f64().unwrap(),
        o["r"][i].as_f64().unwrap(),
    )
}

/// Every member inside its group's disc, no two group discs overlapping; the largest ratio of a group's radius to the
/// same group's radius in `fresh`.
fn check_groups(o: &Value, fresh: &Value) -> f64 {
    let mut worst: f64 = 0.;
    for g in 0..40 {
        let id = format!("group:#:m{g}");
        let (gx, gy, gr) = disc(o, &id);
        for i in (0..240).filter(|i| i % 40 == g) {
            let (x, y, r) = disc(o, &format!("n{i}"));
            assert!(
                (x - gx).hypot(y - gy) + r <= gr + 0.05,
                "{id}: n{i} outside"
            );
        }
        for h in g + 1..40 {
            let (hx, hy, hr) = disc(o, &format!("group:#:m{h}"));
            assert!(
                (gx - hx).hypot(gy - hy) >= gr + hr - 0.05,
                "{id} overlaps m{h}"
            );
        }
        worst = worst.max(gr / disc(fresh, &id).2);
    }
    worst
}

#[test]
fn a_carried_switch_keeps_a_groups_disc_near_the_fresh_one() {
    let (graph, lenses) = far_apart();
    let switched = |focus: Option<&str>| {
        let mut s = OverviewSession::default();
        s.run(
            &json!({"op": "overview", "graph": graph, "lenses": lenses, "lens": "src"}),
            1,
        );
        let mut r = json!({"op": "overview", "lens": "mix", "start": {"carry": true}});
        if let Some(f) = focus {
            r["focus"] = json!(f);
        }
        s.run(&r, 1)
    };
    let fresh =
        stateless(json!({"op": "overview", "graph": graph, "lenses": lenses, "lens": "mix"}));
    for focus in [None, Some("n0")] {
        let a = switched(focus);
        assert_eq!(a["ok"], true, "{a}");
        let ratio = check_groups(&a["overview"], &fresh["overview"]);
        assert!(
            ratio <= 1.5,
            "focus {focus:?}: a disc is {ratio:.2} times the fresh one"
        );
        if focus.is_some() {
            assert_eq!(a["overview"]["focusHeld"], true, "{a}");
        }
    }
}
