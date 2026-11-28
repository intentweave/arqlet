//! `incrementalPatch` (provisional, #257, ADR 0029 B): a patch into a view that does not abstract keeps the places of what it
//! does not touch, places the new nodes inside their containers, and says in `layoutDiagnostics` whether the local path ran.
use arqlet_runtime::dispatch;
use serde_json::{json, Value};
use std::collections::BTreeMap;

const LOCAL: &str = "incrementalPatch: local";
const FULL: &str = "incrementalPatch: full layout";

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

/// Twelve containers of six children each in an organic view: a ring inside each container, and one edge from each
/// container's first child to the next container's second child.
fn view() -> Value {
    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    for c in 0..12 {
        nodes.push(json!({"id": format!("c{c}"), "kind": "group", "label": format!("c{c}")}));
        for f in 0..6 {
            nodes.push(json!({"id": format!("c{c}f{f}"), "kind": "file", "label": format!("f{f}"), "parentId": format!("c{c}")}));
            edges.push(json!({"id": format!("in{c}-{f}"), "kind": "calls", "source": format!("c{c}f{f}"), "target": format!("c{c}f{}", (f + 1) % 6)}));
        }
        edges.push(json!({"id": format!("x{c}"), "kind": "calls", "source": format!("c{c}f0"), "target": format!("c{}f1", (c + 1) % 12)}));
    }
    json!({"nodes": nodes, "edges": edges, "defaultStrategy": "organic"})
}

fn import(options: Value) -> Value {
    ok(call(
        json!({"op": "import", "graph": view(), "limit": 1000, "options": options}),
    ))
}

/// Two new files in `c3` with edges to its files and to another container.
fn small() -> Value {
    json!({"nodes": [
        {"id": "n1", "kind": "file", "label": "n1", "parentId": "c3"},
        {"id": "n2", "kind": "file", "label": "n2", "parentId": "c3"}],
    "edges": [
        {"id": "ne1", "kind": "calls", "source": "n1", "target": "c3f2"},
        {"id": "ne2", "kind": "calls", "source": "c3f4", "target": "n2"},
        {"id": "ne3", "kind": "calls", "source": "n1", "target": "n2"},
        {"id": "ne4", "kind": "calls", "source": "n2", "target": "c7f3"}]})
}

fn diagnostics(s: &Value) -> Vec<String> {
    s["layoutDiagnostics"]
        .as_array()
        .map(|a| a.iter().map(|d| d.as_str().unwrap().to_string()).collect())
        .unwrap_or_default()
}

fn took(s: &Value, what: &str) -> bool {
    diagnostics(s).iter().any(|d| d.starts_with(what))
}

fn rect(s: &Value, id: &str) -> [f64; 4] {
    let b = &s["boxes"][id];
    ["x", "y", "width", "height"]
        .map(|k| b[k].as_f64().unwrap_or_else(|| panic!("{id} has no box")))
}

/// The box of a node in absolute coordinates.
fn absolute(s: &Value, id: &str) -> [f64; 4] {
    let parents: BTreeMap<&str, Option<&str>> = s["graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| (n["id"].as_str().unwrap(), n["parentId"].as_str()))
        .collect();
    let mut r = rect(s, id);
    let mut at = parents[id];
    while let Some(p) = at {
        let q = rect(s, p);
        r[0] += q[0];
        r[1] += q[1];
        at = parents[p];
    }
    r
}

#[test]
fn a_small_patch_keeps_what_it_does_not_touch_and_places_new_nodes_inside_their_container() {
    let before = import(json!({"incrementalPatch": true}));
    let after = ok(patch(&before, small(), json!({})));
    assert!(took(&after, LOCAL), "{:?}", diagnostics(&after));
    // Every node of the earlier drawing keeps its box, bit for bit, except c3 (it grew) and the containers it pushed aside,
    // which keep their size: boxes are relative to the parent, so the content of a pushed container moves with it. The old
    // files of c3 stay where they were.
    for n in before["graph"]["nodes"].as_array().unwrap() {
        let id = n["id"].as_str().unwrap();
        if id == "c3" {
            continue;
        }
        if n["parentId"].is_null() {
            let (b, a) = (rect(&before, id), rect(&after, id));
            assert_eq!(b[2..], a[2..], "{id} changed its size");
        } else {
            assert_eq!(before["boxes"][id], after["boxes"][id], "{id} moved");
        }
    }
    // The new nodes lie inside c3 (relative coordinates inside its box), clear of their siblings.
    let c3 = rect(&after, "c3");
    let siblings: Vec<String> = (0..6)
        .map(|f| format!("c3f{f}"))
        .chain(["n1".to_string(), "n2".to_string()])
        .collect();
    for id in ["n1", "n2"] {
        let r = rect(&after, id);
        assert!(
            r[0] >= 0. && r[1] >= 0. && r[0] + r[2] <= c3[2] + 1e-9 && r[1] + r[3] <= c3[3] + 1e-9,
            "{id} outside c3"
        );
    }
    for (i, a) in siblings.iter().enumerate() {
        for b in &siblings[i + 1..] {
            let (p, q) = (rect(&after, a), rect(&after, b));
            let apart = p[0] + p[2] <= q[0]
                || q[0] + q[2] <= p[0]
                || p[1] + p[3] <= q[1]
                || q[1] + q[3] <= p[1];
            assert!(apart, "{a} and {b} overlap");
        }
    }
    // No two containers overlap after c3 grew.
    let tops: Vec<String> = (0..12).map(|c| format!("c{c}")).collect();
    for (i, a) in tops.iter().enumerate() {
        for b in &tops[i + 1..] {
            let (p, q) = (rect(&after, a), rect(&after, b));
            let apart = p[0] + p[2] <= q[0]
                || q[0] + q[2] <= p[0]
                || p[1] + p[3] <= q[1]
                || q[1] + q[3] <= p[1];
            assert!(apart, "{a} and {b} overlap");
        }
    }
    // Every edge is drawn in its logical direction: the route starts at the source and ends at the target.
    let routes: BTreeMap<&str, &Value> = after["routes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| (r["id"].as_str().unwrap(), r))
        .collect();
    for e in after["graph"]["edges"].as_array().unwrap() {
        let route = routes
            .get(e["id"].as_str().unwrap())
            .unwrap_or_else(|| panic!("no route for {e}"));
        let points = route["points"].as_array().unwrap();
        let near = |p: &Value, id: &str| {
            let r = absolute(&after, id);
            let (x, y) = (p["x"].as_f64().unwrap(), p["y"].as_f64().unwrap());
            x >= r[0] - 2. && x <= r[0] + r[2] + 2. && y >= r[1] - 2. && y <= r[1] + r[3] + 2.
        };
        assert!(
            near(&points[0], e["source"].as_str().unwrap()),
            "{} does not start at its source",
            e["id"]
        );
        assert!(
            near(points.last().unwrap(), e["target"].as_str().unwrap()),
            "{} does not end at its target",
            e["id"]
        );
    }
    assert_eq!(after["revision"], before["revision"].as_u64().unwrap() + 1);
    assert_eq!(after["baseRevision"], before["revision"]);
}

#[test]
fn a_patch_that_brings_much_of_the_view_is_laid_out_in_full() {
    let before = import(json!({"incrementalPatch": true}));
    let nodes: Vec<Value> = (0..30)
        .map(|k| json!({"id": format!("m{k}"), "kind": "file", "label": format!("m{k}"), "parentId": format!("c{}", k % 4)}))
        .collect();
    let edges: Vec<Value> = (0..30)
        .map(|k| json!({"id": format!("me{k}"), "kind": "calls", "source": format!("m{k}"), "target": format!("c{}f0", (k + 5) % 12)}))
        .collect();
    let after = ok(patch(
        &before,
        json!({"nodes": nodes, "edges": edges}),
        json!({}),
    ));
    assert!(took(&after, FULL), "{:?}", diagnostics(&after));
    assert!(!took(&after, LOCAL));
    // A new container with its content is laid out in full too.
    let with_container = json!({"nodes": [
        {"id": "g", "kind": "group", "label": "g"},
        {"id": "g1", "kind": "file", "label": "g1", "parentId": "g"}], "edges": []});
    let after = ok(patch(&before, with_container, json!({})));
    assert!(took(&after, FULL), "{:?}", diagnostics(&after));
}

#[test]
fn without_the_option_a_patch_is_laid_out_as_before() {
    let off = import(json!({}));
    assert!(off["options"].get("incrementalPatch").is_none());
    let after = ok(patch(&off, small(), json!({})));
    assert!(after["options"].get("incrementalPatch").is_none());
    assert!(diagnostics(&after)
        .iter()
        .all(|d| !d.starts_with("incrementalPatch")));
    // The option off written out is the option omitted.
    let explicit = import(json!({"incrementalPatch": false}));
    assert_eq!(off, explicit);
    assert_eq!(after, ok(patch(&explicit, small(), json!({}))));
}

#[test]
fn the_local_patch_is_identical_for_any_thread_count() {
    let before = import(json!({"incrementalPatch": true}));
    let one = ok(patch(&before, small(), json!({"threads": 1})));
    let four = ok(patch(&before, small(), json!({"threads": 4})));
    assert!(took(&one, LOCAL));
    assert_eq!(one, four);
}

#[test]
fn a_stale_revision_is_refused() {
    let before = import(json!({"incrementalPatch": true}));
    let after = ok(patch(&before, small(), json!({})));
    let stale = call(
        json!({"op": "patch", "snapshot": after, "patch": small_second(),
        "expectedRevision": before["revision"], "expectedLayoutVersion": after["layoutVersion"]}),
    );
    assert_eq!(stale["ok"], false);
    assert!(
        stale["error"].as_str().unwrap().contains("Stale"),
        "{stale}"
    );
    let stale = call(
        json!({"op": "patch", "snapshot": after, "patch": small_second(),
        "expectedRevision": after["revision"], "expectedLayoutVersion": before["layoutVersion"]}),
    );
    assert_eq!(stale["ok"], false);
}

fn small_second() -> Value {
    json!({"nodes": [{"id": "z1", "kind": "file", "label": "z1", "parentId": "c5"}], "edges": []})
}

#[test]
fn a_patch_of_edges_only_keeps_every_box() {
    let before = import(json!({"incrementalPatch": true}));
    let after = ok(patch(
        &before,
        json!({"edges": [{"id": "late", "kind": "calls", "source": "c1f2", "target": "c2f3"}]}),
        json!({}),
    ));
    assert!(took(&after, LOCAL), "{:?}", diagnostics(&after));
    // Held to rounding (the places pass through the frame of their area), as for a patch without the option.
    for (id, b) in before["boxes"].as_object().unwrap() {
        for k in ["x", "y", "width", "height"] {
            let (p, q) = (
                after["boxes"][id][k].as_f64().unwrap(),
                b[k].as_f64().unwrap(),
            );
            assert!((p - q).abs() < 1e-6, "{id}.{k}: {q} -> {p}");
        }
    }
}
