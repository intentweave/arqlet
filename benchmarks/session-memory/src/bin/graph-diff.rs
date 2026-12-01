//! Cost of `diff` (#277) at 100 000 to 1 000 000 nodes: the patch derived from a new revision of the graph, applied to a
//! resident session, against reloading and importing the new revision. One process per measurement, so that the counted
//! heap (a counting allocator, not resident memory) is the measurement's own.
//!
//! Usage: `graph-diff GRAPH.json FRACTION MODE`, MODE one of
//! - `diff`: import GRAPH as the #249 first view (limit 10 000, level of detail 1000/3000, lifted edges), then `diff` of the
//!   revision (no apply), then `diff` with `apply: true` on the same session;
//! - `reload`: import GRAPH, drop that session, import the revision into a new session (what a host without deltas does).
//!
//! The revision changes FRACTION of the nodes, deterministically (a stride through the nodes), in four equal parts: a leaf
//! symbol gets a new label, a leaf symbol is removed (with its edges), a symbol is added to a file (with two edges), and an
//! edge is moved to another target. One JSON line per step on stdout.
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
fn revise(graph: &Value, fraction: f64) -> Value {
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
        relabel.insert(leaves[(2 * k * stride) % leaves.len()]);
        remove.insert(leaves[((2 * k + 1) * stride) % leaves.len()]);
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
    let moved: BTreeSet<usize> = (0..quarter).map(|k| (k * estride + 1) % edges.len()).collect();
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
        let file = files[(k * 13 + 5) % files.len()];
        let id = format!("{file}/rev{k}");
        out_nodes.push(json!({"id": id, "kind": "symbol", "label": format!("rev{k}"), "parentId": file}));
        for j in 0..2 {
            let to = nodes[(k * 31 + j * 17 + 11) % nodes.len()]["id"].as_str().unwrap();
            if !removed_ids.contains(to) {
                out_edges.push(json!({"id": format!("rev-e{k}-{j}"), "kind": "call", "source": id, "target": to}));
            }
        }
    }
    json!({"nodes": out_nodes, "edges": out_edges})
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let usage = "usage: graph-diff GRAPH.json FRACTION diff|reload";
    let path = args.get(1).expect(usage);
    let fraction: f64 = args.get(2).expect(usage).parse().expect("FRACTION");
    let mode = args.get(3).expect(usage).clone();
    let text = std::fs::read_to_string(path).expect("graph file");
    let graph: Value = serde_json::from_str(&text).expect("graph JSON");
    let nodes_before = graph["nodes"].as_array().unwrap().len();
    // FRACTION 0: the revision is the graph itself (nothing changed).
    let revision = if fraction == 0.0 { graph.clone() } else { revise(&graph, fraction) };
    if mode == "phases" {
        // Where `diff` spends its time, outside a session: reading the revision, preparing it, comparing it.
        drop(graph);
        let revision_text = revision.to_string();
        drop(revision);
        let ms = |t: std::time::Instant| (t.elapsed().as_secs_f64() * 1e5).round() / 100.0;
        let t = std::time::Instant::now();
        let old: arqlet_model::Graph = serde_json::from_str(&text).expect("old");
        let read_old = ms(t);
        let t = std::time::Instant::now();
        let new: arqlet_model::Graph = serde_json::from_str(&revision_text).expect("new");
        let read_new = ms(t);
        let t = std::time::Instant::now();
        let (old, _) = arqlet_runtime::diff::resolved_revision(old).expect("old valid");
        let prepare_old = ms(t);
        let t = std::time::Instant::now();
        let (new, omitted) = arqlet_runtime::diff::resolved_revision(new).expect("new valid");
        let prepare_new = ms(t);
        let t = std::time::Instant::now();
        let diff = arqlet_runtime::diff::diff_graphs(&old, &new);
        let compare = ms(t);
        println!("{}", json!({"mode": mode, "nodes": nodes_before, "fraction": fraction, "readNewMs": read_new,
            "readOldMs": read_old, "prepareNewMs": prepare_new, "prepareOldMs": prepare_old, "compareMs": compare,
            "omitted": omitted, "empty": diff.is_empty(), "patchNodes": diff.patch.nodes.len(),
            "patchEdges": diff.patch.edges.len(), "load1": load_average()}));
        return;
    }
    // PAYLOAD=1: every node of the first graph has two properties, loaded as a payload after the import; the revision's
    // `payload` is the complete table again, with `tier` changed on every 1000th node (and on every node of the revision
    // that the first graph did not have: it has no properties yet).
    let with_payload = std::env::var("PAYLOAD").is_ok_and(|v| v == "1");
    let table = |nodes: &Value, changed: bool| -> String {
        let mut out = String::from("{\"nodes\":{");
        for (k, n) in nodes.as_array().unwrap().iter().enumerate() {
            if k > 0 {
                out.push(',');
            }
            let tier = if changed && k % 1000 == 7 { 99 } else { k % 7 };
            out.push_str(&format!("{}:{{\"owner\":\"team{}\",\"tier\":{}}}", n["id"], k % 50, tier));
        }
        out.push_str("}}");
        out
    };
    let first_payload = with_payload.then(|| table(&graph["nodes"], false));
    let revision_payload = with_payload.then(|| table(&revision["nodes"], fraction > 0.0));
    drop(graph);
    let revision_text = revision.to_string();
    drop(revision);
    let options = r#"{"levelOfDetail":{"nodes":1000,"edges":3000},"liftEdges":true}"#;
    let import = |body: &str| format!("{{\"op\":\"import\",\"limit\":10000,\"options\":{options},\"scene\":false,\"graph\":{body}}}");
    let mut session = arqlet_runtime::engine_session::EngineSession::default();
    let step = |name: &str, session: &mut arqlet_runtime::engine_session::EngineSession, request: String, extra: Value| -> Value {
        let before = live();
        PEAK.store(before, Relaxed);
        let load = load_average();
        let t = std::time::Instant::now();
        let answer = session.run(&request);
        let seconds = t.elapsed().as_secs_f64();
        let peak = PEAK.load(Relaxed);
        let request_bytes = request.len();
        let answer_bytes = answer.len();
        drop(request);
        let value: Value = serde_json::from_str(&answer).expect("answer JSON");
        drop(answer);
        let ok = value["ok"].as_bool() == Some(true);
        let mut row = json!({"mode": mode, "nodes": nodes_before, "fraction": fraction, "step": name, "ok": ok,
            "error": if ok { Value::Null } else { value["error"].clone() },
            "seconds": (seconds * 1000.0).round() / 1000.0, "peakAboveRequestMB": mb(peak.saturating_sub(before)),
            "keptMB": mb(live()), "requestMB": mb(request_bytes), "answerMB": mb(answer_bytes), "load1": load});
        for key in ["applied", "expressible", "nodes", "edges", "reasons"] {
            if !value[key].is_null() {
                row[format!("answer_{key}")] = value[key].clone();
            }
        }
        if let Some(p) = value["patch"].as_object() {
            for k in ["nodes", "edges", "removeNodes", "removeEdges"] {
                row[format!("patch_{k}")] = json!(p.get(k).and_then(Value::as_array).map_or(0, Vec::len));
            }
        }
        if let (Value::Object(row), Value::Object(extra)) = (&mut row, extra) {
            row.extend(extra);
        }
        println!("{row}");
        value
    };
    step("import", &mut session, import(text.trim()), json!({}));
    drop(text);
    if let Some(table) = &first_payload {
        let set = format!("{{\"op\":\"payload\",\"set\":{table},\"scene\":false}}");
        step("payload", &mut session, set, json!({}));
    }
    match mode.as_str() {
        "diff" => {
            let payload = revision_payload.as_ref().map_or(String::new(), |t| format!(",\"payload\":{t}"));
            let diff = |apply: bool| format!("{{\"op\":\"diff\",\"apply\":{apply},\"scene\":false{payload},\"graph\":{revision_text}}}");
            step("diff", &mut session, diff(false), json!({}));
            step("diff-apply", &mut session, diff(true), json!({}));
            // What the session holds afterwards, as a check that the apply took the revision's node count.
            step("memory", &mut session, json!({"op": "memory"}).to_string(), json!({}));
        }
        "reload" => {
            drop(session);
            let mut fresh = arqlet_runtime::engine_session::EngineSession::default();
            step("reload-import", &mut fresh, import(&revision_text), json!({}));
            step("memory", &mut fresh, json!({"op": "memory"}).to_string(), json!({}));
        }
        other => panic!("MODE must be diff or reload, not {other:?}"),
    }
}
