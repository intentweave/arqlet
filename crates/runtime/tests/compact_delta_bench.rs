//! ADR 0054, step S3 (#856): the cost of a small patch on a compact session against the flat path, and of a fold. A measurement, not a
//! test: every function is `#[ignore]`d and prints one line per figure (`--release -- --ignored --nocapture`). A binary of its own so
//! that the release build of a measurement does not link the whole suite. Synthetic graphs only (generated ids: `ARQLET_S3_IDS=short`
//! or `long`, long ids share a long prefix). Sizes: `ARQLET_S3_NODES` (default 20,000). `ARQLET_S3_FORM=flat|compact` runs one form
//! (default both), `ARQLET_S3_WRITES` is the number of small patches (default 7; 0 gives the baseline of the process, whose CPU time
//! and instructions retired, from `/usr/bin/time -l`, are subtracted to get the figure of the writes alone), `ARQLET_S3_EXTRA=1` adds
//! the first page of `exportRows` and, on a compact session, the fold. `ARQLET_S3_SHAPE=add|remove|move|reuse|member` picks the write (#1013), `ARQLET_S3_ARMED=1` arms change marks first, `ARQLET_S3_READS=k` reads k pages of `exportRows` after the writes.
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

// A counting allocator (#1044): live bytes, their peak since the last reset, bytes allocated in all and the calls. Four relaxed atomics
// a call; the figures of time of this bench carry that cost in every form.
static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
static TOTAL: AtomicUsize = AtomicUsize::new(0);
static CALLS: AtomicUsize = AtomicUsize::new(0);
struct Counting;
fn grow(by: usize, calls: usize) {
    let now = LIVE.fetch_add(by, Relaxed) + by;
    PEAK.fetch_max(now, Relaxed);
    TOTAL.fetch_add(by, Relaxed);
    CALLS.fetch_add(calls, Relaxed);
}
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let p = System.alloc(l);
        if !p.is_null() {
            grow(l.size(), 1);
        }
        p
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        let p = System.alloc_zeroed(l);
        if !p.is_null() {
            grow(l.size(), 1);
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
            LIVE.fetch_sub(l.size(), Relaxed);
            grow(size, 1);
        }
        q
    }
}
#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// `trees` containment trees of `per` nodes each; two edges per node, a cycle, a self-loop and parallel edges. `prefix` replaces
/// `repo::module:` in every id (a long shared prefix, or the short default).
fn graph(trees: usize, per: usize, prefix: &str) -> Value {
    let mut nodes = Vec::new();
    let mut ids: Vec<String> = Vec::new();
    for t in 0..trees {
        for i in 0..per {
            let id = if i == 0 {
                format!("{prefix}pkg{t}")
            } else {
                format!("{}/member{i}", ids[t * per + (i - 1) / 3])
            };
            let mut n = json!({"id": id, "kind": if i == 0 { "module" } else if i % 4 == 0 { "type" } else { "fn" }, "label": format!("l{i}")});
            if i > 0 {
                n["parentId"] = json!(ids[t * per + (i - 1) / 3]);
            }
            ids.push(id);
            nodes.push(n);
        }
    }
    let mut edges = Vec::new();
    for (k, id) in ids.iter().enumerate() {
        edges.push(json!({"id": format!("e{k}"), "kind": "calls", "source": id, "target": ids[(k * 7 + 3) % ids.len()]}));
        edges.push(json!({"id": format!("u{k}"), "kind": "uses", "source": id, "target": ids[(k + 1) % ids.len()]}));
    }
    edges.push(json!({"id": "loop", "kind": "calls", "source": ids[5], "target": ids[5]}));
    json!({"nodes": nodes, "edges": edges})
}

fn run(s: &mut EngineSession, request: Value) -> Value {
    serde_json::from_str(&s.run(&request.to_string())).unwrap()
}

fn total(s: &mut EngineSession) -> (u64, Value) {
    let m = run(s, json!({"op": "memory"}));
    (m["total"].as_u64().unwrap(), m)
}

#[test]
#[ignore]
fn measure_a_small_patch_against_the_flat_path() {
    let nodes: usize = std::env::var("ARQLET_S3_NODES")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(20_000);
    let long = std::env::var("ARQLET_S3_IDS").is_ok_and(|v| v == "long");
    let prefix = if long {
        "synthetic-source::module:a-very-long-shared-prefix-of-a-path/with/many/segments/and/more/"
    } else {
        "repo::module:"
    };
    let per = 100;
    let g = graph(nodes / per, per, prefix);
    let first = g["nodes"][0]["id"].as_str().unwrap().to_string();
    let second = g["nodes"][per]["id"].as_str().unwrap().to_string();
    let ids = if long { "long" } else { "short" };
    let only = std::env::var("ARQLET_S3_FORM").ok();
    let writes: usize = std::env::var("ARQLET_S3_WRITES")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(7);
    let extra = std::env::var("ARQLET_S3_EXTRA").is_ok_and(|v| v == "1");
    for form in ["flat", "compact"] {
        if only.as_deref().is_some_and(|o| o != form) {
            continue;
        }
        let mut s = EngineSession::default();
        // `ARQLET_S3_ARMED=1` (#1013): change marks are armed before the graph is imported (on a small flat graph of the same session).
        if std::env::var("ARQLET_S3_ARMED").is_ok_and(|v| v == "1") {
            let small = json!({"nodes": [{"id": "s", "kind": "fn", "label": "s"}], "edges": []});
            run(
                &mut s,
                json!({"op": "import", "graph": small, "limit": 10, "scene": false, "layout": "defer"}),
            );
            let a = run(
                &mut s,
                json!({"op": "changesSince", "sequence": 0, "marks": true}),
            );
            assert_eq!(a["ok"], true, "{a}");
        }
        let t = std::time::Instant::now();
        let a = run(
            &mut s,
            json!({"op": "import", "graph": g, "limit": 500, "scene": false, "layout": "defer", "graphForm": form}),
        );
        assert_eq!(a["ok"], true, "{a}");
        let import = t.elapsed();
        let (held, _) = total(&mut s);
        // `ARQLET_S3_SHAPE`: `add` (default), `remove` (a leaf and the edges at it), `move` (a leaf under the first node), `reuse` (a leaf
        // removed and added again by one patch). The leaves are those of the trees (index 40 and up of each 100), one per write.
        let shape = std::env::var("ARQLET_S3_SHAPE").unwrap_or_else(|_| "add".into());
        let trees = nodes / per;
        let leaf = |k: usize| g["nodes"][(k / 60 % trees) * per + 40 + k % 60].clone();
        let patch = |k: usize| match shape.as_str() {
            "remove" => {
                json!({"op": "patch", "layout": "defer", "patch": {"removeNodes": [leaf(k)["id"]]}})
            }
            "move" => {
                json!({"op": "patch", "layout": "defer", "patch": {"changeNodes": [{"id": leaf(k)["id"], "parentId": first}]}})
            }
            "reuse" => {
                json!({"op": "patch", "layout": "defer", "patch": {"removeNodes": [leaf(k)["id"]], "nodes": [leaf(k)]}})
            }
            // a new node and a new group of memberships naming it
            "member" => json!({"op": "patch", "layout": "defer", "patch": {
                "nodes": [{"id": format!("{first}/bench{k}"), "kind": "fn", "label": "b", "parentId": first}],
                "memberships": {"dimensions": [{"id": "bench", "groups": [{"id": format!("g{k}"), "members": [format!("{first}/bench{k}")]}]}]}}}),
            _ => json!({"op": "patch", "layout": "defer", "patch": {
                "nodes": [{"id": format!("{first}/bench{k}"), "kind": "fn", "label": "b", "parentId": first}],
                "edges": [{"id": format!("bench-e{k}"), "kind": "calls", "source": format!("{first}/bench{k}"), "target": second}]}}),
        };
        let mut times = Vec::new();
        for k in 0..writes {
            let request = patch(k).to_string();
            let t = std::time::Instant::now();
            let a = s.run(&request);
            times.push(t.elapsed().as_secs_f64() * 1000.0);
            assert!(a.contains("\"ok\":true"), "{a}");
        }
        times.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let at = |i: usize| times.get(i).copied().unwrap_or(f64::NAN);
        let (after, m) = total(&mut s);
        let part = |m: &Value, k: &str| m["parts"][k].as_u64().unwrap_or(0);
        println!(
            "S3 {form} ids={ids} nodes={nodes} import={:.0}ms held_import={held}B writes={writes} small_patch_median={:.1}ms (min {:.1}, max {:.1}) held_after_writes={after}B delta={}B base={}B",
            import.as_secs_f64() * 1000.0,
            at(times.len() / 2),
            at(0),
            at(times.len().wrapping_sub(1)),
            part(&m, "compactDelta"),
            part(&m, "compactGraph")
        );
        // `ARQLET_S3_READS=k` (#1013): k pages of `exportRows` (the first 100 rows; every second read also the page after it) after the writes.
        let reads: usize = std::env::var("ARQLET_S3_READS")
            .ok()
            .and_then(|n| n.parse().ok())
            .unwrap_or(0);
        if reads > 0 {
            let t = std::time::Instant::now();
            let mut first_read = None;
            // The first read after the base is made (#1044): live bytes before it, the peak above them, bytes allocated and calls.
            let (live0, total0, calls0) =
                (LIVE.load(Relaxed), TOTAL.load(Relaxed), CALLS.load(Relaxed));
            PEAK.store(live0, Relaxed);
            let mut first_alloc = None;
            for k in 0..reads {
                let mut request = json!({"op": "exportRows", "limit": 100});
                if k % 2 == 1 {
                    // the page after the first, by its cursor
                    let page = run(&mut s, request.clone());
                    request["cursor"] = page["next"].clone();
                }
                let rows = run(&mut s, request);
                assert_eq!(rows["ok"], true, "{rows}");
                first_read.get_or_insert(t.elapsed());
                first_alloc.get_or_insert((
                    PEAK.load(Relaxed) - live0,
                    LIVE.load(Relaxed) as i64 - live0 as i64,
                    TOTAL.load(Relaxed) - total0,
                    CALLS.load(Relaxed) - calls0,
                ));
            }
            let (peak, kept, total, calls) = first_alloc.unwrap_or_default();
            println!(
                "S3 {form} ids={ids} nodes={nodes} reads={reads} first_read={:.0}ms read_total={:.0}ms first_read_peak_above={peak}B first_read_kept={kept}B first_read_allocated={total}B first_read_calls={calls}",
                first_read.map_or(0.0, |d| d.as_secs_f64() * 1000.0),
                t.elapsed().as_secs_f64() * 1000.0
            );
        }
        if !extra {
            continue;
        }
        if form == "compact" {
            // The rows read the plain graph: one export page and what it leaves held.
            let t = std::time::Instant::now();
            let rows = run(&mut s, json!({"op": "exportRows", "limit": 100}));
            let export = t.elapsed();
            assert_eq!(rows["ok"], true);
            let (during, _) = total(&mut s);
            let t = std::time::Instant::now();
            let f = run(&mut s, json!({"op": "fold"}));
            let fold = t.elapsed();
            assert_eq!(f["folded"], true, "{f}");
            let (folded, m2) = total(&mut s);
            println!(
                "S3 compact ids={ids} nodes={nodes} export_first_page={:.0}ms held_after_export={during}B fold={:.0}ms held_before_fold={after}B held_after_fold={folded}B delta_after={}B base_before={}B base_after={}B",
                export.as_secs_f64() * 1000.0,
                fold.as_secs_f64() * 1000.0,
                part(&m2, "compactDelta"),
                part(&m, "compactGraph"),
                part(&m2, "compactGraph")
            );
        } else {
            let t = std::time::Instant::now();
            let rows = run(&mut s, json!({"op": "exportRows", "limit": 100}));
            assert_eq!(rows["ok"], true);
            println!(
                "S3 flat ids={ids} nodes={nodes} export_first_page={:.0}ms",
                t.elapsed().as_secs_f64() * 1000.0
            );
        }
    }
}

/// The requests of one shape (#1035): the k-th of a stream, on the graph `g` of `per` nodes a tree. Leaves are those of the trees (index
/// 40 and up of each 100), one per request.
fn shape_request(shape: &str, g: &Value, per: usize, k: usize) -> Value {
    let trees = g["nodes"].as_array().unwrap().len() / per;
    let leaf = |k: usize| g["nodes"][(k / 60 % trees) * per + 40 + k % 60].clone();
    let (first, second) = (g["nodes"][0]["id"].clone(), g["nodes"][per]["id"].clone());
    let defer = |patch: Value| json!({"op": "patch", "layout": "defer", "patch": patch});
    match shape {
        "add node and edge" => defer(json!({
            "nodes": [{"id": format!("gate{k}"), "kind": "fn", "label": "b", "parentId": first}],
            "edges": [{"id": format!("gate-e{k}"), "kind": "calls", "source": format!("gate{k}"), "target": second}]})),
        "label only" => {
            defer(json!({"changeNodes": [{"id": leaf(k)["id"], "label": format!("x{k}")}]}))
        }
        "kind only" => defer(json!({"changeNodes": [{"id": leaf(k)["id"], "kind": "type"}]})),
        "move" => defer(json!({"changeNodes": [{"id": leaf(k)["id"], "parentId": first}]})),
        "edge change" => defer(
            json!({"changeEdges": [{"id": format!("e{}", 2 * k), "kind": "uses", "weight": 2}]}),
        ),
        "remove an edge" => defer(json!({"removeEdges": [format!("u{}", 2 * k + 1)]})),
        "remove a leaf" => defer(json!({"removeNodes": [leaf(k)["id"]]})),
        "rows page" => json!({"op": "exportRows", "limit": 100}),
        other => panic!("no shape {other}"),
    }
}

/// The gate (#1035): the cost of a request by key must not grow with the size of the graph. For each shape, the bytes and calls the
/// allocator counts for one request (the mean of five, after one that makes what is made once per base: the id table, the order) at
/// 20,000 and at 200,000 nodes; a shape whose bytes grow by more than `ARQLET_S3_GATE` (default 3, for ten times the nodes) fails, so a
/// silent fall to the plain path (which inflates the graph: O(N)) shows as a measurement. Allocator bytes do not depend on the load.
#[test]
#[ignore]
fn gate_the_cost_of_a_shape_does_not_grow_with_n() {
    let factor: f64 = std::env::var("ARQLET_S3_GATE")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(3.0);
    let per = 100;
    let sizes = [20_000usize, 200_000];
    // (The guard of #1034, labels and kinds with `localPatch`, is pinned by the table of `compact_paths.rs`: it needs a layout done.)
    let shapes = [
        "add node and edge",
        "label only",
        "kind only",
        "move",
        "edge change",
        "remove an edge",
        "remove a leaf",
        "rows page",
    ];
    let mut failures = Vec::new();
    for shape in shapes {
        let mut figures = Vec::new();
        for &nodes in &sizes {
            let g = graph(nodes / per, per, "repo::module:");
            let mut s = EngineSession::default();
            let a = run(
                &mut s,
                json!({"op": "import", "graph": g, "limit": 500, "scene": false, "layout": "defer", "graphForm": "compact"}),
            );
            assert_eq!(a["ok"], true, "{a}");
            assert_eq!(
                total(&mut s).1["graphForm"],
                "compact",
                "{nodes} nodes imported flat: the gate would measure nothing"
            );
            let answer = run(&mut s, shape_request(shape, &g, per, 0));
            assert_eq!(answer["ok"], true, "{shape}: {answer}");
            let (total0, calls0) = (TOTAL.load(Relaxed), CALLS.load(Relaxed));
            for k in 1..=5 {
                let request = shape_request(shape, &g, per, k).to_string();
                let answer = s.run(&request);
                assert!(answer.contains("\"ok\":true"), "{shape}: {answer}");
            }
            let bytes = (TOTAL.load(Relaxed) - total0) as f64 / 5.0;
            let calls = (CALLS.load(Relaxed) - calls0) as f64 / 5.0;
            println!("S3 gate shape=\"{shape}\" nodes={nodes} bytes_per_request={bytes:.0} calls_per_request={calls:.0}");
            figures.push(bytes);
        }
        let grown = figures[1] / figures[0].max(1.0);
        println!("S3 gate shape=\"{shape}\" growth={grown:.2} (limit {factor})");
        if grown > factor {
            failures.push(format!(
                "shape `{shape}`: {:.0} B a request at {} nodes, {:.0} B at {} nodes ({grown:.1} times, limit {factor}): it grows with N, a silent fall to the plain path?",
                figures[0], sizes[0], figures[1], sizes[1]
            ));
        }
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}
