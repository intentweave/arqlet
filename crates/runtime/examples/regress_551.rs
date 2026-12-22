//! Measurement driver for #551 (provisional, measures only): the operations of an unbounded session on a synthetic graph of
//! the shape the issue names (about 180k nodes in a containment tree of mixed fan-out, about 400k edges with kinds).
//!
//!   cargo run --release -p arqlet-runtime --example regress_551 -- NODES EDGES [REPS] [OPS]
//!
//! One JSON line per operation: p50 and min wall time, instructions retired per call in millions (macOS), the 1-minute load.
use arqlet_runtime::shared_sessions::SharedSessionStore;
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// Allocator bytes and calls (#580): they do not depend on the load; `allocBytes` and `allocCalls` of `measure` are their p50 per call.
static BYTES: AtomicU64 = AtomicU64::new(0);
static CALLS: AtomicU64 = AtomicU64::new(0);
struct Counting;
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        BYTES.fetch_add(layout.size() as u64, Relaxed);
        CALLS.fetch_add(1, Relaxed);
        System.alloc(layout)
    }
    unsafe fn dealloc(&self, p: *mut u8, layout: Layout) {
        System.dealloc(p, layout);
    }
    unsafe fn realloc(&self, p: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        BYTES.fetch_add(size as u64, Relaxed);
        CALLS.fetch_add(1, Relaxed);
        System.realloc(p, layout, size)
    }
}
#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// A session of the shared store (what `createSession` on the native engine runs on, `crates/node`), or with `DIRECT=1` an
/// `EngineSession` run directly (the store weighs a session after each request, which passes over the whole graph while a layout
/// is pending: the direct session leaves that out).
enum Inner {
    Store(SharedSessionStore, u64),
    Direct(Box<arqlet_runtime::engine_session::EngineSession>),
}
struct EngineSession(Inner);
impl EngineSession {
    fn new() -> Self {
        if std::env::var("DIRECT").is_ok() {
            return EngineSession(Inner::Direct(Box::default()));
        }
        let store = SharedSessionStore::with_limit(None);
        // `WRITES=inPlace` opens the session with the per-session opt-in (ADR 0041, decision 5, addendum); the default is `copy`.
        // (Left out of the source for the 0.14.1 build of this driver, whose store has no such option.)
        let writes = match std::env::var("WRITES").as_deref() {
            Ok("inPlace") => arqlet_runtime::shared_sessions::Writes::InPlace,
            _ => arqlet_runtime::shared_sessions::Writes::Copy,
        };
        let id = store.open_with(writes);
        EngineSession(Inner::Store(store, id))
    }
    fn run(&mut self, request: &str) -> String {
        match &mut self.0 {
            Inner::Store(store, id) => store.run(*id, request),
            Inner::Direct(session) => session.run(request),
        }
    }
    fn close(self) {
        if let Inner::Store(store, id) = self.0 {
            store.close(id);
        }
    }
}
use serde_json::{json, Value};
use std::fmt::Write;
use std::time::Instant;

#[cfg(target_os = "macos")]
fn instructions() -> Option<u64> {
    extern "C" {
        fn getpid() -> i32;
        fn proc_pid_rusage(pid: i32, flavor: i32, buffer: *mut u64) -> i32;
    }
    let mut buffer = [0u64; 64];
    let ok = unsafe { proc_pid_rusage(getpid(), 4, buffer.as_mut_ptr()) } == 0;
    ok.then(|| buffer[2 + 29])
}
#[cfg(not(target_os = "macos"))]
fn instructions() -> Option<u64> {
    None
}
/// CPU time of the calling thread in ms (the request path, without a thread the engine started: the release of a replaced revision).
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
    // CLOCK_THREAD_CPUTIME_ID: 16 on macOS, 3 on Linux.
    let id = if cfg!(target_os = "macos") { 16 } else { 3 };
    let mut t = Timespec { sec: 0, nsec: 0 };
    (unsafe { clock_gettime(id, &mut t) } == 0).then(|| t.sec as f64 * 1e3 + t.nsec as f64 / 1e6)
}
#[cfg(not(unix))]
fn thread_cpu_ms() -> Option<f64> {
    None
}
/// The 1-minute load average, on Unix; 0 elsewhere (Windows has no `getloadavg`).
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

const KINDS: [&str; 5] = ["calls", "uses", "imports", "reads", "owns"];

/// Containment tree: roots, each container with fan-out 0..12 while nodes remain; edges mostly local, a quarter far.
fn graph(nodes: usize, edges: usize, drop_edges: &[usize]) -> String {
    let mut rng = Rng(551);
    let mut parent: Vec<Option<usize>> = Vec::with_capacity(nodes);
    let mut frontier: Vec<usize> = Vec::new();
    while parent.len() < nodes {
        let root = parent.len();
        parent.push(None);
        frontier.push(root);
        let mut budget = 300 + rng.next(1200);
        while let Some(p) = frontier.pop() {
            let fan = if frontier.len() < 64 { rng.next(13) } else { 0 };
            for _ in 0..fan {
                if parent.len() >= nodes || budget == 0 {
                    break;
                }
                budget -= 1;
                let id = parent.len();
                parent.push(Some(p));
                if rng.next(3) == 0 {
                    frontier.push(id);
                }
            }
        }
    }
    let mut t = String::with_capacity(nodes * 90 + edges * 70);
    t.push_str("{\"nodes\":[");
    for (i, p) in parent.iter().enumerate() {
        if i > 0 {
            t.push(',');
        }
        match p {
            None => write!(t, "{{\"id\":\"n{i}\",\"kind\":\"package\",\"label\":\"package {i}\"}}"),
            Some(p) => write!(
                t,
                "{{\"id\":\"n{i}\",\"kind\":\"fn{}\",\"label\":\"node {i}\",\"parentId\":\"n{p}\"}}",
                i % 7
            ),
        }
        .unwrap();
    }
    t.push_str("],\"edges\":[");
    let mut first = true;
    for e in 0..edges {
        let a = rng.next(nodes);
        let b = if rng.next(100_000) == 0 {
            rng.next(nodes)
        } else {
            (a + 1 + rng.next(8)) % nodes
        };
        if drop_edges.contains(&e) {
            continue;
        }
        if !first {
            t.push(',');
        }
        first = false;
        write!(
            t,
            "{{\"id\":\"e{e}\",\"kind\":\"{}\",\"source\":\"n{a}\",\"target\":\"n{b}\"}}",
            KINDS[e % 5]
        )
        .unwrap();
    }
    t.push_str("]}");
    t
}

/// `HASH=1`: every answer is folded (FNV-1a) into `ANSWERS`, printed per measured operation and at the end, to compare two builds
/// byte for byte.
static ANSWERS: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0xcbf29ce484222325);

fn run(s: &mut EngineSession, request: &str) -> Value {
    let text = s.run(request);
    if std::env::var("HASH").is_ok() {
        let mut h = ANSWERS.load(std::sync::atomic::Ordering::Relaxed);
        for b in text.bytes() {
            h = (h ^ u64::from(b)).wrapping_mul(0x100000001b3);
        }
        ANSWERS.store(h, std::sync::atomic::Ordering::Relaxed);
    }
    let a: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(
        a["ok"],
        true,
        "{}",
        a.to_string().chars().take(300).collect::<String>()
    );
    a
}

fn measure(name: &str, reps: usize, mut f: impl FnMut(usize)) {
    let _ = arqlet_runtime::patch::phases::take();
    let mut times = Vec::new();
    let mut ins = Vec::new();
    let mut cpu = Vec::new();
    let (mut bytes, mut calls) = (Vec::new(), Vec::new());
    for r in 0..reps {
        let a = instructions();
        let c = thread_cpu_ms();
        let (b0, c0) = (BYTES.load(Relaxed), CALLS.load(Relaxed));
        let t = Instant::now();
        f(r);
        bytes.push(BYTES.load(Relaxed) - b0);
        calls.push(CALLS.load(Relaxed) - c0);
        times.push(t.elapsed().as_secs_f64() * 1e3);
        if let (Some(c), Some(d)) = (c, thread_cpu_ms()) {
            cpu.push(d - c);
        }
        if let (Some(a), Some(b)) = (a, instructions()) {
            ins.push((b - a) / 1_000_000);
        }
    }
    if std::env::var("PH").is_ok() {
        let mut agg: std::collections::BTreeMap<&str, f64> = Default::default();
        for (k, t) in arqlet_runtime::patch::phases::take() {
            *agg.entry(k).or_default() += t / reps as f64;
        }
        let v: Vec<String> = agg
            .iter()
            .filter(|(_, t)| **t >= 1.)
            .map(|(k, t)| format!("{k} {t:.1}"))
            .collect();
        eprintln!("PHASES {name}: {}", v.join(", "));
    }
    if std::env::var("HASH").is_ok() {
        eprintln!(
            "ANSWERS after {name}: {:016x}",
            ANSWERS.load(std::sync::atomic::Ordering::Relaxed)
        );
    }
    let mut sorted = times.clone();
    sorted.sort_by(|x, y| x.partial_cmp(y).unwrap());
    ins.sort();
    cpu.sort_by(|x, y| x.partial_cmp(y).unwrap());
    bytes.sort();
    calls.sort();
    println!(
        "{}",
        json!({"op": name, "reps": reps, "allocBytes": bytes[bytes.len() / 2], "allocCalls": calls[calls.len() / 2], "p50Ms": (sorted[sorted.len() / 2] * 10.).round() / 10., "minMs": (sorted[0] * 10.).round() / 10.,
            "p50MInstr": ins.get(ins.len() / 2), "p50ThreadCpuMs": cpu.get(cpu.len() / 2).map(|c| (c * 10.).round() / 10.), "load": load()})
    );
}

/// `measure` for a repetition that has an untimed part first: the closure calls `start()` where the timed part begins.
fn measure_after(name: &str, reps: usize, mut f: impl FnMut(usize, &mut dyn FnMut())) {
    let _ = arqlet_runtime::patch::phases::take();
    let mut ins = Vec::new();
    let mut cpu = Vec::new();
    for r in 0..reps {
        let mut began: Option<(Option<u64>, Option<f64>)> = None;
        f(r, &mut || began = Some((instructions(), thread_cpu_ms())));
        let (a, c) = began.expect("start() called");
        if let (Some(c), Some(d)) = (c, thread_cpu_ms()) {
            cpu.push(d - c);
        }
        if let (Some(a), Some(b)) = (a, instructions()) {
            ins.push((b - a) / 1_000_000);
        }
    }
    if std::env::var("PH").is_ok() {
        let mut agg: std::collections::BTreeMap<&str, f64> = Default::default();
        for (k, t) in arqlet_runtime::patch::phases::take() {
            *agg.entry(k).or_default() += t / reps as f64;
        }
        let v: Vec<String> = agg
            .iter()
            .filter(|(_, t)| **t >= 1.)
            .map(|(k, t)| format!("{k} {t:.1}"))
            .collect();
        eprintln!("PHASES {name}: {}", v.join(", "));
    }
    ins.sort();
    cpu.sort_by(|x, y| x.partial_cmp(y).unwrap());
    println!(
        "{}",
        json!({"op": name, "reps": reps, "p50MInstr": ins.get(ins.len() / 2),
            "p50ThreadCpuMs": cpu.get(cpu.len() / 2).map(|c| (c * 10.).round() / 10.), "load": load()})
    );
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let nodes: usize = args[1].parse().unwrap();
    let edges: usize = args[2].parse().unwrap();
    let reps: usize = args.get(3).and_then(|r| r.parse().ok()).unwrap_or(5);
    let only: Option<&str> = args.get(4).map(String::as_str);
    let scene = if std::env::var("SCENE").is_ok() {
        "true"
    } else {
        "false"
    };
    let want = |n: &str| only.is_none_or(|o| o.split(',').any(|x| x == n));
    let text = graph(nodes, edges, &[]);
    let dropped: Vec<usize> = (0..1000).map(|i| i * (edges / 1000) + 1).collect();
    let text_less = graph(nodes, edges, &dropped[..10]);
    let text_less_k = graph(nodes, edges, &dropped);
    let comm: usize = std::env::var("COMM")
        .ok()
        .and_then(|c| c.parse().ok())
        .unwrap_or(0);
    // `LIMIT=N` sets the import limit (default 10,000); one at or above the node count makes an unbounded session (the chunked state
    // of ADR 0053 slice 4 applies to it).
    let limit = format!(
        "\"limit\":{},",
        std::env::var("LIMIT")
            .ok()
            .and_then(|l| l.parse::<usize>().ok())
            .unwrap_or(10_000)
    );
    let import = format!("{{\"op\":\"import\",\"graph\":{text},{limit}\"options\":{{\"levelOfDetail\":{{\"depth\":0}},\"communities\":{comm}}},\"layout\":\"defer\",\"scene\":false}}");
    println!(
        "{}",
        json!({"measure": "environment", "writes": std::env::var("WRITES").unwrap_or_default(), "nodes": nodes, "edges": edges, "reps": reps, "load": load(), "counters": instructions().is_some()})
    );
    arqlet_model::clock::install(|| {
        use std::sync::OnceLock;
        static T: OnceLock<Instant> = OnceLock::new();
        T.get_or_init(Instant::now).elapsed().as_secs_f64() * 1e3
    });
    let mut s = EngineSession::new();
    if want("import") {
        let mut keep: Option<EngineSession> = None;
        measure("import", reps, |_| {
            let mut s2 = EngineSession::new();
            run(&mut s2, &import);
            keep = Some(s2);
        });
    }
    if want("close") {
        // The price of dropping a laid-out revision of this graph (what a write that replaces one has to free), measured on its own.
        let mut dead: Vec<EngineSession> = (0..reps)
            .map(|_| {
                let mut c = EngineSession::new();
                run(&mut c, &import);
                run(&mut c, "{\"op\":\"layout\",\"scene\":false}");
                c
            })
            .collect();
        measure("close_session", reps, |_| {
            let c = dead.pop().unwrap();
            c.close();
        });
    }
    run(&mut s, &import);
    if want("layout") {
        measure("layout", 1, |_| {
            run(&mut s, "{\"op\":\"layout\",\"scene\":false}");
        });
    } else {
        run(&mut s, "{\"op\":\"layout\",\"scene\":false}");
    }
    let mut p = 0usize;
    let mut patch = |s: &mut EngineSession, k: usize, layout: &str| {
        p += 1;
        let mut nodes_t = String::new();
        for i in 0..k {
            if i > 0 {
                nodes_t.push(',');
            }
            write!(
                nodes_t,
                "{{\"id\":\"p{p}_{i}\",\"kind\":\"fn\",\"label\":\"p{p}_{i}\",\"parentId\":\"n{}\"}}",
                (i * 37) % 50
            )
            .unwrap();
        }
        run(
            s,
            &format!("{{\"op\":\"patch\",\"patch\":{{\"nodes\":[{nodes_t}]}},\"layout\":\"{layout}\",\"scene\":{scene}}}"),
        );
    };
    for (k, layout) in [(10, "now"), (1000, "now"), (10, "defer"), (1000, "defer")] {
        let name = format!("patch_add_{k}_{layout}");
        if want(&name) || want("patch") {
            measure(&name, reps, |_| patch(&mut s, k, layout));
            if layout == "defer" {
                run(&mut s, "{\"op\":\"layout\",\"scene\":false}");
            }
        }
    }
    for layout in ["now", "defer"] {
        if want("change") {
            let name = format!("change_10_labels_{layout}");
            measure(&name, reps, |r| {
                let c: Vec<String> = (0..10)
                    .map(|i| format!("{{\"id\":\"n{}\",\"label\":\"x{r}_{i}\"}}", 100 + i * 13))
                    .collect();
                run(
                    &mut s,
                    &format!("{{\"op\":\"patch\",\"patch\":{{\"changeNodes\":[{}]}},\"layout\":\"{layout}\",\"scene\":{scene}}}", c.join(",")),
                );
            });
            if layout == "defer" {
                run(&mut s, "{\"op\":\"layout\",\"scene\":false}");
            }
        }
    }
    // #521: writes that leave the node list alone (new edges between existing nodes, edge changes, removed edges) beside the
    // published revision.
    for layout in ["now", "defer"] {
        if want("edges") {
            let name = format!("edges_add_10_{layout}");
            measure(&name, reps, |r| {
                let e: Vec<String> = (0..10)
                    .map(|i| {
                        format!("{{\"id\":\"w{layout}{r}_{i}\",\"kind\":\"uses\",\"source\":\"n{}\",\"target\":\"n{}\"}}", 200 + i * 7, 900 + i * 11)
                    })
                    .collect();
                run(
                    &mut s,
                    &format!("{{\"op\":\"patch\",\"patch\":{{\"edges\":[{}]}},\"layout\":\"{layout}\",\"scene\":{scene}}}", e.join(",")),
                );
            });
            if layout == "defer" {
                run(&mut s, "{\"op\":\"layout\",\"scene\":false}");
            }
        }
    }
    // #521, ADR 0053 slice 4: deferred writes of nodes in a stretch of writes (the first one of a stretch makes the chunks of the
    // source graph, the others edit them), and the first read of the flat source graph after a write (`exportRows`). `patch_*` above
    // measure the same writes after one another (their p50 is the steady state); here each is named.
    if want("chunks") {
        let mut id = 0usize;
        let write = |s: &mut EngineSession, patch: String| {
            run(
                s,
                &format!(
                    "{{\"op\":\"patch\",\"patch\":{patch},\"layout\":\"defer\",\"scene\":false}}"
                ),
            );
        };
        let add = |id: &mut usize, k: usize| -> String {
            *id += 1;
            let nodes: Vec<String> = (0..k)
                .map(|i| format!("{{\"id\":\"q{}_{i}\",\"kind\":\"fn\",\"label\":\"q\",\"parentId\":\"n{}\"}}", *id, (i * 37) % 50))
                .collect();
            format!("{{\"nodes\":[{}]}}", nodes.join(","))
        };
        // The first write after a layout (pays the chunks on the new path) and the ones after it.
        measure_after("write_first_add_10_defer", reps, |_, start| {
            run(&mut s, "{\"op\":\"layout\",\"scene\":false}");
            start();
            let p = add(&mut id, 10);
            write(&mut s, p);
        });
        for (name, k) in [("write_add_10_defer", 10), ("write_add_1000_defer", 1000)] {
            measure_after(name, reps, |_, start| {
                start();
                let p = add(&mut id, k);
                write(&mut s, p);
            });
        }
        measure_after("write_change_10_labels_defer", reps, |r, start| {
            start();
            let c: Vec<String> = (0..10)
                .map(|i| format!("{{\"id\":\"n{}\",\"label\":\"y{r}_{i}\"}}", 300 + i * 13))
                .collect();
            write(&mut s, format!("{{\"changeNodes\":[{}]}}", c.join(",")));
        });
        // Removal of 10 leaves added above (the new path renumbers behind the first one: the added ones are at the end of the list).
        measure_after("write_remove_10_defer", reps, |r, start| {
            start();
            let ids: Vec<String> = (0..10).map(|i| format!("\"q{}_{i}\"", r + 1)).collect();
            write(&mut s, format!("{{\"removeNodes\":[{}]}}", ids.join(",")));
        });
        // The first read of the flat source graph after a write.
        measure_after("first_flat_read_after_add_10_defer", reps, |_, start| {
            let p = add(&mut id, 10);
            write(&mut s, p);
            start();
            run(&mut s, "{\"op\":\"exportRows\",\"limit\":1}");
        });
        run(&mut s, "{\"op\":\"layout\",\"scene\":false}");
        measure_after("layout_after_add_10_defer", reps, |_, start| {
            let p = add(&mut id, 10);
            write(&mut s, p);
            start();
            run(&mut s, "{\"op\":\"layout\",\"scene\":false}");
        });
    }
    // ADR 0054 S2: `now` writes by index (changes of nodes and edges, removals) on a source that is flat, and on one that deferred
    // writes made chunked. Leaves 1 or 2 flat copies; the request after the stretch is measured.
    if want("s2") {
        let now = |s: &mut EngineSession, patch: String| {
            run(
                s,
                &format!(
                    "{{\"op\":\"patch\",\"patch\":{patch},\"layout\":\"now\",\"scene\":false}}"
                ),
            );
        };
        let defer = |s: &mut EngineSession, patch: String| {
            run(
                s,
                &format!(
                    "{{\"op\":\"patch\",\"patch\":{patch},\"layout\":\"defer\",\"scene\":false}}"
                ),
            );
        };
        for chunked in [false, true] {
            let tag = if chunked { "chunked" } else { "flat" };
            run(&mut s, "{\"op\":\"layout\",\"scene\":false}");
            if chunked {
                for k in 0..6 {
                    defer(&mut s, format!("{{\"nodes\":[{{\"id\":\"c{tag}{k}\",\"kind\":\"fn\",\"label\":\"q\",\"parentId\":\"n7\"}}]}}"));
                }
            }
            measure_after(
                &format!("s2_change_10_nodes_now_{tag}"),
                reps,
                |r, start| {
                    run(&mut s, "{\"op\":\"layout\",\"scene\":false}");
                    start();
                    let c: Vec<String> = (0..10)
                        .map(|i| {
                            format!(
                                "{{\"id\":\"n{}\",\"label\":\"z{tag}{r}_{i}\"}}",
                                500 + i * 13
                            )
                        })
                        .collect();
                    now(&mut s, format!("{{\"changeNodes\":[{}]}}", c.join(",")));
                },
            );
            measure_after(
                &format!("s2_change_10_edges_now_{tag}"),
                reps,
                |r, start| {
                    run(&mut s, "{\"op\":\"layout\",\"scene\":false}");
                    start();
                    let c: Vec<String> = (0..10)
                        .map(|i| {
                            format!(
                                "{{\"id\":\"e{}\",\"kind\":\"k{tag}{r}_{i}\"}}",
                                1000 + i * 17
                            )
                        })
                        .collect();
                    now(&mut s, format!("{{\"changeEdges\":[{}]}}", c.join(",")));
                },
            );
            measure_after(&format!("s2_remove_edges_now_{tag}"), reps, |r, start| {
                run(&mut s, "{\"op\":\"layout\",\"scene\":false}");
                start();
                let ids: Vec<String> = (0..10)
                    .map(|i| format!("\"e{}\"", 3000 + usize::from(chunked) * 5000 + r * 10 + i))
                    .collect();
                now(&mut s, format!("{{\"removeEdges\":[{}]}}", ids.join(",")));
            });
        }
    }
    // #550 item 3: a small write on a session whose source is chunked (a deferred write came before, no layout between): a `now` write
    // of 10 labels, a `now` add of 10 nodes, and the layout that follows a deferred write.
    if want("chunkreads") {
        let mut id = 0usize;
        let mut send = |s: &mut EngineSession, patch: &str, layout: &str| {
            run(
                s,
                &format!(
                    "{{\"op\":\"patch\",\"patch\":{patch},\"layout\":\"{layout}\",\"scene\":false}}"
                ),
            );
        };
        let mut add = |id: &mut usize| -> String {
            *id += 1;
            let nodes: Vec<String> = (0..10)
                .map(|i| format!("{{\"id\":\"z{}_{i}\",\"kind\":\"fn\",\"label\":\"q\",\"parentId\":\"n{}\"}}", *id, (i * 37) % 50))
                .collect();
            format!("{{\"nodes\":[{}]}}", nodes.join(","))
        };
        measure_after("cr_change_10_now_after_defer", reps, |r, start| {
            run(&mut s, "{\"op\":\"layout\",\"scene\":false}");
            for _ in 0..6 {
                let p = add(&mut id);
                send(&mut s, &p, "defer");
            }
            start();
            let c: Vec<String> = (0..10)
                .map(|i| format!("{{\"id\":\"n{}\",\"label\":\"cr{r}_{i}\"}}", 700 + i * 13))
                .collect();
            send(
                &mut s,
                &format!("{{\"changeNodes\":[{}]}}", c.join(",")),
                "now",
            );
        });
        measure_after("cr_add_10_now_after_defer", reps, |_, start| {
            run(&mut s, "{\"op\":\"layout\",\"scene\":false}");
            for _ in 0..6 {
                let p = add(&mut id);
                send(&mut s, &p, "defer");
            }
            start();
            let p = add(&mut id);
            send(&mut s, &p, "now");
        });
        measure_after("cr_layout_after_defer", reps, |_, start| {
            run(&mut s, "{\"op\":\"layout\",\"scene\":false}");
            for _ in 0..6 {
                let p = add(&mut id);
                send(&mut s, &p, "defer");
            }
            start();
            run(&mut s, "{\"op\":\"layout\",\"scene\":false}");
        });
    }
    // #521, ADR 0053 slice 4: a stretch of W deferred writes of 10 nodes and the layout that follows (the whole cost of the stretch).
    if want("stretch") {
        let mut id = 0usize;
        for w in [1usize, 2, 10, 100] {
            measure_after(
                &format!("stretch_{w}_writes_then_layout"),
                reps,
                |_, start| {
                    run(&mut s, "{\"op\":\"layout\",\"scene\":false}");
                    start();
                    for _ in 0..w {
                        id += 1;
                        let nodes: Vec<String> = (0..10)
                        .map(|i| format!("{{\"id\":\"s{id}_{i}\",\"kind\":\"fn\",\"label\":\"q\",\"parentId\":\"n{}\"}}", (i * 37) % 50))
                        .collect();
                        run(
                        &mut s,
                        &format!(
                            "{{\"op\":\"patch\",\"patch\":{{\"nodes\":[{}]}},\"layout\":\"defer\",\"scene\":false}}",
                            nodes.join(",")
                        ),
                    );
                    }
                    run(&mut s, "{\"op\":\"layout\",\"scene\":false}");
                },
            );
        }
    }
    // #778 (tombstones): a stretch of W deferred writes that each remove K nodes (leaves added beforehand, each with two edges that go with
    // it) and the layout that follows. The setup (the nodes added in one write, a layout) is outside the figure.
    if want("removal") {
        let mut id = 0usize;
        for (k, w) in [
            (10usize, 1usize),
            (10, 10),
            (10, 100),
            (1000, 1),
            (1000, 10),
            (1000, 100),
        ] {
            if std::env::var("MAX_REMOVED")
                .is_ok_and(|m| m.parse::<usize>().is_ok_and(|m| k * w > m))
            {
                continue;
            }
            measure_after(
                &format!("removal_{k}_x{w}_writes_then_layout"),
                reps,
                |_, start| {
                    id += 1;
                    run(&mut s, "{\"op\":\"layout\",\"scene\":false}");
                    let total = k * w;
                    let nodes: Vec<String> = (0..total)
                    .map(|i| format!("{{\"id\":\"t{id}_{i}\",\"kind\":\"fn\",\"label\":\"t\",\"parentId\":\"n{}\"}}", (i * 37) % 50))
                    .collect();
                    let edges: Vec<String> = (0..total)
                    .flat_map(|i| {
                        [
                            format!("{{\"id\":\"te{id}_{i}\",\"kind\":\"calls\",\"source\":\"t{id}_{i}\",\"target\":\"n{}\"}}", (i * 91) % 1000),
                            format!("{{\"id\":\"tf{id}_{i}\",\"kind\":\"calls\",\"source\":\"t{id}_{}\",\"target\":\"t{id}_{i}\"}}", (i + 1) % total),
                        ]
                    })
                    .collect();
                    run(
                    &mut s,
                    &format!(
                        "{{\"op\":\"patch\",\"patch\":{{\"nodes\":[{}],\"edges\":[{}]}},\"layout\":\"defer\",\"scene\":false}}",
                        nodes.join(","),
                        edges.join(",")
                    ),
                );
                    run(&mut s, "{\"op\":\"layout\",\"scene\":false}");
                    start();
                    for j in 0..w {
                        let ids: Vec<String> =
                            (0..k).map(|i| format!("\"t{id}_{}\"", j * k + i)).collect();
                        let answer = s.run(&format!(
                        "{{\"op\":\"patch\",\"patch\":{{\"removeNodes\":[{}]}},\"layout\":\"defer\",\"scene\":false}}",
                        ids.join(",")
                    ));
                        assert!(answer.contains("\"ok\":true"), "{answer}");
                    }
                    run(&mut s, "{\"op\":\"layout\",\"scene\":false}");
                },
            );
        }
    }
    // #778: a removal that is refused (an id that is not there) inside a stretch, after 6 valid deferred writes (chunked): three in a row.
    if want("refused_removal") {
        let mut id = 0usize;
        measure_after("refused_removal_after_6_writes", reps, |_, start| {
            run(&mut s, "{\"op\":\"layout\",\"scene\":false}");
            for _ in 0..6 {
                id += 1;
                run(
                    &mut s,
                    &format!("{{\"op\":\"patch\",\"patch\":{{\"nodes\":[{{\"id\":\"w{id}\",\"kind\":\"fn\",\"label\":\"q\",\"parentId\":\"n1\"}}]}},\"layout\":\"defer\",\"scene\":false}}"),
                );
            }
            start();
            for _ in 0..3 {
                let answer = s.run(
                    "{\"op\":\"patch\",\"patch\":{\"removeNodes\":[\"nobody\"]},\"layout\":\"defer\",\"scene\":false}",
                );
                assert!(answer.contains("\"ok\":false"), "{answer}");
            }
        });
    }
    // #521, ADR 0053 slice 4: a deferred write that is refused (an id that exists) inside a stretch: after 4 valid writes (where the
    // chunks would start) and after 6 (chunked); each is the cost of one refused write.
    if want("refused") {
        let mut id = 0usize;
        for (name, valid) in [
            ("refused_after_4_writes", 4usize),
            ("refused_after_6_writes", 6),
        ] {
            measure_after(name, reps, |_, start| {
                run(&mut s, "{\"op\":\"layout\",\"scene\":false}");
                for _ in 0..valid {
                    id += 1;
                    run(
                        &mut s,
                        &format!("{{\"op\":\"patch\",\"patch\":{{\"nodes\":[{{\"id\":\"u{id}\",\"kind\":\"fn\",\"label\":\"q\",\"parentId\":\"n1\"}}]}},\"layout\":\"defer\",\"scene\":false}}"),
                    );
                }
                start();
                // Three refusals in a row: the cost of the first and of the ones after it together.
                for _ in 0..3 {
                    let answer = s.run(
                        "{\"op\":\"patch\",\"patch\":{\"nodes\":[{\"id\":\"n1\",\"kind\":\"fn\",\"label\":\"q\"}]},\"layout\":\"defer\",\"scene\":false}",
                    );
                    assert!(answer.contains("\"ok\":false"), "{answer}");
                }
            });
        }
    }
    if want("memory") {
        // #580: a session that keeps its revisions (`keep` after each write, as a client with history does): the heap the session
        // reports (`memory`; its `patchCache` part is the head's) and the resident set of the process, after each kept revision.
        let rss = || -> u64 {
            let out = std::process::Command::new("ps")
                .args(["-o", "rss=", "-p", &std::process::id().to_string()])
                .output()
                .unwrap();
            String::from_utf8_lossy(&out.stdout)
                .trim()
                .parse::<u64>()
                .unwrap_or(0)
        };
        let report = |s: &mut EngineSession, label: &str| {
            let m: Value = serde_json::from_str(&s.run("{\"op\":\"memory\"}")).unwrap();
            println!(
                "{}",
                json!({"measure": "memory", "at": label, "rssKb": rss(), "total": m["total"], "patchCache": m["parts"]["patchCache"], "kept": m["parts"]["kept"]})
            );
        };
        report(&mut s, "head");
        for i in 0..reps {
            patch(&mut s, 10, "now");
            run(&mut s, "{\"op\":\"keep\",\"limit\":100}");
            report(&mut s, &format!("kept {}", i + 1));
        }
    }
    if want("diff") {
        let mut d = EngineSession::new();
        run(&mut d, &import);
        run(&mut d, "{\"op\":\"layout\",\"scene\":false}");
        let same = format!("{{\"op\":\"diff\",\"graph\":{text},\"apply\":false,\"scene\":false}}");
        measure("diff_same_noapply", reps, |_| {
            run(&mut d, &same);
        });
        let same_apply = format!("{{\"op\":\"diff\",\"graph\":{text},\"apply\":true,\"layout\":\"defer\",\"scene\":false}}");
        measure("diff_same_apply", reps, |_| {
            run(&mut d, &same_apply);
        });
        for (name, less) in [
            ("diff_10_edges_removed_and_back", &text_less),
            ("diff_1000_edges_removed_and_back", &text_less_k),
        ] {
            let down = format!("{{\"op\":\"diff\",\"graph\":{less},\"apply\":true,\"layout\":\"defer\",\"scene\":false}}");
            measure(name, reps, |_| {
                run(&mut d, &down);
                run(&mut d, &same_apply);
            });
        }
    }
}
