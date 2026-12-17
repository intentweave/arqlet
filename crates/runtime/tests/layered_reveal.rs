//! #918 exploration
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

#[test]
#[ignore]
fn explore() {
    for strategy in ["none"] {
        for carry in [false, true] {
            let g = graph(6, 4, 4, strategy);
            let mut snap = ok(json!({"op":"import","graph":g,"limit":5000,"options":{"levelOfDetail":{"depth":0}}}))["snapshot"].clone();
            let mut worst = 0f64;
            let mut line = String::new();
            for (i, id) in [
                "p0f0s0", "p3f2s1", "p1f1s3", "p0f2s2", "p4f0s0", "p2f3s1", "p3f2s3", "p5f1s0",
            ]
            .iter()
            .enumerate()
            {
                let before = rects(&snap);
                let mut req = json!({"op":"reveal","nodeIds":[id],"partial":true});
                if carry {
                    req["start"] = json!({"carry": true});
                }
                let a = ok(on(&snap, req));
                snap = a["snapshot"].clone();
                let after = rects(&snap);
                let mut m = 0f64;
                let mut n = 0;
                for (k, (x, y)) in &before {
                    if let Some((x2, y2)) = after.get(k) {
                        let d = (x2 - x).abs().max((y2 - y).abs());
                        if d > 0.5 {
                            n += 1;
                        }
                        m = m.max(d);
                    }
                }
                worst = worst.max(m);
                line += &format!(
                    " [{i}: max {m:.0} moved {n}/{} decl {}]",
                    before.len(),
                    a["declined"]
                );
            }
            eprintln!("{strategy} carry={carry} worst {worst:.0}{line}");
        }
    }
}
