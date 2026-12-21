//! Tests of the write path of a bounded view (ADR 0041 step e, #487): a session that edits the whole graph where it stands and
//! refreshes the view from what changed gives, request by request, the answers and the state of one that copies and restricts
//! the whole graph (the switch `bounded::disable_for_tests`); a request refused after the edit leaves everything as it was.
use super::bounded;
use crate::engine_session::EngineSession;
use serde_json::{json, Value};

pub(super) struct Rng(pub(super) u64);

impl Rng {
    pub(super) fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    pub(super) fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

/// A graph of `n` nodes in `roots` containers with `m` edges.
pub(super) fn graph(n: usize, roots: usize, m: usize, seed: u64) -> Value {
    let mut rng = Rng(seed);
    let mut nodes = Vec::new();
    for r in 0..roots {
        nodes
            .push(json!({"id": format!("r{r}"), "kind": "module", "label": format!("module {r}")}));
    }
    for i in 0..n {
        let parent = if i > roots && rng.below(4) == 0 {
            format!("n{}", rng.below(i.min(roots)))
        } else {
            format!("r{}", i % roots)
        };
        nodes.push(json!({"id": format!("n{i}"), "kind": "fn", "label": format!("fn {i}"), "parentId": parent}));
    }
    let edges: Vec<Value> = (0..m)
        .map(|e| {
            let a = rng.below(n);
            let b = rng.below(n);
            json!({"id": format!("e{e}"), "kind": "calls", "source": format!("n{a}"), "target": format!("n{b}")})
        })
        .collect();
    json!({"nodes": nodes, "edges": edges})
}

/// A bounded session (the view holds `limit` of the nodes), with some content.
fn session(n: usize, limit: usize, seed: u64) -> EngineSession {
    let mut s = EngineSession::new();
    let a = s.run_value(
        &json!({"op": "import", "graph": graph(n, 4, n * 2, seed), "limit": limit, "scene": false}),
    );
    assert_eq!(a["ok"], true, "{a}");
    let rows: serde_json::Map<String, Value> = (0..n)
        .step_by(3)
        .map(|i| (format!("n{i}"), json!({"uid": i})))
        .collect();
    let a = s.run_value(&json!({"op": "payload", "set": {"nodes": rows}, "scene": false}));
    assert_eq!(a["ok"], true, "{a}");
    assert!(s.snapshot().unwrap().full_graph.is_some(), "a bounded view");
    s
}

fn run_whole(s: &mut EngineSession, request: &Value) -> Value {
    bounded::disable_for_tests(true);
    let a = s.run_value(request);
    bounded::disable_for_tests(false);
    a
}

/// One write of a random stream: the shapes the path takes and the ones it declines, some of them refused.
pub(super) fn write(rng: &mut Rng, step: usize, n: usize) -> Value {
    let node = |rng: &mut Rng| format!("n{}", rng.below(n + step));
    let fresh = |what: &str| format!("{what}{step}");
    let defer = if rng.below(3) == 0 {
        json!("defer")
    } else {
        json!("now")
    };
    let patch = match rng.below(26) {
        0 | 1 => {
            json!({"nodes": [{"id": fresh("a"), "kind": "fn", "label": "a", "parentId": format!("r{}", rng.below(4))}]})
        }
        2 => json!({"nodes": [
            {"id": fresh("p"), "kind": "module", "label": "p", "parentId": format!("r{}", rng.below(4))},
            {"id": fresh("q"), "kind": "fn", "label": "q", "parentId": fresh("p")}],
            "edges": [{"id": fresh("pe"), "kind": "calls", "source": fresh("q"), "target": node(rng)}]}),
        3 | 4 => {
            json!({"edges": [{"id": fresh("x"), "kind": "calls", "source": node(rng), "target": node(rng)}]})
        }
        5 => json!({"edges": [{"id": fresh("o"), "kind": "calls", "source": node(rng)}]}),
        6 => json!({"removeEdges": [format!("e{}", rng.below(n * 2))]}),
        7 => json!({"changeNodes": [{"id": node(rng), "label": fresh("l"), "kind": "fn2"}]}),
        // Several removals at once (the one-pass path and the renumbered edge table), one of them naming an edge that is not there
        // (refused), and a new node under a parent that the selection does not hold (the view lacks it).
        11 | 12 => {
            let at = rng.below(n * 2 - 8);
            let mut ids: Vec<String> = (0..6).map(|k| format!("e{}", at + k)).collect();
            if rng.below(4) == 0 {
                ids.push(format!("nope{step}"));
            }
            json!({"removeEdges": ids})
        }
        13 => {
            json!({"nodes": [{"id": fresh("o"), "kind": "fn", "label": "o", "parentId": format!("n{}", n - 1 - rng.below(8))}]})
        }
        // What the plan does not read, deferred or not: the attributes of an edge (no end changes), memberships.
        14 => {
            json!({"changeEdges": [{"id": format!("e{}", rng.below(n * 2)), "kind": fresh("k"), "weight": 5}]})
        }
        15 => {
            json!({"memberships": {"dimensions": [{"id": "zone", "groups": [{"id": fresh("g"), "members": [node(rng), node(rng)]}]}]}})
        }
        // #477: removals (a leaf, a container with what is under it, a node that is not there), moves (a cycle among them), edges
        // given other ends or weights, a change of an edge the patch removes, memberships (an unknown member among them).
        16 => json!({"removeNodes": [node(rng)]}),
        17 => json!({"removeNodes": [format!("r{}", rng.below(4))]}),
        18 => {
            json!({"removeNodes": [node(rng), node(rng)], "removeEdges": [format!("e{}", rng.below(n * 2))]})
        }
        19 => json!({"changeNodes": [{"id": node(rng), "parentId": node(rng)}]}),
        20 => json!({"changeNodes": [{"id": format!("r{}", rng.below(4)), "parentId": node(rng)}]}),
        21 => {
            json!({"changeEdges": [{"id": format!("e{}", rng.below(n * 2)), "source": node(rng), "target": node(rng)}]})
        }
        22 => {
            let e = format!("e{}", rng.below(n * 2));
            json!({"changeEdges": [{"id": e, "weight": 0}], "removeEdges": [e]})
        }
        23 => json!({"removeNodes": [node(rng)],
            "nodes": [{"id": fresh("u"), "kind": "fn", "label": "u", "parentId": format!("r{}", rng.below(4))}],
            "edges": [{"id": fresh("ue"), "kind": "calls", "source": fresh("u"), "target": node(rng)}]}),
        24 => {
            json!({"memberships": {"dimensions": [{"id": "zone", "groups": [{"id": fresh("g"), "members": [node(rng), "nobody"]}]}]}})
        }
        25 => json!({"removeMemberships": [{"dimension": "zone"}]}),
        // Declined shapes: a move, a removal, a changed end, a missing parent, a duplicate.
        8 => json!({"changeNodes": [{"id": node(rng), "parentId": format!("r{}", rng.below(4))}]}),
        9 => json!({"removeNodes": [node(rng)]}),
        10 => {
            json!({"changeEdges": [{"id": format!("e{}", rng.below(n * 2)), "target": node(rng)}]})
        }
        _ => match rng.below(3) {
            0 => {
                json!({"nodes": [{"id": fresh("m"), "kind": "fn", "label": "m", "parentId": "nowhere"}]})
            }
            1 => json!({"nodes": [{"id": "n1", "kind": "fn", "label": "dup"}]}),
            _ => json!({"edges": [{"id": "e1", "kind": "calls", "source": "n1", "target": "n2"}]}),
        },
    };
    match rng.below(4) {
        0 => json!({"op": "patch", "patch": patch, "layout": defer, "scene": false}),
        1 => json!({"op": "change", "patch": patch, "layout": defer, "scene": false}),
        2 => json!({"op": "change", "patch": patch, "layout": defer, "scene": false,
            "payload": {"set": {"nodes": {node(rng): {"uid": step}}}}}),
        _ => json!({"op": "change", "patch": patch, "scene": false,
            "payload": {"set": {"nodes": {fresh("a"): {"uid": step}}}}}),
    }
}

fn state(s: &mut EngineSession) -> Value {
    let layout = s.run_value(&json!({"op": "layout", "scene": false}));
    assert_eq!(layout["ok"], true, "{layout}");
    let exported = s.run_value(&json!({"op": "export"}));
    let content = s.run_value(&json!({"op": "content"}));
    json!({"snapshot": exported, "content": content})
}

/// The twin test: streams of writes on two bounded sessions, one that edits the whole graph in place and one that copies it,
/// agree on every answer (a refusal included) and on the state after them.
#[test]
fn a_bounded_session_that_edits_in_place_answers_as_one_that_copies() {
    let taken0 = crate::patch::bounded_edits();
    let shapes0 = crate::patch::bounded_shapes();
    let refreshed0 = crate::patch::bounded_refreshes();
    for seed in 1..=12u64 {
        let n = 60;
        let mut fast = session(n, 20, seed);
        let mut whole = session(n, 20, seed);
        let mut rng = Rng(seed * 7919);
        for step in 0..90 {
            let request = write(&mut rng, step, n);
            let a = fast.run_value(&request);
            let b = run_whole(&mut whole, &request);
            assert_eq!(a, b, "seed {seed} step {step}: {request}");
            // The tables of the session are those of a fresh build, after every write, a refused one included.
            fast.verify_graph_ids()
                .unwrap_or_else(|e| panic!("seed {seed} step {step}: {e}: {request}"));
            if step % 7 == 6 {
                // The counts of ids with content that the graph lacks (`payload` carries them) follow the removals.
                let probe = json!({"op": "payload", "set": {"nodes": {format!("zz{step}"): {"uid": 0}}}, "scene": false});
                assert_eq!(
                    fast.run_value(&probe),
                    run_whole(&mut whole, &probe),
                    "seed {seed} step {step}: payload"
                );
                assert_eq!(
                    state(&mut fast),
                    state(&mut whole),
                    "seed {seed} step {step}"
                );
            }
        }
        assert_eq!(state(&mut fast), state(&mut whole), "seed {seed}");
        // The query index follows the same graph.
        fast.verify_query_index().unwrap();
        // And the next write is as any other: the tables of the session describe the graph it holds.
        let next = json!({"op": "change", "scene": false, "patch": {"nodes": [{"id": "last", "kind": "fn", "label": "z", "parentId": "r0"}]},
            "payload": {"set": {"nodes": {"last": {"uid": 1}}}}});
        assert_eq!(fast.run_value(&next), run_whole(&mut whole, &next));
        assert_eq!(state(&mut fast), state(&mut whole));
    }
    assert!(
        crate::patch::bounded_edits() - taken0 > 150,
        "the in-place path ran"
    );
    let shapes = crate::patch::bounded_shapes();
    for (i, what) in ["removal", "move", "edge change", "membership"]
        .into_iter()
        .enumerate()
    {
        assert!(
            shapes[i] - shapes0[i] > 5,
            "the in-place path took a {what}"
        );
    }
    assert!(
        crate::patch::bounded_refreshes() - refreshed0 > 40,
        "the view was refreshed from the writes"
    );
}

/// The twin test with a reader (#521, d1): a snapshot clone is held across every write, so the writer builds beside it. Answers and
/// states are the copying path's, and what the reader holds is as it was (the same document, whatever the write did).
#[test]
fn writes_beside_a_held_revision_answer_as_the_copying_path_and_leave_it_alone() {
    for seed in 1..=8u64 {
        let n = 60;
        let mut fast = session(n, 20, seed);
        let mut whole = session(n, 20, seed);
        let mut rng = Rng(seed * 104729);
        for step in 0..70 {
            let _ = whole.snapshot();
            let held = fast.snapshot().unwrap().clone();
            let before = serde_json::to_string(held.full_graph.as_ref().unwrap()).unwrap();
            let request = write(&mut rng, step, n);
            let a = fast.run_value(&request);
            let b = run_whole(&mut whole, &request);
            assert_eq!(a, b, "seed {seed} step {step}: {request}");
            fast.verify_graph_ids()
                .unwrap_or_else(|e| panic!("seed {seed} step {step}: {e}: {request}"));
            assert_eq!(
                serde_json::to_string(held.full_graph.as_ref().unwrap()).unwrap(),
                before,
                "seed {seed} step {step}: the held revision changed"
            );
            // The flat form a reader gets is the chunked graph, in the same order.
            let now = fast.snapshot().unwrap();
            let whole_now = now.full_graph.as_ref().unwrap();
            assert_eq!(
                serde_json::to_string(whole_now).unwrap(),
                serde_json::to_string(whole_now.flat().as_ref()).unwrap()
            );
        }
        assert_eq!(state(&mut fast), state(&mut whole), "seed {seed}");
        fast.verify_query_index().unwrap();
    }
}

/// The reads that go through the kept query index.
fn reads(rng: &mut Rng, n: usize) -> Vec<Value> {
    let node = |rng: &mut Rng| format!("n{}", rng.below(n));
    vec![
        json!({"op": "neighbourhood", "nodeId": node(rng), "hops": 2}),
        json!({"op": "details", "nodeId": node(rng)}),
        json!({"op": "find", "text": "fn 1"}),
        json!({"op": "neighbourhood", "nodeId": format!("r{}", rng.below(4)), "hops": 1}),
    ]
}

/// (#521, d2) A session that keeps its query index reads the chunks of the whole graph in place and carries the index over every
/// write, with more nodes and edges than one chunk holds (so reads and carries cross chunk borders). Its reads are the whole-graph
/// path's (`read_whole_graph`, over the flat form) and the copying session's, request by request; the carried index and the row maps
/// are a fresh build's after every write (`verify_query_index`: read in the chunks and in the flat form); and most writes leave no
/// flat form of the new revision behind (the clean shapes: see the next test, which is strict).
#[test]
fn a_kept_query_index_follows_writes_over_chunks_without_the_flat_form() {
    let (mut free, mut applied) = (0usize, 0usize);
    for seed in 1..=3u64 {
        let n = 1400;
        let mut fast = session(n, 20, seed);
        let mut whole = session(n, 20, seed);
        let mut rng = Rng(seed * 6007);
        let first = reads(&mut rng, n);
        for r in &first {
            assert_eq!(fast.run_value(r), run_whole(&mut whole, r));
        }
        let chunks = fast.snapshot().unwrap().full_graph.as_ref().unwrap();
        assert!(chunks.nodes().chunk_count() >= 2 && chunks.edges().chunk_count() >= 2);
        for step in 0..45 {
            let request = write(&mut rng, step, n);
            let revision = fast.snapshot().unwrap().revision;
            let a = fast.run_value(&request);
            let b = run_whole(&mut whole, &request);
            assert_eq!(a, b, "seed {seed} step {step}: {request}");
            // Applied writes only (a refused one leaves the revision, which an earlier read may have flattened).
            if a["ok"] == true && fast.snapshot().unwrap().revision != revision {
                applied += 1;
                free += usize::from(
                    !fast
                        .snapshot()
                        .unwrap()
                        .full_graph
                        .as_ref()
                        .unwrap()
                        .has_flat(),
                );
            }
            // The reads' own fields (what a read names), not the layout's marks, which a deferred write leaves unmade.
            let strip = |mut v: Value| {
                for key in ["laidOut", "layoutState"] {
                    v.as_object_mut().map(|o| o.remove(key));
                }
                v
            };
            for read in reads(&mut rng, n) {
                let a = strip(fast.run_value(&read));
                assert_eq!(
                    a,
                    strip(run_whole(&mut whole, &read)),
                    "seed {seed} step {step}: {read}"
                );
                assert_eq!(
                    a,
                    strip(fast.read_whole_graph(&read)),
                    "seed {seed} step {step}: {read} against the whole-graph path"
                );
            }
            fast.verify_query_index()
                .unwrap_or_else(|e| panic!("seed {seed} step {step}: {e}: {request}"));
        }
        assert_eq!(state(&mut fast), state(&mut whole), "seed {seed}");
    }
    // The writes that fall back to the whole-graph restriction (declined shapes) make the flat form; the in-place ones do not.
    assert!(
        free * 3 > applied,
        "the in-place writes made no flat form: {free} of {applied}"
    );
}

/// (#521, d2) The gate of d1 that was open: with a kept query index, a clean write (deferred or laid out) of a bounded session
/// reads and carries over the chunks and never makes the flat form of the whole graph; the reads between the writes do not either.
#[test]
fn clean_writes_with_a_kept_query_index_never_make_the_flat_form() {
    for defer in ["defer", "now"] {
        let n = 1400;
        let mut s = session(n, 20, 5);
        let read = |i: usize| json!({"op": "neighbourhood", "nodeId": format!("n{}", (i * 37) % n), "hops": 2});
        assert_eq!(s.run_value(&read(0))["ok"], true);
        // One write first: the session then holds what the next writes refresh the view from.
        let warm = json!({"op": "patch", "layout": defer, "scene": false, "patch": {"nodes": [{"id": "wm", "kind": "fn", "label": "w", "parentId": "r0"}]}});
        assert_eq!(s.run_value(&warm)["ok"], true);
        assert_eq!(s.run_value(&read(1))["ok"], true);
        let before = s.snapshot_ref().unwrap().revision;
        for i in 0..30usize {
            let request = json!({"op": "patch", "layout": defer, "scene": false, "patch": {
                "nodes": [{"id": format!("w{i}"), "kind": "fn", "label": "w", "parentId": format!("r{}", i % 4)}],
                "edges": [{"id": format!("we{i}"), "kind": "calls", "source": format!("n{}", i * 11), "target": format!("w{i}")}]}});
            assert_eq!(s.run_value(&request)["ok"], true, "{request}");
            let full = s.snapshot_ref().unwrap().full_graph.clone().unwrap();
            assert!(!full.has_flat(), "{defer} write {i} made the flat form");
            assert_eq!(s.run_value(&read(i + 1))["ok"], true);
            let full = s.snapshot_ref().unwrap().full_graph.clone().unwrap();
            assert!(
                !full.has_flat(),
                "{defer}: the read after write {i} made it"
            );
        }
        assert!(s.snapshot_ref().unwrap().revision > before);
        s.verify_query_index().unwrap();
    }
}

/// The write the tests below make: a node under a container and an edge to it.
fn small() -> Value {
    json!({"nodes": [{"id": "w1", "kind": "fn", "label": "w", "parentId": "r0"}],
        "edges": [{"id": "we1", "kind": "calls", "source": "w1", "target": "n1"}]})
}

/// A request refused after the whole graph was edited in place (the hook of the in-place patch): the session, the change log and the
/// content are as they were, and the next write goes through as on a session that never saw the refused one.
#[test]
fn a_write_refused_after_the_edit_leaves_a_bounded_session_as_it_was() {
    for request in [
        json!({"op": "patch", "patch": small(), "scene": false}),
        json!({"op": "change", "patch": small(), "scene": false}),
        json!({"op": "change", "patch": small(), "scene": false,
            "payload": {"set": {"nodes": {"w1": {"uid": 1}}}}}),
        json!({"op": "patch", "patch": small(), "layout": "now", "scene": false}),
        // #477: the shapes that took the copying path before.
        json!({"op": "change", "scene": false, "patch": {"removeNodes": ["n7"]}}),
        json!({"op": "change", "scene": false, "patch": {"removeNodes": ["r1"]}}),
        json!({"op": "change", "scene": false, "patch": {"changeNodes": [{"id": "n9", "parentId": "r2"}]}}),
        json!({"op": "change", "scene": false, "patch": {"changeEdges": [{"id": "e5", "source": "n1", "target": "n2"}]}}),
        json!({"op": "change", "scene": false, "patch": {"memberships": {"dimensions": [{"id": "zone", "groups": [{"id": "g", "members": ["n1", "n2"]}]}]}}}),
    ] {
        let mut s = session(60, 20, 5);
        let mut untouched = session(60, 20, 5);
        // A write before the refused one, so that the id tables are made and the view mark is set.
        let warm = json!({"op": "change", "scene": false, "patch": {"nodes": [{"id": "w0", "kind": "fn", "label": "w", "parentId": "r1"}]}});
        assert_eq!(s.run_value(&warm)["ok"], true);
        untouched.run_value(&warm);
        let before = state(&mut s);
        let weight = (s.heap_estimate(), s.heap_estimate_fresh());
        let taken = crate::patch::bounded_edits();
        crate::patch::refuse_next_in_place_after_edit();
        let refused = s.run_value(&request);
        assert_eq!(refused["ok"], false, "{request}: {refused}");
        // The weight (the id tables included) is as it was, and the tables describe the graph.
        assert_eq!(
            (s.heap_estimate(), s.heap_estimate_fresh()),
            weight,
            "{request}: heap estimate"
        );
        s.verify_graph_ids().unwrap();
        assert_eq!(
            crate::patch::bounded_edits(),
            taken + 1,
            "edited in place first"
        );
        let after = state(&mut s);
        if after != before {
            fn diff(path: &str, a: &Value, b: &Value) {
                match (a, b) {
                    (Value::Object(x), Value::Object(y)) => {
                        for k in x.keys().chain(y.keys()) {
                            diff(
                                &format!("{path}.{k}"),
                                x.get(k).unwrap_or(&Value::Null),
                                y.get(k).unwrap_or(&Value::Null),
                            );
                        }
                    }
                    (Value::Array(x), Value::Array(y)) if x.len() == y.len() => {
                        for (i, (p, q)) in x.iter().zip(y).enumerate() {
                            diff(&format!("{path}[{i}]"), p, q);
                        }
                    }
                    _ if a != b => eprintln!(
                        "DIFF {path}: {} vs {}",
                        a.to_string().chars().take(80).collect::<String>(),
                        b.to_string().chars().take(80).collect::<String>()
                    ),
                    _ => {}
                }
            }
            diff("", &after, &before);
        }
        assert_eq!(after, before, "{request}");
        assert_eq!(state(&mut untouched), before);
        // The log did not move, and the identical request goes through now, with the answer of the session that never refused it.
        let again = s.run_value(&request);
        assert_eq!(again["ok"], true, "{request}: {again}");
        assert_eq!(again, untouched.run_value(&request));
        assert_eq!(state(&mut s), state(&mut untouched));
        s.verify_query_index().unwrap();
    }
}

/// A deferred write is not refused after its edit (the layout is not made): it stays in place, and the layout that follows is the
/// one of the copying path.
#[test]
fn deferred_writes_stay_in_place_and_lay_out_once() {
    let mut fast = session(60, 20, 9);
    let mut whole = session(60, 20, 9);
    let taken = crate::patch::bounded_edits();
    for step in 0..6 {
        let request = json!({"op": "change", "layout": "defer", "scene": false,
            "patch": {"nodes": [{"id": format!("d{step}"), "kind": "fn", "label": "d", "parentId": "r2"}],
                "edges": [{"id": format!("de{step}"), "kind": "calls", "source": format!("d{step}"), "target": "n3"}],
                "removeEdges": [format!("e{step}")]}});
        assert_eq!(fast.run_value(&request), run_whole(&mut whole, &request));
    }
    assert_eq!(crate::patch::bounded_edits() - taken, 6);
    assert_eq!(state(&mut fast), state(&mut whole));
}

/// A graph that anything else holds (a kept snapshot) is not edited: the next revision is built beside it, sharing its chunks, and the
/// answer is the copying path's.
#[test]
fn a_held_graph_is_copied_not_edited() {
    let mut s = session(60, 20, 11);
    let mut whole = session(60, 20, 11);
    let warm = json!({"op": "patch", "scene": false, "patch": {"nodes": [{"id": "w0", "kind": "fn", "label": "w", "parentId": "r1"}]}});
    s.run_value(&warm);
    run_whole(&mut whole, &warm);
    // A kept snapshot holds the whole graph.
    let kept = s.run_value(&json!({"op": "keep"}));
    assert_eq!(kept["ok"], true, "{kept}");
    run_whole(&mut whole, &json!({"op": "keep"}));
    let taken = crate::patch::bounded_edits();
    let request = json!({"op": "patch", "patch": small(), "scene": false});
    assert_eq!(s.run_value(&request), run_whole(&mut whole, &request));
    // (#521, d1) A held graph no longer sends the write to the copying path: the next revision is built beside it.
    assert_eq!(crate::patch::bounded_edits(), taken + 1, "held: beside");
    // The mark is for the view of the earlier drawing: the next layout restricts once more, then it is refreshed again.
    let next = json!({"op": "patch", "scene": false, "patch": {"nodes": [{"id": "w2", "kind": "fn", "label": "w", "parentId": "r1"}]}});
    assert_eq!(s.run_value(&next), run_whole(&mut whole, &next));
    assert_eq!(state(&mut s), state(&mut whole));
}

/// A reader that holds the published revision keeps the writer from editing the graph where it stands: the write goes beside it (a
/// copy, as before), answers the same, and the reader's revision is not changed; with no reader the write is in place again.
#[test]
fn a_reader_on_the_revision_keeps_the_writer_beside_it() {
    use crate::shared_sessions::SharedSessionStore;
    use std::sync::mpsc::channel;
    let store = SharedSessionStore::default();
    // The host opts into the take-out (ADR 0041, decision 5): by default the writer builds beside the published revision.
    store.set_in_place_from(0);
    let id = store.open();
    let import =
        json!({"op": "import", "graph": graph(60, 4, 120, 3), "limit": 20, "scene": false});
    assert!(store.run(id, &import.to_string()).contains("\"ok\":true"));
    let mut alone = EngineSession::new();
    alone.run_value(&import);
    let change = |n: &str| {
        json!({"op": "change", "scene": false,
            "patch": {"nodes": [{"id": n, "kind": "fn", "label": "w", "parentId": "r0"}],
                "edges": [{"id": format!("{n}e"), "kind": "calls", "source": n, "target": "n1"}]}})
        .to_string()
    };
    let neighbours = r#"{"op":"neighbourhood","nodeId":"n1","depth":1}"#;
    for warm in ["w0", "w1"] {
        assert!(store.run(id, &change(warm)).contains("\"ok\":true"));
        alone.run(&change(warm));
    }
    let taken = crate::patch::bounded_edits();
    assert!(store.run(id, &change("w2")).contains("\"ok\":true"));
    assert_eq!(
        crate::patch::bounded_edits(),
        taken + 1,
        "no reader: in place"
    );
    alone.run(&change("w2"));
    assert_eq!(
        crate::patch::bounded_edits(),
        taken + 2,
        "a lone session: in place"
    );
    let (in_tx, in_rx) = channel();
    let (go_tx, go_rx) = channel::<()>();
    let store = &store;
    std::thread::scope(|scope| {
        // (Moved in, so that a failed assertion drops it and the holder is released.)
        let go_tx = go_tx;
        let holder = scope.spawn(move || {
            store
                .with_session_shared(id, |_| {
                    in_tx.send(()).unwrap();
                    go_rx.recv().unwrap_or(());
                })
                .unwrap()
        });
        in_rx.recv().unwrap();
        let taken = crate::patch::bounded_edits();
        let answer = store.run(id, &change("w3"));
        assert!(answer.contains("\"ok\":true"), "{answer}");
        assert_eq!(
            crate::patch::bounded_edits(),
            taken + 1,
            "a reader holds it: beside, by chunks"
        );
        alone.run(&change("w3"));
        assert_eq!(store.run(id, neighbours), alone.run(neighbours));
        go_tx.send(()).unwrap();
        holder.join().unwrap();
    });
    let taken = crate::patch::bounded_edits();
    assert!(store.run(id, &change("w4")).contains("\"ok\":true"));
    assert_eq!(
        crate::patch::bounded_edits(),
        taken + 1,
        "the reader is gone: in place"
    );
    alone.run(&change("w4"));
    assert_eq!(store.run(id, neighbours), alone.run(neighbours));
}

/// By default (no take-out) a shared session writes beside the published revision, which holds the graph: the answers are those of a
/// session that edits where it stands, the writes are not in place.
#[test]
fn a_shared_session_without_the_take_out_writes_beside_the_revision() {
    use crate::shared_sessions::SharedSessionStore;
    let store = SharedSessionStore::default();
    let id = store.open();
    let import =
        json!({"op": "import", "graph": graph(60, 4, 120, 4), "limit": 20, "scene": false});
    assert!(store.run(id, &import.to_string()).contains("\"ok\":true"));
    let mut alone = EngineSession::new();
    alone.run_value(&import);
    let taken = crate::patch::bounded_edits();
    for n in ["w0", "w1", "w2"] {
        let request = json!({"op": "change", "scene": false,
            "patch": {"nodes": [{"id": n, "kind": "fn", "label": "w", "parentId": "r0"}]}})
        .to_string();
        let answer = store.run(id, &request);
        assert!(answer.contains("\"ok\":true"), "{answer}");
        alone.run(&request);
    }
    assert_eq!(
        crate::patch::bounded_edits() - taken,
        6,
        "every write is made beside the published revision, by chunks"
    );
    let neighbours = r#"{"op":"neighbourhood","nodeId":"w1","depth":1}"#;
    assert_eq!(store.run(id, neighbours), alone.run(neighbours));
}

/// `check_patch_ids` (the change of a `queryWrite` judged through the id tables) answers what `check_patch` answers, the reason of a
/// refusal included, over random patches of the clean and of the declined shapes.
#[test]
fn the_check_through_the_tables_is_the_whole_graph_check() {
    let mut s = session(60, 20, 13);
    let snapshot = s.snapshot().unwrap().clone();
    let ids = crate::content::GraphIds::of_source(snapshot.full_graph.as_ref().unwrap());
    let mut rng = Rng(99);
    let mut accepted = 0;
    for step in 0..300 {
        let request = write(&mut rng, step, 60);
        let patch: arqlet_model::GraphPatch =
            serde_json::from_value(request["patch"].clone()).unwrap();
        let through = crate::patch::check_patch_ids(&snapshot, Some(&ids), &patch);
        assert_eq!(
            through,
            crate::patch::check_patch(&snapshot, &patch),
            "{request}"
        );
        accepted += usize::from(through.is_ok());
    }
    assert!(accepted > 100, "{accepted}");
}

/// `queryWrite` on a bounded session: creating, setting and deleting through the query, applied, gives the answers and the state of
/// the copying path.
#[cfg(feature = "query")]
#[test]
fn query_writes_on_a_bounded_session_are_those_of_the_copying_path() {
    let mut fast = session(60, 20, 17);
    let mut whole = session(60, 20, 17);
    let requests = [
        json!({"op": "queryWrite", "apply": true, "scene": false, "query": "CREATE (:fn {id: $id, label: 'q', parentId: 'r0'})", "params": {"id": "q1"}}),
        json!({"op": "queryWrite", "apply": true, "scene": false, "query": "MATCH (a {id: $a}), (b {id: $b}) CREATE (a)-[:calls {id: $id}]->(b)", "params": {"id": "qe1", "a": "q1", "b": "n3"}}),
        json!({"op": "queryWrite", "apply": true, "scene": false, "query": "MATCH (n {id: $id}) SET n.rank = 5", "params": {"id": "n4"}}),
        json!({"op": "queryWrite", "apply": true, "scene": false, "query": "MATCH ()-[r {id: $id}]->() DELETE r", "params": {"id": "e3"}}),
        json!({"op": "queryWrite", "apply": true, "scene": false, "query": "CREATE (:fn {id: 'n1', label: 'dup'})"}),
        json!({"op": "queryWrite", "apply": true, "scene": false, "layout": "defer", "query": "CREATE (:fn {id: $id, label: 'q', parentId: 'r1'})", "params": {"id": "q2"}}),
    ];
    for request in requests {
        let a = fast.run_value(&request);
        let b = run_whole(&mut whole, &request);
        assert_eq!(a, b, "{request}");
    }
    assert_eq!(state(&mut fast), state(&mut whole));
    fast.verify_query_index().unwrap();
}

/// The twin check for a short script: every answer and the state after it equal those of the copying path.
fn twin(script: &[Value]) -> (EngineSession, EngineSession) {
    let mut fast = session(60, 20, 1);
    let mut whole = session(60, 20, 1);
    for (i, request) in script.iter().enumerate() {
        let a = fast.run_value(request);
        let b = run_whole(&mut whole, request);
        assert_eq!(a, b, "step {i}: {request}");
        fast.verify_graph_ids().unwrap();
    }
    assert_eq!(state(&mut fast), state(&mut whole));
    (fast, whole)
}

fn clean(id: &str, parent: &str) -> Value {
    json!({"nodes": [{"id": id, "kind": "fn", "label": "c", "parentId": parent}]})
}

/// A deferred `changeEdges` of an edge in the view (kind and weight, no end), then a clean deferred write, then the layout: the view
/// shows the changed edge, as when the whole graph is restricted again (the refresh declines a patch that `plan` did not read).
#[test]
fn a_deferred_edge_change_before_a_clean_write_is_in_the_view() {
    let mut probe = session(60, 20, 1);
    let first = probe.run_value(&json!({"op": "export"}));
    let edge = first["snapshot"]["graph"]["edges"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let (mut fast, _) = twin(&[
        json!({"op": "patch", "patch": clean("c0", "r0"), "layout": "now", "scene": false}),
        json!({"op": "patch", "patch": {"changeEdges": [{"id": edge, "kind": "zzz", "weight": 5}]}, "layout": "defer", "scene": false}),
        json!({"op": "patch", "patch": clean("c1", "r1"), "layout": "defer", "scene": false}),
        json!({"op": "layout", "scene": false}),
    ]);
    let exported = fast.run_value(&json!({"op": "export"}));
    let edges = exported["snapshot"]["graph"]["edges"].as_array().unwrap();
    let shown = edges.iter().find(|e| e["id"] == json!(edge)).unwrap();
    assert_eq!(shown["kind"], "zzz", "{shown}");
    assert_eq!(shown["weight"], 5, "{shown}");
}

/// Memberships set by a deferred patch, then a clean write, then the layout: the shell of the view is the new one.
#[test]
fn deferred_memberships_before_a_clean_write_are_in_the_view() {
    twin(&[
        json!({"op": "patch", "patch": clean("c0", "r0"), "layout": "now", "scene": false}),
        json!({"op": "patch", "patch": {"memberships": {"dimensions": [{"id": "zone", "groups": [{"id": "g", "members": ["n1", "n2"]}]}]}}, "layout": "defer", "scene": false}),
        json!({"op": "patch", "patch": clean("c1", "r1"), "layout": "defer", "scene": false}),
        json!({"op": "layout", "scene": false}),
    ]);
}

/// A new node whose parent is a node outside the selection joins neither the view nor the selection's containers (the whole graph is
/// restricted again to find out); the answers and the state are those of the copying path.
#[test]
fn a_new_node_under_a_parent_outside_the_selection_is_handled_as_the_copying_path() {
    let (fast, _) = twin(&[
        json!({"op": "patch", "patch": clean("c0", "r0"), "layout": "now", "scene": false}),
        json!({"op": "patch", "patch": clean("far", "n58"), "layout": "now", "scene": false}),
        json!({"op": "patch", "patch": clean("far2", "n57"), "layout": "defer", "scene": false}),
        json!({"op": "patch", "patch": clean("c2", "r2"), "layout": "now", "scene": false}),
    ]);
    fast.verify_query_index().unwrap();
}

/// Several removals in one write (the one-pass path and the renumbered edge table) and a refusal after them: the tables, the graph
/// and the log are as they were, and the next writes go through.
#[test]
fn several_removals_in_one_write_and_a_refusal_after_them() {
    let removals = |from: usize| -> Value {
        json!({"removeEdges": (0..7).map(|k| format!("e{}", from + k)).collect::<Vec<_>>()})
    };
    let mut s = session(60, 20, 3);
    let mut twin_s = session(60, 20, 3);
    let warm = json!({"op": "patch", "patch": clean("w0", "r1"), "layout": "now", "scene": false});
    s.run_value(&warm);
    run_whole(&mut twin_s, &warm);
    let before = state(&mut s);
    let taken = crate::patch::bounded_edits();
    crate::patch::refuse_next_in_place_after_edit();
    let request = json!({"op": "patch", "patch": removals(10), "layout": "now", "scene": false});
    assert_eq!(s.run_value(&request)["ok"], false);
    assert_eq!(
        crate::patch::bounded_edits(),
        taken + 1,
        "edited, then undone"
    );
    s.verify_graph_ids().unwrap();
    assert_eq!(state(&mut s), before);
    for from in [10, 30, 50] {
        let request =
            json!({"op": "patch", "patch": removals(from), "layout": "now", "scene": false});
        assert_eq!(s.run_value(&request), run_whole(&mut twin_s, &request));
        s.verify_graph_ids().unwrap();
    }
    assert_eq!(state(&mut s), state(&mut twin_s));
}

/// A snapshot that `load` brings in is not validated: while its whole graph is the session's, a write takes the copying path,
/// which refuses a corrupt graph as it always did; the graph it makes (valid) is then edited in place.
#[test]
fn a_loaded_graph_is_validated_before_it_is_edited_in_place() {
    let mut source = session(60, 20, 2);
    let snapshot = source.snapshot().unwrap().clone();
    let corrupt = {
        let mut snapshot = snapshot.clone();
        let full = std::sync::Arc::make_mut(snapshot.full_graph.as_mut().unwrap());
        let (_, _, edges) = full.parts_mut();
        let again = edges[0].clone();
        edges.push(again);
        snapshot
    };
    let request =
        json!({"op": "patch", "patch": clean("l0", "r0"), "layout": "now", "scene": false});
    let (mut fast, mut whole) = (EngineSession::new(), EngineSession::new());
    fast.load(corrupt.clone());
    whole.load(corrupt);
    let taken = crate::patch::bounded_edits();
    let a = fast.run_value(&request);
    assert_eq!(a["ok"], false, "{a}");
    assert_eq!(a, run_whole(&mut whole, &request));
    assert_eq!(
        crate::patch::bounded_edits(),
        taken,
        "refused by validation"
    );
    #[cfg(feature = "query")]
    {
        let write = json!({"op": "queryWrite", "apply": true, "scene": false,
            "query": "CREATE (:fn {id: 'qq', label: 'q', parentId: 'r0'})"});
        assert_eq!(fast.run_value(&write), run_whole(&mut whole, &write));
    }
    // A valid snapshot: the first write copies and validates, the next ones edit in place.
    let (mut fast, mut whole) = (EngineSession::new(), EngineSession::new());
    fast.load(snapshot.clone());
    whole.load(snapshot);
    let taken = crate::patch::bounded_edits();
    for (i, parent) in ["r0", "r1", "r2"].into_iter().enumerate() {
        let request = json!({"op": "patch", "patch": clean(&format!("v{i}"), parent), "layout": "now", "scene": false});
        assert_eq!(fast.run_value(&request), run_whole(&mut whole, &request));
    }
    assert_eq!(crate::patch::bounded_edits(), taken + 2);
    assert_eq!(state(&mut fast), state(&mut whole));
}

/// Removed nodes that had content are ids with content that the graph lacks: `unknownNodes` counts them after an in-place removal
/// as after a copying one.
#[test]
fn removed_nodes_with_content_are_counted_as_unknown() {
    let mut fast = session(60, 20, 5);
    let mut whole = session(60, 20, 5);
    let warm = json!({"op": "patch", "patch": clean("w0", "r1"), "layout": "now", "scene": false});
    fast.run_value(&warm);
    run_whole(&mut whole, &warm);
    let set = json!({"op": "payload", "set": {"nodes": {"n0": {"x": 1}}}, "scene": false});
    assert_eq!(fast.run_value(&set), run_whole(&mut whole, &set));
    let taken = crate::patch::bounded_edits();
    let remove = json!({"op": "change", "scene": false, "patch": {"removeNodes": ["n3", "n6"]}});
    assert_eq!(fast.run_value(&remove), run_whole(&mut whole, &remove));
    assert_eq!(crate::patch::bounded_edits(), taken + 1, "in place");
    let probe = json!({"op": "payload", "set": {"nodes": {"n9": {"x": 1}}}, "scene": false});
    let a = fast.run_value(&probe);
    let b = run_whole(&mut whole, &probe);
    assert_eq!(a, b);
    assert_eq!(a["unknownNodes"], 2, "{a}");
}

/// (#583) A bounded session holds the whole structure once: after the import and a read that lays out the deferred view, the chunked
/// whole graph holds no flat copy of itself, and `memory` (which counts the node total without making one) and the query index
/// (named in `memory` once built) leave it so.
#[test]
fn a_bounded_session_holds_the_whole_graph_once() {
    let n = 1400;
    let mut s = EngineSession::new();
    let a = s.run_value(
        &json!({"op": "import", "graph": graph(n, 4, n * 2, 3), "limit": 20, "scene": false, "layout": "defer"}),
    );
    assert_eq!(a["ok"], true, "{a}");
    let held = |s: &EngineSession| s.snapshot_ref().unwrap().full_graph.clone().unwrap();
    assert!(
        held(&s).pinned_flat().is_none(),
        "the import kept a second copy"
    );
    let m = s.run_value(&json!({"op": "memory"}));
    assert_eq!(m["nodes"], n + 4, "{m}");
    assert!(m["parts"].get("queryCache").is_none(), "{m}");
    assert!(
        held(&s).pinned_flat().is_none(),
        "memory made the flat form"
    );
    // A read lays the deferred view out and builds the query index; neither makes the flat form.
    let read = json!({"op": "neighbourhood", "nodeId": "n7", "hops": 2});
    assert_eq!(s.run_value(&read)["ok"], true);
    assert!(
        held(&s).pinned_flat().is_none(),
        "a read made the flat form"
    );
    // The import that lays out at once lends nothing either: the graph it was made from is gone.
    let mut now = EngineSession::new();
    let a = now.run_value(
        &json!({"op": "import", "graph": graph(n, 4, n * 2, 3), "limit": 20, "scene": false}),
    );
    assert_eq!(a["ok"], true, "{a}");
    assert!(!held(&now).has_flat(), "the laid-out import holds two");
    let m = s.run_value(&json!({"op": "memory"}));
    assert!(m["parts"]["queryCache"].as_u64().unwrap() > 0, "{m}");
    let whole = m["parts"]["fullGraph"].as_u64().unwrap();
    let one = crate::memory::source_graph(&held(&s)) as u64;
    assert_eq!(whole, one, "one copy: the chunks");
}

/// (#583) `memory` names the query index by the unshared figure `heap_estimate` uses (what a view shares with its source is
/// counted once, by `structureIndex`): the two agree, and it is never more than the whole store's weight.
#[test]
fn memory_counts_the_query_index_unshared() {
    let mut s = EngineSession::new();
    let a = s.run_value(
        &json!({"op": "import", "graph": graph(300, 3, 600, 3), "limit": 20, "scene": false}),
    );
    assert_eq!(a["ok"], true, "{a}");
    let read = json!({"op": "neighbourhood", "nodeId": "n7", "hops": 2});
    assert_eq!(s.run_value(&read)["ok"], true);
    let m = s.run_value(&json!({"op": "memory"}));
    let named = m["parts"]["queryCache"].as_u64().unwrap() as usize;
    assert_eq!(named, s.cache_bytes(), "{m}");
    assert!(named <= s.cache_total_bytes(), "{m}");
}

/// (#583) A session of the shared store (the way hosts run sessions) reads through the lazily built query structures: `memory` names
/// them too (`queryCache`), so that the total grows by the index's size after the first read, as the same session run alone
/// counts it, and the other answers stay as they were.
#[test]
fn memory_counts_the_query_index_of_a_shared_store_session() {
    use crate::shared_sessions::{SharedSessionStore, Writes};
    let import = json!({"op": "import", "graph": graph(1400, 4, 2800, 3), "limit": 20, "scene": false, "layout": "defer"});
    let read = json!({"op": "neighbourhood", "nodeId": "n7", "hops": 2});
    let memory = |store: &SharedSessionStore, id: u64| -> Value {
        serde_json::from_str(&store.run(id, r#"{"op":"memory"}"#)).unwrap()
    };
    let store = SharedSessionStore::with_limit(None);
    let id = store.open_with(Writes::Copy);
    assert!(store.run(id, &import.to_string()).contains("\"ok\":true"));
    let before = memory(&store, id);
    assert!(before["parts"].get("queryCache").is_none(), "{before}");
    let answer: Value = serde_json::from_str(&store.run(id, &read.to_string())).unwrap();
    assert_eq!(answer["ok"], true, "{answer}");
    let after = memory(&store, id);
    let named = after["parts"]["queryCache"].as_u64().unwrap_or(0);
    // The reference: the same import and read in a session of its own.
    let mut alone = EngineSession::new();
    alone.run_value(&import);
    alone.run_value(&read);
    let reference = alone.cache_bytes() as u64;
    assert!(reference > 0);
    // A fifth: the id tables are smaller since #583, so the 20 KB the two ways count differently weigh more on this small graph.
    let (lo, hi) = (reference * 8 / 10, reference * 12 / 10);
    assert!((lo..=hi).contains(&named), "{named} against {reference}");
    // The total grew by what the part says, and by nothing else that the read does not hold (the first layout may add its own).
    let grew = after["total"].as_u64().unwrap() - before["total"].as_u64().unwrap();
    assert!(grew >= named, "{grew} < {named}");
    store.close(id);
}

/// #965: a patch that removes edges (and nodes) on a bounded view marks them dead in place (no renumbering: the copying path is not
/// taken), and the answers, one after the other and after a read, are those of the copying path. What cannot be planned (a move beside
/// a removal) takes the copying path, and says so by the same answer as ever.
#[test]
fn removals_on_a_bounded_view_stay_in_place_and_a_read_sees_them_compact() {
    let mut fast = session(60, 20, 11);
    let mut whole = session(60, 20, 11);
    let copies = || crate::patch::STAGE_BOUNDED_CALLS.with(std::cell::Cell::get);
    let taken = crate::patch::bounded_edits();
    let mut copied = 0;
    let script = [
        json!({"removeEdges": ["e0", "e5", "e9"]}),
        json!({"removeEdges": ["e2"], "removeNodes": ["n7"]}),
        json!({"edges": [{"id": "e0", "kind": "calls", "source": "n1", "target": "n2"}], "removeEdges": ["e11"]}),
    ];
    for (step, patch) in script.iter().enumerate() {
        let request = json!({"op": "patch", "patch": patch, "scene": false});
        let before = copies();
        let answer = fast.run_value(&request);
        copied += copies() - before;
        assert_eq!(answer, run_whole(&mut whole, &request), "step {step}");
    }
    assert_eq!(crate::patch::bounded_edits() - taken, 3);
    assert_eq!(copied, 0, "no removal took the copying path");
    assert_eq!(state(&mut fast), state(&mut whole));
    // The fallback is the copying path, counted and with the same answer.
    let request = json!({"op": "patch", "scene": false,
        "patch": {"removeNodes": ["n9"], "changeNodes": [{"id": "n8", "parentId": "r1"}]}});
    let before = copies();
    let answer = fast.run_value(&request);
    assert_eq!(copies() - before, 1, "the copying path ran once");
    assert_eq!(answer, run_whole(&mut whole, &request));
    assert_eq!(state(&mut fast), state(&mut whole));
}
