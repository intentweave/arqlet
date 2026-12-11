//! Provisional (#565): the lowest containers of an overview are arranged independently (each reads only its own members, their
//! radii and the shared start, and writes only its own arrangement; no cache, no random seed, no accumulated state), so the
//! answer is byte for byte the same for any number of threads.
use arqlet_runtime::overview::OverviewSession;
use serde_json::{json, Value};

/// Folders `c0-*` (3), `c1-*` (12), `c2-*` (60 lowest containers) with 12 leaves each, ring and cross edges, cycles,
/// parallel edges and self-loops (a fixed generator, no randomness).
fn graph() -> Value {
    let (tops, mids, lows, per) = (3usize, 12usize, 60usize, 12usize);
    let mut nodes = Vec::new();
    for i in 0..tops {
        nodes.push(json!({"id": format!("c0-{i}"), "kind": "folder", "label": format!("Top {i}"), "parentId": null}));
    }
    for i in 0..mids {
        nodes.push(json!({"id": format!("c1-{i}"), "kind": "folder", "label": format!("Mid {i}"), "parentId": format!("c0-{}", i % tops)}));
    }
    for i in 0..lows {
        nodes.push(json!({"id": format!("c2-{i}"), "kind": "folder", "label": format!("Low {i}"), "parentId": format!("c1-{}", i % mids)}));
    }
    let leaves = lows * per;
    for i in 0..leaves {
        nodes.push(json!({"id": format!("n{i}"), "kind": format!("k{}", i % 5), "label": format!("Node {i}"), "parentId": format!("c2-{}", i / per)}));
    }
    let mut edges = Vec::new();
    let mut e = |a: usize, b: usize| {
        let id = format!("e{}", edges.len());
        edges.push(json!({"id": id, "kind": "calls", "source": format!("n{a}"), "target": format!("n{b}")}));
    };
    for i in 0..leaves {
        e(i, (i / per) * per + (i + 1) % per);
        e(i, (i * 7 + 3) % leaves);
        if i % 11 == 0 {
            e(i, i);
        }
        if i % 13 == 0 {
            e(i, (i * 7 + 3) % leaves);
        }
    }
    json!({"nodes": nodes, "edges": edges})
}

fn run(request: &Value, threads: usize) -> String {
    let mut r = request.clone();
    r["threads"] = json!(threads);
    let mut answer = OverviewSession::default().run(&r, threads);
    // The session epoch counts the sessions of the process, not the layout.
    answer["overview"]["version"] = Value::Null;
    answer.to_string()
}

#[test]
fn the_lowest_containers_are_arranged_identically_for_any_thread_count() {
    let base = json!({"op": "overview", "graph": graph(), "options": {"communities": 0}});
    let one = run(&base, 1);
    assert!(
        one.contains("\"ok\":true"),
        "{}",
        &one[..200.min(one.len())]
    );
    for threads in [2, 4, 8] {
        assert_eq!(run(&base, threads), one, "{threads} threads");
    }
    // With a node budget (cut) and with a work budget (metered, in parallel and then accepted in order).
    let mut cut = base.clone();
    cut["nodeBudget"] = json!(150);
    let mut metered = base.clone();
    metered["workBudget"] = json!(40_000);
    for request in [&cut, &metered] {
        let one = run(request, 1);
        for threads in [2, 4, 8] {
            assert_eq!(run(request, threads), one, "{threads} threads");
        }
    }
}
