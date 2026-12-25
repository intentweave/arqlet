//! Tests of deferred writes in place on the unbounded path (#528, provisional): a `layout: "defer"` write to a session whose view has
//! communities edits the snapshot's source graph and structure where they stand (`fast::Detached`) instead of copying them and
//! building the structure again (`incremental::apply`). The twin is the same session with the path switched off
//! (`engine_session::disable_in_place_defer_for_tests`): the copying path. Both give, request by request, the same answers (a refusal
//! included), and after the next layout the same snapshot, scene, rows and content.
use super::fast::{DERIVED_TABLES, TAKEN};
use super::incremental;
use crate::engine_session::{
    disable_chunks_for_tests, disable_in_place_defer_for_tests, EngineSession,
};
use serde_json::{json, Value};

/// 12 packages of 2 directories of 2 files of 6 symbols, edges mostly in a file; with `communities` 20 only the top level is divided.
fn graph() -> Value {
    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    let mut leaves = Vec::new();
    for p in 0..12 {
        nodes.push(json!({"id": format!("p{p}"), "kind": "package", "label": format!("p{p}")}));
        for d in 0..2 {
            let did = format!("p{p}d{d}");
            nodes
                .push(json!({"id": did, "kind": "dir", "label": did, "parentId": format!("p{p}")}));
            for f in 0..2 {
                let fid = format!("{did}f{f}");
                nodes.push(json!({"id": fid, "kind": "file", "label": fid, "parentId": did}));
                for s in 0..6 {
                    let sid = format!("{fid}s{s}");
                    nodes.push(json!({"id": sid, "kind": "fn", "label": sid, "parentId": fid}));
                    leaves.push(sid);
                }
            }
        }
    }
    let mut state = 7u64;
    let mut next = |bound: usize| {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((state >> 33) as usize) % bound
    };
    for i in 0..leaves.len() * 3 / 2 {
        let a = next(leaves.len());
        let b = if next(100) < 80 {
            a / 6 * 6 + next(6)
        } else {
            next(leaves.len())
        };
        edges.push(json!({"id": format!("e{i}"), "kind": "calls", "source": leaves[a], "target": leaves[b]}));
    }
    // An edge without a target (unresolved).
    edges.push(json!({"id": "eu", "kind": "calls", "source": leaves[0]}));
    json!({"nodes": nodes, "edges": edges})
}

fn session() -> EngineSession {
    session_with(20)
}

thread_local! {
    /// Tests (#528): the sessions of this thread are imported so that import keeps the table of the edge ids (`kept_table`).
    static KEPT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Runs a test body with sessions whose import keeps the table of its edge ids for the patch cache (`expectWrites: true`; without
/// it import drops the table): no unresolved edge in the
/// graph (it would be dropped, and the table with it) and a view limit below the node count (372), so that the import selects by
/// what the first view shows, which keeps every node (the first view is the 36 containers at depth 1).
fn with_kept_table(body: impl FnOnce()) {
    KEPT.with(|k| k.set(true));
    body();
    KEPT.with(|k| k.set(false));
}

fn session_with(communities: usize) -> EngineSession {
    let mut s = EngineSession::new();
    let kept = KEPT.with(std::cell::Cell::get);
    let mut graph = graph();
    if kept {
        graph["edges"]
            .as_array_mut()
            .unwrap()
            .retain(|e| e["id"] != "eu");
    }
    let a = s.run_value(
        &json!({"op": "import", "graph": graph, "limit": if kept { 100 } else { 10000 }, "scene": false,
        "options": {"communities": communities, "levelOfDetail": {"depth": 1}, "liftEdges": true, "expectWrites": kept}}),
    );
    assert_eq!(a["ok"], true, "{a}");
    assert!(s.snapshot().unwrap().full_graph.is_none(), "unbounded");
    // One immediate write: the session keeps the structure of its source graph from then on.
    let a = s.run_value(&json!({"op": "patch", "layout": "now", "scene": false,
        "patch": {"nodes": [{"id": "warm", "kind": "fn", "label": "warm", "parentId": "p0d0f0"}]}}));
    assert_eq!(a["ok"], true, "{a}");
    s
}

/// The copying path: the in-place path is off, and so are the chunks (a session without communities would enter them after a few
/// deferred writes; the twin is the plain flat path, whose reasons and answers every other path must give).
fn twin(s: &mut EngineSession, request: &Value) -> Value {
    disable_in_place_defer_for_tests(true);
    disable_chunks_for_tests(true);
    let a = s.run_value(request);
    disable_chunks_for_tests(false);
    disable_in_place_defer_for_tests(false);
    a
}

fn state(s: &mut EngineSession) -> Value {
    let layout = s.run_value(&json!({"op": "layout", "scene": false}));
    assert_eq!(layout["ok"], true, "{layout}");
    json!({"snapshot": s.run_value(&json!({"op": "export"})), "scene": s.run_value(&json!({"op": "scene"})),
        "rows": s.run_value(&json!({"op": "exportRows", "limit": 100000})), "content": s.run_value(&json!({"op": "content"}))})
}

fn defer(patch: Value) -> Value {
    json!({"op": "patch", "patch": patch, "layout": "defer", "scene": false})
}

/// The writes of the script: new leaves with cycles, self-loops, parallel edges and unresolved edges; edges into a collapsed
/// container and between communities; `changeNodes`; and refusals (which leave the graph as it was).
fn script() -> Vec<Value> {
    vec![
        defer(json!({"nodes": [
            {"id": "g", "kind": "fn", "label": "g", "parentId": "p1d0f0"},
            {"id": "h", "kind": "fn", "label": "h", "parentId": "p1d0f0"}],
            "edges": [
            {"id": "x1", "kind": "calls", "source": "g", "target": "h"},
            {"id": "x2", "kind": "calls", "source": "h", "target": "g"},
            {"id": "x3", "kind": "calls", "source": "g", "target": "g"},
            {"id": "x4", "kind": "calls", "source": "g", "target": "h"},
            {"id": "x5", "kind": "calls", "source": "h"}]})),
        // Into a collapsed container (the file) and across communities.
        defer(json!({"edges": [
            {"id": "x6", "kind": "calls", "source": "g", "target": "p7d1f1"},
            {"id": "x7", "kind": "calls", "source": "p11d1f1s3", "target": "g"},
            {"id": "x8", "kind": "uses", "source": "p3d0f0s1", "target": "p9d1f0s2"}]})),
        defer(
            json!({"changeNodes": [{"id": "g", "label": "renamed", "kind": "method"}, {"id": "h", "shape": "circle"}]}),
        ),
        // A leaf under a leaf (the leaf becomes a container), a new container with a child.
        defer(json!({"nodes": [
            {"id": "k", "kind": "fn", "label": "k", "parentId": "g"},
            {"id": "m", "kind": "dir", "label": "m", "parentId": "p2"},
            {"id": "n", "kind": "fn", "label": "n", "parentId": "m"}],
            "edges": [{"id": "x9", "kind": "calls", "source": "n", "target": "k"}]})),
        // Refusals.
        defer(json!({"nodes": [{"id": "g", "kind": "fn", "label": "twice"}]})),
        defer(json!({"nodes": [{"id": "z", "kind": "fn", "label": "z", "parentId": "nowhere"}]})),
        defer(
            json!({"edges": [{"id": "x10", "kind": "calls", "source": "g", "target": "nobody"}]}),
        ),
        defer(json!({"edges": [{"id": "x1", "kind": "calls", "source": "g", "target": "h"}]})),
        defer(json!({"changeNodes": [{"id": "nobody", "label": "x"}]})),
        // A shape the in-place path leaves to the copying path (a removal, a move), then in place again.
        defer(json!({"removeEdges": ["x4"]})),
        defer(json!({"nodes": [{"id": "q", "kind": "fn", "label": "q", "parentId": "p5d0f1"}]})),
        defer(json!({"changeNodes": [{"id": "q", "parentId": "p6d1f1"}]})),
        defer(
            json!({"nodes": [{"id": "r", "kind": "fn", "label": "r", "parentId": "p6d1f1"}],
            "edges": [{"id": "x11", "kind": "calls", "source": "r", "target": "q"}]}),
        ),
    ]
}

/// Acceptance (#528): the scripted deferred writes on a session with communities, in place and on the copying path, are
/// byte-identical in the answers and in the snapshot, scene, rows and content after the next layout; the path was taken.
#[test]
fn deferred_writes_in_place_equal_the_copying_twin() {
    let mut fast = session();
    let mut copy = session();
    let before = TAKEN.with(std::cell::Cell::get);
    for (step, request) in script().into_iter().enumerate() {
        let a = fast.run_value(&request);
        let b = twin(&mut copy, &request);
        assert_eq!(a, b, "step {step}: {request}");
        if step % 4 == 3 {
            assert_eq!(state(&mut fast), state(&mut copy), "step {step}");
        }
    }
    assert_eq!(state(&mut fast), state(&mut copy));
    let taken = TAKEN.with(std::cell::Cell::get) - before;
    assert!(taken >= 5, "the in-place path ran: {taken}");
}

/// A refused write after the edit cannot happen on this path (a deferred write has no layout), and a write that is refused at the
/// check leaves the graph as it was: the rows are the same before and after the refusals.
#[test]
fn a_refused_deferred_write_leaves_the_graph_unchanged() {
    let mut s = session();
    let a = s.run_value(&defer(
        json!({"nodes": [{"id": "g", "kind": "fn", "label": "g", "parentId": "p1d0f0"}]}),
    ));
    assert_eq!(a["ok"], true, "{a}");
    let before = s.run_value(&json!({"op": "exportRows", "limit": 100000}));
    for refused in [
        json!({"nodes": [{"id": "g", "kind": "fn", "label": "again"}]}),
        json!({"nodes": [{"id": "z", "kind": "fn", "label": "z", "parentId": "nowhere"}]}),
        json!({"edges": [{"id": "y", "kind": "calls", "source": "g", "target": "nobody"}],
            "nodes": [{"id": "ok", "kind": "fn", "label": "ok", "parentId": "p1d0f0"}]}),
    ] {
        let a = s.run_value(&defer(refused));
        assert_eq!(a["ok"], false, "{a}");
    }
    assert_eq!(
        s.run_value(&json!({"op": "exportRows", "limit": 100000})),
        before
    );
    let a = s.run_value(&defer(
        json!({"nodes": [{"id": "ok", "kind": "fn", "label": "ok", "parentId": "p1d0f0"}]}),
    ));
    assert_eq!(a["ok"], true, "{a}");
}

/// Random streams of small writes (new leaves under existing containers, new edges between nodes that exist or are new, label
/// changes, unresolved edges): the twin agrees step by step and after the layout.
#[test]
fn random_deferred_streams_in_place_equal_the_copying_twin() {
    let leaves: Vec<String> = (0..12)
        .flat_map(|p| (0..2).flat_map(move |d| (0..2).map(move |f| format!("p{p}d{d}f{f}"))))
        .collect();
    let before = TAKEN.with(std::cell::Cell::get);
    for seed in 1..=6u64 {
        let mut rng = seed * 7919;
        let mut next = |bound: usize| {
            rng = rng
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((rng >> 33) as usize) % bound
        };
        let mut fast = session();
        let mut copy = session();
        let mut fresh = Vec::new();
        for step in 0..40 {
            let any = |next: &mut dyn FnMut(usize) -> usize, fresh: &Vec<String>| {
                if !fresh.is_empty() && next(3) == 0 {
                    fresh[next(fresh.len())].clone()
                } else {
                    format!("{}s{}", leaves[next(leaves.len())], next(6))
                }
            };
            let patch = match next(6) {
                0 | 1 => {
                    let id = format!("a{step}");
                    let parent = leaves[next(leaves.len())].clone();
                    fresh.push(id.clone());
                    json!({"nodes": [{"id": id, "kind": "fn", "label": "a", "parentId": parent}]})
                }
                2 | 3 => {
                    let (a, b) = (any(&mut next, &fresh), any(&mut next, &fresh));
                    json!({"edges": [{"id": format!("r{step}"), "kind": "calls", "source": a, "target": b}]})
                }
                4 => {
                    json!({"edges": [{"id": format!("o{step}"), "kind": "calls", "source": any(&mut next, &fresh)}]})
                }
                _ => {
                    json!({"changeNodes": [{"id": any(&mut next, &fresh), "label": format!("l{step}")}]})
                }
            };
            let request = defer(patch);
            let a = fast.run_value(&request);
            let b = twin(&mut copy, &request);
            assert_eq!(a, b, "seed {seed} step {step}: {request}");
            if step % 10 == 9 {
                assert_eq!(
                    state(&mut fast),
                    state(&mut copy),
                    "seed {seed} step {step}"
                );
            }
        }
        assert_eq!(state(&mut fast), state(&mut copy), "seed {seed}");
    }
    let taken = TAKEN.with(std::cell::Cell::get) - before;
    assert!(taken > 60, "the in-place path ran: {taken}");
}

/// Acceptance (#528): `change` and `queryWrite` take the same path with the same answers, and a refused one (a patch that is refused,
/// a payload that is refused) leaves the graph and the content as they were. The id tables of the payload hold the graph by a `Weak`;
/// they are kept across the edit (`writes_after_a_payload_stay_in_place`).
#[test]
fn change_and_query_write_take_the_same_path() {
    let mut fast = session();
    let mut copy = session();
    let before = TAKEN.with(std::cell::Cell::get);
    let change =
        |patch: Value| json!({"op": "change", "patch": patch, "layout": "defer", "scene": false});
    let with_payload = |mut request: Value, payload: Value| {
        request["payload"] = payload;
        request
    };
    let new_leaf = |id: &str, parent: &str| json!({"nodes": [{"id": id, "kind": "fn", "label": id, "parentId": parent}]});
    let mut requests = vec![
        change(
            json!({"nodes": [{"id": "c1", "kind": "fn", "label": "c1", "parentId": "p3d0f0"}],
            "edges": [{"id": "ce1", "kind": "calls", "source": "c1", "target": "p4d1f1s2"}]}),
        ),
        change(json!({"changeNodes": [{"id": "c1", "label": "again"}]})),
        // Refused: the patch (an existing id).
        change(json!({"nodes": [{"id": "c1", "kind": "fn", "label": "twice"}]})),
    ];
    #[cfg(feature = "query")]
    requests.push(
        json!({"op": "queryWrite", "apply": true, "layout": "defer", "scene": false,
        "query": "CREATE (:fn {id: 'w1', label: 'W1', parentId: 'p5d0f0'})"}),
    );
    requests.extend([
        // With a payload; refused (the payload names an element that is not there), then accepted.
        with_payload(
            change(new_leaf("c2", "p3d0f0")),
            json!({"set": {"nodes": {"nobody": {"owner": "ann"}}}}),
        ),
        with_payload(
            change(new_leaf("c2", "p3d0f0")),
            json!({"set": {"nodes": {"c2": {"owner": "ann"}}}}),
        ),
        change(new_leaf("c3", "p3d0f0")),
    ]);
    for (step, request) in requests.iter().enumerate() {
        let a = fast.run_value(request);
        let b = twin(&mut copy, request);
        assert_eq!(a, b, "step {step}: {request}");
    }
    assert_eq!(state(&mut fast), state(&mut copy));
    let taken = TAKEN.with(std::cell::Cell::get) - before;
    assert!(taken >= 2, "the in-place path ran: {taken}");
}

/// The `memory` answer of the part that does not depend on the path (the byte counts of the content follow the capacities its
/// copy-on-write leaves, which a rollback copy changes): the in-place path holds the patch cache and the extended id
/// tables beside what the copying path holds, so those parts differ by design (two in-place sessions agree with each other: the
/// native module and the command, which `tools/platform-parity.mjs` compares).
fn memory_of(s: &mut EngineSession) -> Value {
    let m = s.run_value(&json!({"op": "memory"}));
    assert_eq!(m["ok"], true, "{m}");
    json!({"nodes": m["nodes"], "pendingPatches": m["pendingPatches"],
        "contentIds": m["parts"]["contentIds"]})
}

/// Acceptance (#528, slice 1): the id tables of a payload and the count of ids with content that the graph lacks are kept across the
/// in-place edit (extended, as the bounded path's undo log does), so the writes after the first `payload` take the in-place path. The
/// answers, the content, the snapshot and the ``memory` answer (the id tables count their base, not the tails) are those of the copying twin; a payload on a new node, a node that is
/// removed (copying path) and added again, and a refused write all keep the tables right (`payload` answers the counts of unknown ids).
#[test]
fn writes_after_a_payload_stay_in_place() {
    let mut fast = session();
    let mut copy = session();
    let payload = |set: Value| json!({"op": "payload", "set": set});
    let change = |patch: Value, set: Option<Value>| {
        let mut r = json!({"op": "change", "patch": patch, "layout": "defer", "scene": false});
        if let Some(set) = set {
            r["payload"] = json!({"set": set});
        }
        r
    };
    let leaf = |id: &str, parent: &str| json!({"nodes": [{"id": id, "kind": "fn", "label": id, "parentId": parent}]});
    let requests = vec![
        // The first payload: an existing node, an existing edge, and ids the graph lacks (counted as unknown).
        payload(
            json!({"nodes": {"p0d0f0s0": {"owner": "ann"}, "later": {"owner": "bob"}, "ghost": {"owner": "cy"}},
            "edges": {"e0": {"w": 1}, "e-later": {"w": 2}}}),
        ),
        defer(leaf("a1", "p1d0f0")),
        // The id with content arrives: it is no longer unknown.
        defer(
            json!({"nodes": [{"id": "later", "kind": "fn", "label": "later", "parentId": "p1d0f0"}],
            "edges": [{"id": "e-later", "kind": "calls", "source": "later", "target": "a1"}]}),
        ),
        change(
            leaf("a2", "p2d0f0"),
            Some(json!({"nodes": {"a2": {"owner": "dee"}}})),
        ),
        // Refused (an existing id, a payload for nobody): nothing changes.
        defer(leaf("a1", "p2d0f0")),
        change(
            leaf("a3", "p2d0f0"),
            Some(json!({"nodes": {"nobody": {"owner": "x"}}})),
        ),
        payload(json!({"nodes": {"a3": {"owner": "eve"}, "a1": {"owner": "fay"}}})),
        defer(json!({"edges": [{"id": "x1", "kind": "calls", "source": "a2", "target": "later"}]})),
        defer(json!({"changeNodes": [{"id": "a2", "label": "renamed"}]})),
        // A removal takes the copying path; the writes after it are in place again.
        defer(json!({"removeNodes": ["a1"]})),
        defer(leaf("a1", "p3d0f0")),
        defer(leaf("a4", "p3d0f0")),
    ];
    let before = TAKEN.with(std::cell::Cell::get);
    for (step, request) in requests.iter().enumerate() {
        let a = fast.run_value(request);
        let b = twin(&mut copy, request);
        assert_eq!(a, b, "step {step}: {request}");
        assert_eq!(
            memory_of(&mut fast),
            memory_of(&mut copy),
            "memory, step {step}"
        );
        let q = json!({"op": "content", "nodeIds": ["a1", "a2", "later", "ghost"], "edgeIds": ["e-later"]});
        assert_eq!(
            fast.run_value(&q),
            copy.run_value(&q),
            "content, step {step}"
        );
    }
    assert_eq!(state(&mut fast), state(&mut copy));
    assert_eq!(memory_of(&mut fast), memory_of(&mut copy));
    let taken = TAKEN.with(std::cell::Cell::get) - before;
    // Every successful write but the removal (and the one the removal's copy leaves unshared again: the next).
    assert!(
        taken >= 7,
        "the in-place path ran after the payload: {taken}"
    );
}

/// Acceptance (#528, slice 2): a flat session (no communities) takes deferred writes in place too, where it entered the chunked state
/// after a few writes. The scripted writes (and a removal and a move, which the in-place path leaves to the others) give the answers
/// and the states of the flat copying path; the in-place path ran for the writes it takes and the session never held chunks.
#[test]
fn flat_sessions_take_deferred_writes_in_place() {
    let mut fast = session_with(0);
    let mut copy = session_with(0);
    let before = TAKEN.with(std::cell::Cell::get);
    for (step, request) in script().into_iter().enumerate() {
        let a = fast.run_value(&request);
        let b = twin(&mut copy, &request);
        assert_eq!(a, b, "step {step}: {request}");
        assert!(fast.chunked_whole().is_none(), "step {step}: flat");
        if step % 4 == 3 {
            assert_eq!(state(&mut fast), state(&mut copy), "step {step}");
        }
    }
    assert_eq!(state(&mut fast), state(&mut copy));
    let taken = TAKEN.with(std::cell::Cell::get) - before;
    assert!(taken >= 5, "the in-place path ran: {taken}");
}

/// The stretches of a flat session: many deferred writes (more than the writes after which the chunks used to start), a layout, and
/// more of them; all in place, with the answers and states of the flat copying path.
#[test]
fn long_stretches_of_a_flat_session_stay_in_place() {
    let mut fast = session_with(0);
    let mut copy = session_with(0);
    let before = TAKEN.with(std::cell::Cell::get);
    for step in 0..30 {
        let id = format!("l{step}");
        let patch = if step % 3 == 2 {
            json!({"edges": [{"id": format!("le{step}"), "kind": "calls", "source": id.replace(&format!("l{step}"), &format!("l{}", step - 1)), "target": "p2d1f0s1"}]})
        } else {
            json!({"nodes": [{"id": id, "kind": "fn", "label": "l", "parentId": format!("p{}d0f1", step % 12)}]})
        };
        let request = defer(patch);
        assert_eq!(
            fast.run_value(&request),
            twin(&mut copy, &request),
            "step {step}"
        );
        assert!(fast.chunked_whole().is_none(), "step {step}: flat");
        if step % 10 == 9 {
            assert_eq!(state(&mut fast), state(&mut copy), "step {step}");
        }
    }
    let taken = TAKEN.with(std::cell::Cell::get) - before;
    assert_eq!(taken, 30, "every write was in place");
}

// ---- Removals in place (#1046) ----

/// The writes of a removal script: removals of edges, of leaves, of a subtree, of a container and one of its members, of a file's
/// symbols until it is a leaf (and a child added again), mixed with additions, changes, a payload; and the refusals (an id that is
/// not there, an id twice, a patch that removes and adds, which the copying path judges as a whole).
fn removal_script() -> Vec<Value> {
    let leaf = |id: &str, parent: &str| {
        defer(json!({"nodes": [{"id": id, "kind": "fn", "label": id, "parentId": parent}]}))
    };
    let mut steps = vec![
        defer(json!({"nodes": [
            {"id": "g", "kind": "fn", "label": "g", "parentId": "p1d0f0"},
            {"id": "h", "kind": "fn", "label": "h", "parentId": "p1d0f0"}],
            "edges": [
            {"id": "x1", "kind": "calls", "source": "g", "target": "h"},
            {"id": "x2", "kind": "calls", "source": "h", "target": "g"},
            {"id": "x3", "kind": "calls", "source": "g", "target": "g"},
            {"id": "x4", "kind": "calls", "source": "g", "target": "h"},
            {"id": "x5", "kind": "calls", "source": "h"}]})),
        // Edges: one, two (a self-loop among them), one of the import's.
        defer(json!({"removeEdges": ["x1"]})),
        defer(json!({"removeEdges": ["x2", "x3"]})),
        defer(json!({"removeEdges": ["e0", "e5"]})),
        // The same id twice, and a node with edges (the parallel edge x4 goes with it).
        defer(json!({"removeEdges": ["e7", "e7"]})),
        defer(json!({"removeNodes": ["h"]})),
        // A leaf that was an edge's end, and two leaves.
        defer(json!({"removeNodes": ["p2d0f0s1"]})),
        defer(json!({"removeNodes": ["p1d0f1s2", "p1d0f1s3"], "removeEdges": ["e11"]})),
        // A file with its symbols (and `warm`), a directory and its file together, a package.
        defer(json!({"removeNodes": ["p0d0f0"]})),
        defer(json!({"removeNodes": ["p2d0", "p2d0f0"]})),
        defer(json!({"removeNodes": ["p11"]})),
        // The symbols of one file, one by one: the file becomes a leaf; a child is added again (the file is a container again).
    ];
    for s in 0..6 {
        steps.push(defer(json!({"removeNodes": [format!("p3d0f0s{s}")]})));
    }
    steps.extend([
        leaf("again", "p3d0f0"),
        defer(json!({"removeNodes": ["again"]})),
        // After removals: additions, changes, edges across.
        leaf("a1", "p4d0f0"),
        defer(json!({"edges": [{"id": "y1", "kind": "calls", "source": "a1", "target": "p5d1f1s0"}]})),
        defer(json!({"changeNodes": [{"id": "a1", "label": "renamed"}, {"id": "p5d1f1s0", "kind": "method"}]})),
        defer(json!({"removeNodes": ["a1"]})),
        defer(json!({"removeEdges": ["y1"]})),
        // A removed id added again, a removed edge id added again.
        leaf("p3d0f0s0", "p3d0f0"),
        defer(json!({"edges": [{"id": "e0", "kind": "calls", "source": "p3d0f0s0", "target": "p3d0f1s0"}]})),
        // Refusals: nothing changes.
        defer(json!({"removeNodes": ["nobody"]})),
        defer(json!({"removeEdges": ["nobody"]})),
        defer(json!({"removeNodes": ["p4d1"], "removeEdges": ["nobody"]})),
        defer(json!({"removeNodes": ["p11"]})),
        defer(json!({"removeEdges": ["e5"]})),
        defer(json!({"removeNodes": [], "removeEdges": []})),
        // A removal with an addition, or a change: the copying path judges the whole patch (its answer either way).
        defer(json!({"removeNodes": ["p4d1f0s0"], "nodes": [{"id": "p4d1f0s0", "kind": "fn", "label": "back", "parentId": "p4d1f0"}]})),
        defer(json!({"removeEdges": ["e9"], "changeNodes": [{"id": "p6d0f0s0", "label": "same patch"}]})),
        defer(json!({"removeNodes": ["p7d0f0s0"], "changeNodes": [{"id": "p7d0f0s0", "label": "named twice"}]})),
        // And in place again.
        defer(json!({"removeNodes": ["p8d1"]})),
        leaf("last", "p9d0f1"),
        defer(json!({"removeEdges": ["e20", "e21", "e22"]})),
    ]);
    steps
}

/// Acceptance (#1046), and #528 for a removal with a write on a flat session: removals in place give, request by request, the answers of the copying path (refusals included), and after
/// the next layout the same snapshot, scene, rows and content; the id tables of the session agree with the graph; every removal
/// of the shapes this path takes was taken in place, and the ones it leaves (with an addition or a change) were not.
fn removals_equal_the_copying_twin(communities: usize, takes_removals: bool) {
    let mut fast = session_with(communities);
    let mut copy = session_with(communities);
    // The first payload: the id tables of the session are made, and the writes after it carry them.
    let payload = json!({"op": "payload", "set": {"nodes": {"p1d0f0s0": {"owner": "ann"}, "g": {"owner": "bob"}, "ghost": {"owner": "cy"}},
        "edges": {"e0": {"w": 1}, "x4": {"w": 2}, "e-later": {"w": 3}}}});
    assert_eq!(fast.run_value(&payload), twin(&mut copy, &payload));
    let mut taken_removals = 0;
    for (step, request) in removal_script().into_iter().enumerate() {
        let before = TAKEN.with(std::cell::Cell::get);
        let a = fast.run_value(&request);
        let took = TAKEN.with(std::cell::Cell::get) > before;
        let b = twin(&mut copy, &request);
        assert_eq!(a, b, "step {step}: {request}");
        let patch = &request["patch"];
        let removes = patch
            .get("removeNodes")
            .is_some_and(|l| !l.as_array().unwrap().is_empty())
            || patch
                .get("removeEdges")
                .is_some_and(|l| !l.as_array().unwrap().is_empty());
        let alone = patch.get("nodes").is_none()
            && patch.get("edges").is_none()
            && patch.get("changeNodes").is_none();
        if removes && !alone {
            // A removal with a write is taken in place (#528) on a flat session when the whole patch is accepted (and no container is divided); a
            // refusal and a divided container are the copying path's.
            assert_eq!(
                took,
                takes_removals && a["ok"] == true,
                "step {step}: a removal with a write: {request}"
            );
        }
        if removes && alone && a["ok"] == true && takes_removals {
            assert!(took, "step {step}: in place: {request}");
            taken_removals += 1;
        }
        assert!(fast.chunked_whole().is_none(), "step {step}: flat");
        if !takes_removals && removes {
            // Over the threshold a removal is the copying path's. From step 13 the file p3d0f0 is down to 5 members or fewer
            // (the threshold), so what only touches it is taken.
            assert_eq!(
                took,
                [13, 14, 15, 16, 18].contains(&step),
                "step {step}: communities: {request}"
            );
        }
        fast.verify_graph_ids()
            .unwrap_or_else(|e| panic!("step {step}: {e}"));
        let q = json!({"op": "content", "nodeIds": ["p1d0f0s0", "g", "ghost", "again"], "edgeIds": ["e0", "x4", "e-later"]});
        assert_eq!(
            fast.run_value(&q),
            copy.run_value(&q),
            "content, step {step}"
        );
        if step % 5 == 4 {
            assert_eq!(state(&mut fast), state(&mut copy), "step {step}");
        }
    }
    assert_eq!(state(&mut fast), state(&mut copy));
    if takes_removals {
        assert!(taken_removals >= 20, "removals in place: {taken_removals}");
    }
}

#[test]
fn removals_in_place_equal_the_copying_twin_in_a_flat_session() {
    removals_equal_the_copying_twin(0, true);
}

#[test]
fn removals_in_place_equal_the_copying_twin_without_divided_containers() {
    // 12 packages at the top: within 40, so no community is made.
    removals_equal_the_copying_twin(40, true);
}

#[test]
fn removals_are_left_to_the_copying_path_where_communities_are_made() {
    // The top level of 12 packages over a threshold of 5 is divided: the view has communities.
    removals_equal_the_copying_twin(5, false);
}

/// Acceptance (#1046): long stretches of writes (additions and removals, 10 to a layout) all stay in place: no chunks, the path
/// taken for every write, the states and answers those of the copying path.
#[test]
fn long_stretches_of_removals_and_additions_stay_in_place() {
    let mut fast = session_with(0);
    let mut copy = session_with(0);
    let before = TAKEN.with(std::cell::Cell::get);
    let mut writes = 0;
    for step in 0..60 {
        let request = match step % 4 {
            0 => defer(
                json!({"nodes": [{"id": format!("n{step}"), "kind": "fn", "label": "n", "parentId": format!("p{}d0f1", step % 12)},
                {"id": format!("m{step}"), "kind": "fn", "label": "m", "parentId": format!("p{}d1f0", step % 12)}],
                "edges": [{"id": format!("ne{step}"), "kind": "calls", "source": format!("n{step}"), "target": format!("m{step}")},
                {"id": format!("nf{step}"), "kind": "calls", "source": format!("m{step}"), "target": format!("p{}d1f1s2", (step + 5) % 12)},
                {"id": format!("ng{step}"), "kind": "calls", "source": format!("m{step}"), "target": format!("m{step}")}]}),
            ),
            1 => defer(json!({"removeEdges": [format!("nf{}", step - 1)]})),
            2 => defer(json!({"removeNodes": [format!("n{}", step - 2)]})),
            // A symbol of the import (each once) and an edge made three steps before.
            _ => defer(
                json!({"removeNodes": [format!("p{}d1f0s{}", step % 12, (step / 12) % 6)], "removeEdges": [format!("ng{}", step - 3)]}),
            ),
        };
        assert_eq!(
            fast.run_value(&request),
            twin(&mut copy, &request),
            "step {step}"
        );
        writes += 1;
        assert!(fast.chunked_whole().is_none(), "step {step}: flat");
        fast.verify_graph_ids()
            .unwrap_or_else(|e| panic!("step {step}: {e}"));
        if step % 10 == 9 {
            assert_eq!(state(&mut fast), state(&mut copy), "step {step}");
        }
    }
    let taken = TAKEN.with(std::cell::Cell::get) - before;
    assert_eq!(taken, writes, "every write was in place");
    assert_eq!(state(&mut fast), state(&mut copy));
}

/// A removal with a payload (`change`) takes the same path with the same answer; a payload that is refused leaves the graph and
/// the content as they were; the `memory` answer of the parts that do not depend on the path is the copying path's.
#[test]
fn a_removal_with_a_payload_equals_the_copying_twin() {
    let mut fast = session_with(0);
    let mut copy = session_with(0);
    let change = |patch: Value, set: Option<Value>| {
        let mut r = json!({"op": "change", "patch": patch, "layout": "defer", "scene": false});
        if let Some(set) = set {
            r["payload"] = json!({"set": set});
        }
        r
    };
    let requests = vec![
        json!({"op": "payload", "set": {"nodes": {"p0d0f0s0": {"owner": "ann"}, "p0d0f0s1": {"owner": "bob"}}, "edges": {"e1": {"w": 1}}}}),
        change(json!({"removeNodes": ["p0d0f0s0"]}), None),
        // Refused: the payload names an element that is not there.
        change(
            json!({"removeNodes": ["p0d0f0s2"]}),
            Some(json!({"nodes": {"nobody": {"owner": "x"}}})),
        ),
        change(
            json!({"removeNodes": ["p0d0f0s2"], "removeEdges": ["e1"]}),
            Some(json!({"nodes": {"p0d0f0s1": {"owner": "dee"}}})),
        ),
        change(json!({"removeNodes": ["p0d0f0s1"]}), None),
        json!({"op": "payload", "set": {"nodes": {"p0d0f0s3": {"owner": "eve"}}}}),
        change(
            json!({"nodes": [{"id": "p0d0f0s0", "kind": "fn", "label": "back", "parentId": "p0d0f1"}]}),
            Some(json!({"nodes": {"p0d0f0s0": {"owner": "fay"}}})),
        ),
    ];
    let before = TAKEN.with(std::cell::Cell::get);
    for (step, request) in requests.iter().enumerate() {
        let a = fast.run_value(request);
        let b = twin(&mut copy, request);
        assert_eq!(a, b, "step {step}: {request}");
        assert_eq!(
            memory_of(&mut fast),
            memory_of(&mut copy),
            "memory, step {step}"
        );
        fast.verify_graph_ids()
            .unwrap_or_else(|e| panic!("step {step}: {e}"));
        let q = json!({"op": "content", "nodeIds": ["p0d0f0s0", "p0d0f0s1", "p0d0f0s3", "nobody"], "edgeIds": ["e1"]});
        assert_eq!(
            fast.run_value(&q),
            copy.run_value(&q),
            "content, step {step}"
        );
    }
    assert_eq!(state(&mut fast), state(&mut copy));
    assert!(TAKEN.with(std::cell::Cell::get) - before >= 4);
}

// ---- The edge table import keeps (#528, slice 4) ----

/// Acceptance (#528): with `expectWrites: true` the first write in place of a session whose import validated its graph takes the
/// table of the edge ids that validation built, and does not hash them again; by default (no `expectWrites`) import holds no table
/// and the first write makes it, as it always did, and so does one whose import dropped an edge as unresolved (the table lists
/// the edges before). Flat and with communities.
#[test]
fn the_first_write_takes_the_table_import_kept() {
    for communities in [0, 20] {
        let before = DERIVED_TABLES.with(std::cell::Cell::get);
        let kept = {
            KEPT.with(|k| k.set(true));
            let s = session_with(communities);
            KEPT.with(|k| k.set(false));
            s
        };
        assert_eq!(
            DERIVED_TABLES.with(std::cell::Cell::get),
            before,
            "communities {communities}: the table was taken, not hashed"
        );
        drop(kept);
        // How many tables the first write makes in a session imported by the first view (limit 100), with or without the
        // unresolved edge `eu` in the graph, with or without `expectWrites`.
        let made = |expect: bool, unresolved: bool| {
            let before = DERIVED_TABLES.with(std::cell::Cell::get);
            let mut graph = graph();
            if !unresolved {
                graph["edges"]
                    .as_array_mut()
                    .unwrap()
                    .retain(|e| e["id"] != "eu");
            }
            let mut s = EngineSession::new();
            let a = s.run_value(
                &json!({"op": "import", "graph": graph, "limit": 100, "scene": false,
                "options": {"communities": communities, "levelOfDetail": {"depth": 1}, "liftEdges": true, "expectWrites": expect}}),
            );
            assert_eq!(a["ok"], true, "{a}");
            assert_eq!(
                DERIVED_TABLES.with(std::cell::Cell::get),
                before,
                "import itself makes none"
            );
            let first = s.run_value(&json!({"op": "patch", "layout": "now", "scene": false,
                "patch": {"nodes": [{"id": "warm", "kind": "fn", "label": "warm", "parentId": "p0d0f0"}]}}));
            assert_eq!(first["ok"], true, "{first}");
            DERIVED_TABLES.with(std::cell::Cell::get) - before
        };
        assert_eq!(made(true, false), 0, "communities {communities}: taken");
        assert_eq!(
            made(false, false),
            1,
            "communities {communities}: default holds none, the first write makes it"
        );
        assert_eq!(
            made(true, true),
            1,
            "communities {communities}: an unresolved edge was dropped after validation: made"
        );
        assert_eq!(made(false, true), 1, "communities {communities}: default");
    }
}

#[test]
fn deferred_writes_after_the_kept_table_equal_the_copying_twin() {
    with_kept_table(deferred_writes_in_place_equal_the_copying_twin);
}

#[test]
fn random_streams_after_the_kept_table_equal_the_copying_twin() {
    with_kept_table(random_deferred_streams_in_place_equal_the_copying_twin);
}

#[test]
fn removals_after_the_kept_table_equal_the_copying_twin() {
    with_kept_table(|| removals_equal_the_copying_twin(0, true));
    with_kept_table(|| removals_equal_the_copying_twin(40, true));
    with_kept_table(|| removals_equal_the_copying_twin(5, false));
}

#[test]
fn long_stretches_after_the_kept_table_stay_in_place() {
    with_kept_table(long_stretches_of_removals_and_additions_stay_in_place);
    with_kept_table(long_stretches_of_a_flat_session_stay_in_place);
}

// ---- A removal mixed with additions or changes (#528) ----

/// The groups of the mixed script: each removes and adds or changes (changes come first, then removals, then additions): a node
/// added and an edge from it, an edge removed beside a change, a change of another node, an id removed and added again in
/// the same group (an edge id too), self-loops and parallel edges, a container that loses its children and gets one, a patch with
/// a payload; and the refusals (a change of a removed node, a new edge removed in its own group, an edge to a node the group removes, an id that exists).
fn mixed_script() -> Vec<Value> {
    let change = |patch: Value, set: Option<Value>| {
        let mut r = json!({"op": "change", "patch": patch, "layout": "defer", "scene": false});
        if let Some(set) = set {
            r["payload"] = json!({"set": set});
        }
        r
    };
    let leaf =
        |id: &str, parent: &str| json!({"id": id, "kind": "fn", "label": id, "parentId": parent});
    let edge =
        |id: &str, a: &str, b: &str| json!({"id": id, "kind": "calls", "source": a, "target": b});
    vec![
        defer(json!({"nodes": [leaf("g", "p1d0f0"), leaf("h", "p1d0f0")],
            "edges": [edge("x1", "g", "h"), edge("x2", "h", "g"), edge("x3", "g", "g"), edge("x4", "g", "h")]})),
        // An edge goes, a node and an edge from it come, a node changes.
        defer(
            json!({"removeEdges": ["x1"], "nodes": [leaf("k", "p2d0f0")], "edges": [edge("k1", "k", "g")],
            "changeNodes": [{"id": "g", "label": "renamed", "kind": "method"}]}),
        ),
        // A node goes with its edges (x2 and x4 are his), a change of another node, edges to a node that stays come.
        defer(
            json!({"removeNodes": ["h"], "changeNodes": [{"id": "k", "shape": "circle"}],
            "nodes": [leaf("m", "p1d0f0")], "edges": [edge("m1", "m", "g"), edge("m2", "m", "m"), edge("m3", "m", "g")]}),
        ),
        // An id removed and added again, an edge id removed and added again, with other ends.
        defer(json!({"removeNodes": ["m"], "removeEdges": ["k1"],
            "nodes": [leaf("m", "p3d0f0")], "edges": [edge("k1", "m", "k"), edge("m1", "m", "m")]})),
        // Refusals (nothing changes): the removed edge is the one the group adds; an edge to the node the group removes; an id that
        // exists; a parent that goes; a removal of what is not there.
        defer(
            json!({"removeEdges": ["n1"], "nodes": [leaf("n", "p4d0f0")], "edges": [edge("n1", "n", "g")]}),
        ),
        defer(json!({"removeNodes": ["k"], "edges": [edge("z1", "k", "g")]})),
        defer(json!({"removeEdges": ["x3"], "nodes": [leaf("g", "p4d0f0")]})),
        defer(json!({"removeNodes": ["p5d0f0"], "nodes": [leaf("z", "p5d0f0")]})),
        defer(json!({"removeNodes": ["nobody"], "nodes": [leaf("z", "p5d0f1")]})),
        defer(
            json!({"removeEdges": ["e1"], "nodes": [leaf("z", "p5d0f1")], "edges": [edge("e1", "z", "z"), edge("e1", "z", "g")]}),
        ),
        defer(json!({"removeEdges": ["e1"], "changeNodes": [{"id": "nobody", "label": "x"}]})),
        // A change of a node the same group removes is refused.
        defer(
            json!({"removeNodes": ["k"], "changeNodes": [{"id": "k", "label": "doomed"}], "nodes": [leaf("z", "p5d0f1")]}),
        ),
        // A file loses its symbols and gets a child (it was a container, stays one); the file's last symbols go and none comes (a leaf).
        defer(
            json!({"removeNodes": ["p6d0f0s0", "p6d0f0s1", "p6d0f0s2", "p6d0f0s3", "p6d0f0s4", "p6d0f0s5"],
            "nodes": [leaf("q", "p6d0f0")], "edges": [edge("q1", "q", "p6d0f1s0")]}),
        ),
        defer(
            json!({"removeNodes": ["q"], "changeNodes": [{"id": "p6d0f1s0", "label": "a leaf of a leaf"}]}),
        ),
        // A subtree goes, and a new node under a node that stays; edges of the import go; an edge to an unresolved target.
        defer(json!({"removeNodes": ["p7"], "removeEdges": ["e50", "e51"],
            "nodes": [leaf("r", "p8d0f0")], "edges": [edge("r1", "r", "p9d1f1s1"), json!({"id": "ru", "kind": "calls", "source": "r"})]})),
        // The nodes of the last additions go and come again in one group, edges across.
        defer(
            json!({"removeNodes": ["r", "m"], "nodes": [leaf("r", "p8d0f1"), leaf("m", "p8d0f1")],
            "edges": [edge("rm", "r", "m"), edge("mr", "m", "r"), edge("rm2", "r", "m")]}),
        ),
        change(
            json!({"removeNodes": ["g"], "nodes": [leaf("g", "p1d1f0")], "edges": [edge("gg", "g", "g")]}),
            Some(
                json!({"nodes": {"g": {"owner": "bob"}, "p1d0f0s0": {"owner": "ann"}}, "edges": {"gg": {"w": 1}}}),
            ),
        ),
        // A refused write with a payload leaves the payload alone.
        change(
            json!({"removeNodes": ["p2d0f0s0"], "edges": [edge("bad", "p2d0f0s0", "g")]}),
            Some(json!({"nodes": {"g": {"owner": "never"}}})),
        ),
        defer(
            json!({"removeNodes": ["p10d1f0s0", "p10d1f0s1"], "removeEdges": ["e30"], "changeNodes": [{"id": "p10d1f0", "label": "file"}],
            "nodes": [leaf("s", "p10d1f0")], "edges": [edge("s1", "s", "p10d1f1s0"), edge("s2", "p10d1f1s0", "s")]}),
        ),
    ]
}

fn state_with(s: &mut EngineSession, threads: usize) -> Value {
    let layout = s.run_value(&json!({"op": "layout", "scene": false, "threads": threads}));
    assert_eq!(layout["ok"], true, "{layout}");
    json!({"snapshot": s.run_value(&json!({"op": "export"})), "scene": s.run_value(&json!({"op": "scene"})),
        "rows": s.run_value(&json!({"op": "exportRows", "limit": 100000})), "content": s.run_value(&json!({"op": "content"}))})
}

/// Acceptance (#528): groups that remove and add or change, one after the other, give the answers of the copying path request by
/// request (refusals, and the stale revision, included), and the same snapshot, scene, rows and content after the layout, for one
/// thread and for four; the groups the whole patch accepts were taken in place and left the session flat, the id tables agree with the
/// graph; the refused ones were not taken.
#[test]
fn mixed_groups_in_place_equal_the_copying_twin_in_a_flat_session() {
    mixed_groups_equal_the_copying_twin(0);
}

/// Acceptance (#528): the same on a session with `communities` where no container is divided (12 packages at the top, within 40):
/// the groups are taken in place and the communities of the view (none) are the copying path's.
#[test]
fn mixed_groups_in_place_equal_the_copying_twin_without_divided_containers() {
    mixed_groups_equal_the_copying_twin(40);
}

fn mixed_groups_equal_the_copying_twin(communities: usize) {
    let mut fast = session_with(communities);
    let mut fast4 = session_with(communities);
    let mut copy = session_with(communities);
    let payload = json!({"op": "payload", "set": {"nodes": {"p1d0f0s0": {"owner": "ann"}, "ghost": {"owner": "cy"}}, "edges": {"e0": {"w": 1}}}});
    let expected = twin(&mut copy, &payload);
    for s in [&mut fast, &mut fast4] {
        let mut answer = s.run_value(&payload);
        answer.as_object_mut().unwrap().remove("sequence");
        let mut expected = expected.clone();
        expected.as_object_mut().unwrap().remove("sequence");
        assert_eq!(answer, expected);
    }
    let mut taken_groups = 0;
    for (step, request) in mixed_script().into_iter().enumerate() {
        let before = TAKEN.with(std::cell::Cell::get);
        let a = fast.run_value(&request);
        let took = TAKEN.with(std::cell::Cell::get) - before;
        let a4 = fast4.run_value(&request);
        let b = twin(&mut copy, &request);
        assert_eq!(a, b, "step {step}: {request}");
        assert_eq!(a4, b, "four threads, step {step}");
        // Each group of the script is a removal with a write: taken exactly when the copying path accepts it.
        assert_eq!(
            took,
            usize::from(a["ok"] == true) * 1,
            "step {step}: {request}"
        );
        taken_groups += took;
        assert!(fast.chunked_whole().is_none(), "step {step}: flat");
        fast.verify_graph_ids()
            .unwrap_or_else(|e| panic!("step {step}: {e}"));
        let q = json!({"op": "content", "nodeIds": ["g", "h", "k", "m", "r", "p1d0f0s0", "ghost", "never"], "edgeIds": ["e0", "x1", "k1", "m1", "gg"]});
        assert_eq!(
            fast.run_value(&q),
            copy.run_value(&q),
            "content, step {step}"
        );
        assert_eq!(
            memory_of(&mut fast),
            memory_of(&mut copy),
            "memory, step {step}"
        );
        if step % 5 == 4 {
            let expected = state_with(&mut copy, 1);
            assert_eq!(state_with(&mut fast, 1), expected, "step {step}");
            assert_eq!(
                state_with(&mut fast4, 4),
                expected,
                "four threads, step {step}"
            );
        }
    }
    assert!(taken_groups >= 10, "mixed groups in place: {taken_groups}");
    let last = state_with(&mut fast, 1);
    assert_eq!(last, state_with(&mut copy, 1));
    assert_eq!(state_with(&mut fast4, 4), last);
    // A stale revision is refused, in place or not, and changes nothing.
    let stale = json!({"op": "patch", "layout": "defer", "scene": false, "expectedRevision": 0,
        "patch": {"removeEdges": ["gg"], "nodes": [{"id": "late", "kind": "fn", "label": "late", "parentId": "p1d0f0"}]}});
    let (a, b) = (fast.run_value(&stale), twin(&mut copy, &stale));
    assert_eq!(a["ok"], false, "{a}");
    assert_eq!(a, b);
    assert_eq!(state_with(&mut fast, 1), last);
}

/// A divided container (the top level of 12 packages over a threshold of 5) is the copying path's: the same answers, none taken.
#[test]
fn mixed_groups_are_left_to_the_copying_path_where_communities_are_made() {
    let mut fast = session_with(5);
    let mut copy = session_with(5);
    for (step, request) in mixed_script().into_iter().enumerate() {
        let before = TAKEN.with(std::cell::Cell::get);
        assert_eq!(
            fast.run_value(&request),
            twin(&mut copy, &request),
            "step {step}"
        );
        // Only the first group (it adds) may be taken, and step 13, which touches only a file that has no more than 5 members
        // by then; every other group touches a container over the threshold.
        let took = TAKEN.with(std::cell::Cell::get) - before;
        assert!(
            took <= usize::from(step == 0 || step == 13),
            "step {step}: {request}"
        );
    }
    assert_eq!(state(&mut fast), state(&mut copy));
}

#[test]
fn mixed_groups_after_the_kept_table_equal_the_copying_twin() {
    with_kept_table(mixed_groups_in_place_equal_the_copying_twin_in_a_flat_session);
    with_kept_table(mixed_groups_in_place_equal_the_copying_twin_without_divided_containers);
}

/// Acceptance (#528): the plan of the additions is made before the removal and moved to the places after it, so that no check
/// follows the edit. Early nodes and edges go; the additions name late nodes (parents, edge ends, a change) whose places shift, and
/// new nodes whose places shift too: the answers are the copying path's, and the lists agree.
#[test]
fn mixed_groups_naming_nodes_after_a_removal_equal_the_copying_twin() {
    for communities in [0, 40] {
        let mut fast = session_with(communities);
        let mut copy = session_with(communities);
        let leaf = |id: &str, parent: &str| json!({"id": id, "kind": "fn", "label": id, "parentId": parent});
        let edge = |id: &str, a: &str, b: &str| json!({"id": id, "kind": "calls", "source": a, "target": b});
        let requests = [
            defer(
                json!({"removeNodes": ["p1d0f0s0", "p1d0f0s1", "p2d0f0"], "removeEdges": ["e0"],
                "nodes": [leaf("a", "p10d1f0"), leaf("b", "a")],
                "edges": [edge("ab", "a", "b"), edge("al", "p10d1f1s0", "b"), edge("ll", "p10d1f1s0", "p10d1f1s0")],
                "changeNodes": [{"id": "p10d1f1s0", "label": "late"}]}),
            ),
            defer(
                json!({"removeNodes": ["a"], "nodes": [leaf("c", "p10d1f0")],
                "edges": [edge("cb", "c", "p10d1f1s0")]}),
            ),
        ];
        for (step, request) in requests.iter().enumerate() {
            let before = TAKEN.with(std::cell::Cell::get);
            let a = fast.run_value(request);
            let took = TAKEN.with(std::cell::Cell::get) - before;
            assert_eq!(a, twin(&mut copy, request), "step {step}: {request}");
            assert_eq!(took, usize::from(a["ok"] == true), "step {step}");
            fast.verify_graph_ids()
                .unwrap_or_else(|e| panic!("step {step}: {e}"));
        }
        assert_eq!(state_with(&mut fast, 1), state_with(&mut copy, 1));
    }
}

// ---- `changeEdges` and memberships in the same patch (#528) ----

fn edge_change_script() -> Vec<Value> {
    let leaf =
        |id: &str, parent: &str| json!({"id": id, "kind": "fn", "label": id, "parentId": parent});
    let edge =
        |id: &str, a: &str, b: &str| json!({"id": id, "kind": "calls", "source": a, "target": b});
    let group = |g: &str, members: Value| json!({"dimensions": [{"id": "team", "label": "Team", "groups": [{"id": g, "members": members}]}]});
    vec![
        defer(json!({"nodes": [leaf("g", "p1d0f0"), leaf("h", "p1d0f0")],
            "edges": [edge("x1", "g", "h"), edge("x2", "h", "g"), edge("x3", "g", "g"), edge("x4", "g", "h")]})),
        // Kind, weight and weight taken away; a parallel edge; a self-loop.
        defer(
            json!({"changeEdges": [{"id": "x1", "kind": "uses"}, {"id": "x4", "weight": 5}, {"id": "x3", "weight": 2}]}),
        ),
        defer(json!({"changeEdges": [{"id": "x4", "weight": null}, {"id": "e0", "weight": 3}]})),
        // Ends: both, one, to a self-loop and from one, reversed.
        defer(
            json!({"changeEdges": [{"id": "x1", "source": "h", "target": "g"}, {"id": "x2", "target": "h"},
            {"id": "x3", "target": "p7d1f1s0"}, {"id": "e1", "source": "p3d0f0s1"}]}),
        ),
        // To a node the same patch adds, beside a removal of another edge.
        defer(
            json!({"removeEdges": ["x4"], "nodes": [leaf("k", "p2d0f0")], "changeEdges": [{"id": "x1", "target": "k"}],
            "edges": [edge("k1", "k", "g")], "changeNodes": [{"id": "g", "label": "renamed"}]}),
        ),
        // A kind change of an edge at a node the same patch removes (it goes with the node), and of another edge.
        defer(
            json!({"removeNodes": ["h"], "changeEdges": [{"id": "x1", "kind": "owns", "weight": 4}, {"id": "x2", "kind": "owns"}]}),
        ),
        // Memberships with writes: a dimension added, a group added, a group removed and another added.
        defer(
            json!({"memberships": group("a", json!(["g", "k", "nobody"])), "changeEdges": [{"id": "k1", "kind": "reads"}]}),
        ),
        defer(
            json!({"memberships": group("b", json!(["p0"])), "nodes": [leaf("m", "p4d0f0")], "edges": [edge("m1", "m", "k")]}),
        ),
        defer(
            json!({"removeMemberships": [{"dimension": "team", "group": "a"}], "memberships": group("c", json!(["m"])),
            "removeEdges": ["m1"]}),
        ),
        // Memberships alone while a layout is pending, and a dimension removed.
        defer(json!({"memberships": group("d", json!(["g"]))})),
        defer(
            json!({"removeMemberships": [{"dimension": "team"}], "changeEdges": [{"id": "k1", "weight": 2}]}),
        ),
        // Refusals: nothing changes.
        defer(json!({"changeEdges": [{"id": "nobody", "kind": "uses"}]})),
        defer(json!({"changeEdges": [{"id": "k1", "kind": "uses"}, {"id": "k1", "kind": "owns"}]})),
        defer(json!({"removeEdges": ["k1"], "changeEdges": [{"id": "k1", "kind": "uses"}]})),
        defer(json!({"changeEdges": [{"id": "k1", "weight": 0}]})),
        defer(json!({"changeEdges": [{"id": "k1", "target": "nobody"}]})),
        defer(
            json!({"changeEdges": [{"id": "k1", "kind": "uses"}], "removeMemberships": [{"dimension": "nothing"}]}),
        ),
        defer(json!({"changeEdges": [{"id": "k1", "kind": "uses"}],
            "memberships": {"dimensions": [{"id": "d", "groups": [{"id": "z", "parent": "none"}]}]}})),
        defer(
            json!({"changeEdges": [{"id": "k1", "kind": "uses"}], "edges": [edge("k1", "k", "g")]}),
        ),
        // Ends changed beside a removed node: the copying path's (accepted or refused).
        defer(json!({"removeNodes": ["m"], "changeEdges": [{"id": "k1", "target": "p0d0f0s0"}]})),
        defer(json!({"removeNodes": ["k"], "changeEdges": [{"id": "x2", "target": "k"}]})),
        // And in place again, with a payload.
        json!({"op": "change", "layout": "defer", "scene": false,
            "patch": {"changeEdges": [{"id": "e2", "kind": "uses", "weight": 7}]},
            "payload": {"set": {"edges": {"e2": {"w": 7}}}}}),
        defer(
            json!({"changeEdges": [{"id": "e2", "source": "p0d0f0s0", "target": "p0d0f0s0"}], "removeEdges": ["e3"]}),
        ),
    ]
}

/// Whether the in-place path takes `request` (which the copying path accepted): everything but a memberships-only patch with no
/// layout pending (it needs none) and new ends beside a removed node.
fn takes(request: &Value, pending: bool) -> bool {
    let memberships_only = request["patch"]
        .as_object()
        .unwrap()
        .keys()
        .all(|k| k == "memberships" || k == "removeMemberships");
    pending || !memberships_only
}

fn edge_changes_equal_the_copying_twin(communities: usize) {
    let mut fast = session_with(communities);
    let mut fast4 = session_with(communities);
    let mut copy = session_with(communities);
    let payload =
        json!({"op": "payload", "set": {"edges": {"e0": {"w": 1}}, "nodes": {"ghost": {"a": 1}}}});
    for s in [&mut fast, &mut fast4] {
        s.run_value(&payload);
    }
    twin(&mut copy, &payload);
    let mut taken_writes = 0;
    let mut pending = false;
    for (step, request) in edge_change_script().into_iter().enumerate() {
        let before = TAKEN.with(std::cell::Cell::get);
        let a = fast.run_value(&request);
        let took = TAKEN.with(std::cell::Cell::get) - before;
        let a4 = fast4.run_value(&request);
        let b = twin(&mut copy, &request);
        assert_eq!(a, b, "step {step}: {request}");
        assert_eq!(a4, b, "four threads, step {step}");
        let expected = a["ok"] == true && takes(&request, pending);
        assert_eq!(took, usize::from(expected), "step {step}: {request}: {a}");
        taken_writes += took;
        pending |= a["ok"] == true;
        assert!(fast.chunked_whole().is_none(), "step {step}: flat");
        fast.verify_graph_ids()
            .unwrap_or_else(|e| panic!("step {step}: {e}"));
        let q = json!({"op": "content", "nodeIds": ["g", "ghost"], "edgeIds": ["e0", "e2", "x1"]});
        assert_eq!(
            fast.run_value(&q),
            copy.run_value(&q),
            "content, step {step}"
        );
        assert_eq!(
            memory_of(&mut fast),
            memory_of(&mut copy),
            "memory, step {step}"
        );
        if step % 5 == 4 {
            let expected = state_with(&mut copy, 1);
            assert_eq!(state_with(&mut fast, 1), expected, "step {step}");
            assert_eq!(
                state_with(&mut fast4, 4),
                expected,
                "four threads, step {step}"
            );
            pending = false;
        }
    }
    assert!(taken_writes >= 10, "in place: {taken_writes}");
    let last = state_with(&mut fast, 1);
    assert_eq!(last, state_with(&mut copy, 1));
    assert_eq!(state_with(&mut fast4, 4), last);
}

/// Acceptance (#528): `changeEdges` (kind, weight, ends) and memberships, alone and with removals and writes, on a flat session: the
/// answers of the copying path request by request (refusals included), and its snapshot, scene, rows and content after the layout,
/// at one thread and at four.
#[test]
fn edge_and_membership_changes_in_place_equal_the_copying_twin() {
    edge_changes_equal_the_copying_twin(0);
}

#[test]
fn edge_and_membership_changes_in_place_equal_the_copying_twin_without_divided_containers() {
    edge_changes_equal_the_copying_twin(40);
    with_kept_table(edge_and_membership_changes_in_place_equal_the_copying_twin);
}

/// A view with communities leaves edge changes to the copying path.
#[test]
fn edge_changes_are_left_to_the_copying_path_where_communities_are_made() {
    let mut fast = session_with(5);
    let mut copy = session_with(5);
    for (step, request) in edge_change_script().into_iter().enumerate() {
        let before = TAKEN.with(std::cell::Cell::get);
        assert_eq!(
            fast.run_value(&request),
            twin(&mut copy, &request),
            "step {step}"
        );
        if request["patch"].get("changeEdges").is_some() {
            assert_eq!(TAKEN.with(std::cell::Cell::get), before, "step {step}");
        }
    }
    assert_eq!(state(&mut fast), state(&mut copy));
}

/// Random streams of every write the flat in-place path takes, mixed, on edges and nodes that may be gone (refusals): the twin
/// agrees step by step and after the layout.
#[test]
fn random_streams_of_edge_and_membership_changes_equal_the_copying_twin() {
    let before = TAKEN.with(std::cell::Cell::get);
    for seed in 1..=8u64 {
        let mut rng = seed * 104_729;
        let mut next = |bound: usize| {
            rng = rng
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((rng >> 33) as usize) % bound
        };
        let mut fast = session_with(0);
        let mut copy = session_with(0);
        for step in 0..50 {
            let node = |next: &mut dyn FnMut(usize) -> usize| {
                if step > 0 && next(4) == 0 {
                    format!("a{}", next(step))
                } else {
                    format!("p{}d{}f{}s{}", next(12), next(2), next(2), next(6))
                }
            };
            let edge = |next: &mut dyn FnMut(usize) -> usize| {
                if step > 0 && next(3) == 0 {
                    format!("r{}", next(step))
                } else {
                    format!("e{}", next(60))
                }
            };
            let mut patch = serde_json::Map::new();
            for _ in 0..1 + next(3) {
                let (key, value) = match next(8) {
                    0 => (
                        "nodes",
                        json!([{"id": format!("a{step}"), "kind": "fn", "label": "a", "parentId": format!("p{}d0f0", next(12))}]),
                    ),
                    1 => (
                        "edges",
                        json!([{"id": format!("r{step}"), "kind": "calls", "source": node(&mut next), "target": node(&mut next)}]),
                    ),
                    2 => ("removeEdges", json!([edge(&mut next)])),
                    3 => ("removeNodes", json!([node(&mut next)])),
                    4 => (
                        "changeEdges",
                        json!([{"id": edge(&mut next), "kind": "uses", "weight": next(4)}]),
                    ),
                    5 => (
                        "changeEdges",
                        json!([{"id": edge(&mut next), "target": node(&mut next)}]),
                    ),
                    6 => (
                        "changeEdges",
                        json!([{"id": edge(&mut next), "source": node(&mut next), "target": node(&mut next)}]),
                    ),
                    _ => (
                        "memberships",
                        json!({"dimensions": [{"id": "t", "groups": [{"id": format!("g{}", next(3)), "members": [node(&mut next)]}]}]}),
                    ),
                };
                patch.insert(key.into(), value);
            }
            let request = defer(Value::Object(patch));
            let a = fast.run_value(&request);
            assert_eq!(
                a,
                twin(&mut copy, &request),
                "seed {seed} step {step}: {request}"
            );
            fast.verify_graph_ids()
                .unwrap_or_else(|e| panic!("seed {seed} step {step}: {e}"));
            if step % 10 == 9 {
                assert_eq!(
                    state(&mut fast),
                    state(&mut copy),
                    "seed {seed} step {step}"
                );
            }
        }
        assert_eq!(state(&mut fast), state(&mut copy), "seed {seed}");
    }
    let taken = TAKEN.with(std::cell::Cell::get) - before;
    assert!(taken > 100, "the in-place path ran: {taken}");
}

// ---- Removals and mixed groups beside communities (#528) ----

/// 27 packages of 2 directories of 2 files of 5 symbols: edges within a file (in a chain, and more), and between the first
/// symbols of packages in three groups of nine (a community holds 8 members at least). With `communities` 12 only the top
/// level (27 packages) is divided, and an edit inside a package touches no divided container.
fn local_graph() -> Value {
    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    let edge = |id: String, a: String, b: String| json!({"id": id, "kind": "calls", "source": a, "target": b});
    for p in 0..27 {
        nodes.push(json!({"id": format!("p{p}"), "kind": "package", "label": format!("p{p}")}));
        for d in 0..2 {
            nodes.push(json!({"id": format!("p{p}d{d}"), "kind": "dir", "label": "d", "parentId": format!("p{p}")}));
            for f in 0..2 {
                let fid = format!("p{p}d{d}f{f}");
                nodes.push(json!({"id": fid, "kind": "file", "label": fid, "parentId": format!("p{p}d{d}")}));
                for s in 0..5 {
                    let sid = format!("{fid}s{s}");
                    nodes.push(json!({"id": sid, "kind": "fn", "label": sid, "parentId": fid}));
                    if s > 0 {
                        edges.push(edge(
                            format!("{sid}-c"),
                            format!("{fid}s{}", s - 1),
                            sid.clone(),
                        ));
                        edges.push(edge(
                            format!("{sid}-m"),
                            sid.clone(),
                            format!("{fid}s{}", (s * 3) % 5),
                        ));
                    }
                }
            }
        }
    }
    for p in 0..27 {
        for k in 1..=4 {
            edges.push(edge(
                format!("far{p}-{k}"),
                format!("p{p}d0f0s0"),
                format!("p{}d0f0s0", p / 9 * 9 + (p % 9 + k) % 9),
            ));
        }
    }
    json!({"nodes": nodes, "edges": edges})
}

fn session_local() -> EngineSession {
    session_local_with(12)
}

/// `local_graph` with `communities`: with 12 the top level only is divided, with 4 every file (5 symbols) too.
fn session_local_with(communities: usize) -> EngineSession {
    let kept = KEPT.with(std::cell::Cell::get);
    let mut s = EngineSession::new();
    let a = s.run_value(
        &json!({"op": "import", "graph": local_graph(), "limit": if kept { 100 } else { 10000 }, "scene": false,
        "options": {"communities": communities, "levelOfDetail": {"depth": 1}, "liftEdges": true, "expectWrites": kept}}),
    );
    assert_eq!(a["ok"], true, "{a}");
    // One immediate write: the session keeps the structure of its source graph from then on.
    let a = s.run_value(&json!({"op": "patch", "layout": "now", "scene": false,
        "patch": {"changeNodes": [{"id": "p0d0f0s0", "label": "warm"}]}}));
    assert_eq!(a["ok"], true, "{a}");
    let snapshot = s.snapshot().unwrap();
    let structure = snapshot.structure.as_ref().expect("kept");
    assert!(
        structure.view.nodes.len() > structure.source.flat().nodes.len(),
        "the top level is divided: {} view nodes over {}",
        structure.view.nodes.len(),
        structure.source.flat().nodes.len()
    );
    s
}

/// The writes, and whether the in-place path takes each.
fn community_script() -> Vec<(Value, bool)> {
    let leaf =
        |id: &str, parent: &str| json!({"id": id, "kind": "fn", "label": id, "parentId": parent});
    let edge =
        |id: &str, a: &str, b: &str| json!({"id": id, "kind": "calls", "source": a, "target": b});
    vec![
        // Removals within files: edges, a symbol, two symbols (the first of a file has edges to other packages: below).
        (defer(json!({"removeEdges": ["p1d0f0s1-c"]})), true),
        (
            defer(json!({"removeEdges": ["p0d0f0s2-c", "p0d0f0s2-m"]})),
            true,
        ),
        (defer(json!({"removeNodes": ["p2d0f0s3"]})), true),
        (
            defer(json!({"removeNodes": ["p2d0f0s1", "p3d1f1s4"], "removeEdges": ["p4d0f0s1-c"]})),
            true,
        ),
        // A whole file, and then a directory: their containers are no divided ones.
        (defer(json!({"removeNodes": ["p5d0f1"]})), true),
        (defer(json!({"removeNodes": ["p6d1"]})), true),
        // Mixed: a symbol goes, one comes with edges; changes of nodes and edges (a weight that makes a new best connected node).
        (
            defer(
                json!({"removeNodes": ["p7d0f0s4"], "nodes": [leaf("g", "p7d0f0")], "edges": [edge("g1", "g", "p7d0f0s0"), edge("g2", "g", "g")],
            "changeNodes": [{"id": "p7d0f0s1", "label": "renamed"}]}),
            ),
            true,
        ),
        (
            defer(json!({"changeEdges": [{"id": "g1", "weight": 90}]})),
            true,
        ),
        (
            defer(
                json!({"changeEdges": [{"id": "g1", "weight": null}, {"id": "p8d0f0s1-c", "weight": 40, "kind": "uses"}]}),
            ),
            true,
        ),
        (
            defer(
                json!({"changeEdges": [{"id": "g1", "target": "p7d0f1s0"}], "removeEdges": ["g2"]}),
            ),
            true,
        ),
        // The best connected node goes.
        (
            defer(
                json!({"removeNodes": ["g"], "changeNodes": [{"id": "p7d0f0s1", "label": "again"}]}),
            ),
            true,
        ),
        (
            defer(
                json!({"memberships": {"dimensions": [{"id": "t", "groups": [{"id": "a", "members": ["p1d0f0s0"]}]}]},
            "removeEdges": ["p9d0f0s1-c"]}),
            ),
            true,
        ),
        // The top level is divided: a link between packages, a new or removed node there, is the copying path's.
        (defer(json!({"removeEdges": ["far0-1"]})), false),
        (defer(json!({"removeNodes": ["p10d0f0s0"]})), false),
        (defer(json!({"removeNodes": ["p11"]})), false),
        (
            defer(json!({"changeEdges": [{"id": "far1-1", "weight": 7}]})),
            false,
        ),
        (
            defer(
                json!({"removeEdges": ["p1d0f0s2-c"], "nodes": [{"id": "top", "kind": "package", "label": "top"}]}),
            ),
            false,
        ),
        // Refusals.
        (defer(json!({"removeNodes": ["nobody"]})), false),
        (defer(json!({"removeEdges": ["p1d0f0s1-c"]})), false),
        // And in place again.
        (defer(json!({"removeEdges": ["p1d0f0s3-c"]})), true),
        (defer(json!({"nodes": [leaf("h", "p2d0f0")]})), true),
        (defer(json!({"removeNodes": ["h"]})), true),
    ]
}

fn removals_beside_communities_equal_the_copying_twin_body() {
    let mut fast = session_local();
    let mut fast4 = session_local();
    let mut copy = session_local();
    for (step, (request, takes)) in community_script().into_iter().enumerate() {
        let before = TAKEN.with(std::cell::Cell::get);
        let a = fast.run_value(&request);
        let took = TAKEN.with(std::cell::Cell::get) - before;
        let a4 = fast4.run_value(&request);
        let b = twin(&mut copy, &request);
        assert_eq!(a, b, "step {step}: {request}");
        assert_eq!(a4, b, "four threads, step {step}");
        assert_eq!(took, usize::from(takes), "step {step}: {request}: {a}");
        fast.verify_graph_ids()
            .unwrap_or_else(|e| panic!("step {step}: {e}"));
        if step % 4 == 3 {
            let expected = state_with(&mut copy, 1);
            assert_eq!(state_with(&mut fast, 1), expected, "step {step}");
            assert_eq!(
                state_with(&mut fast4, 4),
                expected,
                "four threads, step {step}"
            );
        }
    }
    let last = state_with(&mut fast, 1);
    assert_eq!(last, state_with(&mut copy, 1));
    assert_eq!(state_with(&mut fast4, 4), last);
}

/// Acceptance (#528): on a session with communities, removals, mixed groups and changed edges that touch no divided container are
/// taken in place and give the answers of the copying path, the labels of the communities included; the others are left to it.
#[test]
fn removals_beside_communities_equal_the_copying_twin() {
    removals_beside_communities_equal_the_copying_twin_body();
    with_kept_table(removals_beside_communities_equal_the_copying_twin_body);
}

#[test]
fn random_streams_beside_communities_equal_the_copying_twin() {
    let before = TAKEN.with(std::cell::Cell::get);
    for seed in 1..=8u64 {
        let mut rng = seed * 15_485_863;
        let mut next = |bound: usize| {
            rng = rng
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((rng >> 33) as usize) % bound
        };
        let mut fast = session_local();
        let mut copy = session_local();
        for step in 0..50 {
            let file = format!("p{}d{}f{}", next(12), next(2), next(2));
            let patch = match next(8) {
                0 => {
                    json!({"removeEdges": [format!("{file}s{}-{}", 1 + next(4), if next(2) == 0 { "c" } else { "m" })]})
                }
                1 => json!({"removeNodes": [format!("{file}s{}", next(5))]}),
                2 => json!({"removeNodes": [file]}),
                3 => json!({"removeNodes": [format!("{file}s{}", next(5))],
                    "nodes": [{"id": format!("a{step}"), "kind": "fn", "label": "a", "parentId": file}],
                    "edges": [{"id": format!("r{step}"), "kind": "calls", "source": format!("a{step}"), "target": format!("{file}s{}", next(5))}]}),
                4 => {
                    json!({"changeEdges": [{"id": format!("{file}s{}-c", 1 + next(4)), "weight": next(60)}]})
                }
                5 => {
                    json!({"changeEdges": [{"id": format!("{file}s{}-m", 1 + next(4)), "target": format!("{file}s{}", next(5))}],
                    "changeNodes": [{"id": format!("{file}s{}", next(5)), "label": format!("l{step}")}]})
                }
                6 => json!({"removeEdges": [format!("far{}-{}", next(12), 1 + next(3))]}),
                _ => {
                    json!({"edges": [{"id": format!("e{step}"), "kind": "calls", "source": format!("{file}s{}", next(5)), "target": format!("{file}s{}", next(5))}]})
                }
            };
            let request = defer(patch);
            assert_eq!(
                fast.run_value(&request),
                twin(&mut copy, &request),
                "seed {seed} step {step}: {request}"
            );
            fast.verify_graph_ids()
                .unwrap_or_else(|e| panic!("seed {seed} step {step}: {e}"));
            if step % 10 == 9 {
                assert_eq!(
                    state(&mut fast),
                    state(&mut copy),
                    "seed {seed} step {step}"
                );
            }
        }
        assert_eq!(state(&mut fast), state(&mut copy), "seed {seed}");
    }
    let taken = TAKEN.with(std::cell::Cell::get) - before;
    assert!(taken > 100, "the in-place path ran: {taken}");
}

// ---- Moves and new edge ends beside removals that touch divided containers (#1239) ----

/// The whole-graph path: neither the write in place nor the incremental copying path (what `twin` leaves on).
fn whole(s: &mut EngineSession, request: &Value) -> Value {
    incremental::disable_for_tests(true);
    let a = twin(s, request);
    incremental::disable_for_tests(false);
    a
}

/// How a write was staged: in place, on the incremental copying path, and the containers the latter clustered.
fn counts() -> (usize, usize, usize) {
    (
        TAKEN.with(std::cell::Cell::get),
        incremental::TAKEN.with(std::cell::Cell::get),
        incremental::CLUSTERED.with(std::cell::Cell::get),
    )
}

/// Groups of moves, removals and new edge ends on `local_graph` (27 packages: the top level is divided), with the number of
/// containers whose communities they make again; `None`: a refusal, or a group the whole-graph path keeps.
fn divided_script() -> Vec<(Value, Option<usize>)> {
    let leaf =
        |id: &str, parent: &str| json!({"id": id, "kind": "fn", "label": id, "parentId": parent});
    let to = |id: &str, parent: &str| json!({"id": id, "parentId": parent});
    vec![
        // Moves and removals between packages, new ends of far edges: the top level is made again, once.
        (
            defer(
                json!({"changeNodes": [to("p1d0f0s0", "p2d0f0"), to("p3d0f0", "p4d1")], "removeNodes": ["p5d0f0s0", "p6d1"],
                "changeEdges": [{"id": "far1-1", "source": "p7d0f0s0", "target": "p8d0f0s0"}]}),
            ),
            Some(1),
        ),
        // The old parent goes, the moved node stays; an edge leaves a removed node and stays, another ends at one and goes
        // with it.
        (
            defer(
                json!({"changeNodes": [to("p9d0f0s0", "p10d1f0")], "removeNodes": ["p9d0f0", "p11d0f0s0"],
                "changeEdges": [{"id": "p9d0f0s1-c", "source": "p9d1f0s0", "target": "p12d0f0s0"},
                    {"id": "far12-1", "target": "p11d0f0s0"}]}),
            ),
            Some(1),
        ),
        // A node to the top, a new package, a removed one, edges at added nodes.
        (
            defer(
                json!({"changeNodes": [{"id": "p13d0f0s0", "parentId": null}], "removeNodes": ["p14"],
                "nodes": [{"id": "top", "kind": "package", "label": "top"}, leaf("t", "top")],
                "changeEdges": [{"id": "far15-1", "source": "t"}]}),
            ),
            Some(1),
        ),
        // A removed id comes back in the same group.
        (
            defer(
                json!({"changeNodes": [to("p17d0f0s0", "p18d0f0")], "removeNodes": ["p19d0f0s0"],
                "nodes": [leaf("p19d0f0s0", "p20d0f0")]}),
            ),
            Some(1),
        ),
        // Into a removed node, and into a removed id that comes back: the moved node goes with the old one (the whole-graph
        // path's).
        (
            defer(json!({"changeNodes": [to("p21d0f0s0", "p21d0f1")], "removeNodes": ["p21d0f1"]})),
            None,
        ),
        (
            defer(
                json!({"changeNodes": [to("p22d0f0s0", "p22d0f1")], "removeNodes": ["p22d0f1"],
                "nodes": [leaf("p22d0f1", "p22d0")]}),
            ),
            None,
        ),
        // A bad weight of an edge that goes is not judged: accepted, by the whole-graph path.
        (
            defer(
                json!({"changeEdges": [{"id": "p25d0f0s1-c", "weight": 0}], "removeNodes": ["p25d0f0s0"]}),
            ),
            None,
        ),
        // Refusals.
        (
            defer(json!({"changeNodes": [to("p23", "p23d0f0")], "removeNodes": ["p24"]})),
            None,
        ),
        (
            defer(json!({"changeNodes": [to("p23d0", "nowhere")], "removeNodes": ["p24"]})),
            None,
        ),
        (
            defer(json!({"changeNodes": [to("p23d0", "p24d0")], "removeNodes": ["nobody"]})),
            None,
        ),
        (
            defer(json!({"changeNodes": [to("p23d0", "p24d0")], "removeNodes": ["p23d0"]})),
            None,
        ),
        (
            defer(
                json!({"changeEdges": [{"id": "far2-1", "source": "nobody"}], "removeNodes": ["p24d0f0s0"]}),
            ),
            None,
        ),
        (
            defer(
                json!({"changeEdges": [{"id": "far23-1", "weight": 0, "target": "p1d0f0s0"}], "removeNodes": ["p24d0f0s0"]}),
            ),
            None,
        ),
    ]
}

/// Acceptance (#1239): such groups take the incremental copying path, not the whole-graph one, make the communities again only
/// where members or links changed, and answer as the whole-graph path does, refusals included, for one and four threads.
#[test]
fn groups_on_divided_containers_equal_the_whole_graph_path() {
    let mut fast = session_local();
    let mut fast4 = session_local();
    let mut copy = session_local();
    for (step, (request, clustered)) in divided_script().into_iter().enumerate() {
        let before = counts();
        let a = fast.run_value(&request);
        let after = counts();
        let a4 = fast4.run_value(&request);
        let b = whole(&mut copy, &request);
        assert_eq!(a, b, "step {step}: {request}");
        assert_eq!(a4, b, "four threads, step {step}");
        assert_eq!(after.0, before.0, "step {step}: not an in-place group");
        assert_eq!(
            after.1 - before.1,
            usize::from(clustered.is_some()),
            "step {step}: {request}: {a}"
        );
        if let Some(clustered) = clustered {
            assert_eq!(a["ok"], true, "step {step}: {a}");
            assert_eq!(after.2 - before.2, clustered, "step {step}: {request}");
        }
        fast.verify_graph_ids()
            .unwrap_or_else(|e| panic!("step {step}: {e}"));
        let expected = state_with(&mut copy, 1);
        assert_eq!(state_with(&mut fast, 1), expected, "step {step}: {request}");
        assert_eq!(
            state_with(&mut fast4, 4),
            expected,
            "four threads, step {step}"
        );
    }
}

/// Acceptance (#1239): where many containers are divided (every file, and the top level), a group makes the communities of the
/// containers it changes only.
#[test]
fn only_the_changed_divided_containers_are_clustered_again() {
    let mut fast = session_local_with(4);
    let mut copy = session_local_with(4);
    let request = defer(
        json!({"changeNodes": [{"id": "p1d0f0s0", "parentId": "p2d0f0"}], "removeNodes": ["p3d0f0s0"],
        "changeEdges": [{"id": "far4-1", "source": "p5d0f0s0"}]}),
    );
    let before = counts();
    let a = fast.run_value(&request);
    let after = counts();
    assert_eq!(a["ok"], true, "{a}");
    assert_eq!(a, whole(&mut copy, &request));
    assert_eq!(after.1 - before.1, 1, "the incremental path ran");
    // Of 109 divided containers: the file that gains a symbol and the top level (the files that lose one are no more divided).
    assert_eq!(after.2 - before.2, 2);
    assert_eq!(state(&mut fast), state(&mut copy));
}

/// Acceptance (#1239): random groups of moves, removals, new ends and additions beside divided containers, against the
/// whole-graph path, for one and four threads.
#[test]
fn random_streams_on_divided_containers_equal_the_whole_graph_path() {
    let start = counts();
    let mut groups = 0;
    for seed in 1..=6u64 {
        // The last two seeds: every file is divided too.
        let communities = if seed > 4 { 4 } else { 12 };
        let mut rng = seed * 49_979_687;
        let mut next = |bound: usize| {
            rng = rng
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((rng >> 33) as usize) % bound
        };
        let mut fast = session_local_with(communities);
        let mut fast4 = session_local_with(communities);
        let mut copy = session_local_with(communities);
        for step in 0..40 {
            let node = |next: &mut dyn FnMut(usize) -> usize| {
                let p = next(27);
                match next(8) {
                    0 => format!("p{p}"),
                    1 => format!("p{p}d{}", next(2)),
                    2 => format!("p{p}d{}f{}", next(2), next(2)),
                    3 if step > 0 => format!("a{}", next(step)),
                    _ => format!("p{p}d{}f{}s{}", next(2), next(2), next(5)),
                }
            };
            let edge = |next: &mut dyn FnMut(usize) -> usize| match next(3) {
                0 if step > 0 => format!("r{}", next(step)),
                1 => format!("far{}-{}", next(27), 1 + next(4)),
                _ => format!("p{}d{}f{}s{}-c", next(27), next(2), next(2), 1 + next(4)),
            };
            let moved = node(&mut next);
            let parent = if next(10) == 0 {
                Value::Null
            } else {
                json!(node(&mut next))
            };
            let mut patch = json!({"changeNodes": [{"id": moved, "parentId": parent}],
                "removeNodes": [node(&mut next)],
                "changeEdges": [{"id": edge(&mut next), "source": node(&mut next)}]});
            if next(2) == 0 {
                patch["nodes"] = json!([{"id": format!("a{step}"), "kind": "fn", "label": "a", "parentId": node(&mut next)}]);
            }
            if next(2) == 0 {
                patch["edges"] = json!([{"id": format!("r{step}"), "kind": "calls", "source": node(&mut next), "target": node(&mut next)}]);
            }
            if next(3) == 0 {
                patch["removeEdges"] = json!([edge(&mut next)]);
            }
            let request = defer(patch);
            groups += 1;
            let a = fast.run_value(&request);
            let a4 = fast4.run_value(&request);
            let b = whole(&mut copy, &request);
            assert_eq!(a, b, "seed {seed} step {step}: {request}");
            assert_eq!(a4, b, "four threads, seed {seed} step {step}");
            fast.verify_graph_ids()
                .unwrap_or_else(|e| panic!("seed {seed} step {step}: {e}"));
            if step % 8 == 7 {
                let expected = state_with(&mut copy, 1);
                assert_eq!(
                    state_with(&mut fast, 1),
                    expected,
                    "seed {seed} step {step}"
                );
                assert_eq!(
                    state_with(&mut fast4, 4),
                    expected,
                    "seed {seed} step {step}"
                );
            }
        }
    }
    let taken = counts().1 - start.1;
    assert!(
        taken * 4 > groups,
        "the incremental path ran: {taken} of {groups} groups"
    );
}

// ---- Moves and new edge ends beside removals (#1220) ----

/// The writes of `changeNodes` with `parentId`, alone and beside removals, changed edges and additions, refusals included, with
/// whether the in-place path takes each.
fn move_script() -> Vec<(Value, bool)> {
    let leaf =
        |id: &str, parent: &str| json!({"id": id, "kind": "fn", "label": id, "parentId": parent});
    let to = |id: &str, parent: &str| json!({"id": id, "parentId": parent});
    let edge =
        |id: &str, a: &str, b: &str| json!({"id": id, "kind": "calls", "source": a, "target": b});
    let moves = |list: Value| defer(json!({"changeNodes": list}));
    vec![
        // A leaf to another file; a file with its symbols to another package; a node to the top and back under a leaf.
        (moves(json!([to("p1d0f0s0", "p2d0f0")])), true),
        (moves(json!([to("p3d0f0", "p4d1")])), true),
        (
            moves(json!([{"id": "p5d0f0s1", "parentId": null, "label": "top", "kind": "method"}])),
            true,
        ),
        (moves(json!([to("p5d0f0s1", "p5d0f0s0")])), true),
        // The last child leaves a container (it is one no more), and comes back.
        (moves(json!([to("p5d0f0s1", "p5d0f0")])), true),
        // To the same parent: nothing moves.
        (moves(json!([to("p1d0f0s1", "p1d0f0")])), true),
        // Two moves that depend on each other.
        (
            moves(json!([to("p6d0f0", "p6d1f1"), to("p6d1f1", "p7d0")])),
            true,
        ),
        // Refusals: below itself, itself, two that make a cycle, an unknown parent, an unknown node, twice.
        (moves(json!([to("p6d1f1", "p6d0f0s0")])), false),
        (moves(json!([to("p8d0", "p8d0")])), false),
        (moves(json!([to("p8", "p9d0"), to("p9", "p8d0")])), false),
        (moves(json!([to("p1d0f0s1", "nowhere")])), false),
        (moves(json!([to("nobody", "p1d0f0")])), false),
        (
            moves(json!([to("p1d0f0s1", "p2"), to("p1d0f0s1", "p3")])),
            false,
        ),
        // A move beside removals: the old parent goes and the moved node stays.
        (
            defer(json!({"changeNodes": [to("p9d0f0s0", "p9d1f0")], "removeNodes": ["p9d0f0"]})),
            true,
        ),
        // Into a removed container: the node would go with it (the copying path's).
        (
            defer(json!({"changeNodes": [to("p9d1f0s0", "p9d1f1")], "removeNodes": ["p9d1f1"]})),
            false,
        ),
        // A change of the node that the removal takes: refused by name, left to the copying path below it.
        (
            defer(
                json!({"changeNodes": [to("p10d0f0s0", "p11d0f0")], "removeNodes": ["p10d0f0s0"]}),
            ),
            false,
        ),
        // Moves with additions below the moved node, edges and removed edges.
        (
            defer(
                json!({"changeNodes": [to("p10d0f0", "p11d0")], "nodes": [leaf("m", "p10d0f0"), leaf("n", "m")],
                "edges": [edge("mn", "m", "n"), edge("nm", "n", "m"), edge("mm", "m", "m"), edge("mm2", "m", "m")],
                "removeEdges": ["e1"]}),
            ),
            true,
        ),
        // New ends beside removed nodes: an edge leaves a removed node and stays.
        (
            defer(
                json!({"changeEdges": [{"id": "mn", "source": "p1d1f0s0", "target": "p1d1f0s1", "weight": 4}], "removeNodes": ["m"]}),
            ),
            true,
        ),
        // A new end at a removed node is the copying path's.
        (
            defer(
                json!({"changeEdges": [{"id": "mn", "source": "p1d1f1s0"}], "removeNodes": ["p1d1f1s0"]}),
            ),
            false,
        ),
        // New ends at added nodes beside removals are too.
        (
            defer(
                json!({"changeEdges": [{"id": "e3", "source": "o"}], "nodes": [leaf("o", "p1d1f0")], "removeNodes": ["p1d1f0s5"]}),
            ),
            false,
        ),
        // Without removals they are taken.
        (
            defer(
                json!({"changeEdges": [{"id": "e3", "source": "q"}], "nodes": [leaf("q", "p1d1f0")]}),
            ),
            true,
        ),
        // Moved, re-ended and removed in one group, with weight changes.
        (
            defer(
                json!({"changeNodes": [to("q", "p2d0f0"), {"id": "p2d0f0s1", "label": "l", "parentId": "p3"}],
                "changeEdges": [{"id": "e3", "weight": 7, "target": "q"}], "removeNodes": ["p2d1"], "removeEdges": ["e2"]}),
            ),
            true,
        ),
    ]
}

/// A triangle holds no children: a shape change to one, and a child under one, are the whole-graph path's, which refuses.
fn shaped_moves() -> Vec<(Value, bool)> {
    vec![
        (
            defer(json!({"changeNodes": [{"id": "p11d0f0s0", "shape": "triangle"}]})),
            false,
        ),
        (
            defer(json!({"changeNodes": [{"id": "p11d0f0s1", "parentId": "p11d0f0s0"}]})),
            false,
        ),
    ]
}

fn moves_equal_the_copying_twin(communities: usize) {
    let mut fast = session_with(communities);
    let mut fast4 = session_with(communities);
    let mut copy = session_with(communities);
    for (step, (request, takes)) in move_script().into_iter().chain(shaped_moves()).enumerate() {
        let before = TAKEN.with(std::cell::Cell::get);
        let a = fast.run_value(&request);
        let took = TAKEN.with(std::cell::Cell::get) - before;
        let a4 = fast4.run_value(&request);
        let b = twin(&mut copy, &request);
        assert_eq!(a, b, "step {step}: {request}");
        assert_eq!(a4, b, "four threads, step {step}");
        assert_eq!(took, usize::from(takes), "step {step}: {request}: {a}");
        fast.verify_graph_ids()
            .unwrap_or_else(|e| panic!("step {step}: {e}"));
        // A write the copying path took may leave no structure behind (the whole-graph path): the layout makes it again.
        if !takes || step % 3 == 2 {
            let expected = state_with(&mut copy, 1);
            assert_eq!(state_with(&mut fast, 1), expected, "step {step}: {request}");
            assert_eq!(
                state_with(&mut fast4, 4),
                expected,
                "four threads, step {step}"
            );
        }
    }
    let last = state_with(&mut fast, 1);
    assert_eq!(last, state_with(&mut copy, 1));
    assert_eq!(state_with(&mut fast4, 4), last);
}

/// Acceptance (#1220): on a session without communities, moves and new ends beside removals are taken in place and give the answers
/// of the copying path (refusals too) and the same snapshot, scene, rows and content after the layout, for one and four threads.
#[test]
fn moves_in_place_equal_the_copying_twin_in_a_flat_session() {
    moves_equal_the_copying_twin(0);
    with_kept_table(|| moves_equal_the_copying_twin(0));
}

/// Acceptance (#1220): the same with `communities` where no container is divided.
#[test]
fn moves_in_place_equal_the_copying_twin_without_divided_containers() {
    moves_equal_the_copying_twin(40);
}

/// Acceptance (#1220): with a divided top level, a move within a package is taken in place (the communities and their labels are the
/// copying path's); a move between packages, into or out of the top level, is left to it.
#[test]
fn moves_beside_communities_equal_the_copying_twin() {
    let to = |id: &str, parent: &str| json!({"id": id, "parentId": parent});
    let moves = |list: Value| defer(json!({"changeNodes": list}));
    let script = [
        (moves(json!([to("p1d0f0s1", "p1d1f0")])), true),
        (moves(json!([to("p1d1f1", "p1d0")])), true),
        (moves(json!([to("p2d0f0s0", "p2d0f1")])), true),
        // A leaf that holds a child is a container.
        (moves(json!([to("p3d0f0s1", "p3d0f0s2")])), true),
        (
            defer(
                json!({"changeNodes": [to("p4d0f0s0", "p4d1f1")], "removeNodes": ["p4d0f0"],
                "changeEdges": [{"id": "p5d0f0s1-c", "source": "p5d0f0s4", "weight": 50}]}),
            ),
            true,
        ),
        (moves(json!([to("p6d0f0s1", "p7d0f0")])), false),
        (moves(json!([{"id": "p8d0f0s0", "parentId": null}])), false),
        (moves(json!([to("p9d1", "p10")])), false),
        (moves(json!([to("p11d1", "nowhere")])), false),
        (moves(json!([to("p11d1", "p11d1f0")])), false),
    ];
    let mut fast = session_local();
    let mut copy = session_local();
    for (step, (request, takes)) in script.into_iter().enumerate() {
        let before = TAKEN.with(std::cell::Cell::get);
        let a = fast.run_value(&request);
        let took = TAKEN.with(std::cell::Cell::get) - before;
        assert_eq!(a, twin(&mut copy, &request), "step {step}: {request}");
        assert_eq!(took, usize::from(takes), "step {step}: {request}: {a}");
        fast.verify_graph_ids()
            .unwrap_or_else(|e| panic!("step {step}: {e}"));
        if step % 3 == 2 {
            assert_eq!(state(&mut fast), state(&mut copy), "step {step}");
        }
    }
    assert_eq!(state(&mut fast), state(&mut copy));
}

/// Acceptance (#1220): random groups of moves, new ends, removals and additions, on flat sessions and beside communities.
#[test]
fn random_streams_of_moves_equal_the_copying_twin() {
    for (communities, seeds) in [(0, 8u64), (40, 3), (12, 4)] {
        let before = TAKEN.with(std::cell::Cell::get);
        for seed in 1..=seeds {
            let mut rng = seed * 32_452_843 + communities as u64;
            let mut next = |bound: usize| {
                rng = rng
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                ((rng >> 33) as usize) % bound
            };
            // With `communities` 12 the graph of `local_graph` (its top level divided).
            let (mut fast, mut copy) = if communities == 12 {
                (session_local(), session_local())
            } else {
                (session_with(communities), session_with(communities))
            };
            for step in 0..60 {
                let node = |next: &mut dyn FnMut(usize) -> usize| {
                    let p = next(5);
                    match next(8) {
                        0 => format!("p{p}"),
                        1 => format!("p{p}d{}", next(2)),
                        2 => format!("p{p}d{}f{}", next(2), next(2)),
                        3 if step > 0 => format!("a{}", next(step)),
                        _ => format!("p{p}d{}f{}s{}", next(2), next(2), next(5)),
                    }
                };
                let edge = |next: &mut dyn FnMut(usize) -> usize| {
                    if step > 0 && next(3) == 0 {
                        format!("r{}", next(step))
                    } else if communities == 12 {
                        format!("p{}d{}f{}s{}-c", next(5), next(2), next(2), 1 + next(4))
                    } else {
                        format!("e{}", next(60))
                    }
                };
                let mut patch = serde_json::Map::new();
                for _ in 0..1 + next(3) {
                    let (key, value) = match next(8) {
                        0..=2 => {
                            let parent = if next(12) == 0 {
                                Value::Null
                            } else {
                                json!(node(&mut next))
                            };
                            (
                                "changeNodes",
                                json!([{"id": node(&mut next), "parentId": parent}]),
                            )
                        }
                        3 => (
                            "changeEdges",
                            json!([{"id": edge(&mut next), "target": node(&mut next)}]),
                        ),
                        4 => ("removeNodes", json!([node(&mut next)])),
                        5 => (
                            "nodes",
                            json!([{"id": format!("a{step}"), "kind": "fn", "label": "a", "parentId": node(&mut next)}]),
                        ),
                        6 => (
                            "edges",
                            json!([{"id": format!("r{step}"), "kind": "calls", "source": node(&mut next), "target": node(&mut next)}]),
                        ),
                        _ => ("removeEdges", json!([edge(&mut next)])),
                    };
                    patch.insert(key.into(), value);
                }
                let request = defer(Value::Object(patch));
                let a = fast.run_value(&request);
                assert_eq!(
                    a,
                    twin(&mut copy, &request),
                    "communities {communities} seed {seed} step {step}: {request}"
                );
                fast.verify_graph_ids().unwrap_or_else(|e| {
                    panic!("communities {communities} seed {seed} step {step}: {e}")
                });
                if step % 15 == 14 {
                    assert_eq!(
                        state(&mut fast),
                        state(&mut copy),
                        "communities {communities} seed {seed} step {step}"
                    );
                }
            }
            assert_eq!(state(&mut fast), state(&mut copy), "seed {seed}");
        }
        let taken = TAKEN.with(std::cell::Cell::get) - before;
        assert!(taken > 20, "communities {communities}: {taken} in place");
    }
}

/// Side fix (#1220): the rules of triangles and polygons are refused on every path, whether the session keeps a structure or not
/// (the incremental and in-place paths did not check them).
#[test]
fn a_cornered_shape_holds_no_children_on_any_path() {
    // A flat session, one with communities and a bounded view (its writes edit the whole graph).
    for (communities, limit) in [(0, 10000), (40, 10000), (0, 100)] {
        let mut s = EngineSession::new();
        let a = s.run_value(&json!({"op": "import", "graph": graph(), "limit": limit, "scene": false,
            "options": {"communities": communities, "levelOfDetail": {"depth": 1}, "liftEdges": true}}));
        assert_eq!(a["ok"], true, "{a}");
        let a = s.run_value(&defer(
            json!({"changeNodes": [{"id": "p11d0f0s0", "shape": "triangle"}]}),
        ));
        assert_eq!(a["ok"], true, "{a}");
        state(&mut s);
        for refused in [
            json!({"changeNodes": [{"id": "p11d0f0s1", "parentId": "p11d0f0s0"}]}),
            json!({"nodes": [{"id": "kid", "kind": "fn", "label": "kid", "parentId": "p11d0f0s0"}]}),
            json!({"changeNodes": [{"id": "p11d0f0", "shape": "triangle"}]}),
            json!({"nodes": [{"id": "flat", "kind": "fn", "label": "f", "shape": "polygon"}]}),
        ] {
            for layout in ["defer", "now"] {
                let a = s.run_value(
                    &json!({"op": "patch", "layout": layout, "scene": false, "patch": refused}),
                );
                assert_eq!(a["ok"], false, "{layout} {refused}: {a}");
                state(&mut s);
            }
        }
    }
}

// ---- Ports, edge ports and buses (#1220) ----

/// Six boxes with two files each of four symbols; every first symbol has a port, edges between the boxes are bound to them, and two
/// buses, one of edges and one with taps.
fn hanging_graph() -> Value {
    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    let mut ports = Vec::new();
    let mut edge_ports = Vec::new();
    for p in 0..6 {
        nodes.push(json!({"id": format!("p{p}"), "kind": "box", "label": format!("p{p}")}));
        for f in 0..2 {
            let file = format!("p{p}f{f}");
            nodes.push(
                json!({"id": file, "kind": "file", "label": file, "parentId": format!("p{p}")}),
            );
            for s in 0..4 {
                let id = format!("{file}s{s}");
                nodes.push(json!({"id": id, "kind": "fn", "label": id, "parentId": file}));
                if s > 0 {
                    edges.push(json!({"id": format!("{id}-c"), "kind": "calls", "source": format!("{file}s{}", s - 1), "target": id}));
                }
            }
            ports.push(json!({"id": format!("{file}-out"), "nodeId": format!("{file}s0"), "side": "right", "offset": 0.5}));
            ports.push(json!({"id": format!("{file}-in"), "nodeId": format!("{file}s0"), "side": "left", "offset": 0.5}));
        }
    }
    for p in 0..6 {
        let (a, b) = (format!("p{p}f0"), format!("p{}f1", (p + 1) % 6));
        let id = format!("far{p}");
        edges.push(json!({"id": id, "kind": "calls", "source": format!("{a}s0"), "target": format!("{b}s0")}));
        edge_ports.push(json!({"edgeId": id, "sourcePort": format!("{a}-out"), "targetPort": format!("{b}-in")}));
    }
    let tap =
        |n: &str| json!({"edge": format!("tap-{n}"), "node": n, "toBus": true, "kind": "connects"});
    json!({"nodes": nodes, "edges": edges, "ports": ports, "edgePorts": edge_ports, "buses": [
        {"id": "trunk", "edges": ["far0", "far1"]},
        {"id": "can", "label": "CAN", "edges": [], "taps": [tap("p0f0s1"), tap("p3f0s1"), tap("p5f1s2")]}]})
}

/// The writes on a graph with ports and buses, and whether the in-place path takes each.
fn hanging_script() -> Vec<(Value, bool)> {
    let leaf =
        |id: &str, parent: &str| json!({"id": id, "kind": "fn", "label": id, "parentId": parent});
    let edge =
        |id: &str, a: &str, b: &str| json!({"id": id, "kind": "calls", "source": a, "target": b});
    vec![
        (
            defer(json!({"nodes": [leaf("g", "p1f0"), leaf("h", "p1f0")],
                "edges": [edge("gh", "g", "h"), edge("hg", "h", "g"), edge("gg", "g", "g"), edge("gh2", "g", "h")]})),
            true,
        ),
        (
            defer(
                json!({"memberships": {"dimensions": [{"id": "t", "groups": [{"id": "a", "members": ["g"]}]}]}}),
            ),
            // Memberships alone, with the patch above pending (with nothing pending the plain path answers it).
            true,
        ),
        (
            defer(
                json!({"changeNodes": [{"id": "g", "label": "renamed"}, {"id": "p2f0s0", "kind": "method"}]}),
            ),
            true,
        ),
        (
            defer(json!({"changeEdges": [{"id": "far2", "weight": 5}]})),
            true,
        ),
        // Removals: a bound edge (its binding and bus membership go), a node with ports and a tap.
        (defer(json!({"removeEdges": ["far0"]})), true),
        (defer(json!({"removeNodes": ["p0f0s1"]})), true),
        (defer(json!({"removeNodes": ["p2f0s0", "h"]})), true),
        (defer(json!({"removeNodes": ["p5"]})), true),
        // An edge and a node removed and added again under the same ids.
        (
            defer(json!({"removeEdges": ["far3"], "removeNodes": ["p3f0s1"],
                "edges": [edge("p3f0s1-c", "p3f0s0", "p3f0s1")], "nodes": [leaf("p3f0s1", "p3f0")]})),
            true,
        ),
        // The last members of the buses go: the buses go.
        (
            defer(json!({"removeEdges": ["far1"], "removeNodes": ["p3f0s1"]})),
            true,
        ),
        (
            defer(json!({"changeNodes": [{"id": "p1f0s1", "parentId": "p1f1"}]})),
            true,
        ),
        // New ends move bindings and bus members: the copying path's.
        (
            defer(json!({"changeEdges": [{"id": "far4", "target": "p4f0s1"}]})),
            false,
        ),
        // A bound edge removed and added again under its id keeps its binding, which the new ends must match: left to the
        // copying path, which refuses other ends.
        (
            defer(json!({"removeEdges": ["far3"], "edges": [edge("far3", "p0f0s0", "p4f1s0")]})),
            false,
        ),
        // Refusals.
        (defer(json!({"removeEdges": ["far0"]})), false),
        (defer(json!({"nodes": [leaf("g", "p1f0")]})), false),
        // A write of the copying path leaves no structure behind on such a graph (the whole-graph path); one laid out at once
        // makes it again, and the next write is in place.
        (
            json!({"op": "patch", "layout": "now", "scene": false, "patch": {"changeNodes": [{"id": "g", "label": "again"}]}}),
            false,
        ),
        (defer(json!({"nodes": [leaf("k", "p1f0")]})), true),
    ]
}

fn hanging_session(graph: Value, communities: usize) -> EngineSession {
    let mut s = EngineSession::new();
    let a = s.run_value(
        &json!({"op": "import", "graph": graph, "limit": 10000, "scene": false,
        "options": {"communities": communities, "levelOfDetail": {"depth": 1}, "liftEdges": true}}),
    );
    assert_eq!(a["ok"], true, "{a}");
    // One immediate write: the session keeps the structure of its source graph from then on.
    let a = s.run_value(&json!({"op": "patch", "layout": "now", "scene": false,
        "patch": {"changeNodes": [{"id": "p0f0s0", "label": "warm"}]}}));
    assert_eq!(a["ok"], true, "{a}");
    s
}

/// Acceptance (#1220): writes on a graph with ports, edge ports and buses are taken in place and give the answers, snapshot, scene
/// and rows of the copying path, for one thread and four; new ends and refusals are left to it.
#[test]
fn writes_on_ports_and_buses_in_place_equal_the_copying_twin() {
    for communities in [0, 40] {
        let mut fast = hanging_session(hanging_graph(), communities);
        let mut fast4 = hanging_session(hanging_graph(), communities);
        let mut copy = hanging_session(hanging_graph(), communities);
        for (step, (request, takes)) in hanging_script().into_iter().enumerate() {
            let before = TAKEN.with(std::cell::Cell::get);
            let a = fast.run_value(&request);
            let took = TAKEN.with(std::cell::Cell::get) - before;
            let a4 = fast4.run_value(&request);
            let b = twin(&mut copy, &request);
            assert_eq!(a, b, "step {step}: {request}");
            assert_eq!(a4, b, "four threads, step {step}");
            assert_eq!(took, usize::from(takes), "step {step}: {request}: {a}");
            fast.verify_graph_ids()
                .unwrap_or_else(|e| panic!("step {step}: {e}"));
            // A write of the copying path may leave no structure behind: the layout makes it again.
            if !takes || step % 3 == 2 {
                let expected = state_with(&mut copy, 1);
                assert_eq!(state_with(&mut fast, 1), expected, "step {step}: {request}");
                assert_eq!(
                    state_with(&mut fast4, 4),
                    expected,
                    "four threads, step {step}"
                );
            }
        }
        let last = state_with(&mut fast, 1);
        assert_eq!(last, state_with(&mut copy, 1));
        assert_eq!(state_with(&mut fast4, 4), last);
    }
}

/// Acceptance (#1220): forwards name nodes below their port's node, so a removal or a move beside them is the copying path's, which
/// refuses what breaks one; other writes are taken in place.
#[test]
fn removals_beside_forwards_are_left_to_the_copying_path() {
    let mut graph = hanging_graph();
    graph["ports"].as_array_mut().unwrap().push(
        json!({"id": "box", "nodeId": "p1", "side": "right", "offset": 0.5,
            "forwards": [{"node": "p1f0s0", "port": "p1f0-out"}]}),
    );
    let mut fast = hanging_session(graph.clone(), 0);
    let mut copy = hanging_session(graph, 0);
    for (request, takes) in [
        (
            defer(json!({"nodes": [{"id": "g", "kind": "fn", "label": "g", "parentId": "p1f1"}]})),
            true,
        ),
        (defer(json!({"removeNodes": ["p1f0s0"]})), false),
        (
            defer(json!({"changeNodes": [{"id": "p1f0s0", "parentId": "p2f0"}]})),
            false,
        ),
        (defer(json!({"removeNodes": ["p4f0s1"]})), false),
    ] {
        let before = TAKEN.with(std::cell::Cell::get);
        let a = fast.run_value(&request);
        assert_eq!(a, twin(&mut copy, &request), "{request}");
        assert_eq!(
            TAKEN.with(std::cell::Cell::get) - before,
            usize::from(takes),
            "{request}"
        );
        assert_eq!(state(&mut fast), state(&mut copy), "{request}");
    }
}

/// Acceptance (#1220): random streams of removals, additions and changes on a graph with ports and buses.
#[test]
fn random_streams_on_ports_and_buses_equal_the_copying_twin() {
    let before = TAKEN.with(std::cell::Cell::get);
    for seed in 1..=8u64 {
        let mut rng = seed * 49_979_687;
        let mut next = |bound: usize| {
            rng = rng
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((rng >> 33) as usize) % bound
        };
        let communities = if seed % 2 == 0 { 0 } else { 40 };
        let mut fast = hanging_session(hanging_graph(), communities);
        let mut copy = hanging_session(hanging_graph(), communities);
        for step in 0..40 {
            let file = format!("p{}f{}", next(6), next(2));
            let node = format!("{file}s{}", next(4));
            let edge = if next(3) == 0 {
                format!("far{}", next(6))
            } else {
                format!("{file}s{}-c", 1 + next(3))
            };
            let patch = match next(7) {
                0 => json!({"removeEdges": [edge]}),
                1 => json!({"removeNodes": [node]}),
                2 => {
                    json!({"removeNodes": [node], "nodes": [{"id": node, "kind": "fn", "label": "back", "parentId": file}]})
                }
                3 => {
                    json!({"removeEdges": [edge], "edges": [{"id": edge, "kind": "calls", "source": node, "target": file}]})
                }
                4 => {
                    json!({"edges": [{"id": format!("r{step}"), "kind": "calls", "source": node, "target": file}]})
                }
                5 => json!({"changeEdges": [{"id": edge, "weight": next(5)}]}),
                _ => json!({"changeNodes": [{"id": node, "parentId": file}]}),
            };
            let request = defer(patch);
            assert_eq!(
                fast.run_value(&request),
                twin(&mut copy, &request),
                "seed {seed} step {step}: {request}"
            );
            fast.verify_graph_ids()
                .unwrap_or_else(|e| panic!("seed {seed} step {step}: {e}"));
            if step % 8 == 7 {
                assert_eq!(
                    state(&mut fast),
                    state(&mut copy),
                    "seed {seed} step {step}"
                );
            }
        }
        assert_eq!(state(&mut fast), state(&mut copy), "seed {seed}");
    }
    let taken = TAKEN.with(std::cell::Cell::get) - before;
    assert!(taken > 80, "the in-place path ran: {taken}");
}
