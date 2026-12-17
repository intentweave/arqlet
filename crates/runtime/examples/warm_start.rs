//! Measurement driver for #591 (ADR 0046, stage 0): warm start, `load` of a snapshot against `import`, at about 450k nodes.
//! Provisional; measures only, changes no behaviour. Results: `benchmarks/results/warm-start-20261212.md`.
//!
//! One process runs one step, so each step starts cold, as a serve process does (`benchmarks/warm-start.mjs` is the Node and
//! WASM twin, `benchmarks/warm-start.sh` interleaves them):
//!
//! ```sh
//! cargo run --release -p arqlet-runtime --example warm_start -- gen DIR [NODES EDGES PROPBYTES]   # writes DIR/graph.json, DIR/payload.json (outside the repository)
//! warm_start import DIR [props]     # import (and payload) from the files
//! warm_start export DIR [props]     # import, then export (and content); writes DIR/snapshot[-props].json (+ content.json)
//! warm_start graph-binary DIR       # (ADR 0046 stage 2) graph.json as a graph file, DIR/graph.arqb
//! warm_start import-binary DIR      # import of graph.arqb through the framed call (the same request as `import`)
//! warm_start load DIR [props]       # load of the exported snapshot (with content for `props`)
//! warm_start export-stream DIR [props]   # (#911) the binary export in chunks of 1 MiB to DIR/snapshot[-props]-stream.arqb
//! warm_start load-stream|load-buffered DIR [props]   # (#911) load of DIR/snapshot[-props].arqb in chunks, or read whole
//! warm_start breakdown DIR [props]  # JSON parse (Value, typed), clone, from_value, CRC-32C, against the whole load
//! ```
//!
//! `SEED` (default 591) seeds the generator. Defaults: 450 000 nodes, 1 000 000 edges, 800 bytes of properties per node. The
//! graph is synthetic: ids are paths of about 50 to 130 characters (stats printed by `gen`), 26 edge kinds, 40 roots, fan-out 8, 3 % of the edges far.
//! Every `*MiB` field is MiB (2^20 bytes). Instructions retired are read on macOS only.
use arqlet_model::{Graph, Snapshot};
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};
use std::alloc::{GlobalAlloc, Layout, System};
use std::fmt::Write as _;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::Instant;

static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
struct Counting;
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let p = System.alloc(l);
        if !p.is_null() {
            let now = LIVE.fetch_add(l.size(), Relaxed) + l.size();
            PEAK.fetch_max(now, Relaxed);
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        System.dealloc(p, l);
        LIVE.fetch_sub(l.size(), Relaxed);
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, size: usize) -> *mut u8 {
        let q = System.realloc(p, l, size);
        if !q.is_null() {
            LIVE.fetch_add(size, Relaxed);
            LIVE.fetch_sub(l.size(), Relaxed);
            PEAK.fetch_max(LIVE.load(Relaxed), Relaxed);
        }
        q
    }
}
#[global_allocator]
static ALLOCATOR: Counting = Counting;

#[cfg(target_os = "macos")]
fn instructions() -> Option<u64> {
    extern "C" {
        fn getpid() -> i32;
        fn proc_pid_rusage(pid: i32, flavor: i32, buffer: *mut u64) -> i32;
    }
    let mut buffer = [0u64; 64];
    // SAFETY: `buffer` is larger than the `rusage_info_v4` struct flavor 4 fills (`<libproc.h>`); `getpid` has no preconditions.
    let ok = unsafe { proc_pid_rusage(getpid(), 4, buffer.as_mut_ptr()) } == 0;
    ok.then(|| buffer[2 + 29])
}
#[cfg(not(target_os = "macos"))]
fn instructions() -> Option<u64> {
    None
}
#[cfg(unix)]
fn load_average() -> f64 {
    extern "C" {
        fn getloadavg(averages: *mut f64, count: i32) -> i32;
    }
    let mut a = [0f64; 3];
    // SAFETY: `a` has room for the 3 averages that are requested (`getloadavg(3)`).
    unsafe { getloadavg(a.as_mut_ptr(), 3) };
    a[0]
}
#[cfg(not(unix))]
fn load_average() -> f64 {
    0.
}
fn mib(n: usize) -> f64 {
    (n as f64 / 1048576. * 10.).round() / 10.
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

const SEGMENTS: [&str; 8] = ["svc", "pkg", "mod", "cmp", "hnd", "rep", "ctl", "adp"];
const WORDS: [&str; 16] = [
    "orders", "billing", "catalog", "session", "gateway", "storage", "metrics", "tenant", "ledger",
    "router", "policy", "queue", "index", "export", "render", "schema",
];

/// Ids are paths: `urn:tenant-k:name/name/...`; the third value is where each id's last segment starts.
fn ids(nodes: usize, rng: &mut Rng) -> (Vec<Option<usize>>, Vec<String>, Vec<usize>) {
    let roots = 40.min(nodes);
    let mut parent = Vec::with_capacity(nodes);
    let mut id: Vec<String> = Vec::with_capacity(nodes);
    let mut leaf = Vec::with_capacity(nodes);
    for i in 0..nodes {
        let p = (i >= roots).then(|| (i - roots) / 8);
        let name = format!("{}-{}{:x}", SEGMENTS[rng.next(8)], WORDS[rng.next(16)], i);
        let full = match p {
            None => format!("urn:tenant-{}:{}", i % 7, name),
            Some(p) => format!("{}/{}", id[p], name),
        };
        leaf.push(full.len() - name.len());
        parent.push(p);
        id.push(full);
    }
    (parent, id, leaf)
}

fn gen(dir: &str, nodes: usize, edges: usize, prop_bytes: usize) {
    let seed = std::env::var("SEED")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(591);
    let mut rng = Rng(seed);
    let (parent, id, leaf) = ids(nodes, &mut rng);
    let mut t = String::with_capacity(nodes * 220 + edges * 260);
    t.push_str("{\"nodes\":[");
    for i in 0..nodes {
        if i > 0 {
            t.push(',');
        }
        let label = &id[i][leaf[i]..];
        match parent[i] {
            None => write!(
                t,
                "{{\"id\":\"{}\",\"kind\":\"tenant\",\"label\":\"{label}\"}}",
                id[i]
            ),
            Some(p) => write!(
                t,
                "{{\"id\":\"{}\",\"kind\":\"kind{}\",\"label\":\"{label}\",\"parentId\":\"{}\"}}",
                id[i],
                i % 8,
                id[p]
            ),
        }
        .unwrap();
    }
    t.push_str("],\"edges\":[");
    for e in 0..edges {
        let a = rng.next(nodes);
        let b = if rng.next(100) < 3 {
            rng.next(nodes)
        } else {
            (a + 1 + rng.next(30)) % nodes
        };
        if e > 0 {
            t.push(',');
        }
        let (la, lb) = (&id[a][leaf[a]..], &id[b][leaf[b]..]);
        write!(
            t,
            "{{\"id\":\"{la}>kind{}>{lb}#{e}\",\"kind\":\"type{}\",\"source\":\"{}\",\"target\":\"{}\"}}",
            e % 26,
            e % 26,
            id[a],
            id[b]
        )
        .unwrap();
    }
    t.push_str("]}");
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(format!("{dir}/graph.json"), &t).unwrap();
    // Properties: about `prop_bytes` of JSON text per node (the description is padded to it).
    let mut p = String::with_capacity(nodes * (prop_bytes + 200));
    p.push_str("{\"nodes\":{");
    for i in 0..nodes {
        if i > 0 {
            p.push(',');
        }
        let mut obj = json!({
            "owner": format!("team-{}", rng.next(400)),
            "path": id[i],
            "checksum": format!("{:016x}{:016x}{:016x}{:016x}", rng.next(usize::MAX >> 2), rng.next(usize::MAX >> 2), rng.next(usize::MAX >> 2), rng.next(usize::MAX >> 2)),
            "tags": [WORDS[rng.next(16)], WORDS[rng.next(16)], WORDS[rng.next(16)], format!("rev-{}", rng.next(5000))],
            "size": rng.next(1 << 20),
            "modified": format!("2026-{:02}-{:02}T{:02}:{:02}:00Z", 1 + rng.next(12), 1 + rng.next(28), rng.next(24), rng.next(60)),
            "exported": rng.next(2) == 0,
            "description": "",
        });
        let base = obj.to_string().len() + id[i].len() + 4;
        let mut d = String::new();
        while base + d.len() < prop_bytes {
            d.push_str(WORDS[rng.next(16)]);
            d.push(' ');
        }
        obj["description"] = json!(d);
        write!(p, "{}:{}", Value::String(id[i].clone()), obj).unwrap();
    }
    p.push_str("}}");
    std::fs::write(format!("{dir}/payload.json"), &p).unwrap();
    println!(
        "{}",
        json!({"measure": "gen", "nodes": nodes, "edges": edges, "propBytes": prop_bytes, "seed": seed,
        "graphMiB": mib(t.len()), "payloadMiB": mib(p.len()),
        "idChars": {"mean": id.iter().map(String::len).sum::<usize>() / nodes.max(1), "min": id.iter().map(String::len).min(), "max": id.iter().map(String::len).max()}})
    );
}

fn crc32c(data: &[u8]) -> u32 {
    // Slicing-by-8, portable (the table is built at start; the polynomial is Castagnoli, reflected 0x82F63B78).
    let mut table = [[0u32; 256]; 8];
    for i in 0..256u32 {
        let mut c = i;
        for _ in 0..8 {
            c = if c & 1 == 1 {
                (c >> 1) ^ 0x82F6_3B78
            } else {
                c >> 1
            };
        }
        table[0][i as usize] = c;
    }
    for i in 0..256 {
        for k in 1..8 {
            let p = table[k - 1][i];
            table[k][i] = (p >> 8) ^ table[0][(p & 0xff) as usize];
        }
    }
    let mut crc = !0u32;
    let mut chunks = data.chunks_exact(8);
    for c in &mut chunks {
        let lo = u32::from_le_bytes([c[0], c[1], c[2], c[3]]) ^ crc;
        let hi = u32::from_le_bytes([c[4], c[5], c[6], c[7]]);
        crc = table[7][(lo & 0xff) as usize]
            ^ table[6][((lo >> 8) & 0xff) as usize]
            ^ table[5][((lo >> 16) & 0xff) as usize]
            ^ table[4][(lo >> 24) as usize]
            ^ table[3][(hi & 0xff) as usize]
            ^ table[2][((hi >> 8) & 0xff) as usize]
            ^ table[1][((hi >> 16) & 0xff) as usize]
            ^ table[0][(hi >> 24) as usize];
    }
    for &b in chunks.remainder() {
        crc = (crc >> 8) ^ table[0][((crc ^ b as u32) & 0xff) as usize];
    }
    !crc
}

/// Runs `f`, prints one JSON line with its wall time, instructions retired (millions), the allocator's peak above the start and
/// the live heap after it; returns the result of `f`.
fn measure<T>(step: &str, extra: Value, f: impl FnOnce() -> T) -> T {
    let start_live = LIVE.load(Relaxed);
    PEAK.store(start_live, Relaxed);
    let (i0, t0) = (instructions(), Instant::now());
    let out = f();
    let ms = t0.elapsed().as_secs_f64() * 1e3;
    let instr = match (i0, instructions()) {
        (Some(a), Some(b)) => Some((b - a) / 1_000_000),
        _ => None,
    };
    println!(
        "{}",
        json!({"platform": "native", "step": step, "ms": (ms * 10.).round() / 10., "mInstr": instr,
        "peakAboveStartMiB": mib(PEAK.load(Relaxed).saturating_sub(start_live)),
        "liveAfterMiB": mib(LIVE.load(Relaxed)), "startLiveMiB": mib(start_live), "load": load_average(), "extra": extra})
    );
    out
}

fn read(path: &str) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{path}: {e}"))
}
fn import_request(dir: &str) -> String {
    format!(
        "{{\"op\":\"import\",\"graph\":{},\"limit\":10000,\"options\":{{\"levelOfDetail\":{{\"depth\":0}}}},\"layout\":\"defer\",\"scene\":false}}",
        read(&format!("{dir}/graph.json"))
    )
}
/// The request of `import_request` with the graph in the file beside it (ADR 0046 stage 2).
const IMPORT_BINARY: &str = "{\"op\":\"import\",\"bytes\":true,\"limit\":10000,\"options\":{\"levelOfDetail\":{\"depth\":0}},\"layout\":\"defer\",\"scene\":false}";
fn payload_request(dir: &str) -> String {
    format!(
        "{{\"op\":\"payload\",\"set\":{},\"layout\":\"defer\",\"scene\":false}}",
        read(&format!("{dir}/payload.json"))
    )
}
fn ok(answer: &str) {
    assert!(
        answer.contains("\"ok\":true"),
        "{}",
        &answer[..answer.len().min(300)]
    );
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let dir = a.get(2).map(String::as_str).unwrap_or(".");
    let props = a.get(3).map(String::as_str) == Some("props");
    let variant = if props { "-props" } else { "" };
    match a.get(1).map(String::as_str) {
        Some("gen") => {
            let n = |i: usize, d: usize| a.get(i).and_then(|x| x.parse().ok()).unwrap_or(d);
            gen(dir, n(3, 450_000), n(4, 1_000_000), n(5, 800));
        }
        Some("import") => {
            let request = import_request(dir);
            let payload = props.then(|| payload_request(dir));
            let mut s = EngineSession::new();
            let answer = measure(
                "import",
                json!({"props": props, "requestMiB": mib(request.len())}),
                || s.run(&request),
            );
            ok(&answer);
            if let Some(p) = payload {
                ok(&measure(
                    "payload",
                    json!({"requestMiB": mib(p.len())}),
                    || s.run(&p),
                ));
            }
        }
        Some("export") => {
            let request = import_request(dir);
            let payload = props.then(|| payload_request(dir));
            let mut s = EngineSession::new();
            ok(&s.run(&request));
            drop(request);
            if let Some(p) = payload {
                ok(&s.run(&p));
            }
            let snapshot = measure("export", json!({"props": props}), || {
                s.run("{\"op\":\"export\"}")
            });
            ok(&snapshot);
            std::fs::write(format!("{dir}/snapshot{variant}.json"), &snapshot).unwrap();
            let at = snapshot
                .find(",\"ok\":true,\"snapshot\":")
                .map_or(0, |i| i + 22);
            let mut extra = json!({"exportAnswerMiB": mib(snapshot.len()), "snapshotMiB": mib(snapshot.len() - at)});
            if props {
                let content = measure("content", json!({}), || s.run("{\"op\":\"content\"}"));
                std::fs::write(format!("{dir}/content.json"), &content).unwrap();
                extra["contentMiB"] = json!(mib(content.len()));
            }
            println!(
                "{}",
                json!({"platform": "native", "step": "sizes", "extra": extra})
            );
        }
        // ADR 0046 stage 1: `export` as a snapshot file (written to `snapshot[-props].arqb`) and `load` of it, through the framed call.
        Some("export-binary") => {
            let request = import_request(dir);
            let payload = props.then(|| payload_request(dir));
            let mut s = EngineSession::new();
            ok(&s.run(&request));
            drop(request);
            if let Some(p) = payload {
                ok(&s.run(&p));
            }
            let export = if props {
                "{\"op\":\"export\",\"format\":\"binary\",\"content\":true}"
            } else {
                "{\"op\":\"export\",\"format\":\"binary\"}"
            };
            let (answer, file) = measure("export-binary", json!({"props": props}), || {
                s.run_framed(export, &[])
            });
            ok(&answer);
            let file = file.expect("the file");
            println!(
                "{}",
                json!({"platform": "native", "step": "sizes-binary", "extra": {"fileMiB": mib(file.len())}})
            );
            std::fs::write(format!("{dir}/snapshot{variant}.arqb"), &file).unwrap();
        }
        // ADR 0046 stage 2: the graph of `graph.json` as a graph file (`graph.arqb`), and `import` of it, through the framed call.
        Some("graph-binary") => {
            let graph: Graph = serde_json::from_str(&read(&format!("{dir}/graph.json"))).unwrap();
            let file = measure("graph-binary", json!({}), || {
                arqlet_model::binary::encode_graph(&graph).unwrap()
            });
            println!(
                "{}",
                json!({"platform": "native", "step": "sizes-graph-binary", "extra": {"fileMiB": mib(file.len())}})
            );
            std::fs::write(format!("{dir}/graph.arqb"), &file).unwrap();
        }
        Some("import-binary") => {
            let file = std::fs::read(format!("{dir}/graph.arqb")).unwrap();
            let mut s = EngineSession::new();
            let (answer, _) = measure(
                "import-binary",
                json!({"fileMiB": mib(file.len())}),
                || s.run_framed(IMPORT_BINARY, &file),
            );
            ok(&answer);
        }
        Some("load-binary") => {
            let file = std::fs::read(format!("{dir}/snapshot{variant}.arqb")).unwrap();
            let mut s = EngineSession::new();
            let (answer, _) = measure(
                "load-binary",
                json!({"props": props, "fileMiB": mib(file.len())}),
                || s.run_framed("{\"op\":\"load\",\"bytes\":true}", &file),
            );
            ok(&answer);
        }
        // #911: the same export and load as `export-binary` and `load-binary`, with the file in chunks of 1 MiB between the engine and
        // the disk, never as one buffer. `load-buffered` reads the file inside the measured step, so that its whole buffer counts, as
        // the stream's chunk does. The files `snapshot[-props].arqb` (buffered) and `snapshot[-props]-stream.arqb` must be equal;
        // the answers of the loads are fingerprinted (`answerFnv`: FNV-1a of the JSON snapshot that `export` answers).
        Some("export-stream") => {
            use std::io::Write;
            let request = import_request(dir);
            let payload = props.then(|| payload_request(dir));
            let mut s = EngineSession::new();
            ok(&s.run(&request));
            drop(request);
            if let Some(p) = payload {
                ok(&s.run(&p));
            }
            let export = if props {
                "{\"op\":\"export\",\"format\":\"binary\",\"content\":true}"
            } else {
                "{\"op\":\"export\",\"format\":\"binary\"}"
            };
            let mut out = std::io::BufWriter::new(
                std::fs::File::create(format!("{dir}/snapshot{variant}-stream.arqb")).unwrap(),
            );
            let size = measure("export-stream", json!({"props": props}), || {
                let (answer, writer) = s.export_stream(export);
                ok(&answer);
                let mut writer = writer.expect("the writer");
                let mut chunk = Vec::new();
                while writer.fill(&mut chunk, 1 << 20) {
                    out.write_all(&chunk).unwrap();
                }
                writer.size()
            });
            out.flush().unwrap();
            println!(
                "{}",
                json!({"platform": "native", "step": "sizes-stream", "extra": {"fileMiB": mib(size as usize)}})
            );
        }
        Some("load-stream") | Some("load-buffered") => {
            use std::io::Read;
            let path = format!("{dir}/snapshot{variant}.arqb");
            let mut s = EngineSession::new();
            let size = std::fs::metadata(&path).unwrap().len() as usize;
            if a[1] == "load-stream" {
                let mut file = std::fs::File::open(&path).unwrap();
                let request = "{\"op\":\"load\",\"bytes\":true}";
                let answer = measure("load-stream", json!({"props": props, "fileMiB": mib(size)}), || {
                    let mut loader = s.record_loader(request);
                    let mut chunk = vec![0u8; 1 << 20];
                    loop {
                        let n = file.read(&mut chunk).unwrap();
                        if n == 0 {
                            break;
                        }
                        loader.feed(&chunk[..n]).unwrap();
                    }
                    s.run_loaded(request, loader.finish().unwrap())
                });
                ok(&answer);
            } else {
                let (answer, _) = measure("load-buffered", json!({"props": props, "fileMiB": mib(size)}), || {
                    let bytes = std::fs::read(&path).unwrap();
                    s.run_framed("{\"op\":\"load\",\"bytes\":true}", &bytes)
                });
                ok(&answer);
            }
            let mut hash = 0xcbf2_9ce4_8422_2325u64;
            for byte in s.run("{\"op\":\"export\"}").bytes() {
                hash = (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3);
            }
            println!("{}", json!({"platform": "native", "step": "fingerprint", "answerFnv": format!("{hash:016x}")}));
        }
        Some("load") | Some("breakdown") => {
            let answer = read(&format!("{dir}/snapshot{variant}.json"));
            // The answer of `export` on the text path carries the view's own fields (`laidOut`, `layoutState`, ...) before
            // `"ok":true,"snapshot":{..}}` (keys in order); `load` takes the snapshot object alone.
            let marker = ",\"ok\":true,\"snapshot\":";
            let at = answer.find(marker).expect("snapshot in the export answer");
            let body = answer[at + marker.len()..answer.len() - 1].to_string();
            drop(answer);
            let content = props.then(|| {
                let c = read(&format!("{dir}/content.json"));
                match c.strip_prefix("{\"ok\":true,") {
                    Some(r) => format!("{{{r}"),
                    None => c,
                }
            });
            let request = match &content {
                Some(c) => format!("{{\"op\":\"load\",\"snapshot\":{body},\"content\":{c}}}"),
                None => format!("{{\"op\":\"load\",\"snapshot\":{body}}}"),
            };
            if a[1] == "load" {
                drop(body);
                drop(content);
                let mut s = EngineSession::new();
                ok(&measure(
                    "load",
                    json!({"props": props, "requestMiB": mib(request.len())}),
                    || s.run(&request),
                ));
                return;
            }
            let crc = measure("crc32c", json!({"MiB": mib(request.len())}), || {
                crc32c(request.as_bytes())
            });
            assert_ne!(crc, 0);
            // Typed parse of the snapshot alone, the Value parse, the clone and `from_value` (the value path of `load`).
            measure("snapshot_typed_parse", json!({}), || {
                drop(serde_json::from_str::<Snapshot>(&body).unwrap())
            });
            let v = measure("snapshot_value_parse", json!({}), || {
                serde_json::from_str::<Value>(&body).unwrap()
            });
            let c = measure("value_clone", json!({}), || v.clone());
            measure("from_value", json!({}), || {
                drop(serde_json::from_value::<Snapshot>(c).unwrap())
            });
            drop(v);
            if let Some(content) = &content {
                measure("content_value_parse", json!({}), || {
                    drop(serde_json::from_str::<Value>(content).unwrap())
                });
            }
            let g = read(&format!("{dir}/graph.json"));
            measure("graph_value_parse", json!({"MiB": mib(g.len())}), || {
                drop(serde_json::from_str::<Value>(&g).unwrap())
            });
            measure("graph_typed_parse", json!({}), || {
                drop(serde_json::from_str::<Graph>(&g).unwrap())
            });
            drop(g);
            drop(body);
            drop(content);
            let mut s = EngineSession::new();
            ok(&measure("load_whole", json!({}), || s.run(&request)));
        }
        _ => eprintln!("usage: warm_start gen|import|export|load|breakdown|export-binary|load-binary DIR [props]"),
    }
}
