//! Provisional (#1042): what the routes of an overview (`options.edgeRoutes: "detour"`) give over straight lines between centres, and
//! what they cost.
//!
//! ```sh
//! cargo run --profile fast -p arqlet-runtime --example overview_routes -- GRAPH.json [NODE_BUDGET]
//! ```
//!
//! Lays out the graph's overview (containment of `parentId`, `nodeBudget` when given) with and without the option and prints one JSON
//! line: the request times, the number of edges and nodes, and for the straight lines and for the routes the edges that hit a shape
//! that is not theirs (an end, a shape above or a shape below an end are theirs), the pairs of segments that cross (not at a shared
//! node), the bends and the length. The check is written apart from the router. Measures only, no engine change. The machine, load and
//! revision are recorded by the caller.
use arqlet_runtime::dispatch;
use serde_json::{json, Value};
use std::time::Instant;

type P = [f64; 2];

fn nums(v: &Value) -> Vec<f64> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_f64().unwrap())
        .collect()
}

fn seg_dist(c: P, u: P, v: P) -> f64 {
    let (dx, dy) = (v[0] - u[0], v[1] - u[1]);
    let l = dx * dx + dy * dy;
    let t = if l > 0. {
        (((c[0] - u[0]) * dx + (c[1] - u[1]) * dy) / l).clamp(0., 1.)
    } else {
        0.
    };
    (c[0] - u[0] - t * dx).hypot(c[1] - u[1] - t * dy)
}

fn cross(a: P, b: P, c: P) -> f64 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}

/// Whether the segments cross properly (an end touching the other segment or a shared end is not a crossing).
fn crosses(p: P, q: P, r: P, s: P) -> bool {
    let (d1, d2, d3, d4) = (
        cross(r, s, p),
        cross(r, s, q),
        cross(p, q, r),
        cross(p, q, s),
    );
    ((d1 > 1e-9 && d2 < -1e-9) || (d1 < -1e-9 && d2 > 1e-9))
        && ((d3 > 1e-9 && d4 < -1e-9) || (d3 < -1e-9 && d4 > 1e-9))
}

struct Score {
    hit_edges: usize,
    crossings: usize,
    bends: usize,
    length: f64,
}

fn score(o: &Value, ends: &[(usize, usize)], route: impl Fn(usize) -> Vec<P>) -> Score {
    let (x, y, r) = (nums(&o["x"]), nums(&o["y"]), nums(&o["r"]));
    let parent: Vec<i64> = o["parent"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p.as_i64().unwrap())
        .collect();
    let n = x.len();
    let line = |mut i: i64| {
        let mut out = Vec::new();
        while i >= 0 {
            out.push(i as usize);
            i = parent[i as usize];
        }
        out
    };
    let lines: Vec<Vec<usize>> = (0..n).map(|i| line(i as i64)).collect();
    // The shapes that are in a node's way at all: every shape with a radius (a shape cut from the answer has radius -1).
    let mut hit_edges = 0;
    let (mut bends, mut length) = (0, 0.);
    let mut segs: Vec<(usize, usize, P, P)> = Vec::new();
    for (k, &(a, b)) in ends.iter().enumerate() {
        let rt = route(k);
        bends += rt.len().saturating_sub(2);
        length += rt
            .windows(2)
            .map(|w| (w[0][0] - w[1][0]).hypot(w[0][1] - w[1][1]))
            .sum::<f64>();
        for w in rt.windows(2) {
            segs.push((a, b, w[0], w[1]));
        }
        if a == b {
            continue;
        }
        let hit = (0..n).any(|s| {
            r[s] > 0.
                && !lines[a].contains(&s)
                && !lines[b].contains(&s)
                && !lines[s].contains(&a)
                && !lines[s].contains(&b)
                && rt
                    .windows(2)
                    .any(|w| seg_dist([x[s], y[s]], w[0], w[1]) < r[s])
        });
        hit_edges += usize::from(hit);
    }
    let mut crossings = 0;
    for i in 0..segs.len() {
        let (a, b, p, q) = segs[i];
        let (lx, hx, ly, hy) = (
            p[0].min(q[0]),
            p[0].max(q[0]),
            p[1].min(q[1]),
            p[1].max(q[1]),
        );
        for &(c, d, u, v) in &segs[i + 1..] {
            if a == c || a == d || b == c || b == d {
                continue;
            }
            if u[0].max(v[0]) < lx
                || u[0].min(v[0]) > hx
                || u[1].max(v[1]) < ly
                || u[1].min(v[1]) > hy
            {
                continue;
            }
            crossings += usize::from(crosses(p, q, u, v));
        }
    }
    Score {
        hit_edges,
        crossings,
        bends,
        length,
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let graph: Value = serde_json::from_str(&std::fs::read_to_string(&args[1]).unwrap()).unwrap();
    let budget: u64 = args.get(2).and_then(|b| b.parse().ok()).unwrap_or(0);
    let ask = |routes: bool| {
        let mut v = json!({"op": "overview", "graph": graph, "threads": 1});
        if budget > 0 {
            v["nodeBudget"] = json!(budget);
        }
        if routes {
            v["options"] = json!({"edgeRoutes": "detour"});
        }
        let t = Instant::now();
        let a: Value = serde_json::from_str(&dispatch(&v.to_string())).unwrap();
        assert_eq!(a["ok"], true, "{a}");
        (a["overview"].clone(), t.elapsed().as_secs_f64() * 1000.)
    };
    let (plain, plain_ms) = ask(false);
    let (with, with_ms) = ask(true);
    let ends: Vec<(usize, usize)> = with["edges"]
        .as_array()
        .unwrap()
        .chunks(2)
        .map(|p| {
            (
                p[0].as_u64().unwrap() as usize,
                p[1].as_u64().unwrap() as usize,
            )
        })
        .collect();
    assert_eq!(plain["edges"], with["edges"]);
    let (x, y) = (nums(&with["x"]), nums(&with["y"]));
    let straight = score(&with, &ends, |k| {
        let (a, b) = ends[k];
        vec![[x[a], y[a]], [x[b], y[b]]]
    });
    let set = &with["routes"]["edges"];
    let (starts, points) = (nums(&set["starts"]), nums(&set["points"]));
    let routed = score(&with, &ends, |k| {
        (starts[k] as usize..starts[k + 1] as usize)
            .map(|p| [points[2 * p], points[2 * p + 1]])
            .collect()
    });
    let one = |s: &Score| json!({"edgesHittingShapes": s.hit_edges, "crossings": s.crossings, "bends": s.bends, "length": s.length.round()});
    println!(
        "{}",
        json!({"graph": args[1].rsplit('/').next(), "nodeBudget": budget, "nodes": with["ids"].as_array().unwrap().len(),
            "edges": ends.len(), "plainMs": plain_ms.round(), "routesMs": with_ms.round(), "blocked": with["routes"]["blocked"],
            "straight": one(&straight), "routed": one(&routed)})
    );
}
