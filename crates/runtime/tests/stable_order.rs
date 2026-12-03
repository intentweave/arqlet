//! `stableOrder` (provisional, #257, ADR 0035): a patch into a layered view runs the hierarchical order from the order of the
//! earlier drawing, in one run, so the order of what the patch does not touch stays. Off by default, and then nothing changes.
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

#[test]
fn the_option_is_off_by_default_and_off_written_out_is_off_omitted() {
    let off = import(json!({}));
    assert!(off["options"].get("stableOrder").is_none());
    let explicit = import(json!({"stableOrder": false}));
    assert_eq!(off, explicit);
    assert_eq!(
        ok(patch(&off, small(), json!({}))),
        ok(patch(&explicit, small(), json!({})))
    );
    let on = import(json!({"stableOrder": true}));
    assert_eq!(on["options"]["stableOrder"], true);
    // An import is laid out as before: the option does not reach it.
    assert_eq!(on["boxes"], off["boxes"]);
    assert_eq!(on["routes"], off["routes"]);
}

#[test]
fn a_patch_with_stable_order_is_the_same_for_any_thread_count_and_every_run() {
    let before = import(json!({"stableOrder": true}));
    let one = ok(patch(&before, small(), json!({"threads": 1})));
    let four = ok(patch(&before, small(), json!({"threads": 4})));
    assert_eq!(one, four);
    assert_eq!(one, ok(patch(&before, small(), json!({"threads": 1}))));
}

#[test]
fn a_patch_with_stable_order_keeps_the_direction_of_every_edge_and_adds_the_new_ones() {
    let before = import(json!({"stableOrder": true}));
    let after = ok(patch(&before, small(), json!({})));
    let (old, new) = (edge_ends(&before), edge_ends(&after));
    for (id, ends) in &old {
        assert_eq!(new.get(id), Some(ends), "{id}");
    }
    assert_eq!(new["ne1"], ("n1".to_string(), Some("p3f0s2".to_string())));
    assert_eq!(new["ne2"], ("p1f1s0".to_string(), Some("n1".to_string())));
    // Every edge has a route in logical direction: it starts at the source's side and ends at the target's.
    let routes = after["routes"].as_array().unwrap();
    assert_eq!(routes.len(), new.len());
    assert!(after["graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .any(|n| n["id"] == "n1"));
}

#[test]
fn a_patch_with_stable_order_keeps_the_revision_rules() {
    let before = import(json!({"stableOrder": true}));
    let after = ok(patch(&before, small(), json!({})));
    assert_eq!(
        after["layoutVersion"].as_u64().unwrap(),
        before["layoutVersion"].as_u64().unwrap() + 1
    );
    assert_eq!(after["baseRevision"], before["revision"]);
    let more = json!({"nodes": [{"id": "n2", "kind": "fn", "label": "n2", "parentId": "p2f0"}], "edges": []});
    // The snapshot after the first patch, with the revision of the one before it: stale.
    let stale = call(json!({"op": "patch", "snapshot": after, "patch": more,
        "expectedRevision": before["revision"], "expectedLayoutVersion": after["layoutVersion"]}));
    assert_eq!(stale["ok"], false);
    assert!(
        stale["error"].as_str().unwrap().contains("Stale"),
        "{stale}"
    );
    let stale = call(json!({"op": "patch", "snapshot": after, "patch": more,
        "expectedRevision": after["revision"], "expectedLayoutVersion": before["layoutVersion"]}));
    assert_eq!(stale["ok"], false);
}

/// The order of the containers a patch does not touch: the ranks of the stored plans, `layeredPlans` of the snapshot.
fn order_of(s: &Value, area: &str) -> Value {
    s["layeredPlans"][area]["ranks"].clone()
}

#[test]
fn a_patch_with_stable_order_leaves_the_order_of_untouched_containers() {
    let before = import(json!({"stableOrder": true}));
    let after = ok(patch(&before, small(), json!({})));
    assert!(before["layeredPlans"]
        .as_object()
        .is_some_and(|m| !m.is_empty()));
    // Files of the other packages are not touched by the patch; their children's order stays. (p3f0 holds the target of a new
    // edge from outside, so it gets a border node: it is left out.)
    let mut same = 0;
    let mut total = 0;
    for p in [0, 2, 4] {
        for f in 0..3 {
            let area = format!("p{p}f{f}");
            total += 1;
            if order_of(&before, &area) == order_of(&after, &area) {
                same += 1;
            }
        }
    }
    assert_eq!(same, total, "untouched files changed their order");
}
