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
    for op in ["scene", "toggle", "query"] {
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
