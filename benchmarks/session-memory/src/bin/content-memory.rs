//! #304: the heap a session keeps for the content of N nodes, counted at the allocator (exact bytes, not resident memory).
//! `content-memory N SCHEMA [ORDER]`, SCHEMA one of `uniform5`, `uniform20`, `mixed` (10 kinds; 5 keys every kind has and 5 of
//! the kind's own, `status` an integer on even kinds and a string on odd ones, `flag` a boolean on a third of them), ORDER
//! `interleaved` (nodes in graph order, kinds taking turns; the default) or `blocks` (the nodes of one kind after another).
//! Prints bytes per node for the content as the session reports it (`memory`, the estimate of its own form) and as counted.
//! The same file builds against the revision before columns: the counted figure is the comparison.
use serde_json::{json, Map, Value};
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

struct Counting;
static LIVE: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let p = System.alloc(l);
        if !p.is_null() {
            LIVE.fetch_add(l.size(), Relaxed);
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        System.dealloc(p, l);
        LIVE.fetch_sub(l.size(), Relaxed);
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        let q = System.realloc(p, l, n);
        if !q.is_null() {
            if n > l.size() {
                LIVE.fetch_add(n - l.size(), Relaxed);
            } else {
                LIVE.fetch_sub(l.size() - n, Relaxed);
            }
        }
        q
    }
}

#[global_allocator]
static ALLOC: Counting = Counting;

fn word(state: &mut u64, len: usize) -> String {
    (0..len)
        .map(|_| {
            *state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (b'a' + ((*state >> 33) % 26) as u8) as char
        })
        .collect()
}

fn properties(i: usize, kind: usize, schema: &str, rng: &mut u64) -> Value {
    let mut m = Map::new();
    let shared = |m: &mut Map<String, Value>, rng: &mut u64| {
        m.insert("name".into(), json!(format!("name{i}")));
        m.insert("uid".into(), json!(i as i64));
        m.insert("loc".into(), json!((i * 7 % 5000) as i64));
        m.insert("owner".into(), json!(format!("owner{}", i % 100)));
        m.insert("score".into(), json!((i % 10_000) as f64 / 100.0));
        let _ = rng;
    };
    match schema {
        "uniform5" => shared(&mut m, rng),
        "uniform20" => {
            shared(&mut m, rng);
            for k in 0..15 {
                match k % 3 {
                    0 => m.insert(format!("s{k}"), json!(word(rng, 12))),
                    1 => m.insert(format!("i{k}"), json!((i * (k + 3)) as i64)),
                    _ => m.insert(format!("f{k}"), json!(i as f64 / (k + 2) as f64)),
                };
            }
        }
        _ => {
            shared(&mut m, rng);
            for k in 0..5 {
                match k % 4 {
                    0 => m.insert(format!("k{kind}_s{k}"), json!(word(rng, 10))),
                    1 => m.insert(format!("k{kind}_i{k}"), json!((i * 3) as i64)),
                    2 => m.insert(format!("k{kind}_f{k}"), json!(i as f64 / 7.0)),
                    _ => m.insert(format!("k{kind}_b{k}"), json!(i % 2 == 0)),
                };
            }
            if kind % 2 == 0 {
                m.insert("status".into(), json!((i % 5) as i64));
            } else {
                m.insert("status".into(), json!(["open", "done", "held"][i % 3]));
            }
            if kind % 3 == 0 {
                m.insert("flag".into(), json!(i % 2 == 0));
            }
        }
    }
    Value::Object(m)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let n: usize = args[1].parse().unwrap();
    let schema = args.get(2).map_or("uniform5", String::as_str);
    let blocks = args.get(3).is_some_and(|o| o == "blocks");
    const KINDS: usize = 10;
    let nodes: Vec<Value> = (0..n)
        .map(|i| json!({"id": format!("n{i}"), "kind": format!("kind{}", i % KINDS), "label": format!("node {i}")}))
        .collect();
    let mut s = arqlet_runtime::engine_session::EngineSession::new();
    let a = s.run_value(&json!({"op": "import", "graph": {"nodes": nodes, "edges": []}, "limit": 1000,
        "options": {"levelOfDetail": {"depth": 0}}, "scene": false}));
    assert_eq!(a["ok"], true, "{a}");
    drop(a);
    let mut order: Vec<usize> = (0..n).collect();
    if blocks {
        order.sort_by_key(|i| (i % KINDS, *i));
    }
    let mut rng = 304u64;
    let base = LIVE.load(Relaxed);
    // The JSON text of the payloads as a `change` carries them (`{"set": {"nodes": {...}}}`): what the estimate sizes by (#344).
    let mut payload_bytes = 0usize;
    for chunk in order.chunks(10_000) {
        let table: Map<String, Value> = chunk
            .iter()
            .map(|&i| (format!("n{i}"), properties(i, i % KINDS, schema, &mut rng)))
            .collect();
        payload_bytes += json!({"set": {"nodes": &table}}).to_string().len();
        let request = json!({"op": "payload", "set": {"nodes": table}, "scene": false});
        let a = s.run_value(&request);
        assert_eq!(a["ok"], true, "{a}");
        drop(a);
        // The request (its JSON) is released after the call; the difference is what the session kept.
        drop(request);
    }
    // The change log keeps the JSON of every payload (for replicas); it is not the content.
    let log = s.run_value(&json!({"op": "memory"}))["parts"]["changeLog"].as_u64().unwrap_or(0);
    let r = s.run_value(&json!({"op": "release", "parts": ["changeLog"]}));
    assert_eq!(r["ok"], true, "{r}");
    let kept = LIVE.load(Relaxed).saturating_sub(base);
    let m = s.run_value(&json!({"op": "memory"}));
    println!(
        "nodes {n} schema {schema} order {} : counted {:.1} B/node ({:.1} MB; change log released, it held {:.0} B/node), session's estimate {:.1} B/node",
        if blocks { "blocks" } else { "interleaved" },
        kept as f64 / n as f64,
        kept as f64 / 1e6,
        log as f64 / n as f64,
        m["parts"]["content"].as_u64().unwrap_or(0) as f64 / n as f64
    );
    // One row for `fit.py content`: the counted heap of the content against the payload's JSON text.
    println!(
        "ROW {}",
        json!({"nodes": n, "schema": schema, "order": if blocks { "blocks" } else { "interleaved" },
            "countedBytes": kept, "payloadBytes": payload_bytes,
            "sessionEstimateBytes": m["parts"]["content"].as_u64().unwrap_or(0)})
    );
}
