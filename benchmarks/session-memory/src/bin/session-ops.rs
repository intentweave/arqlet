//! Counted heap of a resident session through the #249 message sequence (`benchmarks/scaling/throughput.py`): import,
//! toggle open and close, reveal, columns, a small and a large patch, an overview from the graph and one by places,
//! and the import again with `timings`. For every message: the heap the session keeps afterwards (the live heap of the
//! process above the start, the request text and the answer's own value not counted), and the peak during it above the
//! live heap before the request (the request text, built before the call, is in that; copies of it are not). Counted allocator,
//! not resident memory. One JSON line per message on stdout.
//!
//! Usage: `session-ops GRAPH.json VIA [--no-overview]`, VIA one of
//! - `value`: a store line read into a `serde_json::Value` and given to `SessionStore::handle` (what `layout-command
//!   --sessions` did before #263);
//! - `line`: `SessionStore::handle_line` (needs `--features line`);
//! - `run`: `EngineSession::run(text)` as the WASM session entry point does.
//!
//! The graph's first view is the #249 one: `limit 10000`, level of detail 1000 nodes and 3000 edges, lifted edges.
use serde_json::{json, Value};
use std::alloc::{GlobalAlloc, Layout, System};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

struct Counting;
static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

fn grow(n: usize) {
    let now = LIVE.fetch_add(n, Relaxed) + n;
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
            if size > layout.size() {
                grow(size - layout.size());
            } else {
                LIVE.fetch_sub(layout.size() - size, Relaxed);
            }
        }
        q
    }
}

#[global_allocator]
static ALLOC: Counting = Counting;

fn live() -> usize {
    LIVE.load(Relaxed)
}

fn mb(bytes: usize) -> f64 {
    (bytes as f64 / 1_048_576.0 * 10.0).round() / 10.0
}

/// The edit targets as `throughput.py` plans them: a file for the small patch, 20 files for the large one.
fn plan(graph: &Value) -> (Value, Value) {
    let nodes = graph["nodes"].as_array().expect("nodes");
    let mut children: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for n in nodes {
        if let Some(p) = n["parentId"].as_str() {
            children.entry(p).or_default().push(n["id"].as_str().expect("id"));
        }
    }
    let sized: Vec<&str> = nodes
        .iter()
        .filter(|n| n["kind"] == "file")
        .filter_map(|n| n["id"].as_str())
        .filter(|f| children.get(f).map_or(0, Vec::len) >= 2)
        .collect();
    let patch = |targets: &[&str], per_file: usize, per_node: usize, tag: &str| {
        let (mut new_nodes, mut edges) = (Vec::new(), Vec::new());
        for f in targets {
            let new: Vec<String> = (0..per_file).map(|k| format!("{f}/{tag}{k}")).collect();
            for id in &new {
                let label = id.rsplit('/').next().unwrap_or("");
                new_nodes.push(json!({"id": id, "kind": "symbol", "label": label, "parentId": f}));
            }
            let old = &children[f];
            for (k, id) in new.iter().enumerate() {
                for j in 0..per_node {
                    let target = if j == 0 { new[(k + 1) % new.len()].clone() } else { old[(k * 7 + j) % old.len()].to_string() };
                    edges.push(json!({"id": format!("{tag}-e{}", edges.len()), "kind": "call", "source": id, "target": target}));
                }
            }
        }
        json!({"nodes": new_nodes, "edges": edges})
    };
    let mut small = patch(&sized[..1], 5, 2, "ps");
    let first8: Vec<Value> = small["edges"].as_array().unwrap().iter().take(8).cloned().collect();
    small["edges"] = Value::Array(first8);
    let large = patch(&sized[1..21], 100, 2, "pl");
    (small, large)
}

enum Via {
    Value,
    #[cfg(feature = "line")]
    Line,
    Run,
}

struct Host {
    via: Via,
    store: arqlet_runtime::session_store::SessionStore,
    session: arqlet_runtime::engine_session::EngineSession,
    id: u64,
}

impl Host {
    /// Sends one request (text) and returns the answer text.
    fn send(&mut self, request: &str) -> String {
        match self.via {
            Via::Run => self.session.run(request),
            Via::Value => {
                let line = format!("{{\"session\":{},\"request\":{request}}}", self.id);
                let message: Value = serde_json::from_str(&line).expect("line");
                drop(line);
                self.store.handle(&message)
            }
            #[cfg(feature = "line")]
            Via::Line => {
                let line = format!("{{\"session\":{},\"request\":{request}}}", self.id);
                self.store.handle_line(&line)
            }
        }
    }
}

fn load_average() -> f64 {
    std::fs::read_to_string("/proc/loadavg")
        .ok()
        .and_then(|t| t.split_whitespace().next().and_then(|x| x.parse().ok()))
        .or_else(|| {
            let out = std::process::Command::new("sysctl").args(["-n", "vm.loadavg"]).output().ok()?;
            // "{ 1.25 1.40 1.52 }", with a decimal comma in some locales.
            String::from_utf8_lossy(&out.stdout).split_whitespace().nth(1)?.replace(',', ".").parse().ok()
        })
        .unwrap_or(f64::NAN)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let path = args.get(1).expect("usage: session-ops GRAPH.json VIA [--no-overview]");
    let via = match args.get(2).map(String::as_str) {
        Some("value") => Via::Value,
        #[cfg(feature = "line")]
        Some("line") => Via::Line,
        Some("run") => Via::Run,
        other => panic!("VIA must be value, line (feature line) or run, not {other:?}"),
    };
    let via_name = args[2].clone();
    let no_overview = args.iter().any(|a| a == "--no-overview");
    let text = std::fs::read_to_string(path).expect("graph file");
    let graph: Value = serde_json::from_str(&text).expect("graph JSON");
    let (small, large) = plan(&graph);
    let parent: BTreeMap<String, Option<String>> = graph["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| (n["id"].as_str().unwrap().to_string(), n["parentId"].as_str().map(String::from)))
        .collect();
    let symbols: Vec<String> = graph["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|n| n["kind"] == "symbol")
        .map(|n| n["id"].as_str().unwrap().to_string())
        .collect();
    let node_count = graph["nodes"].as_array().unwrap().len();
    drop(graph);
    let options = r#"{"levelOfDetail":{"nodes":1000,"edges":3000},"liftEdges":true}"#;
    let mut host = Host {
        via,
        store: arqlet_runtime::session_store::SessionStore::with_limit(None),
        session: Default::default(),
        id: 0,
    };
    if !matches!(host.via, Via::Run) {
        let opened: Value = serde_json::from_str(&host.store.handle(&json!({"session": "open"}))).unwrap();
        host.id = opened["session"].as_u64().unwrap();
    }
    let start = live();
    let mut step = |host: &mut Host, name: &str, request: String| -> Value {
        let before = live();
        PEAK.store(before, Relaxed);
        let load = load_average();
        let t = std::time::Instant::now();
        let answer = host.send(&request);
        let seconds = t.elapsed().as_secs_f64();
        let peak = PEAK.load(Relaxed);
        let request_bytes = request.len();
        let answer_bytes = answer.len();
        // The answer as a value is the tool's, not the session's: what it takes is taken off the kept heap.
        let parsed = live();
        let value: Value = serde_json::from_str(&answer).expect("answer JSON");
        let value_bytes = live().saturating_sub(parsed);
        drop(answer);
        drop(request);
        let kept = live().saturating_sub(start).saturating_sub(value_bytes);
        let ok = value["ok"].as_bool() == Some(true);
        let row = json!({"via": via_name, "nodes": node_count, "message": name, "ok": ok,
            "error": if ok { Value::Null } else { value["error"].clone() },
            "keptMB": mb(kept), "peakAboveRequestMB": mb(peak.saturating_sub(before)),
            "requestMB": mb(request_bytes), "answerMB": mb(answer_bytes), "seconds": (seconds * 100.0).round() / 100.0, "load1": load,
            "parts": if name.starts_with("memory") { value["parts"].clone() } else { Value::Null }});
        println!("{row}");
        value
    };
    let import = format!("{{\"op\":\"import\",\"limit\":10000,\"options\":{options},\"graph\":{}}}", text.trim());
    let first = step(&mut host, "import", import);
    let collapsed: Vec<String> = first["collapsedIds"]
        .as_array()
        .map(|c| c.iter().filter_map(|x| x.as_str().map(String::from)).collect())
        .unwrap_or_default();
    let shown: BTreeSet<String> = first["scene"]["nodes"]
        .as_array()
        .map(|n| n.iter().filter_map(|x| x["id"].as_str().map(String::from)).collect())
        .unwrap_or_default();
    // The import's answer is not kept beside the session: a host that holds on to the scene is not what is measured.
    drop(first);
    let target = collapsed.iter().find(|c| shown.contains(c.as_str())).cloned();
    drop(shown);
    if let Some(target) = &target {
        step(&mut host, "toggle-open", json!({"op": "toggle", "nodeId": target, "timings": true}).to_string());
        step(&mut host, "toggle-close", json!({"op": "toggle", "nodeId": target, "scene": false, "timings": true}).to_string());
    }
    let hidden: BTreeSet<&str> = collapsed.iter().map(String::as_str).collect();
    let under = |id: &str| {
        let mut p = parent.get(id).cloned().flatten();
        while let Some(x) = p {
            if hidden.contains(x.as_str()) {
                return true;
            }
            p = parent.get(&x).cloned().flatten();
        }
        false
    };
    if let Some(symbol) = symbols.iter().find(|s| under(s)) {
        step(&mut host, "reveal", json!({"op": "reveal", "nodeIds": [symbol], "timings": true}).to_string());
    }
    step(&mut host, "columns", json!({"op": "columns", "timings": true}).to_string());
    step(&mut host, "patch-small", json!({"op": "patch", "patch": small, "timings": true}).to_string());
    step(&mut host, "patch-large", json!({"op": "patch", "patch": large, "timings": true}).to_string());
    step(&mut host, "memory", json!({"op": "memory"}).to_string());
    if !no_overview {
        let request = format!(
            "{{\"op\":\"overview\",\"threads\":1,\"workBudget\":1000000000,\"timings\":true,\"graph\":{}}}",
            text.trim()
        );
        let o = step(&mut host, "overview-first", request);
        if o["ok"].as_bool() == Some(true) {
            // The request is built in a block: the places and the answer they come from are the tool's, and gone before
            // the message is sent.
            let request = {
                let ov = &o["overview"];
                let ids = ov["ids"].as_array().cloned().unwrap_or_default();
                let mut places = serde_json::Map::new();
                for (k, id) in ids.iter().enumerate() {
                    places.insert(id.as_str().unwrap().to_string(), json!({"x": ov["x"][k], "y": ov["y"][k], "r": ov["r"][k]}));
                }
                json!({"op": "overview", "threads": 1, "workBudget": 1_000_000_000u64, "start": {"nodes": places}, "timings": true})
                    .to_string()
            };
            drop(o);
            step(&mut host, "overview-byid", request);
        }
    }
    step(&mut host, "memory-end", json!({"op": "memory"}).to_string());
    let timed = format!(
        "{{\"op\":\"import\",\"limit\":10000,\"options\":{options},\"timings\":true,\"graph\":{}}}",
        text.trim()
    );
    step(&mut host, "import-timed", timed);
}
