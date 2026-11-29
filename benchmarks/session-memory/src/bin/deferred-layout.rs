//! Deferred layout (#294) at 100 000 to 1 000 000 nodes: ROUNDS revisions of the graph, each changing FRACTION of the nodes
//! of the one before, applied to a resident session through `diff` with `apply`, either with the layout per patch
//! (`per-patch`) or deferred (`deferred`, `layout: "defer"`), and then one view request (`scene`). One process per
//! measurement; the counted heap is a counting allocator's. The first view is the #249 one (limit 10 000, level of detail
//! 1000/3000, lifted edges), as in `graph-diff`.
//!
//! Usage: `deferred-layout GRAPH.json FRACTION ROUNDS per-patch|deferred`. One JSON line per step on stdout.
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::alloc::{GlobalAlloc, Layout, System};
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


/// The revision: `fraction` of the nodes changed, as the header says.
fn revise(graph: &Value, fraction: f64, round: usize) -> Value {
    let nodes = graph["nodes"].as_array().expect("nodes");
    let edges = graph["edges"].as_array().expect("edges");
    let parents: BTreeSet<&str> = nodes.iter().filter_map(|n| n["parentId"].as_str()).collect();
    let leaves: Vec<usize> = (0..nodes.len())
        .filter(|&i| nodes[i]["kind"] == "symbol" && !parents.contains(nodes[i]["id"].as_str().unwrap()))
        .collect();
    let files: Vec<&str> = nodes.iter().filter(|n| n["kind"] == "file").filter_map(|n| n["id"].as_str()).collect();
    let total = ((nodes.len() as f64 * fraction).round() as usize).max(4);
    let quarter = total / 4;
    let stride = (leaves.len() / (2 * quarter).max(1)).max(1);
    let mut relabel = BTreeSet::new();
    let mut remove = BTreeSet::new();
    for k in 0..quarter {
        relabel.insert(leaves[(2 * k * stride + round) % leaves.len()]);
        remove.insert(leaves[((2 * k + 1) * stride + round) % leaves.len()]);
    }
    let removed_ids: BTreeSet<&str> = remove.iter().map(|&i| nodes[i]["id"].as_str().unwrap()).collect();
    let mut out_nodes: Vec<Value> = Vec::with_capacity(nodes.len() + quarter);
    for (i, n) in nodes.iter().enumerate() {
        if remove.contains(&i) {
            continue;
        }
        let mut n = n.clone();
        if relabel.contains(&i) {
            n["label"] = json!(format!("{}*", n["label"].as_str().unwrap_or("")));
        }
        out_nodes.push(n);
    }
    let mut out_edges: Vec<Value> = Vec::with_capacity(edges.len() + 2 * quarter);
    let estride = (edges.len() / quarter.max(1)).max(1);
    let moved: BTreeSet<usize> = (0..quarter).map(|k| (k * estride + 1 + round) % edges.len()).collect();
    for (i, e) in edges.iter().enumerate() {
        let s = e["source"].as_str().unwrap();
        let t = e["target"].as_str().unwrap_or("");
        if removed_ids.contains(s) || removed_ids.contains(t) {
            continue;
        }
        let mut e = e.clone();
        if moved.contains(&i) {
            let to = nodes[(i * 7 + 3) % nodes.len()]["id"].as_str().unwrap();
            if !removed_ids.contains(to) && to != s {
                e["target"] = json!(to);
            }
        }
        out_edges.push(e);
    }
    for k in 0..quarter {
        let file = files[(k * 13 + 5 + round * 7) % files.len()];
        let id = format!("{file}/rev{round}_{k}");
        out_nodes.push(json!({"id": id, "kind": "symbol", "label": format!("rev{round}_{k}"), "parentId": file}));
        for j in 0..2 {
            let to = nodes[(k * 31 + j * 17 + 11) % nodes.len()]["id"].as_str().unwrap();
            if !removed_ids.contains(to) {
                out_edges.push(json!({"id": format!("rev-e{round}_{k}-{j}"), "kind": "call", "source": id, "target": to}));
            }
        }
    }
    json!({"nodes": out_nodes, "edges": out_edges})
}


fn main() {
    let args: Vec<String> = std::env::args().collect();
    let usage = "usage: deferred-layout GRAPH.json FRACTION ROUNDS per-patch|deferred";
    let path = args.get(1).expect(usage);
    let fraction: f64 = args.get(2).expect(usage).parse().expect("FRACTION");
    let rounds: usize = args.get(3).expect(usage).parse().expect("ROUNDS");
    let mode = args.get(4).expect(usage).clone();
    let defer = match mode.as_str() {
        "per-patch" => false,
        "deferred" => true,
        other => panic!("MODE must be per-patch or deferred, not {other:?}"),
    };
    let text = std::fs::read_to_string(path).expect("graph file");
    let nodes_before = text.matches("\"parentId\"").count();
    let options = r#"{"levelOfDetail":{"nodes":1000,"edges":3000},"liftEdges":true}"#;
    let mut session = arqlet_runtime::engine_session::EngineSession::default();
    let step = |name: &str, round: usize, session: &mut arqlet_runtime::engine_session::EngineSession, request: String, held: usize| -> Value {
        let before = live();
        PEAK.store(before, Relaxed);
        let load = load_average();
        let t = std::time::Instant::now();
        let answer = session.run(&request);
        let seconds = t.elapsed().as_secs_f64();
        let peak = PEAK.load(Relaxed);
        let answer_bytes = answer.len();
        drop(request);
        let value: Value = serde_json::from_str(&answer).expect("answer JSON");
        drop(answer);
        let ok = value["ok"].as_bool() == Some(true);
        let mut row = json!({"mode": mode, "fraction": fraction, "rounds": rounds, "round": round, "step": name, "ok": ok,
            "error": if ok { Value::Null } else { value["error"].clone() },
            "seconds": (seconds * 1000.0).round() / 1000.0, "peakAboveBeforeMB": mb(peak.saturating_sub(before)),
            "keptMinusToolTextsMB": mb(live().saturating_sub(held)), "answerMB": mb(answer_bytes), "load1": load});
        for key in ["revision", "layoutVersion", "layoutPending", "pendingPatches", "applied", "total", "nodes"] {
            if !value[key].is_null() {
                row[key] = value[key].clone();
            }
        }
        if let Some(p) = value["parts"]["pendingLayout"].as_u64() {
            row["pendingLayoutBytes"] = json!(p);
        }
        if let Some(p) = value["patch"].as_object() {
            for k in ["nodes", "edges", "removeNodes", "removeEdges"] {
                row[format!("patch_{k}")] = json!(p.get(k).and_then(Value::as_array).map_or(0, Vec::len));
            }
        }
        println!("{row}");
        value
    };
    let import = format!("{{\"op\":\"import\",\"limit\":10000,\"options\":{options},\"scene\":false,\"graph\":{}}}", text.trim());
    step("import", 0, &mut session, import, text.len());
    let mut current = text;
    let nodes_start = nodes_before;
    let _ = nodes_start;
    let layout = if defer { ",\"layout\":\"defer\"" } else { "" };
    for round in 0..rounds {
        // The revision of the one before, made outside the measurement (its texts are not the session's).
        let revision_text = {
            let graph: Value = serde_json::from_str(&current).expect("graph JSON");
            drop(current);
            let next = revise(&graph, fraction, round);
            drop(graph);
            next.to_string()
        };
        let request = format!("{{\"op\":\"diff\",\"apply\":true,\"scene\":false{layout},\"graph\":{revision_text}}}");
        step("diff-apply", round + 1, &mut session, request, revision_text.len());
        current = revision_text;
    }
    let held = current.len();
    drop(current);
    step("memory", rounds, &mut session, json!({"op": "memory"}).to_string(), held);
    // The one view request: the scene of the current graph.
    step("view-scene", rounds, &mut session, json!({"op": "scene"}).to_string(), held);
    step("memory-after", rounds, &mut session, json!({"op": "memory"}).to_string(), held);
}
