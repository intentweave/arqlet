//! #1078: `overlayAdd` that shows every edge of a compact view (the edges were hidden with their room taken) must answer within
//! a bound. The nudge that separates routes sharing a line compared every candidate move with all the routes around it, and
//! those with each other: a few hundred edges took tens of seconds, and thousands did not finish. The answer (done, or refused
//! with the reason) is the same as before; only the time changes.
use arqlet_runtime::dispatch;
use serde_json::{json, Value};
use std::time::{Duration, Instant};

fn call(request: Value) -> Value {
    serde_json::from_str(&dispatch(&request.to_string())).unwrap()
}

/// A code index in the demo's shape: files hold symbols, calls mostly stay inside the file, some reach other files.
fn code_index(symbols: usize) -> Value {
    let (mut nodes, mut edges) = (Vec::new(), Vec::new());
    let mut seed: u64 = 1;
    let mut next = |m: usize| {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((seed >> 33) as usize) % m
    };
    for s in 0..symbols {
        nodes.push(json!({"id": format!("s{s}"), "kind": "symbol", "label": format!("s{s}")}));
    }
    for s in 0..symbols {
        for _ in 0..3 {
            let near = next(10) < 7;
            let t = if near {
                (s / 20) * 20 + next(20)
            } else {
                next(symbols)
            };
            let t = t.min(symbols - 1);
            edges.push(json!({"id": format!("e{}", edges.len()), "kind": "call", "source": format!("s{s}"), "target": format!("s{t}")}));
        }
    }
    json!({"nodes": nodes, "edges": edges})
}

#[test]
fn overlay_add_of_all_edges_answers_within_a_bound() {
    let graph = code_index(300);
    let full = call(json!({"op": "import", "graph": graph, "limit": 300}));
    assert_eq!(full["ok"], true, "{full}");
    let s = &full["snapshot"];
    let hidden = call(json!({"op": "filter", "snapshot": s,
        "hide": {"edgeKinds": ["call"], "compact": true},
        "expectedRevision": s["revision"], "expectedLayoutVersion": s["layoutVersion"]}));
    assert_eq!(hidden["ok"], true, "{hidden}");
    let s = &hidden["snapshot"];
    let t = Instant::now();
    let added = call(
        json!({"op": "overlayAdd", "snapshot": s, "show": {"edgeKinds": ["call"]},
        "expectedRevision": s["revision"], "expectedLayoutVersion": s["layoutVersion"]}),
    );
    let took = t.elapsed();
    // Done, or refused with a reason: either is an answer; not finishing is the bug.
    assert!(added["ok"] == true || added["error"].is_string(), "{added}");
    // About 1 s optimised and 12 s in debug; before the fix, minutes.
    let bound = Duration::from_secs(if cfg!(debug_assertions) { 60 } else { 10 });
    assert!(took < bound, "overlayAdd took {took:?}");
}
