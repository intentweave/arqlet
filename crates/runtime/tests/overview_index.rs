//! Provisional (#513, ADR 0034 section 12): the hierarchy index and the shared result cache, derived data of a revision. Answers with the
//! index are byte for byte those of a session that builds every hierarchy again; the data is shared by the holders of one graph (counted
//! once), kept across a content-only revision (the index), dropped with the graph, and bounded.
use arqlet_runtime::overview::{OverviewSession, RevisionDerived};
use arqlet_runtime::shared_views::SharedViewStore;
use serde_json::{json, Value};
use std::sync::Arc;

fn graph(tops: usize, mids: usize, leaves: usize) -> Value {
    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    for t in 0..tops {
        nodes.push(json!({"id": format!("t{t}"), "kind": "dir", "label": format!("t{t}")}));
        for m in 0..mids {
            let mid = format!("t{t}/m{m}");
            nodes
                .push(json!({"id": mid, "kind": "dir", "label": mid, "parentId": format!("t{t}")}));
            for l in 0..leaves {
                nodes.push(json!({"id": format!("{mid}/n{l}"), "kind": "fn", "label": "n", "parentId": mid}));
                edges.push(json!({"id": format!("{mid}/e{l}"), "kind": "call",
                    "source": format!("{mid}/n{l}"), "target": format!("{mid}/n{}", (l + 1) % leaves)}));
            }
            if m > 0 {
                edges.push(
                    json!({"id": format!("{mid}/up"), "kind": "call", "source": format!("{mid}/n0"),
                    "target": format!("t{t}/m{}/n1", m - 1)}),
                );
            }
        }
        edges.push(
            json!({"id": format!("t{t}/x"), "kind": "call", "source": format!("t{t}/m0/n0"),
            "target": format!("t{}/m0/n2", (t + 1) % tops)}),
        );
    }
    edges.push(json!({"id": "self", "kind": "call", "source": "t0/m0/n0", "target": "t0/m0/n0"}));
    edges.push(json!({"id": "par1", "kind": "call", "source": "t0/m0/n0", "target": "t1/m0/n0"}));
    edges.push(json!({"id": "par2", "kind": "call", "source": "t0/m0/n0", "target": "t1/m0/n0"}));
    edges.push(json!({"id": "back", "kind": "call", "source": "t1/m0/n0", "target": "t0/m0/n0"}));
    json!({"nodes": nodes, "edges": edges})
}

/// Leaves grouped by their top folder, or by their top and mid folder.
fn groups(by: usize) -> Value {
    let g = graph(3, 3, 6);
    let mut map = serde_json::Map::new();
    for n in g["nodes"].as_array().unwrap() {
        let id = n["id"].as_str().unwrap();
        if id.contains("/n") {
            let mut parts = id.split('/');
            let (t, m) = (parts.next().unwrap(), parts.next().unwrap());
            map.insert(
                id.into(),
                if by == 0 {
                    json!([format!("g-{t}")])
                } else {
                    json!([format!("g-{t}"), format!("{t}-{m}")])
                },
            );
        }
    }
    Value::Object(map)
}

fn request(options: Value, extra: Value) -> Value {
    let mut r = json!({"op": "overview", "options": options});
    for (k, v) in extra.as_object().unwrap() {
        r[k] = v.clone();
    }
    r
}

fn ok(answer: Value) -> Value {
    assert_eq!(answer["ok"], json!(true), "{answer}");
    answer
}

fn text(mut answer: Value) -> String {
    if answer["overview"]["version"]["epoch"].is_number() {
        answer["overview"]["version"]["epoch"] = json!(0);
    }
    answer.to_string()
}

fn sequence(options: &Value) -> Vec<Value> {
    let o = || options.clone();
    let mut first = request(o(), json!({}));
    first["graph"] = graph(3, 3, 6);
    vec![
        first,
        request(o(), json!({})),
        request(o(), json!({"focus": "t1/m1/n2"})),
        request(o(), json!({"focus": "t1/m1/n2"})),
        request(o(), json!({"focus": "t1/m1/n2"})),
        request(o(), json!({"focus": "t2/m0/n1"})),
        request(o(), json!({})),
        request(o(), json!({"nodeBudget": 8})),
        request(
            o(),
            json!({"start": {"carry": true}, "nodeBudget": 12, "expand": ["t0"]}),
        ),
        request(o(), json!({})),
        request(o(), json!({"edgeData": true, "containerStats": true})),
        request(o(), json!({"workBudget": 100000})),
    ]
}

/// The same sequence in a session that keeps its index and results and in one that forgets both before every request, for options that
/// give no clusters of their own, communities, satellites, hubs, and a lens's groups.
#[test]
fn answers_with_the_index_are_byte_identical_to_building_the_hierarchy_again() {
    let all = [
        json!({"communities": 0}),
        json!({"communities": 4}),
        json!({"communities": 4, "satellites": 0.3}),
        json!({"communities": 0, "groups": groups(0)}),
        json!({"communities": 0, "groups": groups(1), "compressGroups": true}),
        json!({"communities": 4, "groups": groups(1), "hubs": {"minLinks": 3}}),
    ];
    for options in all {
        let mut kept = OverviewSession::default();
        let mut forgetful = OverviewSession::default();
        for (i, r) in sequence(&options).iter().enumerate() {
            let got = kept.run(r, 1);
            forgetful.drop_results();
            forgetful.derived().clear_index();
            let want = forgetful.run(r, 1);
            assert_eq!(text(got.clone()), text(want), "step {i}: {options} {r}");
            assert_eq!(
                kept.export_state().map(|v| v.to_string()),
                forgetful.export_state().map(|v| v.to_string()),
                "state after step {i}"
            );
            ok(got);
        }
        let (bases, fresh, hits, _) = kept.derived().index_stats();
        assert_eq!(bases, 1, "{options}");
        assert!(fresh <= 1, "{options}");
        assert!(hits > 0, "the index was never used: {options}");
    }
}

fn session_on(
    graph: &Arc<arqlet_model::Graph>,
    derived: &Arc<RevisionDerived>,
    options: &Value,
) -> (OverviewSession, Value) {
    let mut s = OverviewSession::default();
    let answer = s.run_arc_derived(
        &request(options.clone(), json!({})),
        Some((graph.clone(), Some(derived.clone()))),
        1,
        None,
    );
    (s, ok(answer))
}

/// Two sessions of one revision build the hierarchy once and share the results; an index built by one is used by the other, and the answers are
/// those of sessions that share nothing.
#[test]
fn sessions_of_one_revision_share_the_index_and_the_results() {
    let g: Arc<arqlet_model::Graph> = Arc::new(serde_json::from_value(graph(3, 3, 6)).unwrap());
    let derived = Arc::new(RevisionDerived::default());
    let options = json!({"communities": 0, "groups": groups(1)});
    let (mut a, first) = session_on(&g, &derived, &options);
    assert_eq!(derived.index_stats().0, 1);
    let hits_before = derived.index_stats().2;
    let (mut b, second) = session_on(&g, &derived, &options);
    // The second session found the base and the fresh hierarchy, and the first session's result.
    assert!(derived.index_stats().2 > hits_before);
    assert_eq!(derived.result_stats().0, 1);
    assert_eq!(b.result_cache_stats().1, 1, "a hit across sessions");
    assert_eq!(text(first), text(second));
    assert!(derived.heap_bytes() > 0);
    // A focus in either is the answer of an unshared session.
    let focus = request(options.clone(), json!({"focus": "t1/m1/n2"}));
    let mut alone = OverviewSession::default();
    let mut r = request(options, json!({}));
    r["graph"] = graph(3, 3, 6);
    ok(alone.run(&r, 1));
    let want = text(alone.run(&focus, 1));
    for s in [&mut a, &mut b] {
        assert_eq!(text(s.run(&focus, 1)), want);
    }
    assert_eq!(derived.index_stats().0, 1);
}

#[test]
fn a_session_given_another_graph_has_other_derived_data() {
    let g: Arc<arqlet_model::Graph> = Arc::new(serde_json::from_value(graph(3, 3, 6)).unwrap());
    let options = json!({"communities": 0, "groups": groups(0)});
    let first = Arc::new(RevisionDerived::default());
    let (mut s, _) = session_on(&g, &first, &options);
    assert_eq!(first.index_stats().0, 1);
    let second = Arc::new(RevisionDerived::default());
    let mut other = graph(3, 3, 6);
    other["nodes"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": "extra", "kind": "fn", "label": "x", "parentId": "t0"}));
    let other: Arc<arqlet_model::Graph> = Arc::new(serde_json::from_value(other).unwrap());
    let answer = ok(s.run_arc_derived(
        &request(options, json!({})),
        Some((other, Some(second.clone()))),
        1,
        None,
    ));
    assert!(answer["overview"]["ids"]
        .as_array()
        .unwrap()
        .iter()
        .any(|i| i == "extra"));
    assert_eq!(second.index_stats().0, 1);
    assert!(Arc::ptr_eq(s.derived(), &second));
    assert_eq!(second.result_stats().0, 1);
}

#[test]
fn the_index_is_bounded_by_lenses() {
    let g: Arc<arqlet_model::Graph> = Arc::new(serde_json::from_value(graph(3, 3, 6)).unwrap());
    let derived = Arc::new(RevisionDerived::default());
    for i in 0..8 {
        let mut map = serde_json::Map::new();
        map.insert("t0/m0/n0".into(), json!([format!("g{i}")]));
        let options = json!({"communities": 0, "groups": map});
        session_on(&g, &derived, &options);
    }
    let (bases, fresh, ..) = derived.index_stats();
    assert!(fresh <= 8, "{fresh}");
    assert_eq!(bases, 4);
}

fn parse(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

/// Lens views of one source share one index and one result cache; a content-only revision keeps the index and drops the results; a revision that
/// changes the graph starts over; memory is counted with the source, once.
#[test]
fn lens_views_share_the_derived_data_of_the_source_revision() {
    let store = SharedViewStore::default();
    let opened = parse(&store.open_source(
        &json!({"graph": graph(3, 3, 6), "lenses": {"tops": {"groups": groups(0), "options": {"communities": 0}}}})
            .to_string(),
    ));
    let source = opened["source"].as_u64().unwrap();
    let open = || {
        parse(&store.open_view(source, &json!({"lens": "tops"}).to_string()))["view"]
            .as_u64()
            .unwrap()
    };
    let (a, b) = (open(), open());
    let ask = |view: u64, extra: Value| {
        let mut r = json!({"op": "overview", "nodeBudget": 8});
        for (k, v) in extra.as_object().unwrap() {
            r[k] = v.clone();
        }
        ok(parse(&store.view_run(view, &r.to_string())))
    };
    let memory = |view: u64| parse(&store.view_run(view, r#"{"op":"memory"}"#));
    let first = ask(a, json!({}));
    let m = memory(a);
    let index = m["sharedDerived"]["hierarchyIndex"].as_u64().unwrap();
    assert!(index > 0, "{m}");
    // The view holds none of it itself.
    assert_eq!(m["parts"]["hierarchy"], json!(0), "{m}");
    assert_eq!(m["parts"]["groupedSource"], json!(0), "{m}");
    assert_eq!(m["parts"]["resultCache"], json!(0), "{m}");
    // The other view: the same answer from the shared result, no second index.
    let second = ask(b, json!({}));
    let same = |a: &Value, b: &Value| {
        let (mut a, mut b) = (a["overview"].clone(), b["overview"].clone());
        a["version"] = Value::Null;
        b["version"] = Value::Null;
        assert_eq!(a, b);
    };
    same(&first, &second);
    let mb = memory(b);
    assert_eq!(mb["overviewCache"]["hits"], json!(1), "{mb}");
    assert_eq!(
        mb["sharedDerived"]["hierarchyIndex"].as_u64().unwrap(),
        index
    );
    // A focus in the second view is the answer a session without an index gives.
    let focus = ask(b, json!({"focus": "t1"}));
    let mut alone = OverviewSession::default();
    let mut r = json!({"op": "overview", "nodeBudget": 8, "options": {"communities": 0, "groups": groups(0)}});
    r["graph"] = graph(3, 3, 6);
    ok(alone.run(&r, 1));
    r.as_object_mut().unwrap().remove("graph");
    r["focus"] = json!("t1");
    let want = ok(alone.run(&r, 1));
    same(&focus, &want);
    assert_eq!(focus["overview"]["ids"], want["overview"]["ids"]);
    assert_eq!(focus["overview"]["x"], want["overview"]["x"]);
    // A content-only revision: the index stays.
    let changed = parse(&store.source_run(
        source,
        &json!({"op": "payload", "set": {"nodes": {"t0": {"x": 1}}}}).to_string(),
    ));
    assert_eq!(changed["ok"], json!(true), "{changed}");
    ask(a, json!({}));
    let m = memory(a);
    assert_eq!(
        m["sharedDerived"]["hierarchyIndex"].as_u64().unwrap(),
        index
    );
    // A revision that changes the graph: new derived data (the index is built again by the next request).
    let written = parse(&store.source_run(
        source,
        &json!({"op": "patch", "patch": {"nodes": [{"id": "late", "kind": "fn", "label": "late", "parentId": null}]}}).to_string(),
    ));
    assert_eq!(written["ok"], json!(true), "{written}");
    assert_eq!(
        memory(a)["sharedDerived"]["hierarchyIndex"],
        json!(0),
        "nothing of the old graph is kept for the new one"
    );
    let late = ask(a, json!({}));
    assert!(late["overview"]["cut"]["total"].as_u64().unwrap() > 0);
    assert!(
        memory(a)["sharedDerived"]["hierarchyIndex"]
            .as_u64()
            .unwrap()
            > 0
    );
}

fn lens_source(store: &SharedViewStore) -> (u64, u64) {
    let opened = parse(&store.open_source(
        &json!({"graph": graph(3, 3, 6), "lenses": {"tops": {"groups": groups(1), "options": {"communities": 0}}}})
            .to_string(),
    ));
    let source = opened["source"].as_u64().unwrap();
    let view = parse(&store.open_view(source, &json!({"lens": "tops"}).to_string()))["view"]
        .as_u64()
        .unwrap();
    (source, view)
}

fn ask(store: &SharedViewStore, view: u64, extra: Value) -> Value {
    let mut r = json!({"op": "overview", "nodeBudget": 8});
    for (k, v) in extra.as_object().unwrap() {
        r[k] = v.clone();
    }
    ok(parse(&store.view_run(view, &r.to_string())))
}

fn without_version(answer: &Value) -> Value {
    let mut o = answer["overview"].clone();
    o["version"] = Value::Null;
    o
}

fn export(store: &SharedViewStore, source: u64, extra: Value) -> String {
    let mut r = json!({"op": "exportLenses", "full": true});
    for (k, v) in extra.as_object().unwrap() {
        r[k] = v.clone();
    }
    store.source_run(source, &r.to_string())
}

/// The snapshot carries the index and the pictures only when asked; a set opened from it takes them and answers what a set without them answers.
#[test]
fn a_lens_set_carries_the_index_and_pictures_and_opens_with_them() {
    let store = SharedViewStore::default();
    let (source, view) = lens_source(&store);
    let first = ask(&store, view, json!({}));
    let focus = ask(&store, view, json!({"focus": "t1"}));
    // Without the option the set is as it was: no `derived`, and the same bytes twice.
    let plain = export(&store, source, json!({}));
    assert_eq!(plain, export(&store, source, json!({})));
    let plain = parse(&plain);
    assert_eq!(plain["ok"], json!(true), "{plain}");
    assert!(plain["snapshot"].get("derived").is_none());
    assert!(plain.get("derivedExport").is_none());
    let with = parse(&export(&store, source, json!({"derived": true})));
    assert_eq!(with["ok"], json!(true), "{with}");
    assert_eq!(with["derivedExport"]["bases"], json!(1), "{with}");
    assert!(with["derivedExport"]["pictures"].as_u64().unwrap() >= 1);
    let mut stripped = with["snapshot"].clone();
    let carried = stripped.as_object_mut().unwrap().remove("derived").unwrap();
    assert_eq!(stripped, plain["snapshot"]);
    assert_eq!(carried["digest"], plain["snapshot"]["source"]["digest"]);
    assert_eq!(carried["engine"], json!(arqlet_model::ENGINE_VERSION));

    // Opened from the set with the derived data: taken, and the first picture of a new view is served without a layout (a hit) and equals the old one.
    let other = SharedViewStore::default();
    let opened = parse(&other.open_source(&json!({"lensSet": with["snapshot"]}).to_string()));
    assert_eq!(opened["ok"], json!(true), "{opened}");
    assert_eq!(opened["derived"]["taken"]["bases"], json!(1), "{opened}");
    let sid = opened["source"].as_u64().unwrap();
    let again = parse(&other.open_view(sid, &json!({"lens": "tops"}).to_string()))["view"]
        .as_u64()
        .unwrap();
    let got = ask(&other, again, json!({}));
    assert_eq!(without_version(&got), without_version(&first));
    let memory = parse(&other.view_run(again, r#"{"op":"memory"}"#));
    assert_eq!(
        memory["overviewCache"]["hits"],
        json!(1),
        "a stored picture: {memory}"
    );
    let got = ask(&other, again, json!({"focus": "t1"}));
    assert_eq!(without_version(&got), without_version(&focus));

    // The same set without the derived data gives the same answers (nothing depends on it).
    let bare = SharedViewStore::default();
    let opened = parse(&bare.open_source(&json!({"lensSet": plain["snapshot"]}).to_string()));
    assert!(opened.get("derived").is_none());
    let sid = opened["source"].as_u64().unwrap();
    let v = parse(&bare.open_view(sid, &json!({"lens": "tops"}).to_string()))["view"]
        .as_u64()
        .unwrap();
    assert_eq!(
        without_version(&ask(&bare, v, json!({}))),
        without_version(&first)
    );
}

/// Derived data that does not match is discarded with the reason, whole: another engine version, another graph, a damaged index or a part that is
/// not a part. The set still opens and the answers are those of a set without it.
#[test]
fn derived_data_that_does_not_match_is_discarded_explicitly() {
    let store = SharedViewStore::default();
    let (source, view) = lens_source(&store);
    let first = ask(&store, view, json!({}));
    let with = parse(&export(&store, source, json!({"derived": true})));
    type Change = Box<dyn Fn(&mut Value)>;
    let tamper: Vec<(&str, Change)> = vec![
        ("engine", Box::new(|d| d["engine"] = json!("0.0.1"))),
        (
            "digest",
            Box::new(|d| d["digest"] = json!("0000000000000000")),
        ),
        (
            "checksum",
            Box::new(|d| d["index"]["bases"][0]["hierarchy"]["parent"][3] = json!(0)),
        ),
        (
            "shape",
            Box::new(|d| d["index"]["bases"][0]["hierarchy"]["parent"] = json!([1, 2])),
        ),
        (
            "key",
            Box::new(|d| d["pictures"][0]["key"] = json!(["zz", "00"])),
        ),
    ];
    for (what, change) in tamper {
        let mut set = with["snapshot"].clone();
        change(&mut set["derived"]);
        let other = SharedViewStore::default();
        let opened = parse(&other.open_source(&json!({"lensSet": set}).to_string()));
        assert_eq!(opened["ok"], json!(true), "{what}: {opened}");
        let reason = opened["derived"]["discarded"]["reason"]
            .as_str()
            .unwrap_or_else(|| panic!("{what}: not discarded: {opened}"));
        assert!(!reason.is_empty());
        let sid = opened["source"].as_u64().unwrap();
        let v = parse(&other.open_view(sid, &json!({"lens": "tops"}).to_string()))["view"]
            .as_u64()
            .unwrap();
        // Nothing of it was applied: the first request builds and lays out.
        let memory = parse(&other.view_run(v, r#"{"op":"memory"}"#));
        assert_eq!(
            memory["sharedDerived"]["hierarchyIndex"],
            json!(0),
            "{what}"
        );
        assert_eq!(memory["sharedDerived"]["resultCache"], json!(0), "{what}");
        assert_eq!(
            without_version(&ask(&other, v, json!({}))),
            without_version(&first)
        );
        let memory = parse(&other.view_run(v, r#"{"op":"memory"}"#));
        assert_eq!(memory["overviewCache"]["hits"], json!(0), "{what}");
    }
    // A request for derived data that is not one is refused.
    let refused = parse(&export(&store, source, json!({"derived": "yes"})));
    assert_eq!(refused["ok"], json!(false));
}
