//! Measurement driver for #583 (memory of a structure-only session): the breakdown by component. Provisional; measures only,
//! changes no behaviour. Results: `benchmarks/results/structure-memory-20261213.md`.
//!
//! ```sh
//! E=target/release/examples/structure_memory
//! $E gen tree40k  target/tmp-x/tree40k.json     # deterministic synthetic graph (SEED, default 583); nothing is committed
//! $E gen graph180k target/tmp-x/graph180k.json
//! $E components target/tmp-x/graph180k.json     # typed graph by part, id index, CompactGraph (one process)
//! $E session target/tmp-x/graph180k.json        # a session: structure only, after the first view, after reads
//! $E compact-only target/tmp-x/graph180k.json   # the interned columns alone (typed graph dropped), live heap and RSS
//! ```
//!
//! Shapes (structure only: ids, kinds, parent, edges with types; no labels, no properties; ids `<source>::<type>:<path>`, 60 to
//! about 300 characters, a child's path is its parent's path plus a segment):
//! `tree40k`: 41,700 nodes in 40 containment trees (depth up to 24, long segments), no edges.
//! `graph180k`: 180,000 nodes in about 3,600 trees, 400,000 edges of 26 types (75 % between nearby nodes, 25 % anywhere).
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
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        System.dealloc(p, l);
        LIVE.fetch_sub(l.size(), Relaxed);
        LIVE16.fetch_sub(r16(l.size()), Relaxed);
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, size: usize) -> *mut u8 {
        let q = System.realloc(p, l, size);
        if !q.is_null() {
            LIVE.fetch_add(size, Relaxed);
            LIVE.fetch_sub(l.size(), Relaxed);
            LIVE16.fetch_add(r16(size), Relaxed);
            LIVE16.fetch_sub(r16(l.size()), Relaxed);
            let now = LIVE.load(Relaxed);
            PEAK.fetch_max(now, Relaxed);
            if size > l.size() {
                note("realloc", size, now);
            }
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
        other => panic!("unknown shape {other}"),
    }
}

fn generate(shape: &str, seed: u64) -> (Vec<Node>, Vec<Edge>) {
    let (n, trees, n_edges, max_depth, long_below) = shape_of(shape);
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
        let id = format!("{}::{}:{}", SOURCES[src], kind, path);
        nodes.push(Node {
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
            id: format!("{}::edge:{}", SOURCES[source[a]], b36(k)),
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

/// The session: structure only (deferred layout, no view yet), after the first view, after the read that builds the query index.
fn session(file: &str) {
    let rss0 = rss();
    // The heap before anything of this run is read: the readings below are the session alone (the text and the request are gone).
    let zero = (live(), live16());
    let text = std::fs::read_to_string(file).unwrap();
    let (counts, anchor) = {
        let g: Graph = serde_json::from_str(&text).unwrap();
        // A node with edges when there are some, for the read that builds the query index.
        let anchor = g.edges.first().map_or_else(
            || g.nodes[g.nodes.len() / 2].id.clone(),
            |e| e.source.clone(),
        );
        ((g.nodes.len(), g.edges.len()), anchor)
    };
    env_line("session", file, counts.0, counts.1);
    let store = SharedSessionStore::with_limit(None);
    let id = store.open_with(Writes::Copy);
    let mut request =
        json!({"op": "import", "limit": 1000, "scene": false, "layout": "defer"}).to_string();
    request.pop();
    request = format!("{request},\"graph\":{text}}}");
    drop(text);
    settle();
    PEAK.store(live() as usize, Relaxed);
    let answer = store.run(id, &request);
    let ok = answer.contains("\"ok\":true");
    drop((answer, request));
    let report = |step: &str| {
        settle();
        let mem: Value = serde_json::from_str(&store.run(id, "{\"op\":\"memory\"}")).unwrap();
        settle();
        gap(
            step,
            zero,
            json!({"ok": ok, "memoryTotalBytes": mem["total"], "memoryParts": mem["parts"], "memoryNodes": mem["nodes"],
            "elements": counts.0 + counts.1, "rssBytes": rss(), "rssDeltaBytes": rss() - rss0, "peakLiveBytes": PEAK.load(Relaxed)}),
        );
    };
    report("structure only: imported with the first layout deferred, no view opened");
    drop(store.run(id, "{\"op\":\"scene\"}"));
    report("after the first view (scene)");
    let read = json!({"op": "neighbourhood", "nodeId": anchor, "hops": 1}).to_string();
    drop(store.run(id, &read));
    report("after a neighbourhood read (builds the query index)");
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
    ARMED.store(true, Relaxed);
    let answer = store.run(id, "{\"op\":\"scene\"}");
    ARMED.store(false, Relaxed);
    let answer_len = answer.len();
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

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let (cmd, x, y) = (a.get(1).map(String::as_str), a.get(2), a.get(3));
    match (cmd, x, y) {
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
        (Some("components"), Some(f), _) => components(f),
        (Some("compact-only"), Some(f), _) => compact_only(f),
        (Some("session"), Some(f), _) => session(f),
        (Some("first-view"), Some(f), _) => first_view(f),
        _ => eprintln!(
            "usage: structure_memory gen SHAPE PATH | components FILE | compact-only FILE | session FILE (see the top of the file)"
        ),
    }
}
