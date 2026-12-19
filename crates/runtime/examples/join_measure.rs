//! Provisional (#845, ADR 0058 step 0): time and peak live heap of `openIndex` and `join` on generated sources.
//!
//! `cargo run --release -p arqlet-runtime --example join_measure -- <targets> <references> <ambiguousPercent> <hubs> <seed>`
//!
//! The target source has `<targets>` nodes with a name each (`payload:nm`); `<ambiguousPercent>` of them share a name with three
//! others, `<hubs>` carry the name `hub`. The referencing source has `<references>` nodes with one reference each (`payload:uses`):
//! 80 % a unique name, 10 % a shared name, 5 % `hub` (when there are hubs), 5 % a name nothing carries. One JSON line per phase: wall
//! time, live heap bytes after it and the peak of live heap bytes since the phase began (a counting allocator: what the engine
//! holds, not the resident set). No private data: every text is generated from the seed.
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Map, Value};
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::Instant;

static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

struct Counting;

fn grow(by: usize) {
    let now = LIVE.fetch_add(by, Relaxed) + by;
    PEAK.fetch_max(now, Relaxed);
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let p = System.alloc(layout);
        if !p.is_null() {
            grow(layout.size());
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, layout: Layout) {
        System.dealloc(p, layout);
        LIVE.fetch_sub(layout.size(), Relaxed);
    }
    unsafe fn realloc(&self, p: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        let q = System.realloc(p, layout, size);
        if !q.is_null() {
            if size >= layout.size() {
                grow(size - layout.size());
            } else {
                LIVE.fetch_sub(layout.size() - size, Relaxed);
            }
        }
        q
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

fn next(x: &mut u64) -> u64 {
    *x = x
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    *x >> 33
}

/// A sealed session of `count` nodes whose payload comes from `payload(i)`, with an own index over `payload:nm` when named.
fn build(
    count: usize,
    kind: &str,
    payload: impl Fn(usize) -> Value,
    index: Option<&str>,
) -> EngineSession {
    let mut s = EngineSession::new();
    let run = |s: &mut EngineSession, v: Value| {
        let a = s.run_value(&v);
        assert_eq!(a["ok"], true, "{a}");
        a
    };
    let id = run(&mut s, json!({"op": "build", "action": "begin"}))["build"]["buildId"].clone();
    let (mut seq, mut at) = (0u64, 0usize);
    while at < count {
        let to = (at + 50_000).min(count);
        let nodes: Vec<Value> = (at..to)
            .map(|i| json!({"id": format!("{kind}{i}"), "kind": kind, "label": format!("{kind} {i}"), "parentId": null}))
            .collect();
        let mut p = Map::new();
        for i in at..to {
            p.insert(format!("{kind}{i}"), payload(i));
        }
        run(
            &mut s,
            json!({"op": "build", "action": "append", "buildId": id, "seq": seq,
            "nodes": nodes, "edges": [], "payload": {"nodes": p}}),
        );
        (seq, at) = (seq + 1, to);
    }
    let mut seal = json!({"op": "build", "action": "seal", "buildId": id, "limit": 1000, "scene": false, "layout": "defer"});
    if let Some(source) = index {
        seal["index"] = json!({"source": source, "name": "payload:nm"});
    }
    run(&mut s, seal);
    s
}

fn line(phase: &str, t: Instant, extra: Value) {
    let mut m = Map::new();
    m.insert("phase".into(), json!(phase));
    m.insert("ms".into(), json!(t.elapsed().as_secs_f64() * 1000.0));
    m.insert("liveBytes".into(), json!(LIVE.load(Relaxed)));
    if let Value::Object(e) = extra {
        m.extend(e);
    }
    println!("{}", Value::Object(m));
}

fn main() {
    let a: Vec<u64> = std::env::args()
        .skip(1)
        .map(|x| x.parse().expect("number"))
        .collect();
    let [targets, references, amb, hubs, seed] = a[..] else {
        panic!("targets references ambiguousPercent hubs seed")
    };
    let (targets, references, hubs) = (targets as usize, references as usize, hubs as usize);
    let shared = (targets as u64 * amb / 100) as usize;
    let unique = targets - hubs - shared;
    let name = move |i: usize| -> String {
        if i < hubs {
            "hub".into()
        } else if i < hubs + shared {
            format!("shared{}", (i - hubs) / 4)
        } else {
            format!("name{i}")
        }
    };
    let t = Instant::now();
    let mut theirs = build(targets, "t", |i| json!({"nm": name(i)}), Some("theirs"));
    line("buildTarget", t, json!({"targets": targets}));
    let t = Instant::now();
    let (answer, file) = theirs.run_framed(&json!({"op": "exportIndex"}).to_string(), &[]);
    assert!(answer.contains("\"ok\":true"), "{answer}");
    let file = file.unwrap();
    line("exportIndex", t, json!({"fileBytes": file.len()}));
    drop(theirs);

    let mut x = seed;
    let mut uses = Vec::with_capacity(references);
    for _ in 0..references {
        let r = next(&mut x) % 100;
        let text = if r < 80 && unique > 0 {
            name(hubs + shared + (next(&mut x) as usize) % unique)
        } else if r < 90 && shared >= 4 {
            format!("shared{}", (next(&mut x) as usize) % (shared / 4))
        } else if r < 95 && hubs > 0 {
            "hub".to_string()
        } else {
            format!("nothing{}", next(&mut x))
        };
        uses.push(text);
    }
    let t = Instant::now();
    let mut ours = build(references, "r", |i| json!({"uses": uses[i]}), None);
    line("buildReferrers", t, json!({"references": references}));
    drop(uses);

    let before = LIVE.load(Relaxed);
    PEAK.store(before, Relaxed);
    let t = Instant::now();
    let (answer, _) = ours.run_framed(
        &json!({"op": "openIndex", "bytes": true, "source": "theirs"}).to_string(),
        &file,
    );
    assert!(answer.contains("\"ok\":true"), "{answer}");
    line(
        "openIndex",
        t,
        json!({"heldByIndex": LIVE.load(Relaxed) - before, "peakAboveBefore": PEAK.load(Relaxed) - before,
            "fileBytes": file.len()}),
    );
    drop(file);

    for (label, bound) in [("default", 16u64), ("bound1", 1)] {
        let before = LIVE.load(Relaxed);
        PEAK.store(before, Relaxed);
        let t = Instant::now();
        let answer = ours.run_value(
            &json!({"op": "join", "reference": "payload:uses", "maxRows": 1_000_000,
            "maxWork": 4_000_000_000u64, "maxCandidatesPerKey": bound}),
        );
        let len = |k: &str| answer[k].as_array().map_or(0, Vec::len);
        line(
            &format!("join-{label}"),
            t,
            json!({"ok": answer["ok"], "error": answer["error"], "limit": answer["limit"], "edges": len("edges"),
                "unresolved": len("unresolved"), "references": answer["references"],
                "ambiguousReferences": answer["ambiguousReferences"], "droppedKeys": answer["droppedKeys"],
                "droppedPairs": answer["droppedPairs"], "peakAboveBefore": PEAK.load(Relaxed) - before}),
        );
    }
}
