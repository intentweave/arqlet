//! Measurement driver for ADR 0054, step S1 (provisional, measures only): what a `fold` of a chunked session costs after writes of
//! a given size, what the reads cost with the delta (tombstones, the first read after the writes) against after the fold, and what the
//! session holds before and after. The threshold of `foldRecommended` (`engine_session::FOLD_RECOMMEND_PER_MILLE`) is set from it.
//!
//!   cargo run --release -p arqlet-runtime --features query --example fold_cost -- NODES DELTA MODE [REP]
//!
//! NODES: nodes of the synthetic graph (the graph of `write_costs`: 2.2 edges per node). DELTA: elements the writes touch, split in
//! thirds: nodes added (with an edge each), nodes changed, leaf nodes removed (their edges go with them, as tombstones); sent as
//! patches of at most 1,500 elements, spread over the lists (stride 7,919). MODE: `fold` (the fold that keeps the tombstones, then the reads), `compact` (`fold` with `compact: true`, then the reads) or `read` (the reads
//! on the session with the delta). Reads: the node and the edge pass of a `query` (cold, then warm) and the first page of
//! `exportRows`. One process per run; one JSON line per measure. Nothing here is a result; results go to `benchmarks/results/`.
use arqlet_runtime::shared_sessions::{SharedSessionStore, Writes};
use serde_json::{json, Value};
use std::fmt::Write as _;
use std::time::Instant;

#[cfg(target_os = "macos")]
fn instructions() -> Option<u64> {
    extern "C" {
        fn getpid() -> i32;
        fn proc_pid_rusage(pid: i32, flavor: i32, buffer: *mut u64) -> i32;
    }
    let mut buffer = [0u64; 64];
    // SAFETY: flavor 4 (RUSAGE_INFO_V4) fills at most 64 u64 words; the instruction counter is word 31.
    let ok = unsafe { proc_pid_rusage(getpid(), 4, buffer.as_mut_ptr()) } == 0;
    ok.then(|| buffer[2 + 29])
}
#[cfg(not(target_os = "macos"))]
fn instructions() -> Option<u64> {
    None
}
#[cfg(unix)]
fn thread_cpu_ms() -> Option<f64> {
    #[repr(C)]
    struct Timespec {
        sec: i64,
        nsec: i64,
    }
    extern "C" {
        fn clock_gettime(clock: i32, t: *mut Timespec) -> i32;
    }
    let id = if cfg!(target_os = "macos") { 16 } else { 3 };
    let mut t = Timespec { sec: 0, nsec: 0 };
    // SAFETY: `t` is a `struct timespec` of the platform's 64-bit layout.
    (unsafe { clock_gettime(id, &mut t) } == 0).then(|| t.sec as f64 * 1e3 + t.nsec as f64 / 1e6)
}
#[cfg(not(unix))]
fn thread_cpu_ms() -> Option<f64> {
    None
}
/// The peak resident set of the process so far, in bytes.
#[cfg(unix)]
fn max_rss() -> Option<u64> {
    extern "C" {
        fn getrusage(who: i32, usage: *mut i64) -> i32;
    }
    let mut usage = [0i64; 18];
    // SAFETY: `struct rusage` is two timevals and fourteen longs on the 64-bit unixes; the buffer is 18 words.
    (unsafe { getrusage(0, usage.as_mut_ptr()) } == 0)
        .then(|| usage[4] as u64 * if cfg!(target_os = "macos") { 1 } else { 1024 })
}
#[cfg(not(unix))]
fn max_rss() -> Option<u64> {
    None
}
#[cfg(unix)]
fn load() -> f64 {
    extern "C" {
        fn getloadavg(averages: *mut f64, count: i32) -> i32;
    }
    let mut a = [0f64; 3];
    // SAFETY: three doubles, as asked.
    unsafe { getloadavg(a.as_mut_ptr(), 3) };
    a[0]
}
#[cfg(not(unix))]
fn load() -> f64 {
    0.
}

struct Rng(u64);
impl Rng {
    fn next(&mut self, bound: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.0 >> 33) as usize) % bound.max(1)
    }
}

/// The graph of `write_costs`: a containment forest (depth 3) and `2.2 N` edges, mostly local.
fn graph(nodes: usize) -> (String, usize) {
    let edges = nodes * 22 / 10;
    let mut rng = Rng(859);
    let mut t = String::with_capacity(nodes * 90 + edges * 70);
    t.push_str("{\"nodes\":[");
    for i in 0..nodes {
        if i > 0 {
            t.push(',');
        }
        let parent = if i % 1000 == 0 {
            None
        } else if i % 100 == 0 {
            Some(i - i % 1000)
        } else if i % 10 == 0 {
            Some(i - i % 100)
        } else {
            Some(i - i % 10)
        };
        match parent {
            None => write!(
                t,
                "{{\"id\":\"n{i}\",\"kind\":\"package\",\"label\":\"package {i}\"}}"
            ),
            Some(p) => write!(
                t,
                "{{\"id\":\"n{i}\",\"kind\":\"fn{}\",\"label\":\"node {i}\",\"parentId\":\"n{p}\"}}",
                i % 7
            ),
        }
        .unwrap();
    }
    t.push_str(",{\"id\":\"warm\",\"kind\":\"fn\",\"label\":\"warm\",\"parentId\":\"n0\"}");
    t.push_str("],\"edges\":[");
    const KINDS: [&str; 5] = ["calls", "uses", "imports", "reads", "owns"];
    for e in 0..edges {
        let a = rng.next(nodes);
        let b = (a + 1 + rng.next(8)) % nodes;
        if e > 0 {
            t.push(',');
        }
        write!(
            t,
            "{{\"id\":\"e{e}\",\"kind\":\"{}\",\"source\":\"n{a}\",\"target\":\"n{b}\"}}",
            KINDS[e % 5]
        )
        .unwrap();
    }
    t.push_str("]}");
    (t, edges)
}

struct Session {
    store: SharedSessionStore,
    id: u64,
}
impl Session {
    fn run(&self, request: &str) -> Value {
        serde_json::from_str(&self.store.run(self.id, request)).expect("an answer is JSON")
    }
}

fn patch(body: &str) -> String {
    format!("{{\"op\":\"patch\",\"patch\":{body},\"layout\":\"defer\",\"scene\":false}}")
}

fn list(items: impl Iterator<Item = String>) -> String {
    items.collect::<Vec<_>>().join(",")
}

/// One timed request: the line (wall, thread CPU, instructions, the process's peak resident set after it) and the answer.
fn timed(
    name: &str,
    nodes: usize,
    delta: usize,
    mode: &str,
    rep: usize,
    s: &Session,
    request: &str,
) -> Value {
    let (i0, c0, t0) = (instructions(), thread_cpu_ms(), Instant::now());
    let answer = s.run(request);
    let wall = t0.elapsed().as_secs_f64() * 1e3;
    let (i1, c1) = (instructions(), thread_cpu_ms());
    let mut line = json!({"measure": "case", "case": name, "nodes": nodes, "delta": delta, "mode": mode, "rep": rep, "load1": load(),
        "ok": answer["ok"], "wallMs": (wall * 100.).round() / 100.});
    if let (Some(a), Some(b)) = (i0, i1) {
        line["instructions"] = json!(b - a);
    }
    if let (Some(a), Some(b)) = (c0, c1) {
        line["threadCpuMs"] = json!(((b - a) * 100.).round() / 100.);
    }
    line["maxRssAfter"] = json!(max_rss());
    for key in ["fold", "folded", "reason"] {
        if !answer[key].is_null() {
            line[key] = answer[key].clone();
        }
    }
    println!("{line}");
    answer
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let nodes: usize = args.get(1).and_then(|n| n.parse().ok()).expect("NODES");
    let delta: usize = args.get(2).and_then(|n| n.parse().ok()).expect("DELTA");
    let mode = args
        .get(3)
        .map(String::as_str)
        .expect("MODE: fold, compact or read");
    let rep: usize = args.get(4).and_then(|r| r.parse().ok()).unwrap_or(0);
    let (text, edges) = graph(nodes);
    let store = SharedSessionStore::with_limit(None);
    let id = store.open_with(Writes::Copy);
    let s = Session { store, id };
    println!(
        "{}",
        json!({"measure": "environment", "nodes": nodes, "edges": edges, "delta": delta, "mode": mode, "rep": rep, "load1": load(),
        "counters": instructions().is_some()})
    );
    let mut import =
        json!({"op": "import", "layout": "defer", "scene": false, "limit": nodes.min(10_000),
        "options": {"levelOfDetail": {"depth": 0}}})
        .to_string();
    import.pop();
    import.push_str(",\"graph\":");
    import.push_str(&text);
    import.push('}');
    drop(text);
    assert_eq!(s.run(&import)["ok"], json!(true));
    assert_eq!(
        s.run("{\"op\":\"layout\",\"scene\":false}")["ok"],
        json!(true)
    );
    // Starts the chunked source: four label changes of `warm` on the flat path, the fifth (which restores the label) makes the chunks.
    for t in 1..=4 {
        s.run(&patch(&format!(
            "{{\"changeNodes\":[{{\"id\":\"warm\",\"label\":\"warm{t}\"}}]}}"
        )));
    }
    s.run(&patch(
        "{\"changeNodes\":[{\"id\":\"warm\",\"label\":\"warm\"}]}",
    ));
    let memory = s.run("{\"op\":\"memory\",\"recommendations\":true}");
    assert!(
        memory["fold"].is_object(),
        "the source is chunked: {memory}"
    );
    // The writes: thirds of adds, changes and removals of leaf nodes, in patches of at most 1,500 elements.
    let (adds, changes, removes) = (delta / 3, delta / 3, delta - 2 * (delta / 3));
    // Leaves spread over the list. The stride walk collides for a delta of 100,000 and more (a node named twice), so there the
    // k-th leaf is the (k * 7919 mod nodes/10)-th decade's, one of its nine leaves: distinct for k below nodes/10.
    let leaf = |k: usize| {
        if delta >= 100_000 {
            return ((k * 7919 + 11) % (nodes / 10)) * 10 + 1 + k % 9;
        }
        let i = (k * 7919 + 11) % nodes;
        if i % 10 == 0 {
            i + 1
        } else {
            i
        }
    };
    let t0 = Instant::now();
    let mut written = 0usize;
    let (mut a, mut c, mut r) = (0usize, 0usize, 0usize);
    while a < adds || c < changes || r < removes {
        let (ka, kc, kr) = (
            (adds - a).min(500),
            (changes - c).min(500),
            (removes - r).min(500),
        );
        let n = list((a..a + ka).map(|i| {
            format!("{{\"id\":\"a{i}\",\"kind\":\"fn\",\"label\":\"a{i}\",\"parentId\":\"n0\"}}")
        }));
        let e = list((a..a + ka).map(|i| {
            format!(
                "{{\"id\":\"ae{i}\",\"kind\":\"uses\",\"source\":\"a{i}\",\"target\":\"n{}\"}}",
                ((i * 104729 + 3) % nodes) / 10 * 10
            )
        }));
        let cn = list((c..c + kc).map(|i| {
            format!(
                "{{\"id\":\"n{}\",\"kind\":\"changed\",\"label\":\"c {i}\"}}",
                leaf(i + adds)
            )
        }));
        let rn = list((r..r + kr).map(|i| format!("\"n{}\"", leaf(i + adds + changes + 1))));
        let answer = s.run(&patch(&format!(
            "{{\"nodes\":[{n}],\"edges\":[{e}],\"changeNodes\":[{cn}],\"removeNodes\":[{rn}]}}"
        )));
        assert_eq!(answer["ok"], json!(true), "{answer}");
        written += 1;
        (a, c, r) = (a + ka, c + kc, r + kr);
    }
    let memory = s.run("{\"op\":\"memory\",\"recommendations\":true}");
    println!(
        "{}",
        json!({"measure": "writes", "nodes": nodes, "delta": delta, "mode": mode, "rep": rep, "patches": written,
        "wallMs": (t0.elapsed().as_secs_f64() * 1e5).round() / 100., "heldBytes": memory["total"], "fold": memory["fold"],
        "maxRss": max_rss()})
    );
    if mode == "foldwarm" {
        // The query store is built before the fold: a fold keeps it, so the first query after it is warm.
        let q = "{\"op\":\"query\",\"query\":\"MATCH (n) RETURN n.kind AS k, count(*) AS c ORDER BY k\"}";
        timed("query_before_fold", nodes, delta, mode, rep, &s, q);
    }
    if mode == "fold" || mode == "foldwarm" || mode == "compact" {
        // `fold`: the fold that keeps the tombstones (variant B); `compact`: the compaction that removes them (the fold of the
        // first measurement of this step, which renumbered).
        let request = if mode == "compact" {
            "{\"op\":\"fold\",\"compact\":true}"
        } else {
            "{\"op\":\"fold\"}"
        };
        let a = timed(mode, nodes, delta, mode, rep, &s, request);
        assert_eq!(a["ok"], json!(true), "{a}");
        let memory = s.run("{\"op\":\"memory\",\"recommendations\":true}");
        println!(
            "{}",
            json!({"measure": "after", "nodes": nodes, "delta": delta, "mode": mode, "rep": rep, "heldBytes": memory["total"],
            "fold": memory["fold"]})
        );
    }
    let q_nodes =
        "{\"op\":\"query\",\"query\":\"MATCH (n) RETURN n.kind AS k, count(*) AS c ORDER BY k\"}";
    let q_edges = "{\"op\":\"query\",\"query\":\"MATCH ()-[e]->() RETURN e.kind AS k, count(*) AS c ORDER BY k\"}";
    let mut hash = 0xcbf29ce484222325u64;
    for (name, request) in [
        ("query_nodes_first", q_nodes),
        ("query_nodes_warm", q_nodes),
        ("query_edges", q_edges),
        (
            "exportRows_first_page",
            "{\"op\":\"exportRows\",\"limit\":100}",
        ),
    ] {
        let a = timed(name, nodes, delta, mode, rep, &s, request);
        assert!(a["ok"] == json!(true) || name == "query_edges", "{a}");
        // The rows of the answers, hashed: the same with and without the fold (the `fold` mode and the `read` mode agree).
        let text = a["rows"].to_string();
        for b in text.bytes() {
            hash = (hash ^ u64::from(b)).wrapping_mul(0x100000001b3);
        }
    }
    let memory = s.run("{\"op\":\"memory\",\"recommendations\":true}");
    println!(
        "{}",
        json!({"measure": "end", "nodes": nodes, "delta": delta, "mode": mode, "rep": rep, "heldBytes": memory["total"],
        "answerHash": format!("{hash:016x}"), "maxRss": max_rss()})
    );
}
