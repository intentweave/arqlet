//! Measurement driver for #583 (memory of a structure-only session): the breakdown by component. Provisional; measures only,
//! changes no behaviour. Results: `benchmarks/results/structure-memory-20261213.md`.
//!
//! ```sh
//! E=target/release/examples/structure_memory
//! $E gen tree40k  target/tmp-x/tree40k.json     # deterministic synthetic graph (SEED, default 583); nothing is committed
//! $E gen graph180k target/tmp-x/graph180k.json
//! $E components target/tmp-x/graph180k.json     # typed graph by part, id index, CompactGraph (one process)
//! $E session target/tmp-x/graph180k.json        # a session: structure only, after the first view, after reads
//! $E first-view target/tmp-x/graph180k.json     # the peak of the first view; ARQLET_SITES=1 adds the live bytes by allocation site
//!                                               # at the peak (`live-at-peak-site`; small blocks sampled, slow: minutes; build with
//!                                               # CARGO_PROFILE_FAST_DEBUG=line-tables-only for source lines)
//! $E compact-only target/tmp-x/graph180k.json   # the interned columns alone (typed graph dropped), live heap and RSS
//! $E build-requests GRAPH.json OUT.jsonl 10000 # #838: the requests of a build (BATCH 0: the one import request); then
//! $E build-session OUT.jsonl                    # the live heap and its peak of a session that runs them (one line held at a time)
//! ```
//!
//! Shapes (structure only: ids, kinds, parent, edges with types; no labels, no properties; ids `<source>::<type>:<path>`, 60 to
//! about 300 characters, a child's path is its parent's path plus a segment):
//! `tree40k`: 41,700 nodes in 40 containment trees (depth up to 24, long segments), no edges.
//! `graph180k`: 180,000 nodes in about 3,600 trees, 400,000 edges of 26 types (75 % between nearby nodes, 25 % anywhere).
//! `short180k`, `short1m` (#766): the same structure with ids like `method:<16 hex>` (no shared prefix); 1,000,000 nodes and 2,200,000
//! edges for `short1m`. `session` takes `LIMIT` (import limit, default 1000) and `STEPS=import` (stop after the import); it prints
//! the stages of the import and the engine's `memory` breakdown. Results: `benchmarks/results/memory-breakdown-20261214.md`.
use arqlet_model::{Edge, Graph, GraphIndex, Node};
use arqlet_runtime::shared_sessions::{SharedSessionStore, Writes};
use serde::Serialize;
use serde_json::{json, Value};
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

// ---- counting allocator (this example only; the core has none) ----

static LIVE: AtomicUsize = AtomicUsize::new(0);
/// The same live heap with every block rounded up to the allocator's 16-byte granule.
static LIVE16: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
/// First-view investigation (`first-view`): while armed, every allocation is counted by size class (cumulative bytes, not net) and
/// the largest ones are kept with the frames of their backtrace that belong to the engine.
static ARMED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static CLASS_COUNT: [AtomicUsize; 40] = [const { AtomicUsize::new(0) }; 40];
static CLASS_BYTES: [AtomicUsize; 40] = [const { AtomicUsize::new(0) }; 40];
/// Allocations (and growths by `realloc`) of at least this many bytes are logged with their backtrace.
const BIG: usize = 4 << 20;
/// Allocations of at least this many bytes (up to `BIG`) are summed by code path instead (`MID_LOG`: frames to count and bytes).
const MID: usize = 32 << 10;
static HIGH_FROM: AtomicUsize = AtomicUsize::new(usize::MAX);
static LAST_HIGH: AtomicUsize = AtomicUsize::new(0);
static MID_LOG: std::sync::Mutex<Vec<(String, usize, usize)>> = std::sync::Mutex::new(Vec::new());
static BIG_LOG: std::sync::Mutex<Vec<(String, usize, usize, String)>> =
    std::sync::Mutex::new(Vec::new());
/// Live bytes by allocation site (`first-view`): blocks are registered (small ones sampled) with the engine frames of their
/// backtrace, and the table is copied at every new high of the live heap (the last copy is the one nearest the peak).
const SITE_SMALL: usize = 2 << 10;
/// One allocation in `SITE_EVERY` is registered (with its size times `SITE_EVERY`): most of the live heap is in small blocks.
const SITE_EVERY: usize = 32;
static SITE_TICK: AtomicUsize = AtomicUsize::new(0);
/// Only with `ARQLET_SITES=1`: the table itself is on the heap and would move the figures it measures.
static SITES_ON: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static SITE_OF: std::sync::Mutex<Option<std::collections::HashMap<usize, (usize, usize)>>> =
    std::sync::Mutex::new(None);
static SITE_NAMES: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
static SITE_LIVE: std::sync::Mutex<Vec<i64>> = std::sync::Mutex::new(Vec::new());
static SITE_AT_PEAK: std::sync::Mutex<(usize, Vec<i64>)> = std::sync::Mutex::new((0, Vec::new()));
/// A pseudo-random choice (splitmix64 of a counter): a fixed stride would meet the same call sites again and again.
fn sampled_out() -> bool {
    let mut z = (SITE_TICK.fetch_add(1, Relaxed) as u64).wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    (z ^ (z >> 31)) % SITE_EVERY as u64 != 0
}
fn site_add(p: *mut u8, size: usize) {
    // Small blocks are sampled (one in `SITE_EVERY`, counted that many times); large ones are all registered, as they are.
    let weight = if size < SITE_SMALL { SITE_EVERY } else { 1 };
    if !SITES_ON.load(Relaxed)
        || !ARMED.load(Relaxed)
        || (weight > 1 && sampled_out())
        || IN_HOOK.with(|h| h.replace(true))
    {
        return;
    }
    let size = size * weight;
    let bt = std::backtrace::Backtrace::force_capture().to_string();
    // The innermost engine frames, each with its source line when the build has line tables; consecutive repeats (the recursion of
    // `place`) are folded.
    let mut frames: Vec<String> = Vec::new();
    let mut lines = bt.lines().map(str::trim).peekable();
    while let Some(l) = lines.next() {
        if !l.contains("arqlet") || l.contains("structure_memory") {
            continue;
        }
        let name = l.split_once(": ").map_or(l, |x| x.1);
        let at = lines
            .peek()
            .filter(|n| n.starts_with("at "))
            .map_or("", |n| n.rsplit('/').next().unwrap_or(""));
        let f = format!("{name} {at}");
        if frames.last() != Some(&f) {
            frames.push(f);
        }
        if frames.len() == 4 {
            break;
        }
    }
    let frames: Vec<&str> = frames.iter().map(String::as_str).collect();
    let key = frames.join(" <- ");
    let mut names = SITE_NAMES.lock().unwrap();
    let id = match names.iter().position(|n| *n == key) {
        Some(i) => i,
        None => {
            names.push(key);
            SITE_LIVE.lock().unwrap().push(0);
            names.len() - 1
        }
    };
    SITE_LIVE.lock().unwrap()[id] += size as i64;
    SITE_OF
        .lock()
        .unwrap()
        .get_or_insert_with(Default::default)
        .insert(p as usize, (id, size));
    IN_HOOK.with(|h| h.set(false));
}
fn site_remove(p: *mut u8) {
    if !SITES_ON.load(Relaxed) {
        return;
    }
    if IN_HOOK.with(|h| h.replace(true)) {
        // an internal allocation of the hook: the table may be locked by this thread, so skip (never registered anyway)
        return;
    }
    let entry = SITE_OF
        .lock()
        .unwrap()
        .as_mut()
        .and_then(|m| m.remove(&(p as usize)));
    if let Some((id, size)) = entry {
        SITE_LIVE.lock().unwrap()[id] -= size as i64;
    }
    IN_HOOK.with(|h| h.set(false));
}
static SNAP_AT: AtomicUsize = AtomicUsize::new(0);
fn snap_if_high(now: usize) {
    if SITES_ON.load(Relaxed)
        && ARMED.load(Relaxed)
        && now > SNAP_AT.load(Relaxed) + (4 << 20)
        && !IN_HOOK.with(|h| h.replace(true))
    {
        SNAP_AT.store(now, Relaxed);
        let live = SITE_LIVE.lock().unwrap().clone();
        *SITE_AT_PEAK.lock().unwrap() = (now, live);
        IN_HOOK.with(|h| h.set(false));
    }
}
std::thread_local! { static IN_HOOK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }
fn note(kind: &str, size: usize, now: usize) {
    if !ARMED.load(Relaxed) {
        return;
    }
    // Every new high of the live heap above `HIGH_FROM`, by steps of 24 MB: where the peak is reached.
    let high = HIGH_FROM.load(Relaxed);
    if now > high
        && now > LAST_HIGH.load(Relaxed) + (24 << 20)
        && !IN_HOOK.with(|h| h.replace(true))
    {
        LAST_HIGH.store(now, Relaxed);
        let bt = std::backtrace::Backtrace::force_capture().to_string();
        let frames: Vec<&str> = bt
            .lines()
            .filter(|l| l.contains("arqlet"))
            .map(str::trim)
            .take(7)
            .collect();
        BIG_LOG
            .lock()
            .unwrap()
            .push(("new-high".to_string(), size, now, frames.join(" <- ")));
        IN_HOOK.with(|h| h.set(false));
    }
    let class = (usize::BITS - size.max(1).leading_zeros()) as usize;
    CLASS_COUNT[class.min(39)].fetch_add(1, Relaxed);
    CLASS_BYTES[class.min(39)].fetch_add(size, Relaxed);
    if size < MID || IN_HOOK.with(|h| h.replace(true)) {
        return;
    }
    let bt = std::backtrace::Backtrace::force_capture().to_string();
    let frames: Vec<&str> = bt
        .lines()
        .filter(|l| l.contains("arqlet") || l.contains("serde_json"))
        .map(str::trim)
        .take(6)
        .collect();
    if size < BIG {
        let key = format!("{kind}: {}", frames.join(" <- "));
        let mut log = MID_LOG.lock().unwrap();
        match log.iter_mut().find(|e| e.0 == key) {
            Some(e) => {
                e.1 += 1;
                e.2 += size;
            }
            None => log.push((key, 1, size)),
        }
    } else {
        BIG_LOG
            .lock()
            .unwrap()
            .push((kind.to_string(), size, now, frames.join(" <- ")));
    }
    IN_HOOK.with(|h| h.set(false));
}
struct Counting;
fn r16(n: usize) -> usize {
    n.div_ceil(16).max(1) * 16
}
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let p = System.alloc(l);
        if !p.is_null() {
            let now = LIVE.fetch_add(l.size(), Relaxed) + l.size();
            LIVE16.fetch_add(r16(l.size()), Relaxed);
            PEAK.fetch_max(now, Relaxed);
            note("alloc", l.size(), now);
            site_add(p, l.size());
            snap_if_high(now);
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        site_remove(p);
        System.dealloc(p, l);
        LIVE.fetch_sub(l.size(), Relaxed);
        LIVE16.fetch_sub(r16(l.size()), Relaxed);
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, size: usize) -> *mut u8 {
        site_remove(p);
        let q = System.realloc(p, l, size);
        if !q.is_null() {
            site_add(q, size);
            LIVE.fetch_add(size, Relaxed);
            LIVE.fetch_sub(l.size(), Relaxed);
            LIVE16.fetch_add(r16(size), Relaxed);
            LIVE16.fetch_sub(r16(l.size()), Relaxed);
            let now = LIVE.load(Relaxed);
            PEAK.fetch_max(now, Relaxed);
            if size > l.size() {
                note("realloc", size, now);
            }
            snap_if_high(now);
        }
        q
    }
}
#[global_allocator]
static ALLOCATOR: Counting = Counting;
fn live() -> i64 {
    LIVE.load(Relaxed) as i64
}
fn live16() -> i64 {
    LIVE16.load(Relaxed) as i64
}

fn rss() -> i64 {
    std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &std::process::id().to_string()])
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .and_then(|t| t.trim().parse::<i64>().ok())
        .unwrap_or(0)
        * 1024
}
/// Gives the allocator's free pages back, so that RSS reads what is held (macOS; elsewhere a no-op).
fn trim() {
    #[cfg(target_os = "macos")]
    {
        extern "C" {
            fn malloc_zone_pressure_relief(zone: *mut std::ffi::c_void, goal: usize) -> usize;
        }
        // SAFETY: a null zone means all zones (`<malloc/malloc.h>`).
        unsafe {
            malloc_zone_pressure_relief(std::ptr::null_mut(), 0);
        }
    }
}
/// The frees of a replaced revision run on a thread of the engine; let them finish before a reading.
fn settle() {
    std::thread::sleep(std::time::Duration::from_millis(600));
    trim();
}
#[cfg(unix)]
fn load() -> f64 {
    extern "C" {
        fn getloadavg(averages: *mut f64, count: i32) -> i32;
    }
    let mut a = [0f64; 3];
    // SAFETY: `a` has room for the 3 averages that are requested (`getloadavg(3)`).
    unsafe { getloadavg(a.as_mut_ptr(), 3) };
    a[0]
}
#[cfg(not(unix))]
fn load() -> f64 {
    0.
}

// ---- the generator ----

struct Rng(u64);
impl Rng {
    fn u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.u64() % n.max(1) as u64) as usize
    }
    fn f64(&mut self) -> f64 {
        (self.u64() >> 11) as f64 / (1u64 << 53) as f64
    }
}
const NODE_KINDS: [&str; 20] = [
    "package",
    "module",
    "namespace",
    "class",
    "interface",
    "function",
    "method",
    "field",
    "table",
    "column",
    "service",
    "endpoint",
    "queue",
    "topic",
    "job",
    "dataset",
    "report",
    "dashboard",
    "config",
    "variable",
];
const SOURCES: [&str; 12] = [
    "github",
    "gitlab-eu",
    "jira",
    "confluence",
    "postgres-prod",
    "kafka",
    "s3",
    "airflow",
    "looker",
    "dbt",
    "terraform",
    "k8s",
];
const ORGS: [&str; 6] = [
    "fabrikam-cloud-works",
    "acme-data-lake",
    "northwind-retail",
    "globex-payments",
    "initech-core",
    "umbrella-labs",
];
const WORDS: [&str; 24] = [
    "payments",
    "gateway",
    "ledger",
    "billing",
    "orders",
    "catalog",
    "inventory",
    "shipping",
    "auth",
    "session",
    "search",
    "recommend",
    "ingest",
    "export",
    "report",
    "scheduler",
    "worker",
    "cache",
    "router",
    "schema",
    "migration",
    "events",
    "audit",
    "metrics",
];
const EDGE_KINDS: [&str; 26] = [
    "calls",
    "reads",
    "writes",
    "imports",
    "depends_on",
    "references",
    "implements",
    "extends",
    "uses",
    "owns",
    "produces",
    "consumes",
    "publishes",
    "subscribes",
    "deploys",
    "configures",
    "tests",
    "documents",
    "derives_from",
    "maps_to",
    "joins",
    "feeds",
    "triggers",
    "monitors",
    "replicates",
    "exposes",
];
fn b36(mut n: usize) -> String {
    let d = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut s = Vec::new();
    loop {
        s.push(d[n % 36]);
        n /= 36;
        if n == 0 {
            break;
        }
    }
    s.reverse();
    String::from_utf8(s).unwrap()
}

#[derive(Serialize)]
struct GraphOut<'a> {
    nodes: &'a [Node],
    edges: &'a [Edge],
}

/// `(nodes, trees, edges, depth cap, id length below which a segment is long)`.
fn shape_of(name: &str) -> (usize, usize, usize, u8, usize) {
    match name {
        "tree40k" => (41_700, 40, 0, 24, 250),
        "graph180k" => (180_000, 3_600, 400_000, 19, 90),
        // #766: ids of a code export (`kind:<16 hex>`, no shared prefix), the shape of a host's graph.
        "short180k" => (180_000, 3_600, 400_000, 19, 90),
        "short1m" => (1_000_000, 20_000, 2_200_000, 19, 90),
        other => panic!("unknown shape {other}"),
    }
}

fn generate(shape: &str, seed: u64) -> (Vec<Node>, Vec<Edge>) {
    let (n, trees, n_edges, max_depth, long_below) = shape_of(shape);
    let short = shape.starts_with("short");
    let mut rng = Rng(seed);
    let mut nodes: Vec<Node> = Vec::with_capacity(n);
    let (mut depth, mut parent, mut source): (Vec<u8>, Vec<usize>, Vec<usize>) =
        (vec![], vec![], vec![]);
    let mut paths: Vec<String> = Vec::with_capacity(n);
    // Tree starts: the first node of each tree, in node order (tree sizes are uneven: sorted random cut points).
    let mut starts: Vec<usize> = (1..trees).map(|_| 1 + rng.below(n - 1)).collect();
    starts.push(0);
    starts.sort_unstable();
    starts.dedup();
    let mut next_start = 0usize;
    let (mut base, mut src) = (0usize, 0usize);
    for i in 0..n {
        if next_start < starts.len() && starts[next_start] == i {
            next_start += 1;
            base = i;
            src = rng.below(SOURCES.len());
        }
        let (p, d, kind) = if i == base {
            (
                usize::MAX,
                0u8,
                ["package", "service", "dataset", "project"][rng.below(4)],
            )
        } else {
            // A recent node of the tree, with a bias to the newest (deep chains, as in a code tree).
            let k = i - base;
            let reach = k.min(1 + rng.below(k).min(64));
            let mut p = i - 1 - rng.below(reach);
            while depth[p] >= max_depth {
                p = parent[p];
            }
            (p, depth[p] + 1, NODE_KINDS[rng.below(NODE_KINDS.len())])
        };
        let word = WORDS[rng.below(WORDS.len())];
        let mut path = if p == usize::MAX {
            format!(
                "{}/{}-{}/{}-{}",
                ORGS[rng.below(ORGS.len())],
                WORDS[rng.below(WORDS.len())],
                b36(i % 4096),
                word,
                b36(i)
            )
        } else {
            let pp = &paths[p];
            if pp.len() + SOURCES[src].len() + kind.len() < long_below {
                format!("{pp}/{word}-{}", b36(i))
            } else {
                format!("{pp}/{}", b36(i))
            }
        };
        while SOURCES[src].len() + kind.len() + 3 + path.len() < 60 {
            path.push('/');
            path.push_str(WORDS[rng.below(WORDS.len())]);
        }
        let id = if short {
            format!("{kind}:{:016x}", rng.u64())
        } else {
            format!("{}::{}:{}", SOURCES[src], kind, path)
        };
        nodes.push(Node {
            apex: Default::default(),
            points: None,
            id,
            kind: kind.to_string(),
            label: String::new(),
            parent_id: (p != usize::MAX).then(|| nodes[p].id.clone()),
            shape: Default::default(),
        });
        depth.push(d);
        parent.push(p);
        source.push(src);
        paths.push(path);
    }
    let mut cum = [0f64; 26];
    let mut acc = 0.;
    for (r, c) in cum.iter_mut().enumerate() {
        acc += 1. / (r as f64 + 1.);
        *c = acc;
    }
    let mut edges: Vec<Edge> = Vec::with_capacity(n_edges);
    for k in 0..n_edges {
        let a = rng.below(n);
        let mut b = if rng.f64() < 0.75 {
            (a + n + rng.below(201) - 100) % n
        } else {
            rng.below(n)
        };
        if b == a {
            b = (a + 1) % n;
        }
        let x = rng.f64() * cum[25];
        let kind = EDGE_KINDS[cum.iter().position(|c| x < *c).unwrap_or(25)];
        edges.push(Edge {
            id: if short {
                format!("call:{:016x}", rng.u64())
            } else {
                format!("{}::edge:{}", SOURCES[source[a]], b36(k))
            },
            kind: kind.to_string(),
            source: nodes[a].id.clone(),
            target: Some(nodes[b].id.clone()),
            weight: None,
        });
    }
    (nodes, edges)
}

fn seed() -> u64 {
    std::env::var("SEED")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(583)
}
fn print(v: Value) {
    println!("{v}");
}
fn env_line(what: &str, file: &str, nodes: usize, edges: usize) {
    print(
        json!({"measure": "environment", "what": what, "file": file, "seed": seed(), "nodes": nodes, "edges": edges,
        "load": load(), "build": if cfg!(debug_assertions) { "debug" } else { "release" }}),
    );
}
/// One line: the live heap above `base` (requested bytes and 16-byte granules), `extra` merged in.
fn gap(step: &str, base: (i64, i64), extra: Value) {
    let mut line = json!({"measure": "step", "step": step, "liveBytes": live() - base.0, "live16Bytes": live16() - base.1});
    for (k, x) in extra.as_object().into_iter().flatten() {
        line[k] = x.clone();
    }
    print(line);
}

/// Count, bytes of text, capacity and 16-byte granules of the strings `it` yields.
fn strs<'a>(it: impl Iterator<Item = &'a String>) -> Value {
    let (mut len, mut cap, mut gran, mut count) = (0usize, 0usize, 0usize, 0usize);
    for s in it {
        len += s.len();
        cap += s.capacity();
        if s.capacity() > 0 {
            gran += r16(s.capacity());
        }
        count += 1;
    }
    json!({"count": count, "textBytes": len, "capacityBytes": cap, "granuleBytes": gran})
}

fn components(file: &str) {
    let text = std::fs::read_to_string(file).unwrap();
    let mut g: Graph = serde_json::from_str(&text).unwrap();
    drop(text);
    // #766: the graph as the parse leaves it (the lists have serde's growth slack), before it is trimmed.
    gap(
        "typed graph as parsed (growth slack of the lists, before shrink_to_fit)",
        (0, 0),
        json!({"nodeListCapacity": g.nodes.capacity(), "nodes": g.nodes.len(), "edgeListCapacity": g.edges.capacity(), "edges": g.edges.len(),
        "elements": g.nodes.len() + g.edges.len()}),
    );
    g.nodes.shrink_to_fit();
    g.edges.shrink_to_fit();
    settle();
    let (n, e) = (g.nodes.len(), g.edges.len());
    env_line("components", file, n, e);
    let lens: Vec<usize> = g.nodes.iter().map(|x| x.id.len()).collect();
    print(
        json!({"measure": "strings", "nodeStructBytes": std::mem::size_of::<Node>(), "edgeStructBytes": std::mem::size_of::<Edge>(),
        "nodeVecCapacityBytes": g.nodes.capacity() * std::mem::size_of::<Node>(), "edgeVecCapacityBytes": g.edges.capacity() * std::mem::size_of::<Edge>(),
        "nodeIds": strs(g.nodes.iter().map(|x| &x.id)),
        "parentIdCopies": strs(g.nodes.iter().filter_map(|x| x.parent_id.as_ref())),
        "nodeKinds": strs(g.nodes.iter().map(|x| &x.kind)),
        "nodeLabels": strs(g.nodes.iter().map(|x| &x.label)),
        "edgeIds": strs(g.edges.iter().map(|x| &x.id)),
        "edgeSourceCopies": strs(g.edges.iter().map(|x| &x.source)),
        "edgeTargetCopies": strs(g.edges.iter().filter_map(|x| x.target.as_ref())),
        "edgeKinds": strs(g.edges.iter().map(|x| &x.kind)),
        "distinctNodeKinds": g.nodes.iter().map(|x| x.kind.as_str()).collect::<std::collections::BTreeSet<_>>().len(),
        "distinctEdgeKinds": g.edges.iter().map(|x| x.kind.as_str()).collect::<std::collections::BTreeSet<_>>().len(),
        "idLength": {"min": lens.iter().min(), "max": lens.iter().max(), "mean": lens.iter().sum::<usize>() as f64 / n as f64}}),
    );
    gap(
        "typed graph, trimmed (what a session holds as its whole graph)",
        (0, 0),
        json!({"estimateBytes": arqlet_runtime::memory::graph(&g), "elements": n + e}),
    );
    let g = std::sync::Arc::new(g);
    let b = (live(), live16());
    let idx = GraphIndex::of_shared(g.clone());
    gap(
        "GraphIndex::of_shared (id table, parents, container flags, edge ends)",
        b,
        json!({"estimateBytes": arqlet_runtime::memory::index(&idx)}),
    );
    drop(idx);
    // The id table alone (hashes and positions, no strings: it reads the ids from the graph).
    let b = (live(), live16());
    let (table, _) = arqlet_model::ids::Table::first(g.nodes.len(), |p| g.nodes[p].id.as_str());
    gap(
        "ids::Table over the node ids (what an id lookup adds to any representation)",
        b,
        json!({"heapBytes": table.heap_bytes()}),
    );
    drop(table);
    let b = (live(), live16());
    let c = arqlet_model::compact::CompactGraph::build(&g.nodes, &g.edges).unwrap();
    gap(
        "CompactGraph::build (the columns alone, no id lookup)",
        b,
        json!({"heapBytes": c.heap_bytes()}),
    );
}

/// The interned columns alone: the typed graph is dropped, so the live heap and RSS are those of the columns.
fn compact_only(file: &str) {
    let rss0 = rss();
    let text = std::fs::read_to_string(file).unwrap();
    let mut g: Graph = serde_json::from_str(&text).unwrap();
    drop(text);
    g.nodes.shrink_to_fit();
    g.edges.shrink_to_fit();
    env_line("compact-only", file, g.nodes.len(), g.edges.len());
    let c = arqlet_model::compact::CompactGraph::build(&g.nodes, &g.edges).unwrap();
    let elements = g.nodes.len() + g.edges.len();
    drop(g);
    settle();
    print(
        json!({"measure": "step", "step": "CompactGraph alone, typed graph dropped", "liveBytes": live(), "live16Bytes": live16(),
        "heapBytes": c.heap_bytes(), "elements": elements, "rssBytes": rss(), "rssDeltaBytes": rss() - rss0,
        "peakLiveBytes": PEAK.load(Relaxed)}),
    );
}

/// Peak resident set of the process so far, in bytes (`ru_maxrss`: bytes on macOS, kilobytes on Linux).
#[cfg(unix)]
fn max_rss() -> i64 {
    #[repr(C)]
    struct Rusage {
        utime: [i64; 2],
        stime: [i64; 2],
        maxrss: i64,
        rest: [i64; 13],
    }
    extern "C" {
        fn getrusage(who: i32, usage: *mut Rusage) -> i32;
    }
    let mut u = Rusage {
        utime: [0; 2],
        stime: [0; 2],
        maxrss: 0,
        rest: [0; 13],
    };
    // SAFETY: `u` is a `struct rusage` of the platform's layout on 64-bit unix (two timevals, 14 longs); `RUSAGE_SELF` is 0.
    unsafe { getrusage(0, &mut u) };
    if cfg!(target_os = "macos") {
        u.maxrss
    } else {
        u.maxrss * 1024
    }
}
/// Not measured outside Unix (Windows has no `getrusage`).
#[cfg(not(unix))]
fn max_rss() -> i64 {
    0
}

/// The session: structure only (deferred layout, no view yet), after the first view, after the read that builds the query index.
/// `LIMIT` (default 1000; `none` for the unbounded import) is the import's `limit`; `STEPS=import` stops after the import;
/// `GRAPH_FORM=flat|compact` is the import's `graphForm` (#605; `compact` refuses the later steps but `STEPS=query`). One line per
/// stage of the import (`measure: stage`: live heap, RSS as the process holds it without any trim, the peak of the live heap and of
/// the RSS), then the readings of the session after the import's transients are gone (the allocator's free pages given back where
/// that exists).
fn session(file: &str) {
    let rss0 = rss();
    // The heap before anything of this run is read: the readings below are the session alone (the text and the request are gone).
    let zero = (live(), live16());
    let stage = |name: &str| {
        print(
            json!({"measure": "stage", "stage": name, "liveBytes": live() - zero.0, "rssBytes": rss(), "rssDeltaBytes": rss() - rss0,
            "peakLiveBytes": PEAK.load(Relaxed), "maxRssBytes": max_rss()}),
        );
    };
    stage("start");
    let text = std::fs::read_to_string(file).unwrap();
    // The counts and an anchor without parsing the graph (a parse would leave its own pages behind and move what is measured).
    let edges = text.matches("\"source\":").count();
    let anchor = text.find("\"source\":\"").map_or(String::new(), |i| {
        let t = &text[i + 10..];
        t[..t.find('"').unwrap_or(0)].to_string()
    });
    let json_bytes = text.len();
    stage("input text read");
    let store = SharedSessionStore::with_limit(None);
    let id = store.open_with(Writes::Copy);
    let limit = std::env::var("LIMIT").unwrap_or_else(|_| "1000".into());
    let mut head = json!({"op": "import", "scene": false, "layout": "defer"});
    if limit != "none" {
        head["limit"] = json!(limit.parse::<usize>().unwrap());
    }
    // #605: `GRAPH_FORM=compact` holds the whole graph as the compact base (it serves `memory` only: use `STEPS=import`).
    if let Ok(form) = std::env::var("GRAPH_FORM") {
        head["graphForm"] = json!(form);
    }
    // #839: `IMPORT_FLAT_PATH=1` adds `"options": {}`, which the streamed import does not take (`import_stream`): the same request on the
    // typed path, for the before of a before-and-after on one build.
    if std::env::var_os("IMPORT_FLAT_PATH").is_some() {
        head["options"] = json!({});
    }
    let mut request = String::with_capacity(text.len() + 256);
    request.push_str(head.to_string().trim_end_matches('}'));
    request.push_str(",\"graph\":");
    request.push_str(&text);
    request.push('}');
    // One copy of the input at its exact size: what a host that hands the engine a string gives it (no `format!` growth).
    drop(text);
    stage("request built, text dropped");
    PEAK.store(live() as usize, Relaxed);
    // #839: `IMPORT_HIGHS=1` logs every new high of the live heap during the import (steps of 24 MB) with its engine frames, and the
    // allocations of 4 MiB or more: where the import's peak is reached.
    let trace = std::env::var_os("IMPORT_HIGHS").is_some();
    if trace {
        HIGH_FROM.store(live() as usize, Relaxed);
        ARMED.store(true, Relaxed);
    }
    let answer = store.run(id, &request);
    ARMED.store(false, Relaxed);
    if trace {
        for (kind, size, now, frames) in BIG_LOG.lock().unwrap().iter() {
            print(
                json!({"measure": "import-high", "kind": kind, "bytes": size, "liveThen": now, "frames": frames}),
            );
        }
    }
    let ok = answer.contains("\"ok\":true");
    stage("import returned (request and answer still held)");
    drop((answer, request));
    stage("request and answer dropped");
    settle();
    stage("after the allocator gave free pages back");
    let first = std::cell::Cell::new(true);
    let report = |step: &str| {
        settle();
        let mem: Value = serde_json::from_str(&store.run(id, "{\"op\":\"memory\"}")).unwrap();
        settle();
        let nodes = mem["nodes"].as_u64().unwrap() as usize;
        if first.replace(false) {
            env_line("session", file, nodes, edges);
        }
        gap(
            step,
            zero,
            json!({"ok": ok, "jsonBytes": json_bytes, "limit": limit, "memoryTotalBytes": mem["total"],
            "memoryParts": mem["parts"], "memoryBreakdown": mem["breakdown"], "memoryNodes": nodes, "edges": edges,
            "elements": nodes + edges, "rssBytes": rss(), "rssDeltaBytes": rss() - rss0, "peakLiveBytes": PEAK.load(Relaxed),
            "maxRssBytes": max_rss()}),
        );
    };
    report("structure only: imported with the first layout deferred, no view opened");
    // #605 PR 6: `STEPS=query` asks the reads a compact session serves (`query`), three times each (the first, then the least of the
    // other two: a kept index shows from the second request on), prints the wall time of each and the `memory` after them.
    if std::env::var("STEPS").is_ok_and(|s| s == "query") {
        let queries = [
            (
                "count",
                json!({"op": "query", "query": "MATCH (n) RETURN count(n) AS n"}),
            ),
            (
                "kind-count",
                json!({"op": "query", "query": "MATCH ()-[e]->() RETURN e.kind AS k, count(*) AS c ORDER BY k LIMIT 5"}),
            ),
            (
                "one-hop",
                json!({"op": "query", "query": "MATCH (a {id: $id})-[e]->(b) RETURN e.kind, b.id LIMIT 20", "params": {"id": anchor}}),
            ),
            (
                "find",
                json!({"op": "find", "query": "member1", "limit": 20}),
            ),
            (
                "neighbourhood",
                json!({"op": "neighbourhood", "nodeId": anchor, "hops": 2}),
            ),
            ("details", json!({"op": "details", "nodeId": anchor})),
        ];
        for (name, q) in queries {
            let text = q.to_string();
            let mut times = Vec::new();
            for _ in 0..3 {
                let t = std::time::Instant::now();
                let a = store.run(id, &text);
                times.push(t.elapsed().as_micros());
                assert!(a.contains("\"ok\":true"), "{name}: {a}");
            }
            print(
                json!({"measure": "query", "name": name, "firstMicros": times[0], "laterMicros": times[1].min(times[2])}),
            );
        }
        report("after the queries");
    }
    if std::env::var("STEPS").map_or(true, |s| s != "import" && s != "query") {
        drop(store.run(id, "{\"op\":\"scene\"}"));
        report("after the first view (scene)");
        let read = json!({"op": "neighbourhood", "nodeId": anchor, "hops": 1}).to_string();
        drop(store.run(id, &read));
        report("after a neighbourhood read (builds the query index)");
    }
    store.close(id);
}

/// The first view of a structure-only session, with the allocator armed: peak live heap during the view, cumulative bytes by size class,
/// the large allocations with their code paths, and RSS before and after.
fn first_view(file: &str) {
    let text = std::fs::read_to_string(file).unwrap();
    let store = SharedSessionStore::with_limit(None);
    let id = store.open_with(Writes::Copy);
    let mut request =
        json!({"op": "import", "limit": 1000, "scene": false, "layout": "defer"}).to_string();
    request.pop();
    request = format!("{request},\"graph\":{text}}}");
    drop(text);
    store.run(id, &request);
    drop(request);
    settle();
    let (live0, rss0) = (live(), rss());
    PEAK.store(live0 as usize, Relaxed);
    HIGH_FROM.store(live0 as usize + (230 << 20), Relaxed);
    SITES_ON.store(std::env::var_os("ARQLET_SITES").is_some(), Relaxed);
    ARMED.store(true, Relaxed);
    let answer = store.run(id, "{\"op\":\"scene\"}");
    ARMED.store(false, Relaxed);
    SITES_ON.store(false, Relaxed);
    let answer_len = answer.len();
    let sites = SITE_AT_PEAK.lock().unwrap().clone();
    let names = SITE_NAMES.lock().unwrap().clone();
    let mut by: Vec<(i64, &String)> = sites.1.iter().copied().zip(names.iter()).collect();
    by.sort_by_key(|e| std::cmp::Reverse(e.0));
    for (bytes, frames) in by.iter().take(25).filter(|e| e.0 != 0) {
        print(
            json!({"measure": "live-at-peak-site", "liveWhenSampled": sites.0, "bytes": bytes, "frames": frames}),
        );
    }
    print(
        json!({"measure": "live-at-peak-sites-total", "bytesInBlocksOver2KiB": by.iter().map(|e| e.0).sum::<i64>(), "liveWhenSampled": sites.0}),
    );
    let (peak, live_in) = (PEAK.load(Relaxed) as i64, live());
    drop(answer);
    let rss_raw = rss();
    settle();
    let classes: Vec<Value> = (0..40)
        .filter(|c| CLASS_COUNT[*c].load(Relaxed) > 0)
        .map(|c| json!({"upToBytes": if c == 0 { 0 } else { (1u64 << c) - 1 }, "count": CLASS_COUNT[c].load(Relaxed), "bytes": CLASS_BYTES[c].load(Relaxed)}))
        .collect();
    let total: usize = (0..40).map(|c| CLASS_BYTES[c].load(Relaxed)).sum();
    print(
        json!({"measure": "first-view", "liveBefore": live0, "peakLiveDuring": peak, "peakAboveBefore": peak - live0, "liveAfterRun": live_in,
        "liveAfterSettle": live(), "cumulativeAllocatedBytes": total, "answerBytes": answer_len, "rssBefore": rss0, "rssAfterRunBeforeTrim": rss_raw,
        "rssAfterTrim": rss(), "sizeClasses": classes}),
    );
    for (kind, size, now, frames) in BIG_LOG.lock().unwrap().iter() {
        print(
            json!({"measure": "big-allocation", "kind": kind, "bytes": size, "liveThen": now, "frames": frames}),
        );
    }
    let mut mid = MID_LOG.lock().unwrap().clone();
    mid.sort_by_key(|e| std::cmp::Reverse(e.2));
    for (frames, count, bytes) in mid.iter().take(12) {
        print(
            json!({"measure": "mid-allocations", "count": count, "bytes": bytes, "frames": frames}),
        );
    }
    store.close(id);
}

/// #838 (`build-requests`): the requests of a build of `file` as lines of JSON text, written to `out`: `begin`, `append`s of `batch` rows
/// (all nodes, then all edges) and a `seal` with `limit` 1000 and the layout deferred; with `batch` 0 the one `import` request of the
/// same graph instead (the baseline). Written by a process of its own so that the run that measures them holds none of it.
fn build_requests(file: &str, out: &str, batch: usize) {
    let g: Graph = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
    let mut text = String::new();
    let mut line = |v: Value| {
        text.push_str(&v.to_string());
        text.push('\n');
    };
    if batch == 0 {
        line(json!({"op": "import", "graph": g, "limit": 1000, "layout": "defer", "scene": false}));
    } else {
        line(json!({"op": "build", "action": "begin"}));
        let mut seq = 0;
        for (key, rows) in [
            ("nodes", serde_json::to_value(&g.nodes).unwrap()),
            ("edges", serde_json::to_value(&g.edges).unwrap()),
        ] {
            for chunk in rows.as_array().unwrap().chunks(batch) {
                line(
                    json!({"op": "build", "action": "append", "buildId": 1, "seq": seq, key: chunk}),
                );
                seq += 1;
            }
        }
        let mut seal = json!({"op": "build", "action": "seal", "buildId": 1, "limit": 1000, "layout": "defer", "scene": false});
        // #971: `SEAL_FORM=compact` seals into the compact columns (the streamed seal); `SEAL_FLAT_PATH=1` adds `"options": {}`, which
        // the streamed seal does not take, so the same seal goes the flat way (the flat graph, then the compact base).
        if let Ok(form) = std::env::var("SEAL_FORM") {
            seal["graphForm"] = json!(form);
        }
        if std::env::var_os("SEAL_FLAT_PATH").is_some() {
            seal["options"] = json!({});
        }
        line(seal);
    }
    std::fs::write(out, text).unwrap();
}

/// #838 (`build-session`): runs the lines of `build-requests` on one `EngineSession`, one line held at a time, and prints the live heap
/// and its peak above the start (deterministic, unlike the RSS of a loaded machine) after the last line and after the allocator gave
/// free pages back, with the engine's `memory` total and a hash of the last answer (the same answer for an import and for a build).
fn build_session(file: &str) {
    use std::io::BufRead;
    let rss0 = rss();
    let zero = (live(), live16());
    let mut s = arqlet_runtime::engine_session::EngineSession::new();
    PEAK.store(live() as usize, Relaxed);
    let (mut lines, mut last) = (0usize, String::new());
    for line in std::io::BufReader::new(std::fs::File::open(file).unwrap()).lines() {
        let line = line.unwrap();
        if line.contains("\"action\":\"seal\"") {
            // What the open buffer holds, and the peak up to here: the seal's transient is the rest.
            print(
                json!({"measure": "stage", "stage": "before the seal", "liveBytes": live() - zero.0,
                "peakLiveBytes": PEAK.load(Relaxed) as i64 - zero.0}),
            );
        }
        last = s.run(&line);
        assert!(
            last.contains("\"ok\":true"),
            "{}",
            &last[..last.len().min(300)]
        );
        lines += 1;
    }
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut answer: Value = serde_json::from_str(&last).unwrap();
    // The build's own counters are not part of the comparison with an import.
    answer.as_object_mut().unwrap().remove("build");
    for b in answer.to_string().bytes() {
        h = (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
    }
    let stage = |name: &str| {
        print(
            json!({"measure": "stage", "stage": name, "liveBytes": live() - zero.0, "peakLiveBytes": PEAK.load(Relaxed) as i64 - zero.0,
            "rssDeltaBytes": rss() - rss0, "maxRssBytes": max_rss()}),
        );
    };
    stage("after the last request");
    drop(last);
    settle();
    stage("answer dropped, free pages given back");
    let mem = s.run(r#"{"op":"memory"}"#);
    let mem: Value = serde_json::from_str(&mem).unwrap();
    print(
        json!({"measure": "result", "file": file, "requests": lines, "answerHash": format!("{h:016x}"), "memoryTotalBytes": mem["total"],
        "nodes": mem["nodes"], "load": load(), "build": if cfg!(debug_assertions) { "debug" } else { "release" }}),
    );
}

/// #600 (ADR 0059): `to-binary GRAPH.json OUT.arqb` writes the graph file (kind 1) of a graph given as JSON.
fn to_binary(file: &str, out: &str) {
    let graph: Graph = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
    let t = std::time::Instant::now();
    let bytes = arqlet_model::binary::encode_graph(&graph).unwrap();
    let encode_ms = t.elapsed().as_secs_f64() * 1e3;
    std::fs::write(out, &bytes).unwrap();
    print(
        json!({"measure": "binary", "path": out, "encodeMs": encode_ms, "bytes": bytes.len(), "nodes": graph.nodes.len(), "edges": graph.edges.len()}),
    );
}

/// #600 (ADR 0059): the live-heap peak of `import` with `bytes: true` on a graph file (`to-binary`), `layout: "defer"`, `limit` `LIMIT`
/// (default 1000). `graphForm` is `compact` (the reader into the columns) unless `IMPORT_FLAT_PATH=1`, which adds `"options": {}`:
/// the same request on the typed path (`decode_graph`, then the flat import, then the compaction). The file's bytes are held by the
/// caller during the call, as a host holds a read file (a mapping would not count).
fn file_import(file: &str) {
    let rss0 = rss();
    let zero = live();
    let bytes = std::fs::read(file).unwrap();
    let limit: usize = std::env::var("LIMIT").map_or(1000, |l| l.parse().unwrap());
    let mut head = json!({"op": "import", "bytes": true, "limit": limit, "scene": false, "layout": "defer", "graphForm": "compact"});
    // #839: `FLAT=1` imports the file into a flat session (no `graphForm`).
    if std::env::var_os("FLAT").is_some() {
        head.as_object_mut().unwrap().remove("graphForm");
    }
    if std::env::var_os("IMPORT_FLAT_PATH").is_some() {
        head["options"] = json!({});
    }
    let head = head.to_string();
    let mut session = arqlet_runtime::engine_session::EngineSession::new();
    let held_input = live() - zero;
    settle();
    PEAK.store(live() as usize, Relaxed);
    let (answer, _) = session.run_framed(&head, &bytes);
    let peak = PEAK.load(Relaxed) as i64;
    let ok = answer.contains("\"ok\":true");
    let hash = answer.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    });
    drop(answer);
    settle();
    let mem: Value = serde_json::from_str(&session.run("{\"op\":\"memory\"}")).unwrap();
    settle();
    print(
        json!({"measure": "file-import", "file": file, "ok": ok, "fileBytes": bytes.len(), "limit": limit,
        "path": if std::env::var_os("IMPORT_FLAT_PATH").is_some() { "typed" } else { "compact reader" },
        "inputHeldBytes": held_input, "peakLiveBytes": peak - zero, "peakAboveInputBytes": peak - zero - held_input,
        "heldAfterBytes": live() - zero - held_input, "memoryTotalBytes": mem["total"], "nodes": mem["nodes"],
        "rssDeltaBytes": rss() - rss0, "maxRssBytes": max_rss(), "answerHash": format!("{hash:016x}"), "load": load(),
        "build": if cfg!(debug_assertions) { "debug" } else { "release" }}),
    );
}

/// #600 (ADR 0059, export half): `export-graph FILE.arqb` imports the graph file into a deferred, bounded session (`compact`, or flat
/// with `FLAT=1`: the form a host had to import again to write a file), then writes the graph file with `export` (`format: "binary"`,
/// `graph: true`). The live-heap peak and the wall time of the export alone, and whether its bytes equal the input file's.
fn export_graph(file: &str) {
    let bytes = std::fs::read(file).unwrap();
    let flat = std::env::var_os("FLAT").is_some();
    let limit: usize = std::env::var("LIMIT").map_or(1000, |l| l.parse().unwrap());
    let mut head =
        json!({"op": "import", "bytes": true, "limit": limit, "scene": false, "layout": "defer"});
    if !flat {
        head["graphForm"] = json!("compact");
    }
    let mut session = arqlet_runtime::engine_session::EngineSession::new();
    let (answer, _) = session.run_framed(&head.to_string(), &bytes);
    assert!(answer.contains("\"ok\":true"), "{answer}");
    drop(answer);
    settle();
    let held = live();
    let rss0 = rss();
    PEAK.store(live() as usize, Relaxed);
    let t = std::time::Instant::now();
    let request = json!({"op": "export", "format": "binary", "graph": true}).to_string();
    let (answer, out) = session.run_framed(&request, &[]);
    let wall = t.elapsed();
    let out = out.unwrap_or_else(|| panic!("no file: {answer}"));
    let peak = PEAK.load(Relaxed) as i64;
    print(
        json!({"measure": "export-graph", "file": file, "form": if flat { "flat" } else { "compact" }, "limit": limit,
        "fileBytes": bytes.len(), "outBytes": out.len(), "equalToInput": out == bytes,
        "heldBeforeBytes": held, "peakLiveBytes": peak, "peakAboveHeldBytes": peak - held, "wallMs": wall.as_secs_f64() * 1e3,
        "rssDeltaBytes": rss() - rss0, "maxRssBytes": max_rss(), "load": load(),
        "build": if cfg!(debug_assertions) { "debug" } else { "release" }}),
    );
}

/// #600 (load into the compact base): `pending-snapshot GRAPH.arqb OUT.arqb` writes the snapshot file (kind 2) of a deferred, bounded
/// import (`LIMIT`, default 1000) whose first layout is pending: what a host stores to resume later.
fn pending_snapshot(file: &str, out: &str) {
    let bytes = std::fs::read(file).unwrap();
    let limit: usize = std::env::var("LIMIT").map_or(1000, |l| l.parse().unwrap());
    let mut session = arqlet_runtime::engine_session::EngineSession::new();
    let a = session.run(r#"{"op":"layoutMode","mode":"onDemand"}"#);
    assert!(a.contains("\"ok\":true"), "{a}");
    let head = json!({"op": "import", "bytes": true, "limit": limit, "scene": false}).to_string();
    let (a, _) = session.run_framed(&head, &bytes);
    assert!(a.contains("\"ok\":true"), "{a}");
    let request = json!({"op": "export", "format": "binary", "layout": "pending"}).to_string();
    let (a, snapshot) = session.run_framed(&request, &[]);
    let snapshot = snapshot.unwrap_or_else(|| panic!("no file: {a}"));
    std::fs::write(out, &snapshot).unwrap();
    print(
        json!({"measure": "pending-snapshot", "path": out, "bytes": snapshot.len(), "limit": limit}),
    );
}

/// #600 (load into the compact base): the live-heap peak of `load` with `bytes: true` on a snapshot file (`pending-snapshot`) with
/// `graphForm: "compact"` (the reader into the columns), or with `LOAD_TYPED=1` the same request on the typed path (`keep: false`:
/// `decode_snapshot`, the flat reopen, then the compaction). The file's bytes are held by the caller, as a host holds a read file.
fn file_load(file: &str) {
    let rss0 = rss();
    let zero = live();
    let bytes = std::fs::read(file).unwrap();
    let mut head = json!({"op": "load", "bytes": true, "scene": false, "graphForm": "compact"});
    let typed = std::env::var_os("LOAD_TYPED").is_some();
    if typed {
        head["keep"] = json!(false);
    }
    let head = head.to_string();
    let mut session = arqlet_runtime::engine_session::EngineSession::new();
    let held_input = live() - zero;
    settle();
    PEAK.store(live() as usize, Relaxed);
    let t = std::time::Instant::now();
    let (answer, _) = session.run_framed(&head, &bytes);
    let wall = t.elapsed();
    let peak = PEAK.load(Relaxed) as i64;
    let ok = answer.contains("\"ok\":true");
    let hash = answer.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    });
    drop(answer);
    settle();
    let mem: Value = serde_json::from_str(&session.run("{\"op\":\"memory\"}")).unwrap();
    settle();
    print(
        json!({"measure": "file-load", "file": file, "ok": ok, "fileBytes": bytes.len(),
        "path": if typed { "typed" } else { "compact reader" }, "graphForm": mem["graphForm"],
        "inputHeldBytes": held_input, "peakLiveBytes": peak - zero, "peakAboveInputBytes": peak - zero - held_input,
        "heldAfterBytes": live() - zero - held_input, "memoryTotalBytes": mem["total"], "nodes": mem["nodes"], "wallMs": wall.as_secs_f64() * 1e3,
        "rssDeltaBytes": rss() - rss0, "maxRssBytes": max_rss(), "answerHash": format!("{hash:016x}"), "load": load(),
        "build": if cfg!(debug_assertions) { "debug" } else { "release" }}),
    );
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let (cmd, x, y) = (a.get(1).map(String::as_str), a.get(2), a.get(3));
    match (cmd, x, y) {
        (Some("build-requests"), Some(f), Some(out)) => build_requests(
            f,
            out,
            a.get(4).map_or(10_000, |n| n.parse().expect("BATCH rows")),
        ),
        (Some("build-session"), Some(f), _) => build_session(f),
        (Some("gen"), Some(shape), Some(path)) => {
            let (nodes, edges) = generate(shape, seed());
            let text = serde_json::to_string(&GraphOut {
                nodes: &nodes,
                edges: &edges,
            })
            .unwrap();
            std::fs::write(path, text).unwrap();
            print(json!({"measure": "generated", "shape": shape, "seed": seed(), "nodes": nodes.len(), "edges": edges.len(), "path": path}));
        }
        (Some("to-binary"), Some(f), Some(out)) => to_binary(f, out),
        (Some("file-import"), Some(f), _) => file_import(f),
        (Some("export-graph"), Some(f), _) => export_graph(f),
        (Some("pending-snapshot"), Some(f), Some(out)) => pending_snapshot(f, out),
        (Some("file-load"), Some(f), _) => file_load(f),
        (Some("components"), Some(f), _) => components(f),
        (Some("compact-only"), Some(f), _) => compact_only(f),
        (Some("session"), Some(f), _) => session(f),
        (Some("first-view"), Some(f), _) => {
            // A big stack: the backtraces of `ARQLET_SITES` are taken deep in the layout's recursion.
            let f = f.clone();
            std::thread::Builder::new()
                .stack_size(1 << 30)
                .spawn(move || first_view(&f))
                .unwrap()
                .join()
                .unwrap()
        }
        _ => eprintln!(
            "usage: structure_memory gen SHAPE PATH | components FILE | compact-only FILE | session FILE (see the top of the file)"
        ),
    }
}
