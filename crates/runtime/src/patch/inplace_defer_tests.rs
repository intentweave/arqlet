//! Tests of deferred writes in place on the unbounded path (#528, provisional): a `layout: "defer"` write to a session whose view has
//! communities edits the snapshot's source graph and structure where they stand (`fast::Detached`) instead of copying them and
//! building the structure again (`incremental::apply`). The twin is the same session with the path switched off
//! (`engine_session::disable_in_place_defer_for_tests`): the copying path. Both give, request by request, the same answers (a refusal
//! included), and after the next layout the same snapshot, scene, rows and content.
use super::fast::TAKEN;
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

fn session_with(communities: usize) -> EngineSession {
    let mut s = EngineSession::new();
    let a = s.run_value(
        &json!({"op": "import", "graph": graph(), "limit": 10000, "scene": false,
        "options": {"communities": communities, "levelOfDetail": {"depth": 1}, "liftEdges": true}}),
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
            json!({"changeNodes": [{"id": "g", "label": "renamed", "kind": "method"}, {"id": "h", "shape": "ellipse"}]}),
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
