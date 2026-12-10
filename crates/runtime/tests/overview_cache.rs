//! Provisional (#513, #489): the result cache for identical overview requests. A hit answers byte for byte what recomputing
//! gives, in the session state it leaves too; the cache is bounded (least recently used), counted in the memory estimate, dropped
//! when the revision moves (a new graph, a write, a batch, a lens view's source revision) and never serves a refused request.
use arqlet_runtime::engine_session::EngineSession;
use arqlet_runtime::overview::{OverviewSession, RESULT_CACHE_ENTRIES};
use arqlet_runtime::shared_views::SharedViewStore;
use serde_json::{json, Value};

/// Folders with sub-folders and leaves (ring edges inside, edges between, a self-loop, a parallel pair and a cycle).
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

fn request(extra: Value) -> Value {
    let mut r = json!({"op": "overview", "options": {"communities": 0}});
    for (k, v) in extra.as_object().unwrap() {
        r[k] = v.clone();
    }
    r
}

fn with_graph(extra: Value) -> Value {
    let mut r = request(extra);
    r["graph"] = graph(3, 3, 6);
    r
}

fn ok(answer: Value) -> Value {
    assert_eq!(answer["ok"], json!(true), "{answer}");
    answer
}

/// The answer as text, without the epoch of its version (a process-wide counter of session lives: two sessions never share one).
fn text(mut answer: Value) -> String {
    if answer["overview"]["version"]["epoch"].is_number() {
        answer["overview"]["version"]["epoch"] = json!(0);
    }
    answer.to_string()
}

fn stats(s: &OverviewSession) -> (usize, u64, u64) {
    s.result_cache_stats()
}

#[test]
fn a_hit_is_byte_identical_to_recomputing() {
    // The same sequence in a session that keeps its results and in one that drops them before every request.
    let sequence = [
        with_graph(json!({})),
        request(json!({})),
        request(json!({})),
        request(json!({"nodeBudget": 8})),
        request(json!({"nodeBudget": 8, "threads": 4})),
        request(json!({})),
        request(json!({"focus": "t1/m1/n2"})),
        request(json!({"focus": "t1/m1/n2"})),
        request(json!({"focus": "t1/m1/n2"})),
        request(json!({"focus": "t1/m1/n2"})),
        request(json!({"focus": "t2/m0/n1"})),
        request(json!({"focus": "t1/m1/n2"})),
        request(json!({"start": {"carry": true}, "nodeBudget": 12, "expand": ["t0"]})),
        request(json!({"start": {"carry": true}, "nodeBudget": 12, "expand": ["t0"]})),
        request(json!({"edgeData": true, "containerStats": true})),
        request(json!({"edgeData": true, "containerStats": true})),
    ];
    let mut kept = OverviewSession::default();
    let mut fresh = OverviewSession::default();
    for (i, r) in sequence.iter().enumerate() {
        let got = kept.run(r, 1);
        fresh.drop_results();
        let want = fresh.run(r, 1);
        assert_eq!(text(got.clone()), text(want), "step {i}: {r}");
        assert_eq!(got["ok"], json!(true), "step {i}: {got}");
        assert_eq!(
            kept.export_state().map(|v| v.to_string()),
            fresh.export_state().map(|v| v.to_string()),
            "state after step {i}"
        );
    }
    let (entries, hits, misses) = stats(&kept);
    assert!((1..=RESULT_CACHE_ENTRIES).contains(&entries), "{entries}");
    assert!(hits >= 3, "hits {hits}, misses {misses}");
    assert_eq!(
        stats(&fresh).1,
        0,
        "a session that drops its results never hits"
    );
}

#[test]
fn a_repeated_request_is_a_hit_and_the_session_continues_as_after_a_miss() {
    let mut kept = OverviewSession::default();
    let mut fresh = OverviewSession::default();
    let first = with_graph(json!({"nodeBudget": 10}));
    let a = ok(kept.run(&first, 1));
    ok(fresh.run(&first, 1));
    let again = request(json!({"nodeBudget": 10}));
    let b = ok(kept.run(&again, 1));
    fresh.drop_results();
    let c = ok(fresh.run(&again, 1));
    assert_eq!(stats(&kept), (1, 1, 1));
    assert_eq!(text(b.clone()), text(c));
    // The version counts accepted overviews, hit or not.
    assert_eq!(a["overview"]["version"]["n"], 1);
    assert_eq!(b["overview"]["version"]["n"], 2);
    // What follows continues from the same places, the same clusters.
    let next = request(json!({"start": {"carry": true}, "nodeBudget": 40, "expand": ["t1"]}));
    assert_eq!(text(kept.run(&next, 1)), text(fresh.run(&next, 1)));
}

#[test]
fn thread_count_is_not_part_of_the_key() {
    let mut s = OverviewSession::default();
    let a = ok(s.run(&with_graph(json!({"threads": 1})), 1));
    let b = ok(s.run(&request(json!({"threads": 4})), 4));
    assert_eq!(stats(&s), (1, 1, 1));
    assert_eq!(a["overview"]["x"], b["overview"]["x"]);
}

#[test]
fn the_cache_is_bounded_least_recently_used_first() {
    let mut s = OverviewSession::default();
    ok(s.run(&with_graph(json!({"nodeBudget": 3})), 1));
    // More distinct requests than the cache holds.
    for budget in 4..(4 + RESULT_CACHE_ENTRIES + 2) {
        ok(s.run(&request(json!({"nodeBudget": budget})), 1));
        assert!(stats(&s).0 <= RESULT_CACHE_ENTRIES);
    }
    assert_eq!(stats(&s).0, RESULT_CACHE_ENTRIES);
    let (_, hits, misses) = stats(&s);
    // The latest is still there; the oldest is gone: asking for it again is a miss.
    let last = 4 + RESULT_CACHE_ENTRIES + 1;
    ok(s.run(&request(json!({"nodeBudget": last})), 1));
    assert_eq!(stats(&s).1, hits + 1);
    ok(s.run(&request(json!({"nodeBudget": 3})), 1));
    assert_eq!(stats(&s).1, hits + 1);
    assert_eq!(stats(&s).2, misses + 1);
    // Using an entry makes it the youngest: it outlives the next ones.
    let mut s = OverviewSession::default();
    ok(s.run(&with_graph(json!({"nodeBudget": 3})), 1));
    for budget in 4..(3 + RESULT_CACHE_ENTRIES) {
        ok(s.run(&request(json!({"nodeBudget": budget})), 1));
    }
    ok(s.run(&request(json!({"nodeBudget": 3})), 1));
    ok(s.run(&request(json!({"nodeBudget": 50})), 1));
    let hits = stats(&s).1;
    ok(s.run(&request(json!({"nodeBudget": 3})), 1));
    assert_eq!(stats(&s).1, hits + 1, "the used entry was kept");
}

#[test]
fn the_results_are_counted_in_the_memory_estimate() {
    let mut s = OverviewSession::default();
    ok(s.run(&with_graph(json!({})), 1));
    let with = s.heap_estimate();
    s.drop_results();
    let without = s.heap_estimate();
    assert!(with > without + 1000, "{with} against {without}");
    ok(s.run(&request(json!({"nodeBudget": 5})), 1));
    let one = s.heap_estimate();
    ok(s.run(&request(json!({"nodeBudget": 6})), 1));
    assert!(s.heap_estimate() > one);
    // The engine session's memory answer names it.
    let mut e = EngineSession::new();
    ok(e.run_value(&with_graph(json!({}))));
    ok(e.run_value(&request(json!({}))));
    let memory = ok(e.run_value(&json!({"op": "memory"})));
    assert_eq!(
        memory["overviewCache"],
        json!({"entries": 1, "hits": 1, "misses": 1})
    );
    let before = memory["parts"]["overview"].as_u64().unwrap();
    let released = ok(e.run_value(&json!({"op": "release", "parts": ["overview"]})));
    assert!(released["parts"]["overview"].as_u64().unwrap() < before);
}

#[test]
fn a_new_graph_drops_the_results() {
    let mut s = OverviewSession::default();
    ok(s.run(&with_graph(json!({})), 1));
    ok(s.run(&request(json!({})), 1));
    assert_eq!(stats(&s).1, 1);
    // The same graph sent again is another graph: nothing is served from before it.
    ok(s.run(&with_graph(json!({})), 1));
    assert_eq!(stats(&s), (1, 1, 2));
    let mut other = graph(3, 3, 6);
    other["nodes"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": "extra", "kind": "fn", "label": "x", "parentId": "t0"}));
    let mut r = request(json!({}));
    r["graph"] = other;
    let answer = ok(s.run(&r, 1));
    assert!(answer["overview"]["ids"]
        .as_array()
        .unwrap()
        .iter()
        .any(|i| i == "extra"));
    assert_eq!(stats(&s), (1, 1, 3));
}

#[test]
fn a_write_an_import_or_a_batch_drops_an_engine_sessions_results() {
    let small = json!({"nodes": [{"id": "a", "kind": "fn", "label": "a"}, {"id": "b", "kind": "fn", "label": "b"}],
        "edges": [{"id": "e", "kind": "call", "source": "a", "target": "b"}]});
    let writes = [
        json!({"op": "patch", "patch": {"nodes": [{"id": "c", "kind": "fn", "label": "c"}]}}),
        json!({"op": "change", "payload": {"set": {"nodes": {"a": {"x": 1}}}}}),
        json!({"op": "import", "graph": small, "limit": 100}),
        json!({"op": "diff", "graph": {"nodes": [{"id": "a", "kind": "fn", "label": "a"}, {"id": "z", "kind": "fn", "label": "z"}], "edges": []}, "apply": true, "scene": false}),
        json!({"op": "release", "parts": ["overview"]}),
    ];
    for write in writes {
        let mut e = EngineSession::new();
        ok(e.run_value(&json!({"op": "import", "graph": small, "limit": 100})));
        ok(e.run_value(&with_graph(json!({}))));
        ok(e.run_value(&request(json!({}))));
        assert_eq!(e.overview_cache_stats(), (1, 1, 1));
        ok(e.run_value(&write));
        assert_eq!(e.overview_cache_stats().0, 0, "after {write}");
        // (`release` of the overview also forgets its graph: nothing to ask again.)
        if write["op"] == "release" {
            continue;
        }
        ok(e.run_value(&request(json!({}))));
        assert_eq!(e.overview_cache_stats(), (1, 1, 2), "after {write}");
    }
    // A load of a snapshot, and (with the query feature) a Cypher write.
    let mut e = EngineSession::new();
    ok(e.run_value(&json!({"op": "import", "graph": small, "limit": 100})));
    let snapshot = ok(e.run_value(&json!({"op": "export"})))["snapshot"].clone();
    ok(e.run_value(&with_graph(json!({}))));
    assert_eq!(e.overview_cache_stats().0, 1);
    ok(e.run_value(&json!({"op": "load", "snapshot": snapshot})));
    assert_eq!(e.overview_cache_stats().0, 0, "after load");
    #[cfg(feature = "query")]
    {
        ok(e.run_value(&with_graph(json!({}))));
        assert_eq!(e.overview_cache_stats().0, 1);
        ok(e.run_value(
            &json!({"op": "queryWrite", "query": "CREATE (:fn {id: 'z', label: 'Z'})"}),
        ));
        assert_eq!(e.overview_cache_stats().0, 0, "after queryWrite");
    }
    // A content-only payload and a release of other parts leave the overview's graph as it is: the results stay.
    let mut e = EngineSession::new();
    ok(e.run_value(&json!({"op": "import", "graph": small, "limit": 100})));
    ok(e.run_value(&with_graph(json!({}))));
    ok(e.run_value(&json!({"op": "payload", "set": {"nodes": {"a": {"x": 2}}}})));
    ok(e.run_value(&json!({"op": "release", "parts": ["content", "columns"]})));
    assert_eq!(e.overview_cache_stats().0, 1);
    // A batch: opening and committing it move the revision.
    let mut e = EngineSession::new();
    ok(e.run_value(&json!({"op": "import", "graph": small, "limit": 100})));
    ok(e.run_value(&with_graph(json!({}))));
    ok(e.run_value(&request(json!({}))));
    ok(e.run_value(&json!({"op": "batch", "action": "begin"})));
    assert_eq!(e.overview_cache_stats().0, 0);
    ok(e.run_value(&json!({"op": "batch", "action": "write", "patch": {"nodes": [{"id": "c", "kind": "fn", "label": "c"}]}})));
    ok(e.run_value(&json!({"op": "batch", "action": "commit", "scene": false})));
    assert_eq!(e.overview_cache_stats().0, 0);
}

#[test]
fn a_stale_refinement_is_refused_and_does_not_touch_the_results() {
    let mut s = OverviewSession::default();
    let v1 = ok(s.run(&with_graph(json!({"nodeBudget": 10})), 1))["overview"]["version"].clone();
    // The same request again: a hit, and a newer version.
    let again = ok(s.run(&request(json!({"nodeBudget": 10})), 1));
    let v2 = again["overview"]["version"].clone();
    assert_ne!(v1, v2);
    let before = stats(&s);
    let stale = s.run(
        &request(json!({"nodeBudget": 30, "refines": v1, "start": {"carry": true}})),
        1,
    );
    assert_eq!(stale["ok"], json!(false));
    assert_eq!(stale["stale"], json!(true), "{stale}");
    assert_eq!(
        stats(&s),
        before,
        "a refused request neither reads nor fills the cache"
    );
    // The current version refines, and the answer is the one a session without a cache gives.
    let refine = |version: &Value| {
        request(json!({"nodeBudget": 30, "refines": version, "start": {"carry": true}}))
    };
    let mut fresh = OverviewSession::default();
    ok(fresh.run(&with_graph(json!({"nodeBudget": 10})), 1));
    fresh.drop_results();
    let w2 = ok(fresh.run(&request(json!({"nodeBudget": 10})), 1))["overview"]["version"].clone();
    assert_eq!(
        text(s.run(&refine(&v2), 1)),
        text(fresh.run(&refine(&w2), 1))
    );
}

fn parse(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

#[test]
fn a_lens_view_serves_a_repeated_request_and_drops_its_results_with_the_source_revision() {
    let g = graph(3, 3, 6);
    let mut groups = serde_json::Map::new();
    for n in g["nodes"].as_array().unwrap() {
        let id = n["id"].as_str().unwrap();
        if id.contains("/n") {
            groups.insert(id.into(), json!([id.split('/').next().unwrap()]));
        }
    }
    let store = SharedViewStore::default();
    let opened = parse(
        &store
            .open_source(&json!({"graph": g, "lenses": {"tops": {"groups": groups}}}).to_string()),
    );
    let source = opened["source"].as_u64().unwrap();
    let view = parse(&store.open_view(source, &json!({"lens": "tops"}).to_string()))["view"]
        .as_u64()
        .unwrap();
    let ask = |extra: Value| {
        let mut r = request(extra);
        r["op"] = json!("overview");
        parse(&store.view_run(view, &r.to_string()))
    };
    let cache = || {
        let m = parse(&store.view_run(view, r#"{"op":"memory"}"#));
        (
            m["overviewCache"].clone(),
            m["sharedDerived"]["resultCache"].as_u64().unwrap(),
        )
    };
    let first = ok(ask(json!({"nodeBudget": 6})));
    let (c, bytes) = cache();
    assert_eq!(c, json!({"entries": 1, "hits": 0, "misses": 1}));
    assert!(bytes > 0);
    let second = ok(ask(json!({"nodeBudget": 6})));
    assert_eq!(cache().0, json!({"entries": 1, "hits": 1, "misses": 1}));
    assert_eq!(first["overview"]["ids"], second["overview"]["ids"]);
    assert_eq!(first["overview"]["x"], second["overview"]["x"]);
    // A write moves the source revision: the next request lays out again, on the new graph.
    let written = parse(&store.source_run(
        source,
        &json!({"op": "patch", "patch": {"nodes": [{"id": "late", "kind": "fn", "label": "late", "parentId": null}]}}).to_string(),
    ));
    assert_eq!(written["ok"], json!(true), "{written}");
    let third = ok(ask(json!({"nodeBudget": 6})));
    let (c, _) = cache();
    assert_eq!(c["hits"], 1, "{c}");
    assert_eq!(c["entries"], 1, "{c}");
    assert!(
        third["overview"]["cut"]["total"].as_u64().unwrap()
            > first["overview"]["cut"]["total"].as_u64().unwrap()
    );
    // The same request again is a hit; a content-only change (a revision of its own) drops the results as well.
    ok(ask(json!({"nodeBudget": 6})));
    assert_eq!(cache().0["hits"], 2);
    let changed = parse(&store.source_run(
        source,
        &json!({"op": "payload", "set": {"nodes": {"late": {"x": 1}}}}).to_string(),
    ));
    assert_eq!(changed["ok"], json!(true), "{changed}");
    ok(ask(json!({"nodeBudget": 6})));
    assert_eq!(cache().0["hits"], 2, "no hit across the revision");
}

/// A restore starts the session again from a state: the results of the earlier life are gone.
#[test]
fn a_restore_drops_the_results() {
    let mut s = OverviewSession::default();
    ok(s.run(&with_graph(json!({})), 1));
    let state = s.export_state().unwrap();
    assert_eq!(stats(&s).0, 1);
    s.restore(
        std::sync::Arc::new(serde_json::from_value(graph(3, 3, 6)).unwrap()),
        None,
        &state,
    )
    .unwrap();
    assert_eq!(stats(&s).0, 0);
}

/// What is not the same request is not a hit: another lens definition or `groups`, other options, and a request without `edgeData` or
/// `nodeBudget` against one with.
#[test]
fn requests_that_differ_have_different_keys() {
    let groups = |n: usize| {
        let mut g = serde_json::Map::new();
        for t in 0..3 {
            for m in 0..3 {
                for l in 0..6 {
                    g.insert(
                        format!("t{t}/m{m}/n{l}"),
                        json!([format!("g{}", (t + m + l) % n)]),
                    );
                }
            }
        }
        Value::Object(g)
    };
    let with = |extra: Value, options: Value| {
        let mut r = request(extra);
        r["options"] = options;
        r
    };
    // Same graph, different `options.groups` (the same ids in other groups; the lens is these groups).
    let mut s = OverviewSession::default();
    let mut first = with(json!({}), json!({"communities": 0, "groups": groups(2)}));
    first["graph"] = graph(3, 3, 6);
    ok(s.run(&first, 1));
    ok(s.run(
        &with(json!({}), json!({"communities": 0, "groups": groups(3)})),
        1,
    ));
    assert_eq!(stats(&s), (2, 0, 2), "other groups");
    ok(s.run(
        &with(json!({}), json!({"communities": 0, "groups": groups(2)})),
        1,
    ));
    assert_eq!(stats(&s).1, 1, "the same groups again");
    // Different options.
    ok(s.run(
        &with(
            json!({}),
            json!({"communities": 0, "groups": groups(2), "gap": 9.0}),
        ),
        1,
    ));
    assert_eq!(stats(&s).1, 1, "other options");
    // A registered lens: two definitions on one graph.
    let mut s = OverviewSession::default();
    let lenses = json!({"a": {"groups": groups(2)}, "b": {"groups": groups(3)}});
    let mut a = request(json!({"lens": "a", "lenses": lenses}));
    a["graph"] = graph(3, 3, 6);
    ok(s.run(&a, 1));
    let b = request(json!({"lens": "b", "lenses": lenses}));
    ok(s.run(&b, 1));
    assert_eq!(stats(&s), (2, 0, 2), "another lens definition");
    // `edgeData` and `nodeBudget`, each present and missing.
    let mut s = OverviewSession::default();
    ok(s.run(&with_graph(json!({})), 1));
    ok(s.run(&request(json!({"edgeData": true})), 1));
    ok(s.run(&request(json!({"nodeBudget": 10})), 1));
    assert_eq!(stats(&s), (3, 0, 3));
    ok(s.run(&request(json!({})), 1));
    ok(s.run(&request(json!({"edgeData": true})), 1));
    ok(s.run(&request(json!({"nodeBudget": 10})), 1));
    assert_eq!(stats(&s), (3, 3, 3));
}

/// A result above the byte bound is refused.
#[test]
fn an_oversized_result_is_not_kept() {
    assert!(!arqlet_runtime::overview::result_cache_admits(
        arqlet_runtime::overview::RESULT_CACHE_BYTES + 1
    ));
    assert!(arqlet_runtime::overview::result_cache_admits(1024));
}

/// Places that bring their own clusters (`start.nodes` with other parents) and later requests on that hierarchy: kept and dropped
/// results agree at every step, so a key never joins two hierarchies with different cluster ids.
#[test]
fn clusters_from_places_never_share_a_key_with_other_clusters() {
    let mut kept = OverviewSession::default();
    let mut fresh = OverviewSession::default();
    let first = with_graph(json!({}));
    let a = ok(kept.run(&first, 1));
    ok(fresh.run(&first, 1));
    let o = &a["overview"];
    let mut nodes = serde_json::Map::new();
    for (i, id) in o["ids"].as_array().unwrap().iter().enumerate() {
        let mut place = json!({"x": o["x"][i], "y": o["y"][i], "r": o["r"][i]});
        let parent = o["parent"][i].as_i64().unwrap();
        if parent >= 0 {
            place["parent"] = o["ids"][parent as usize].clone();
        }
        // One leaf placed in another folder than the graph has it.
        if id == "t0/m0/n0" {
            place["parent"] = json!("t1/m1");
        }
        nodes.insert(id.as_str().unwrap().into(), place);
    }
    let steps = [
        request(json!({"start": {"nodes": nodes}})),
        request(json!({"start": {"settle": 5}})),
        request(json!({"start": {"settle": 5}})),
        request(json!({})),
        request(json!({"start": {"settle": 5}})),
        request(json!({"start": {"settle": 5}})),
    ];
    for (i, r) in steps.iter().enumerate() {
        let got = kept.run(r, 1);
        fresh.drop_results();
        let want = fresh.run(r, 1);
        assert_eq!(text(got), text(want), "step {i}");
        assert_eq!(
            kept.export_state().map(|v| v.to_string()),
            fresh.export_state().map(|v| v.to_string()),
            "state after step {i}"
        );
    }
}
