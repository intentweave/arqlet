//! #918: `reveal` with `start: {carry: true}` in a layered view keeps shown nodes in place.
use arqlet_runtime::dispatch;
use serde_json::{json, Value};
use std::collections::BTreeMap;

fn call(request: Value) -> Value {
    serde_json::from_str(&dispatch(&request.to_string())).unwrap()
}
fn ok(request: Value) -> Value {
    let a = call(request);
    assert_eq!(a["ok"], true, "{a}");
    a
}
fn on(snapshot: &Value, mut request: Value) -> Value {
    request["snapshot"] = snapshot.clone();
    request["expectedRevision"] = snapshot["revision"].clone();
    request["expectedLayoutVersion"] = snapshot["layoutVersion"].clone();
    request
}
fn rects(snapshot: &Value) -> BTreeMap<String, (f64, f64)> {
    let scene = ok(json!({"op": "scene", "snapshot": snapshot}))["scene"].clone();
    scene["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| {
            (
                n["id"].as_str().unwrap().to_string(),
                (
                    n["bounds"]["x"].as_f64().unwrap(),
                    n["bounds"]["y"].as_f64().unwrap(),
                ),
            )
        })
        .collect()
}
fn graph(p: usize, f: usize, s: usize, strategy: &str) -> Value {
    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    for a in 0..p {
        nodes.push(json!({"id": format!("p{a}"), "kind": "package", "label": format!("p{a}")}));
        for b in 0..f {
            let file = format!("p{a}f{b}");
            nodes.push(
                json!({"id": file, "kind": "file", "label": file, "parentId": format!("p{a}")}),
            );
            for c in 0..s {
                nodes.push(json!({"id": format!("{file}s{c}"), "kind": "fn", "label": format!("s{c}"), "parentId": file}));
                if c > 0 {
                    edges.push(json!({"id": format!("{file}e{c}"), "kind": "calls", "source": format!("{file}s{}", c - 1), "target": format!("{file}s{c}")}));
                }
            }
            if b > 0 {
                edges.push(json!({"id": format!("p{a}g{b}"), "kind": "calls", "source": format!("p{a}f{}s{}", b - 1, s - 1), "target": format!("{file}s0")}));
            }
        }
        let next = (a + 1) % p;
        edges.push(json!({"id": format!("x{a}"), "kind": "calls", "source": format!("p{a}f0s1"), "target": format!("p{next}f{}s0", f - 1)}));
        edges.push(json!({"id": format!("z{a}"), "kind": "calls", "source": format!("p{a}f{}s0", f - 1), "target": format!("p{}f0s{}", (a + 2) % p, s - 1)}));
    }
    json!({"nodes": nodes, "edges": edges, "defaultStrategy": strategy})
}

/// Max displacement (px, either axis) of a node shown in both snapshots.
fn displacement(
    before: &BTreeMap<String, (f64, f64)>,
    after: &BTreeMap<String, (f64, f64)>,
) -> f64 {
    before
        .iter()
        .filter_map(|(k, (x, y))| {
            after
                .get(k)
                .map(|(x2, y2)| (x2 - x).abs().max((y2 - y).abs()))
        })
        .fold(0., f64::max)
}

/// The stated tolerance (#918): with `start: {carry: true}`, a node shown before moves by at most this much per single-node
/// reveal in a layered view of 6 packages x 4 files x 4 functions (the first reveal opens a package among collapsed neighbours
/// and pushes them by its growth: 500 px; the later ones stay under 250 px; a whole layout moves up to 596 px).
const TOLERANCE: f64 = 520.;

fn import() -> Value {
    ok(
        json!({"op":"import","graph":graph(6, 4, 4, "none"),"limit":5000,
        "options":{"levelOfDetail":{"depth":0}}}),
    )["snapshot"]
        .clone()
}

#[test]
fn reveal_with_carry_keeps_shown_nodes_in_place_over_repeated_reveals() {
    let ids = [
        "p0f0s0", "p3f2s1", "p1f1s3", "p0f2s2", "p4f0s0", "p2f3s1", "p3f2s3", "p5f1s0",
    ];
    let mut snap = import();
    for (i, id) in ids.iter().enumerate() {
        let before = rects(&snap);
        let a = ok(on(
            &snap,
            json!({"op":"reveal","nodeIds":[id],"partial":true,"start":{"carry":true}}),
        ));
        assert!(
            a["declined"].is_null(),
            "reveal {i} ({id}) declined: {}",
            a["declined"]
        );
        snap = a["snapshot"].clone();
        let after = rects(&snap);
        assert!(after.contains_key(*id), "reveal {i}: {id} is shown");
        let d = displacement(&before, &after);
        assert!(
            d <= TOLERANCE,
            "reveal {i} ({id}) moved a shown node by {d}"
        );
        crate::open_container::assert_geometry(&snap, &format!("reveal {i} ({id})"));
    }
}

#[test]
fn reveal_without_start_lays_the_view_out_whole() {
    let mut snap = import();
    let mut worst = 0f64;
    for id in ["p0f0s0", "p3f2s1", "p1f1s3"] {
        let before = rects(&snap);
        snap = ok(on(
            &snap,
            json!({"op":"reveal","nodeIds":[id],"partial":true}),
        ))["snapshot"]
            .clone();
        worst = worst.max(displacement(&before, &rects(&snap)));
    }
    assert!(
        worst > TOLERANCE,
        "the default moves shown nodes freely: {worst}"
    );
}
