//! Measurement driver for #859 (provisional, measures only): what a write, a row diff and a full pass cost on a session in each form
//! it can hold its graph in, so that the write model of 0.19 is chosen on figures (#528 in place, #580 copy on write, #856 delta over
//! the compact base, #550 full passes over chunks).
//!
//!   cargo run --release -p arqlet-runtime --features query --example write_costs -- NODES FORM GROUP [REP]
//!
//! FORM: `flat` (the import of `regress_551`: the unbounded path; every case starts from the flat source: the first writes of a stretch take the flat path),
//! `chunked` (the same import; before a write case, five untimed label changes that net to nothing start the chunked source of ADR
//! 0053, so the case runs on chunks) or `compact` (bounded import, `graphForm: "compact"`, ADR 0048: the one form that needs a bound).
//! GROUP: `writes` (small patch add, change and remove of 10 nodes and 10 edges each; large patch, the same at 1 % of the nodes and of
//! the edges) or `reads` (`diffRows` of the first page after a small patch; full passes: queries over all nodes and all edges, cold and
//! warm, and `exportRows` pages). One process per run: the driver (`benchmarks/write-costs.sh`) wraps it in `/usr/bin/time -l`.
//!
//! One JSON line per case: wall time, thread CPU time, instructions retired (macOS), the `memory` total after the case, the FNV-1a hash
//! of the answer with its volatile fields left out (`answerHash`) and of the state read back after the case (`stateHash`), and, for a case
//! the form does not run, `supported: false` with the refusal text. Writes use `layout: "defer"` and `scene: false`: the cost measured is
//! the write, not a layout of 1M nodes. Nothing here is a result; results go to `benchmarks/results/`.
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

/// A containment forest (depth 3) and `2.2 N` edges, mostly local.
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
    // The node the chunked form's warm-up changes (no case touches it): in the graph, so that every form holds the same one.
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

fn fnv(text: &str) -> u64 {
    text.bytes().fold(0xcbf29ce484222325u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x100000001b3)
    })
}

/// The answer as a host reads it, without what differs between sessions that hold the same graph (revision counters, timings, the
/// session's own sizes): the hash of what remains is the byte comparison between forms.
fn stable(answer: &Value) -> String {
    fn walk(v: &mut Value) {
        match v {
            Value::Object(m) => {
                for key in [
                    "revision",
                    "sequence",
                    "pendingPatches",
                    "next",
                    "elapsedMs",
                    "timings",
                    "contentRevision",
                    "viewRevision",
                    "layoutVersion",
                    "layoutRevision",
                    "log",
                    "memory",
                    "profile",
                ] {
                    m.remove(key);
                }
                m.values_mut().for_each(walk);
            }
            Value::Array(a) => a.iter_mut().for_each(walk),
            _ => {}
        }
    }
    let mut v = answer.clone();
    walk(&mut v);
    v.to_string()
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

struct Ctx {
    nodes: usize,
    edges: usize,
    form: String,
    rep: usize,
}

impl Ctx {
    /// One timed request (or several, `requests`): the answers, and the line.
    fn case(&self, s: &Session, name: &str, requests: &[String], state: bool) -> Vec<Value> {
        let (i0, c0, t0) = (instructions(), thread_cpu_ms(), Instant::now());
        let answers: Vec<Value> = requests.iter().map(|r| s.run(r)).collect();
        let wall = t0.elapsed().as_secs_f64() * 1e3;
        let (i1, c1) = (instructions(), thread_cpu_ms());
        let mut line = json!({"measure": "case", "nodes": self.nodes, "edges": self.edges, "form": self.form, "case": name, "rep": self.rep,
            "load1": load(), "wallMs": (wall * 100.).round() / 100.});
        if let (Some(a), Some(b)) = (i0, i1) {
            line["instructions"] = json!(b - a);
        }
        if let (Some(a), Some(b)) = (c0, c1) {
            line["threadCpuMs"] = json!(((b - a) * 100.).round() / 100.);
        }
        let refused = answers.iter().find(|a| a["ok"] != json!(true));
        if let Some(r) = refused {
            line["supported"] = json!(false);
            line["refusal"] = json!(r["message"]
                .as_str()
                .or(r["error"].as_str())
                .unwrap_or("refused")
                .chars()
                .take(300)
                .collect::<String>());
            line["refusalError"] = r["error"].clone();
        } else {
            line["supported"] = json!(true);
            let text: String = answers.iter().map(stable).collect::<Vec<_>>().join("\n");
            if std::env::var("SHOW_ANSWERS").is_ok() {
                eprintln!("{name}: {}", text.chars().take(400).collect::<String>());
            }
            line["answerBytes"] = json!(text.len());
            line["answerHash"] = json!(format!("{:016x}", fnv(&text)));
        }
        if state {
            let text: String = STATE_QUERIES.iter().map(|q| stable(&s.run(q))).collect();
            line["stateHash"] = json!(format!("{:016x}", fnv(&text)));
        }
        let mem = s.run("{\"op\":\"memory\"}");
        line["heldBytes"] = mem["total"].clone();
        println!("{line}");
        answers
    }
}

fn patch(body: &str) -> String {
    format!("{{\"op\":\"patch\",\"patch\":{body},\"layout\":\"defer\",\"scene\":false}}")
}

fn list(items: impl Iterator<Item = String>) -> String {
    items.collect::<Vec<_>>().join(",")
}

/// A patch that adds `k` nodes (ids `{p}{i}`) under the first root and `k_e` edges (`{p}e{i}`) between existing nodes.
fn add_patch(p: &str, k: usize, k_e: usize, n: usize) -> String {
    let nodes = list((0..k).map(|i| {
        format!("{{\"id\":\"{p}{i}\",\"kind\":\"fn\",\"label\":\"{p}{i}\",\"parentId\":\"n0\"}}")
    }));
    let edges = list((0..k_e).map(|i| {
        format!(
            "{{\"id\":\"{p}e{i}\",\"kind\":\"uses\",\"source\":\"n{}\",\"target\":\"n{}\"}}",
            (i * 7919) % n,
            (i * 104729 + 3) % n
        )
    }));
    patch(&format!("{{\"nodes\":[{nodes}],\"edges\":[{edges}]}}"))
}

fn change_patch(tag: &str, nodes: &[usize], edges: &[usize]) -> String {
    let n = list(
        nodes
            .iter()
            .map(|i| format!("{{\"id\":\"n{i}\",\"kind\":\"changed\",\"label\":\"{tag} {i}\"}}")),
    );
    let e = list(
        edges
            .iter()
            .map(|i| format!("{{\"id\":\"e{i}\",\"kind\":\"owns\"}}")),
    );
    patch(&format!("{{\"changeNodes\":[{n}],\"changeEdges\":[{e}]}}"))
}

fn remove_patch(p: &str, k: usize, k_e: usize) -> String {
    let n = list((0..k).map(|i| format!("\"{p}{i}\"")));
    let e = list((0..k_e).map(|i| format!("\"{p}e{i}\"")));
    patch(&format!("{{\"removeNodes\":[{n}],\"removeEdges\":[{e}]}}"))
}

/// The state read back after a write: the counts of the nodes and of the edges by kind (a `query` is one of the reads that leave a chunked
/// source as it is; an `exportRows` would make it flat again and the next case would not run on chunks). The patches of the cases change
/// the `kind` of the nodes and edges they change, so that a change shows in the counts.
const STATE_QUERIES: [&str; 2] = [
    "{\"op\":\"query\",\"query\":\"MATCH (n) RETURN n.kind AS k, count(*) AS c ORDER BY k\"}",
    "{\"op\":\"query\",\"query\":\"MATCH ()-[e]->() RETURN e.kind AS k, count(*) AS c ORDER BY k\"}",
];

/// The `base` of a `diffRows`: `{kind, id, hash}` of every row, read by paging `exportRows`; the refusal when the form gives none.
fn full_base(s: &Session) -> Result<String, Value> {
    let mut text = String::from("{\"hashVersion\":1,\"rows\":[");
    let mut cursor: Option<Value> = None;
    let mut first = true;
    loop {
        let mut request = json!({"op": "exportRows", "limit": 10000});
        if let Some(c) = &cursor {
            request["cursor"] = c.clone();
        }
        let answer = s.run(&request.to_string());
        if answer["ok"] != json!(true) {
            return Err(answer);
        }
        for row in answer["rows"].as_array().into_iter().flatten() {
            if !first {
                text.push(',');
            }
            first = false;
            write!(
                text,
                "{{\"kind\":{},\"id\":{},\"hash\":{}}}",
                row["kind"], row["id"], row["hash"]
            )
            .unwrap();
        }
        match answer.get("next").filter(|n| !n.is_null()) {
            Some(n) => cursor = Some(n.clone()),
            None => break,
        }
    }
    text.push_str("]}");
    Ok(text)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let nodes: usize = args.get(1).and_then(|n| n.parse().ok()).expect("NODES");
    let form = args
        .get(2)
        .map(String::as_str)
        .expect("FORM: flat, chunked or compact");
    let group = args
        .get(3)
        .map(String::as_str)
        .expect("GROUP: writes or reads");
    let rep: usize = args.get(4).and_then(|r| r.parse().ok()).unwrap_or(0);
    let (text, edges) = graph(nodes);
    let store = SharedSessionStore::with_limit(None);
    let id = store.open_with(Writes::Copy);
    let s = Session { store, id };
    let ctx = Ctx {
        nodes,
        edges,
        form: form.into(),
        rep,
    };
    println!(
        "{}",
        json!({"measure": "environment", "nodes": nodes, "edges": edges, "form": form, "group": group, "rep": rep, "load1": load(),
        "counters": instructions().is_some(), "graphBytes": text.len()})
    );
    // The import: unbounded for the flat and the chunked form, bounded for the compact one (1,000 nodes of the view).
    // The import needs a `limit` (at most 10,000). The flat and the chunked form take the import of `regress_551`, whose view (the
    // roots, `levelOfDetail` depth 0) leaves the whole graph to the source: the unbounded path (`full_graph` none). The compact form
    // is bounded by its nature (1,000 nodes of the view, ADR 0048).
    let mut import = json!({"op": "import", "layout": "defer", "scene": false, "limit": nodes.min(10_000),
        "options": {"levelOfDetail": {"depth": 0}}});
    if form == "compact" {
        import["limit"] = json!(1000.min(nodes.saturating_sub(1)).max(1));
        import["graphForm"] = json!("compact");
        import.as_object_mut().unwrap().remove("options");
    }
    let mut request = import.to_string();
    request.pop();
    request.push_str(",\"graph\":");
    request.push_str(&text);
    request.push('}');
    drop(text);
    ctx.case(&s, "import", &[request], false);
    // The first layout of the view (as `regress_551` does; untimed): a session with the import still pending does not start chunks.
    if form != "compact" {
        let laid = s.run("{\"op\":\"layout\",\"scene\":false}");
        assert_eq!(laid["ok"], json!(true), "{laid}");
    }
    let mem = s.run("{\"op\":\"memory\"}");
    println!(
        "{}",
        json!({"measure": "form", "form": form, "graphForm": mem["graphForm"], "graphFormRequested": mem["graphFormRequested"],
        "graphFormReason": mem["graphFormReason"], "parts": mem["parts"]})
    );

    // Back to the flat source: any read that is not a write finds it (ADR 0053, slice 4) and the count of flat deferred writes starts again.
    let flat_start = |s: &Session| {
        s.run("{\"op\":\"exportRows\",\"limit\":1}");
    };
    // Starts the chunked source: four label changes of `warm` on the flat path, the fifth (which restores the label) makes the chunks.
    let chunk_start = |s: &Session| {
        flat_start(s);
        for t in 1..=4 {
            s.run(&patch(&format!(
                "{{\"changeNodes\":[{{\"id\":\"warm\",\"label\":\"warm{t}\"}}]}}"
            )));
        }
        s.run(&patch(
            "{\"changeNodes\":[{\"id\":\"warm\",\"label\":\"warm\"}]}",
        ));
    };
    let prime = |s: &Session| match form {
        "chunked" => chunk_start(s),
        "flat" => flat_start(s),
        _ => {}
    };

    let small = 10usize;
    let large_n = (nodes / 100).max(1);
    let large_e = (edges / 100).max(1);
    // Nodes and edges the changes name: spread over the graph (7919 is prime, so no repeats below the sizes).
    let spread =
        |k: usize, n: usize| -> Vec<usize> { (0..k).map(|i| (i * 7919 + 11) % n).collect() };
    match group {
        "writes" => {
            for (label, kn, ke) in [("small", small, small), ("large", large_n, large_e)] {
                let p = format!("{}a", &label[..1]);
                prime(&s);
                ctx.case(
                    &s,
                    &format!("{label}_add"),
                    &[add_patch(&p, kn, ke, nodes)],
                    true,
                );
                ctx.case(
                    &s,
                    &format!("{label}_change"),
                    &[change_patch(label, &spread(kn, nodes), &spread(ke, edges))],
                    true,
                );
                ctx.case(
                    &s,
                    &format!("{label}_remove"),
                    &[remove_patch(&p, kn, ke)],
                    true,
                );
            }
        }
        "reads" => {
            // Full passes (#550). The query index is built by the first one (cold); the second finds it (warm).
            let nodes_q = "{\"op\":\"query\",\"query\":\"MATCH (n) RETURN n.kind AS k, count(*) AS c ORDER BY k\"}".to_string();
            let edges_q = "{\"op\":\"query\",\"query\":\"MATCH (a)-[e]->(b) RETURN e.kind AS k, count(*) AS c ORDER BY k\"}".to_string();
            prime(&s);
            ctx.case(&s, "full_nodes_query_cold", &[nodes_q.clone()], false);
            ctx.case(&s, "full_nodes_query_warm", &[nodes_q], false);
            ctx.case(&s, "full_edges_query_cold", &[edges_q.clone()], false);
            ctx.case(&s, "full_edges_query_warm", &[edges_q], false);
            // Row export: the first page, and the first `MAX_PAGES` (default 3) pages by cursor. Each page passes over the graph (a full export of 180k nodes and 400k edges is 58 pages and takes minutes: not in the sweep).
            prime(&s);
            ctx.case(
                &s,
                "export_rows_first_page",
                &["{\"op\":\"exportRows\",\"limit\":10000}".to_string()],
                false,
            );
            {
                let max_pages: usize = std::env::var("MAX_PAGES")
                    .ok()
                    .and_then(|p| p.parse().ok())
                    .unwrap_or(3);
                let mut cursor: Option<Value> = None;
                let (i0, t0) = (instructions(), Instant::now());
                let (mut pages, mut bytes, mut refused) = (0usize, 0usize, None);
                loop {
                    let mut request = json!({"op": "exportRows", "limit": 10000});
                    if let Some(c) = &cursor {
                        request["cursor"] = c.clone();
                    }
                    let answer = s.run(&request.to_string());
                    if answer["ok"] != json!(true) {
                        refused = Some(answer);
                        break;
                    }
                    pages += 1;
                    bytes += answer.to_string().len();
                    if pages >= max_pages {
                        break;
                    }
                    match answer.get("next").filter(|n| !n.is_null()) {
                        Some(n) => cursor = Some(n.clone()),
                        None => break,
                    }
                }
                let mut line = json!({"measure": "case", "nodes": nodes, "edges": edges, "form": form, "case": "export_rows_pages", "rep": rep,
                    "load1": load(), "wallMs": (t0.elapsed().as_secs_f64() * 1e5).round() / 100., "pages": pages, "answerBytes": bytes, "supported": refused.is_none()});
                if let (Some(a), Some(b)) = (i0, instructions()) {
                    line["instructions"] = json!(b - a);
                }
                if let Some(r) = refused {
                    line["refusal"] = r["message"].clone();
                    line["refusalError"] = r["error"].clone();
                }
                println!("{line}");
            }
            // The passes run first, on the graph as imported, so that the forms answer over the same graph (`answerHash` compares them).
            // The row diff after a small patch: the host holds the hashes of every row it wrote (`base`, read by paging an export before
            // the patch, untimed), the patch changes ten nodes and adds ten (three of which it removes again), and `diffRows` says what
            // differs. The base must be complete: a base of the first page alone would show every later row as added.
            prime(&s);
            let before = full_base(&s);
            if let Ok(base) = before {
                prime(&s);
                let ids: Vec<usize> = (1..11).collect();
                s.run(&add_patch("da", small, 0, nodes));
                s.run(&change_patch("diff", &ids, &[]));
                s.run(&remove_patch("da", 3, 0));
                let request = format!("{{\"op\":\"diffRows\",\"limit\":10000,\"base\":{base}}}");
                drop(base);
                let answers = ctx.case(&s, "diff_rows_after_small_patch", &[request], false);
                if let Some(a) = answers.first().filter(|a| a["ok"] == json!(true)) {
                    let count = |op: &str| {
                        a["rows"]
                            .as_array()
                            .map_or(0, |r| r.iter().filter(|x| x["op"] == json!(op)).count())
                    };
                    println!(
                        "{}",
                        json!({"measure": "diffCounts", "form": form, "add": count("add"), "change": count("change"), "remove": count("remove")})
                    );
                }
            } else {
                // The form refuses the export: the diff case says so with the same refusal.
                ctx.case(
                    &s,
                    "diff_rows_after_small_patch",
                    &["{\"op\":\"diffRows\",\"limit\":10000}".to_string()],
                    false,
                );
            }
        }
        other => panic!("GROUP must be writes or reads, not {other}"),
    }
    s.store.close(s.id);
}
