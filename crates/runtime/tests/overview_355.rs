//! Provisional (#355): groups with ids of their own, `compressGroups`, `shownBy`, `ignoredSamples`.
use arqlet_runtime::dispatch;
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

fn run(extra: Value) -> Value {
    let mut request = json!({"op": "overview", "graph": graph(), "options": {"communities": 0}});
    for (key, value) in extra.as_object().unwrap() {
        if key == "options" {
            for (k, v) in value.as_object().unwrap() {
                request["options"][k] = v.clone();
            }
        } else {
            request[key] = value.clone();
        }
    }
    serde_json::from_str(&dispatch(&request.to_string())).unwrap()
}

fn index(o: &Value, id: &str) -> usize {
    o["ids"]
        .as_array()
        .unwrap()
        .iter()
        .position(|i| i == id)
        .unwrap_or_else(|| panic!("{id} not in {}", o["ids"]))
}

#[test]
fn groups_with_ids_of_their_own_do_not_collide_on_the_label() {
    let r = run(json!({"options": {"groups": {
        "a": [{"id": "team:1", "label": "core"}], "b": [{"id": "team:1", "label": "core"}],
        "c": [{"id": "team:2", "label": "core"}], "d": [{"id": "team:2", "label": "core"}]}}}));
    assert_eq!(r["ok"], true, "{r}");
    let o = &r["overview"];
    let (t1, t2) = (index(o, "team:1"), index(o, "team:2"));
    assert_eq!(o["labels"][t1], "core");
    assert_eq!(o["labels"][t2], "core");
    assert_eq!(o["parent"][index(o, "a")], t1 as i64);
    assert_eq!(o["parent"][index(o, "b")], t1 as i64);
    assert_eq!(o["parent"][index(o, "d")], t2 as i64);
    assert_eq!(
        o["kinds"][o["kind"][t1].as_u64().unwrap() as usize],
        "group"
    );
    // A label left out is the id; a name step still derives its id from the path.
    let r = run(json!({"options": {"groups": {"a": [{"id": "x"}, "inner"], "c": ["plain"]}}}));
    let o = &r["overview"];
    assert_eq!(o["labels"][index(o, "x")], "x");
    assert_eq!(
        o["parent"][index(o, "group:#:x/inner")],
        index(o, "x") as i64
    );
    assert!(o["ids"]
        .as_array()
        .unwrap()
        .contains(&json!("group:#:plain")));
}

#[test]
fn an_own_group_id_is_checked() {
    let r = run(json!({"options": {"groups": {"a": [{"id": "b"}]}}}));
    assert_eq!(r["ok"], false);
    assert!(
        r["error"].as_str().unwrap().contains("id of a group"),
        "{r}"
    );
    let r = run(json!({"options": {"groups": {
        "a": [{"id": "g1", "label": "one"}], "b": [{"id": "g1", "label": "other"}]}}}));
    assert_eq!(r["ok"], false);
    assert!(r["error"].as_str().unwrap().contains("g1"), "{r}");
}

#[test]
fn a_chain_of_single_child_groups_is_one_group_when_compressed() {
    let groups =
        json!({"a": ["p", "q", "r"], "b": ["p", "q", "r"], "c": ["p", "s"], "d": ["p", "s"]});
    // Not compressed: p holds q and s, q holds r, so only q/r is a chain (q has one child, r).
    let plain = run(json!({"options": {"groups": groups.clone()}}));
    assert!(plain["overview"]["ids"]
        .as_array()
        .unwrap()
        .contains(&json!("group:#:p/q")));
    assert!(plain["overview"].get("shownBy").is_none());
    let r = run(json!({"options": {"groups": groups, "compressGroups": true}}));
    assert_eq!(r["ok"], true, "{r}");
    let o = &r["overview"];
    let ids: Vec<&str> = o["ids"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i.as_str().unwrap())
        .collect();
    assert!(!ids.contains(&"group:#:p/q"), "{ids:?}");
    let qr = index(o, "group:#:p/q/r");
    assert_eq!(o["labels"][qr], "q/r");
    assert_eq!(o["parent"][qr], index(o, "group:#:p") as i64);
    assert_eq!(o["parent"][index(o, "a")], qr as i64);
    // p holds two groups: it stays.
    assert_eq!(o["labels"][index(o, "group:#:p")], "p");
    // A single chain from the top: one group a/b/c.
    let r = run(
        json!({"options": {"groups": {"a": ["x", "y", "z"], "b": ["x", "y", "z"]}, "compressGroups": true}}),
    );
    let o = &r["overview"];
    let z = index(o, "group:#:x/y/z");
    assert_eq!(o["labels"][z], "x/y/z");
    assert_eq!(o["parent"][z], -1);
}

#[test]
fn shown_by_names_the_overview_node_that_shows_each_node() {
    let groups = json!({"a": ["g"], "b": ["g"]});
    let r = run(json!({"options": {"groups": groups.clone()}}));
    assert!(r["overview"].get("shownBy").is_none());
    let r = run(json!({"options": {"groups": groups.clone()}, "shownBy": true}));
    let o = &r["overview"];
    let g = index(o, "group:#:g");
    let shown: Vec<u64> = o["shownBy"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i.as_u64().unwrap())
        .collect();
    assert_eq!(shown.len(), o["ids"].as_array().unwrap().len());
    assert_eq!(shown[index(o, "a")], index(o, "a") as u64);
    // Collapsing the group by a decision, or by the rule of its kind.
    for extra in [
        json!({"intent": {"decisions": {"group:#:g": "collapsed"}}}),
        {
            let preset: Value =
                serde_json::from_str(include_str!("../../../benchmarks/presets/auto.json"))
                    .unwrap();
            let mut config = preset["configSet"].clone();
            config["overview"] = json!({"rules": {"group": "collapsed"}});
            json!({"configSet": config})
        },
    ] {
        let mut request = json!({"options": {"groups": groups.clone()}, "shownBy": true});
        request
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        let r = run(request);
        assert_eq!(r["ok"], true, "{r}");
        let o = &r["overview"];
        let shown = &o["shownBy"];
        assert_eq!(shown[index(o, "a")], g as u64, "{o}");
        assert_eq!(shown[index(o, "b")], g as u64);
        assert_eq!(shown[index(o, "c")], index(o, "c") as u64);
        assert_eq!(shown[g], g as u64);
    }
}

#[test]
fn ignored_samples_cut_the_lists_and_count_them() {
    let places: serde_json::Map<String, Value> = (0..5)
        .map(|i| (format!("gone{i}"), json!({"x": 0, "y": 0, "r": 4})))
        .collect();
    let full = run(json!({"start": {"nodes": places.clone()}}));
    assert_eq!(
        full["overview"]["continuation"]["ignored"]
            .as_array()
            .unwrap()
            .len(),
        5
    );
    assert!(full["overview"].get("ignoredCounts").is_none());
    let r = run(json!({"start": {"nodes": places}, "ignoredSamples": 2}));
    let o = &r["overview"];
    assert_eq!(o["continuation"]["ignored"], json!(["gone0", "gone1"]));
    assert_eq!(
        o["ignoredCounts"],
        json!({"start": 5, "fill": 0, "radii": 0})
    );
    let r = run(json!({"ignoredSamples": -1}));
    assert_eq!(r["ok"], false);
}

#[test]
fn a_misspelt_step_or_a_reserved_own_id_is_refused() {
    let r = run(json!({"options": {"groups": {"a": [{"id": "x", "lable": "y"}]}}}));
    assert_eq!(r["ok"], false);
    assert!(
        r["error"].as_str().unwrap().contains("no other keys"),
        "{r}"
    );
    for id in ["", "group:#:x", "community:#:0.1", "rest:#"] {
        let r = run(json!({"options": {"groups": {"a": [{"id": id}]}}}));
        assert_eq!(r["ok"], false, "{id}");
        assert!(
            r["error"].as_str().unwrap().contains("must not be empty"),
            "{r}"
        );
    }
}

#[test]
fn shown_by_and_ignored_counts_survive_a_session_continuation() {
    use arqlet_runtime::engine_session::EngineSession;
    let mut s = EngineSession::new();
    let first = s.run_value(&json!({"op": "overview", "graph": graph(),
        "options": {"communities": 0, "groups": {"a": ["g"], "b": ["g"]}}}));
    assert_eq!(first["ok"], true, "{first}");
    // ignoredCounts come with positions only, and with columns.
    for columns in [false, true] {
        let r = s.run_value(
            &json!({"op": "overview", "start": {}, "positionsOnly": true, "ignoredSamples": 0,
            "columns": columns, "options": {"communities": 0, "groups": {"a": ["g"], "b": ["g"]}}}),
        );
        assert_eq!(r["overview"]["positionsOnly"], true, "{r}");
        assert_eq!(
            r["overview"]["ignoredCounts"],
            json!({"start": 0, "fill": 0, "radii": 0})
        );
    }
    // The same clusters, positions only, but another representation: shownBy is answered whole and current.
    let r = s.run_value(
        &json!({"op": "overview", "start": {}, "positionsOnly": true, "shownBy": true,
        "options": {"communities": 0, "groups": {"a": ["g"], "b": ["g"]}},
        "intent": {"decisions": {"group:#:g": "collapsed"}}}),
    );
    let o = &r["overview"];
    assert!(o.get("positionsOnly").is_none(), "{r}");
    assert_eq!(o["shownBy"][index(o, "a")], index(o, "group:#:g") as u64);
}

#[test]
fn shown_by_covers_clusters_the_overview_adds_and_names_what_it_applies() {
    // A rule for the kind `community` collapses the communities that Louvain makes; levelOfDetail depth 0 would agree.
    let nodes: Vec<Value> = (0..60)
        .map(|i| json!({"id": format!("n{i}"), "kind": "fn", "label": format!("n{i}"), "parentId": null}))
        .collect();
    let mut edges = Vec::new();
    for c in 0..6 {
        for i in 0..10 {
            for j in (i + 1)..10 {
                edges.push(json!({"id": format!("e{c}{i}{j}"), "kind": "call",
                    "source": format!("n{}", c * 10 + i), "target": format!("n{}", c * 10 + j)}));
            }
        }
    }
    for (a, b) in [(9, 10), (19, 20), (29, 30), (39, 40), (49, 50)] {
        edges.push(json!({"id": format!("bridge{a}"), "kind": "call", "source": format!("n{a}"), "target": format!("n{b}")}));
    }
    let preset: Value =
        serde_json::from_str(include_str!("../../../benchmarks/presets/auto.json")).unwrap();
    let mut config = preset["configSet"].clone();
    config["overview"] = json!({"rules": {"community": "collapsed"},
        "levelOfDetail": {"depth": 0}});
    let r: Value = serde_json::from_str(&dispatch(
        &json!({"op": "overview",
        "graph": {"nodes": nodes, "edges": edges}, "shownBy": true, "configSet": config,
        "options": {"communities": 20, "satellites": 0.5, "hubs": {"minLinks": 100}}})
        .to_string(),
    ))
    .unwrap();
    assert_eq!(r["ok"], true, "{r}");
    let o = &r["overview"];
    let shown: Vec<usize> = o["shownBy"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i.as_u64().unwrap() as usize)
        .collect();
    let communities = o["ids"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| i.as_str().unwrap().starts_with("community:"))
        .count();
    assert!(communities >= 2, "{o}");
    for i in 0..60 {
        let parent = o["parent"][index(o, &format!("n{i}"))].as_i64().unwrap();
        assert!(parent >= 0, "a node lies in a community");
        assert_eq!(shown[index(o, &format!("n{i}"))], parent as usize);
    }
}

#[test]
fn shown_by_applies_the_level_of_detail_after_decisions_and_rules() {
    let preset: Value =
        serde_json::from_str(include_str!("../../../benchmarks/presets/auto.json")).unwrap();
    let ask = |lod: Value, rules: Value, decisions: Value| {
        let mut config = preset["configSet"].clone();
        config["overview"] = json!({"rules": rules, "levelOfDetail": lod});
        let r = run(
            json!({"shownBy": true, "configSet": config, "intent": {"decisions": decisions},
            "options": {"groups": {"a": ["g", "h"], "b": ["g", "h"], "c": ["k"]}}}),
        );
        assert_eq!(r["ok"], true, "{r}");
        r["overview"].clone()
    };
    let at = |o: &Value, id: &str| o["shownBy"][index(o, id)].as_u64().unwrap() as usize;
    // depth 1: the top level (0) is open, the group inside g (depth 1) is collapsed and shows a.
    let o = ask(json!({"depth": 1}), json!({}), json!({}));
    assert_eq!(at(&o, "a"), index(&o, "group:#:g/h"));
    assert_eq!(at(&o, "group:#:g/h"), index(&o, "group:#:g/h"));
    assert_eq!(at(&o, "group:#:g"), index(&o, "group:#:g"));
    assert_eq!(at(&o, "c"), index(&o, "c"));
    // depth 0: the outermost groups show their members, h included.
    let o = ask(json!({"depth": 0}), json!({}), json!({}));
    assert_eq!(at(&o, "a"), index(&o, "group:#:g"));
    assert_eq!(at(&o, "group:#:g/h"), index(&o, "group:#:g"));
    assert_eq!(at(&o, "c"), index(&o, "group:#:k"));
    // kinds: groups collapsed; the rule `organic` for the kind beats the level of detail.
    let o = ask(json!({"kinds": ["group"]}), json!({}), json!({}));
    assert_eq!(at(&o, "a"), index(&o, "group:#:g"));
    let o = ask(
        json!({"kinds": ["group"]}),
        json!({"group": "organic"}),
        json!({}),
    );
    assert_eq!(at(&o, "a"), index(&o, "a"));
    // A decision beats a rule, which beats the level of detail; `structured` does not decide.
    let o = ask(
        json!({"depth": 0}),
        json!({"group": "collapsed"}),
        json!({"group:#:g": "organic"}),
    );
    assert_eq!(at(&o, "group:#:g/h"), index(&o, "group:#:g/h"));
    let o = ask(
        json!({"depth": 0}),
        json!({"group": "structured"}),
        json!({}),
    );
    assert_eq!(at(&o, "a"), index(&o, "group:#:g"));
}
