//! Provisional (ADR 0049 addendum, #726 step 2): the cost of switching the grouping or the filter of a lens view with
//! `start: {carry: true}`, against a fresh request of the same lens, on a seeded synthetic graph.
//!
//!     cargo run --release -p arqlet-runtime --example lens_switch -- [persons] [institutions] [seed]
//!     REQ=fresh|plain|carry|none ONLY=<case> /usr/bin/time -l lens_switch ...   (instruction counts, see `REQ` below)
//!     REQ=session-fresh|session-carry|session-none ...                             (the same in a session, no snapshot parsed)
//!
//! Prints a markdown table (median of 5 runs of each request, milliseconds) and, per switch, how many boxes both drawings have and
//! how many of them the switch kept (tolerance 1 px) against how many a fresh layout leaves where they were.
use arqlet_runtime::dispatch;
use serde_json::{json, Value};
use std::time::Instant;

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

fn call(request: Value) -> Value {
    serde_json::from_str(&dispatch(&request.to_string())).unwrap()
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[v.len() / 2]
}

/// Three requests alternate (interleaved), five rounds each, so that the load of a shared machine is on all of them: the target
/// lens asked bare, the same request with the earlier snapshot beside it and without `start` (the same input to parse, a fresh
/// layout), and the carried switch. Medians in ms, and the answers of the last round.
fn timed_triple(
    mut bare: impl FnMut() -> Value,
    mut plain: impl FnMut() -> Value,
    mut carry: impl FnMut() -> Value,
) -> ([f64; 3], Value, Value) {
    let mut t: [Vec<f64>; 3] = Default::default();
    let (mut last_bare, mut last_carry) = (Value::Null, Value::Null);
    for _ in 0..5 {
        let at = Instant::now();
        last_bare = bare();
        t[0].push(at.elapsed().as_secs_f64() * 1000.);
        let at = Instant::now();
        let p = plain();
        t[1].push(at.elapsed().as_secs_f64() * 1000.);
        assert_eq!(p["ok"], json!(true), "{p}");
        let at = Instant::now();
        last_carry = carry();
        t[2].push(at.elapsed().as_secs_f64() * 1000.);
    }
    assert_eq!(last_bare["ok"], json!(true), "{last_bare}");
    assert_eq!(last_carry["ok"], json!(true), "{last_carry}");
    let [a, b, c] = t;
    ([median(a), median(b), median(c)], last_bare, last_carry)
}

/// Line-node hits, shared line pairs, crossings and bends of an answer's snapshot (the published metric).
fn quality(answer: &Value) -> String {
    let snapshot: arqlet_model::Snapshot =
        serde_json::from_value(answer["snapshot"].clone()).unwrap();
    let m = arqlet_layout::published_metrics(&snapshot).unwrap();
    format!(
        "{} / {} / {} / {}",
        m.line_node_hits, m.shared_line_pairs, m.crossings, m.bends
    )
}

fn main() {
    let args: Vec<u64> = std::env::args()
        .skip(1)
        .filter_map(|a| a.parse().ok())
        .collect();
    let persons = args.first().copied().unwrap_or(1000);
    let institutions = args.get(1).copied().unwrap_or(40);
    let seed = args.get(2).copied().unwrap_or(1);
    let graph = graph(persons, institutions, seed);
    let layered = |as_: &str| json!({"strategy": "layered", "as": as_});
    let by_work = json!({"by": {"relation": "worksAt", "container": "target"}});
    let lens = |grouping: Value, filter: Value, as_: &str| json!({"grouping": grouping, "filter": filter, "render": layered(as_)});
    let cases = [
        (
            "containers: add the awards (filter)",
            lens(
                json!([by_work]),
                json!({"nodeKinds": ["award"]}),
                "containers",
            ),
            lens(json!([by_work]), json!({}), "containers"),
        ),
        (
            "containers: add the awards and drop the knows edges (filter)",
            lens(
                json!([by_work]),
                json!({"nodeKinds": ["award"]}),
                "containers",
            ),
            lens(
                json!([by_work]),
                json!({"edgeKinds": ["knows"]}),
                "containers",
            ),
        ),
        (
            "containers: drop the knows edges (filter)",
            lens(
                json!([by_work]),
                json!({"nodeKinds": ["award"]}),
                "containers",
            ),
            lens(
                json!([by_work]),
                json!({"nodeKinds": ["award"], "edgeKinds": ["knows"]}),
                "containers",
            ),
        ),
        (
            "containers: drop the awards (filter)",
            lens(json!([by_work]), json!({}), "containers"),
            lens(
                json!([by_work]),
                json!({"nodeKinds": ["award"]}),
                "containers",
            ),
        ),
        (
            "containers: drop the awards and the knows edges (filter)",
            lens(json!([by_work]), json!({}), "containers"),
            lens(
                json!([by_work]),
                json!({"nodeKinds": ["award"], "edgeKinds": ["knows"]}),
                "containers",
            ),
        ),
        (
            "containers: workplace, then award (grouping)",
            lens(
                json!([by_work]),
                json!({"nodeKinds": ["award"]}),
                "containers",
            ),
            lens(
                json!([by_work, {"by": {"relation": "award", "container": "target"}}]),
                json!({}),
                "containers",
            ),
        ),
        (
            "containers: regroup from kind to workplace (grouping, ADR 0055 L2)",
            lens(json!([{"by": "kind"}]), json!({}), "containers"),
            lens(json!([by_work]), json!({}), "containers"),
        ),
        (
            "containers: regroup from workplace to kind (grouping, ADR 0055 L2)",
            lens(json!([by_work]), json!({}), "containers"),
            lens(json!([{"by": "kind"}]), json!({}), "containers"),
        ),
        (
            "lanes: add the awards (filter)",
            lens(json!([by_work]), json!({"nodeKinds": ["award"]}), "lanes"),
            lens(json!([by_work]), json!({}), "lanes"),
        ),
        (
            "lanes: workplace to kind (grouping)",
            lens(json!([by_work]), json!({"nodeKinds": ["award"]}), "lanes"),
            lens(json!([{"by": "kind"}]), json!({}), "lanes"),
        ),
    ];
    println!("| switch | boxes before | fresh ms | fresh with the snapshot ms | carry ms | shared | kept with carry | in rank and order | kept by a fresh layout | carried by | hits / shared / crossings / bends: fresh | same: carried | new containers | containers left |");
    println!("|---|---|---|---|---|---|---|---|---|---|---|---|---|---|");
    // `ONLY=text` keeps the cases whose name contains the text (the large views take long).
    let only = std::env::var("ONLY").unwrap_or_default();
    for (name, from, to) in cases {
        if !name.contains(&only) {
            continue;
        }
        let first = call(json!({"op": "lens", "graph": graph, "lens": from}));
        assert_eq!(first["ok"], json!(true), "{first}");
        let request = json!({"op": "lens", "graph": graph, "lens": to, "snapshot": first["snapshot"],
            "revision": first["revision"], "layoutVersion": first["layoutVersion"],
            "start": {"carry": {"tolerance": 0.0}}});
        let mut plain_request = request.clone();
        plain_request.as_object_mut().unwrap().remove("start");
        // `REQ=session-none|session-fresh|session-carry`: five sessions, each with the graph and the lens `from` open (no
        // snapshot travels), then nothing, the lens `to` or the carried switch to it.
        if let Some(which) = std::env::var("REQ")
            .ok()
            .as_deref()
            .and_then(|w| w.strip_prefix("session-"))
        {
            for _ in 0..5 {
                let mut session = arqlet_runtime::engine_session::EngineSession::new();
                let mut run = |request: Value| -> Value {
                    let a: Value =
                        serde_json::from_str(&session.run(&request.to_string())).unwrap();
                    assert_eq!(a["ok"], json!(true), "{a}");
                    a
                };
                run(json!({"op": "import", "graph": graph, "limit": 10_000, "layout": "defer"}));
                run(json!({"op": "lens", "lens": from}));
                match which {
                    "fresh" => drop(run(json!({"op": "lens", "lens": to}))),
                    "carry" => drop(run(
                        json!({"op": "lens", "lens": to, "start": {"carry": {"tolerance": 0.0}}}),
                    )),
                    _ => {}
                }
            }
            continue;
        }
        // `REQ=fresh|plain|carry`: only that request, five times, after the first layout, for a count of instructions
        // (`/usr/bin/time -l`) that a loaded machine does not disturb; the count of `REQ=none` (the first layout alone) is taken off.
        if let Ok(which) = std::env::var("REQ") {
            for _ in 0..5 {
                let a = match which.as_str() {
                    "fresh" => call(json!({"op": "lens", "graph": graph, "lens": to})),
                    "plain" => call(plain_request.clone()),
                    "carry" => call(request.clone()),
                    _ => first.clone(),
                };
                assert_eq!(a["ok"], json!(true), "{a}");
            }
            continue;
        }
        let ([fresh_ms, plain_ms, carry_ms], fresh, carried) = timed_triple(
            || call(json!({"op": "lens", "graph": graph, "lens": to})),
            || call(plain_request.clone()),
            || call(request.clone()),
        );
        let at = |a: &Value| -> std::collections::BTreeMap<String, (f64, f64)> {
            a["scene"]["nodes"]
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
        };
        let (was, kept_by_fresh) = (at(&first), at(&fresh));
        let shared: Vec<&String> = was
            .keys()
            .filter(|k| kept_by_fresh.contains_key(*k))
            .collect();
        let fresh_kept = shared
            .iter()
            .filter(|k| {
                (was[**k].0 - kept_by_fresh[**k].0).abs() <= 1.
                    && (was[**k].1 - kept_by_fresh[**k].1).abs() <= 1.
            })
            .count();
        let carried_kept = carried["kept"].as_array().unwrap().len();
        println!(
            "| {name} | {} | {fresh_ms:.1} | {plain_ms:.1} | {carry_ms:.1} | {} | {carried_kept} | {} | {fresh_kept} | {} | {} | {} | {} | {} |",
            was.len(),
            shared.len(),
            carried["keptInOrder"],
            format!("{} {}", carried["carriedBy"].as_str().unwrap_or("-"), carried["appendDeclined"].as_str().unwrap_or("").chars().take(60).collect::<String>()),
            quality(&fresh),
            quality(&carried),
            carried["containers"]["added"].as_array().map_or(0, Vec::len),
            carried["containers"]["removed"].as_array().map_or(0, Vec::len)
        );
    }
}
