//! Tests of node writes on chunks on the unbounded path (ADR 0053, slice 4; #521, #528, #580): a deferred write to an unbounded
//! session edits the whole graph in chunks (`EngineSession::enter_chunks`, `bounded::apply`) and the flat source graph is made
//! again by the first request that reads it. The twin is the same session with the chunks switched off
//! (`engine_session::disable_chunks_for_tests`): the whole-graph path of deferred writes. Both give, request by request, the same
//! answers (a refusal included), and after the next layout the same snapshot, scene, rows and content.
use super::bounded_tests::{graph, write, Rng};
use crate::engine_session::{disable_chunks_for_tests, set_chunk_after_for_tests, EngineSession};
use serde_json::{json, Value};

/// A session whose deferred writes start the chunks with the first one (the switch point has a test of its own).
pub(super) fn session(g: &Value, extra: Value) -> EngineSession {
    set_chunk_after_for_tests(0);
    let mut s = EngineSession::new();
    // The port and track passes (on by default since 0.21) are off: these tests pin the mechanics of a write, and the passes cost
    // about twelve times the layout of a view of 1000 nodes (the tests ran 35 minutes with them, on a loaded machine).
    let mut request = json!({"op": "import", "graph": g, "limit": 10000, "scene": false,
        "options": {"alignPorts": false, "spreadPorts": false, "separateTracks": false, "keepPortsOffCorners": false}});
    for (k, v) in extra.as_object().unwrap() {
        if k == "options" {
            for (name, value) in v.as_object().unwrap() {
                request["options"][name] = value.clone();
            }
        } else {
            request[k] = v.clone();
        }
    }
    let a = s.run_value(&request);
    assert_eq!(a["ok"], true, "{a}");
    assert!(s.snapshot().unwrap().full_graph.is_none(), "unbounded");
    // One immediate write: the session keeps the structure of its source graph from then on (an import leaves none), which the
    // chunked path builds on.
    let root = g["nodes"][0]["id"].clone();
    let a = s.run_value(&json!({"op": "patch", "layout": "now", "scene": false,
        "patch": {"nodes": [{"id": "warm", "kind": "fn", "label": "warm", "parentId": root}]}}));
    assert_eq!(a["ok"], true, "{a}");
    s
}

/// The answer of the chunked session: the same as the flat twin's, with nothing added (the recommendations of ADR 0054, S1, are
/// opt-in).
pub(super) fn chunked_run(s: &mut EngineSession, request: &Value) -> Value {
    s.run_value(request)
}

pub(super) fn flat_twin(s: &mut EngineSession, request: &Value) -> Value {
    disable_chunks_for_tests(true);
    let a = s.run_value(request);
    disable_chunks_for_tests(false);
    a
}

/// The state after the next layout: the snapshot, the scene, the rows and the content.
pub(super) fn state(s: &mut EngineSession) -> Value {
    let layout = s.run_value(&json!({"op": "layout", "scene": false}));
    assert_eq!(layout["ok"], true, "{layout}");
    assert!(s.chunked_whole().is_none(), "the layout made the flat form");
    let exported = s.run_value(&json!({"op": "export"}));
    let scene = s.run_value(&json!({"op": "scene"}));
    let rows = s.run_value(&json!({"op": "exportRows", "limit": 100000}));
    let content = s.run_value(&json!({"op": "content"}));
    json!({"snapshot": exported, "scene": scene, "rows": rows, "content": content})
}

/// What a deferred session answers to the reads that need no layout.
fn reads(s: &mut EngineSession) -> Vec<Value> {
    // The queries first: they read the whole graph in chunks (the rows make the flat source graph).
    let mut out = Vec::new();
    #[cfg(feature = "query")]
    {
        out.push(s.run_value(&json!({"op": "query", "query": "MATCH (n) RETURN count(n) AS n"})));
        out.push(s.run_value(
            &json!({"op": "query", "query": "MATCH (a)-[e]->(b) RETURN a.id, b.id ORDER BY e.id"}),
        ));
    }
    // Content and payload read the whole graph in chunks too (they do not make the flat form).
    out.push(s.run_value(&json!({"op": "content"})));
    out.push(s.run_value(
        &json!({"op": "payload", "set": {"nodes": {"zz": {"uid": 0}}}, "scene": false}),
    ));
    out.push(s.run_value(&json!({"op": "exportRows", "limit": 10000})));
    out
}

fn small() -> Value {
    json!({
        "nodes": [
            {"id": "a", "kind": "dir", "label": "a"},
            {"id": "b", "kind": "dir", "label": "b"},
            {"id": "c", "kind": "dir", "label": "c", "parentId": "a"},
            {"id": "d", "kind": "fn", "label": "d", "parentId": "c"},
            {"id": "e", "kind": "fn", "label": "e", "parentId": "c"},
            {"id": "f", "kind": "fn", "label": "f", "parentId": "b"}
        ],
        "edges": [
            {"id": "e1", "kind": "calls", "source": "d", "target": "e"},
            {"id": "e2", "kind": "calls", "source": "e", "target": "d"},
            {"id": "e3", "kind": "calls", "source": "d", "target": "d"},
            {"id": "e4", "kind": "calls", "source": "d", "target": "f"},
            {"id": "e5", "kind": "calls", "source": "d", "target": "f"},
            {"id": "e6", "kind": "calls", "source": "f", "target": null}
        ]
    })
}

/// The patches of the scripted twin: cycles, self-loops, parallel edges, unresolved edges, removal of a node with a subtree and the
/// edges at it, removal followed by adding the same id again, changes of kind, label, shape and parent.
fn script() -> Vec<Value> {
    let defer =
        |patch: Value| json!({"op": "patch", "patch": patch, "layout": "defer", "scene": false});
    vec![
        defer(json!({"nodes": [
            {"id": "g", "kind": "fn", "label": "g", "parentId": "c"},
            {"id": "h", "kind": "dir", "label": "h", "parentId": "b"},
            {"id": "i", "kind": "fn", "label": "i", "parentId": "h"}],
            "edges": [
            {"id": "e7", "kind": "calls", "source": "g", "target": "i"},
            {"id": "e8", "kind": "calls", "source": "i", "target": "g"},
            {"id": "e9", "kind": "calls", "source": "g", "target": "g"},
            {"id": "e10", "kind": "calls", "source": "g", "target": "i"},
            {"id": "e11", "kind": "calls", "source": "i"}]})),
        defer(json!({"changeNodes": [
            {"id": "d", "label": "renamed", "kind": "method"},
            {"id": "i", "shape": "ellipse"}, {"id": "f", "parentId": "h"}]})),
        defer(json!({"changeEdges": [{"id": "e4", "weight": 3}]})),
        defer(json!({"removeNodes": ["c"]})),
        defer(
            json!({"nodes": [{"id": "c", "kind": "dir", "label": "c again", "parentId": "b"}],
            "edges": [{"id": "e1", "kind": "calls", "source": "c", "target": "f"}]}),
        ),
        defer(json!({"removeNodes": ["h"], "removeEdges": ["e4"]})),
        defer(
            json!({"nodes": [{"id": "h", "kind": "fn", "label": "h again"}],
            "edges": [{"id": "e12", "kind": "calls", "source": "h", "target": "c"}]}),
        ),
        // A refused write leaves everything as it was (an existing id, a missing parent, a missing end).
        defer(json!({"nodes": [{"id": "h", "kind": "fn", "label": "twice"}]})),
        defer(json!({"nodes": [{"id": "z", "kind": "fn", "label": "z", "parentId": "nowhere"}]})),
        defer(
            json!({"edges": [{"id": "e13", "kind": "calls", "source": "h", "target": "nobody"}]}),
        ),
        // A patch that the chunked path leaves to the whole-graph path (a move beside a removal).
        defer(json!({"removeNodes": ["f"], "changeNodes": [{"id": "h", "parentId": "b"}]})),
        defer(json!({"nodes": [{"id": "k", "kind": "fn", "label": "k", "parentId": "a"}]})),
        // A parent cycle (refused), an edge to a node that was removed (refused or kept as unresolved, as the flat path does), and
        // the removed node added again.
        defer(json!({"changeNodes": [{"id": "a", "parentId": "d"}]})),
        defer(json!({"removeNodes": ["k"]})),
        defer(json!({"edges": [{"id": "e14", "kind": "calls", "source": "h", "target": "k"}]})),
        defer(json!({"nodes": [{"id": "k", "kind": "fn", "label": "k again", "parentId": "b"}]})),
    ]
}

/// Acceptance (#521, #528): the scripted deferred writes on the chunked source and on the whole flat graph are byte-identical, in
/// the answers, in the reads that need no layout, and in the snapshot, scene, rows and content after the next layout.
#[test]
fn deferred_node_writes_on_chunks_equal_the_flat_twin() {
    let mut chunked_steps = 0;
    for options in [
        json!({}),
        json!({"options": {"levelOfDetail": {"depth": 1}}}),
    ] {
        let mut fast = session(&small(), options.clone());
        let mut flat = session(&small(), options);
        for (step, request) in script().into_iter().enumerate() {
            let a = chunked_run(&mut fast, &request);
            let b = flat_twin(&mut flat, &request);
            assert_eq!(a, b, "step {step}: {request}");
            chunked_steps += usize::from(fast.chunked_whole().is_some());
            fast.verify_graph_ids()
                .unwrap_or_else(|e| panic!("step {step}: {e}"));
            // A read of the rows makes the flat source graph; the writes after it start the chunks again.
            if step % 4 == 3 {
                assert_eq!(reads(&mut fast), reads(&mut flat), "step {step}");
                assert_eq!(state(&mut fast), state(&mut flat), "step {step}");
            }
        }
        assert_eq!(state(&mut fast), state(&mut flat));
    }
    assert!(chunked_steps > 8, "the chunked path ran: {chunked_steps}");
}

/// The twin on streams of random writes of every shape the bounded path knows (removals, moves, changed ends, memberships,
/// refusals), deferred and not, with `change` and a payload: the answers and the states agree, and the id tables follow.
#[test]
fn random_streams_of_writes_on_chunks_equal_the_flat_twin() {
    let mut chunked_steps = 0;
    for seed in 1..=10u64 {
        let n = 60;
        let g = graph(n, 4, n * 2, seed);
        let mut fast = session(&g, json!({}));
        let mut flat = session(&g, json!({}));
        let mut rng = Rng(seed * 7919);
        for step in 0..90 {
            let request = write(&mut rng, step, n);
            let a = chunked_run(&mut fast, &request);
            let b = flat_twin(&mut flat, &request);
            assert_eq!(a, b, "seed {seed} step {step}: {request}");
            chunked_steps += usize::from(fast.chunked_whole().is_some());
            fast.verify_graph_ids()
                .unwrap_or_else(|e| panic!("seed {seed} step {step}: {e}: {request}"));
            if step % 9 == 8 {
                assert_eq!(
                    reads(&mut fast),
                    reads(&mut flat),
                    "seed {seed} step {step}"
                );
                assert_eq!(
                    state(&mut fast),
                    state(&mut flat),
                    "seed {seed} step {step}"
                );
            }
        }
        assert_eq!(state(&mut fast), state(&mut flat), "seed {seed}");
        fast.verify_query_index().unwrap();
    }
    assert!(chunked_steps > 100, "the chunked path ran: {chunked_steps}");
}

/// Many deferred writes over many revisions while an older revision is held: the held one is unchanged whatever the writes did,
/// and the chunks it shares with the writer are copied only where a write touches them.
#[test]
fn deferred_writes_beside_a_held_revision_leave_it_alone() {
    let n = 3000;
    let g = graph(n, 4, n * 2, 5);
    let mut fast = session(&g, json!({}));
    let mut flat = session(&g, json!({}));
    let defer =
        |patch: Value| json!({"op": "patch", "patch": patch, "layout": "defer", "scene": false});
    let first =
        defer(json!({"nodes": [{"id": "w0", "kind": "fn", "label": "w0", "parentId": "r0"}]}));
    assert_eq!(chunked_run(&mut fast, &first), flat_twin(&mut flat, &first));
    let held = fast
        .chunked_whole()
        .expect("chunked after a deferred write");
    let text = serde_json::to_string(&held).unwrap();
    for step in 1..30 {
        let patch = match step % 4 {
            0 => {
                json!({"nodes": [{"id": format!("w{step}"), "kind": "fn", "label": "w", "parentId": "r1"}],
                "edges": [{"id": format!("we{step}"), "kind": "calls", "source": format!("w{step}"), "target": "n7"}]})
            }
            1 => {
                json!({"changeNodes": [{"id": format!("n{}", step * 40), "label": format!("l{step}")}]})
            }
            2 => json!({"removeNodes": [format!("w{}", step - 2)]}),
            _ => {
                json!({"nodes": [{"id": format!("w{}", step - 3), "kind": "fn", "label": "again", "parentId": "r2"}]})
            }
        };
        let request = defer(patch);
        let (a, b) = (
            chunked_run(&mut fast, &request),
            flat_twin(&mut flat, &request),
        );
        assert_eq!(a, b, "step {step}: {request}");
        assert_eq!(
            serde_json::to_string(&held).unwrap(),
            text,
            "step {step}: the held revision changed"
        );
        fast.verify_graph_ids()
            .unwrap_or_else(|e| panic!("step {step}: {e}"));
    }
    // A write at the end of the lists copies the last chunk and shares every other.
    let before = fast.chunked_whole().expect("still chunked");
    let last = defer(
        json!({"nodes": [{"id": "tail", "kind": "fn", "label": "t", "parentId": "r3"}],
        "edges": [{"id": "tail_e", "kind": "calls", "source": "tail", "target": "n9"}]}),
    );
    assert_eq!(chunked_run(&mut fast, &last), flat_twin(&mut flat, &last));
    let now = fast.chunked_whole().expect("still chunked");
    assert!(before.nodes().chunk_count() >= 3 && before.edges().chunk_count() >= 3);
    assert!(now.nodes().shared_chunks(before.nodes()) + 1 >= now.nodes().chunk_count());
    assert!(now.edges().shared_chunks(before.edges()) + 1 >= now.edges().chunk_count());
    assert_eq!(state(&mut fast), state(&mut flat));
}

/// A write that takes the chunked state, then a write with `layout: now`, then deferred ones again: the states agree throughout.
#[test]
fn alternating_deferred_and_immediate_writes_agree() {
    let g = graph(80, 4, 160, 3);
    let mut fast = session(&g, json!({}));
    let mut flat = session(&g, json!({}));
    for step in 0..24 {
        let layout = if step % 3 == 2 { "now" } else { "defer" };
        let request = json!({"op": "patch", "layout": layout, "scene": false, "patch": {
            "nodes": [{"id": format!("x{step}"), "kind": "fn", "label": "x", "parentId": format!("r{}", step % 4)}],
            "edges": [{"id": format!("xe{step}"), "kind": "calls", "source": format!("x{step}"), "target": format!("n{}", step)}]}});
        let (a, b) = (
            chunked_run(&mut fast, &request),
            flat_twin(&mut flat, &request),
        );
        assert_eq!(a, b, "step {step}");
        assert_eq!(
            fast.chunked_whole().is_some(),
            layout == "defer",
            "step {step}"
        );
    }
    assert_eq!(state(&mut fast), state(&mut flat));
}

/// The switch (ADR 0053, slice 4): the first deferred writes of a stretch take the flat path, the chunks start after them, and a
/// layout (or any other read of the source graph) ends the stretch. Both regimes and the switch point give the twin's answers
/// and states, for stretches of every length around the point.
#[test]
fn the_chunks_start_after_a_few_flat_deferred_writes_and_agree_with_the_twin() {
    let g = graph(80, 4, 160, 3);
    let mut fast = session(&g, json!({}));
    let mut flat = session(&g, json!({}));
    set_chunk_after_for_tests(4);
    let mut n = 0;
    for stretch in [1usize, 2, 4, 5, 6, 12, 1, 5] {
        for i in 0..stretch {
            n += 1;
            let request = json!({"op": "patch", "layout": "defer", "scene": false, "patch": {
                "nodes": [{"id": format!("x{n}"), "kind": "fn", "label": "x", "parentId": format!("r{}", n % 4)}],
                "edges": [{"id": format!("xe{n}"), "kind": "calls", "source": format!("x{n}"), "target": format!("n{}", n % 50)}]}});
            let (a, b) = (
                chunked_run(&mut fast, &request),
                flat_twin(&mut flat, &request),
            );
            assert_eq!(a, b, "stretch {stretch}, write {i}");
            // Four writes stay flat; the fifth and the ones after it are on chunks.
            assert_eq!(
                fast.chunked_whole().is_some(),
                i >= 4,
                "stretch {stretch}, write {i}"
            );
            fast.verify_graph_ids().unwrap();
        }
        assert_eq!(reads(&mut fast), reads(&mut flat), "stretch {stretch}");
        assert_eq!(state(&mut fast), state(&mut flat), "stretch {stretch}");
    }
    // A removal at the switch point.
    for i in 0..6 {
        let patch = if i == 4 {
            json!({"removeNodes": ["x1"]})
        } else {
            json!({"nodes": [{"id": format!("y{i}"), "kind": "fn", "label": "y", "parentId": "r1"}]})
        };
        let request = json!({"op": "patch", "layout": "defer", "scene": false, "patch": patch});
        assert_eq!(
            chunked_run(&mut fast, &request),
            flat_twin(&mut flat, &request),
            "write {i}"
        );
    }
    assert_eq!(state(&mut fast), state(&mut flat));
}

/// #824: a ping (`changesSince` of a change the log cannot have) is O(1): it leaves the chunked source as it is instead of making
/// the flat graph (O(N)), and the real `changesSince` answers as before.
#[test]
fn changes_since_does_not_end_a_chunk_stretch() {
    let g = graph(80, 4, 160, 3);
    let mut s = session(&g, json!({}));
    set_chunk_after_for_tests(2);
    for n in 0..4 {
        let request = json!({"op": "patch", "layout": "defer", "scene": false, "patch": {
            "nodes": [{"id": format!("p{n}"), "kind": "fn", "label": "x", "parentId": "r1"}]}});
        assert_eq!(s.run_value(&request)["ok"], true);
    }
    assert!(s.chunked_whole().is_some());
    let ping = s.run_value(&json!({"op": "changesSince", "sequence": u64::MAX >> 12}));
    assert_eq!(ping["ok"], false);
    assert!(
        s.chunked_whole().is_some(),
        "a ping must not flatten the source"
    );
    let log = s.run_value(&json!({"op": "changesSince", "sequence": 0}));
    assert_eq!(log["ok"], true);
    assert!(s.chunked_whole().is_some());
}

/// A refused write does not count toward the stretch (it changed nothing), and it makes no chunks (the plan is asked before the copy),
/// however many refusals come at the point where the chunks would start.
#[test]
fn refused_deferred_writes_do_not_count_toward_the_stretch() {
    let g = graph(80, 4, 160, 3);
    let mut s = session(&g, json!({}));
    set_chunk_after_for_tests(4);
    let refused = json!({"op": "patch", "layout": "defer", "scene": false, "patch": {
        "nodes": [{"id": "r0", "kind": "fn", "label": "again", "parentId": "r1"}]}});
    let valid = |i: usize| {
        json!({"op": "patch", "layout": "defer", "scene": false, "patch": {
        "nodes": [{"id": format!("v{i}"), "kind": "fn", "label": "v", "parentId": "r1"}]}})
    };
    for _ in 0..4 {
        assert_eq!(s.run_value(&refused)["ok"], false);
    }
    assert_eq!(s.run_value(&valid(0))["ok"], true);
    assert!(s.chunked_whole().is_none(), "the first valid write is flat");
    // Four valid flat writes, then refusals at the point where the chunks would start.
    for i in 1..4 {
        assert_eq!(s.run_value(&valid(i))["ok"], true);
    }
    for _ in 0..5 {
        assert_eq!(s.run_value(&refused)["ok"], false);
        assert!(s.chunked_whole().is_none(), "a refusal leaves no chunks");
    }
    // The refusals counted for nothing: the next valid write is the fifth of the stretch and makes the chunks.
    assert_eq!(s.run_value(&valid(4))["ok"], true);
    assert!(s.chunked_whole().is_some());
    for i in 5..8 {
        assert_eq!(s.run_value(&valid(i))["ok"], true);
    }
    // Refusals while chunked leave them as they are and count for nothing.
    for _ in 0..3 {
        assert_eq!(s.run_value(&refused)["ok"], false);
        assert!(s.chunked_whole().is_some());
    }
}

/// A reader that holds the chunked whole graph (a published revision) does not send the writes after it through the copying path
/// (`stage_bounded`, which makes the flat form of the whole graph): they go through `plan` and `apply` beside it, as without it.
#[test]
fn a_held_revision_does_not_send_writes_through_the_copying_path() {
    let g = graph(200, 4, 400, 3);
    let mut s = session(&g, json!({}));
    let calls = || crate::patch::STAGE_BOUNDED_CALLS.with(std::cell::Cell::get);
    let write = |s: &mut EngineSession, i: usize| {
        let r = s.run_value(
            &json!({"op": "patch", "layout": "defer", "scene": false, "patch": {
            "nodes": [{"id": format!("h{i}"), "kind": "fn", "label": "h", "parentId": "r1"}]}}),
        );
        assert_eq!(r["ok"], true, "{r}");
    };
    write(&mut s, 0);
    let before = calls();
    let _held = s.read_revision();
    for i in 1..12 {
        write(&mut s, i);
        assert!(s.chunked_whole().is_some());
    }
    assert_eq!(
        calls(),
        before,
        "the copying path ran beside a held revision"
    );
}

// Tombstones (#778): a removal on the chunked source marks entries dead and leaves the positions alone. The twin is the flat path.

fn defer(patch: Value) -> Value {
    json!({"op": "patch", "patch": patch, "layout": "defer", "scene": false})
}

/// What the session holds as tombstones now (nodes, edges); `(0, 0)` when it is not chunked.
pub(super) fn tombstones(s: &EngineSession) -> (usize, usize) {
    s.chunked_whole()
        .map_or((0, 0), |g| (g.nodes().dead_len(), g.edges().dead_len()))
}

/// A graph for removals: containers with descendants (`a` > `c` > `d`, `e`; `b` > `f`), a cycle (`d` and `e`), a self-loop (`d`),
/// parallel edges (`e4`, `e5` from `d` to `f`) and an unresolved edge, and more nodes to remove in numbers.
fn removal_graph() -> Value {
    let mut g = small();
    for i in 0..12 {
        g["nodes"].as_array_mut().unwrap().push(
            json!({"id": format!("m{i}"), "kind": "fn", "label": format!("m{i}"), "parentId": if i % 3 == 0 { "b" } else { "a" }}),
        );
        g["edges"].as_array_mut().unwrap().push(
            json!({"id": format!("me{i}"), "kind": "calls", "source": format!("m{i}"), "target": format!("m{}", (i + 1) % 12)}),
        );
        g["edges"].as_array_mut().unwrap().push(
            json!({"id": format!("mf{i}"), "kind": "calls", "source": format!("m{i}"), "target": "d"}),
        );
    }
    g
}

/// Acceptance (#778): removals on the chunked source (single nodes on a cycle, with a self-loop and with parallel edges at them,
/// containers with their descendants, several at once, an id added again, a second removal of the added id, an edge removed beside)
/// give the twin's answers, reads and states, with tombstones in the chunks in between and the id tables agreeing with them.
#[test]
fn removals_as_tombstones_equal_the_flat_twin() {
    let mut fast = session(&removal_graph(), json!({}));
    let mut flat = session(&removal_graph(), json!({}));
    let held = {
        let first =
            defer(json!({"nodes": [{"id": "q0", "kind": "fn", "label": "q", "parentId": "b"}]}));
        assert_eq!(chunked_run(&mut fast, &first), flat_twin(&mut flat, &first));
        fast.chunked_whole().expect("chunked")
    };
    let held_text = serde_json::to_string(&held).unwrap();
    let script = vec![
        // A node on the cycle, with the self-loop and a parallel edge at it, and the edges of the others at it.
        defer(json!({"removeNodes": ["d"]})),
        // A container with its descendants (`e` is below `c`).
        defer(json!({"removeNodes": ["c"]})),
        // Several at once, one of them a container.
        defer(json!({"removeNodes": ["m1", "m2", "b"]})),
        // Removed ids added again: `d` and `c`, and edges of the same ids as ones that went with them.
        defer(json!({"nodes": [
            {"id": "d", "kind": "fn", "label": "d again", "parentId": "a"},
            {"id": "c", "kind": "dir", "label": "c again"}],
            "edges": [{"id": "e1", "kind": "calls", "source": "d", "target": "c"},
            {"id": "e3", "kind": "calls", "source": "d", "target": "d"}]})),
        // Removed a second time (the same id, another position), with an edge the last write added.
        defer(json!({"removeNodes": ["d"], "removeEdges": ["e1"]})),
        // Refusals: an id that is gone, one that is there, an end that went, an edge that went.
        defer(json!({"removeNodes": ["m1"]})),
        defer(json!({"nodes": [{"id": "a", "kind": "fn", "label": "twice"}]})),
        defer(json!({"edges": [{"id": "ex", "kind": "calls", "source": "m2", "target": "a"}]})),
        defer(json!({"removeEdges": ["e2"]})),
        defer(json!({"changeNodes": [{"id": "e", "label": "gone"}]})),
        // A node moved under another, which is removed with it.
        defer(json!({"changeNodes": [{"id": "m4", "parentId": "c"}]})),
        defer(json!({"removeNodes": ["c"]})),
        // New nodes and edges after the removals, and the removal of a node added since.
        defer(
            json!({"nodes": [{"id": "n1", "kind": "fn", "label": "n1", "parentId": "a"},
            {"id": "n2", "kind": "fn", "label": "n2", "parentId": "n1"}],
            "edges": [{"id": "ne1", "kind": "calls", "source": "n1", "target": "n2"},
            {"id": "ne2", "kind": "calls", "source": "n2", "target": "m5"}]}),
        ),
        defer(json!({"removeNodes": ["n1"]})),
        defer(json!({"removeNodes": ["m5", "m6", "m7", "m8", "m9", "m10", "m11", "m0"]})),
    ];
    let mut with_tombstones = 0;
    for (step, request) in script.into_iter().enumerate() {
        let a = chunked_run(&mut fast, &request);
        let b = flat_twin(&mut flat, &request);
        assert_eq!(a, b, "step {step}: {request}");
        with_tombstones += usize::from(tombstones(&fast) != (0, 0));
        fast.verify_graph_ids()
            .unwrap_or_else(|e| panic!("step {step}: {e}"));
        assert_eq!(
            serde_json::to_string(&held).unwrap(),
            held_text,
            "step {step}: the held revision changed"
        );
        if step % 3 == 2 {
            // Reads that ask the session to compact, and the writes after them start tombstoning again.
            assert_eq!(reads(&mut fast), reads(&mut flat), "step {step}");
            assert_eq!(state(&mut fast), state(&mut flat), "step {step}");
        }
    }
    assert!(
        with_tombstones >= 6,
        "tombstones were held: {with_tombstones}"
    );
    assert_eq!(state(&mut fast), state(&mut flat));
}

/// The memory answer counts the tombstones (their strings, records and bits stay until the lists are compact) and its categories
/// still add up to the total.
#[test]
fn tombstones_count_in_the_memory_breakdown() {
    let mut s = session(&removal_graph(), json!({}));
    let sum = |m: &Value| -> u64 {
        m["breakdown"]
            .as_object()
            .unwrap()
            .values()
            .map(|v| v.as_u64().unwrap())
            .sum()
    };
    let first = defer(json!({"nodes": [{"id": "q", "kind": "fn", "label": "q", "parentId": "a"}]}));
    assert_eq!(s.run_value(&first)["ok"], true);
    let before = s.run_value(&json!({"op": "memory"}));
    assert_eq!(sum(&before), before["total"].as_u64().unwrap());
    assert!(before.get("tombstones").is_none());
    let a = s.run_value(&defer(json!({"removeNodes": ["c", "m1", "m2"]})));
    assert_eq!(a["ok"], true, "{a}");
    assert!(tombstones(&s).0 >= 3);
    let after = s.run_value(&json!({"op": "memory"}));
    assert_eq!(sum(&after), after["total"].as_u64().unwrap(), "{after}");
    assert!(after["tombstones"]["nodes"].as_u64().unwrap() >= 3);
    assert!(after["tombstones"]["edges"].as_u64().unwrap() >= 1);
    // The removed entries are still in the chunks, so the weight did not fall.
    assert!(after["total"].as_u64().unwrap() >= before["total"].as_u64().unwrap());
    // A read that needs the lists compact drops them: the answer no longer lists tombstones.
    let _ = s.run_value(&json!({"op": "exportRows", "limit": 100}));
    let compact = s.run_value(&json!({"op": "memory"}));
    assert!(compact.get("tombstones").is_none());
    assert_eq!(sum(&compact), compact["total"].as_u64().unwrap());
}

/// Removal at the switch point (the chunks start with the removal itself, or the removal is the write before them) and after it.
#[test]
fn removals_at_the_switch_point_equal_the_flat_twin() {
    for removal_at in [0usize, 3, 4, 5, 6] {
        let g = removal_graph();
        let mut fast = session(&g, json!({}));
        let mut flat = session(&g, json!({}));
        set_chunk_after_for_tests(4);
        for i in 0..8 {
            let patch = if i == removal_at {
                json!({"removeNodes": ["c", "m3"]})
            } else if i == removal_at + 2 {
                json!({"nodes": [{"id": "c", "kind": "dir", "label": "back"}]})
            } else {
                json!({"nodes": [{"id": format!("y{i}"), "kind": "fn", "label": "y", "parentId": "a"}]})
            };
            let request = defer(patch);
            assert_eq!(
                chunked_run(&mut fast, &request),
                flat_twin(&mut flat, &request),
                "removal at {removal_at}, write {i}"
            );
            fast.verify_graph_ids()
                .unwrap_or_else(|e| panic!("removal at {removal_at}, write {i}: {e}"));
        }
        assert_eq!(
            reads(&mut fast),
            reads(&mut flat),
            "removal at {removal_at}"
        );
        assert_eq!(
            state(&mut fast),
            state(&mut flat),
            "removal at {removal_at}"
        );
    }
}

/// A removal-heavy random stream (adds, removals of what is there, of what was added, of what is gone, edges removed, ids added
/// again, now and then an immediate write or a read): answers, reads and states agree with the twin, and the tables and the index
/// agree with the chunks at every step.
#[test]
fn random_removal_streams_equal_the_flat_twin() {
    let mut tombstoned_steps = 0;
    for seed in 1..=8u64 {
        let n = 50;
        let g = graph(n, 4, n * 2, seed);
        let mut fast = session(&g, json!({}));
        let mut flat = session(&g, json!({}));
        let mut rng = Rng(seed * 104_729);
        for step in 0..70 {
            let pick = |rng: &mut Rng| format!("n{}", rng.below(n + step));
            let layout = if rng.below(12) == 0 { "now" } else { "defer" };
            let patch = match rng.below(9) {
                0 | 1 => json!({"removeNodes": [pick(&mut rng)]}),
                2 => {
                    json!({"removeNodes": [pick(&mut rng), pick(&mut rng), format!("r{}", rng.below(5))]})
                }
                3 => {
                    json!({"nodes": [{"id": pick(&mut rng), "kind": "fn", "label": "again", "parentId": format!("r{}", rng.below(4))}]})
                }
                4 | 5 => {
                    json!({"nodes": [{"id": format!("a{step}"), "kind": "fn", "label": "a", "parentId": format!("r{}", rng.below(4))}],
                    "edges": [{"id": format!("ae{step}"), "kind": "calls", "source": format!("a{step}"), "target": pick(&mut rng)}]})
                }
                6 => {
                    json!({"removeEdges": [format!("e{}", rng.below(2 * n)), format!("ae{}", rng.below(step + 1))]})
                }
                7 => {
                    json!({"edges": [{"id": format!("e{}", rng.below(2 * n)), "kind": "calls", "source": pick(&mut rng), "target": pick(&mut rng)}]})
                }
                _ => {
                    json!({"changeNodes": [{"id": pick(&mut rng), "parentId": format!("r{}", rng.below(4))}]})
                }
            };
            let request = json!({"op": "patch", "layout": layout, "scene": false, "patch": patch});
            let a = chunked_run(&mut fast, &request);
            let b = flat_twin(&mut flat, &request);
            assert_eq!(a, b, "seed {seed} step {step}: {request}");
            tombstoned_steps += usize::from(tombstones(&fast) != (0, 0));
            fast.verify_graph_ids()
                .unwrap_or_else(|e| panic!("seed {seed} step {step}: {e}: {request}"));
            if step % 11 == 10 {
                assert_eq!(
                    reads(&mut fast),
                    reads(&mut flat),
                    "seed {seed} step {step}"
                );
                assert_eq!(
                    state(&mut fast),
                    state(&mut flat),
                    "seed {seed} step {step}"
                );
            }
        }
        assert_eq!(state(&mut fast), state(&mut flat), "seed {seed}");
        fast.verify_query_index().unwrap();
    }
    assert!(tombstoned_steps > 100, "tombstones ran: {tombstoned_steps}");
}

/// A refusal while the chunks hold tombstones leaves them as they were, and a revision held with tombstones is read compact
/// (`SourceGraph::dense`).
#[test]
fn a_refusal_after_removals_and_a_held_revision_with_tombstones() {
    let mut fast = session(&removal_graph(), json!({}));
    let mut flat = session(&removal_graph(), json!({}));
    for patch in [
        json!({"removeNodes": ["c", "m1"]}),
        json!({"nodes": [{"id": "z", "kind": "fn", "label": "z", "parentId": "a"}]}),
    ] {
        let r = defer(patch);
        assert_eq!(chunked_run(&mut fast, &r), flat_twin(&mut flat, &r));
    }
    let held = fast.chunked_whole().expect("chunked");
    assert!(held.has_tombstones());
    let text = serde_json::to_string(&held).unwrap();
    {
        use arqlet_model::GraphRead;
        let whole = arqlet_model::Whole::Chunked(held.clone());
        assert_eq!(whole.node_count(), held.live_nodes());
        assert_eq!(whole.edge_count(), held.live_edges());
        let ids: Vec<String> = (0..whole.node_count())
            .map(|i| whole.node_id_str(i).into_owned())
            .collect();
        let flat_ids: Vec<String> = held.to_graph().nodes.iter().map(|n| n.id.clone()).collect();
        assert_eq!(ids, flat_ids);
    }
    for refused in [
        defer(json!({"removeNodes": ["c"]})),
        defer(json!({"nodes": [{"id": "z", "kind": "fn", "label": "twice"}]})),
        defer(json!({"nodes": [{"id": "w", "kind": "fn", "label": "w", "parentId": "c"}]})),
        defer(json!({"edges": [{"id": "ex", "kind": "calls", "source": "m1", "target": "a"}]})),
    ] {
        let (a, b) = (
            chunked_run(&mut fast, &refused),
            flat_twin(&mut flat, &refused),
        );
        assert_eq!(a["ok"], false, "{refused}");
        assert_eq!(a, b, "{refused}");
        fast.verify_graph_ids().unwrap();
    }
    assert_eq!(serde_json::to_string(&held).unwrap(), text);
    // The writes after the refusals still go through, on the chunks.
    let more =
        defer(json!({"removeNodes": ["z"], "nodes": [{"id": "c", "kind": "dir", "label": "c2"}]}));
    assert_eq!(chunked_run(&mut fast, &more), flat_twin(&mut flat, &more));
    assert_eq!(state(&mut fast), state(&mut flat));
}

/// Shared reads (#767) of a revision published while the chunks hold tombstones, and held while later writes go on: `exportRows`,
/// `diffRows`, `content` and `query` give the bytes of the exclusive way on the flat twin at the same revision.
#[test]
fn shared_reads_of_a_revision_with_tombstones_equal_the_exclusive_path() {
    let mut fast = session(&removal_graph(), json!({}));
    let mut flat = session(&removal_graph(), json!({}));
    let mut asks: Vec<Value> = vec![
        json!({"op": "exportRows", "limit": 100000}),
        json!({"op": "diffRows", "base": null}),
        json!({"op": "content"}),
    ];
    #[cfg(feature = "query")]
    asks.push(
        json!({"op": "query", "query": "MATCH (a)-[e]->(b) RETURN a.id, b.id ORDER BY e.id"}),
    );
    let mut held = Vec::new();
    for patch in [
        json!({"nodes": [{"id": "q", "kind": "fn", "label": "q", "parentId": "a"}]}),
        json!({"removeNodes": ["c", "m1", "m2"]}),
        json!({"nodes": [{"id": "c", "kind": "dir", "label": "again"}], "removeEdges": ["me4"]}),
        json!({"removeNodes": ["m5", "b"]}),
    ] {
        let r = defer(patch);
        assert_eq!(chunked_run(&mut fast, &r), flat_twin(&mut flat, &r));
        assert!(fast.chunked_whole().is_some());
        // Published beside the writer, which goes on.
        let revision = fast.read_revision();
        // The flat twin at this revision, read the exclusive way.
        let want: Vec<String> = asks.iter().map(|a| flat.run(&a.to_string())).collect();
        held.push((revision, want));
    }
    assert!(tombstones(&fast) != (0, 0));
    let mut shared = 0;
    for (i, (revision, want)) in held.iter().enumerate() {
        for (ask, want) in asks.iter().zip(want) {
            if let Some(got) = revision.run_shared(&ask.to_string()) {
                assert_eq!(&got, want, "revision {i}: {ask}");
                shared += 1;
            }
        }
    }
    assert!(shared >= 8, "shared reads ran: {shared}");
    // The writer's own answers, compacting, agree too.
    for ask in &asks {
        assert_eq!(
            fast.run(&ask.to_string()),
            flat.run(&ask.to_string()),
            "{ask}"
        );
    }
    assert_eq!(state(&mut fast), state(&mut flat));
}
