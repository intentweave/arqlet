//! Acceptance of ADR 0054, step S1 (provisional): the `fold` operation on a chunked session, through `SharedSessionStore::run` (the
//! same requests a host sends). A fold publishes a new revision with an empty delta and changes no answer; it rebuilds only the
//! chunks behind the first tombstone; readers pinned to the previous revision answer from it; the answers of the writes recommend
//! a fold once the delta passes its share; and the engine does not fold on its own.
use arqlet_runtime::shared_sessions::{RevisionBudget, SharedSessionStore};
use serde_json::{json, Value};
use std::fmt::Write as _;

const NODES: usize = 5000;
const EDGES: usize = 8000;

/// A containment forest and edges between neighbours: 5 node chunks (1,024 each) and 4 edge chunks (2,048 each).
fn graph() -> Value {
    let mut nodes = Vec::new();
    for i in 0..NODES {
        let mut n = json!({"id": format!("n{i}"), "kind": format!("k{}", i % 5), "label": format!("node {i}")});
        if i % 10 != 0 {
            n["parentId"] = json!(format!("n{}", i - i % 10));
        }
        nodes.push(n);
    }
    nodes.push(json!({"id": "warm", "kind": "k0", "label": "warm"}));
    let mut edges = Vec::new();
    for e in 0..EDGES {
        let a = (e * 7) % NODES;
        let b = (a + 1 + e % 9) % NODES;
        edges.push(json!({"id": format!("e{e}"), "kind": "calls", "source": format!("n{a}"), "target": format!("n{b}")}));
    }
    json!({"nodes": nodes, "edges": edges})
}

fn run(store: &SharedSessionStore, id: u64, request: Value) -> Value {
    serde_json::from_str(&store.run(id, &request.to_string())).expect("an answer is JSON")
}

fn patch(store: &SharedSessionStore, id: u64, body: Value) -> Value {
    let a = run(
        store,
        id,
        json!({"op": "patch", "patch": body, "layout": "defer", "scene": false}),
    );
    assert_eq!(a["ok"], true, "{a}");
    a
}

/// A write that asks for the recommendations (`recommendations: true`; without it the answer carries none).
fn patch_asking(store: &SharedSessionStore, id: u64, body: Value) -> Value {
    let a = run(
        store,
        id,
        json!({"op": "patch", "patch": body, "layout": "defer", "scene": false, "recommendations": true}),
    );
    assert_eq!(a["ok"], true, "{a}");
    a
}

fn memory_asking(store: &SharedSessionStore, id: u64) -> Value {
    run(store, id, json!({"op": "memory", "recommendations": true}))
}

/// A session whose source is chunked (five deferred writes after the first layout start the chunks) and has seen writes of every
/// kind: adds, changes, and removals in the middle of the lists (tombstones).
fn chunked_with_writes(store: &SharedSessionStore) -> u64 {
    let id = store.open();
    let a = run(
        store,
        id,
        json!({"op": "import", "graph": graph(), "limit": 5000, "layout": "defer", "scene": false,
            "options": {"levelOfDetail": {"depth": 0}}}),
    );
    assert_eq!(a["ok"], true, "{a}");
    let a = run(store, id, json!({"op": "layout", "scene": false}));
    assert_eq!(a["ok"], true, "{a}");
    for t in 1..=4 {
        patch(
            store,
            id,
            json!({"changeNodes": [{"id": "warm", "label": format!("warm{t}")}]}),
        );
    }
    patch(
        store,
        id,
        json!({"changeNodes": [{"id": "warm", "label": "warm"}]}),
    );
    assert!(chunked(store, id), "the sixth deferred write is chunked");
    patch(
        store,
        id,
        json!({"nodes": [{"id": "x0", "kind": "k1", "label": "x0", "parentId": "n0"}, {"id": "x1", "kind": "k2", "label": "x1"}],
            "edges": [{"id": "xe0", "kind": "uses", "source": "x0", "target": "n7"}]}),
    );
    patch(
        store,
        id,
        json!({"changeNodes": [{"id": "n1501", "label": "changed"}, {"id": "n4500", "kind": "kx"}],
            "changeEdges": [{"id": "e100", "kind": "owns"}]}),
    );
    patch(
        store,
        id,
        json!({"removeNodes": ["n1503", "n2507", "n4001"], "removeEdges": ["e5", "e3000"]}),
    );
    id
}

fn chunked(store: &SharedSessionStore, id: u64) -> bool {
    run(store, id, json!({"op": "memory"}))["parts"]["fullGraph"].is_u64()
}

/// The reads of a host, each as `answer` with the numbers that differ between two sessions that hold the same graph left out.
fn reads(store: &SharedSessionStore, id: u64) -> Vec<Value> {
    fn strip(v: &mut Value) {
        match v {
            Value::Object(m) => {
                for k in [
                    "revision",
                    "viewRevision",
                    "layoutVersion",
                    "elapsedMs",
                    "timings",
                    "log",
                ] {
                    m.remove(k);
                }
                // A cursor names the revision it is bound to (`r2.REVISION.…`): the only part that differs.
                if let Some(Value::String(c)) = m.get_mut("next") {
                    let mut parts: Vec<&str> = c.splitn(3, '.').collect();
                    if parts.len() == 3 {
                        parts[1] = "0";
                        *c = parts.join(".");
                    }
                }
                m.values_mut().for_each(strip);
            }
            Value::Array(a) => a.iter_mut().for_each(strip),
            _ => {}
        }
    }
    let mut out = Vec::new();
    let mut ask = |request: Value| {
        let mut a = run(store, id, request.clone());
        assert_eq!(a["ok"], true, "{request}: {a}");
        strip(&mut a);
        out.push(a);
    };
    #[cfg(feature = "query")]
    {
        ask(json!({"op": "query", "query": "MATCH (n) RETURN count(n) AS n"}));
        ask(
            json!({"op": "query", "query": "MATCH (n) RETURN n.id, n.kind, n.label ORDER BY n.id"}),
        );
        ask(
            json!({"op": "query", "query": "MATCH (a)-[e]->(b) RETURN e.id, e.kind, a.id, b.id ORDER BY e.id"}),
        );
    }
    ask(json!({"op": "find", "query": "node 15"}));
    ask(json!({"op": "find", "query": "changed"}));
    ask(json!({"op": "neighbourhood", "nodeId": "n7", "hops": 2}));
    ask(json!({"op": "neighbourhood", "nodeId": "x0", "hops": 1}));
    ask(json!({"op": "details", "nodeId": "n1501"}));
    ask(json!({"op": "details", "nodeId": "n4500"}));
    ask(json!({"op": "digest"}));
    ask(json!({"op": "content"}));
    // Every page of the rows, and the rows that differ from the rows of the graph as it was imported.
    let mut cursor = Value::Null;
    loop {
        let mut request = json!({"op": "exportRows", "limit": 3000});
        if !cursor.is_null() {
            request["cursor"] = cursor.clone();
        }
        let mut a = run(store, id, request);
        assert_eq!(a["ok"], true, "{a}");
        cursor = a["next"].clone();
        strip(&mut a);
        out.push(a);
        if cursor.is_null() {
            break;
        }
    }
    out
}

/// The rows (`kind`, `id`, `hash`) of the graph of `graph()`, as the base a host holds from before the writes.
fn imported_rows() -> Value {
    let store = SharedSessionStore::with_limit(None);
    let id = store.open();
    let a = run(
        &store,
        id,
        json!({"op": "import", "graph": graph(), "limit": 5000, "layout": "defer", "scene": false,
            "options": {"levelOfDetail": {"depth": 0}}}),
    );
    assert_eq!(a["ok"], true, "{a}");
    let mut rows = Vec::new();
    let mut cursor = Value::Null;
    loop {
        let mut request = json!({"op": "exportRows", "limit": 4000});
        if !cursor.is_null() {
            request["cursor"] = cursor.clone();
        }
        let a = run(&store, id, request);
        for r in a["rows"].as_array().unwrap() {
            rows.push(json!({"kind": r["kind"], "id": r["id"], "hash": r["hash"]}));
        }
        cursor = a["next"].clone();
        if cursor.is_null() {
            break;
        }
    }
    json!({"hashVersion": 1, "rows": rows})
}

#[test]
fn a_fold_publishes_a_revision_with_an_empty_delta_and_changes_no_answer() {
    fold_changes_no_answer(false);
}

#[test]
fn a_compaction_publishes_a_revision_without_tombstones_and_changes_no_answer() {
    fold_changes_no_answer(true);
}

fn fold_changes_no_answer(compact: bool) {
    let store = SharedSessionStore::with_limit(None);
    let (folded, plain) = (chunked_with_writes(&store), chunked_with_writes(&store));
    let before = memory_asking(&store, folded);
    let delta = before["fold"]["delta"].as_u64().unwrap();
    assert!(
        delta >= 12,
        "the writes since the chunks were made: {before}"
    );
    // A read that leaves the source chunked, and the revision it is at.
    #[cfg(feature = "query")]
    let first = run(
        &store,
        folded,
        json!({"op": "query", "query": "MATCH (n) RETURN n.id ORDER BY n.id"}),
    );
    assert!(chunked(&store, folded));
    // (An empty patch says the revision; it goes into the change log, so it is made on both sessions.)
    let empty = json!({"op": "patch", "patch": {}, "layout": "defer", "scene": false});
    run(&store, plain, empty.clone());
    let revision = run(&store, folded, empty)["revision"].as_u64().unwrap();
    let a = run(
        &store,
        folded,
        json!({"op": "fold", "compact": compact, "expectedRevision": revision}),
    );
    assert_eq!(a["ok"], true, "{a}");
    assert_eq!(a["folded"], true, "{a}");
    assert_eq!(
        a["revision"].as_u64(),
        Some(revision + 1),
        "the revision number advances"
    );
    assert_eq!(a["fold"]["delta"], delta);
    // The 3 nodes and 5 edges named, and the edges that went with the nodes: tombstones. A fold keeps them (positions stay);
    // a compaction removes them.
    let tombstones = a["fold"]["tombstones"].as_u64().unwrap()
        + a["fold"]["tombstonesRemoved"].as_u64().unwrap();
    assert!(tombstones >= 5 + 3, "{}", a["fold"]);
    assert_eq!(a["fold"]["compacted"], compact);
    if compact {
        assert_eq!(a["fold"]["tombstones"], 0);
    } else {
        assert_eq!(a["fold"]["tombstonesRemoved"], 0);
        assert_eq!(a["fold"]["nodeChunksKept"], a["fold"]["nodeChunks"]);
        assert_eq!(a["fold"]["edgeChunksKept"], a["fold"]["edgeChunks"]);
    }
    // The delta is empty, the source is still chunked, a second fold has nothing to do.
    let after = memory_asking(&store, folded);
    assert_eq!(after["fold"]["delta"], 0, "{after}");
    assert_eq!(after["fold"]["recommended"], false);
    assert!(chunked(&store, folded));
    let again = run(&store, folded, json!({"op": "fold", "compact": compact}));
    assert_eq!(again["folded"], false, "{again}");
    assert_eq!(again["reason"], "emptyDelta");
    assert_eq!(
        again["revision"].as_u64(),
        Some(revision + 1),
        "nothing is published"
    );
    // A stale expected revision is refused as a patch is.
    let stale = run(
        &store,
        folded,
        json!({"op": "fold", "expectedRevision": revision}),
    );
    assert_eq!(stale["ok"], false, "{stale}");
    #[cfg(feature = "query")]
    {
        let second = run(
            &store,
            folded,
            json!({"op": "query", "query": "MATCH (n) RETURN n.id ORDER BY n.id"}),
        );
        assert_eq!(
            first["rows"], second["rows"],
            "the query answers the same before and after"
        );
    }
    // Every read answers byte for byte as it does on the session that never folded; the digest is the content's.
    let (a, b) = (reads(&store, folded), reads(&store, plain));
    assert_eq!(a.len(), b.len());
    for (i, (x, y)) in a.iter().zip(&b).enumerate() {
        assert_eq!(x.to_string(), y.to_string(), "read {i}");
    }
    // The rows that differ from the rows of the imported graph (diffRows against an earlier state): the same on both.
    let base = imported_rows();
    let da = run(
        &store,
        folded,
        json!({"op": "diffRows", "base": base, "limit": 10000}),
    );
    let db = run(
        &store,
        plain,
        json!({"op": "diffRows", "base": base, "limit": 10000}),
    );
    assert_eq!(da["ok"], true, "{da}");
    assert_eq!(
        (&da["added"], &da["changed"], &da["removed"]),
        (&db["added"], &db["changed"], &db["removed"])
    );
    assert_eq!(da["rows"], db["rows"]);
    // `export` as a snapshot: the same but for the revision (and the layout version, which only a layout makes).
    let (mut ea, mut eb) = (
        run(&store, folded, json!({"op": "export"})),
        run(&store, plain, json!({"op": "export"})),
    );
    for e in [&mut ea, &mut eb] {
        e["snapshot"]["revision"] = json!(0);
        if let Some(o) = e["snapshot"].as_object_mut() {
            o.remove("layoutVersion");
        }
    }
    assert_eq!(ea.to_string(), eb.to_string());
}

#[test]
fn a_fold_keeps_every_chunk_and_the_tombstones_after_spread_removals() {
    let store = SharedSessionStore::with_limit(None);
    let id = chunked_with_writes(&store);
    // Removals spread over the lists (leaves and edges), the writes of a stretch: positions are stable, so the fold rebuilds no chunk.
    let leaves: Vec<String> = (0..200)
        .map(|k| format!("n{}", (k * 7919 % 500) * 10 + 1 + k % 9))
        .collect();
    let mut leaves = leaves;
    leaves.sort();
    leaves.dedup();
    patch(
        &store,
        id,
        json!({"removeNodes": leaves, "removeEdges": ["e17", "e4000", "e7900"]}),
    );
    let before = memory_asking(&store, id)["fold"].clone();
    let a = run(&store, id, json!({"op": "fold"}));
    assert_eq!(a["folded"], true, "{a}");
    let f = &a["fold"];
    assert_eq!(f["compacted"], false);
    assert_eq!(f["tombstonesRemoved"], 0);
    assert_eq!(f["tombstones"], before["tombstones"], "the tombstones stay");
    assert_eq!(f["nodeChunksKept"], f["nodeChunks"], "{f}");
    assert_eq!(f["edgeChunksKept"], f["edgeChunks"], "{f}");
    assert!(f["nodeChunksTouched"].as_u64().unwrap() >= 1, "{f}");
    assert!(
        f["nodeChunksTouched"].as_u64().unwrap() < f["nodeChunks"].as_u64().unwrap() + 1,
        "{f}"
    );
    // A second stretch of writes: only the chunks it touches are counted.
    patch(
        &store,
        id,
        json!({"changeNodes": [{"id": "n2000", "label": "c"}]}),
    );
    let a = run(&store, id, json!({"op": "fold"}));
    assert_eq!(a["fold"]["nodeChunksTouched"], 1, "{}", a["fold"]);
    assert_eq!(a["fold"]["edgeChunksTouched"], 0);
    assert_eq!(a["fold"]["nodeChunksKept"], a["fold"]["nodeChunks"]);
    // The compaction removes them and rebuilds what lies behind the first (here: all but the front).
    let c = run(&store, id, json!({"op": "fold", "compact": true}));
    assert_eq!(c["folded"], true, "{c}");
    assert_eq!(c["fold"]["tombstones"], 0);
    assert_eq!(c["fold"]["tombstonesRemoved"], before["tombstones"]);
    assert!(
        c["fold"]["nodeChunksKept"].as_u64().unwrap() < c["fold"]["nodeChunks"].as_u64().unwrap(),
        "{}",
        c["fold"]
    );
}

#[test]
fn a_compaction_rebuilds_only_the_chunks_behind_the_first_tombstone() {
    let store = SharedSessionStore::with_limit(None);
    let id = store.open();
    run(
        &store,
        id,
        json!({"op": "import", "graph": graph(), "limit": 5000, "layout": "defer", "scene": false,
            "options": {"levelOfDetail": {"depth": 0}}}),
    );
    run(&store, id, json!({"op": "layout", "scene": false}));
    for t in 1..=5 {
        patch(
            &store,
            id,
            json!({"changeNodes": [{"id": "warm", "label": format!("w{t}")}]}),
        );
    }
    // A node with no edge, added at the end of the list, and removed with an edge late in the list (e7900 is in chunk 3 of 4): the
    // chunks in front of them keep their `Arc`.
    patch(
        &store,
        id,
        json!({"nodes": [{"id": "late", "kind": "k1", "label": "late"}]}),
    );
    patch(
        &store,
        id,
        json!({"removeNodes": ["late"], "removeEdges": ["e7900"]}),
    );
    let a = run(&store, id, json!({"op": "fold", "compact": true}));
    assert_eq!(a["folded"], true, "{a}");
    let f = &a["fold"];
    assert_eq!(f["tombstonesRemoved"], 2, "the node and the edge named");
    assert_eq!(f["nodeChunks"], 5);
    assert_eq!(f["nodeChunksKept"], 4, "{f}");
    assert_eq!(f["edgeChunks"], 4);
    assert_eq!(f["edgeChunksKept"], 3, "{f}");
    // A removal at the front moves every entry behind it: all chunks from the first are rebuilt.
    patch(
        &store,
        id,
        json!({"removeNodes": ["n1"], "removeEdges": []}),
    );
    let a = run(&store, id, json!({"op": "fold", "compact": true}));
    assert_eq!(a["fold"]["nodeChunksKept"], 0, "{a}");
}

#[test]
fn a_reader_pinned_to_the_previous_revision_keeps_answering_from_it() {
    let store = SharedSessionStore::with_limit(None);
    store.set_revision_budget(RevisionBudget {
        count: 4,
        bytes: usize::MAX,
    });
    // The twin has the same writes and answers what the pinned read must answer; the reads leave a session flat, so none is made on
    // the session that is folded before the fold.
    let (id, twin) = (chunked_with_writes(&store), chunked_with_writes(&store));
    let ask = json!({"op": "exportRows", "limit": 10});
    let request = ask.to_string();
    let serial = run(&store, twin, ask.clone());
    let pinned = store.pin_read(id, &request).expect("a read is pinned");
    let at = pinned.revision();
    assert!(chunked(&store, id));
    let a = run(&store, id, json!({"op": "fold"}));
    assert_eq!(
        a["folded"], true,
        "the fold of a session with a reader pinned: {}",
        a["reason"]
    );
    assert_eq!(a["revision"].as_u64(), Some(at + 1));
    // The fold published beside the reader: the pinned read answers as it did at its revision, the next one at the new one.
    let answer: Value = serde_json::from_str(&store.run_at(id, &pinned, &request)).unwrap();
    assert_eq!(answer["ok"], true, "{}", answer["error"]);
    assert_eq!(answer["revision"].as_u64(), Some(at));
    assert_eq!(answer["rows"], serial["rows"]);
    // A read that names the earlier revision by number is answered from it while the budget keeps it, and the new revision has the
    // same rows (a fold changes no row).
    let old = run(
        &store,
        id,
        json!({"op": "exportRows", "limit": 10, "expectedRevision": at}),
    );
    assert_eq!(old["ok"], true, "{}", old["error"]);
    assert_eq!(old["revision"].as_u64(), Some(at));
    assert_eq!(old["rows"], serial["rows"]);
    let new = run(&store, id, json!({"op": "exportRows", "limit": 10}));
    assert_eq!(new["revision"].as_u64(), Some(at + 1));
    assert_eq!(new["rows"], serial["rows"]);
}

#[test]
fn the_answers_of_the_writes_recommend_a_fold_once_the_delta_passes_its_share() {
    let store = SharedSessionStore::with_limit(None);
    let id = chunked_with_writes(&store);
    let share = arqlet_runtime::engine_session::FOLD_RECOMMEND_PER_MILLE;
    let mut first = None;
    for next in 0..200 {
        let nodes: Vec<Value> = (0..50)
            .map(|i| json!({"id": format!("a{next}_{i}"), "kind": "k1", "label": "a", "parentId": "n0"}))
            .collect();
        let a = patch_asking(&store, id, json!({"nodes": nodes}));
        let m = memory_asking(&store, id)["fold"].clone();
        let (delta, base) = (m["delta"].as_u64().unwrap(), m["base"].as_u64().unwrap());
        let due = delta * 1000 >= base * share;
        assert_eq!(
            a.get("foldRecommended").is_some(),
            due,
            "delta {delta} of {base}"
        );
        assert_eq!(m["recommended"], due);
        if due {
            first = Some((delta, base));
            break;
        }
    }
    assert!(first.is_some(), "the recommendation comes");
    // The engine does not fold on its own: a further write leaves the delta where it was and the recommendation stands; a fold
    // clears it.
    let a = patch_asking(
        &store,
        id,
        json!({"changeNodes": [{"id": "n9", "label": "z"}]}),
    );
    assert_eq!(a["foldRecommended"], true);
    assert_eq!(
        memory_asking(&store, id)["fold"]["delta"].as_u64(),
        Some(first.unwrap().0 + 1)
    );
    let f = run(&store, id, json!({"op": "fold"}));
    assert_eq!(f["folded"], true);
    let a = patch_asking(
        &store,
        id,
        json!({"changeNodes": [{"id": "n9", "label": "y"}]}),
    );
    assert!(a.get("foldRecommended").is_none(), "{}", a["revision"]);
}

#[test]
fn a_session_that_is_not_chunked_is_not_folded() {
    let store = SharedSessionStore::with_limit(None);
    let id = store.open();
    let none = run(&store, id, json!({"op": "fold"}));
    assert_eq!(none["ok"], false, "{none}");
    run(
        &store,
        id,
        json!({"op": "import", "graph": graph(), "limit": 5000, "layout": "defer", "scene": false,
            "options": {"levelOfDetail": {"depth": 0}}}),
    );
    let a = run(&store, id, json!({"op": "fold"}));
    assert_eq!(a["ok"], true, "{a}");
    assert_eq!(a["folded"], false);
    assert_eq!(a["reason"], "notChunked");
    let mut text = String::new();
    write!(text, "{a}").unwrap();
    assert!(!text.contains("foldRecommended"));
}

#[test]
fn the_answers_of_the_writes_recommend_a_compaction_once_the_tombstones_pass_their_share() {
    let store = SharedSessionStore::with_limit(None);
    let id = chunked_with_writes(&store);
    let share = arqlet_runtime::engine_session::COMPACT_RECOMMEND_PER_MILLE;
    let mut next = 0usize;
    let mut seen = false;
    for _ in 0..100 {
        let leaves: Vec<String> = (0..50)
            .map(|k| format!("n{}", (next + k) * 10 + 1 + k % 9))
            .collect();
        next += 50;
        if next * 10 > NODES {
            break;
        }
        let a = patch_asking(&store, id, json!({"removeNodes": leaves}));
        let m = memory_asking(&store, id)["fold"].clone();
        let (dead, positions) = (
            m["tombstones"].as_u64().unwrap(),
            m["positions"].as_u64().unwrap(),
        );
        let due = dead * 1000 >= positions * share;
        assert_eq!(
            a.get("compactRecommended").is_some(),
            due,
            "{dead} tombstones of {positions}"
        );
        assert_eq!(m["compactRecommended"], due);
        if due {
            seen = true;
            // A fold keeps the tombstones, so it does not clear the recommendation; a compaction does. The engine does neither itself.
            run(&store, id, json!({"op": "fold"}));
            let a = patch_asking(
                &store,
                id,
                json!({"changeNodes": [{"id": "n9", "label": "z"}]}),
            );
            assert_eq!(a["compactRecommended"], true);
            run(&store, id, json!({"op": "fold", "compact": true}));
            let a = patch_asking(
                &store,
                id,
                json!({"changeNodes": [{"id": "n9", "label": "y"}]}),
            );
            assert!(a.get("compactRecommended").is_none());
            break;
        }
    }
    assert!(seen, "the recommendation comes");
}

#[test]
fn the_default_answers_carry_no_recommendation_and_memory_no_fold() {
    let store = SharedSessionStore::with_limit(None);
    let id = chunked_with_writes(&store);
    // Enough writes to pass both shares, and the removals spread over the lists.
    for next in 0..40 {
        let nodes: Vec<Value> = (0..50)
            .map(|i| json!({"id": format!("b{next}_{i}"), "kind": "k1", "label": "a", "parentId": "n0"}))
            .collect();
        let a = patch(&store, id, json!({"nodes": nodes}));
        assert!(a.get("foldRecommended").is_none(), "{a}");
        assert!(a.get("compactRecommended").is_none(), "{a}");
    }
    let leaves: Vec<String> = (0..300)
        .map(|k| format!("n{}", k * 10 + 1 + k % 9))
        .collect();
    let a = patch(&store, id, json!({"removeNodes": leaves}));
    assert!(a.get("compactRecommended").is_none(), "{a}");
    assert!(run(&store, id, json!({"op": "memory"}))
        .get("fold")
        .is_none());
    // The same session, asked, does recommend.
    let m = memory_asking(&store, id);
    assert_eq!(m["fold"]["recommended"], true, "{m}");
    let a = patch_asking(
        &store,
        id,
        json!({"changeNodes": [{"id": "n9", "label": "z"}]}),
    );
    assert_eq!(a["foldRecommended"], true);
}

#[test]
fn a_cursor_made_before_a_fold_is_refused_as_stale_once_its_revision_is_not_kept() {
    let store = SharedSessionStore::with_limit(None);
    let id = chunked_with_writes(&store);
    let a = run(&store, id, json!({"op": "exportRows", "limit": 5}));
    assert_eq!(a["ok"], true, "{a}");
    let cursor = a["next"].clone();
    assert!(cursor.is_string(), "{a}");
    let f = run(&store, id, json!({"op": "fold"}));
    assert_eq!(f["folded"], true, "{f}");
    let b = run(
        &store,
        id,
        json!({"op": "exportRows", "limit": 5, "cursor": cursor}),
    );
    assert_eq!(b["ok"], false, "{b}");
    assert!(
        b["error"].as_str().unwrap().starts_with("Stale cursor"),
        "{b}"
    );
    // A walk begun after the fold goes through.
    let c = run(&store, id, json!({"op": "exportRows", "limit": 5}));
    assert_eq!(c["ok"], true, "{c}");
}
