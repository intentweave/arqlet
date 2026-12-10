//! Provisional (#464, ADR 0034 section 15): references with edges (`referenceEdges: "attributed"`), `focus`, `details` and `find` on a
//! reference id, and the refusal of a reference in an ancestor or a descendant group.
use arqlet_runtime::dispatch;
use arqlet_runtime::overview::OverviewSession;
use arqlet_runtime::shared_views::SharedViewStore;
use serde_json::{json, Value};

fn stateless(request: Value) -> Value {
    serde_json::from_str(&dispatch(&request.to_string())).unwrap()
}

fn graph() -> Value {
    let nodes: Vec<Value> = ["a", "b", "c", "d", "e"]
        .iter()
        .map(|id| json!({"id": id, "kind": "fn", "label": id, "parentId": null}))
        .collect();
    json!({"nodes": nodes, "edges": [
        {"id": "ab", "kind": "call", "source": "a", "target": "b"},
        {"id": "ca", "kind": "call", "source": "c", "target": "a"},
        {"id": "ad", "kind": "call", "source": "a", "target": "d"},
        {"id": "aa", "kind": "call", "source": "a", "target": "a"},
        {"id": "ab2", "kind": "call", "source": "a", "target": "b", "weight": 3},
        {"id": "ea", "kind": "call", "source": "e", "target": "a"}]})
}

/// `a` has its primary in P/one and a reference in Q; `b` is in Q, `c` in P/one, `d` in P/two, `e` in none.
fn groups() -> Value {
    json!({"a": [["P", "one"], ["Q"]], "b": [["Q"]], "c": [["P", "one"]], "d": [["P", "two"]]})
}

fn request(groups: Value, extra: Value) -> Value {
    let mut v = json!({"op": "overview", "graph": graph(), "edgeIds": true, "edgeData": true,
        "options": {"communities": 0, "groups": groups}});
    for (k, x) in extra.as_object().unwrap() {
        if k == "options" {
            for (ok, ov) in x.as_object().unwrap() {
                v["options"][ok] = ov.clone();
            }
        } else {
            v[k] = x.clone();
        }
    }
    v
}

fn index_of(o: &Value, id: &str) -> u64 {
    o["ids"]
        .as_array()
        .unwrap()
        .iter()
        .position(|x| x == id)
        .unwrap_or_else(|| panic!("{id} is not in {}", o["ids"])) as u64
}

/// The edges as (id, source, target) names, in the answer's order.
fn edges(o: &Value) -> Vec<(String, String, String)> {
    let ids = o["ids"].as_array().unwrap();
    let name = |i: &Value| {
        ids[i.as_u64().unwrap() as usize]
            .as_str()
            .unwrap()
            .to_string()
    };
    o["edges"]
        .as_array()
        .unwrap()
        .chunks(2)
        .zip(o["edgeIds"].as_array().unwrap())
        .map(|(p, id)| (id.as_str().unwrap().to_string(), name(&p[0]), name(&p[1])))
        .collect()
}

const REF_A_IN_Q: &str = "ref:group\\:#\\:Q:a";

#[test]
fn attribution_picks_the_deepest_common_group() {
    let r = stateless(request(
        groups(),
        json!({"options": {"referenceEdges": "attributed"}}),
    ));
    assert_eq!(r["ok"], true, "{r}");
    let e = edges(&r["overview"]);
    let at = |id: &str| e.iter().find(|x| x.0 == id).unwrap().clone();
    let s = |a: &str, b: &str| (a.to_string(), b.to_string());
    // a and b share Q only through the reference: the edge is drawn at it. The direction is kept.
    assert_eq!(s(&at("ab").1, &at("ab").2), s(REF_A_IN_Q, "b"));
    // Parallel edges between the same nodes choose the same pair.
    assert_eq!(s(&at("ab2").1, &at("ab2").2), s(REF_A_IN_Q, "b"));
    // c and a share P/one at the primary (the reference only shares nothing with c).
    assert_eq!(s(&at("ca").1, &at("ca").2), s("c", "a"));
    // a and d share P (depth 1) at the primary; the reference shares nothing with d: the primary stays.
    assert_eq!(s(&at("ad").1, &at("ad").2), s("a", "d"));
    // A self-loop stays at the primary.
    assert_eq!(s(&at("aa").1, &at("aa").2), s("a", "a"));
    // A node that is in no group has one place: the edge stays at the primary.
    assert_eq!(s(&at("ea").1, &at("ea").2), s("e", "a"));
}

#[test]
fn ties_go_to_the_earlier_place_of_the_source_then_of_the_target() {
    let groups = json!({"a": [["T"], ["R"], ["S"]], "z": [["U"], ["R"], ["S"]],
        "x": [["R"], ["S"]], "y": [["R"], ["S"]]});
    let nodes: Vec<Value> = ["a", "z", "x", "y"]
        .iter()
        .map(|id| json!({"id": id, "kind": "fn", "label": id, "parentId": null}))
        .collect();
    let graph = json!({"nodes": nodes, "edges": [
        {"id": "az", "kind": "call", "source": "a", "target": "z"},
        {"id": "xy", "kind": "call", "source": "x", "target": "y"}]});
    let r = stateless(json!({"op": "overview", "graph": graph, "edgeIds": true,
        "options": {"communities": 0, "groups": groups, "referenceEdges": "attributed"}}));
    assert_eq!(r["ok"], true, "{r}");
    let e = edges(&r["overview"]);
    // a: T, R, S and z: U, R, S: the pairs (R, R) and (S, S) are equally deep; a's earlier place decides.
    let az = e.iter().find(|x| x.0 == "az").unwrap();
    assert_eq!(
        (az.1.as_str(), az.2.as_str()),
        ("ref:group\\:#\\:R:a", "ref:group\\:#\\:R:z")
    );
    // x and y share R and S at their primaries (R): the primaries win a tie.
    let xy = e.iter().find(|x| x.0 == "xy").unwrap();
    assert_eq!((xy.1.as_str(), xy.2.as_str()), ("x", "y"));
}

#[test]
fn every_edge_is_drawn_once_and_the_counts_are_the_same() {
    let with = |option: Value| {
        let mut extra = json!({"options": {}});
        if !option.is_null() {
            extra["options"]["referenceEdges"] = option;
        }
        stateless(request(groups(), extra))
    };
    let plain = with(json!(null));
    let attributed = with(json!("attributed"));
    assert_eq!(plain["ok"], true, "{plain}");
    assert_eq!(attributed["ok"], true, "{attributed}");
    let (p, a) = (&plain["overview"], &attributed["overview"]);
    assert_eq!(p["stats"]["edges"], a["stats"]["edges"]);
    assert_eq!(p["stats"]["nodes"], a["stats"]["nodes"]);
    assert_eq!(p["stats"]["unresolvedEdges"], a["stats"]["unresolvedEdges"]);
    assert_eq!(
        p["edges"].as_array().unwrap().len(),
        a["edges"].as_array().unwrap().len()
    );
    // The same edges in the same order, each once, with the same weights and kinds.
    let ids = |o: &Value| -> Vec<String> { edges(o).into_iter().map(|e| e.0).collect() };
    assert_eq!(ids(p), ids(a));
    assert_eq!(p["edgeWeight"], a["edgeWeight"]);
    assert_eq!(p["edgeKind"], a["edgeKind"]);
    let total = |o: &Value| -> u64 {
        o["edgeWeight"]
            .as_array()
            .unwrap()
            .iter()
            .map(|w| w.as_u64().unwrap())
            .sum()
    };
    assert_eq!(total(p), total(a));
    // Edges moved: only the two a-b edges differ.
    assert_ne!(p["edges"], a["edges"]);
    let moved = p["edges"]
        .as_array()
        .unwrap()
        .iter()
        .zip(a["edges"].as_array().unwrap())
        .filter(|(x, y)| x != y)
        .count();
    assert_eq!(moved, 2, "only the sources of ab and ab2 move");
    // References are counted as places and say how many they are.
    assert_eq!(a["stats"]["references"], 1);
    // Without the option the answer has no such key (the answer is as before).
    assert!(p["stats"].get("references").is_none());
    assert!(
        stateless(request(json!({"a": ["P"]}), json!({})))["overview"]["stats"]
            .get("references")
            .is_none()
    );
}

#[test]
fn the_default_answers_are_byte_identical_without_the_option() {
    let none = stateless(request(
        groups(),
        json!({"options": {"referenceEdges": "none"}}),
    ));
    let absent = stateless(request(groups(), json!({})));
    assert_eq!(none, absent);
    // A lens without lists is answered as before, with the option off.
    let single = json!({"a": ["P"], "b": ["Q"], "c": ["P"]});
    let r = stateless(request(single.clone(), json!({})));
    assert_eq!(r["ok"], true, "{r}");
    assert!(r["overview"].get("references").is_none());
    assert!(r["overview"]["stats"].get("references").is_none());
}

#[test]
fn the_option_is_checked() {
    let single = json!({"a": ["P"], "b": ["Q"]});
    for (groups, option) in [
        (single.clone(), json!("attributed")),
        (groups(), json!("always")),
        (groups(), json!(true)),
    ] {
        let r = stateless(request(
            groups,
            json!({"options": {"referenceEdges": option}}),
        ));
        assert_eq!(r["ok"], false, "{r}");
        assert!(
            r["error"].as_str().unwrap().contains("referenceEdges"),
            "{r}"
        );
    }
    // "none" with no list is fine.
    let r = stateless(request(
        single,
        json!({"options": {"referenceEdges": "none"}}),
    ));
    assert_eq!(r["ok"], true, "{r}");
}

#[test]
fn a_reference_in_an_ancestor_or_a_descendant_group_is_refused() {
    let refused = |groups: Value| {
        for option in [json!("none"), json!("attributed")] {
            let r = stateless(request(
                groups.clone(),
                json!({"options": {"referenceEdges": option}}),
            ));
            assert_eq!(r["ok"], false, "{r}");
            assert!(
                r["error"]
                    .as_str()
                    .unwrap()
                    .contains("ancestor or a descendant"),
                "{r}"
            );
        }
    };
    // The reference's group is an ancestor of the primary's.
    refused(json!({"a": [["P", "one"], ["P"]]}));
    // The reference's group is a descendant of the primary's.
    refused(json!({"a": [["P"], ["P", "one"]]}));
    // Two references, one inside the other.
    refused(json!({"a": [["Q"], ["P"], ["P", "one", "deep"]]}));
    // Siblings and unrelated groups stay allowed.
    for ok in [
        json!({"a": [["P", "one"], ["P", "two"]]}),
        json!({"a": [["P", "one"], ["Q", "one"]]}),
    ] {
        let r = stateless(request(ok, json!({})));
        assert_eq!(r["ok"], true, "{r}");
    }
}

#[test]
fn the_answers_are_the_same_for_threads_one_and_four() {
    let ask = |threads: usize| {
        let mut s = OverviewSession::default();
        s.run(
            &request(
                groups(),
                json!({"options": {"referenceEdges": "attributed"}}),
            ),
            threads,
        )
    };
    assert_eq!(ask(1), ask(4));
}

#[test]
fn a_focus_on_a_reference_anchors_the_reference() {
    let ask = |focus: &str| {
        let mut s = OverviewSession::default();
        let first = s.run(
            &request(
                groups(),
                json!({"options": {"referenceEdges": "attributed"}}),
            ),
            1,
        );
        assert_eq!(first["ok"], true, "{first}");
        let second = s.run(
            &json!({"op": "overview", "focus": focus,
                "options": {"communities": 0, "groups": groups(), "referenceEdges": "attributed"}}),
            1,
        );
        (first, second)
    };
    let (first, by_ref) = ask(REF_A_IN_Q);
    assert_eq!(by_ref["ok"], true, "{by_ref}");
    assert_eq!(by_ref["overview"]["focusHeld"], true, "{by_ref}");
    // The reference stands where it stood.
    let o = &first["overview"];
    let r = index_of(o, REF_A_IN_Q) as usize;
    assert_eq!(by_ref["overview"]["x"][r], o["x"][r]);
    assert_eq!(by_ref["overview"]["y"][r], o["y"][r]);
    // A node id still anchors the primary.
    let (_, by_node) = ask("a");
    assert_eq!(by_node["ok"], true, "{by_node}");
    assert_eq!(by_node["overview"]["focusHeld"], true, "{by_node}");
}

#[test]
fn a_reference_without_an_earlier_place_cannot_be_the_focus() {
    // The earlier overview (another lens) had no reference of a in Q: the focus has no place to keep, and the request says so.
    let mut s = OverviewSession::default();
    let first = s.run(
        &request(json!({"a": [["P", "one"]], "b": [["Q"]]}), json!({})),
        1,
    );
    assert_eq!(first["ok"], true, "{first}");
    let second = s.run(
        &json!({"op": "overview", "focus": REF_A_IN_Q, "options": {"communities": 0, "groups": groups()}}),
        1,
    );
    assert_eq!(second["ok"], false, "{second}");
    assert!(
        second["error"]
            .as_str()
            .unwrap()
            .contains("no earlier place"),
        "{second}"
    );
}

#[test]
fn a_reference_is_carried_inside_a_lens_and_not_across_a_switch() {
    let lenses = json!({
        "shared": {"groups": groups(), "options": {"referenceEdges": "attributed"}},
        "plain": {"groups": json!({"a": [["P", "one"]], "b": [["Q"]], "c": [["P", "one"]], "d": [["P", "two"]]})}});
    let mut s = OverviewSession::default();
    let first = s.run(
        &json!({"op": "overview", "graph": graph(), "lenses": lenses, "lens": "shared",
            "options": {"communities": 0}}),
        1,
    );
    assert_eq!(first["ok"], true, "{first}");
    let again = s.run(
        &json!({"op": "overview", "lens": "shared", "start": {"carry": true},
            "options": {"communities": 0}}),
        1,
    );
    assert_eq!(again["ok"], true, "{again}");
    let o = &first["overview"];
    let r = index_of(o, REF_A_IN_Q) as usize;
    assert_eq!(again["overview"]["x"][r], o["x"][r]);
    // Across a switch the reference of the first lens has no counterpart: it is not an anchor in the second.
    let switched = s.run(
        &json!({"op": "overview", "lens": "plain", "start": {"carry": true},
            "options": {"communities": 0}}),
        1,
    );
    assert_eq!(switched["ok"], true, "{switched}");
    assert!(switched["overview"].get("references").is_none());
}

#[test]
fn details_and_find_answer_for_the_node_of_a_reference() {
    let store = SharedViewStore::default();
    let parse = |t: String| -> Value { serde_json::from_str(&t).unwrap() };
    let source = parse(
        store.open_source(
            &json!({"graph": graph(), "lenses": {"shared": {"groups": groups(),
            "options": {"communities": 0, "referenceEdges": "attributed"}}}})
            .to_string(),
        ),
    );
    assert_eq!(source["ok"], true, "{source}");
    let source = source["source"].as_u64().unwrap();
    let opened = parse(store.open_view(source, &json!({"lens": "shared"}).to_string()));
    assert_eq!(opened["ok"], true, "{opened}");
    let view = opened["view"].as_u64().unwrap();
    let run = |request: Value| parse(store.view_run(view, &request.to_string()));
    let drawn = run(json!({"op": "overview"}));
    assert_eq!(drawn["ok"], true, "{drawn}");

    let by_node = run(json!({"op": "details", "nodeId": "a"}));
    let by_ref = run(json!({"op": "details", "nodeId": REF_A_IN_Q}));
    assert_eq!(by_ref["ok"], true, "{by_ref}");
    // The node's answer, and `place` naming the reference asked about.
    assert_eq!(by_ref["node"]["id"], "a");
    assert_eq!(by_ref["node"]["place"], REF_A_IN_Q);
    assert!(by_node["node"].get("place").is_none());
    let mut same = by_ref.clone();
    same["node"].as_object_mut().unwrap().remove("place");
    assert_eq!(same, by_node);

    let found = run(json!({"op": "find", "query": "a", "nodeKinds": ["fn", "reference"]}));
    assert_eq!(found["ok"], true, "{found}");
    let matches = found["matches"].as_array().unwrap();
    let at_ref = matches.iter().find(|m| m["place"] == REF_A_IN_Q).unwrap();
    assert_eq!(at_ref["id"], "a");
    assert_eq!(at_ref["kind"], "fn");
    assert_eq!(at_ref["shownAs"], REF_A_IN_Q);
    let own = matches
        .iter()
        .find(|m| m["id"] == "a" && m.get("place").is_none());
    assert!(own.is_some(), "{found}");
}
