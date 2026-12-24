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

/// #1092: an `overlayAdd` that the work budget declines takes about the time the budget states. The budget counts steps of
/// about 8 ns; the nudge used to charge one step per route per call, a step of its own cost 0.4 to 0.8 us, so a code index of
/// 3000 nodes (4501 edges) ran 28 to 50 s before it declined. The bound is loose (8 times the stated time, plus half a second
/// for what the budget does not count: reading the snapshot, building the answer), and measured only where the code is
/// optimised.
fn declined_in_the_stated_time(symbols: usize) {
    let graph = code_index(symbols);
    let full = call(json!({"op": "import", "graph": graph, "limit": symbols}));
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
    eprintln!(
        "overlayAdd of {symbols} symbols: {took:?}, {}",
        added["error"]
    );
    if added["ok"] == true {
        return;
    }
    let error = added["error"].as_str().unwrap_or_default();
    // "work budget: 2347779 steps of 2347100 taken (router ..."
    let numbers: Vec<u64> = error
        .strip_prefix("work budget: ")
        .map(|rest| {
            rest.split(' ')
                .filter_map(|w| w.parse::<u64>().ok())
                .take(2)
                .collect()
        })
        .unwrap_or_default();
    assert!(
        numbers.len() == 2,
        "declined, but not for the work budget: {added}"
    );
    if !cfg!(debug_assertions) {
        let stated = Duration::from_nanos(numbers[1].saturating_mul(8));
        assert!(
            took < stated * 8 + Duration::from_millis(500),
            "overlayAdd took {took:?} for a budget of {} steps (stated {stated:?}): {error}",
            numbers[1]
        );
    }
}

#[test]
#[ignore = "wall-clock bound: run on a quiet host (`--ignored`); shared CI runners make it flaky"]
fn overlay_add_declined_by_the_budget_takes_the_stated_time() {
    declined_in_the_stated_time(500);
}

/// The acceptance input of #1092: 3000 nodes, 4501 edges. Slow to import, so run on request.
#[test]
#[ignore]
fn overlay_add_on_a_3000_node_code_index_declines_in_the_stated_time() {
    declined_in_the_stated_time(3000);
}
