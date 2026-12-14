//! Tests of node writes on chunks on the unbounded path (ADR 0053, slice 4; #521, #528, #580): a deferred write to an unbounded
//! session edits the whole graph in chunks (`EngineSession::enter_chunks`, `bounded::apply`) and the flat source graph is made
//! again by the first request that reads it. The twin is the same session with the chunks switched off
//! (`engine_session::disable_chunks_for_tests`): the whole-graph path of deferred writes. Both give, request by request, the same
//! answers (a refusal included), and after the next layout the same snapshot, scene, rows and content.
use super::bounded_tests::{graph, write, Rng};
use crate::engine_session::{disable_chunks_for_tests, set_chunk_after_for_tests, EngineSession};
use serde_json::{json, Value};

/// A session whose deferred writes start the chunks with the first one (the switch point has a test of its own).
fn session(g: &Value, extra: Value) -> EngineSession {
    set_chunk_after_for_tests(0);
    let mut s = EngineSession::new();
    let mut request = json!({"op": "import", "graph": g, "limit": 10000, "scene": false});
    for (k, v) in extra.as_object().unwrap() {
        request[k] = v.clone();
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

fn flat_twin(s: &mut EngineSession, request: &Value) -> Value {
    disable_chunks_for_tests(true);
    let a = s.run_value(request);
    disable_chunks_for_tests(false);
    a
}

/// The state after the next layout: the snapshot, the scene, the rows and the content.
fn state(s: &mut EngineSession) -> Value {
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
            let a = fast.run_value(&request);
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
            let a = fast.run_value(&request);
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
    assert_eq!(fast.run_value(&first), flat_twin(&mut flat, &first));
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
        let (a, b) = (fast.run_value(&request), flat_twin(&mut flat, &request));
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
    assert_eq!(fast.run_value(&last), flat_twin(&mut flat, &last));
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
        let (a, b) = (fast.run_value(&request), flat_twin(&mut flat, &request));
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
            let (a, b) = (fast.run_value(&request), flat_twin(&mut flat, &request));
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
            fast.run_value(&request),
            flat_twin(&mut flat, &request),
            "write {i}"
        );
    }
    assert_eq!(state(&mut fast), state(&mut flat));
}
