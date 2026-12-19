//! Provisional (#726, ADR 0055 amendment "organic and pack drawn as containers"): one lens request in one process, for a
//! measurement of instructions and quality of the layered, organic and pack scene renderings on a seeded synthetic graph (the
//! generated views of `lens_switch`). Run it under `/usr/bin/time -l` for instructions retired and the peak memory.
//!
//!     cargo build --release -p arqlet-runtime --example lens_scene
//!     /usr/bin/time -l ./target/release/examples/lens_scene <persons> <institutions> <seed> <lens> <rendering>
//!
//! `lens`: `workplace` (grouping by `worksAt`, awards filtered out) or `kindWorkplace` (by kind, then `worksAt`). `rendering`:
//! `baseline` (builds the request, no layout), `layered`, `organic`, `pack`. Prints one JSON line: the boxes, routes, bends,
//! crossings, line-node hits, overlaps, geometry issues and the area of the scene.
use arqlet_runtime::dispatch;
use serde_json::{json, Value};
use std::collections::BTreeMap;

fn lcg(state: &mut u64) -> u64 {
    *state = state
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    *state >> 33
}

fn graph(persons: u64, institutions: u64, seed: u64) -> Value {
    let mut s = seed;
    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    for i in 0..institutions {
        nodes.push(json!({"id": format!("i{i}"), "kind": "institution", "label": format!("Institution {i}")}));
    }
    for i in 0..institutions / 4 {
        nodes.push(json!({"id": format!("a{i}"), "kind": "award", "label": format!("Award {i}")}));
    }
    for p in 0..persons {
        nodes
            .push(json!({"id": format!("p{p}"), "kind": "person", "label": format!("Person {p}")}));
        edges.push(json!({"id": format!("w{p}"), "kind": "worksAt", "source": format!("p{p}"), "target": format!("i{}", lcg(&mut s) % institutions)}));
        if lcg(&mut s) % 5 == 0 {
            edges.push(json!({"id": format!("w{p}b"), "kind": "worksAt", "source": format!("p{p}"), "target": format!("i{}", lcg(&mut s) % institutions)}));
        }
        if lcg(&mut s) % 8 == 0 {
            edges.push(json!({"id": format!("x{p}"), "kind": "award", "source": format!("p{p}"), "target": format!("a{}", lcg(&mut s) % (institutions / 4))}));
        }
        for k in 0..2 {
            let q = lcg(&mut s) % persons;
            if q != p {
                edges.push(json!({"id": format!("k{p}_{k}"), "kind": "knows", "source": format!("p{p}"), "target": format!("p{q}")}));
            }
        }
    }
    json!({"nodes": nodes, "edges": edges})
}

type Rect = (f64, f64, f64, f64);

fn rect(n: &Value) -> Rect {
    let f = |k: &str| n["bounds"][k].as_f64().unwrap();
    (f("x"), f("y"), f("width"), f("height"))
}

fn overlap(a: Rect, b: Rect) -> bool {
    let e = 1e-6;
    a.0 < b.0 + b.2 - e && b.0 < a.0 + a.2 - e && a.1 < b.1 + b.3 - e && b.1 < a.1 + a.3 - e
}

type P = (f64, f64);

fn hits(p: P, q: P, r: Rect) -> bool {
    let (mut t0, mut t1) = (0f64, 1f64);
    let d = (q.0 - p.0, q.1 - p.1);
    let s = 1e-3;
    for (p0, dd, l, h) in [
        (p.0, d.0, r.0 + s, r.0 + r.2 - s),
        (p.1, d.1, r.1 + s, r.1 + r.3 - s),
    ] {
        if dd.abs() < 1e-12 {
            if p0 <= l || p0 >= h {
                return false;
            }
        } else {
            let (a, b) = ((l - p0) / dd, (h - p0) / dd);
            let (a, b) = if a < b { (a, b) } else { (b, a) };
            t0 = t0.max(a);
            t1 = t1.min(b);
            if t0 >= t1 {
                return false;
            }
        }
    }
    true
}

fn cross(a: (P, P), b: (P, P)) -> bool {
    let o = |p: P, q: P, r: P| (q.0 - p.0) * (r.1 - p.1) - (q.1 - p.1) * (r.0 - p.0);
    let (d1, d2) = (o(a.0, a.1, b.0), o(a.0, a.1, b.1));
    let (d3, d4) = (o(b.0, b.1, a.0), o(b.0, b.1, a.1));
    d1 * d2 < -1e-9 && d3 * d4 < -1e-9
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let persons: u64 = a[1].parse().unwrap();
    let institutions: u64 = a[2].parse().unwrap();
    let seed: u64 = a[3].parse().unwrap();
    let workplace = json!({"by": {"relation": "worksAt", "container": "target"}});
    let grouping = match a[4].as_str() {
        "workplace" => json!([workplace]),
        "kindWorkplace" => json!([{"by": "kind"}, workplace]),
        other => panic!("lens {other}"),
    };
    let render = match a[5].as_str() {
        "layered" | "baseline" => json!({"strategy": "layered", "as": "containers"}),
        s @ ("organic" | "pack") => json!({"strategy": s, "as": "scene"}),
        other => panic!("rendering {other}"),
    };
    let request = json!({"op": "lens", "graph": graph(persons, institutions, seed),
        "lens": {"grouping": grouping, "filter": {"nodeKinds": ["award"]}, "render": render}})
    .to_string();
    if a[5] == "baseline" {
        println!("{}", json!({"request_bytes": request.len()}));
        return;
    }
    let answer: Value = serde_json::from_str(&dispatch(&request)).unwrap();
    assert_eq!(answer["ok"], json!(true), "{answer}");
    let nodes = answer["scene"]["nodes"].as_array().unwrap();
    let routes = answer["scene"]["routes"].as_array().unwrap();
    let rects: BTreeMap<&str, Rect> = nodes
        .iter()
        .map(|n| (n["id"].as_str().unwrap(), rect(n)))
        .collect();
    let parent: BTreeMap<&str, Option<&str>> = nodes
        .iter()
        .map(|n| (n["id"].as_str().unwrap(), n["parentId"].as_str()))
        .collect();
    let ancestors = |id: &str| {
        let mut out = vec![];
        let mut at = parent[id];
        while let Some(p) = at {
            out.push(p);
            at = parent[p];
        }
        out
    };
    let leaves: Vec<&str> = nodes
        .iter()
        .filter(|n| n["container"] == json!(false))
        .map(|n| n["id"].as_str().unwrap())
        .collect();
    let mut overlaps = 0;
    let ids: Vec<&str> = rects.keys().copied().collect();
    for (i, x) in ids.iter().enumerate() {
        let ax = ancestors(x);
        for y in &ids[i + 1..] {
            if !ax.contains(y) && !ancestors(y).contains(x) && overlap(rects[x], rects[y]) {
                overlaps += 1;
            }
        }
    }
    let mut bends = 0;
    let mut node_hits = 0;
    let mut segments: Vec<(usize, (P, P))> = Vec::new();
    for (k, r) in routes.iter().enumerate() {
        let pts: Vec<P> = r["points"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| (p["x"].as_f64().unwrap(), p["y"].as_f64().unwrap()))
            .collect();
        let dir = |p: P, q: P| (q.0 - p.0, q.1 - p.1);
        for w in pts.windows(3) {
            let (u, v) = (dir(w[0], w[1]), dir(w[1], w[2]));
            if (u.0 * v.1 - u.1 * v.0).abs() > 1e-6 {
                bends += 1;
            }
        }
        let (s, t) = (r["source"].as_str().unwrap(), r["target"].as_str().unwrap());
        for w in pts.windows(2) {
            segments.push((k, (w[0], w[1])));
            for leaf in &leaves {
                if [s, t]
                    .iter()
                    .any(|e| e == leaf || ancestors(leaf).contains(e))
                {
                    continue;
                }
                if hits(w[0], w[1], rects[leaf]) {
                    if std::env::var("LENS_SCENE_HITS").is_ok() {
                        eprintln!(
                            "hit: route {} -> {} crosses {leaf} (in {:?})",
                            s, t, parent[leaf]
                        );
                    }
                    node_hits += 1;
                }
            }
        }
    }
    let mut crossings = 0;
    for (i, (ka, sa)) in segments.iter().enumerate() {
        for (kb, sb) in &segments[i + 1..] {
            if ka != kb && cross(*sa, *sb) {
                crossings += 1;
            }
        }
    }
    let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for n in nodes.iter().filter(|n| n["parentId"].is_null()) {
        let r = rect(n);
        x0 = x0.min(r.0);
        y0 = y0.min(r.1);
        x1 = x1.max(r.0 + r.2);
        y1 = y1.max(r.1 + r.3);
    }
    if std::env::var("LENS_SCENE_DIAG").is_ok() {
        eprintln!("{}", answer["snapshot"]["layoutDiagnostics"]);
        eprintln!(
            "{}",
            answer["snapshot"]
                .as_object()
                .unwrap()
                .keys()
                .cloned()
                .collect::<Vec<_>>()
                .join(",")
        );
    }
    let leaf_area: f64 = leaves.iter().map(|l| rects[l].2 * rects[l].3).sum();
    let issues = answer["snapshot"]["geometryIssues"]
        .as_array()
        .map_or(0, Vec::len);
    println!(
        "{}",
        json!({"persons": persons, "institutions": institutions, "seed": seed, "lens": a[4], "rendering": a[5],
            "boxes": nodes.len(), "leaves": leaves.len(), "routes": routes.len(), "bends": bends,
            "crossings": crossings, "lineNodeHits": node_hits, "overlaps": overlaps, "geometryIssues": issues,
            "width": (x1 - x0).round(), "height": (y1 - y0).round(), "area": ((x1 - x0) * (y1 - y0)).round(),
            "areaPerLeaf": (((x1 - x0) * (y1 - y0)) / leaf_area * 100.).round() / 100.})
    );
}
