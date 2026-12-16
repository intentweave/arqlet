//! Acceptance of ADR 0054, step S2 (provisional), first slice: writes by index (`changeNodes`, `changeEdges`, moves, `removeEdges`,
//! `removeNodes`) with `layout: "now"`, through `SharedSessionStore::run`, the requests a host sends.
//!
//! The expected answers come from outside the `now` path: a twin session that took the same writes with `layout: "defer"` (the
//! chunked write path of ADR 0053), and a fresh import of the graph the `now` session ends with. Pinned readers (S0) answer from
//! their revision while `now` writes publish beside them, a reader never sees half a write, and a refused write leaves the
//! session as it was.
use arqlet_runtime::shared_sessions::{RevisionBudget, SharedSessionStore};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};

fn graph() -> Value {
    let mut nodes = vec![
        json!({"id": "a", "kind": "dir", "label": "a"}),
        json!({"id": "b", "kind": "dir", "label": "b"}),
    ];
    let mut edges = Vec::new();
    for i in 0..40 {
        let parent = if i % 2 == 0 { "a" } else { "b" };
        nodes.push(json!({"id": format!("n{i}"), "kind": "fn", "label": format!("n{i}"), "parentId": parent}));
        if i > 0 {
            edges.push(json!({"id": format!("e{i}"), "kind": "calls", "source": format!("n{}", i - 1), "target": format!("n{i}")}));
        }
    }
    edges.push(json!({"id": "back", "kind": "calls", "source": "n39", "target": "n0"}));
    edges.push(json!({"id": "loop", "kind": "calls", "source": "n3", "target": "n3"}));
    edges.push(json!({"id": "par", "kind": "calls", "source": "n3", "target": "n4"}));
    json!({"nodes": nodes, "edges": edges})
}

/// Writes by index and the adds that make a stream: a rename, a kind change, a move, an edge change (kind, weight, ends), removed
/// edges, a removed subtree, a self-loop and a parallel edge.
fn writes() -> Vec<Value> {
    vec![
        json!({"changeNodes": [{"id": "n7", "label": "renamed"}, {"id": "n8", "kind": "method"}]}),
        json!({"changeEdges": [{"id": "e10", "weight": 5}, {"id": "e11", "kind": "owns"}]}),
        json!({"nodes": [{"id": "x1", "kind": "fn", "label": "x1", "parentId": "a"}, {"id": "x2", "kind": "fn", "label": "x2", "parentId": "x1"}],
               "edges": [{"id": "ex1", "kind": "calls", "source": "x1", "target": "n5"}, {"id": "ex2", "kind": "calls", "source": "x2", "target": "x2"},
                         {"id": "ex3", "kind": "calls", "source": "x1", "target": "n5"}]}),
        json!({"changeNodes": [{"id": "n9", "parentId": "b"}, {"id": "n10", "parentId": "x1"}]}),
        json!({"changeEdges": [{"id": "e20", "source": "n1", "target": "n30"}]}),
        json!({"removeEdges": ["e25", "ex1"]}),
        json!({"removeNodes": ["x1"], "nodes": [{"id": "x3", "kind": "fn", "label": "x3"}]}),
        json!({"changeNodes": [{"id": "n12", "label": "again", "kind": "k"}], "removeEdges": ["par"]}),
        json!({"removeNodes": ["n14", "n15"]}),
    ]
}

fn run(store: &SharedSessionStore, id: u64, request: Value) -> Value {
    serde_json::from_str(&store.run(id, &request.to_string())).expect("an answer is JSON")
}

fn import(store: &SharedSessionStore, options: &Value, graph: Value) -> u64 {
    let id = store.open();
    let a = run(
        store,
        id,
        json!({"op": "import", "graph": graph, "limit": 1000, "options": options, "layout": "now", "scene": false}),
    );
    assert_eq!(a["ok"], true, "{a}");
    id
}

fn write(store: &SharedSessionStore, id: u64, patch: &Value, layout: &str) -> Value {
    run(
        store,
        id,
        json!({"op": "patch", "patch": patch, "layout": layout, "scene": false}),
    )
}

/// Every page of the rows (kind, id, hash) and the digest: what two sessions that hold the same graph answer alike.
fn content(store: &SharedSessionStore, id: u64) -> Value {
    let mut rows = Vec::new();
    let mut cursor = Value::Null;
    loop {
        let mut request = json!({"op": "exportRows", "limit": 50});
        if !cursor.is_null() {
            request["cursor"] = cursor.clone();
        }
        let a = run(store, id, request);
        assert_eq!(a["ok"], true, "{a}");
        rows.extend(a["rows"].as_array().unwrap().iter().cloned());
        cursor = a["next"].clone();
        if cursor.is_null() {
            break;
        }
    }
    let digest = run(store, id, json!({"op": "digest"}));
    json!({"rows": rows, "digest": digest["digest"]})
}

/// The source graph of an export, without the communities of the view.
fn source_graph(store: &SharedSessionStore, id: u64) -> Value {
    let exported = run(store, id, json!({"op": "export"}));
    let snapshot = &exported["snapshot"];
    let mut graph = if snapshot["sourceGraph"].is_null() {
        snapshot["graph"].clone()
    } else {
        snapshot["sourceGraph"].clone()
    };
    for key in ["nodes", "edges"] {
        if let Some(list) = graph[key].as_array_mut() {
            list.retain(|n| n["kind"] != "community");
        }
    }
    graph
}

#[test]
fn now_writes_by_index_answer_as_a_twin_that_deferred_them_and_as_a_fresh_import() {
    for options in [json!({}), json!({"communities": 8})] {
        let store = SharedSessionStore::with_limit(None);
        let (now, twin) = (
            import(&store, &options, graph()),
            import(&store, &options, graph()),
        );
        for (k, patch) in writes().iter().enumerate() {
            let a = write(&store, now, patch, "now");
            assert_eq!(a["ok"], true, "write {k}, options {options}: {a}");
            let b = write(&store, twin, patch, "defer");
            assert_eq!(b["ok"], true, "twin write {k}: {b}");
            assert_eq!(a["revision"], b["revision"], "write {k}: the revision");
            assert_eq!(
                content(&store, now),
                content(&store, twin),
                "write {k}, options {options}: the rows and the digest"
            );
        }
        assert_eq!(
            source_graph(&store, now),
            source_graph(&store, twin),
            "options {options}: the exported graph"
        );
        // A fresh import of the graph the `now` session ends with holds the same rows.
        let fresh = import(&store, &options, source_graph(&store, now));
        assert_eq!(
            content(&store, now)["rows"],
            content(&store, fresh)["rows"],
            "options {options}: the rows of a fresh import"
        );
    }
}

/// Pinned readers (S0) answer from their revision, byte for byte what a serial read at that revision answers, while `now` writes of
/// every kind publish beside them; the writes are not lost.
#[test]
fn pinned_readers_are_unaffected_by_now_writes_and_the_writes_are_not_lost() {
    let store = SharedSessionStore::with_limit(None);
    store.set_revision_budget(RevisionBudget {
        count: 64,
        bytes: usize::MAX,
    });
    let options = json!({});
    let (id, twin) = (
        import(&store, &options, graph()),
        import(&store, &options, graph()),
    );
    let ask = json!({"op": "exportRows", "limit": 1000});
    let request = ask.to_string();
    let serial = run(&store, twin, ask.clone());
    let pinned = store.pin_read(id, &request).expect("a read is pinned");
    let at = pinned.revision();
    let done = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let readers: Vec<_> = (0..4)
            .map(|_| {
                let (store, pinned, request, serial, done) =
                    (&store, &pinned, &request, &serial, &done);
                scope.spawn(move || {
                    while !done.load(Ordering::Acquire) {
                        let a: Value =
                            serde_json::from_str(&store.run_at(id, pinned, request)).unwrap();
                        assert_eq!(a["ok"], true, "{a}");
                        assert_eq!(a["revision"].as_u64(), Some(at));
                        assert_eq!(a["rows"], serial["rows"]);
                    }
                })
            })
            .collect();
        for (k, patch) in writes().iter().enumerate() {
            let a = write(&store, id, patch, "now");
            assert_eq!(a["ok"], true, "write {k}: {a}");
            assert_eq!(a["revision"].as_u64(), Some(at + 1 + k as u64));
        }
        done.store(true, Ordering::Release);
        for r in readers {
            r.join().unwrap();
        }
    });
    // The revision the readers held is still answered from by number, and the session holds every write.
    let old = run(
        &store,
        id,
        json!({"op": "exportRows", "limit": 1000, "expectedRevision": at}),
    );
    assert_eq!(old["revision"].as_u64(), Some(at));
    assert_eq!(old["rows"], serial["rows"]);
    for patch in writes() {
        assert_eq!(write(&store, twin, &patch, "defer")["ok"], true);
    }
    assert_eq!(content(&store, id), content(&store, twin));
}

fn label_of(export: &Value, id: &str) -> Value {
    let snapshot = &export["snapshot"];
    let graph = if snapshot["sourceGraph"].is_null() {
        &snapshot["graph"]
    } else {
        &snapshot["sourceGraph"]
    };
    graph["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["id"] == id)
        .map(|n| n["label"].clone())
        .expect("the node is in the export")
}

/// A reader that does not pin reads the revision published when its request started: a write that gives two nodes the same label
/// is seen whole or not at all (one export holds equal labels).
#[test]
fn a_now_write_is_never_seen_half_applied() {
    let store = SharedSessionStore::with_limit(None);
    let id = import(&store, &json!({}), graph());
    let done = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let readers: Vec<_> = (0..3)
            .map(|_| {
                let (store, done) = (&store, &done);
                scope.spawn(move || {
                    let mut reads = 0;
                    while !done.load(Ordering::Acquire) {
                        let a = run(store, id, json!({"op": "export"}));
                        assert_eq!(a["ok"], true, "{a}");
                        let (x, y) = (label_of(&a, "n20"), label_of(&a, "n21"));
                        // Before the first write the labels are the ids; after it they are equal.
                        assert!(x == y || (x == "n20" && y == "n21"), "{x} {y}");
                        reads += 1;
                    }
                    reads
                })
            })
            .collect();
        for k in 0..30 {
            let label = format!("v{k}");
            let a = write(
                &store,
                id,
                &json!({"changeNodes": [{"id": "n20", "label": label}, {"id": "n21", "label": label}]}),
                "now",
            );
            assert_eq!(a["ok"], true, "{a}");
        }
        done.store(true, Ordering::Release);
        for r in readers {
            r.join().unwrap();
        }
    });
    let a = run(&store, id, json!({"op": "export"}));
    assert_eq!(label_of(&a, "n20"), "v29");
    assert_eq!(label_of(&a, "n21"), "v29");
}

/// Refusals by name: the whole path's messages, and the session as it was (revision and content) after each.
#[test]
fn refused_now_writes_are_named_and_leave_the_session_unchanged() {
    for options in [json!({}), json!({"communities": 8})] {
        let store = SharedSessionStore::with_limit(None);
        let id = import(&store, &options, graph());
        let cases: Vec<(Value, &str)> = vec![
            (
                json!({"changeNodes": [{"id": "nope", "label": "x"}]}),
                "Unknown node: nope",
            ),
            (
                json!({"changeNodes": [{"id": "n1", "label": "x"}, {"id": "n1", "kind": "y"}]}),
                "Duplicate node change: n1",
            ),
            (
                json!({"changeNodes": [{"id": "n1", "label": "x"}], "removeNodes": ["n1"]}),
                "Change of a removed node: n1",
            ),
            (
                json!({"changeEdges": [{"id": "nope", "kind": "x"}]}),
                "Unknown edge: nope",
            ),
            (
                json!({"changeEdges": [{"id": "e3", "weight": 0}]}),
                "Edge weight must be at least 1: e3",
            ),
            (
                json!({"changeEdges": [{"id": "e3", "kind": "x"}], "removeEdges": ["e3"]}),
                "Change of a removed edge: e3",
            ),
            (json!({"removeEdges": ["nope"]}), "Unknown edge"),
            (json!({"removeNodes": ["nope"]}), "Unknown node: nope"),
        ];
        let before = content(&store, id);
        let revision = run(&store, id, json!({"op": "digest"}))["revision"].clone();
        for (patch, message) in cases {
            let a = write(&store, id, &patch, "now");
            assert_eq!(a["ok"], false, "{patch}: {a}");
            let error = a["error"].as_str().unwrap_or_default();
            assert!(
                error.contains(message),
                "{patch}: wanted {message:?}, got {error:?}"
            );
            assert_eq!(content(&store, id), before, "{patch}: the content");
            assert_eq!(
                run(&store, id, json!({"op": "digest"}))["revision"],
                revision,
                "{patch}: the revision"
            );
        }
        // A stale expected revision is refused as well, and a valid write goes through after the refusals.
        let stale = run(
            &store,
            id,
            json!({"op": "patch", "patch": {"changeNodes": [{"id": "n1", "label": "x"}]}, "layout": "now",
                   "scene": false, "expectedRevision": 99}),
        );
        assert_eq!(stale["ok"], false, "{stale}");
        let ok = write(
            &store,
            id,
            &json!({"changeNodes": [{"id": "n1", "label": "fine"}]}),
            "now",
        );
        assert_eq!(ok["ok"], true, "{ok}");
        assert_ne!(content(&store, id), before);
    }
}
