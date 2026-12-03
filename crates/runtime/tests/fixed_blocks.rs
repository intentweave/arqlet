//! `fixedBlocks` (provisional, #257, ADR 0035 step 3): with `stableOrder`, a patch keeps the containers it does not touch as
//! blocks (their placement is taken over from the earlier drawing) and places only the touched ones again. Off by default.
use arqlet_runtime::dispatch;
use serde_json::{json, Value};
use std::collections::BTreeMap;

fn call(request: Value) -> Value {
    serde_json::from_str(&dispatch(&request.to_string())).unwrap()
}

fn ok(response: Value) -> Value {
    assert_eq!(response["ok"], true, "{response}");
    response["snapshot"].clone()
}

fn patch(snapshot: &Value, patch: Value, extra: Value) -> Value {
    let mut r = json!({"op": "patch", "snapshot": snapshot, "patch": patch,
        "expectedRevision": snapshot["revision"], "expectedLayoutVersion": snapshot["layoutVersion"]});
    for (k, v) in extra.as_object().unwrap() {
        r[k] = v.clone();
    }
    call(r)
}

/// Five packages of three files of four functions, layered by default: calls in the file, between the files of a package and
/// from each package to the next.
fn view() -> Value {
    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    for p in 0..5 {
        nodes.push(json!({"id": format!("p{p}"), "kind": "package", "label": format!("p{p}")}));
        for f in 0..3 {
            let file = format!("p{p}f{f}");
            nodes.push(
                json!({"id": file, "kind": "file", "label": file, "parentId": format!("p{p}")}),
            );
            for s in 0..4 {
                nodes.push(json!({"id": format!("{file}s{s}"), "kind": "fn", "label": format!("s{s}"), "parentId": file}));
                if s > 0 {
                    edges.push(json!({"id": format!("{file}e{s}"), "kind": "calls",
                        "source": format!("{file}s{}", s - 1), "target": format!("{file}s{s}")}));
                }
            }
            if f > 0 {
                edges.push(json!({"id": format!("p{p}g{f}"), "kind": "calls",
                    "source": format!("p{p}f{}s3", f - 1), "target": format!("{file}s0")}));
            }
        }
        edges.push(json!({"id": format!("x{p}"), "kind": "calls",
            "source": format!("p{p}f0s1"), "target": format!("p{}f2s2", (p + 1) % 5)}));
    }
    json!({"nodes": nodes, "edges": edges})
}

fn import(options: Value) -> Value {
    let mut options = options;
    if options.get("fixedBlocks").is_none() {
        options["fixedBlocks"] = json!(true);
    }
    options["stableOrder"] = json!(true);
    ok(call(
        json!({"op": "import", "graph": view(), "limit": 1000, "options": options}),
    ))
}

/// One function in a file with a call to a function of another package.
fn small() -> Value {
    json!({"nodes": [{"id": "n1", "kind": "fn", "label": "n1", "parentId": "p1f1"}],
        "edges": [{"id": "ne1", "kind": "calls", "source": "n1", "target": "p3f0s2"},
                  {"id": "ne2", "kind": "calls", "source": "p1f1s0", "target": "n1"}]})
}

fn edge_ends(s: &Value) -> BTreeMap<String, (String, Option<String>)> {
    s["graph"]["edges"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            (
                e["id"].as_str().unwrap().to_string(),
                (
                    e["source"].as_str().unwrap().to_string(),
                    e["target"].as_str().map(String::from),
                ),
            )
        })
        .collect()
}

/// A function with a self-loop and a parallel pair of calls, in a file.
fn loops() -> Value {
    json!({"nodes": [{"id": "n1", "kind": "fn", "label": "n1", "parentId": "p1f1"}],
        "edges": [{"id": "l1", "kind": "calls", "source": "n1", "target": "n1"},
                  {"id": "a1", "kind": "calls", "source": "p1f1s0", "target": "n1"},
                  {"id": "a2", "kind": "calls", "source": "p1f1s0", "target": "n1"},
                  {"id": "a3", "kind": "calls", "source": "n1", "target": "p1f1s0"}]})
}

fn diagnostics(s: &Value) -> Vec<String> {
    s["layoutDiagnostics"]
        .as_array()
        .map(|d| {
            d.iter()
                .filter_map(|x| x.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn the_option_is_off_by_default_and_adds_nothing_to_a_snapshot_without_it() {
    let plain = import(json!({"fixedBlocks": false, "stableOrder": true}));
    assert!(plain["options"].get("fixedBlocks").is_none());
    assert!(plain.get("placementBoxes").is_none());
    assert!(plain.get("placementPlans").is_none());
    let on = import(json!({}));
    assert_eq!(on["options"]["fixedBlocks"], true);
    assert!(on["placementBoxes"]
        .as_object()
        .is_some_and(|m| !m.is_empty()));
    // The layout of an import is the same.
    assert_eq!(on["boxes"], plain["boxes"]);
    assert_eq!(on["routes"], plain["routes"]);
    // Without stableOrder the option does nothing.
    let alone = ok(call(json!({"op": "import", "graph": view(), "limit": 1000,
        "options": {"fixedBlocks": true}})));
    assert!(alone.get("placementBoxes").is_none());
}

#[test]
fn a_patch_keeps_the_untouched_containers_as_blocks() {
    let before = import(json!({}));
    let after = ok(patch(&before, small(), json!({})));
    let notes = diagnostics(&after);
    assert!(
        notes
            .iter()
            .any(|n| n.starts_with("Fixed blocks:") && n.contains("touched")),
        "{:?}",
        notes
            .iter()
            .filter(|n| n.starts_with("Fixed"))
            .collect::<Vec<_>>()
    );
    // The placement boxes of containers the patch does not touch are those of the drawing before.
    for area in ["p0", "p0f0", "p2f1", "p4f2", "p0f0s1"] {
        assert_eq!(
            before["placementBoxes"][area], after["placementBoxes"][area],
            "{area}"
        );
    }
    assert_ne!(
        before["placementBoxes"]["p1f1"],
        after["placementBoxes"]["p1f1"]
    );
}

#[test]
fn a_patch_with_fixed_blocks_is_the_same_for_any_thread_count_and_every_run() {
    let before = import(json!({}));
    let one = ok(patch(&before, small(), json!({"threads": 1})));
    let four = ok(patch(&before, small(), json!({"threads": 4})));
    assert_eq!(one, four);
    assert_eq!(one, ok(patch(&before, small(), json!({"threads": 1}))));
}

#[test]
fn a_patch_with_fixed_blocks_keeps_edge_direction_loops_and_parallel_edges() {
    let before = import(json!({}));
    let after = ok(patch(&before, loops(), json!({})));
    let (old, new) = (edge_ends(&before), edge_ends(&after));
    for (id, ends) in &old {
        assert_eq!(new.get(id), Some(ends), "{id}");
    }
    assert_eq!(new["l1"], ("n1".to_string(), Some("n1".to_string())));
    assert_eq!(new["a1"], ("p1f1s0".to_string(), Some("n1".to_string())));
    assert_eq!(new["a3"], ("n1".to_string(), Some("p1f1s0".to_string())));
    let routes = after["routes"].as_array().unwrap();
    assert_eq!(routes.len(), new.len());
    let ids: std::collections::BTreeSet<&str> =
        routes.iter().map(|r| r["id"].as_str().unwrap()).collect();
    assert_eq!(ids.len(), new.len());
}

#[test]
fn a_patch_with_fixed_blocks_draws_no_more_than_the_option_off_and_keeps_the_revision_rules() {
    let before = import(json!({}));
    let after = ok(patch(&before, small(), json!({})));
    let plain_before = import(json!({"fixedBlocks": false}));
    let plain_after = ok(patch(&plain_before, small(), json!({})));
    let metrics = |s: &Value| -> (u64, u64) {
        let m = call(json!({"op": "metrics", "snapshot": s}));
        (
            m["metrics"]["crossings"].as_u64().unwrap_or(0),
            m["metrics"]["bends"].as_u64().unwrap_or(0),
        )
    };
    let (c1, b1) = metrics(&after);
    let (c2, b2) = metrics(&plain_after);
    assert!(c1 as f64 <= c2 as f64 * 1.05 + 5., "{c1} against {c2}");
    assert!(b1 as f64 <= b2 as f64 * 1.05 + 5., "{b1} against {b2}");
    assert_eq!(
        after["layoutVersion"].as_u64().unwrap(),
        before["layoutVersion"].as_u64().unwrap() + 1
    );
    assert_eq!(after["baseRevision"], before["revision"]);
    let stale = patch(&before, small(), json!({"expectedRevision": "nope"}));
    assert_eq!(stale["ok"], false);
}

#[test]
fn a_patch_that_touches_most_containers_is_laid_out_without_blocks() {
    let before = import(json!({}));
    // An edge from every package to the next touches every container above its ends.
    let edges: Vec<Value> = (0..5)
        .map(|p| {
            json!({"id": format!("w{p}"), "kind": "calls",
            "source": format!("p{p}f1s1"), "target": format!("p{}f1s2", (p + 2) % 5)})
        })
        .collect();
    let wide = json!({"nodes": [], "edges": edges});
    let after = ok(patch(&before, wide, json!({})));
    assert!(
        diagnostics(&after)
            .iter()
            .any(|n| n.starts_with("Fixed blocks: off")),
        "{:?}",
        diagnostics(&after)
    );
    assert_eq!(
        after["routes"].as_array().unwrap().len(),
        edge_ends(&after).len()
    );
}
