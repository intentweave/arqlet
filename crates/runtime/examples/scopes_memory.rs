//! Measurement driver for #586 (partial-graph operations) and #583 (memory of a structure-only session). Provisional; measures
//! only, changes no behaviour. Results: `benchmarks/results/scopes-memory-20261211.md`.
//!
//! ```sh
//! cargo run --release -p arqlet-runtime --features query --example scopes_memory -- shape            # the generated graph's statistics
//! cargo run --release -p arqlet-runtime --features query --example scopes_memory -- ops [REPS] [PARTS]  # #586, JSON lines (PARTS: host,open,limit,nb,expand,evict,exportload,reads)
//! cargo run --release -p arqlet-runtime --features query --example scopes_memory -- memory            # #583, JSON lines
//! ```
//!
//! `SEED` (default 586) seeds the generator; `SCALE` (default 1.0) scales node and edge counts for quick runs. Nothing is
//! written to disk: the graph is generated at run time.
//!
//! The graph (all names are synthetic; trees of 12 000, 9 500, 3 000, 500 and 60 nodes and many small ones): 176 000 nodes, 385 605 edges of 26 types, 25 000 roots, containment by `parentId`
//! (this model has no containment edges: the 151 000 nodes with a parent are the containment relation, and the 385 605 edges are
//! all other relations), ids `<source>::<type>:<path>` of 60 to 200 characters, a few hubs with one direction and two types.
//!
//! The host of the demand protocol is `referenceBlocks` in two forms: the operation itself (the graph travels in the request, one
//! scan of all edges per demand; it measures what the reference adapter costs) and `Host::block`, an indexed twin that builds
//! the same blocks (checked equal on four demands at the start) and is what the many repetitions use. Block building and engine
//! time are timed separately.
use arqlet_model::{Edge, Node};
use arqlet_runtime::engine_session::EngineSession;
use arqlet_runtime::shared_sessions::{SharedSessionStore, Writes};
use serde::Serialize;
use serde_json::{json, Value};
use std::alloc::{GlobalAlloc, Layout, System};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::Instant;

// ---- counting allocator (this example only; the core has none) ----

static LIVE: AtomicUsize = AtomicUsize::new(0);
/// The same live heap with every block rounded up to the allocator's 16-byte granule (what the platform malloc hands out).
static LIVE16: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
struct Counting;
fn r16(n: usize) -> usize {
    n.div_ceil(16).max(1) * 16
}
fn grew(by: usize, by16: usize) {
    let now = LIVE.fetch_add(by, Relaxed) + by;
    LIVE16.fetch_add(by16, Relaxed);
    PEAK.fetch_max(now, Relaxed);
}
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let p = System.alloc(l);
        if !p.is_null() {
            grew(l.size(), r16(l.size()));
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
            PEAK.fetch_max(LIVE.load(Relaxed), Relaxed);
        }
        q
    }
}
#[global_allocator]
static ALLOCATOR: Counting = Counting;
fn live() -> usize {
    LIVE.load(Relaxed)
}
fn live16() -> usize {
    LIVE16.load(Relaxed)
}

// ---- platform counters (macOS; elsewhere absent) ----

#[cfg(target_os = "macos")]
fn instructions() -> Option<u64> {
    extern "C" {
        fn getpid() -> i32;
        fn proc_pid_rusage(pid: i32, flavor: i32, buffer: *mut u64) -> i32;
    }
    let mut buffer = [0u64; 64];
    // SAFETY: `buffer` is 64 `u64`s, larger than the `rusage_info_v4` struct flavor 4 fills (`<libproc.h>`); `getpid` has no preconditions.
    let ok = unsafe { proc_pid_rusage(getpid(), 4, buffer.as_mut_ptr()) } == 0;
    ok.then(|| buffer[2 + 29])
}
#[cfg(not(target_os = "macos"))]
fn instructions() -> Option<u64> {
    None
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
fn rss() -> usize {
    std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &std::process::id().to_string()])
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .and_then(|t| t.trim().parse::<usize>().ok())
        .unwrap_or(0)
        * 1024
}
/// Gives the allocator's free pages back (as the host layer of `crates/node` does; here the example's own, to read RSS fairly).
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
/// MiB (2^20 bytes), one decimal: every `*MB` field the driver prints is in MiB.
fn mb(n: usize) -> f64 {
    (n as f64 / 1048576.0 * 10.).round() / 10.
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
    /// Approximately standard normal (sum of twelve uniforms): arithmetic only, so the same on every platform.
    fn normal(&mut self) -> f64 {
        (0..12).map(|_| self.f64()).sum::<f64>() - 6.0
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
const WORDS: [&str; 40] = [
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
    "alerts",
    "tenant",
    "profile",
    "notify",
    "render",
    "parser",
    "client",
    "server",
    "config",
    "plugin",
    "store",
    "stream",
    "batch",
    "index",
    "rules",
    "forms",
];
/// 26 edge types, drawn with weights 1/(rank+1) (a few common ones and a long tail).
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
const HUB_KINDS: [&str; 2] = ["depends_on", "references"];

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

struct Synth {
    nodes: Vec<Node>,
    edges: Vec<Edge>,
    depth: Vec<u8>,
    parent: Vec<u32>,
    children: Vec<Vec<u32>>,
    root: Vec<u32>,
    sub_size: Vec<u32>,
    out_e: Vec<Vec<u32>>,
    in_e: Vec<Vec<u32>>,
    index: HashMap<String, u32>,
    hubs: Vec<u32>,
    tree_roots: Vec<u32>,
}

const NONE: u32 = u32::MAX;

fn sample<const N: usize>(rng: &mut Rng, cum: &[f64; N]) -> usize {
    let x = rng.f64() * cum[N - 1];
    cum.iter().position(|c| x < *c).unwrap_or(N - 1)
}

fn generate(seed: u64, scale: f64) -> Synth {
    let mut rng = Rng(seed);
    let s = |n: usize| ((n as f64) * scale).round().max(1.) as usize;
    let total_nodes = s(176_000);
    let total_roots = s(25_000);
    // Tree sizes: singletons, a few very large trees, and a long tail of small ones. A uniform random recursive tree has a mean
    // node depth of about ln(size) and a maximum of about e*ln(size) (capped at 19 below), so most nodes of the large trees lie
    // at depths 3 to 10.
    let mut sizes: Vec<usize> = Vec::new();
    for (count, size) in [(2, 9_500), (1, 12_000), (13, 3_000), (60, 500), (600, 60)] {
        for _ in 0..s(count).max(1) {
            sizes.push(s(size));
        }
    }
    let singles = s(17_000).min(total_roots);
    let tail = total_roots - singles - sizes.len().min(total_roots - singles);
    let used: usize = sizes.iter().sum::<usize>() + singles;
    let rest = total_nodes.saturating_sub(used);
    // The tail: `tail` trees of size >= 1 that share `rest` nodes (geometric spread), adjusted to the exact sum.
    let mut small: Vec<usize> = (0..tail)
        .map(|_| 1 + (rng.f64() * rng.f64() * 12.0) as usize)
        .collect();
    let mut sum: usize = small.iter().sum();
    let mut i = 0;
    while sum != rest && !small.is_empty() {
        let k = i % small.len();
        if sum < rest {
            small[k] += 1;
            sum += 1;
        } else if small[k] > 1 {
            small[k] -= 1;
            sum -= 1;
        }
        i += 7;
        if i > 50_000_000 {
            break;
        }
    }
    sizes.extend(small);
    sizes.extend(std::iter::repeat_n(1, singles));
    // The big trees come first in the node order (their ids are stable for the scope cases), the rest in a shuffled order.
    let big = sizes.iter().filter(|x| **x >= s(500)).count();
    for k in (big + 1..sizes.len()).rev() {
        let j = big + rng.below(k - big + 1);
        sizes.swap(k, j);
    }

    let mut nodes: Vec<Node> = Vec::with_capacity(total_nodes);
    let mut depth: Vec<u8> = Vec::new();
    let mut parent: Vec<u32> = Vec::new();
    let mut root_of: Vec<u32> = Vec::new();
    let mut paths: Vec<String> = Vec::new();
    let mut system: Vec<u8> = Vec::new();
    let mut tree_roots: Vec<u32> = Vec::new();
    let mut counter = 0usize;
    for size in &sizes {
        let base = nodes.len();
        let source = rng.below(SOURCES.len());
        tree_roots.push(base as u32);
        for k in 0..*size {
            counter += 1;
            let at = nodes.len();
            let (p, d) = if k == 0 {
                (NONE, 0u8)
            } else {
                let mut p = base + rng.below(k);
                while depth[p] >= 19 {
                    p = parent[p] as usize;
                }
                (p as u32, depth[p] + 1)
            };
            let kind = if k == 0 {
                ["package", "service", "dataset", "project"][rng.below(4)]
            } else {
                NODE_KINDS[rng.below(NODE_KINDS.len())]
            };
            let word = WORDS[rng.below(WORDS.len())];
            let path = if k == 0 {
                format!(
                    "{}/{}-{}/{}-{}",
                    ORGS[rng.below(ORGS.len())],
                    WORDS[rng.below(WORDS.len())],
                    b36(counter % 4096),
                    word,
                    b36(counter)
                )
            } else {
                let parent_path = &paths[p as usize];
                // Long segments while the id is short, short ones near the 200-character limit.
                let seg = if parent_path.len() + SOURCES[source].len() + kind.len() < 90 {
                    format!("{}-{}", word, b36(counter))
                } else {
                    b36(counter)
                };
                format!("{parent_path}/{seg}")
            };
            let mut path = path;
            while SOURCES[source].len() + kind.len() + 3 + path.len() < 60 {
                path.push('/');
                path.push_str(WORDS[rng.below(WORDS.len())]);
            }
            let id = format!("{}::{}:{}", SOURCES[source], kind, path);
            nodes.push(Node {
                apex: Default::default(),
                points: None,
                id,
                kind: kind.to_string(),
                label: String::new(),
                parent_id: (p != NONE).then(|| nodes[p as usize].id.clone()),
                shape: Default::default(),
            });
            depth.push(d);
            parent.push(p);
            root_of.push(base as u32);
            paths.push(path);
            system.push(source as u8);
            debug_assert_eq!(at + 1, nodes.len());
        }
    }
    drop(paths);
    let n = nodes.len();
    let mut children: Vec<Vec<u32>> = vec![Vec::new(); n];
    for (i, p) in parent.iter().enumerate() {
        if *p != NONE {
            children[*p as usize].push(i as u32);
        }
    }
    let mut sub_size = vec![1u32; n];
    for i in (0..n).rev() {
        if parent[i] != NONE {
            sub_size[parent[i] as usize] += sub_size[i];
        }
    }

    // Hubs: depth-2 nodes of the five largest trees, in-degree only, two edge types.
    let mut hubs: Vec<u32> = Vec::new();
    for r in tree_roots.iter().take(13).take(5) {
        let end = *r as usize + sub_size[*r as usize] as usize;
        let h = (*r as usize..end)
            .find(|i| depth[*i] == 2)
            .unwrap_or(*r as usize);
        hubs.push(h as u32);
    }
    let hub_degree = [2600usize, 1700, 1100, 700, 450];
    let hub_edges: usize = hub_degree.iter().take(hubs.len()).map(|d| s(*d)).sum();

    // Ordinary degrees: lognormal (median 2.2, sigma 1.08) from a table built by multiplication (no libm), locality by jittered
    // stub order (a configuration model: the degrees are exact, the pairing is mostly between nearby nodes of one tree).
    let target_edges = s(396_000);
    let ordinary_edges = target_edges.saturating_sub(hub_edges);
    // A mixture: 97 % of the nodes lognormal with median 2.55 and sigma 0.75, 3 % a tail with median 28 and sigma 0.6.
    let ratio = 1.1f64;
    let build = |median: f64| {
        let mut t = [0f64; 81];
        t[40] = median;
        for j in 41..81 {
            t[j] = t[j - 1] * ratio;
        }
        for j in (0..40).rev() {
            t[j] = t[j + 1] / ratio;
        }
        t
    };
    let (bulk, tail_table) = (build(2.55), build(28.0));
    let mut degree: Vec<usize> = (0..n)
        .map(|_| {
            let (t, per_sigma) = if rng.f64() < 0.03 {
                (&tail_table, 6.3)
            } else {
                (&bulk, 7.87)
            };
            let j = (40.0 + rng.normal() * per_sigma).round().clamp(0.0, 80.0) as usize;
            (t[j] + 0.5) as usize
        })
        .collect();
    for h in &hubs {
        degree[*h as usize] = 0;
    }
    let mut stubs: Vec<(f64, u32)> = Vec::new();
    for (i, d) in degree.iter().enumerate() {
        for _ in 0..(*d).min(400) {
            let key = if rng.f64() < 0.75 {
                i as f64 + (rng.f64() - 0.5) * 200.0
            } else {
                rng.f64() * n as f64
            };
            stubs.push((key, i as u32));
        }
    }
    stubs.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap().then(a.1.cmp(&b.1)));
    let _ = ordinary_edges;
    stubs.truncate(stubs.len() & !1);
    let mut cum = [0f64; 26];
    let mut acc = 0.;
    for (r, c) in cum.iter_mut().enumerate() {
        acc += 1. / (r as f64 + 1.);
        *c = acc;
    }
    let mut edges: Vec<Edge> = Vec::with_capacity(target_edges + 8);
    let push_edge = |edges: &mut Vec<Edge>, a: u32, b: u32, kind: &str| {
        let id = format!(
            "{}::edge:{}",
            SOURCES[system[a as usize] as usize],
            b36(edges.len())
        );
        edges.push(Edge {
            id,
            kind: kind.to_string(),
            source: nodes[a as usize].id.clone(),
            target: Some(nodes[b as usize].id.clone()),
            weight: None,
        });
    };
    for pair in stubs.chunks(2) {
        let (a, b) = if rng.f64() < 0.5 {
            (pair[0].1, pair[1].1)
        } else {
            (pair[1].1, pair[0].1)
        };
        let kind = EDGE_KINDS[sample(&mut rng, &cum)];
        push_edge(&mut edges, a, b, kind);
    }
    for (h, d) in hubs.iter().zip(hub_degree) {
        for k in 0..s(d) {
            let mut a = rng.below(n) as u32;
            if a == *h {
                a = ((a as usize + 1) % n) as u32;
            }
            push_edge(&mut edges, a, *h, HUB_KINDS[k % 2]);
        }
    }
    let mut out_e: Vec<Vec<u32>> = vec![Vec::new(); n];
    let mut in_e: Vec<Vec<u32>> = vec![Vec::new(); n];
    let index: HashMap<String, u32> = nodes
        .iter()
        .enumerate()
        .map(|(i, x)| (x.id.clone(), i as u32))
        .collect();
    for (i, e) in edges.iter().enumerate() {
        out_e[index[&e.source] as usize].push(i as u32);
        in_e[index[e.target.as_ref().unwrap()] as usize].push(i as u32);
    }
    Synth {
        nodes,
        edges,
        depth,
        parent,
        children,
        root: root_of,
        sub_size,
        out_e,
        in_e,
        index,
        hubs,
        tree_roots,
    }
}

fn pctile(sorted: &[f64], q: f64) -> f64 {
    if sorted.is_empty() {
        return 0.;
    }
    sorted[((q * sorted.len() as f64).ceil() as usize).clamp(1, sorted.len()) - 1]
}
fn pct_usize(sorted: &[usize], q: f64) -> usize {
    sorted[((q * sorted.len() as f64).ceil() as usize).clamp(1, sorted.len()) - 1]
}

impl Synth {
    fn degree(&self, i: usize) -> usize {
        self.out_e[i].len() + self.in_e[i].len()
    }
    fn shape(&self) -> Value {
        let n = self.nodes.len();
        let mut hist: BTreeMap<u8, usize> = BTreeMap::new();
        for d in &self.depth {
            *hist.entry(*d).or_default() += 1;
        }
        let mid: usize = hist.range(3..=10).map(|(_, c)| *c).sum();
        let mut deg: Vec<usize> = (0..n).map(|i| self.degree(i)).collect();
        deg.sort_unstable();
        let mut idl: Vec<usize> = self.nodes.iter().map(|x| x.id.len()).collect();
        idl.sort_unstable();
        let mut kinds: BTreeMap<&str, usize> = BTreeMap::new();
        for e in &self.edges {
            *kinds.entry(e.kind.as_str()).or_default() += 1;
        }
        let selfl = self
            .edges
            .iter()
            .filter(|e| e.target.as_deref() == Some(e.source.as_str()))
            .count();
        let mut seen: HashSet<(&str, &str, &str)> = HashSet::new();
        let parallel = self
            .edges
            .iter()
            .filter(|e| {
                !seen.insert((
                    e.source.as_str(),
                    e.target.as_deref().unwrap(),
                    e.kind.as_str(),
                ))
            })
            .count();
        let local = self
            .edges
            .iter()
            .filter(|e| {
                self.root[self.index[&e.source] as usize]
                    == self.root[self.index[e.target.as_ref().unwrap()] as usize]
            })
            .count();
        let roots = self.parent.iter().filter(|p| **p == NONE).count();
        json!({"measure": "shape", "nodes": n, "edges": self.edges.len(), "roots": roots, "withParent": n - roots,
            "edgeKinds": kinds.len(), "edgesPerKind": kinds, "maxDepth": hist.keys().max(),
            "depthHistogram": hist, "shareAtDepth3to10": (mid as f64 / n as f64 * 1000.).round() / 10.,
            "degree": {"p50": pct_usize(&deg, 0.5), "p90": pct_usize(&deg, 0.9), "p99": pct_usize(&deg, 0.99), "max": deg[n - 1],
                       "mean": (self.edges.len() as f64 * 2. / n as f64 * 100.).round() / 100.},
            "hubDegrees": self.hubs.iter().map(|h| self.degree(*h as usize)).collect::<Vec<_>>(),
            "idLength": {"min": idl[0], "p50": pct_usize(&idl, 0.5), "p99": pct_usize(&idl, 0.99), "max": idl[n - 1],
                         "mean": idl.iter().sum::<usize>() as f64 / n as f64},
            "selfLoops": selfl, "parallelEdges": parallel, "edgesInsideOneTree": local,
            "largestTrees": self.tree_roots.iter().take(5).map(|r| self.sub_size[*r as usize]).collect::<Vec<_>>()})
    }
    /// #646: the same indexes for a graph read from a file (`GRAPH_FILE`); edges whose ends are not nodes are left out (as the
    /// import does before selection). Hubs are the three nodes of the highest degree.
    fn from_graph(text: &str) -> Synth {
        #[derive(serde::Deserialize)]
        struct In {
            nodes: Vec<Node>,
            edges: Vec<Edge>,
        }
        let g: In = serde_json::from_str(text).expect("GRAPH_FILE is a graph export");
        let nodes = g.nodes;
        let index: HashMap<String, u32> = nodes
            .iter()
            .enumerate()
            .map(|(i, x)| (x.id.clone(), i as u32))
            .collect();
        let edges: Vec<Edge> = g
            .edges
            .into_iter()
            .filter(|e| {
                index.contains_key(&e.source)
                    && e.target.as_ref().is_some_and(|t| index.contains_key(t))
            })
            .collect();
        let n = nodes.len();
        let parent: Vec<u32> = nodes
            .iter()
            .map(|x| {
                x.parent_id
                    .as_ref()
                    .and_then(|p| index.get(p).copied())
                    .unwrap_or(NONE)
            })
            .collect();
        let mut children: Vec<Vec<u32>> = vec![Vec::new(); n];
        for (i, p) in parent.iter().enumerate() {
            if *p != NONE {
                children[*p as usize].push(i as u32);
            }
        }
        let tree_roots: Vec<u32> = (0..n as u32)
            .filter(|i| parent[*i as usize] == NONE)
            .collect();
        let mut depth = vec![0u8; n];
        let mut root = vec![NONE; n];
        let mut sub_size = vec![1u32; n];
        let mut order: Vec<u32> = Vec::with_capacity(n);
        for r in &tree_roots {
            root[*r as usize] = *r;
            let mut stack = vec![*r];
            while let Some(i) = stack.pop() {
                order.push(i);
                for c in &children[i as usize] {
                    depth[*c as usize] = depth[i as usize].saturating_add(1);
                    root[*c as usize] = *r;
                    stack.push(*c);
                }
            }
        }
        for i in order.iter().rev() {
            if parent[*i as usize] != NONE {
                sub_size[parent[*i as usize] as usize] += sub_size[*i as usize];
            }
        }
        let mut out_e: Vec<Vec<u32>> = vec![Vec::new(); n];
        let mut in_e: Vec<Vec<u32>> = vec![Vec::new(); n];
        for (i, e) in edges.iter().enumerate() {
            out_e[index[&e.source] as usize].push(i as u32);
            in_e[index[e.target.as_ref().unwrap()] as usize].push(i as u32);
        }
        let mut by_degree: Vec<u32> = (0..n as u32).collect();
        by_degree
            .sort_by_key(|i| std::cmp::Reverse(out_e[*i as usize].len() + in_e[*i as usize].len()));
        by_degree.truncate(3);
        Synth {
            nodes,
            edges,
            depth,
            parent,
            children,
            root,
            sub_size,
            out_e,
            in_e,
            index,
            hubs: by_degree,
            tree_roots,
        }
    }
    fn text(&self) -> String {
        serde_json::to_string(&GraphOut {
            nodes: &self.nodes,
            edges: &self.edges,
        })
        .unwrap()
    }

    // ---- the host: `referenceBlocks` semantics over indexes ----

    fn block(&self, ids: &[String], children: bool, revision: &Value) -> Value {
        let mut sorted: Vec<&str> = ids.iter().map(String::as_str).collect();
        sorted.sort_unstable();
        sorted.dedup();
        let present: Vec<(&str, u32)> = sorted
            .iter()
            .filter_map(|i| self.index.get(*i).map(|x| (*i, *x)))
            .collect();
        let missing: Vec<&str> = sorted
            .iter()
            .copied()
            .filter(|i| !self.index.contains_key(*i))
            .collect();
        let mut eidx: Vec<u32> = Vec::new();
        for (_, i) in &present {
            eidx.extend(&self.out_e[*i as usize]);
            eidx.extend(&self.in_e[*i as usize]);
        }
        eidx.sort_unstable();
        eidx.dedup();
        let mut wanted: HashSet<u32> = present.iter().map(|(_, i)| *i).collect();
        for e in &eidx {
            let e = &self.edges[*e as usize];
            wanted.insert(self.index[&e.source]);
            if let Some(t) = &e.target {
                wanted.insert(self.index[t]);
            }
        }
        let mut child_map: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        if children {
            for (id, i) in &present {
                let mut list: Vec<&str> = self.children[*i as usize]
                    .iter()
                    .map(|c| self.nodes[*c as usize].id.as_str())
                    .collect();
                list.sort_unstable();
                for c in &self.children[*i as usize] {
                    wanted.insert(*c);
                }
                child_map.insert(id, list);
            }
        }
        let mut all = wanted.clone();
        for w in &wanted {
            let mut at = self.parent[*w as usize];
            while at != NONE && all.insert(at) {
                at = self.parent[at as usize];
            }
        }
        let mut all: Vec<u32> = all.into_iter().collect();
        all.sort_unstable_by(|a, b| self.nodes[*a as usize].id.cmp(&self.nodes[*b as usize].id));
        let counts: BTreeMap<&str, Value> = present
            .iter()
            .map(|(id, i)| (*id, json!({"out": self.out_e[*i as usize].len(), "in": self.in_e[*i as usize].len()})))
            .collect();
        let mut b = json!({"on": "adjacency", "ids": sorted, "missing": missing, "direction": "both", "revision": revision, "complete": true,
            "nodes": all.iter().map(|i| serde_json::to_value(&self.nodes[*i as usize]).unwrap()).collect::<Vec<_>>(),
            "edges": eidx.iter().map(|i| serde_json::to_value(&self.edges[*i as usize]).unwrap()).collect::<Vec<_>>(),
            "counts": counts});
        if children {
            b["childCounts"] = json!(child_map
                .iter()
                .map(|(k, v)| (*k, v.len()))
                .collect::<BTreeMap<_, _>>());
            b["children"] = json!(child_map);
        }
        b
    }
    fn answer(&self, demands: &Value, revision: &Value) -> Vec<Value> {
        demands
            .as_array()
            .unwrap()
            .iter()
            .map(|d| {
                let ids: Vec<String> = d["ids"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|x| x.as_str().unwrap().to_string())
                    .collect();
                self.block(&ids, d["children"].as_bool() == Some(true), revision)
            })
            .collect()
    }
    fn descendants(&self, root: u32, depth: Option<usize>) -> Vec<u32> {
        let mut all = vec![root];
        let mut frontier = vec![root];
        let mut d = 0;
        while !frontier.is_empty() && depth != Some(d) {
            frontier = frontier
                .iter()
                .flat_map(|i| self.children[*i as usize].iter().copied())
                .collect();
            all.extend(&frontier);
            d += 1;
        }
        all
    }
    fn within(&self, anchors: &[u32], hops: usize) -> Vec<u32> {
        let mut seen: HashSet<u32> = anchors.iter().copied().collect();
        let mut frontier: Vec<u32> = anchors.to_vec();
        for _ in 0..hops {
            let mut next = Vec::new();
            for i in &frontier {
                for e in self.out_e[*i as usize]
                    .iter()
                    .chain(&self.in_e[*i as usize])
                {
                    let e = &self.edges[*e as usize];
                    for end in [
                        self.index[&e.source],
                        self.index[e.target.as_ref().unwrap()],
                    ] {
                        if seen.insert(end) {
                            next.push(end);
                        }
                    }
                }
            }
            frontier = next;
        }
        seen.into_iter().collect()
    }
    fn ids(&self, list: &[u32]) -> Vec<String> {
        list.iter()
            .map(|i| self.nodes[*i as usize].id.clone())
            .collect()
    }
}

// ---- measuring ----

#[derive(Default)]
struct Served {
    answer: Value,
    rounds: u32,
    engine_ms: f64,
    host_ms: f64,
    minstr: f64,
    block_bytes: usize,
    /// #598: the first view after an open without a layout (`{"op":"scene"}`: the layout and the scene), in ms; 0 when not asked.
    view_ms: f64,
}

/// One request through the demand and resume protocol: the engine is asked, each demand is answered by the host (timed on its
/// own), and the request is repeated with all blocks, until it answers. `presend` is the blocks the host sends with the first
/// request (its building time is `presend_ms`).
fn serve(
    s: &mut EngineSession,
    h: &Synth,
    base: &Value,
    presend: Vec<Value>,
    presend_ms: f64,
) -> Served {
    let rev = base.get("revision").cloned().unwrap_or(json!(1));
    let mut out = Served {
        host_ms: presend_ms,
        ..Default::default()
    };
    let mut blocks = presend;
    for round in 0..200u64 {
        let mut req = base.clone();
        req["blocks"] = Value::Array(blocks.clone());
        req["round"] = json!(round);
        let i0 = instructions();
        let t = Instant::now();
        let a = s.run_value(&req);
        out.engine_ms += t.elapsed().as_secs_f64() * 1e3;
        if let (Some(a0), Some(a1)) = (i0, instructions()) {
            out.minstr += (a1 - a0) as f64 / 1e6;
        }
        out.rounds += 1;
        if a["error"] == "demand" {
            let t = Instant::now();
            let new = h.answer(&a["demand"]["blocks"], &rev);
            out.host_ms += t.elapsed().as_secs_f64() * 1e3;
            blocks.extend(new);
            continue;
        }
        out.block_bytes = blocks.iter().map(|b| b.to_string().len()).sum();
        out.answer = a;
        return out;
    }
    panic!("the demand never ended");
}

/// #598: the first view of a session whose layout was left: the layout and the scene, in ms.
fn first_view(s: &mut EngineSession) -> f64 {
    let t = Instant::now();
    let v = s.run_value(&json!({"op": "scene"}));
    let ms = t.elapsed().as_secs_f64() * 1e3;
    assert_eq!(
        v["ok"],
        true,
        "{}",
        v.to_string().chars().take(200).collect::<String>()
    );
    ms
}

/// #598: `LAZY=1` opens the scopes of the expansion cases without layout and expands with `layout: "defer"`; the time of the
/// first view after the expansion is in `viewMs`.
fn lazy() -> bool {
    std::env::var("LAZY").is_ok_and(|v| v == "1")
}

fn serve_expand(s: &mut EngineSession, h: &Synth, mut base: Value) -> Served {
    if lazy() {
        base["layout"] = json!("defer");
        base["scene"] = json!(false);
    }
    let mut r = serve(s, h, &base, Vec::new(), 0.);
    if lazy() && r.answer["ok"] == true {
        r.view_ms = first_view(s);
    }
    r
}

fn stats(v: &[f64]) -> Value {
    let mut s = v.to_vec();
    s.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let r = |x: f64| (x * 10.).round() / 10.;
    json!({"p50": r(pctile(&s, 0.5)), "p95": r(pctile(&s, 0.95)), "min": r(*s.first().unwrap_or(&0.)), "max": r(*s.last().unwrap_or(&0.))})
}

/// Reports the repetitions of one case as a JSON line.
fn report(part: &str, case: &str, mode: &str, runs: &[Served], extra: Value) {
    let engine: Vec<f64> = runs.iter().map(|r| r.engine_ms).collect();
    let host: Vec<f64> = runs.iter().map(|r| r.host_ms).collect();
    let total: Vec<f64> = runs.iter().map(|r| r.engine_ms + r.host_ms).collect();
    let rounds: Vec<f64> = runs.iter().map(|r| r.rounds as f64).collect();
    let instr: Vec<f64> = runs.iter().map(|r| r.minstr).collect();
    let mut line = json!({"part": part, "case": case, "mode": mode, "reps": runs.len(), "engineMs": stats(&engine),
        "hostMs": stats(&host), "totalMs": stats(&total), "rounds": stats(&rounds), "engineMinstr": stats(&instr),
        "blockMB": mb(runs.iter().map(|r| r.block_bytes).max().unwrap_or(0)), "load": (load() * 100.).round() / 100.,
        "viewMs": stats(&runs.iter().map(|r| r.view_ms).collect::<Vec<_>>()),
        "openPlusViewMs": stats(&runs.iter().map(|r| r.engine_ms + r.host_ms + r.view_ms).collect::<Vec<_>>()),
        "allOk": runs.iter().all(|r| r.answer.is_null() || r.answer["ok"] != false),
        "firstError": runs.iter().find(|r| r.answer["ok"] == false).map(|r| r.answer.to_string().chars().take(300).collect::<String>())});
    for (k, v) in extra.as_object().into_iter().flatten() {
        line[k] = v.clone();
    }
    println!("{line}");
}

fn open_request(scope: Value, extra: Value) -> Value {
    let mut r = json!({"op": "openScope", "open": true, "scope": scope, "revision": 1});
    for (k, v) in extra.as_object().into_iter().flatten() {
        r[k] = v.clone();
    }
    r
}

/// Scope facts from an answer of `openScope` (the answer of the session has `scene` and `completeness`).
fn facts(a: &Value, s: &mut EngineSession) -> Value {
    let m = s.run_value(&json!({"op": "memory"}));
    json!({"ok": a["ok"], "error": a["error"], "members": m["nodes"],
        "stubs": a["stubs"].as_array().map(Vec::len), "boundary": a["boundary"].as_array().map(Vec::len),
        "memoryTotalMB": mb(m["total"].as_u64().unwrap_or(0) as usize)})
}

struct Ctx {
    h: Synth,
    reps: usize,
}

fn subtree_cases(h: &Synth) -> Vec<(String, u32, Option<usize>)> {
    // (name, root, depth cap): roots of trees of about 60, 500, 3 000 and 9 500 nodes (and one of 12 000, over the view limit), and inner nodes of the large tree.
    let big = h.tree_roots[0];
    let mut v: Vec<(String, u32, Option<usize>)> = Vec::new();
    let pick = |lo: u32, hi: u32, tree: u32, min_depth: u8| -> Option<u32> {
        let end = tree + h.sub_size[tree as usize];
        (tree..end).find(|i| {
            h.depth[*i as usize] >= min_depth && (lo..=hi).contains(&h.sub_size[*i as usize])
        })
    };
    let root_with = |lo: u32, hi: u32| {
        h.tree_roots
            .iter()
            .copied()
            .find(|r| (lo..=hi).contains(&h.sub_size[*r as usize]))
    };
    if let Some(r) = root_with(55, 65) {
        v.push(("root of 60".into(), r, None));
    }
    if let Some(r) = root_with(450, 550) {
        v.push(("root of 500".into(), r, None));
    }
    if let Some(r) = root_with(2_500, 3_500) {
        v.push(("root of 3000".into(), r, None));
        v.push(("root of 3000, depth 2".into(), r, Some(2)));
    }
    if let Some(i) = pick(250, 800, big, 3) {
        v.push((
            format!(
                "inner depth {} of the 9.5k tree ({} nodes)",
                h.depth[i as usize], h.sub_size[i as usize]
            ),
            i,
            None,
        ));
    }
    if let Some(i) = pick(40, 200, big, 6) {
        v.push((
            format!(
                "inner depth {} of the 9.5k tree ({} nodes)",
                h.depth[i as usize], h.sub_size[i as usize]
            ),
            i,
            None,
        ));
    }
    v.push(("root of 9500".into(), big, None));
    if let Some(r) = root_with(11_000, 13_000) {
        v.push(("root of 12000 (over the 10 000 view limit)".into(), r, None));
    }
    v
}

fn part_open_subtree(c: &Ctx) {
    let h = &c.h;
    for (name, root, depth) in subtree_cases(h) {
        if h.sub_size[root as usize] > 10_000 {
            continue;
        }
        let reps = if h.sub_size[root as usize] > 10_000 {
            c.reps.min(3)
        } else {
            c.reps
        };
        let mut scope = json!({"kind": "subtree", "root": h.nodes[root as usize].id});
        if let Some(d) = depth {
            scope["depth"] = json!(d);
        }
        let levels = h.descendants(root, depth);
        let mut tree_depth = 0;
        for i in &levels {
            tree_depth = tree_depth.max(h.depth[*i as usize] - h.depth[root as usize]);
        }
        for (variant, extra, modes) in VARIANTS {
            let reps = if variant == "layout" {
                reps_for_layout(levels.len(), reps)
            } else {
                reps
            };
            for mode in modes.iter().filter(|m| !m.is_empty()) {
                let mode = *mode;
                let mut runs = Vec::new();
                let mut info = Value::Null;
                for _ in 0..reps {
                    let mut s = EngineSession::new();
                    let base = open_request(scope.clone(), serde_json::from_str(extra).unwrap());
                    let (pre, ms) = if mode == "oneRound" {
                        let t = Instant::now();
                        let b = vec![h.block(&h.ids(&levels), true, &json!(1))];
                        (b, t.elapsed().as_secs_f64() * 1e3)
                    } else {
                        (Vec::new(), 0.)
                    };
                    let mut r = serve(&mut s, h, &base, pre, ms);
                    if info.is_null() {
                        info = facts(&r.answer, &mut s);
                    }
                    // #598: the first view of a scope opened without layout lays it out now.
                    if variant == "structure" && r.answer["ok"] == true {
                        r.view_ms = first_view(&mut s);
                    }
                    runs.push(r);
                }
                report(
                    "open-subtree",
                    &name,
                    mode,
                    &runs,
                    json!({"variant": variant, "subtreeNodes": levels.len(), "levels": tree_depth + 1, "scope": info}),
                );
            }
        }
    }
}

/// `(variant, extra request fields, modes)`: the open without a layout (the structure and the protocol), and the default open.
const VARIANTS: [(&str, &str, [&str; 2]); 2] = [
    (
        "structure",
        "{\"layout\":\"defer\",\"scene\":false}",
        ["perRound", "oneRound"],
    ),
    ("layout", "{}", ["perRound", ""]),
];

/// Fewer repetitions where one takes seconds (the layout of a large scope).
fn reps_for_layout(members: usize, reps: usize) -> usize {
    if members > 8_000 {
        reps.min(3)
    } else if members > 2_000 {
        reps.min(5)
    } else if members > 400 {
        reps.min(10)
    } else {
        reps
    }
}

/// A subtree over the view limit (10 000 members): what `openScope` with `open: true` answers, and when.
fn part_over_limit(c: &Ctx) {
    let h = &c.h;
    for (name, root, depth) in subtree_cases(h) {
        if h.sub_size[root as usize] <= 10_000 {
            continue;
        }
        for (variant, extra) in [
            ("structure", json!({"layout": "defer", "scene": false})),
            ("layout", json!({})),
        ] {
            let mut runs = Vec::new();
            let mut first = Value::Null;
            for _ in 0..c.reps.min(3) {
                let mut s = EngineSession::new();
                let scope = json!({"kind": "subtree", "root": h.nodes[root as usize].id});
                let _ = depth;
                let r = serve(
                    &mut s,
                    h,
                    &open_request(scope, extra.clone()),
                    Vec::new(),
                    0.,
                );
                if first.is_null() {
                    first = json!({"ok": r.answer["ok"], "error": r.answer["error"].clone(), "message": r.answer["message"].clone()});
                }
                runs.push(r);
            }
            report(
                "open-subtree",
                &name,
                "perRound",
                &runs,
                json!({"variant": variant, "subtreeNodes": h.sub_size[root as usize], "answer": first}),
            );
        }
    }
}

fn part_open_neighbourhood(c: &Ctx) {
    let h = &c.h;
    let n = h.nodes.len();
    let mut rng = Rng(77);
    // Ordinary anchors: nodes of degree 3 to 6 (distinct per repetition, so the spread is over nodes).
    let mut ordinary: Vec<u32> = Vec::new();
    while ordinary.len() < c.reps {
        let i = rng.below(n);
        if (3..=6).contains(&h.degree(i)) && !h.hubs.contains(&(i as u32)) {
            ordinary.push(i as u32);
        }
    }
    let hub_anchor = h.hubs[0];
    for hops in 1..=3usize {
        let scope = |a: u32| json!({"kind": "neighbourhood", "anchors": [h.nodes[a as usize].id], "hops": hops});
        for (label, anchors) in [
            ("ordinary node", ordinary.clone()),
            ("hub (degree max)", vec![hub_anchor]),
        ] {
            let size = h.within(&anchors[..1], hops).len();
            if size > 40_000 {
                println!(
                    "{}",
                    json!({"part": "open-neighbourhood", "case": format!("{label}, {hops} hops"), "skipped": format!("{size} members: not run")})
                );
                continue;
            }
            for (variant, vextra, modes) in VARIANTS {
                let reps = if variant == "layout" {
                    reps_for_layout(size, c.reps)
                } else {
                    c.reps
                };
                for mode in modes.iter().filter(|m| !m.is_empty()) {
                    let mode = *mode;
                    let mut runs = Vec::new();
                    let mut info = Value::Null;
                    let mut member_counts = Vec::new();
                    for k in 0..reps {
                        let a = anchors[k % anchors.len()];
                        let mut s = EngineSession::new();
                        let mut extra: Value = serde_json::from_str(vextra).unwrap();
                        extra["maxDemand"] = json!(1_000_000);
                        let base = open_request(scope(a), extra);
                        let (pre, ms) = if mode == "oneRound" {
                            let t = Instant::now();
                            let ids = h.ids(&h.within(&[a], hops));
                            let b = vec![h.block(&ids, false, &json!(1))];
                            (b, t.elapsed().as_secs_f64() * 1e3)
                        } else {
                            (Vec::new(), 0.)
                        };
                        let mut r = serve(&mut s, h, &base, pre, ms);
                        let f = facts(&r.answer, &mut s);
                        if variant == "structure" && r.answer["ok"] == true {
                            r.view_ms = first_view(&mut s);
                        }
                        member_counts.push(f["members"].as_u64().unwrap_or(0) as usize);
                        if info.is_null() {
                            info = f;
                        }
                        runs.push(r);
                    }
                    member_counts.sort_unstable();
                    report(
                        "open-neighbourhood",
                        &format!("{label}, {hops} hops"),
                        mode,
                        &runs,
                        json!({"variant": variant, "members": {"p50": pct_usize(&member_counts, 0.5), "p95": pct_usize(&member_counts, 0.95), "max": member_counts[member_counts.len() - 1]}, "scope": info}),
                    );
                }
            }
        }
    }
}

/// A session on a neighbourhood or subtree scope, opened (untimed) through the protocol.
fn opened(h: &Synth, scope: Value, extra: Value) -> EngineSession {
    let mut s = EngineSession::new();
    let mut extra = extra;
    if lazy() {
        extra["layout"] = json!("defer");
        extra["scene"] = json!(false);
    }
    // ADR 0043 step 6d: `AUTOPAGE=1` opens the sessions with `autoPage: true` (above 500, page 250); the unpaged hub expansion is then paged.
    if std::env::var("AUTOPAGE").is_ok_and(|v| v == "1") {
        extra["autoPage"] = json!(true);
    }
    let r = serve(&mut s, h, &open_request(scope, extra), Vec::new(), 0.);
    assert_eq!(
        r.answer["ok"],
        true,
        "{}",
        r.answer.to_string().chars().take(300).collect::<String>()
    );
    s
}

fn part_expand(c: &Ctx) {
    let h = &c.h;
    let mut rng = Rng(91);
    let n = h.nodes.len();
    // (a) neighbourhood around an ordinary node (1 hop), expand at one boundary stub: hops 0 and hops 1.
    for (hops, name) in [
        (0usize, "ordinary stub, 0 hops (the stub becomes a member)"),
        (1, "ordinary stub, 1 hop"),
    ] {
        let mut runs = Vec::new();
        let mut added = Vec::new();
        while runs.len() < c.reps {
            let a = rng.below(n);
            if !(3..=6).contains(&h.degree(a)) {
                continue;
            }
            let scope = json!({"kind": "neighbourhood", "anchors": [h.nodes[a].id], "hops": 1});
            let mut s = opened(h, scope, json!({}));
            let stubs =
                s.run_value(&json!({"op": "export"}))["snapshot"]["partial"]["stubs"].clone();
            let stub = stubs.as_array().and_then(|l| {
                l.iter()
                    .find(|x| {
                        x["reasons"]
                            .as_array()
                            .is_some_and(|r| r.iter().any(|y| y == "boundary"))
                    })
                    .cloned()
            });
            let Some(stub) = stub else { continue };
            let base =
                json!({"op": "expandScope", "at": [stub["id"]], "hops": hops, "revision": 1});
            let r = serve_expand(&mut s, h, base);
            added.push(r.answer["added"]["nodes"].as_u64().unwrap_or(0) as usize);
            runs.push(r);
        }
        added.sort_unstable();
        report(
            "expand",
            name,
            "perRound",
            &runs,
            json!({"addedNodes": {"p50": pct_usize(&added, 0.5), "max": added[added.len() - 1]}}),
        );
    }
    // (b) at a hub: the scope is the node alone (0 hops) of a node that has an edge to the hub, so the hub is a stub.
    for (k, hub) in h.hubs.iter().take(3).enumerate() {
        let hub_degree = h.degree(*hub as usize);
        for hops in [0usize, 1] {
            if hops == 1 && k > 0 {
                continue;
            }
            let mut runs = Vec::new();
            let mut added = Vec::new();
            let reps = if hops == 1 {
                c.reps.min(5)
            } else {
                c.reps.min(10)
            };
            for r in 0..reps {
                let e = h.in_e[*hub as usize][(r * 97) % h.in_e[*hub as usize].len()];
                let leaf = h.index[&h.edges[e as usize].source];
                let scope = json!({"kind": "neighbourhood", "anchors": [h.nodes[leaf as usize].id], "hops": 0});
                let mut s = opened(h, scope, json!({}));
                let base = json!({"op": "expandScope", "at": [h.nodes[*hub as usize].id], "hops": hops, "revision": 1, "maxDemand": 1_000_000});
                let run = serve_expand(&mut s, h, base);
                if run.answer["ok"] != true {
                    println!(
                        "{}",
                        json!({"part": "expand", "case": "hub", "refused": run.answer})
                    );
                    continue;
                }
                added.push(run.answer["added"]["nodes"].as_u64().unwrap_or(0) as usize);
                runs.push(run);
            }
            if runs.is_empty() {
                continue;
            }
            added.sort_unstable();
            report(
                "expand",
                &format!("hub #{} (degree {}), {} hops", k + 1, hub_degree, hops),
                "perRound",
                &runs,
                json!({"addedNodes": {"p50": pct_usize(&added, 0.5), "max": added[added.len() - 1]}}),
            );
        }
    }
    // (b2) #584: the first page of the hub's neighbours (`limit`), and the refusal of the step over a cap (`maxNew`, with its size).
    if let Some(hub) = h.hubs.first() {
        let hub_degree = h.degree(*hub as usize);
        for (limit, name) in [(250usize, "page of 250"), (500, "page of 500")] {
            let mut runs = Vec::new();
            let mut added = Vec::new();
            for r in 0..c.reps.min(5) {
                let e = h.in_e[*hub as usize][(r * 97) % h.in_e[*hub as usize].len()];
                let leaf = h.index[&h.edges[e as usize].source];
                let scope = json!({"kind": "neighbourhood", "anchors": [h.nodes[leaf as usize].id], "hops": 0});
                let mut s = opened(h, scope, json!({}));
                let base = json!({"op": "expandScope", "at": [h.nodes[*hub as usize].id], "hops": 1, "limit": limit, "revision": 1, "maxDemand": 1_000_000});
                let run = serve(&mut s, h, &base, Vec::new(), 0.);
                if run.answer["ok"] != true {
                    println!(
                        "{}",
                        json!({"part": "expand", "case": "hub page", "refused": run.answer})
                    );
                    continue;
                }
                added.push(run.answer["added"]["nodes"].as_u64().unwrap_or(0) as usize);
                runs.push(run);
            }
            if runs.is_empty() {
                continue;
            }
            added.sort_unstable();
            report(
                "expand",
                &format!("hub #1 (degree {hub_degree}), 1 hop, first {name}"),
                "perRound",
                &runs,
                json!({"addedNodes": {"p50": pct_usize(&added, 0.5), "max": added[added.len() - 1]}}),
            );
        }
        let mut runs = Vec::new();
        for r in 0..c.reps.min(5) {
            let e = h.in_e[*hub as usize][(r * 97) % h.in_e[*hub as usize].len()];
            let leaf = h.index[&h.edges[e as usize].source];
            let scope =
                json!({"kind": "neighbourhood", "anchors": [h.nodes[leaf as usize].id], "hops": 0});
            let mut s = opened(h, scope, json!({}));
            let base = json!({"op": "expandScope", "at": [h.nodes[*hub as usize].id], "hops": 1, "maxNew": 500, "revision": 1, "maxDemand": 1_000_000});
            let mut run = serve(&mut s, h, &base, Vec::new(), 0.);
            // The refusal is the answer measured (it is what the host gets instead of 2,581 members).
            run.answer =
                json!({"ok": true, "refusedAs": run.answer["error"], "size": run.answer["size"]});
            runs.push(run);
        }
        let first = runs[0].answer.clone();
        report(
            "expand",
            &format!("hub #1 (degree {hub_degree}), 1 hop, maxNew 500 (refused with its size)"),
            "perRound",
            &runs,
            json!({"answer": first}),
        );
    }
    // (c) a subtree cut by its depth: expand at one child stub by one level, and at all of them by one level.
    let r3000 = h
        .tree_roots
        .iter()
        .copied()
        .find(|r| (2_500..=3_500).contains(&h.sub_size[*r as usize]));
    if let Some(root) = r3000 {
        for (all, name) in [
            (false, "subtree stub, 1 level"),
            (true, "subtree: all child stubs, 1 level"),
        ] {
            let mut runs = Vec::new();
            let mut added = Vec::new();
            for r in 0..c.reps {
                let scope =
                    json!({"kind": "subtree", "root": h.nodes[root as usize].id, "depth": 2});
                let mut s = opened(h, scope, json!({}));
                let stubs =
                    s.run_value(&json!({"op": "export"}))["snapshot"]["partial"]["stubs"].clone();
                let child: Vec<Value> = stubs
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|x| {
                        x["reasons"]
                            .as_array()
                            .is_some_and(|l| l.iter().any(|y| y == "child"))
                    })
                    .map(|x| x["id"].clone())
                    .collect();
                if child.is_empty() {
                    continue;
                }
                let mut base = json!({"op": "expandScope", "depth": 1, "revision": 1});
                if !all {
                    base["at"] = json!([child[(r * 31) % child.len()]]);
                }
                let run = serve_expand(&mut s, h, base);
                added.push(run.answer["added"]["nodes"].as_u64().unwrap_or(0) as usize);
                runs.push(run);
            }
            added.sort_unstable();
            report(
                "expand",
                name,
                "perRound",
                &runs,
                json!({"addedNodes": {"p50": pct_usize(&added, 0.5), "max": added[added.len() - 1]}}),
            );
        }
    }
}

fn part_evict(c: &Ctx) {
    let h = &c.h;
    for (size_name, lo, hi) in [("3000", 2_500u32, 3_500u32), ("9500", 9_000, 10_000)] {
        let Some(root) = h
            .tree_roots
            .iter()
            .copied()
            .find(|r| (lo..=hi).contains(&h.sub_size[*r as usize]))
        else {
            continue;
        };
        let reps = if hi > 5000 {
            c.reps.min(5)
        } else {
            c.reps.min(10)
        };
        // evictScope with keep []: the declared scope is the root's subtree to depth 1; expand to the whole tree, then evict all but it.
        let mut runs = Vec::new();
        let mut sizes = Vec::new();
        for _ in 0..reps {
            let scope = json!({"kind": "subtree", "root": h.nodes[root as usize].id, "depth": 1});
            let mut s = opened(h, scope, json!({}));
            let grown = serve(
                &mut s,
                h,
                &json!({"op": "expandScope", "depth": 40, "revision": 1, "maxDemand": 1_000_000}),
                Vec::new(),
                0.,
            );
            assert_eq!(
                grown.answer["ok"],
                true,
                "{}",
                grown
                    .answer
                    .to_string()
                    .chars()
                    .take(300)
                    .collect::<String>()
            );
            sizes.push(grown.answer["added"]["nodes"].as_u64().unwrap_or(0) as usize);
            let t = Instant::now();
            let i0 = instructions();
            let a = s.run_value(&json!({"op": "evictScope", "keep": []}));
            let ms = t.elapsed().as_secs_f64() * 1e3;
            assert_eq!(
                a["ok"],
                true,
                "{}",
                a.to_string().chars().take(300).collect::<String>()
            );
            runs.push(Served {
                engine_ms: ms,
                rounds: 1,
                minstr: match (i0, instructions()) {
                    (Some(x), Some(y)) => (y - x) as f64 / 1e6,
                    _ => 0.,
                },
                answer: json!({"ok": true, "evicted": a["evicted"].as_array().map_or(0, Vec::len)}),
                ..Default::default()
            });
        }
        report(
            "evict",
            &format!("evictScope keep [] after growing a {size_name}-node tree"),
            "single",
            &runs,
            json!({"grewBy": sizes[0], "lastAnswer": runs[0].answer}),
        );
        // The same under a budget: the root alone is declared, the budget is 400 members. Child stubs are expanded one after the
        // other (2 levels each) until an expansion has to make room; that expansion (the first that evicts) is the one measured.
        let mut runs = Vec::new();
        let mut ev = Vec::new();
        let mut tried = Vec::new();
        for r in 0..reps {
            let scope = json!({"kind": "subtree", "root": h.nodes[root as usize].id, "depth": 0});
            let mut s = opened(h, scope, json!({"budget": {"nodes": 400}}));
            let mut steps = 0;
            loop {
                steps += 1;
                if steps > 400 {
                    break;
                }
                let stubs =
                    s.run_value(&json!({"op": "export"}))["snapshot"]["partial"]["stubs"].clone();
                let child: Vec<Value> = stubs
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|x| {
                        x["reasons"]
                            .as_array()
                            .is_some_and(|l| l.iter().any(|y| y == "child"))
                    })
                    .map(|x| x["id"].clone())
                    .collect();
                if child.is_empty() {
                    break;
                }
                let base = json!({"op": "expandScope", "at": [child[(r * 13 + steps * 7) % child.len()]], "depth": 2, "revision": 1, "maxDemand": 1_000_000});
                let run = serve(&mut s, h, &base, Vec::new(), 0.);
                if run.answer["ok"] != true {
                    println!(
                        "{}",
                        json!({"part": "evict", "case": "budget expansion refused", "answer": run.answer.to_string().chars().take(300).collect::<String>()})
                    );
                    break;
                }
                let n = run.answer["evicted"].as_array().map_or(0, Vec::len);
                if n > 0 {
                    ev.push(n);
                    tried.push(steps);
                    runs.push(run);
                    break;
                }
            }
        }
        if !runs.is_empty() {
            report(
                "evict",
                &format!("expandScope under budget {{nodes: 400}} on the {size_name}-node tree (the first expansion that evicts)"),
                "perRound",
                &runs,
                json!({"evictedNodes": ev, "expansionsBefore": tried}),
            );
        }
    }
}

fn part_export_load(c: &Ctx) {
    let h = &c.h;
    for (name, lo, hi) in [
        ("500", 450u32, 550u32),
        ("3000", 2_500, 3_500),
        ("9500", 9_000, 10_000),
    ] {
        let Some(root) = h
            .tree_roots
            .iter()
            .copied()
            .find(|r| (lo..=hi).contains(&h.sub_size[*r as usize]))
        else {
            continue;
        };
        let scope = json!({"kind": "subtree", "root": h.nodes[root as usize].id});
        let mut s = opened(h, scope, json!({}));
        let (mut ex, mut ser, mut de, mut ld, mut ld_text) =
            (vec![], vec![], vec![], vec![], vec![]);
        // ADR 0046 stage 1: the same session as a snapshot file (`export` and `load` through the framed call).
        let (mut ex_bin, mut ld_bin) = (vec![], vec![]);
        let (mut bytes, mut file_bytes) = (0, 0);
        for _ in 0..c.reps.min(8) {
            let t = Instant::now();
            let e = s.run_value(&json!({"op": "export"}));
            ex.push(t.elapsed().as_secs_f64() * 1e3);
            let t = Instant::now();
            let text = e.to_string();
            ser.push(t.elapsed().as_secs_f64() * 1e3);
            bytes = text.len();
            let t = Instant::now();
            let back: Value = serde_json::from_str(&text).unwrap();
            de.push(t.elapsed().as_secs_f64() * 1e3);
            let req = json!({"op": "load", "snapshot": back["snapshot"]});
            let mut s2 = EngineSession::new();
            let t = Instant::now();
            let a = s2.run_value(&req);
            ld.push(t.elapsed().as_secs_f64() * 1e3);
            assert_eq!(
                a["ok"],
                true,
                "{}",
                a.to_string().chars().take(300).collect::<String>()
            );
            let text_req = req.to_string();
            let mut s3 = EngineSession::new();
            let t = Instant::now();
            let a = s3.run(&text_req);
            ld_text.push(t.elapsed().as_secs_f64() * 1e3);
            assert!(a.contains("\"ok\":true"));
            let t = Instant::now();
            let (a, file) = s.run_framed("{\"op\":\"export\",\"format\":\"binary\"}", &[]);
            ex_bin.push(t.elapsed().as_secs_f64() * 1e3);
            assert!(a.contains("\"ok\":true"));
            let file = file.expect("the file");
            file_bytes = file.len();
            let mut s4 = EngineSession::new();
            let t = Instant::now();
            let (a, _) = s4.run_framed("{\"op\":\"load\",\"bytes\":true}", &file);
            ld_bin.push(t.elapsed().as_secs_f64() * 1e3);
            assert!(a.contains("\"ok\":true"), "{a}");
        }
        println!(
            "{}",
            json!({"part": "export-load", "case": format!("scope session of {name}-node subtree"), "exportJsonKB": bytes / 1024,
                "exportBinaryKB": file_bytes / 1024, "exportBinaryMs": stats(&ex_bin), "loadBinaryMs": stats(&ld_bin),
                "exportMs": stats(&ex), "toStringMs": stats(&ser), "parseMs": stats(&de), "loadFromValueMs": stats(&ld), "loadFromTextMs": stats(&ld_text), "load": load()})
        );
    }
}

fn part_reads(c: &Ctx) {
    let h = &c.h;
    let Some(root) = h
        .tree_roots
        .iter()
        .copied()
        .find(|r| (2_500..=3_500).contains(&h.sub_size[*r as usize]))
    else {
        return;
    };
    let scope = json!({"kind": "subtree", "root": h.nodes[root as usize].id});
    let mut s = opened(h, scope, json!({}));
    let members = h.descendants(root, None);
    let mut rng = Rng(5);
    let run = |name: &str, f: &mut dyn FnMut(usize) -> Value| {
        let mut runs = Vec::new();
        let mut ok = true;
        for k in 0..c.reps.max(20) {
            let t = Instant::now();
            let a = f(k);
            let ms = t.elapsed().as_secs_f64() * 1e3;
            ok &= a["ok"] == true;
            runs.push(Served {
                engine_ms: ms,
                rounds: 1,
                answer: Value::Null,
                ..Default::default()
            });
        }
        report(
            "reads",
            name,
            "single",
            &runs,
            json!({"allOk": ok, "scopeMembers": members.len()}),
        );
    };
    run("scene", &mut |_| {
        let a = s.run_value(&json!({"op": "scene"}));
        json!({"ok": a["ok"]})
    });
    let picks: Vec<u32> = (0..64).map(|_| members[rng.below(members.len())]).collect();
    let frag = |i: u32| {
        let id = &h.nodes[i as usize].id;
        id[id.len().saturating_sub(12)..].to_string()
    };
    run("find (id fragment, limit 20)", &mut |k| {
        let a = s.run_value(&json!({"op": "find", "query": frag(picks[k % 64])}));
        json!({"ok": a["ok"]})
    });
    run("neighbourhood (2 hops)", &mut |k| {
        let a = s.run_value(&json!({"op": "neighbourhood", "nodeId": h.nodes[picks[k % 64] as usize].id, "hops": 2}));
        json!({"ok": a["ok"]})
    });
    run("details (node)", &mut |k| {
        let a =
            s.run_value(&json!({"op": "details", "nodeId": h.nodes[picks[k % 64] as usize].id}));
        json!({"ok": a["ok"]})
    });
    #[cfg(feature = "query")]
    {
        run(
            "query: MATCH (a)-[r:calls]->(b) RETURN count(r)",
            &mut |_| {
                let a = s.run_value(&json!({"op": "query", "query": "MATCH (a)-[r:calls]->(b) RETURN count(r) AS n"}));
                json!({"ok": a["ok"], "n": a["rows"]})
            },
        );
        run(
            "query: one node and its neighbours (id equality)",
            &mut |k| {
                let id = h.nodes[picks[k % 64] as usize].id.replace('\'', "");
                let a = s.run_value(&json!({"op": "query", "query": format!("MATCH (a {{id: '{id}'}})-[r]-(b) RETURN b.id, type(r) LIMIT 50")}));
                json!({"ok": a["ok"]})
            },
        );
    }
}

/// The `neighbourhood` read at 1 to 3 hops on a scope session (a subtree of about 3,000 members, and a neighbourhood scope of 2 hops
/// around an ordinary node of degree 3 to 6): a traversal without demand, which reads only what the session holds. The traversal with
/// demand (#612) is `part_traverse_query`.
fn part_traverse(c: &Ctx) {
    let h = &c.h;
    let Some(root) = h
        .tree_roots
        .iter()
        .copied()
        .find(|r| (2_500..=3_500).contains(&h.sub_size[*r as usize]))
    else {
        return;
    };
    let members = h.descendants(root, None);
    let mut rng = Rng(9);
    let mut anchor = 0usize;
    let mut tries = 0;
    while !(3..=6).contains(&h.degree(anchor)) || h.hubs.contains(&(anchor as u32)) {
        anchor = rng.below(h.nodes.len());
        tries += 1;
        assert!(tries < 1_000_000, "no node of degree 3 to 6");
    }
    let cases = [
        (
            "subtree 3000",
            json!({"kind": "subtree", "root": h.nodes[root as usize].id}),
            members.clone(),
        ),
        (
            "neighbourhood 2 hops",
            json!({"kind": "neighbourhood", "anchors": [h.nodes[anchor].id], "hops": 2}),
            h.within(&[anchor as u32], 2),
        ),
    ];
    for (name, scope, mem) in cases {
        let mut s = opened(h, scope, json!({}));
        let picks: Vec<u32> = (0..64).map(|_| mem[rng.below(mem.len())]).collect();
        for hops in 1..=3u32 {
            let mut runs = Vec::new();
            for k in 0..c.reps.max(20) {
                let t = Instant::now();
                let i0 = instructions();
                let a = s.run_value(&json!({"op": "neighbourhood", "nodeId": h.nodes[picks[k % 64] as usize].id, "hops": hops}));
                let ms = t.elapsed().as_secs_f64() * 1e3;
                let mi = match (i0, instructions()) {
                    (Some(a0), Some(a1)) => a1.saturating_sub(a0) as f64 / 1e6,
                    _ => 0.,
                };
                runs.push(Served {
                    engine_ms: ms,
                    minstr: mi,
                    rounds: 1,
                    answer: json!({"ok": a["ok"]}),
                    ..Default::default()
                });
            }
            report(
                "traverse",
                &format!("neighbourhood op, {hops} hops on {name}"),
                "single",
                &runs,
                json!({"scopeMembers": mem.len()}),
            );
        }
    }
}

/// The traversal of #586 with the demand of #612 (ADR 0044, stage 8a): a Cypher query on a scope session that demands the adjacency
/// of the stubs it reads; the host (the indexed twin) answers, the query repeats with all blocks. Engine time (all rounds), host
/// time and rounds are separate. Queries that the executor refuses are reported with their error.
#[cfg(feature = "query")]
fn part_traverse_query(c: &Ctx) {
    let h = &c.h;
    let Some(root) = h
        .tree_roots
        .iter()
        .copied()
        .find(|r| (2_500..=3_500).contains(&h.sub_size[*r as usize]))
    else {
        return;
    };
    let mem = h.descendants(root, None);
    let mut rng = Rng(11);
    let mut s = opened(
        h,
        json!({"kind": "subtree", "root": h.nodes[root as usize].id}),
        json!({"layout": "defer", "scene": false}),
    );
    let picks: Vec<u32> = (0..64).map(|_| mem[rng.below(mem.len())]).collect();
    let hub = h.nodes[h.hubs[0] as usize].id.clone();
    // (name, the query of an anchor id and another member's id)
    type Make = Box<dyn Fn(&str, &str) -> String>;
    let cases: Vec<(&str, Make)> = vec![
        (
            "one hop",
            Box::new(|id, _| format!("MATCH (n {{id: '{id}'}})-[r]-(m) RETURN count(r) AS c")),
        ),
        (
            "var-length 1..2",
            Box::new(|id, _| {
                format!("MATCH (n {{id: '{id}'}})-[*1..2]-(m) RETURN count(DISTINCT m) AS c")
            }),
        ),
        (
            "var-length 1..3",
            Box::new(|id, _| {
                format!("MATCH (n {{id: '{id}'}})-[*1..3]-(m) RETURN count(DISTINCT m) AS c")
            }),
        ),
        // ADR 0044 addendum "the first page": the hub's 3-hop walk that is refused without the key, answered with it.
        (
            "var-length 1..3 first page",
            Box::new(|id, _| {
                format!("MATCH (n {{id: '{id}'}})-[*1..3]-(m) RETURN count(DISTINCT m) AS c")
            }),
        ),
        (
            "shortestPath to a member",
            Box::new(|id, other| {
                format!("MATCH p = shortestPath((a {{id: '{id}'}})-[*..6]-(b {{id: '{other}'}})) RETURN length(p) AS l")
            }),
        ),
    ];
    let hub_in_session = mem.contains(&h.hubs[0]);
    for (name, make) in &cases {
        for (label, ids) in [
            (
                "ordinary member",
                picks
                    .iter()
                    .map(|i| h.nodes[*i as usize].id.clone())
                    .collect::<Vec<_>>(),
            ),
            ("hub", vec![hub.clone()]),
        ] {
            let first_page = name.ends_with("first page");
            if first_page && label != "hub" {
                continue;
            }
            let mut runs = Vec::new();
            let reps = if label == "hub" { 3 } else { c.reps.max(10) };
            for k in 0..reps {
                let id = ids[k % ids.len()].replace('\'', "");
                let other = h.nodes[picks[(k + 7) % 64] as usize].id.replace('\'', "");
                let mut other = other;
                if other == id {
                    other = h.nodes[picks[(k + 8) % 64] as usize].id.replace('\'', "");
                }
                let q = make(&id, &other);
                let mut blocks: Vec<Value> = Vec::new();
                let mut out = Served::default();
                let mut demand = if first_page {
                    // PAGE_LIMIT: the page's `maxDemand` (default: the page mode's 1,000).
                    let mut d = json!({"structure": true, "onTooLarge": "page"});
                    if let Some(k) = std::env::var("PAGE_LIMIT")
                        .ok()
                        .and_then(|k| k.parse::<u64>().ok())
                    {
                        d["maxDemand"] = json!(k);
                    }
                    d
                } else {
                    json!({"structure": true})
                };
                let mut token_bytes = 0usize;
                for round in 0..60u64 {
                    let req = json!({"op": "query", "query": q, "demand": demand, "blocks": blocks, "round": round, "storeRevision": 1});
                    let i0 = instructions();
                    let t = Instant::now();
                    let a = s.run_value(&req);
                    out.engine_ms += t.elapsed().as_secs_f64() * 1e3;
                    if let (Some(a0), Some(a1)) = (i0, instructions()) {
                        out.minstr += a1.saturating_sub(a0) as f64 / 1e6;
                    }
                    out.rounds += 1;
                    if a["error"] == "demand" {
                        if first_page && k == 0 {
                            eprintln!(
                                "page round {round}: demandSize {}, left out {}, token bytes {}",
                                a["demandSize"],
                                a["demand"]["leftOut"]["ids"].as_array().map_or(0, Vec::len),
                                a["demand"]["leftOut"].to_string().len()
                            );
                        }
                        if let Some(left) = a["demand"].get("leftOut") {
                            demand["leftOut"] = left.clone();
                            token_bytes = token_bytes.max(left.to_string().len());
                        }
                        let t = Instant::now();
                        let new = h.answer(&a["demand"]["blocks"], &json!(1));
                        out.host_ms += t.elapsed().as_secs_f64() * 1e3;
                        blocks.extend(new);
                        continue;
                    }
                    out.answer = json!({"ok": a["ok"], "error": a["error"], "rows": a["rows"],
                        "completeness": a["completeness"], "leftOutTokenBytes": token_bytes});
                    break;
                }
                assert!(
                    !out.answer.is_null(),
                    "the demand never ended for {q} after {} rounds",
                    out.rounds
                );
                runs.push(out);
            }
            let first = runs[0]
                .answer
                .to_string()
                .chars()
                .take(200)
                .collect::<String>();
            report(
                "traverse-query",
                &format!("{name}, {label}"),
                "demand",
                &runs,
                json!({"firstAnswer": first, "errors": runs.iter().filter_map(|r| r.answer["error"].as_str().map(String::from)).collect::<Vec<_>>(),
                    "answered": runs.iter().filter(|r| r.answer["ok"] == true).count(), "hubInSession": hub_in_session, "sessionMembers": mem.len()}),
            );
        }
    }
}

// ---- #646: lens latency (ADR 0049 section 7) ----

/// The graph of a set of members as an overview request carries it: a node whose parent is not a member becomes a root.
fn member_graph(h: &Synth, members: &[u32]) -> Value {
    let set: HashSet<u32> = members.iter().copied().collect();
    let mut sorted = members.to_vec();
    sorted.sort_unstable();
    let nodes: Vec<Value> = sorted
        .iter()
        .map(|i| {
            let mut n = h.nodes[*i as usize].clone();
            if h.parent[*i as usize] == NONE || !set.contains(&h.parent[*i as usize]) {
                n.parent_id = None;
            }
            serde_json::to_value(n).unwrap()
        })
        .collect();
    let edges: Vec<Value> = h
        .edges
        .iter()
        .filter(|e| {
            set.contains(&h.index[&e.source]) && set.contains(&h.index[e.target.as_ref().unwrap()])
        })
        .map(|e| serde_json::to_value(e).unwrap())
        .collect();
    json!({"nodes": nodes, "edges": edges})
}

/// A query on the session, served in demand rounds by the host (timed apart), as `serve` does for a scope request.
#[cfg(feature = "query")]
fn serve_query(s: &mut EngineSession, h: &Synth, q: &str) -> Served {
    let mut out = Served::default();
    let mut blocks: Vec<Value> = Vec::new();
    for round in 0..60u64 {
        let req = json!({"op": "query", "query": q, "demand": {"structure": true}, "blocks": blocks, "round": round, "storeRevision": 1});
        let t = Instant::now();
        let a = s.run_value(&req);
        out.engine_ms += t.elapsed().as_secs_f64() * 1e3;
        out.rounds += 1;
        if a["error"] == "demand" {
            let t = Instant::now();
            let new = h.answer(&a["demand"]["blocks"], &json!(1));
            out.host_ms += t.elapsed().as_secs_f64() * 1e3;
            blocks.extend(new);
            continue;
        }
        out.answer =
            json!({"ok": a["ok"], "rows": a["rows"].as_array().map(Vec::len), "error": a["error"]});
        return out;
    }
    panic!("the query's demand never ended");
}

/// The `memory` answer as (total bytes, nodes).
fn mem_of(s: &mut EngineSession) -> (u64, u64) {
    let m = s.run_value(&json!({"op": "memory"}));
    (
        m["total"].as_u64().unwrap_or(0),
        m["nodes"].as_u64().unwrap_or(0),
    )
}

fn ms_of<T>(f: impl FnOnce() -> T) -> (T, f64) {
    let t = Instant::now();
    let r = f();
    (r, t.elapsed().as_secs_f64() * 1e3)
}

fn assert_ok(a: &Value) {
    assert_eq!(
        a["ok"],
        true,
        "{}",
        a.to_string().chars().take(300).collect::<String>()
    );
}

/// One lens-latency run on one scope: every phase's time and the memory after it.
fn lens_run(h: &Synth, scope: &Value, members: &[u32], rep: usize) -> Value {
    let mut phases = serde_json::Map::new();
    let mut note = |name: &str, ms: f64, mem: (u64, u64), extra: Value| {
        let mut p = json!({"ms": (ms * 100.).round() / 100., "memoryTotalBytes": mem.0, "memoryNodes": mem.1,
            "bytesPerNode": if mem.1 > 0 { mem.0 / mem.1 } else { 0 }});
        for (k, v) in extra.as_object().into_iter().flatten() {
            p[k] = v.clone();
        }
        phases.insert(name.into(), p);
    };
    let mut s = EngineSession::new();
    // First lens: the structure is not resident. Open without layout (the demand rounds are served by the host, whose block
    // building is timed apart), then the first scene (layout and scene).
    let mut open_extra = json!({"layout": "defer", "scene": false, "maxDemand": 1_000_000});
    // `LENS_OPTIONS` (JSON): the `options` of the first lens, e.g. `{"liftEdges":false,"levelOfDetail":null}` for the drawing before
    // the default of a large scope (#693).
    if let Some(options) = std::env::var("LENS_OPTIONS")
        .ok()
        .and_then(|o| serde_json::from_str::<Value>(&o).ok())
    {
        open_extra["options"] = options;
    }
    let open_req = open_request(scope.clone(), open_extra);
    let opened = serve(&mut s, h, &open_req, Vec::new(), 0.);
    assert_ok(&opened.answer);
    let mem = mem_of(&mut s);
    note(
        "openScope",
        opened.engine_ms,
        mem,
        json!({"hostMs": opened.host_ms, "rounds": opened.rounds}),
    );
    let view_ms = first_view(&mut s);
    let mem = mem_of(&mut s);
    note(
        "firstScene",
        view_ms,
        mem,
        json!({"firstLensMs": opened.engine_ms + opened.host_ms + view_ms}),
    );
    // Switch: the grouping of the resident structure (containment, communities, none); the first overview request carries
    // the graph, the next ones do not. The order alternates by repetition, so a slow start does not fall on one grouping.
    let graph = member_graph(h, members);
    let groupings: [(&str, Value); 3] = [
        ("containment", json!({"containment": true})),
        ("communities", json!({})),
        ("flat", json!({"communities": 0})),
    ];
    let (a, first) = ms_of(|| {
        s.run_value(&json!({"op": "overview", "graph": graph, "options": groupings[rep % 3].1}))
    });
    assert_ok(&a);
    let mem = mem_of(&mut s);
    note(
        &format!("overviewFirst({})", groupings[rep % 3].0),
        first,
        mem,
        json!({"shown": a["overview"]["ids"].as_array().map(Vec::len)}),
    );
    for k in 1..=3 {
        let (name, options) = &groupings[(rep + k) % 3];
        let (a, ms) = ms_of(|| s.run_value(&json!({"op": "overview", "options": options})));
        assert_ok(&a);
        let mem = mem_of(&mut s);
        note(
            &format!(
                "switch({name}, {})",
                if k < 3 { "first time" } else { "back, cached" }
            ),
            ms,
            mem,
            json!({"shown": a["overview"]["ids"].as_array().map(Vec::len)}),
        );
    }
    // Expand: one boundary stub of the scope, one hop; evict what it added; a query pivot on a member.
    let stubs = s.run_value(&json!({"op": "export"}))["snapshot"]["partial"]["stubs"].clone();
    let subtree = scope["kind"] == "subtree";
    let stub = stubs.as_array().and_then(|l| {
        l.iter()
            .find(|x| {
                subtree
                    || x["reasons"]
                        .as_array()
                        .is_some_and(|r| r.iter().any(|y| y == "boundary"))
            })
            .cloned()
    });
    if let Some(stub) = stub {
        // A subtree grows by `depth` below a stub, a neighbourhood by `hops`.
        let mut base = json!({"op": "expandScope", "at": [stub["id"]], "revision": 1, "maxDemand": 1_000_000, "layout": "defer", "scene": false});
        base[if subtree { "depth" } else { "hops" }] = json!(1);
        let r = serve(&mut s, h, &base, Vec::new(), 0.);
        assert_ok(&r.answer);
        let mem = mem_of(&mut s);
        note(
            "expandScope",
            r.engine_ms,
            mem,
            json!({"hostMs": r.host_ms, "rounds": r.rounds, "addedNodes": r.answer["added"]["nodes"]}),
        );
        let (a, ms) = ms_of(|| {
            s.run_value(&json!({"op": "evictScope", "keep": [], "layout": "defer", "scene": false}))
        });
        assert_ok(&a);
        let mem = mem_of(&mut s);
        note(
            "evictScope",
            ms,
            mem,
            json!({"evicted": a["evicted"].as_array().map(Vec::len)}),
        );
    }
    #[cfg(feature = "query")]
    {
        let id = h.nodes[members[(rep * 37 + 11) % members.len()] as usize]
            .id
            .replace('\'', "");
        let r = serve_query(
            &mut s,
            h,
            &format!("MATCH (n {{id: '{id}'}})-[r]-(m) RETURN m.id"),
        );
        assert_ok(&r.answer);
        let mem = mem_of(&mut s);
        note(
            "queryPivot",
            r.engine_ms,
            mem,
            json!({"hostMs": r.host_ms, "rounds": r.rounds}),
        );
    }
    Value::Object(phases)
}

/// #646: time to first lens, to switch, to expand, evict and pivot, and memory per element, on a few scopes of the graph.
/// Through `EngineSession::run_value` (the session's `dispatch`); the host's block building is timed apart (`hostMs`).
fn part_lens(c: &Ctx) {
    let h = &c.h;
    let mut cases: Vec<(String, Value, Vec<u32>)> = Vec::new();
    // The largest tree of at most `LENS_MAX` members (default 3,000), one of about a sixth of that, and a 2-hop neighbourhood.
    let max: u32 = std::env::var("LENS_MAX")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(3_000);
    for (name, target) in [("subtree", max), ("subtree small", max / 6)] {
        let pick = h
            .tree_roots
            .iter()
            .copied()
            .filter(|r| h.sub_size[*r as usize] <= target && h.sub_size[*r as usize] >= 20)
            .max_by_key(|r| h.sub_size[*r as usize]);
        if let Some(r) = pick {
            let m = h.descendants(r, None);
            cases.push((
                format!("{name}, {} members", m.len()),
                json!({"kind": "subtree", "root": h.nodes[r as usize].id}),
                m,
            ));
        } else {
            println!(
                "{}",
                json!({"part": "lens", "noCase": name, "reason": format!("no tree of 20 to {target} members")})
            );
        }
    }
    let mut rng = Rng(646);
    let mut found = false;
    for _ in 0..20_000 {
        let a = rng.below(h.nodes.len());
        if !(3..=6).contains(&h.degree(a)) {
            continue;
        }
        let m = h.within(&[a as u32], 2);
        if (30..=max as usize).contains(&m.len()) {
            cases.push((
                format!("neighbourhood 2 hops, {} members", m.len()),
                json!({"kind": "neighbourhood", "anchors": [h.nodes[a].id], "hops": 2}),
                m,
            ));
            found = true;
            break;
        }
    }
    if !found {
        println!(
            "{}",
            json!({"part": "lens", "noCase": "neighbourhood", "reason": format!("no node of degree 3 to 6 with 30 to {max} members within 2 hops in 20,000 draws")})
        );
    }
    for (name, scope, members) in &cases {
        let runs: Vec<Value> = (0..c.reps)
            .map(|r| lens_run(h, scope, members, r))
            .collect();
        let mut names: Vec<String> = Vec::new();
        for r in &runs {
            for k in r.as_object().unwrap().keys() {
                if !names.contains(k) {
                    names.push(k.clone());
                }
            }
        }
        let mut table = serde_json::Map::new();
        for k in &names {
            let of = |f: &str| -> Vec<f64> {
                runs.iter()
                    .filter_map(|r| r.get(k).and_then(|p| p[f].as_f64()))
                    .collect()
            };
            let mb_total: Vec<f64> = of("memoryTotalBytes")
                .iter()
                .map(|b| b / 1048576.)
                .collect();
            let mut line = json!({"n": of("ms").len(), "ms": stats(&of("ms")), "bytesPerNode": stats(&of("bytesPerNode")), "memoryTotalMB": stats(&mb_total)});
            for f in ["hostMs", "firstLensMs", "rounds"] {
                let v = of(f);
                if !v.is_empty() {
                    line[f] = stats(&v);
                }
            }
            table.insert(k.clone(), line);
        }
        println!(
            "{}",
            json!({"part": "lens", "case": name, "members": members.len(), "reps": c.reps, "load": (load() * 100.).round() / 100., "phases": table})
        );
    }
}

/// The block-building cost of `referenceBlocks` itself (the graph travels in the request), against the indexed host.
fn part_reference(c: &Ctx) {
    let h = &c.h;
    let graph = serde_json::to_value(GraphOut {
        nodes: &h.nodes,
        edges: &h.edges,
    })
    .unwrap();
    let big = h.tree_roots[0];
    let level1: Vec<String> = h.ids(&h.descendants(big, Some(1)));
    let ordinary: Vec<String> = vec![h.nodes[h.tree_roots[1] as usize].id.clone()];
    let hub: Vec<String> = vec![h.nodes[h.hubs[0] as usize].id.clone()];
    let tree3000: Vec<String> = {
        let r = h
            .tree_roots
            .iter()
            .copied()
            .find(|r| (2_500..=3_500).contains(&h.sub_size[*r as usize]))
            .unwrap();
        h.ids(&h.descendants(r, None))
    };
    let mut req = json!({"op": "referenceBlocks", "graph": graph, "revision": 1, "demands": []});
    for (name, ids, children) in [
        ("1 id", ordinary, true),
        ("1 hub (2600 edges)", hub, false),
        ("a level of the 9.5k tree", level1, true),
        ("3000 ids (whole subtree)", tree3000, true),
    ] {
        let demand =
            json!([{"on": "adjacency", "ids": ids, "children": children, "direction": "both"}]);
        req["demands"] = demand.clone();
        let mut reference = Vec::new();
        let mut indexed = Vec::new();
        let mut first = Value::Null;
        for _ in 0..c.reps.clamp(3, 5) {
            let t = Instant::now();
            let a = arqlet_runtime::scope::reference_blocks_response(&req);
            reference.push(t.elapsed().as_secs_f64() * 1e3);
            if first.is_null() {
                first = a;
            }
        }
        let mut blocks = Vec::new();
        for _ in 0..c.reps.max(10) {
            let t = Instant::now();
            blocks = h.answer(&demand, &json!(1));
            indexed.push(t.elapsed().as_secs_f64() * 1e3);
        }
        let equal = first["blocks"] == Value::Array(blocks.clone());
        println!(
            "{}",
            json!({"part": "host", "case": name, "referenceBlocksMs": stats(&reference), "indexedHostMs": stats(&indexed), "indexedEqualsReference": equal,
                "blockKB": blocks[0].to_string().len() / 1024, "load": load()})
        );
    }
}

fn ops(reps: usize, parts: &str) {
    let seed = std::env::var("SEED")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(586);
    let scale = std::env::var("SCALE")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(1.0);
    let t = Instant::now();
    let graph_file = std::env::var("GRAPH_FILE").ok();
    let h = match &graph_file {
        Some(f) => Synth::from_graph(&std::fs::read_to_string(f).expect("GRAPH_FILE is readable")),
        None => generate(seed, scale),
    };
    println!(
        "{}",
        json!({"measure": "environment", "graphFile": graph_file.as_deref().map(|f| f.rsplit('/').next().unwrap_or(f)), "nodes": h.nodes.len(), "edges": h.edges.len(), "seed": seed, "scale": scale, "reps": reps, "generateS": t.elapsed().as_secs_f64(),
        "load": load(), "instructionsCounter": instructions().is_some(), "build": if cfg!(debug_assertions) { "debug" } else { "release" }})
    );
    println!("{}", h.shape());
    let c = Ctx { h, reps };
    let want = |p: &str| parts == "all" || parts.split(',').any(|x| x == p);
    if want("lens") {
        part_lens(&c);
    }
    if want("host") {
        part_reference(&c);
    }
    if want("open") {
        part_open_subtree(&c);
    }
    if want("nb") {
        part_open_neighbourhood(&c);
    }
    if want("limit") {
        part_over_limit(&c);
    }
    if want("expand") {
        part_expand(&c);
    }
    if want("evict") {
        part_evict(&c);
    }
    if want("exportload") {
        part_export_load(&c);
    }
    if want("reads") {
        part_reads(&c);
    }
    if want("traverse") {
        part_traverse(&c);
        #[cfg(feature = "query")]
        part_traverse_query(&c);
    }
}

// ---- #583: memory ----

/// One JSON line of a step: the live heap above `before` (requested bytes, and rounded to the 16-byte granule of the platform
/// malloc), with what the caller adds.
fn gap(label: &str, before: (usize, usize), extra: Value) {
    let mut line = json!({"measure": "memory", "step": label, "liveMB": mb(live().saturating_sub(before.0)), "live16MB": mb(live16().saturating_sub(before.1)),
        "liveBytes": live() as i64 - before.0 as i64, "live16Bytes": live16() as i64 - before.1 as i64});
    for (k, x) in extra.as_object().into_iter().flatten() {
        line[k] = x.clone();
    }
    println!("{line}");
}

/// The frees of a replaced or closed revision run on a thread of the engine; let them finish before a reading.
fn settle() {
    std::thread::sleep(std::time::Duration::from_millis(600));
    trim();
}

/// `memory VARIANT`: one variant per process, so that no other part of the run is in the heap or the resident set.
/// `compact` reads the graph file named by `GRAPH_FILE` when it is set (the generated graph is then only the baseline of the counters).
/// Variants: `typed` (the model's graph and its index), `session-deferred`, `session-l1000`, `session-l10000`,
/// `session-nodes-l1000` (the same nodes without edges), `scope-structure` and `scope-layout` (a scope session on the largest subtree).
fn memory_run(variant: &str) {
    let start = (live(), live16());
    let rss_start = rss();
    let seed = std::env::var("SEED")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(586);
    let scale = std::env::var("SCALE")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(1.0);
    let h = generate(seed, scale);
    let n = h.nodes.len();
    let e = h.edges.len();
    println!(
        "{}",
        json!({"measure": "environment", "variant": variant, "seed": seed, "scale": scale, "nodes": n, "edges": e, "load": load(),
            "build": if cfg!(debug_assertions) { "debug" } else { "release" }})
    );
    // The strings of the structure, by what they are (bytes of text, and the 16-byte granules they occupy).
    let sum = |it: &mut dyn Iterator<Item = usize>| -> (usize, usize) {
        it.fold((0, 0), |(a, b), l| (a + l, b + r16(l)))
    };
    let (id_b, id_g) = sum(&mut h.nodes.iter().map(|x| x.id.len()));
    let (par_b, par_g) = sum(&mut h
        .nodes
        .iter()
        .filter_map(|x| x.parent_id.as_ref().map(String::len)));
    let (kind_b, kind_g) = sum(&mut h.nodes.iter().map(|x| x.kind.len()));
    let (eid_b, eid_g) = sum(&mut h.edges.iter().map(|x| x.id.len()));
    let (end_b, end_g) = sum(&mut h
        .edges
        .iter()
        .flat_map(|x| [x.source.len(), x.target.as_ref().map_or(0, String::len)]));
    let (ekind_b, ekind_g) = sum(&mut h.edges.iter().map(|x| x.kind.len()));
    // What prefix sharing along the containment path could leave of the node ids: the path of a child is its parent's path plus
    // "/" and a segment, so only the segment is new (the head `source::type:` is counted apart).
    let path_of = |id: &str| -> usize {
        let i = id.find("::").unwrap() + 2;
        let j = id[i..].find(':').unwrap() + 1;
        id.len() - (i + j)
    };
    let (mut head_bytes, mut path_bytes, mut shared_bytes) = (0usize, 0usize, 0usize);
    for x in &h.nodes {
        let p = path_of(&x.id);
        head_bytes += x.id.len() - p;
        path_bytes += p;
        shared_bytes += match &x.parent_id {
            Some(pid) => p - path_of(pid) - 1,
            None => p,
        };
    }
    println!(
        "{}",
        json!({"measure": "strings", "nodeStructBytes": std::mem::size_of::<Node>(), "edgeStructBytes": std::mem::size_of::<Edge>(),
            "nodeIds": {"bytes": id_b, "granuleBytes": id_g}, "parentIdCopies": {"bytes": par_b, "granuleBytes": par_g},
            "nodeKinds": {"bytes": kind_b, "granuleBytes": kind_g}, "edgeIds": {"bytes": eid_b, "granuleBytes": eid_g},
            "edgeEndCopies": {"bytes": end_b, "granuleBytes": end_g}, "edgeKinds": {"bytes": ekind_b, "granuleBytes": ekind_g},
            "distinctNodeKinds": h.nodes.iter().map(|x| x.kind.as_str()).collect::<BTreeSet<_>>().len(),
            "distinctEdgeKinds": h.edges.iter().map(|x| x.kind.as_str()).collect::<BTreeSet<_>>().len(),
            "idHeadBytes": head_bytes, "pathBytes": path_bytes, "pathBytesPrefixShared": shared_bytes,
            "nodesWithParent": h.nodes.iter().filter(|x| x.parent_id.is_some()).count(),
            "distinctIdPrefixesAtParent": h.nodes.iter().filter_map(|x| x.parent_id.as_deref()).collect::<BTreeSet<_>>().len()})
    );
    let scope_variant = variant.starts_with("scope");
    let text = if variant == "session-nodes-l1000" {
        serde_json::to_string(&GraphOut {
            nodes: &h.nodes,
            edges: &[],
        })
        .unwrap()
    } else if scope_variant {
        String::new()
    } else if let (Some(file), "compact") = (std::env::var_os("GRAPH_FILE"), variant) {
        // #605: the compact form of a graph read from a file (an export), in place of the generated one.
        std::fs::read_to_string(file).unwrap()
    } else {
        h.text()
    };
    println!("{}", json!({"measure": "graphJson", "bytes": text.len()}));
    // The generator's own data is gone before the session is made (a scope session keeps it: it is the host).
    let h = if scope_variant {
        Some(h)
    } else {
        drop(h);
        None
    };
    settle();
    let rss0 = rss_start;
    // A session variant reads the heap above the start of the process (the text and the request are gone by then).
    let before = if variant.starts_with("session") {
        start
    } else {
        (live(), live16())
    };
    let report_session = |step: &str, parts: Value, extra: Value| {
        settle();
        let mut x = json!({"memoryTotalBytes": parts["total"], "memoryParts": parts["parts"], "memoryNodes": parts["nodes"],
            "rssDeltaMB": mb(rss().saturating_sub(rss0)), "rssMB": mb(rss())});
        for (k, v) in extra.as_object().into_iter().flatten() {
            x[k] = v.clone();
        }
        gap(step, before, x);
    };
    match variant {
        "typed" => {
            let g: arqlet_model::Graph = serde_json::from_str(&text).unwrap();
            gap(
                "typed Graph from JSON (what a session keeps as source graph)",
                before,
                json!({"memoryGraphEstimateBytes": arqlet_runtime::memory::graph(&g)}),
            );
            let g = std::sync::Arc::new(g);
            let b = (live(), live16());
            let idx = arqlet_model::GraphIndex::of_shared(g.clone());
            gap(
                "GraphIndex::of_shared (id table, parents, container flags, edge ends)",
                b,
                json!({"memoryIndexEstimateBytes": arqlet_runtime::memory::index(&idx)}),
            );
            let b = (live(), live16());
            let by_id: BTreeMap<&str, usize> = g
                .nodes
                .iter()
                .enumerate()
                .map(|(i, x)| (x.id.as_str(), i))
                .collect();
            gap(
                "a BTreeMap<&str, usize> of the node ids (an owned-less id map)",
                b,
                json!({"entries": by_id.len()}),
            );
        }
        "compact" => {
            // #605 stage 1 (ADR 0048): the interned columns of the same lists. Not wired into a session.
            let ip = instructions();
            let mut g: arqlet_model::Graph = serde_json::from_str(&text).unwrap();
            let parse_minstr = instructions().zip(ip).map(|(a, b)| (a - b) as f64 / 1e6);
            settle();
            let typed_as_parsed = live() - before.0;
            let capacities = (g.nodes.capacity(), g.edges.capacity());
            // The same lists with the growth slack of the parse (`Vec` capacity past the length) given back.
            g.nodes.shrink_to_fit();
            g.edges.shrink_to_fit();
            settle();
            let typed = (live(), live16());
            let i0 = instructions();
            let c = arqlet_model::compact::CompactGraph::build(&g.nodes, &g.edges).unwrap();
            let build_minstr = instructions().zip(i0).map(|(a, b)| (a - b) as f64 / 1e6);
            settle();
            let elements = (g.nodes.len() + g.edges.len()) as f64;
            let after = (live(), live16());
            let compact_bytes = after.0 - typed.0;
            let i1 = instructions();
            let (nodes, edges) = (c.to_nodes(), c.to_edges());
            let materialize_minstr = instructions().zip(i1).map(|(a, b)| (a - b) as f64 / 1e6);
            let equal = nodes == *g.nodes && edges == g.edges[..];
            println!(
                "{}",
                json!({"measure": "compact", "compactLiveBytes": compact_bytes, "compactHeapBytes": c.heap_bytes(),
                    "typedLiveBytes": typed.0 - before.0, "typedAsParsedLiveBytes": typed_as_parsed,
                    "typedAsParsedBytesPerElement": typed_as_parsed as f64 / elements, "nodeCapacity": capacities.0, "edgeCapacity": capacities.1, "elements": elements as u64,
                    "compactBytesPerElement": compact_bytes as f64 / elements,
                    "typedBytesPerElement": (typed.0 - before.0) as f64 / elements,
                    "parseMinstr": parse_minstr, "buildMinstr": build_minstr, "materializeMinstr": materialize_minstr, "roundTripEqual": equal})
            );
        }
        "session-deferred"
        | "session-l1000"
        | "session-l1000-deferred"
        | "session-l10000"
        | "session-nodes-l1000" => {
            let (limit, extra): (usize, Value) = match variant {
                "session-deferred" => (
                    10_000,
                    json!({"options": {"levelOfDetail": {"depth": 0}}, "layout": "defer", "scene": false}),
                ),
                "session-l10000" => (10_000, json!({"scene": false})),
                // #583 lever 2: the same session with its first layout left for later; the first view is asked for below.
                "session-l1000-deferred" => (1_000, json!({"scene": false, "layout": "defer"})),
                _ => (1_000, json!({"scene": false})),
            };
            let store = SharedSessionStore::with_limit(None);
            let id = store.open_with(Writes::Copy);
            let mut req = json!({"op": "import", "limit": limit});
            for (k, v) in extra.as_object().unwrap() {
                req[k] = v.clone();
            }
            // The graph is spliced in as text, so the request is one string (as a host sends it).
            let mut request = req.to_string();
            request.pop();
            request = format!("{request},\"graph\":{text}}}");
            drop(text);
            let base_with_request = live();
            PEAK.store(live(), Relaxed);
            let answer = store.run(id, &request);
            let peak = PEAK.load(Relaxed).saturating_sub(before.0);
            let ok = answer.contains("\"ok\":true");
            drop(answer);
            drop(request);
            let _ = base_with_request;
            let mem: Value = serde_json::from_str(&store.run(id, "{\"op\":\"memory\"}")).unwrap();
            // `before` was taken with the text alive; the text is gone now, so the reading is the session alone.
            let text_bytes = 0;
            let _ = text_bytes;
            report_session(
                &format!("ordinary session: {variant}"),
                mem,
                json!({"ok": ok, "peakAboveStartMB": mb(peak), "limit": limit}),
            );
            if variant == "session-l1000-deferred" {
                // The first view: what it costs to bring the layout in (time, and the heap after it).
                let t = Instant::now();
                let a = store.run(id, "{\"op\":\"scene\"}");
                let ms = t.elapsed().as_secs_f64() * 1000.0;
                let ok = a.contains("\"ok\":true");
                drop(a);
                settle();
                let m: Value = serde_json::from_str(&store.run(id, "{\"op\":\"memory\"}")).unwrap();
                gap(
                    "  after the first view (scene)",
                    start,
                    json!({"ok": ok, "firstViewMs": ms, "memoryTotalBytes": m["total"], "memoryParts": m["parts"]}),
                );
            }
            // The revision copy: a one-node patch, with the copy-on-write default.
            let patch = "{\"op\":\"patch\",\"patch\":{\"nodes\":[{\"id\":\"zz::added:1\",\"kind\":\"function\",\"label\":\"\"}]},\"layout\":\"defer\",\"scene\":false}";
            let b = (live(), live16());
            let a = store.run(id, patch);
            let ok = a.contains("\"ok\":true");
            drop(a);
            settle();
            let mem2: Value = serde_json::from_str(&store.run(id, "{\"op\":\"memory\"}")).unwrap();
            gap(
                "  after a one-node patch (copy writes): the session alone, above the start of the process",
                start,
                json!({"ok": ok, "changeFromBeforePatchBytes": live() as i64 - b.0 as i64, "memoryTotalBytes": mem2["total"], "memoryParts": mem2["parts"],
                    "rssDeltaMB": mb(rss().saturating_sub(rss0))}),
            );
            // The reads that build the query index (adjacency by node): a neighbourhood and a find.
            let b = (live(), live16());
            let a1 = store.run(
                id,
                &format!("{{\"op\":\"find\",\"query\":\"{}\"}}", "payments"),
            );
            let a2 = store.run(
                id,
                "{\"op\":\"neighbourhood\",\"nodeId\":\"zz::added:1\",\"hops\":1}",
            );
            let ok = a1.contains("\"ok\":true") && a2.contains("\"ok\":true");
            drop((a1, a2));
            settle();
            let mem3: Value = serde_json::from_str(&store.run(id, "{\"op\":\"memory\"}")).unwrap();
            gap(
                "  after a find and a neighbourhood read, above the state before them",
                b,
                json!({"ok": ok, "memoryTotalBytes": mem3["total"], "memoryParts": mem3["parts"]}),
            );
            store.close(id);
            settle();
        }
        "scope-structure" | "scope-layout" => {
            let h = h.as_ref().unwrap();
            let big = h.tree_roots[0];
            let members = h.descendants(big, None);
            let scope = json!({"kind": "subtree", "root": h.nodes[big as usize].id});
            let extra = if variant == "scope-structure" {
                json!({"scene": false, "layout": "defer"})
            } else {
                json!({"scene": false})
            };
            let mut s = EngineSession::new();
            let before2 = (live(), live16());
            let r = serve(&mut s, h, &open_request(scope, extra), Vec::new(), 0.);
            let ok = r.answer["ok"].clone();
            let rounds = r.rounds;
            let partial_est = ["stubs", "boundary", "reparented"]
                .iter()
                .map(|k| arqlet_runtime::memory::value(&r.answer[*k]))
                .sum::<usize>();
            let (stubs, boundary) = (
                r.answer["stubs"].as_array().map_or(0, Vec::len),
                r.answer["boundary"].as_array().map_or(0, Vec::len),
            );
            drop(r);
            let mem = s.run_value(&json!({"op": "memory"}));
            settle();
            let inner_edges = {
                let set: HashSet<u32> = members.iter().copied().collect();
                h.edges
                    .iter()
                    .filter(|x| {
                        set.contains(&h.index[&x.source])
                            && set.contains(&h.index[x.target.as_ref().unwrap()])
                    })
                    .count()
            };
            gap(
                &format!(
                    "scope session on the {}-node subtree ({variant})",
                    members.len()
                ),
                before2,
                json!({"ok": ok, "rounds": rounds, "members": members.len(), "innerEdges": inner_edges, "stubs": stubs, "boundary": boundary,
                    "partialEstimateBytes": partial_est, "memoryTotalBytes": mem["total"], "memoryParts": mem["parts"], "memoryNodes": mem["nodes"],
                    "rssDeltaMB": mb(rss().saturating_sub(rss0)), "rssMB": mb(rss())}),
            );
        }
        other => eprintln!("unknown variant {other}"),
    }
    println!(
        "{}",
        json!({"measure": "end", "rssMB": mb(rss()), "rssBaselineMB": mb(rss0), "peakLiveMB": mb(PEAK.load(Relaxed))})
    );
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("shape") => {
            let seed = std::env::var("SEED").ok().and_then(|s| s.parse().ok()).unwrap_or(586);
            let scale = std::env::var("SCALE").ok().and_then(|s| s.parse().ok()).unwrap_or(1.0);
            println!("{}", generate(seed, scale).shape());
        }
        Some("ops") => ops(args.get(2).and_then(|r| r.parse().ok()).unwrap_or(15), args.get(3).map(String::as_str).unwrap_or("all")),
        Some("memory") => memory_run(args.get(2).map(String::as_str).unwrap_or("typed")),
        _ => eprintln!("usage (needs `--features query`, see the top of the file): scopes_memory shape | ops [REPS] [host,open,limit,nb,expand,evict,exportload,reads,traverse] | memory VARIANT"),
    }
}
