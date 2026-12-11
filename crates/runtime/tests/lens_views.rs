//! Provisional (#430, ADR 0034 addendum): lenses as views over a shared source. Several lens views are open at once on one
//! source; each answers what a session with that lens answers; each exports and imports a snapshot that names the source.
use arqlet_runtime::overview::OverviewSession;
use arqlet_runtime::shared_views::SharedViewStore;
use serde_json::{json, Value};

const N: usize = 36;

/// Cycles, a self-loop and parallel edges, in a graph large enough for groups.
fn graph() -> Value {
    let nodes: Vec<Value> = (0..N)
        .map(|i| json!({"id": format!("n{i}"), "kind": "fn", "label": format!("n{i}"), "parentId": null}))
        .collect();
    let mut edges = Vec::new();
    for i in 0..N {
        edges.push(json!({"id": format!("e{i}"), "kind": "call", "source": format!("n{i}"), "target": format!("n{}", (i * 5 + 1) % N)}));
    }
    edges.push(json!({"id": "loop", "kind": "call", "source": "n0", "target": "n0"}));
    edges.push(json!({"id": "par1", "kind": "call", "source": "n1", "target": "n2"}));
    edges.push(json!({"id": "par2", "kind": "call", "source": "n1", "target": "n2"}));
    edges.push(json!({"id": "cyc1", "kind": "call", "source": "n4", "target": "n5"}));
    edges.push(json!({"id": "cyc2", "kind": "call", "source": "n5", "target": "n4"}));
    json!({"nodes": nodes, "edges": edges})
}

fn lenses() -> Value {
    let by = |f: &dyn Fn(usize) -> Value| -> Value {
        let mut groups = serde_json::Map::new();
        for i in 0..N {
            groups.insert(format!("n{i}"), f(i));
        }
        Value::Object(groups)
    };
    json!({
        "folders": {"groups": by(&|i| json!([format!("dir{}", i % 4)]))},
        "modules": {"groups": by(&|i| json!([{"id": format!("m:{}", i % 3), "label": format!("mod {}", i % 3)}])),
                    "options": {"compressGroups": true}},
        "deep": {"groups": by(&|i| json!([format!("top{}", i % 2), format!("sub{}", i % 6)])), "depth": 1},
    })
}

fn parse(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or_else(|e| panic!("{e}: {text}"))
}

fn open_source(store: &SharedViewStore, extra: Value) -> u64 {
    let mut request = json!({"graph": graph(), "lenses": lenses()});
    for (k, v) in extra.as_object().unwrap() {
        request[k] = v.clone();
    }
    let answer = parse(&store.open_source(&request.to_string()));
    assert_eq!(answer["ok"], json!(true), "{answer}");
    answer["source"].as_u64().unwrap()
}

fn open_lens(store: &SharedViewStore, source: u64, request: Value) -> (u64, Value) {
    let answer = parse(&store.open_view(source, &request.to_string()));
    assert_eq!(answer["ok"], json!(true), "{answer}");
    (answer["view"].as_u64().unwrap(), answer)
}

fn run(store: &SharedViewStore, view: u64, request: Value) -> Value {
    parse(&store.view_run(view, &request.to_string()))
}

/// The view's answer as a session's: without what the view adds.
fn bare(mut answer: Value) -> Value {
    for key in ["sourceRevision", "viewKey", "caughtUp"] {
        answer.as_object_mut().unwrap().remove(key);
    }
    answer
}

fn overview_request(extra: Value) -> Value {
    let mut request = json!({"op": "overview", "options": {"communities": 0}});
    for (k, v) in extra.as_object().unwrap() {
        request[k] = v.clone();
    }
    request
}

/// What a session that has the lens answers to the same request.
fn session_answer(session: &mut OverviewSession, lens: &str, first: bool, extra: Value) -> Value {
    let mut request = overview_request(extra);
    request["lens"] = json!(lens);
    request["lenses"] = lenses();
    if first {
        request["graph"] = graph();
    }
    session.run(&request, 1)
}

#[test]
fn three_lens_views_open_at_once_answer_what_sessions_answer() {
    let store = SharedViewStore::default();
    let source = open_source(&store, json!({}));
    let names = ["folders", "modules", "deep"];
    let views: Vec<u64> = names
        .iter()
        .map(|n| open_lens(&store, source, json!({"lens": n})).0)
        .collect();
    let mut sessions: Vec<OverviewSession> =
        names.iter().map(|_| OverviewSession::default()).collect();
    // Interleaved, in an order that is not the opening order: each view keeps its own state.
    for round in 0..3 {
        for i in [2usize, 0, 1] {
            let extra = match round {
                0 => json!({}),
                1 => json!({"start": {"settle": 20}}),
                _ => json!({"focus": format!("n{}", i + 3)}),
            };
            let got = run(&store, views[i], overview_request(extra.clone()));
            let want = session_answer(&mut sessions[i], names[i], round == 0, extra);
            assert_eq!(got["ok"], true, "{got}");
            assert_eq!(bare(got), want, "round {round}, lens {}", names[i]);
        }
    }
    // The views differ from each other (the lenses are different hierarchies).
    let a = run(&store, views[0], overview_request(json!({"start": {}})));
    let b = run(&store, views[1], overview_request(json!({"start": {}})));
    assert_ne!(a["overview"]["ids"], b["overview"]["ids"]);
}

/// The graph with what the shared hierarchy reads by index: a node of shape
/// `busLine` with edges, and edge weights.
fn graph_with_extras() -> Value {
    let mut graph = graph();
    graph["nodes"].as_array_mut().unwrap().push(
        json!({"id": "bus", "kind": "bus", "label": "bus", "parentId": null, "shape": "busLine"}),
    );
    let edges = graph["edges"].as_array_mut().unwrap();
    for (i, to) in ["n3", "n9", "n20"].iter().enumerate() {
        edges.push(json!({"id": format!("bus{i}"), "kind": "tap", "source": "bus", "target": to}));
    }
    edges
        .push(json!({"id": "heavy", "kind": "call", "source": "n2", "target": "n11", "weight": 4}));
    graph
}

#[test]
fn three_lens_views_that_share_the_graph_answer_what_sessions_answer_with_edge_data() {
    let store = SharedViewStore::default();
    let request = json!({"graph": graph_with_extras(), "lenses": lenses()});
    let answer = parse(&store.open_source(&request.to_string()));
    assert_eq!(answer["ok"], json!(true), "{answer}");
    let source = answer["source"].as_u64().unwrap();
    let names = ["folders", "modules", "deep"];
    let views: Vec<u64> = names
        .iter()
        .map(|n| open_lens(&store, source, json!({"lens": n})).0)
        .collect();
    let mut sessions: Vec<OverviewSession> =
        names.iter().map(|_| OverviewSession::default()).collect();
    let flags = json!({"edgeData": true, "edgeIds": true, "containerStats": true, "shownBy": true});
    for round in 0..3 {
        for i in [1usize, 2, 0] {
            let mut extra = flags.clone();
            match round {
                0 => {}
                1 => extra["start"] = json!({"settle": 20}),
                _ => extra["focus"] = json!(format!("n{}", i + 3)),
            }
            let got = run(&store, views[i], overview_request(extra.clone()));
            assert_eq!(got["ok"], true, "{got}");
            let mut want_request = overview_request(extra);
            want_request["lens"] = json!(names[i]);
            want_request["lenses"] = lenses();
            if round == 0 {
                want_request["graph"] = graph_with_extras();
            }
            let want = sessions[i].run(&want_request, 1);
            assert_eq!(bare(got), want, "round {round}, lens {}", names[i]);
        }
    }
    // The edges a view lists are the resolved ones, by id, as the session lists them.
    let a = run(
        &store,
        views[0],
        overview_request(json!({"edgeIds": true, "start": {}})),
    );
    let ids: Vec<&str> = a["overview"]["edgeIds"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e.as_str().unwrap())
        .collect();
    assert!(ids.contains(&"heavy"), "{ids:?}");
    assert!(
        !a["overview"]["busLines"].as_array().unwrap().is_empty(),
        "{a}"
    );
}

#[test]
fn the_lenses_share_the_graph_and_an_extra_view_costs_little() {
    let store = SharedViewStore::default();
    let source = open_source(&store, json!({}));
    let (first, _) = open_lens(&store, source, json!({"lens": "folders"}));
    run(&store, first, overview_request(json!({})));
    let one = parse(&store.view_run(first, r#"{"op":"memory"}"#));
    assert_eq!(one["scope"], "view");
    assert!(
        one["total"].as_u64().unwrap() < one["sharedSourceTotal"].as_u64().unwrap() * 4,
        "{one}"
    );
    // Opening a lens view alone (no overview yet) holds nothing of the graph.
    let (second, _) = open_lens(&store, source, json!({"lens": "modules"}));
    let idle = parse(&store.view_run(second, r#"{"op":"memory"}"#));
    assert!(idle["total"].as_u64().unwrap() < 4096, "{idle}");
}

#[test]
fn switching_between_open_lens_views_lays_nothing_out() {
    let store = SharedViewStore::default();
    let source = open_source(&store, json!({}));
    let (a, _) = open_lens(
        &store,
        source,
        json!({"lens": "folders", "overview": overview_request(json!({}))}),
    );
    let before = run(&store, a, json!({"op": "exportLens"}));
    let (b, opened) = open_lens(
        &store,
        source,
        json!({"lens": "modules", "overview": overview_request(json!({}))}),
    );
    assert!(opened["overview"]["ids"].is_array());
    // The other lens's overview left this one as it was (same drawing, same state), and reading it again changes nothing.
    let after = run(&store, a, json!({"op": "exportLens"}));
    assert_eq!(before["snapshot"], after["snapshot"]);
    let again = run(&store, a, json!({"op": "exportLens"}));
    assert_eq!(after, again);
    // The other view has its own drawing, of its own lens.
    let other = run(&store, b, json!({"op": "exportLens"}));
    assert_ne!(
        after["snapshot"]["overview"]["drawing"]["ids"],
        other["snapshot"]["overview"]["drawing"]["ids"]
    );
}

#[test]
fn a_lens_view_answers_nothing_it_has_no_drawing_for() {
    let store = SharedViewStore::default();
    let source = open_source(&store, json!({}));
    let (view, _) = open_lens(&store, source, json!({"lens": "folders"}));
    for op in ["scene", "toggle"] {
        let r = run(&store, view, json!({"op": op}));
        assert_eq!(r["ok"], false, "{r}");
        assert!(r["error"].as_str().unwrap().contains("lens view"), "{r}");
    }
    let r = run(&store, view, overview_request(json!({"lens": "modules"})));
    assert_eq!(r["ok"], false, "{r}");
    let r = run(&store, view, overview_request(json!({"graph": graph()})));
    assert_eq!(r["ok"], false, "{r}");
    let unknown = parse(&store.open_view(source, r#"{"lens":"nope"}"#));
    assert_eq!(unknown["ok"], false);
    assert!(unknown["error"]
        .as_str()
        .unwrap()
        .contains("not registered"));
    let limit = parse(&store.open_view(source, r#"{"lens":"folders","limit":10}"#));
    assert_eq!(limit["ok"], false, "{limit}");
}

#[test]
fn the_threads_do_not_change_a_lens_views_answer() {
    let store = SharedViewStore::default();
    let source = open_source(&store, json!({}));
    let (one, _) = open_lens(&store, source, json!({"lens": "modules"}));
    let (four, _) = open_lens(&store, source, json!({"lens": "modules"}));
    let a = run(&store, one, overview_request(json!({"threads": 1})));
    let b = run(&store, four, overview_request(json!({"threads": 4})));
    assert_eq!(bare(a), bare(b));
}

/// A view with an overview drawn, and a session that has had the same requests.
fn drawn(store: &SharedViewStore, source: u64, lens: &str) -> (u64, OverviewSession) {
    let (view, _) = open_lens(store, source, json!({"lens": lens}));
    let mut session = OverviewSession::default();
    for (n, extra) in [json!({}), json!({"start": {"settle": 10}})]
        .into_iter()
        .enumerate()
    {
        let got = run(store, view, overview_request(extra.clone()));
        assert_eq!(bare(got), session_answer(&mut session, lens, n == 0, extra));
    }
    (view, session)
}

#[test]
fn a_snapshot_round_trips_byte_for_byte_on_the_same_revision() {
    let store = SharedViewStore::default();
    let source = open_source(&store, json!({"id": "g"}));
    let (view, mut session) = drawn(&store, source, "modules");
    let exported = run(&store, view, json!({"op": "exportLens"}));
    assert_eq!(exported["ok"], true, "{exported}");
    let snapshot = exported["snapshot"].clone();
    // Lean: it names the source, it does not hold the graph.
    assert!(snapshot["source"].get("graph").is_none());
    assert_eq!(snapshot["source"]["id"], "g");
    assert_eq!(snapshot["source"]["revision"], 1);
    assert_eq!(snapshot["lens"]["name"], "modules");
    let drawing = snapshot["overview"]["drawing"].clone();
    assert!(drawing["ids"].is_array());

    store.close_view(view);
    let (restored, answer) = open_lens(&store, source, json!({"snapshot": snapshot}));
    assert_eq!(answer["restored"], true);
    // What was exported is what is restored: the drawing, not a drawing made again.
    assert_eq!(answer["overview"], drawing);
    let again = run(&store, restored, json!({"op": "exportLens"}));
    assert_eq!(again["snapshot"], snapshot);
    // And it continues as the session does, from the restored places.
    for extra in [
        json!({"start": {}}),
        json!({"focus": "n7"}),
        json!({"start": {"carry": true}}),
    ] {
        let got = run(&store, restored, overview_request(extra.clone()));
        let want = session_answer(&mut session, "modules", false, extra.clone());
        assert_eq!(got["ok"], true, "{got} for {extra}");
        assert_eq!(bare(got), want, "{extra}");
    }
}

#[test]
fn a_snapshot_with_a_parent_out_of_range_or_a_place_not_a_number_is_refused() {
    let store = SharedViewStore::default();
    let source = open_source(&store, json!({"id": "g"}));
    let (view, _) = drawn(&store, source, "modules");
    let snapshot = run(&store, view, json!({"op": "exportLens"}))["snapshot"].clone();
    let n = snapshot["overview"]["state"]["ids"]
        .as_array()
        .unwrap()
        .len();
    assert!(n > 1);
    let mut far = snapshot.clone();
    far["overview"]["state"]["parents"][0] = json!(n + 99);
    let mut own = snapshot.clone();
    own["overview"]["state"]["parents"][0] = json!(0);
    let mut text = snapshot.clone();
    text["overview"]["state"]["last"]["x"][0] = json!("left");
    let refused = run(&store, view, json!({"op": "memory", "ifBehind": "bogus"}));
    assert_eq!(refused["ok"], false, "{refused}");
    for bad in [far, own, text] {
        let answer = parse(&store.open_view(source, &json!({"snapshot": bad}).to_string()));
        assert_eq!(answer["ok"], false, "{answer}");
    }
}

#[test]
fn the_snapshot_of_a_view_without_a_whole_drawing_restores_its_places() {
    let store = SharedViewStore::default();
    let source = open_source(&store, json!({}));
    let (view, _) = open_lens(&store, source, json!({"lens": "folders"}));
    run(&store, view, overview_request(json!({"columns": true})));
    let exported = run(&store, view, json!({"op": "exportLens"}));
    assert_eq!(exported["ok"], true, "{exported}");
    assert!(exported["snapshot"]["overview"]["drawing"].is_null());
    assert!(exported["snapshot"]["overview"]["state"]["last"]["x"].is_array());
}

fn write(store: &SharedViewStore, source: u64, patch: Value) -> Value {
    parse(&store.source_run(source, &json!({"op": "patch", "patch": patch}).to_string()))
}

fn add_node_patch(id: &str, to: &str) -> Value {
    json!({"nodes": [{"id": id, "kind": "fn", "label": id, "parentId": null}],
        "edges": [{"id": format!("e-{id}"), "kind": "call", "source": id, "target": to}]})
}

#[test]
fn find_and_details_of_a_lens_view_are_in_the_lenss_terms() {
    let store = SharedViewStore::default();
    let source = open_source(&store, json!({}));
    let (view, _) = open_lens(&store, source, json!({"lens": "folders"}));
    // Before an overview there are no groups to answer with.
    let early = run(&store, view, json!({"op": "find", "query": "n1"}));
    assert_eq!(early["ok"], false, "{early}");
    assert!(
        early["error"].as_str().unwrap().contains("overview"),
        "{early}"
    );
    let drawn = run(&store, view, overview_request(json!({})));
    let ids: Vec<String> = serde_json::from_value(drawn["overview"]["ids"].clone()).unwrap();
    let group = |name: &str| ids.iter().find(|i| i.ends_with(name)).unwrap().clone();

    // find: nodes by label or id, ranked as the layered find ranks, the lens's groups as containers.
    let found = run(&store, view, json!({"op": "find", "query": "n13"}));
    assert_eq!(found["ok"], true, "{found}");
    assert_eq!(found["total"], 1, "{found}");
    let m = &found["matches"][0];
    assert_eq!(
        (m["id"].as_str(), m["kind"].as_str()),
        (Some("n13"), Some("fn"))
    );
    assert_eq!(
        m["parents"],
        json!([group("dir1")]),
        "n13 is in dir1 (13 % 4)"
    );
    assert_eq!(m["shownAs"], "n13");
    assert_eq!(found["sourceRevision"], 1, "{found}");
    // The groups are found too: their ids are the clusters' ids.
    let groups = run(
        &store,
        view,
        json!({"op": "find", "query": "dir", "nodeKinds": ["group"]}),
    );
    assert_eq!(groups["total"], 4, "{groups}");
    assert_eq!(groups["matches"][0]["kind"], "group");
    assert_eq!(groups["matches"][0]["parents"], json!([]));
    // limit, and a budget that runs out is refused as in the layered find.
    let limited = run(
        &store,
        view,
        json!({"op": "find", "query": "n", "limit": 3}),
    );
    assert_eq!(
        (
            limited["matches"].as_array().unwrap().len(),
            limited["total"].as_u64()
        ),
        (3, Some(36))
    );
    let over = run(
        &store,
        view,
        json!({"op": "find", "query": "n", "maxSteps": 5}),
    );
    assert_eq!(over["ok"], false, "{over}");
    let partial = run(
        &store,
        view,
        json!({"op": "find", "query": "n", "maxSteps": 5, "overBudget": "answer"}),
    );
    assert_eq!(partial["truncated"], true, "{partial}");
    assert_eq!(run(&store, view, json!({"op": "find"}))["ok"], false);

    // details of a node, of a group, of an edge.
    let node = run(&store, view, json!({"op": "details", "nodeId": "n5"}));
    assert_eq!(node["ok"], true, "{node}");
    let n = &node["node"];
    assert_eq!(n["parents"], json!([group("dir1")]), "{node}");
    assert_eq!(
        (n["shownAs"].as_str(), n["collapsed"].as_bool()),
        (Some("n5"), Some(false))
    );
    assert_eq!(
        (n["children"].as_u64(), n["descendants"].as_u64()),
        (Some(0), Some(0))
    );
    assert_eq!(
        (n["incoming"].as_u64(), n["outgoing"].as_u64()),
        (Some(2), Some(2))
    );
    assert!(n["bounds"]["width"].as_f64().unwrap() > 0.0, "{node}");
    let dir = run(
        &store,
        view,
        json!({"op": "details", "nodeId": group("dir1")}),
    );
    let d = &dir["node"];
    assert_eq!(
        (
            d["kind"].as_str(),
            d["children"].as_u64(),
            d["descendants"].as_u64()
        ),
        (Some("group"), Some(9), Some(9)),
        "{dir}"
    );
    assert_eq!(
        (d["incoming"].as_u64(), d["outgoing"].as_u64()),
        (Some(0), Some(0))
    );
    let edge = run(&store, view, json!({"op": "details", "edgeId": "par1"}));
    assert_eq!(edge["edge"]["source"], "n1", "{edge}");
    assert_eq!(edge["edge"]["route"], Value::Null);
    for bad in [
        json!({"nodeId": "nope"}),
        json!({"edgeId": "nope"}),
        json!({}),
        json!({"nodeId": "n1", "edgeId": "e1"}),
    ] {
        let mut request = json!({"op": "details"});
        for (k, v) in bad.as_object().unwrap() {
            request[k] = v.clone();
        }
        assert_eq!(run(&store, view, request)["ok"], false);
    }
    // Other lenses answer in their own terms.
    let (other, _) = open_lens(&store, source, json!({"lens": "modules"}));
    run(&store, other, overview_request(json!({})));
    let m = run(
        &store,
        other,
        json!({"op": "find", "query": "mod 1", "nodeKinds": ["group"]}),
    );
    assert_eq!(m["total"], 1, "{m}");
}

#[test]
fn reads_of_a_lens_view_after_a_write_say_what_they_need() {
    let store = SharedViewStore::default();
    let source = open_source(&store, json!({}));
    let (view, _) = open_lens(&store, source, json!({"lens": "folders"}));
    run(&store, view, overview_request(json!({})));
    let patched = write(&store, source, add_node_patch("late", "n0"));
    assert_eq!(patched["ok"], true, "{patched}");
    // The overview is of the older graph: a read that is in its terms is refused until the next overview carries the new graph.
    let refused = run(&store, view, json!({"op": "find", "query": "late"}));
    assert_eq!(refused["ok"], false, "{refused}");
    assert!(
        refused["error"].as_str().unwrap().contains("overview"),
        "{refused}"
    );
    run(
        &store,
        view,
        overview_request(json!({"start": {"carry": true}})),
    );
    let found = run(&store, view, json!({"op": "find", "query": "late"}));
    assert_eq!(found["total"], 1, "{found}");
    assert_eq!(found["sourceRevision"], 2, "{found}");
}

#[cfg(feature = "query")]
#[test]
fn a_query_of_a_lens_view_is_answered_by_the_source() {
    let store = SharedViewStore::default();
    let source = open_source(&store, json!({}));
    let (view, _) = open_lens(&store, source, json!({"lens": "folders"}));
    let ask = json!({"op": "query", "query": "MATCH (n:fn) RETURN count(n)"});
    let through_view = run(&store, view, ask.clone());
    assert_eq!(through_view["ok"], true, "{through_view}");
    assert_eq!(through_view["rows"], json!([[36]]), "{through_view}");
    assert_eq!(through_view["answeredBy"], "source");
    assert_eq!(through_view["sourceRevision"], 1);
    let direct = parse(&store.source_read(source, &ask.to_string()));
    assert_eq!(direct["rows"], through_view["rows"]);
    // A view that is behind says so, and the answer reads the source's new graph.
    write(&store, source, add_node_patch("late", "n0"));
    let behind = run(&store, view, ask);
    assert_eq!(behind["rows"], json!([[37]]), "{behind}");
    assert_eq!(
        (behind["behind"].as_bool(), behind["viewRevision"].as_u64()),
        (Some(true), Some(1))
    );
    assert_eq!(behind["sourceRevision"], 2);
}

#[test]
fn a_write_leaves_a_lens_view_behind_and_it_catches_up_on_its_next_overview() {
    let store = SharedViewStore::default();
    let source = open_source(&store, json!({}));
    let (view, _) = drawn(&store, source, "folders");
    let written = write(&store, source, add_node_patch("fresh", "n3"));
    assert_eq!(written["ok"], true, "{written}");
    assert_eq!(written["sourceRevision"], 2);
    // Behind: it never answers from the old graph silently.
    let old = run(
        &store,
        view,
        overview_request(json!({"ifBehind": "answer"})),
    );
    assert_eq!(old["behind"], true, "{old}");
    assert!(old["overview"]["ids"].is_array());
    let trace = run(
        &store,
        view,
        json!({"op": "overviewNeighbourhood", "node": "n3"}),
    );
    assert_eq!(trace["ok"], false, "{trace}");
    assert!(
        trace["error"].as_str().unwrap().contains("older graph"),
        "{trace}"
    );
    assert_eq!(trace["caughtUp"]["rebuilt"], true, "{trace}");
    let export = run(&store, view, json!({"op": "exportLens"}));
    assert_eq!(export["ok"], false, "{export}");
    // The next overview carries the new graph: as a session given it.
    let got = run(
        &store,
        view,
        overview_request(json!({"start": {"carry": true}})),
    );
    assert_eq!(got["ok"], true, "{got}");
    assert!(got["overview"]["ids"]
        .as_array()
        .unwrap()
        .iter()
        .any(|i| i == "fresh"));
    assert_eq!(got["sourceRevision"], 2);
    let ok = run(&store, view, json!({"op": "exportLens"}));
    assert_eq!(ok["ok"], true, "{ok}");
}

#[test]
fn layout_on_write_lays_a_lens_view_out_after_the_write() {
    let store = SharedViewStore::default();
    let source = open_source(&store, json!({}));
    let (view, _) = open_lens(
        &store,
        source,
        json!({"lens": "modules", "layoutOn": "write", "catchUp": "patch", "overview": overview_request(json!({}))}),
    );
    let written = write(&store, source, add_node_patch("fresh", "n3"));
    assert_eq!(written["laidOut"], json!([view]), "{written}");
    let drawing = run(&store, view, json!({"op": "exportLens"}));
    assert_eq!(drawing["ok"], true, "{drawing}");
    assert!(drawing["snapshot"]["overview"]["drawing"]["ids"]
        .as_array()
        .unwrap()
        .iter()
        .any(|i| i == "fresh"));
}

#[test]
fn a_snapshot_restores_in_a_newer_source_and_catches_up() {
    let store = SharedViewStore::default();
    let source = open_source(&store, json!({"id": "g"}));
    let (view, mut session) = drawn(&store, source, "deep");
    let snapshot = run(&store, view, json!({"op": "exportLens"}))["snapshot"].clone();
    let written = write(&store, source, add_node_patch("fresh", "n3"));
    assert_eq!(written["ok"], true);
    let (restored, answer) = open_lens(&store, source, json!({"snapshot": snapshot}));
    assert_eq!(answer["behind"], true, "{answer}");
    assert_eq!(answer["viewRevision"], 1);
    assert_eq!(answer["overview"], snapshot["overview"]["drawing"]);
    // Behind: no silent answer from the old graph.
    assert_eq!(
        run(&store, restored, json!({"op": "exportLens"}))["ok"],
        false
    );
    // The session given the new graph and a carry answers what the view does.
    let mut request = overview_request(json!({"start": {"carry": true}}));
    request["lens"] = json!("deep");
    request["lenses"] = lenses();
    let mut g = graph();
    let patch = add_node_patch("fresh", "n3");
    g["nodes"]
        .as_array_mut()
        .unwrap()
        .push(patch["nodes"][0].clone());
    g["edges"]
        .as_array_mut()
        .unwrap()
        .push(patch["edges"][0].clone());
    request["graph"] = g;
    let want = session.run(&request, 1);
    let got = run(
        &store,
        restored,
        overview_request(json!({"start": {"carry": true}})),
    );
    assert_eq!(got["ok"], true, "{got}");
    assert_eq!(bare(got), want);
}

#[test]
fn a_snapshot_of_another_source_is_refused() {
    let store = SharedViewStore::default();
    let source = open_source(&store, json!({"id": "g"}));
    let (view, _) = drawn(&store, source, "folders");
    let snapshot = run(&store, view, json!({"op": "exportLens"}))["snapshot"].clone();
    let refused = |source: u64, snapshot: &Value, needle: &str| {
        let r = parse(&store.open_view(source, &json!({"snapshot": snapshot}).to_string()));
        assert_eq!(r["ok"], false, "{r}");
        assert!(r["error"].as_str().unwrap().contains(needle), "{r}");
    };
    // Another id.
    let named = open_source(&store, json!({"id": "other"}));
    refused(named, &snapshot, "names source");
    // No id at all.
    let nameless = open_source(&store, json!({}));
    refused(nameless, &snapshot, "names source");
    // Another graph under the same id: another origin.
    let mut other_graph = graph();
    other_graph["nodes"][0]["label"] = json!("changed");
    let r = parse(
        &store
            .open_source(&json!({"graph": other_graph, "lenses": lenses(), "id": "g"}).to_string()),
    );
    refused(r["source"].as_u64().unwrap(), &snapshot, "origin");
    // Ahead of the source.
    let mut ahead = snapshot.clone();
    ahead["source"]["revision"] = json!(9);
    ahead["descriptor"]["sourceRevision"] = json!(9);
    refused(source, &ahead, "ahead");
    // The same revision but not the same graph.
    let mut forged = snapshot.clone();
    forged["source"]["digest"] = json!("0000000000000000");
    refused(source, &forged, "digest");
    // A lens of the same name with another definition.
    let redefined = parse(&store.source_run(
        source,
        &json!({"op": "lenses", "lenses": {"folders": {"groups": {"n0": ["x"]}}}}).to_string(),
    ));
    assert_eq!(redefined["ok"], true, "{redefined}");
    refused(source, &snapshot, "another definition");
    // Not a lens snapshot, and fields beside it.
    refused(source, &json!({"kind": "view"}), "kind");
    let r = parse(&store.open_view(
        source,
        &json!({"snapshot": snapshot, "limit": 3}).to_string(),
    ));
    assert_eq!(r["ok"], false, "{r}");
}

#[test]
fn a_full_set_opens_a_source_of_its_own_with_all_its_lens_views() {
    let backend = SharedViewStore::default();
    let source = open_source(&backend, json!({"id": "g"}));
    let (a, _) = drawn(&backend, source, "folders");
    let (b, _) = drawn(&backend, source, "modules");
    // A write first: the set carries the source's revision.
    assert_eq!(
        write(&backend, source, add_node_patch("fresh", "n3"))["ok"],
        true
    );
    for view in [a, b] {
        let r = run(
            &backend,
            view,
            overview_request(json!({"start": {"carry": true}})),
        );
        assert_eq!(r["ok"], true, "{r}");
    }
    let lean = parse(&backend.source_run(source, r#"{"op":"exportLenses"}"#));
    assert_eq!(lean["ok"], true, "{lean}");
    assert!(lean["snapshot"]["source"].get("graph").is_none());
    let full = parse(&backend.source_run(source, r#"{"op":"exportLenses","full":true}"#));
    assert_eq!(full["views"], json!([a, b]));
    let set = full["snapshot"].clone();
    assert!(set["source"]["graph"]["nodes"].is_array());

    // A host without the source: the browser.
    let browser = SharedViewStore::default();
    let refused = parse(&browser.open_source(&json!({"lensSet": lean["snapshot"]}).to_string()));
    assert_eq!(refused["ok"], false, "{refused}");
    let opened = parse(&browser.open_source(&json!({"lensSet": set}).to_string()));
    assert_eq!(opened["ok"], true, "{opened}");
    assert_eq!(opened["sourceRevision"], 2);
    assert_eq!(opened["views"].as_array().unwrap().len(), 2);
    let sid = opened["source"].as_u64().unwrap();
    let again = parse(&browser.source_run(sid, r#"{"op":"exportLenses","full":true}"#));
    assert_eq!(again["snapshot"], set);
    // The restored views continue as the originals.
    let (va, vb) = (
        opened["views"][0]["view"].as_u64().unwrap(),
        opened["views"][1]["view"].as_u64().unwrap(),
    );
    for (original, copy) in [(a, va), (b, vb)] {
        let want = run(&backend, original, overview_request(json!({"start": {}})));
        let got = run(&browser, copy, overview_request(json!({"start": {}})));
        assert_eq!(bare(got), bare(want));
    }
    // A set whose graph is not the one its digest names is refused.
    let mut damaged = set.clone();
    damaged["source"]["graph"]["nodes"][1]["label"] = json!("tampered");
    let r = parse(&browser.open_source(&json!({"lensSet": damaged}).to_string()));
    assert_eq!(r["ok"], false, "{r}");
    assert!(r["error"].as_str().unwrap().contains("digest"), "{r}");
}

#[test]
fn a_descriptor_opens_the_lens_view_again_and_names_the_lens_by_key() {
    let store = SharedViewStore::default();
    let source = open_source(&store, json!({"id": "g"}));
    let (view, _) = drawn(&store, source, "modules");
    let d = run(&store, view, json!({"op": "descriptor"}));
    assert_eq!(d["ok"], true, "{d}");
    let descriptor = d["descriptor"].clone();
    assert_eq!(descriptor["lens"], "modules");
    assert!(descriptor["lensKey"].is_string());
    assert!(descriptor.get("limit").is_none());
    let (again, answer) = open_lens(&store, source, json!({"descriptor": descriptor}));
    assert_eq!(answer["viewKey"], d["viewKey"]);
    // The descriptor describes a fresh drawing: the same as the first overview request of the view.
    let fresh = run(&store, again, overview_request(json!({})));
    assert_eq!(fresh["ok"], true);
    // A lens registered again with another definition is not the descriptor's.
    store.source_run(
        source,
        &json!({"op": "lenses", "lenses": {"modules": {"groups": {"n0": ["x"]}}}}).to_string(),
    );
    let r = parse(&store.open_view(source, &json!({"descriptor": descriptor}).to_string()));
    assert_eq!(r["ok"], false, "{r}");
    assert!(r["error"].as_str().unwrap().contains("not the one"), "{r}");
}

#[test]
fn registering_lenses_is_checked_and_changes_no_revision() {
    let store = SharedViewStore::default();
    let source = open_source(&store, json!({}));
    let bad = parse(&store.source_run(
        source,
        &json!({"op": "lenses", "lenses": {"x": {"groups": {}}, "y": {"nope": 1}}}).to_string(),
    ));
    assert_eq!(bad["ok"], false, "{bad}");
    let ok = parse(
        &store.source_run(
            source,
            &json!({"op": "lenses", "lenses": {"x": {"groups": {"n0": ["a"]}}, "folders": null}})
                .to_string(),
        ),
    );
    assert_eq!(ok["ok"], true, "{ok}");
    assert_eq!(ok["sourceRevision"], 1);
    assert!(ok["lenses"].get("x").is_some() && ok["lenses"].get("folders").is_none());
    assert!(
        ok["lenses"].get("y").is_none(),
        "a refused set registers nothing"
    );
}

/// The place of a node in an overview answer.
fn place_of(overview: &Value, id: &str) -> (f64, f64) {
    let at = overview["ids"]
        .as_array()
        .unwrap()
        .iter()
        .position(|i| i == id)
        .unwrap();
    (
        overview["x"][at].as_f64().unwrap(),
        overview["y"][at].as_f64().unwrap(),
    )
}

#[test]
fn a_lens_view_opened_with_a_focus_from_another_view_keeps_the_nodes_place() {
    let store = SharedViewStore::default();
    let source = open_source(&store, json!({}));
    let (from, _) = open_lens(&store, source, json!({"lens": "folders"}));
    let first = run(&store, from, overview_request(json!({})));
    let before = place_of(&first["overview"], "n5");
    // The same switch in a session: the next lens with a focus, continued from the last overview.
    let mut session = OverviewSession::default();
    session_answer(&mut session, "folders", true, json!({}));
    let want = session_answer(&mut session, "modules", false, json!({"focus": "n5"}));
    // The same in a view: another lens view opened from the first one's places.
    let (to, answer) = open_lens(
        &store,
        source,
        json!({"lens": "modules", "carryFrom": from, "overview": overview_request(json!({"focus": "n5"}))}),
    );
    assert_eq!(answer["overview"]["focusHeld"], true, "{answer}");
    assert_eq!(place_of(&answer["overview"], "n5"), before);
    assert_eq!(bare(answer.clone())["overview"], want["overview"]);
    // The view it came from is as it was.
    let again = run(&store, from, overview_request(json!({"start": {}})));
    assert_eq!(place_of(&again["overview"], "n5"), before);
    assert!(to != from);
    // Refused with the reason: no overview yet, another source, not a lens view, a start of its own, no lens.
    let (idle, _) = open_lens(&store, source, json!({"lens": "deep"}));
    let other = open_source(&store, json!({"id": "other"}));
    let plain = parse(&store.open_view(other, r#"{"limit": 10}"#));
    for (request, word) in [
        (json!({"lens": "modules", "carryFrom": idle}), "no overview"),
        (
            json!({"lens": "modules", "carryFrom": from + 1000}),
            "unknown",
        ),
        (
            json!({"lens": "modules", "carryFrom": plain["view"]}),
            "another source",
        ),
        (
            json!({"lens": "modules", "carryFrom": from, "overview": {"start": {"settle": 3}}}),
            "give one",
        ),
        (json!({"carryFrom": from}), "needs a lens"),
    ] {
        let r = parse(&store.open_view(source, &request.to_string()));
        assert_eq!(r["ok"], false, "{request}: {r}");
        assert!(
            r.to_string().to_lowercase().contains(word),
            "{request}: {r}"
        );
    }
}

#[test]
fn a_lens_view_keeps_its_focus_and_cut_depth_as_its_own_state() {
    let store = SharedViewStore::default();
    let source = open_source(&store, json!({"id": "g"}));
    let (view, _) = open_lens(&store, source, json!({"lens": "deep"}));
    // `deep` is two levels with a cut of 1 in its own definition; a view's depth only cuts further (0: no groups).
    let full = run(&store, view, overview_request(json!({})));
    let groups = |answer: &Value| {
        answer["overview"]["kind"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|k| {
                k.as_u64()
                    == answer["overview"]["kinds"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .position(|n| n == "group")
                        .map(|p| p as u64)
            })
            .count()
    };
    assert!(groups(&full) > 0);
    let cut = run(&store, view, overview_request(json!({"depth": 0})));
    assert_eq!(cut["ok"], true, "{cut}");
    assert_eq!(groups(&cut), 0, "{cut}");
    // Kept: the next request without a depth is cut too, and the descriptor says so.
    let next = run(
        &store,
        view,
        overview_request(json!({"start": {"settle": 5}})),
    );
    assert_eq!(groups(&next), 0);
    let d = run(&store, view, json!({"op": "descriptor"}));
    assert_eq!(d["descriptor"]["depth"], 0, "{d}");
    // A focus is state too: given once, it stays in the descriptor (not only in the last request), and anchors the request that gives it.
    let focused = run(
        &store,
        view,
        overview_request(json!({"depth": null, "focus": "n4"})),
    );
    assert_eq!(focused["ok"], true, "{focused}");
    assert_eq!(focused["overview"]["focusHeld"], true, "{focused}");
    assert!(groups(&focused) > 0);
    let later = run(
        &store,
        view,
        overview_request(json!({"start": {"settle": 5}})),
    );
    assert_eq!(later["ok"], true, "{later}");
    let d = run(&store, view, json!({"op": "descriptor"}));
    assert_eq!(d["descriptor"]["focus"], "n4", "{d}");
    assert!(d["descriptor"].get("depth").is_none(), "{d}");
    assert!(d["descriptor"]["overview"].get("focus").is_none(), "{d}");
    // The descriptor opens the view again with both (a focus has nothing to continue from at a fresh open: it is not applied).
    run(
        &store,
        view,
        overview_request(json!({"depth": 1, "focus": null})),
    );
    let descriptor = run(&store, view, json!({"op": "descriptor"}))["descriptor"].clone();
    assert_eq!(descriptor["depth"], 1);
    assert!(descriptor.get("focus").is_none());
    let (again, answer) = open_lens(&store, source, json!({"descriptor": descriptor}));
    assert_eq!(answer["ok"], true, "{answer}");
    let d2 = run(&store, again, json!({"op": "descriptor"}));
    assert_eq!(d2["descriptor"]["depth"], 1, "{d2}");
    // Refused: a focus or depth that is not one.
    for bad in [
        json!({"focus": 3}),
        json!({"depth": "x"}),
        json!({"depth": -1}),
    ] {
        assert_eq!(run(&store, view, overview_request(bad))["ok"], false);
    }
    // A view's snapshot carries them.
    let exported = run(&store, view, json!({"op": "exportLens"}));
    assert_eq!(exported["snapshot"]["descriptor"]["depth"], 1, "{exported}");
}

/// A lens descriptor takes `focus` (and `depth`) as its own state: opened again, the view keeps the focus (#442 review).
#[test]
fn a_lens_descriptor_with_a_focus_opens() {
    let store = SharedViewStore::default();
    let source = open_source(&store, json!({"id": "g"}));
    let (view, _) = open_lens(&store, source, json!({"lens": "folders"}));
    // A focus continues from the view's last overview: one comes first.
    run(&store, view, overview_request(json!({})));
    let focused = run(&store, view, overview_request(json!({"focus": "n4"})));
    assert_eq!(focused["ok"], true, "{focused}");
    let descriptor = run(&store, view, json!({"op": "descriptor"}))["descriptor"].clone();
    assert_eq!(descriptor["focus"], "n4", "{descriptor}");
    let (_, answer) = open_lens(&store, source, json!({"descriptor": descriptor}));
    assert_eq!(answer["ok"], json!(true), "{answer}");
}

// ---- #376: the lens travels in the view descriptor (`lensDef`); the source's registry is not needed ----

/// A source that holds no lens.
fn open_bare_source(store: &SharedViewStore) -> u64 {
    let answer = parse(&store.open_source(&json!({"graph": graph(), "id": "g"}).to_string()));
    assert_eq!(answer["ok"], json!(true), "{answer}");
    answer["source"].as_u64().unwrap()
}

fn another_modules() -> Value {
    json!({"op": "lenses", "lenses": {"modules": {"groups": {"n0": ["x"]}}}})
}

#[test]
fn a_lens_given_by_definition_answers_what_the_registered_lens_answers() {
    let store = SharedViewStore::default();
    let registered = open_source(&store, json!({"id": "g"}));
    let bare_source = open_bare_source(&store);
    for name in ["folders", "modules", "deep"] {
        for threads in [1, 4] {
            let (a, _) = open_lens(&store, registered, json!({"lens": name}));
            let (b, answer) = open_lens(
                &store,
                bare_source,
                json!({"lens": name, "lensDef": lenses()[name]}),
            );
            assert_eq!(answer["lens"], name);
            for extra in [
                json!({"threads": threads}),
                json!({"threads": threads, "start": {"settle": 10}}),
                json!({"threads": threads, "focus": "n7"}),
            ] {
                let got = run(&store, b, overview_request(extra.clone()));
                let want = run(&store, a, overview_request(extra.clone()));
                assert_eq!(got["ok"], true, "{got}");
                assert_eq!(bare(got), bare(want), "{name}, {extra}");
            }
        }
    }
}

#[test]
fn the_descriptor_carries_the_lens_and_opens_where_the_registry_is_empty() {
    let store = SharedViewStore::default();
    let registered = open_source(&store, json!({"id": "g"}));
    let bare_source = open_bare_source(&store);
    let (view, _) = open_lens(
        &store,
        registered,
        json!({"lens": "modules", "lensDef": lenses()["modules"]}),
    );
    let d = run(&store, view, json!({"op": "descriptor"}));
    let descriptor = d["descriptor"].clone();
    assert_eq!(descriptor["lensDef"], lenses()["modules"]);
    // `true` embeds the registered definition: the same descriptor, the same key.
    let (view2, _) = open_lens(
        &store,
        registered,
        json!({"lens": "modules", "lensDef": true}),
    );
    let d2 = run(&store, view2, json!({"op": "descriptor"}));
    assert_eq!(d2["descriptor"], descriptor);
    assert_eq!(d2["viewKey"], d["viewKey"]);
    // A view by name alone has no `lensDef`: its descriptor is as before.
    let (plain, _) = open_lens(&store, registered, json!({"lens": "modules"}));
    let plain = run(&store, plain, json!({"op": "descriptor"}));
    assert!(plain["descriptor"].get("lensDef").is_none());
    assert_ne!(plain["viewKey"], d["viewKey"]);
    // The descriptor opens on a source without the registry, and draws what the registered view draws.
    let (again, answer) = open_lens(&store, bare_source, json!({"descriptor": descriptor}));
    assert_eq!(answer["viewKey"], d["viewKey"]);
    let got = run(&store, again, overview_request(json!({})));
    let want = run(&store, view, overview_request(json!({})));
    assert_eq!(bare(got), bare(want.clone()));
    // The registry may hold another definition under the name: the descriptor's own is the lens, not a fallback to the registry.
    store.source_run(registered, &another_modules().to_string());
    let (third, _) = open_lens(&store, registered, json!({"descriptor": descriptor}));
    let got = run(&store, third, overview_request(json!({})));
    assert_eq!(bare(got), bare(want));
}

#[test]
fn switching_lenses_by_descriptor_equals_fresh_views() {
    let store = SharedViewStore::default();
    let source = open_bare_source(&store);
    let mut descriptors = Vec::new();
    for name in ["folders", "modules"] {
        let (view, _) = open_lens(
            &store,
            source,
            json!({"lens": name, "lensDef": lenses()[name]}),
        );
        descriptors.push(run(&store, view, json!({"op": "descriptor"}))["descriptor"].clone());
    }
    // A, B, A, each opened from its descriptor and drawn fresh: A's answer is the same each time, B's is another.
    let mut answers = Vec::new();
    for index in [0usize, 1, 0] {
        let (view, _) = open_lens(&store, source, json!({"descriptor": descriptors[index]}));
        answers.push(bare(run(&store, view, overview_request(json!({})))));
    }
    assert_eq!(answers[0], answers[2]);
    assert_ne!(answers[0], answers[1]);
}

#[test]
fn a_snapshot_of_a_lens_given_by_definition_round_trips_without_the_registry() {
    let store = SharedViewStore::default();
    let source = open_bare_source(&store);
    let (view, _) = open_lens(
        &store,
        source,
        json!({"lens": "modules", "lensDef": lenses()["modules"]}),
    );
    run(&store, view, overview_request(json!({})));
    let exported = run(&store, view, json!({"op": "exportLens"}));
    assert_eq!(exported["ok"], true, "{exported}");
    let snapshot = exported["snapshot"].clone();
    assert_eq!(snapshot["descriptor"]["lensDef"], lenses()["modules"]);
    // The same source, and a source that registers another definition under the name: the snapshot's own lens is the view's.
    for other in [source, open_bare_source(&store)] {
        store.source_run(other, &another_modules().to_string());
        let (restored, answer) = open_lens(&store, other, json!({"snapshot": snapshot}));
        assert_eq!(answer["restored"], true);
        let again = run(&store, restored, json!({"op": "exportLens"}));
        assert_eq!(again["snapshot"], snapshot);
    }
}

#[test]
fn a_lens_in_a_descriptor_that_is_not_the_one_named_is_refused_explicitly() {
    let store = SharedViewStore::default();
    let source = open_bare_source(&store);
    let (view, _) = open_lens(
        &store,
        source,
        json!({"lens": "modules", "lensDef": lenses()["modules"]}),
    );
    let descriptor = run(&store, view, json!({"op": "descriptor"}))["descriptor"].clone();
    let refused = |request: Value| -> String {
        let r = parse(&store.open_view(source, &request.to_string()));
        assert_eq!(r["ok"], false, "{r}");
        r["error"].as_str().unwrap().to_string()
    };
    // Another definition under the descriptor's key.
    let mut other = descriptor.clone();
    other["lensDef"] = lenses()["folders"].clone();
    assert!(refused(json!({"descriptor": other})).contains("key"));
    // A definition that is no lens.
    let mut bad = descriptor.clone();
    bad["lensDef"] = json!({"groups": {"n0": ["x"]}, "nonsense": 1});
    assert!(!refused(json!({"descriptor": bad})).is_empty());
    // `lensDef` without a lens name.
    let mut nameless = descriptor.clone();
    nameless.as_object_mut().unwrap().remove("lens");
    assert!(refused(json!({"descriptor": nameless})).contains("lensDef"));
    // A name without a definition, when the registry lacks it: no silent fallback.
    let mut missing = descriptor.clone();
    missing.as_object_mut().unwrap().remove("lensDef");
    assert!(refused(json!({"descriptor": missing})).contains("not registered"));
    // A registered lens of another key than the descriptor's, with no `lensDef`.
    store.source_run(source, &another_modules().to_string());
    assert!(refused(json!({"descriptor": missing})).contains("not the one"));
    // `lensDef` that is neither a definition nor `true`; `true` for a lens the registry lacks.
    assert!(refused(json!({"lens": "modules", "lensDef": 5})).contains("lensDef"));
    assert!(refused(json!({"lens": "nope", "lensDef": true})).contains("not registered"));
    // A stale descriptor is still stale.
    store.source_run(
        source,
        &json!({"op": "patch", "patch": add_node_patch("fresh", "n3")}).to_string(),
    );
    let stale = parse(&store.open_view(source, &json!({"descriptor": descriptor}).to_string()));
    assert_eq!(stale["stale"], true, "{stale}");
}

#[test]
fn lens_def_next_to_a_descriptor_is_refused_not_dropped() {
    let store = SharedViewStore::default();
    let source = open_bare_source(&store);
    let (view, _) = open_lens(
        &store,
        source,
        json!({"lens": "modules", "lensDef": lenses()["modules"]}),
    );
    let descriptor = run(&store, view, json!({"op": "descriptor"}))["descriptor"].clone();
    let r = parse(&store.open_view(
        source,
        &json!({"descriptor": descriptor, "lensDef": lenses()["folders"]}).to_string(),
    ));
    assert_eq!(r["ok"], false, "{r}");
    assert!(r["error"].as_str().unwrap().contains("lensDef"), "{r}");
    // `false` is no `lensDef`: the descriptor opens.
    let (_, ok) = open_lens(
        &store,
        source,
        json!({"descriptor": descriptor, "lensDef": false}),
    );
    assert_eq!(ok["ok"], true);
}

#[test]
fn a_reordered_definition_has_the_same_key_and_false_means_the_registry() {
    let store = SharedViewStore::default();
    let source = open_bare_source(&store);
    let registered = open_source(&store, json!({"id": "g"}));
    let def = lenses()["modules"].clone();
    // The same definition with its keys in another order (the text of the request differs).
    let text = serde_json::to_string(&def).unwrap();
    let mut reordered: Value = serde_json::from_str(&text).unwrap();
    let object = reordered.as_object_mut().unwrap();
    let entries: Vec<_> = std::mem::take(object).into_iter().rev().collect();
    for (k, v) in entries {
        object.insert(k, v);
    }
    let keys = [def.clone(), reordered].map(|d| {
        let (view, answer) = open_lens(&store, source, json!({"lens": "modules", "lensDef": d}));
        let described = run(&store, view, json!({"op": "descriptor"}));
        (
            answer["lensKey"].clone(),
            described["viewKey"].clone(),
            described["descriptor"].clone(),
        )
    });
    assert_eq!(keys[0], keys[1]);
    // `lensDef: false` is the registry's lens, as without it; on a source without the registry it is the same refusal.
    let (a, _) = open_lens(
        &store,
        registered,
        json!({"lens": "modules", "lensDef": false}),
    );
    let (b, _) = open_lens(&store, registered, json!({"lens": "modules"}));
    assert_eq!(
        run(&store, a, json!({"op": "descriptor"}))["viewKey"],
        run(&store, b, json!({"op": "descriptor"}))["viewKey"]
    );
    let r = parse(&store.open_view(
        source,
        &json!({"lens": "nope", "lensDef": false}).to_string(),
    ));
    assert!(
        r["error"].as_str().unwrap().contains("not registered"),
        "{r}"
    );
    // A `lensDef` in a descriptor without `lensKey` is refused.
    let mut descriptor = keys[0].2.clone();
    descriptor.as_object_mut().unwrap().remove("lensKey");
    let r = parse(&store.open_view(source, &json!({"descriptor": descriptor}).to_string()));
    assert_eq!(r["ok"], false, "{r}");
    assert!(r["error"].as_str().unwrap().contains("lensKey"), "{r}");
}

#[test]
fn a_snapshot_whose_descriptor_lens_def_is_not_its_lens_is_refused() {
    let store = SharedViewStore::default();
    let source = open_bare_source(&store);
    let (view, _) = open_lens(
        &store,
        source,
        json!({"lens": "modules", "lensDef": lenses()["modules"]}),
    );
    run(&store, view, overview_request(json!({})));
    let snapshot = run(&store, view, json!({"op": "exportLens"}))["snapshot"].clone();
    for (what, value) in [
        ("another lens", lenses()["folders"].clone()),
        ("not an object", json!(true)),
    ] {
        let mut broken = snapshot.clone();
        broken["descriptor"]["lensDef"] = value;
        let r = parse(&store.open_view(source, &json!({"snapshot": broken}).to_string()));
        assert_eq!(r["ok"], false, "{what}: {r}");
        assert!(
            r["error"].as_str().unwrap().contains("lensDef"),
            "{what}: {r}"
        );
    }
    // A reordered but equal definition is the same lens.
    let mut same = snapshot.clone();
    let def = same["descriptor"]["lensDef"].as_object().unwrap().clone();
    let reversed: serde_json::Map<String, Value> = def.into_iter().rev().collect();
    same["descriptor"]["lensDef"] = Value::Object(reversed);
    let (_, answer) = open_lens(&store, source, json!({"snapshot": same}));
    assert_eq!(answer["restored"], true);
}

/// Provisional (#554): what the overview derived for a source (the hierarchy index and the results of the layout phase) is held while
/// a lens view is open and dropped when the last one closes; the estimate of the source falls with it, and a view opened later
/// draws what the first drew.
#[test]
fn closing_the_last_lens_view_drops_what_the_source_derived() {
    let store = SharedViewStore::default();
    let source = open_source(&store, json!({"id": "g"}));
    let weight =
        |store: &SharedViewStore| -> u64 { parse(&store.list())["bytes"].as_u64().unwrap() };
    let (a, _) = drawn(&store, source, "folders");
    let (b, _) = drawn(&store, source, "modules");
    let held = weight(&store);
    // Another lens view is open: the derived data stays.
    assert!(store.close_view(a));
    let one_left = weight(&store);
    assert!(one_left < held, "the closed view's own weight goes");
    let (c, _) = open_lens(&store, source, json!({"lens": "modules"}));
    let first = run(&store, c, overview_request(json!({})));
    assert!(store.close_view(b));
    assert!(store.close_view(c));
    let released = weight(&store);
    // Not only the view: the derived data of the source goes, which is more than the view's own structures.
    assert!(released < one_left, "{released} < {one_left}");
    // The cost is a cold first overview; the answer is the same.
    let (again, _) = open_lens(&store, source, json!({"lens": "modules"}));
    let second = run(&store, again, overview_request(json!({})));
    assert_eq!(bare(first), bare(second));
    assert!(weight(&store) > released);
}
