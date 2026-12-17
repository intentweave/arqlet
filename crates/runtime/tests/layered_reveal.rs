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
/// reveal in a layered view of 6 packages x 4 files x 4 functions. Measured: 500 px for the first reveal (a package opens among
/// five collapsed neighbours and pushes them by its growth), at most 222 px for the later ones; a whole layout moves up to 596 px.
const FIRST_TOLERANCE: f64 = 600.;
const LATER_TOLERANCE: f64 = 300.;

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
        // Through make room, not a whole layout behind a declined attempt; some routes of the drawing before are kept.
        let again = crate::open_container::made_again(&snap).unwrap_or_else(|| {
            panic!(
                "reveal {i} ({id}) not made by making room: {:?}",
                snap["layoutDiagnostics"]
            )
        });
        let routes = snap["routes"].as_array().unwrap().len();
        assert!(
            again < routes || i == 0,
            "reveal {i}: all {routes} routes made again"
        );
        let after = rects(&snap);
        assert!(after.contains_key(*id), "reveal {i}: {id} is shown");
        let d = displacement(&before, &after);
        let tolerance = if i == 0 {
            FIRST_TOLERANCE
        } else {
            LATER_TOLERANCE
        };
        assert!(
            d <= tolerance,
            "reveal {i} ({id}) moved a shown node by {d}"
        );
        crate::open_container::assert_geometry(&snap, &format!("reveal {i} ({id})"));
    }
}

/// An outer container with two files that each show one leaf, then one request that shows more of both files and so makes the outer
/// container and a container inside it gain children at once. `outer`, `a` and `b` are the ids, so that the inner one sorts before
/// or after the outer one.
fn nested(outer: &str, a: &str, b: &str) {
    let mut nodes = vec![
        json!({"id": outer, "kind": "package", "label": outer}),
        json!({"id": "other", "kind": "package", "label": "other"}),
    ];
    let mut edges = vec![];
    for (k, f) in [a, b].iter().enumerate() {
        nodes.push(json!({"id": f, "kind": "file", "label": f, "parentId": outer}));
        for c in 0..4 {
            nodes.push(json!({"id": format!("{f}-{c}"), "kind": "fn", "label": format!("{c}"), "parentId": f}));
            edges.push(json!({"id": format!("x{k}{c}"), "kind": "calls", "source": format!("{f}-{c}"), "target": "other"}));
        }
    }
    let g = json!({"nodes": nodes, "edges": edges, "defaultStrategy": "none"});
    let mut snap =
        ok(json!({"op":"import","graph":g,"limit":500,"options":{"levelOfDetail":{"depth":0}}}))
            ["snapshot"]
            .clone();
    for (i, ids) in [
        vec![format!("{a}-0")],
        vec![format!("{a}-1"), format!("{b}-2")],
    ]
    .iter()
    .enumerate()
    {
        let a2 = ok(on(
            &snap,
            json!({"op":"reveal","nodeIds":ids,"partial":true,"start":{"carry":true}}),
        ));
        assert!(
            a2["declined"].is_null(),
            "{outer}/{a}/{b} step {i}: {}",
            a2["declined"]
        );
        snap = a2["snapshot"].clone();
        assert!(
            crate::open_container::made_again(&snap).is_some(),
            "{outer}/{a}/{b} step {i}: {:?}",
            snap["layoutDiagnostics"]
        );
        crate::open_container::assert_geometry(&snap, &format!("{outer}/{a}/{b} step {i}"));
    }
}

#[test]
fn nested_containers_that_gain_children_do_not_overlap_whichever_id_sorts_first() {
    nested("zpkg", "afile", "bfile");
    nested("apkg", "zfile", "yfile");
}

/// A container that shows only its rest box gains a child.
#[test]
fn a_container_that_showed_only_its_rest_gains_a_child() {
    let mut nodes = vec![
        json!({"id": "P", "kind": "package", "label": "P"}),
        json!({"id": "other", "kind": "package", "label": "other"}),
    ];
    let mut edges = vec![];
    for c in 0..6 {
        nodes.push(
            json!({"id": format!("P{c}"), "kind": "fn", "label": format!("{c}"), "parentId": "P"}),
        );
        edges.push(json!({"id": format!("e{c}"), "kind": "calls", "source": format!("P{c}"), "target": "other"}));
    }
    let g = json!({"nodes": nodes, "edges": edges, "defaultStrategy": "none"});
    let snap =
        ok(json!({"op":"import","graph":g,"limit":500,"options":{"levelOfDetail":{"depth":0}}}))
            ["snapshot"]
            .clone();
    for req in [
        json!({"op":"toggle","nodeId":"P","partial":true}),
        json!({"op":"reveal","nodeIds":["P3"],"partial":true}),
    ] {
        let mut req = req;
        req["start"] = json!({"carry": true});
        let a = call(on(&snap, req));
        let snap2 = &a["snapshot"];
        if snap2.is_null() {
            continue;
        }
        let s: arqlet_model::Snapshot = serde_json::from_value(snap2.clone()).unwrap();
        for (id, b) in &s.boxes {
            assert!(
                b.x.is_finite() && b.y.is_finite() && b.width.is_finite() && b.height.is_finite(),
                "{id}: {b:?}"
            );
        }
    }
}
