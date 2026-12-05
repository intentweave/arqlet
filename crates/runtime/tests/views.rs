//! ADR 0033 step 2 (#366): views over a shared source. A view on a source answers what a standalone session with the same steps
//! answers (apart from `sourceRevision`), views of one source are independent, a write to the source makes the views stale and they
//! catch up (never answering the old revision), reads run at once across views, and the store drops views before sources.
use arqlet_runtime::shared_views::SharedViewStore;
use serde_json::{json, Value};

/// A graph with a hierarchy (directories, files, a nested directory), cycles, a self-loop, parallel edges and an unresolved edge.
fn graph(dirs: usize, files: usize) -> Value {
    let mut nodes = Vec::new();
    for d in 0..dirs {
        let mut node =
            json!({"id": format!("d{d}"), "kind": "directory", "label": format!("Dir {d}")});
        if d >= 3 {
            node["parentId"] = json!(format!("d{}", d % 3));
        }
        nodes.push(node);
    }
    for f in 0..files {
        nodes.push(
            json!({"id": format!("f{f}"), "kind": "file", "label": format!("file-{f}.rs"),
            "parentId": format!("d{}", f % dirs)}),
        );
    }
    let mut edges = Vec::new();
    for f in 0..files {
        edges.push(json!({"id": format!("e{f}"), "kind": "calls", "source": format!("f{f}"), "target": format!("f{}", (f * 7 + 3) % files)}));
    }
    edges.push(json!({"id": "loop", "kind": "calls", "source": "f0", "target": "f0"}));
    edges.push(json!({"id": "par1", "kind": "calls", "source": "f1", "target": "f2"}));
    edges.push(json!({"id": "par2", "kind": "calls", "source": "f1", "target": "f2"}));
    edges.push(json!({"id": "cyc1", "kind": "calls", "source": "f4", "target": "f5"}));
    edges.push(json!({"id": "cyc2", "kind": "calls", "source": "f5", "target": "f4"}));
    edges.push(json!({"id": "dangling", "kind": "calls", "source": "f3"}));
    json!({"nodes": nodes, "edges": edges})
}

fn parse(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or_else(|e| panic!("{e}: {text}"))
}

/// An answer without the fields only a view adds.
fn plain(mut v: Value) -> Value {
    if let Some(map) = v.as_object_mut() {
        for key in ["sourceRevision", "caughtUp", "view", "viewKey"] {
            map.remove(key);
        }
    }
    v
}

fn open_source(store: &SharedViewStore, graph: &Value) -> u64 {
    let answer = parse(&store.open_source(&json!({"graph": graph}).to_string()));
    assert_eq!(answer["ok"], json!(true), "{answer}");
    assert_eq!(answer["sourceRevision"], json!(1));
    answer["source"].as_u64().unwrap()
}

fn open_view(
    store: &SharedViewStore,
    source: u64,
    limit: u64,
    options: Option<Value>,
) -> (u64, Value) {
    let mut request = json!({"limit": limit});
    if let Some(options) = options {
        request["options"] = options;
    }
    let answer = parse(&store.open_view(source, &request.to_string()));
    assert_eq!(answer["ok"], json!(true), "{answer}");
    (answer["view"].as_u64().unwrap(), answer)
}

fn session_import(
    graph: &Value,
    limit: u64,
    options: Option<Value>,
) -> (arqlet_runtime::engine_session::EngineSession, Value) {
    let mut session = arqlet_runtime::engine_session::EngineSession::new();
    let mut request = json!({"op": "import", "graph": graph, "limit": limit});
    if let Some(options) = options {
        request["options"] = options;
    }
    let answer = parse(&session.run(&request.to_string()));
    assert_eq!(answer["ok"], json!(true), "{answer}");
    (session, answer)
}

fn steps() -> Vec<Value> {
    vec![
        json!({"op": "toggle", "nodeId": "d0"}),
        json!({"op": "neighbourhood", "nodeId": "f1", "hops": 2}),
        json!({"op": "details", "nodeId": "f1"}),
        json!({"op": "find", "text": "file-1"}),
        json!({"op": "direction", "direction": "tb"}),
        json!({"op": "toggle", "nodeId": "d1"}),
        json!({"op": "reveal", "nodeId": "f2"}),
        json!({"op": "scene"}),
        json!({"op": "neighbourhood", "nodeId": "f4", "hops": 1}),
        json!({"op": "toggle", "nodeId": "d0"}),
    ]
}

fn twin(limit: u64, options: Option<Value>, dirs: usize, files: usize) {
    let g = graph(dirs, files);
    let store = SharedViewStore::default();
    let source = open_source(&store, &g);
    let (view, opened) = open_view(&store, source, limit, options.clone());
    let (mut session, imported) = session_import(&g, limit, options);
    assert_eq!(plain(opened), plain(imported), "open == import");
    for step in steps() {
        let a = parse(&store.view_run(view, &step.to_string()));
        let b = parse(&session.run(&step.to_string()));
        assert_eq!(a["sourceRevision"], json!(1));
        assert_eq!(plain(a), plain(b), "step {step}");
    }
}

#[test]
fn a_view_answers_what_a_session_with_the_same_steps_answers_bounded() {
    twin(12, None, 6, 40);
}

#[test]
fn a_view_answers_what_a_session_with_the_same_steps_answers_whole() {
    twin(500, None, 6, 40);
}

#[test]
fn a_view_with_options_answers_like_a_session() {
    twin(12, Some(json!({"direction": "tb"})), 6, 40);
}

#[test]
fn a_view_over_an_abstracting_option_answers_like_a_session() {
    twin(12, Some(json!({"visibleNodeBudget": 20})), 6, 40);
}

#[test]
fn views_of_one_source_are_independent() {
    let g = graph(6, 40);
    let store = SharedViewStore::default();
    let source = open_source(&store, &g);
    let (a, _) = open_view(&store, source, 12, None);
    let (b, _) = open_view(&store, source, 12, Some(json!({"direction": "tb"})));
    let (mut sa, _) = session_import(&g, 12, None);
    let (mut sb, _) = session_import(&g, 12, Some(json!({"direction": "tb"})));
    // Interleaved, different edits: each view stays what its own steps made it.
    for (node, first, view) in [
        ("d0", true, a),
        ("d1", false, b),
        ("d2", true, a),
        ("d0", false, b),
    ] {
        let step = json!({"op": "toggle", "nodeId": node}).to_string();
        let session = if first { &mut sa } else { &mut sb };
        assert_eq!(
            plain(parse(&store.view_run(view, &step))),
            plain(parse(&session.run(&step)))
        );
    }
    let read = json!({"op": "details", "nodeId": "f3"}).to_string();
    assert_eq!(
        plain(parse(&store.view_run(a, &read))),
        plain(parse(&sa.run(&read)))
    );
    assert_eq!(
        plain(parse(&store.view_run(b, &read))),
        plain(parse(&sb.run(&read)))
    );
    let scene = json!({"op": "scene"}).to_string();
    assert_ne!(
        parse(&store.view_run(a, &scene)),
        parse(&store.view_run(b, &scene))
    );
}

fn patched(g: &Value) -> (Value, Value) {
    let patch = json!({"nodes": [{"id": "fnew", "kind": "file", "label": "file-new.rs", "parentId": "d1"}],
        "edges": [{"id": "enew", "kind": "calls", "source": "f1", "target": "fnew"}],
        "removeEdges": ["par2"]});
    let mut g2 = g.clone();
    g2["nodes"]
        .as_array_mut()
        .unwrap()
        .push(patch["nodes"][0].clone());
    let edges = g2["edges"].as_array_mut().unwrap();
    edges.retain(|e| e["id"] != json!("par2"));
    edges.push(patch["edges"][0].clone());
    (patch, g2)
}

#[test]
fn a_write_to_the_source_makes_views_stale_and_they_catch_up() {
    let g = graph(6, 40);
    let store = SharedViewStore::default();
    let source = open_source(&store, &g);
    let (a, _) = open_view(&store, source, 12, None);
    let (b, _) = open_view(&store, source, 12, None);
    let edit = json!({"op": "toggle", "nodeId": "d0"}).to_string();
    let first = parse(&store.view_run(a, &edit));
    let before_b = parse(&store.view_run(b, &json!({"op": "scene"}).to_string()));
    let (patch, g2) = patched(&g);
    let write =
        parse(&store.source_run(source, &json!({"op": "patch", "patch": patch}).to_string()));
    assert_eq!(write["ok"], json!(true), "{write}");
    assert_eq!(write["sourceRevision"], json!(2));
    assert_eq!(write["graphChanged"], json!(true));
    // The view never answers revision 1 after the write: it names 2 and says it caught up (rebuilt, with its edit replayed).
    let read = json!({"op": "details", "nodeId": "fnew"}).to_string();
    let answer = parse(&store.view_run(a, &read));
    assert_eq!(answer["sourceRevision"], json!(2), "{answer}");
    assert_eq!(answer["caughtUp"]["from"], json!(1));
    assert_eq!(answer["caughtUp"]["rebuilt"], json!(true));
    assert_eq!(answer["caughtUp"]["replayed"], json!(1));
    assert_eq!(answer["ok"], json!(true), "{answer}");
    // It equals a session that imported the new graph and made the same edit.
    let (mut twin, _) = session_import(&g2, 12, None);
    twin.run(&edit);
    assert_eq!(plain(answer), plain(parse(&twin.run(&read))));
    let scene = json!({"op": "scene"}).to_string();
    // (The versions go on counting from the drawing the view replaced, so they differ from the twin's.)
    let (mut got, mut want) = (
        plain(parse(&store.view_run(a, &scene))),
        plain(parse(&twin.run(&scene))),
    );
    for v in [&mut got, &mut want] {
        for key in ["revision", "layoutVersion"] {
            v["scene"].as_object_mut().unwrap().remove(key);
        }
    }
    assert_eq!(got, want);
    // The old drawing's versions stay stale: a host's expected values from before the write are refused.
    let stale =
        json!({"op": "toggle", "nodeId": "d1", "expectedLayoutVersion": first["layoutVersion"]});
    let refused = parse(&store.view_run(a, &stale.to_string()));
    assert_eq!(refused["ok"], json!(false), "{refused}");
    // The other view catches up on its own request, and has no edit to replay.
    let b_now = parse(&store.view_run(b, &scene));
    assert_eq!(b_now["caughtUp"]["replayed"], json!(0));
    assert_ne!(plain(before_b), plain(b_now));
    // A second request does not catch up again.
    assert!(parse(&store.view_run(b, &scene)).get("caughtUp").is_none());
}

#[test]
fn a_refused_write_publishes_no_revision() {
    let g = graph(6, 40);
    let store = SharedViewStore::default();
    let source = open_source(&store, &g);
    let (a, _) = open_view(&store, source, 12, None);
    for bad in [
        json!({"op": "patch", "patch": {"nodes": 5}}),
        json!({"op": "toggle"}),
        json!({"op": "scene"}),
    ] {
        let answer = parse(&store.source_run(source, &bad.to_string()));
        assert_eq!(answer["ok"], json!(false), "{bad}: {answer}");
    }
    let read = parse(&store.view_run(a, &json!({"op": "details", "nodeId": "f1"}).to_string()));
    assert_eq!(read["sourceRevision"], json!(1), "{read}");
    assert!(read.get("caughtUp").is_none());
}

#[test]
fn a_view_refuses_what_belongs_to_the_source() {
    let g = graph(6, 40);
    let store = SharedViewStore::default();
    let source = open_source(&store, &g);
    let (a, _) = open_view(&store, source, 12, None);
    for op in [
        "patch", "payload", "change", "diff", "add", "import", "load",
    ] {
        let answer = parse(&store.view_run(a, &json!({"op": op}).to_string()));
        assert_eq!(answer["ok"], json!(false), "{op}: {answer}");
        assert!(answer["error"].as_str().unwrap().contains("source"), "{op}");
    }
}

#[test]
fn a_content_write_keeps_the_drawing_and_the_views_read_the_new_content() {
    let g = graph(6, 40);
    let store = SharedViewStore::default();
    let source = open_source(&store, &g);
    let (a, _) = open_view(&store, source, 12, None);
    let find = json!({"op": "find", "key": "tag", "query": "hot"}).to_string();
    let before = parse(&store.view_run(a, &find));
    let write = parse(&store.source_run(
        source,
        &json!({"op": "payload", "set": {"nodes": {"f1": {"tag": "hot"}}}}).to_string(),
    ));
    assert_eq!(write["ok"], json!(true), "{write}");
    assert_eq!(write["sourceRevision"], json!(2));
    assert_eq!(write["graphChanged"], json!(false));
    let after = parse(&store.view_run(a, &find));
    assert_eq!(after["sourceRevision"], json!(2));
    assert_eq!(after["caughtUp"]["rebuilt"], json!(false), "{after}");
    assert_ne!(plain(before), plain(after.clone()), "{after}");
    let (mut twin, _) = session_import(&g, 12, None);
    twin.run(&json!({"op": "payload", "set": {"nodes": {"f1": {"tag": "hot"}}}}).to_string());
    assert_eq!(plain(after), plain(parse(&twin.run(&find))));
}

#[cfg(feature = "query")]
#[test]
fn queries_over_views_answer_like_a_session_and_properties_are_shared() {
    let g = graph(6, 40);
    let store = SharedViewStore::default();
    let source = open_source(&store, &g);
    let write = json!({"op": "payload", "set": {"nodes": {"f1": {"tag": "hot", "n": 1}, "f2": {"tag": "hot", "n": 2}, "f3": {"tag": "cold", "n": 3}}}});
    assert_eq!(
        parse(&store.source_run(source, &write.to_string()))["ok"],
        json!(true)
    );
    let (a, _) = open_view(&store, source, 12, None);
    let (b, _) = open_view(&store, source, 12, Some(json!({"direction": "tb"})));
    let (mut sa, _) = session_import(&g, 12, None);
    sa.run(&write.to_string());
    for text in [
        "MATCH (n) RETURN count(n) AS c",
        "MATCH (n) WHERE n.tag = 'hot' RETURN n.id ORDER BY n.id",
        "MATCH (n) WHERE n.n >= 2 RETURN n.id ORDER BY n.id",
        "MATCH (x)-[r]->(y) RETURN x.id, r.id, y.id ORDER BY r.id",
    ] {
        let request = json!({"op": "query", "query": text}).to_string();
        let want = plain(parse(&sa.run(&request)));
        assert_eq!(want["ok"], json!(true), "{text}: {want}");
        // Twice: the first may build a property index (exclusively), the second reads shared.
        for _ in 0..2 {
            assert_eq!(plain(parse(&store.view_run(a, &request))), want, "{text}");
            assert_eq!(plain(parse(&store.view_run(b, &request))), want, "{text}");
        }
    }
}

#[test]
fn reads_run_at_once_on_views_of_one_source() {
    let g = graph(6, 40);
    let store = SharedViewStore::default();
    let source = open_source(&store, &g);
    let views: Vec<u64> = (0..4)
        .map(|i| {
            let options = (i % 2 == 1).then(|| json!({"direction": "tb"}));
            open_view(&store, source, 12, options).0
        })
        .collect();
    let reads: Vec<String> = (0..12)
        .flat_map(|i| {
            [
                json!({"op": "neighbourhood", "nodeId": format!("f{i}"), "hops": 2}),
                json!({"op": "details", "nodeId": format!("f{i}")}),
                json!({"op": "find", "query": format!("file-{i}")}),
            ]
        })
        .map(|v| v.to_string())
        .collect();
    // Sequential answers per view, then the same reads from several threads on every view at once.
    let want: Vec<Vec<String>> = views
        .iter()
        .map(|&v| reads.iter().map(|r| store.view_run(v, r)).collect())
        .collect();
    std::thread::scope(|scope| {
        for t in 0..8 {
            let (store, reads, want, views) = (&store, &reads, &want, &views);
            scope.spawn(move || {
                for round in 0..3 {
                    for (k, &v) in views.iter().enumerate() {
                        for (i, r) in reads.iter().enumerate() {
                            if (i + t + round) % 3 == 0 {
                                assert_eq!(store.view_run(v, r), want[k][i], "thread {t} view {v}");
                            }
                        }
                    }
                }
            });
        }
    });
}

#[test]
fn reads_and_edits_and_a_write_interleave_without_a_stale_answer() {
    let g = graph(6, 40);
    let store = SharedViewStore::default();
    let source = open_source(&store, &g);
    let views: Vec<u64> = (0..3)
        .map(|_| open_view(&store, source, 12, None).0)
        .collect();
    let (patch, _) = patched(&g);
    std::thread::scope(|scope| {
        for (t, &v) in views.iter().enumerate() {
            let store = &store;
            scope.spawn(move || {
                let mut seen = 0;
                for i in 0..40 {
                    let request = if i % 5 == 0 {
                        json!({"op": "toggle", "nodeId": format!("d{}", t)})
                    } else {
                        json!({"op": "details", "nodeId": "f1"})
                    };
                    let answer = parse(&store.view_run(v, &request.to_string()));
                    assert_eq!(answer["ok"], json!(true), "{answer}");
                    // The revision a view answers for never goes back.
                    let revision = answer["sourceRevision"].as_u64().unwrap();
                    assert!(revision >= seen);
                    seen = revision;
                }
            });
        }
        let store = &store;
        scope.spawn(move || {
            let write = parse(
                &store.source_run(source, &json!({"op": "patch", "patch": patch}).to_string()),
            );
            assert_eq!(write["sourceRevision"], json!(2), "{write}");
        });
    });
    for v in views {
        let answer =
            parse(&store.view_run(v, &json!({"op": "details", "nodeId": "fnew"}).to_string()));
        assert_eq!(answer["sourceRevision"], json!(2));
        assert_eq!(answer["ok"], json!(true), "{answer}");
    }
}

fn is_unknown(answer: &str, what: &str) -> bool {
    let v = parse(answer);
    v["ok"] == json!(false) && v["unknown"] == json!(what)
}

#[test]
fn a_view_is_evicted_before_its_source_and_a_source_only_without_views() {
    let g = graph(6, 40);
    let probe = SharedViewStore::default();
    let s = open_source(&probe, &g);
    let (v, _) = open_view(&probe, s, 12, None);
    let (source_bytes, view_bytes) = probe.weights(s, Some(v));
    let (source_bytes, view_bytes) = (source_bytes.unwrap(), view_bytes.unwrap());
    assert!(source_bytes > 0 && view_bytes > 0);

    // Room for the source and two views: opening more drops the least recently used idle views.
    let store = SharedViewStore::with_limit(Some(source_bytes + view_bytes * 5 / 2));
    let source = open_source(&store, &g);
    let views: Vec<u64> = (0..5)
        .map(|_| open_view(&store, source, 12, None).0)
        .collect();
    let list = parse(&store.list());
    assert!(list["evictedViews"].as_u64().unwrap() >= 2, "{list}");
    assert_eq!(list["evictedSources"], json!(0));
    assert!(is_unknown(
        &store.view_run(views[0], &json!({"op": "scene"}).to_string()),
        "view"
    ));
    assert_eq!(
        parse(&store.view_run(views[4], &json!({"op": "scene"}).to_string()))["ok"],
        json!(true)
    );
    // The source stayed: a view evicted is opened again from its state.
    assert_eq!(
        parse(&store.open_view(source, &json!({"limit": 12}).to_string()))["ok"],
        json!(true)
    );

    // With no view left, an idle source goes when another does not fit.
    let tight = SharedViewStore::with_limit(Some(source_bytes + source_bytes / 2));
    let first = open_source(&tight, &g);
    let (only, _) = open_view(&tight, first, 12, None);
    assert!(tight.close_view(only));
    let second = open_source(&tight, &g);
    assert!(is_unknown(
        &tight.open_view(first, &json!({"limit": 12}).to_string()),
        "source"
    ));
    let list = parse(&tight.list());
    assert_eq!(list["evictedSources"], json!(1), "{list}");
    assert_eq!(
        parse(&tight.open_view(second, &json!({"limit": 12}).to_string()))["ok"],
        json!(true)
    );
}

#[test]
fn closing_a_source_closes_its_views_and_a_closed_view_is_unknown() {
    let g = graph(6, 40);
    let store = SharedViewStore::default();
    let source = open_source(&store, &g);
    let (a, _) = open_view(&store, source, 12, None);
    let (b, _) = open_view(&store, source, 12, None);
    assert!(store.close_view(a));
    assert!(!store.close_view(a));
    assert!(is_unknown(
        &store.view_run(a, &json!({"op": "scene"}).to_string()),
        "view"
    ));
    assert_eq!(
        parse(&store.view_run(b, &json!({"op": "scene"}).to_string()))["ok"],
        json!(true)
    );
    assert!(store.close_source(source));
    assert!(is_unknown(
        &store.view_run(b, &json!({"op": "scene"}).to_string()),
        "view"
    ));
    assert!(is_unknown(
        &store.open_view(source, &json!({"limit": 12}).to_string()),
        "source"
    ));
    assert!(is_unknown(
        &store.source_run(source, &json!({"op": "patch"}).to_string()),
        "source"
    ));
}

#[test]
fn a_view_costs_far_less_than_its_source() {
    let nodes: Vec<Value> = (0..4000)
        .map(|i| json!({"id": format!("n{i}"), "kind": "x", "label": format!("node {i}")}))
        .collect();
    let edges: Vec<Value> = (0..4000)
        .map(|i| json!({"id": format!("e{i}"), "kind": "x", "source": format!("n{i}"), "target": format!("n{}", (i * 7 + 1) % 4000)}))
        .collect();
    let store = SharedViewStore::default();
    let source = open_source(&store, &json!({"nodes": nodes, "edges": edges}));
    let (v, _) = open_view(&store, source, 80, None);
    let (s_bytes, v_bytes) = store.weights(source, Some(v));
    let (s_bytes, v_bytes) = (s_bytes.unwrap(), v_bytes.unwrap());
    assert!(
        v_bytes * 10 < s_bytes,
        "view {v_bytes} bytes, source {s_bytes} bytes"
    );
    let (w, _) = open_view(&store, source, 80, Some(json!({"direction": "tb"})));
    let (_, w_bytes) = store.weights(source, Some(w));
    assert!(w_bytes.unwrap() * 10 < s_bytes);
}

/// Runs `work` on a thread and fails if it does not finish in time: a deadlock (a lock held across a wait, a writer starved by
/// readers) shows as a failed test instead of a hung one.
fn within(seconds: u64, what: &str, work: impl FnOnce() + Send + 'static) {
    let (done, wait) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        work();
        let _ = done.send(());
    });
    wait.recv_timeout(std::time::Duration::from_secs(seconds))
        .unwrap_or_else(|_| panic!("{what}: no progress in {seconds} s (deadlock or starvation)"));
}

#[test]
fn opens_edits_reads_writes_and_closes_from_many_threads_make_progress() {
    within(120, "views stress", || {
        let g = graph(6, 60);
        let store = std::sync::Arc::new(SharedViewStore::default());
        let source = open_source(&store, &g);
        let mut threads = Vec::new();
        for t in 0..8u64 {
            let store = store.clone();
            threads.push(std::thread::spawn(move || {
                for round in 0..12u64 {
                    // Open a view (a layout under the source's read lock), use it, close it, while others write to the source.
                    let (view, _) = open_view(&store, source, 10 + (t + round) % 5, None);
                    for i in 0..6 {
                        let request = match (t + i) % 3 {
                            0 => json!({"op": "toggle", "nodeId": format!("d{}", (t + i) % 6)}),
                            1 => json!({"op": "details", "nodeId": format!("f{}", (i * 7) % 60)}),
                            _ => json!({"op": "neighbourhood", "nodeId": format!("f{}", i), "hops": 2}),
                        };
                        let answer = parse(&store.view_run(view, &request.to_string()));
                        // (A toggle of a container the limit left out is refused; any other answer is real.)
                        if request["op"] != json!("toggle") {
                            assert_eq!(answer["ok"], json!(true), "{answer}");
                        }
                    }
                    if t % 4 == 0 {
                        let node = format!("w{t}-{round}");
                        let patch = json!({"nodes": [{"id": node, "kind": "file", "label": "w", "parentId": "d1"}], "edges": []});
                        let write = parse(&store.source_run(source, &json!({"op": "patch", "patch": patch}).to_string()));
                        assert_eq!(write["ok"], json!(true), "{write}");
                    }
                    assert!(store.close_view(view));
                }
            }));
        }
        for thread in threads {
            thread.join().unwrap();
        }
        // 2 writer threads x 12 patches.
        assert_eq!(parse(&store.list())["views"], json!([]));
        let (v, _) = open_view(&store, source, 10, None);
        let answer = parse(&store.view_run(v, &json!({"op": "scene"}).to_string()));
        assert_eq!(answer["sourceRevision"], json!(25));
    });
}

#[test]
fn a_view_refuses_what_describes_the_source_and_describes_itself_honestly() {
    let g = graph(6, 40);
    let store = SharedViewStore::default();
    let source = open_source(&store, &g);
    let (a, _) = open_view(&store, source, 12, None);
    for op in [
        "content",
        "changesSince",
        "release",
        "layoutMode",
        "revisionKey",
        "add",
        "keep",
    ] {
        let answer = parse(&store.view_run(a, &json!({"op": op, "nodeId": "f1"}).to_string()));
        assert_eq!(answer["ok"], json!(false), "{op}: {answer}");
        assert!(
            answer["error"]
                .as_str()
                .unwrap()
                .starts_with(&format!("`{op}`")),
            "{answer}"
        );
    }
    let add = parse(&store.view_run(a, &json!({"op": "add"}).to_string()));
    assert!(
        add["error"]
            .as_str()
            .unwrap()
            .contains("patch to the source"),
        "{add}"
    );
    let memory = parse(&store.view_run(a, &json!({"op": "memory"}).to_string()));
    assert_eq!(memory["ok"], json!(true));
    assert_eq!(memory["scope"], json!("view"));
    assert!(memory["total"].as_u64().unwrap() < memory["sharedSourceTotal"].as_u64().unwrap());
}

#[test]
fn two_writers_cannot_overwrite_each_other_unseen() {
    let g = graph(6, 40);
    let store = SharedViewStore::default();
    let source = open_source(&store, &g);
    let patch = |id: &str, expected: Option<u64>| {
        let mut request = json!({"op": "patch", "patch": {"nodes": [{"id": id, "kind": "file", "label": id, "parentId": "d1"}], "edges": []}});
        if let Some(e) = expected {
            request["expectedSourceRevision"] = json!(e);
        }
        request.to_string()
    };
    // Both read revision 1; the first write wins, the second is refused as stale and changes nothing.
    let first = parse(&store.source_run(source, &patch("w1", Some(1))));
    assert_eq!(first["ok"], json!(true), "{first}");
    assert_eq!(first["sourceRevision"], json!(2));
    let second = parse(&store.source_run(source, &patch("w2", Some(1))));
    assert_eq!(second["ok"], json!(false), "{second}");
    assert_eq!(second["stale"], json!(true));
    assert_eq!(second["sourceRevision"], json!(2));
    let (a, _) = open_view(&store, source, 50, None);
    let found = |id: &str| {
        parse(&store.view_run(a, &json!({"op": "details", "nodeId": id}).to_string()))["ok"]
            == json!(true)
    };
    assert!(found("w1") && !found("w2"));
    // The writer that took the new revision into account goes through.
    assert_eq!(
        parse(&store.source_run(source, &patch("w2", Some(2))))["sourceRevision"],
        json!(3)
    );
    // The hidden writer's own counters are not a host's to check against.
    for field in ["expectedRevision", "expectedLayoutVersion"] {
        let mut request: Value = parse(&patch("w3", None));
        request[field] = json!(1);
        let refused = parse(&store.source_run(source, &request.to_string()));
        assert_eq!(refused["ok"], json!(false), "{refused}");
        assert!(refused["error"]
            .as_str()
            .unwrap()
            .contains("expectedSourceRevision"));
    }
    assert_eq!(
        parse(&store.source_run(source, &patch("w3", None)))["sourceRevision"],
        json!(4)
    );
}

#[test]
fn edits_a_catch_up_cannot_replay_are_reported_and_kept() {
    let g = json!({"nodes": [
        {"id": "c", "kind": "directory", "label": "C"},
        {"id": "x", "kind": "file", "label": "X", "parentId": "c"},
        {"id": "y", "kind": "file", "label": "Y", "parentId": "c"},
        {"id": "z", "kind": "file", "label": "Z"}], "edges": []});
    let store = SharedViewStore::default();
    let source = open_source(&store, &g);
    let (a, _) = open_view(&store, source, 10, None);
    let toggled = parse(&store.view_run(a, &json!({"op": "toggle", "nodeId": "c"}).to_string()));
    assert_eq!(toggled["ok"], json!(true), "{toggled}");
    let pin = parse(&store.view_run(
        a,
        &json!({"op": "direction", "direction": "tb"}).to_string(),
    ));
    assert_eq!(pin["ok"], json!(true), "{pin}");
    let write = parse(&store.source_run(
        source,
        &json!({"op": "patch", "patch": {"removeNodes": ["c", "x", "y"]}}).to_string(),
    ));
    assert_eq!(write["ok"], json!(true), "{write}");
    // A request made for the drawing before the catch-up is refused, and the answer says what the catch-up did.
    let stale = parse(
        &store.view_run(
            a,
            &json!({"op": "details", "nodeId": "z", "expectedRevision": toggled["revision"]})
                .to_string(),
        ),
    );
    assert_eq!(stale["ok"], json!(false), "{stale}");
    assert_eq!(stale["stale"], json!(true));
    let done = &stale["caughtUp"];
    assert_eq!(done["rebuilt"], json!(true));
    assert_eq!(done["replayed"], json!(1), "{done}");
    assert_eq!(done["dropped"].as_array().unwrap().len(), 1, "{done}");
    assert_eq!(done["dropped"][0]["op"], json!("toggle"));
    assert_eq!(done["dropped"][0]["nodeId"], json!("c"));
    // The view goes on; the dropped edit is not replayed again, and not reported again.
    let next = parse(&store.view_run(a, &json!({"op": "details", "nodeId": "z"}).to_string()));
    assert_eq!(next["ok"], json!(true), "{next}");
    assert!(next.get("caughtUp").is_none());
    let memory = parse(&store.view_run(a, &json!({"op": "memory"}).to_string()));
    assert_eq!(memory["edits"], json!(1));
    assert_eq!(memory["dropped"], json!(1));
}

#[test]
fn a_view_opened_without_a_layout_answers_like_a_deferred_session() {
    let g = graph(6, 40);
    let store = SharedViewStore::default();
    let source = open_source(&store, &g);
    let answer =
        parse(&store.open_view(source, &json!({"limit": 12, "layout": "defer"}).to_string()));
    assert_eq!(answer["ok"], json!(true), "{answer}");
    let view = answer["view"].as_u64().unwrap();
    let mut session = arqlet_runtime::engine_session::EngineSession::new();
    let imported = parse(
        &session
            .run(&json!({"op": "import", "graph": g, "limit": 12, "layout": "defer"}).to_string()),
    );
    assert_eq!(plain(answer), plain(imported));
    assert!(
        parse(&store.open_view(source, &json!({"limit": 12, "layout": "soon"}).to_string()))["ok"]
            == json!(false)
    );
    for step in [
        json!({"op": "details", "nodeId": "f1"}),
        json!({"op": "neighbourhood", "nodeId": "f1", "hops": 2}),
        json!({"op": "find", "query": "file-1"}),
        json!({"op": "toggle", "nodeId": "d0"}),
        json!({"op": "details", "nodeId": "f1"}),
        json!({"op": "scene"}),
    ] {
        let got = plain(parse(&store.view_run(view, &step.to_string())));
        assert_eq!(got, plain(parse(&session.run(&step.to_string()))), "{step}");
    }
    // Stale after a write, it is still deferred when drawn again.
    let (patch, _) = patched(&g);
    store.source_run(source, &json!({"op": "patch", "patch": patch}).to_string());
    let after = parse(&store.view_run(
        view,
        &json!({"op": "details", "nodeId": "fnew"}).to_string(),
    ));
    assert_eq!(after["ok"], json!(true), "{after}");
    assert_eq!(after["caughtUp"]["rebuilt"], json!(true));
}

// ---- #367: the canonical descriptor and the viewKey ----

fn open_named(store: &SharedViewStore, graph: &Value, id: &str) -> u64 {
    let answer = parse(&store.open_source(&json!({"graph": graph, "id": id}).to_string()));
    assert_eq!(answer["ok"], json!(true), "{answer}");
    assert_eq!(answer["sourceId"], json!(id));
    answer["source"].as_u64().unwrap()
}

fn descriptor_of(store: &SharedViewStore, view: u64) -> (Value, String) {
    let answer = parse(&store.view_run(view, r#"{"op":"descriptor"}"#));
    assert_eq!(answer["ok"], json!(true), "{answer}");
    (
        answer["descriptor"].clone(),
        answer["viewKey"].as_str().unwrap().to_string(),
    )
}

fn edits_for_descriptor() -> Vec<Value> {
    vec![
        json!({"op": "toggle", "nodeId": "d0"}),
        json!({"op": "direction", "direction": "tb"}),
        json!({"op": "reveal", "nodeIds": ["f2"]}),
        json!({"op": "toggle", "nodeId": "d1"}),
    ]
}

#[test]
fn equal_views_give_equal_keys_and_the_key_is_pinned() {
    let g = graph(6, 40);
    let store = SharedViewStore::default();
    let source = open_named(&store, &g, "code");
    // The same request written in another key order: the same view.
    let a = parse(&store.open_view(source, r#"{"limit":12,"options":{"direction":"tb"}}"#));
    let b = parse(&store.open_view(source, r#"{"options":{"direction":"tb"},"limit":12}"#));
    assert_eq!(a["viewKey"], b["viewKey"], "{a}");
    let (v1, _) = open_view(&store, source, 12, Some(json!({"direction": "tb"})));
    let (v2, _) = open_view(&store, source, 12, Some(json!({"direction": "tb"})));
    let (v3, _) = open_view(&store, source, 12, None);
    let ((d1, k1), (d2, k2), (_, k3)) = (
        descriptor_of(&store, v1),
        descriptor_of(&store, v2),
        descriptor_of(&store, v3),
    );
    assert_eq!(d1.to_string(), d2.to_string());
    assert_eq!(k1, k2);
    assert_ne!(k1, k3);
    // Defaults are left out, ids and keys are sorted, the source and its revision are named.
    assert_eq!(d1["source"], json!("code"));
    assert_eq!(d1["sourceRevision"], json!(1));
    assert!(d1.get("edits").is_none() && d1.get("lens").is_none());
    // The same edits give the same key, whichever view they were made on.
    for edit in edits_for_descriptor() {
        for v in [v1, v2] {
            let answer = parse(&store.view_run(v, &edit.to_string()));
            assert_eq!(answer["viewKey"].as_str().unwrap().len(), 16, "{edit}");
        }
    }
    let (da, ka) = descriptor_of(&store, v1);
    let (db, kb) = descriptor_of(&store, v2);
    assert_eq!(da.to_string(), db.to_string());
    assert_eq!(ka, kb);
    assert_ne!(ka, k1);
    // The last edit's answer carries the key the descriptor has.
    let last = parse(&store.view_run(v1, r#"{"op":"toggle","nodeId":"d2"}"#));
    assert_eq!(
        last["viewKey"].as_str().unwrap(),
        descriptor_of(&store, v1).1
    );
    // Pinned: the hash is the same bytes on every platform (this value is also checked on WASM by tools/platform-parity.mjs).
    let pinned = arqlet_runtime::views::view_key(&json!({"b": [1, 2], "a": {"y": 1, "x": "z"}}));
    assert_eq!(
        pinned, "ababbc800cdf3afb",
        "update this and the parity test together"
    );
}

#[test]
fn a_view_rebuilt_from_its_descriptor_answers_like_the_original() {
    let g = graph(6, 40);
    for (limit, options) in [
        (12u64, None),
        (40, Some(json!({"direction": "tb"}))),
        (
            12,
            Some(json!({"visibleNodeBudget": 20, "direction": "lr"})),
        ),
    ] {
        let store = SharedViewStore::default();
        let source = open_named(&store, &g, "code");
        let (view, _) = open_view(&store, source, limit, options.clone());
        for edit in edits_for_descriptor() {
            let answer = parse(&store.view_run(view, &edit.to_string()));
            assert_eq!(answer["ok"], json!(true), "{edit}: {answer}");
        }
        let note = parse(&store.view_run(
            view,
            r#"{"op":"descriptor","lens":{"name":"flow"},"selection":{"node":"f1"}}"#,
        ));
        assert_eq!(note["descriptor"]["lens"], json!({"name": "flow"}));
        let (descriptor, key) = descriptor_of(&store, view);
        // Through the text of the descriptor and into another store (another process), as a host would carry it.
        let carried: Value = serde_json::from_str(&descriptor.to_string()).unwrap();
        let other = SharedViewStore::default();
        let source2 = open_named(&other, &g, "code");
        let opened = parse(&other.open_view(
            source2,
            &json!({"descriptor": carried, "viewKey": key}).to_string(),
        ));
        assert_eq!(opened["ok"], json!(true), "{opened}");
        assert_eq!(opened["viewKey"], json!(key));
        let rebuilt = opened["view"].as_u64().unwrap();
        assert_eq!(descriptor_of(&other, rebuilt), (descriptor.clone(), key));
        for step in steps().into_iter().chain([
            json!({"op": "details", "nodeId": "f3"}),
            json!({"op": "find", "query": "file-2"}),
            json!({"op": "scene"}),
        ]) {
            let a = store.view_run(view, &step.to_string());
            let b = other.view_run(rebuilt, &step.to_string());
            // Each step may edit; strip the key (it is compared above) and compare the rest byte for byte.
            assert_eq!(
                plain(parse(&a)),
                plain(parse(&b)),
                "step {step} (limit {limit}, {options:?})"
            );
        }
        // The opening answer of a descriptor is the view's scene (the edits applied), not that of the first drawing.
        let (d_now, _) = descriptor_of(&store, view);
        let scene_now = parse(&store.view_run(view, r#"{"op":"scene"}"#));
        let third = parse(&other.open_view(source2, &json!({"descriptor": d_now}).to_string()));
        assert_eq!(third["ok"], json!(true), "{third}");
        assert_eq!(plain(third)["scene"], plain(scene_now)["scene"]);
    }
}

#[test]
fn a_request_with_a_viewkey_alone_hits_a_held_view_and_misses_an_unknown_one() {
    let g = graph(6, 40);
    let store = SharedViewStore::default();
    let source = open_named(&store, &g, "code");
    let (view, _) = open_view(&store, source, 12, None);
    store.view_run(view, r#"{"op":"toggle","nodeId":"d0"}"#);
    let (_, key) = descriptor_of(&store, view);
    let hit = parse(&store.open_view(source, &json!({"viewKey": key}).to_string()));
    assert_eq!(hit["ok"], json!(true), "{hit}");
    assert_ne!(
        hit["view"].as_u64(),
        Some(view),
        "a hit is a view of its own"
    );
    assert_eq!(hit["cached"], json!(true));
    assert!(hit.get("scene").is_some());
    let bare =
        parse(&store.open_view(source, &json!({"viewKey": key, "scene": false}).to_string()));
    assert_eq!(bare["ok"], json!(true));
    assert!(bare.get("scene").is_none());
    // After another edit the old key is no view's key any more (the copies the hits made are views of their own: closed here).
    for copy in [
        hit["view"].as_u64().unwrap(),
        bare["view"].as_u64().unwrap(),
    ] {
        assert!(store.close_view(copy));
    }
    store.view_run(view, r#"{"op":"toggle","nodeId":"d1"}"#);
    let miss = parse(&store.open_view(source, &json!({"viewKey": key}).to_string()));
    assert_eq!(miss["ok"], json!(false));
    assert_eq!(miss["unknown"], json!("view"), "{miss}");
    let nonsense =
        parse(&store.open_view(source, &json!({"viewKey": "0000000000000000"}).to_string()));
    assert_eq!(nonsense["unknown"], json!("view"));
    // A key with a descriptor that does not give it is refused.
    let (descriptor, _) = descriptor_of(&store, view);
    let wrong = parse(&store.open_view(
        source,
        &json!({"descriptor": descriptor, "viewKey": key}).to_string(),
    ));
    assert_eq!(wrong["ok"], json!(false), "{wrong}");
}

#[test]
fn a_descriptor_of_an_older_source_revision_is_stale_never_answered_as_new() {
    let g = graph(6, 40);
    let store = SharedViewStore::default();
    let source = open_named(&store, &g, "code");
    let (view, _) = open_view(&store, source, 12, None);
    store.view_run(view, r#"{"op":"toggle","nodeId":"d0"}"#);
    let (descriptor, key) = descriptor_of(&store, view);
    let (patch, _) = patched(&g);
    let write =
        parse(&store.source_run(source, &json!({"op": "patch", "patch": patch}).to_string()));
    assert_eq!(write["sourceRevision"], json!(2));
    let stale = parse(&store.open_view(source, &json!({"descriptor": descriptor}).to_string()));
    assert_eq!(stale["ok"], json!(false));
    assert_eq!(stale["stale"], json!(true), "{stale}");
    assert_eq!(stale["sourceRevision"], json!(2));
    // The held view is on revision 1 until it is asked: its key is stale too, not a hit.
    let by_key = parse(&store.open_view(source, &json!({"viewKey": key}).to_string()));
    assert_eq!(by_key["stale"], json!(true), "{by_key}");
    assert_eq!(by_key["sourceRevision"], json!(2));
    // The view catches up on its next request and answers the new descriptor and key.
    let caught = parse(&store.view_run(view, r#"{"op":"details","nodeId":"f1"}"#));
    assert_eq!(caught["caughtUp"]["to"], json!(2));
    let (fresh, fresh_key) = descriptor_of(&store, view);
    assert_eq!(fresh["sourceRevision"], json!(2));
    assert_ne!(fresh_key, key);
    let again = parse(&store.open_view(source, &json!({"descriptor": fresh}).to_string()));
    assert_eq!(again["ok"], json!(true), "{again}");
    // A descriptor for another source, one ahead of the source, and one of an unknown version are refused.
    let mut other = fresh.clone();
    other["source"] = json!("elsewhere");
    let mut ahead = fresh.clone();
    ahead["sourceRevision"] = json!(9);
    let mut future = fresh.clone();
    future["descriptorVersion"] = json!(2);
    for bad in [other, ahead, future] {
        let answer = parse(&store.open_view(source, &json!({"descriptor": bad}).to_string()));
        assert_eq!(answer["ok"], json!(false), "{answer}");
        assert!(answer.get("stale").is_none() || bad["sourceRevision"] != json!(9));
    }
}

#[test]
fn what_a_catch_up_dropped_is_part_of_the_descriptor() {
    let g = graph(6, 40);
    let store = SharedViewStore::default();
    let source = open_named(&store, &g, "code");
    let (view, _) = open_view(&store, source, 12, None);
    store.view_run(view, r#"{"op":"toggle","nodeId":"f1"}"#);
    store.source_run(
        source,
        &json!({"op": "patch", "patch": {"removeNodes": ["f1"]}}).to_string(),
    );
    let caught = parse(&store.view_run(view, r#"{"op":"scene"}"#));
    let skipped = caught["caughtUp"]["skipped"].as_u64().unwrap_or(0);
    let (descriptor, _) = descriptor_of(&store, view);
    assert_eq!(
        descriptor["dropped"].as_array().map_or(0, |d| d.len()) as u64,
        skipped,
        "{descriptor}"
    );
}

#[test]
fn a_key_hit_is_a_private_view_and_conflicting_fields_are_refused() {
    let g = graph(6, 40);
    let store = SharedViewStore::default();
    let source = open_named(&store, &g, "code");
    let (first, _) = open_view(&store, source, 12, None);
    // A second view with the same state: two holders of one key; the lowest handle is the one asked.
    let (second, _) = open_view(&store, source, 12, None);
    store.view_run(first, r#"{"op":"toggle","nodeId":"d0"}"#);
    store.view_run(second, r#"{"op":"toggle","nodeId":"d0"}"#);
    let (_, key) = descriptor_of(&store, first);
    assert_eq!(descriptor_of(&store, second).1, key);
    let by_key = json!({"viewKey": key}).to_string();
    let a = parse(&store.open_view(source, &by_key));
    let b = parse(&store.open_view(source, &by_key));
    let (a_id, b_id) = (a["view"].as_u64().unwrap(), b["view"].as_u64().unwrap());
    assert!(a_id != b_id && ![first, second].contains(&a_id));
    assert_eq!(plain(a.clone()), plain(b.clone()));
    // The lowest holder going away does not stop the hit.
    assert!(store.close_view(first));
    assert_eq!(parse(&store.open_view(source, &by_key))["ok"], json!(true));
    // One client edits its copy: the other's answers and key, and the held view's, stay as they were.
    let before = store.view_run(b_id, r#"{"op":"scene"}"#);
    let edit = parse(&store.view_run(a_id, r#"{"op":"toggle","nodeId":"d1"}"#));
    assert_ne!(edit["viewKey"].as_str().unwrap(), key);
    assert_eq!(store.view_run(b_id, r#"{"op":"scene"}"#), before);
    assert_eq!(descriptor_of(&store, b_id).1, key);
    assert_eq!(descriptor_of(&store, second).1, key);
    assert_eq!(parse(&store.open_view(source, &by_key))["ok"], json!(true));
    // Fields that conflict with a key alone, or with a descriptor, are refused, not ignored.
    for extra in [
        json!({"limit": 5}),
        json!({"options": {"direction": "tb"}}),
        json!({"layout": "defer"}),
    ] {
        let mut request = json!({"viewKey": key});
        request
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        let answer = parse(&store.open_view(source, &request.to_string()));
        assert_eq!(answer["ok"], json!(false), "{answer}");
        let (descriptor, _) = descriptor_of(&store, second);
        let mut request = json!({"descriptor": descriptor});
        request
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        assert_eq!(
            parse(&store.open_view(source, &request.to_string()))["ok"],
            json!(false)
        );
    }
}

#[test]
fn numbers_in_a_descriptor_have_one_spelling() {
    let key =
        |text: &str| arqlet_runtime::views::view_key(&serde_json::from_str::<Value>(text).unwrap());
    assert_eq!(key(r#"{"x":10.0,"y":-0.0}"#), key(r#"{"y":0,"x":10}"#));
    assert_ne!(key(r#"{"x":10.5}"#), key(r#"{"x":10}"#));
}

/// A scene without the counters of the drawing (a rebuilt view counts again from its own first drawing).
fn drawn(store: &SharedViewStore, view: u64) -> Value {
    let mut answer = parse(&store.view_run(view, r#"{"op":"scene"}"#));
    for key in ["revision", "layoutVersion"] {
        answer["scene"].as_object_mut().map(|m| m.remove(key));
    }
    plain(answer)
}

#[test]
fn a_view_rebuilt_from_a_descriptor_after_a_catch_up_with_dropped_edits_answers_like_the_original()
{
    let g = json!({"nodes": [
        {"id": "c", "kind": "directory", "label": "C"},
        {"id": "x", "kind": "file", "label": "X", "parentId": "c"},
        {"id": "y", "kind": "file", "label": "Y", "parentId": "c"},
        {"id": "z", "kind": "file", "label": "Z"},
        {"id": "w", "kind": "file", "label": "W"}], "edges": [{"id": "e", "kind": "k", "source": "z", "target": "w"}]});
    let store = SharedViewStore::default();
    let source = open_named(&store, &g, "code");
    let (view, _) = open_view(&store, source, 10, None);
    for edit in [
        r#"{"op":"toggle","nodeId":"c"}"#,
        r#"{"op":"direction","direction":"tb"}"#,
    ] {
        assert_eq!(
            parse(&store.view_run(view, edit))["ok"],
            json!(true),
            "{edit}"
        );
    }
    store.source_run(
        source,
        &json!({"op": "patch", "patch": {"removeNodes": ["c", "x", "y"]}}).to_string(),
    );
    let caught = parse(&store.view_run(view, r#"{"op":"scene"}"#));
    assert_eq!(caught["caughtUp"]["skipped"], json!(1), "{caught}");
    let (descriptor, key) = descriptor_of(&store, view);
    assert!(descriptor["dropped"]
        .as_array()
        .is_some_and(|d| !d.is_empty()));
    assert_eq!(descriptor["sourceRevision"], json!(2));
    let rebuilt = parse(&store.open_view(
        source,
        &json!({"descriptor": descriptor, "viewKey": key}).to_string(),
    ));
    assert_eq!(rebuilt["ok"], json!(true), "{rebuilt}");
    let rebuilt = rebuilt["view"].as_u64().unwrap();
    assert_eq!(descriptor_of(&store, rebuilt), (descriptor, key));
    assert_eq!(drawn(&store, rebuilt), drawn(&store, view));
    for step in [
        json!({"op": "details", "nodeId": "z"}),
        json!({"op": "find", "query": "W"}),
        json!({"op": "neighbourhood", "nodeId": "z", "hops": 2}),
    ] {
        assert_eq!(
            plain(parse(&store.view_run(rebuilt, &step.to_string()))),
            plain(parse(&store.view_run(view, &step.to_string()))),
            "{step}"
        );
    }
}

/// `focus` and `depth` are fields of a lens descriptor only: a layered descriptor that carries one is refused with the
/// unknown-field error (#442 review), and changes nothing in the store.
#[test]
fn a_layered_descriptor_refuses_focus_and_depth() {
    let store = SharedViewStore::default();
    let source = open_source(&store, &graph(6, 20));
    let (view, _) = open_view(&store, source, 12, None);
    let d = parse(&store.view_run(view, &json!({"op": "descriptor"}).to_string()));
    let descriptor = d["descriptor"].clone();
    assert!(
        descriptor.get("focus").is_none() && descriptor.get("depth").is_none(),
        "{d}"
    );
    for (field, value) in [("focus", json!("f1")), ("depth", json!(1))] {
        let mut bad = descriptor.clone();
        bad[field] = value;
        let answer = parse(&store.open_view(source, &json!({"descriptor": bad}).to_string()));
        assert_eq!(answer["ok"], json!(false), "{answer}");
        assert_eq!(
            answer["error"],
            json!(format!("Unknown descriptor field `{field}`")),
            "{answer}"
        );
    }
    // The plain descriptor still opens.
    let (_, answer) = open_view(&store, source, 12, None);
    assert_eq!(answer["ok"], json!(true), "{answer}");
}
