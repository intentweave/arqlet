//! #600, ADR 0046 stage 3: measurement driver for one large paged export, JSON against binary. Ignored by default:
//! `NODES=200000 EDGES=400000 ROUNDS=3 cargo test --profile fast -p arqlet-runtime --test all row_pages_bench -- --ignored --nocapture`.
//!
//! A graph of `NODES` nodes and `EDGES` edges from a seeded generator (`SEED`), a property object on every tenth element. One
//! session, imported with `layout: "defer"` (no layout is measured). The whole export is read in pages of `LIMIT` rows
//! (10,000, the most a page has): as JSON text answers (`run`), and as page files with the content key (`run_framed`), and
//! each file is read back (`decode_page`). `ROUNDS` interleaved rounds; prints one JSON line with the minimum and the median of
//! the seconds of each step and the bytes (the answer text, plus the file for binary).
use arqlet_model::binary::{decode_page, DecodeLimits};
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};
use std::time::Instant;

const SEED: u64 = 600;

fn next(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn median(v: &mut [f64]) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[v.len() / 2]
}

#[test]
#[ignore]
fn row_pages_bench() {
    let var = |k: &str, d: usize| std::env::var(k).ok().map_or(d, |v| v.parse().unwrap());
    let (n, e, rounds, limit) = (
        var("NODES", 200_000),
        var("EDGES", 400_000),
        var("ROUNDS", 3),
        var("LIMIT", 10_000),
    );
    let mut rng = SEED;
    let nodes: Vec<_> = (0..n)
        .map(|i| json!({"id": format!("n{i:07}"), "kind": "fn", "label": format!("label of node {i}")}))
        .collect();
    let edges: Vec<_> = (0..e)
        .map(|i| {
            let (a, b) = (next(&mut rng) as usize % n, next(&mut rng) as usize % n);
            json!({"id": format!("e{i:07}"), "kind": if i % 3 == 0 {"uses"} else {"calls"},
                "source": format!("n{a:07}"), "target": format!("n{b:07}")})
        })
        .collect();
    let node_props: serde_json::Map<String, Value> = (0..n)
        .step_by(10)
        .map(|i| {
            (
                format!("n{i:07}"),
                json!({"owner": format!("team {}", i % 17), "loc": i % 5000}),
            )
        })
        .collect();
    let mut s = EngineSession::new();
    let a = s.run_value(
        &json!({"op": "import", "graph": {"nodes": nodes, "edges": edges}, "limit": 10,
        "scene": false, "layout": "defer", "levelOfDetail": {"depth": 0}}),
    );
    assert_eq!(a["ok"], true, "{a}");
    let a = s.run_value(&json!({"op": "payload", "set": {"nodes": node_props}}));
    assert_eq!(a["ok"], true, "{a}");
    let (mut json_t, mut bin_t, mut read_t) = (vec![], vec![], vec![]);
    let (mut json_bytes, mut bin_bytes, mut rows_json, mut rows_bin) =
        (0usize, 0usize, 0usize, 0usize);
    for _ in 0..rounds {
        let start = Instant::now();
        let (mut cursor, mut bytes, mut rows) = (Value::Null, 0, 0);
        loop {
            let text =
                s.run(&json!({"op": "exportRows", "limit": limit, "cursor": cursor}).to_string());
            bytes += text.len();
            let answer: Value = serde_json::from_str(&text).unwrap();
            rows += answer["rows"].as_array().unwrap().len();
            cursor = answer["next"].clone();
            if cursor.is_null() {
                break;
            }
        }
        // The host's own parse of the answer is in the time (it must read the text), so it is kept in the JSON step.
        json_t.push(start.elapsed().as_secs_f64());
        (json_bytes, rows_json) = (bytes, rows);

        let start = Instant::now();
        let (mut cursor, mut bytes, mut rows, mut files) = (Value::Null, 0, 0, Vec::new());
        loop {
            let request = json!({"op": "exportRows", "limit": limit, "cursor": cursor, "format": "binary", "contentKey": true});
            let (text, file) = s.run_framed(&request.to_string(), &[]);
            let file = file.unwrap();
            bytes += text.len() + file.len();
            let answer: Value = serde_json::from_str(&text).unwrap();
            rows += answer["rowCount"].as_u64().unwrap() as usize;
            cursor = answer["next"].clone();
            files.push(file);
            if cursor.is_null() {
                break;
            }
        }
        bin_t.push(start.elapsed().as_secs_f64());
        (bin_bytes, rows_bin) = (bytes, rows);

        let start = Instant::now();
        let mut read = 0;
        for f in &files {
            read += decode_page(f, &DecodeLimits::default()).unwrap().rows.len();
        }
        read_t.push(start.elapsed().as_secs_f64());
        assert_eq!(read, rows_bin);
    }
    assert_eq!(rows_json, rows_bin);
    let min = |v: &[f64]| v.iter().cloned().fold(f64::MAX, f64::min);
    println!(
        "{}",
        json!({"nodes": n, "edges": e, "rows": rows_json, "limit": limit, "rounds": rounds,
            "json": {"bytes": json_bytes, "minS": min(&json_t), "medianS": median(&mut json_t)},
            "binary": {"bytes": bin_bytes, "minS": min(&bin_t), "medianS": median(&mut bin_t)},
            "binaryRead": {"minS": min(&read_t), "medianS": median(&mut read_t)}})
    );
}
