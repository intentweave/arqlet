//! Measurement driver for #521 step (d1) (provisional, measures only): a bounded session's writes beside a held revision, with a
//! deferred layout and with the layout, and a read-heavy mix after writes (to catch what reads of the chunked source cost).
//!
//!   cargo run --profile fast -p arqlet-runtime --example structural_sharing_d1 -- SIZE
//!
//! The graph and the bounded import are those of `structural_sharing_baseline` (10 modules, SIZE leaves, 2.2 edges per leaf,
//! `limit 1000`, seed 493), the default `SharedSessionStore` (no take-out). Every write is a `change` (one node, one edge; `scene:
//! false`) or a deferred `patch`. "held" = another thread holds the published revision (`with_session_shared`) during the writes.
//! One JSON line per measure, with instructions retired (macOS) and the load. The same file runs on the revision before (d1) for
//! the "before" lines.
use arqlet_runtime::shared_sessions::SharedSessionStore;
use serde_json::json;
use std::time::{Duration, Instant};

const SEED: u64 = 493;
const KINDS: usize = 10;

fn next(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn graph_text(n: usize) -> String {
    let mut rng = SEED;
    let mut out = String::with_capacity(n * 140 + n * 22 / 10 * 110);
    out.push_str("{\"nodes\":[");
    for k in 0..KINDS {
        if k > 0 {
            out.push(',');
        }
        out.push_str(&format!(
            "{{\"id\":\"c{k}\",\"kind\":\"module\",\"label\":\"module {k}\"}}"
        ));
    }
    for i in 0..n {
        let k = i % KINDS;
        out.push_str(&format!(
            ",{{\"id\":\"n{i}\",\"kind\":\"kind{k}\",\"label\":\"node {i}\",\"parentId\":\"c{k}\"}}"
        ));
    }
    out.push_str("],\"edges\":[");
    for e in 0..n * 22 / 10 {
        let a = next(&mut rng) as usize % n;
        let b = next(&mut rng) as usize % n;
        if e > 0 {
            out.push(',');
        }
        out.push_str(&format!(
            "{{\"id\":\"e{e}\",\"kind\":\"{}\",\"source\":\"n{a}\",\"target\":\"n{b}\"}}",
            if e % 3 == 0 { "uses" } else { "calls" }
        ));
    }
    out.push_str("]}");
    out
}

/// (instructions retired, cycles) of this process so far, on macOS.
#[cfg(target_os = "macos")]
fn counters() -> Option<(u64, u64)> {
    extern "C" {
        fn getpid() -> i32;
        fn proc_pid_rusage(pid: i32, flavor: i32, buffer: *mut u64) -> i32;
    }
    let mut buffer = [0u64; 64];
    // RUSAGE_INFO_V4: ri_uuid (16 bytes), then u64 fields; ri_instructions is the 30th and ri_cycles the 31st of them.
    let ok = unsafe { proc_pid_rusage(getpid(), 4, buffer.as_mut_ptr()) } == 0;
    ok.then(|| (buffer[2 + 29], buffer[2 + 30]))
}

#[cfg(not(target_os = "macos"))]
fn counters() -> Option<(u64, u64)> {
    None
}

#[cfg(unix)]
fn load() -> f64 {
    extern "C" {
        fn getloadavg(averages: *mut f64, count: i32) -> i32;
    }
    let mut a = [0f64; 3];
    unsafe { getloadavg(a.as_mut_ptr(), 3) };
    a[0]
}

#[cfg(not(unix))]
fn load() -> f64 {
    0.
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1e3
}

fn round(x: f64) -> f64 {
    (x * 1000.).round() / 1000.
}

fn p50(v: &[f64]) -> f64 {
    let mut v = v.to_vec();
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[v.len() / 2]
}

fn mean(v: &[f64]) -> f64 {
    v.iter().sum::<f64>() / v.len().max(1) as f64
}

fn change(i: usize, tag: &str) -> String {
    format!(
        "{{\"op\":\"change\",\"scene\":false,\"patch\":{{\"nodes\":[{{\"id\":\"{tag}{i}\",\"kind\":\"kind1\",\"label\":\"w\",\"parentId\":\"c{}\"}}],\"edges\":[{{\"id\":\"{tag}e{i}\",\"kind\":\"calls\",\"source\":\"n{}\",\"target\":\"{tag}{i}\"}}]}}}}",
        i % KINDS,
        i % 900
    )
}

fn deferred(i: usize, tag: &str) -> String {
    format!(
        "{{\"op\":\"patch\",\"layout\":\"defer\",\"scene\":false,\"patch\":{{\"nodes\":[{{\"id\":\"{tag}{i}\",\"kind\":\"kind1\",\"label\":\"w\",\"parentId\":\"c{}\"}}],\"edges\":[{{\"id\":\"{tag}e{i}\",\"kind\":\"calls\",\"source\":\"n{}\",\"target\":\"{tag}{i}\"}}]}}}}",
        i % KINDS,
        i % 900
    )
}

fn write_request(defer: bool, i: usize, tag: &str) -> String {
    if defer {
        deferred(i, tag)
    } else {
        change(i, tag)
    }
}

fn read(i: usize) -> String {
    format!(
        "{{\"op\":\"neighbourhood\",\"nodeId\":\"n{}\"}}",
        (i * 7) % 500
    )
}

fn run_ok(store: &SharedSessionStore, id: u64, request: &str) -> f64 {
    let t = Instant::now();
    let answer = store.run(id, request);
    let took = ms(t.elapsed());
    assert!(
        answer.contains("\"ok\":true"),
        "{}",
        &answer[..answer.len().min(300)]
    );
    took
}

fn new_session(text: &str) -> (SharedSessionStore, u64) {
    let store = SharedSessionStore::default();
    let id = store.open();
    let import = format!("{{\"op\":\"import\",\"graph\":{text},\"limit\":1000,\"scene\":false}}");
    run_ok(&store, id, &import);
    (store, id)
}

/// Writes (deferred or with the layout), alone or with a thread that holds the published revision for the whole run.
fn writes(n: usize, text: &str, name: &str, defer: bool, held: bool, indexed: bool, count: usize) {
    let (store, id) = new_session(text);
    run_ok(&store, id, &write_request(defer, 0, "wm"));
    // `indexed`: a read before the writes makes the session keep the query index, which every write then carries (and which needs the
    // flat form of the new revision, until the query layer reads chunks).
    if indexed {
        run_ok(&store, id, &read(0));
    }
    let _ = arqlet_runtime::patch::phases::take();
    let (in_tx, in_rx) = std::sync::mpsc::channel();
    let (go_tx, go_rx) = std::sync::mpsc::channel::<()>();
    let mut times = Vec::new();
    let mut with_whole = 0usize;
    let mut phase_ms: std::collections::BTreeMap<String, f64> = Default::default();
    let mut instr = None;
    std::thread::scope(|scope| {
        let store = &store;
        let holder = held.then(|| {
            scope.spawn(move || {
                store
                    .with_session_shared(id, |_| {
                        in_tx.send(()).unwrap();
                        go_rx.recv().unwrap_or(());
                    })
                    .unwrap()
            })
        });
        if held {
            in_rx.recv().unwrap();
        }
        let before = counters();
        for i in 0..count {
            let request = write_request(defer, i + 1, "w");
            let _ = arqlet_runtime::patch::phases::take();
            times.push(run_ok(store, id, &request));
            let phases = arqlet_runtime::patch::phases::take();
            if phases.iter().any(|(k, _)| *k == "stage.whole") {
                with_whole += 1;
            }
            for (k, v) in &phases {
                *phase_ms.entry(k.to_string()).or_default() += v;
            }
        }
        if let (Some(a), Some(b)) = (before, counters()) {
            instr = Some((b.0 - a.0) / count as u64);
        }
        if held {
            go_tx.send(()).unwrap();
            holder.unwrap().join().unwrap();
        }
    });
    let mut line = json!({"size": n, "measure": "write", "name": name, "deferredLayout": defer, "heldRevision": held, "queryIndexKept": indexed,
        "writes": count, "writeMsP50": round(p50(&times)), "writeMsMean": round(mean(&times)),
        "writesWithStageWhole": with_whole, "load": round(load()),
        "phasesMsMeanPerWrite": phase_ms.iter().map(|(k, v)| (k.clone(), round(v / count as f64))).collect::<std::collections::BTreeMap<_, _>>()});
    if let Some(i) = instr {
        line["instructionsPerWrite"] = json!(i);
    }
    println!("{line}");
}

/// A read-heavy mix: after every write, `reads` reads. The first read after a write is timed apart (a read of the new revision may
/// make the flat form of the chunked source).
fn read_mix(n: usize, text: &str, name: &str, defer: bool, rounds: usize, reads: usize) {
    let (store, id) = new_session(text);
    run_ok(&store, id, &write_request(defer, 0, "wm"));
    for k in 0..3 {
        run_ok(&store, id, &read(k));
    }
    let (mut w, mut first_read, mut later) = (Vec::new(), Vec::new(), Vec::new());
    let before = counters();
    for i in 0..rounds {
        w.push(run_ok(&store, id, &write_request(defer, i + 1, "w")));
        first_read.push(run_ok(&store, id, &read(i)));
        for k in 1..reads {
            later.push(run_ok(&store, id, &read(i * reads + k)));
        }
    }
    let mut line = json!({"size": n, "measure": "read_mix", "name": name, "deferredLayout": defer, "rounds": rounds,
        "readsPerWrite": reads, "writeMsP50": round(p50(&w)), "firstReadAfterWriteMsP50": round(p50(&first_read)),
        "laterReadMsP50": round(p50(&later)), "laterReadMsMean": round(mean(&later)), "load": round(load())});
    if let (Some(a), Some(b)) = (before, counters()) {
        line["instructionsPerRound"] = json!((b.0 - a.0) / rounds as u64);
    }
    println!("{line}");
}

/// Reads only, on a session that has had one write (steady state).
fn reads_only(n: usize, text: &str, count: usize) {
    let (store, id) = new_session(text);
    run_ok(&store, id, &change(0, "wm"));
    for k in 0..3 {
        run_ok(&store, id, &read(k));
    }
    let before = counters();
    let t: Vec<f64> = (0..count).map(|i| run_ok(&store, id, &read(i))).collect();
    let mut line = json!({"size": n, "measure": "reads_only", "reads": count, "readMsP50": round(p50(&t)),
        "readMsMean": round(mean(&t)), "load": round(load())});
    if let (Some(a), Some(b)) = (before, counters()) {
        line["instructionsPerRead"] = json!((b.0 - a.0) / count as u64);
    }
    println!("{line}");
}

fn main() {
    let n: usize = std::env::args()
        .nth(1)
        .and_then(|x| x.parse().ok())
        .expect("SIZE");
    let layout_writes: usize = if n >= 1_000_000 { 6 } else { 20 };
    // `WRITES` overrides the deferred count and `ONLY=deferred_alone` runs that one measure alone (to profile it).
    let deferred_writes: usize = std::env::var("WRITES")
        .ok()
        .and_then(|x| x.parse().ok())
        .unwrap_or(30);
    let only = std::env::var("ONLY").ok();
    let on = |name: &str| only.as_deref().is_none_or(|o| o == name);
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    START.get_or_init(Instant::now);
    arqlet_model::clock::install(|| START.get().unwrap().elapsed().as_secs_f64() * 1e3);
    println!(
        "{}",
        json!({"measure": "environment", "size": n, "seed": SEED, "layoutWrites": layout_writes,
            "deferredWrites": deferred_writes, "load": round(load()), "counters": counters().is_some()})
    );
    let text = graph_text(n);
    for (suffix, indexed) in [("", false), ("_indexed", true)] {
        let name = format!("layout_alone{suffix}");
        if on(&name) {
            writes(n, &text, &name, false, false, indexed, layout_writes);
        }
    }
    for (suffix, indexed) in [("", false), ("_indexed", true)] {
        let name = format!("layout_held{suffix}");
        if on(&name) {
            writes(n, &text, &name, false, true, indexed, layout_writes);
        }
    }
    for (suffix, indexed) in [("", false), ("_indexed", true)] {
        let name = format!("deferred_alone{suffix}");
        if on(&name) {
            writes(n, &text, &name, true, false, indexed, deferred_writes);
        }
    }
    for (suffix, indexed) in [("", false), ("_indexed", true)] {
        let name = format!("deferred_held{suffix}");
        if on(&name) {
            writes(n, &text, &name, true, true, indexed, deferred_writes);
        }
    }
    if on("mix_layout_20_reads") {
        read_mix(n, &text, "mix_layout_20_reads", false, layout_writes, 20);
    }
    if on("mix_deferred_20_reads") {
        read_mix(n, &text, "mix_deferred_20_reads", true, deferred_writes, 20);
    }
    if on("reads_only") {
        reads_only(n, &text, 300);
    }
}
