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
                serde_json::from_str(include_str!("../../../presets/auto.json")).unwrap();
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
