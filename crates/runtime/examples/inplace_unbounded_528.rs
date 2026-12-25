//! Measurement driver for #528 (provisional, measures only): deferred writes to an unbounded session with communities, on the graph
//! of `regress_551` (a containment tree of mixed fan-out, edges mostly local). The session is a direct `EngineSession`, whose
//! snapshot nothing else holds, so a write can edit the source graph and the structure where they stand.
//!
//!   cargo run --profile fast -p arqlet-runtime --example inplace_unbounded_528 -- NODES EDGES [REPS] [COMMUNITIES] [STRETCHES]
//!
//! With the argument STRETCHES `removals` (#1046) the driver measures removals instead: `removeEdges` of 10 edges, `removeNodes` of 10
//! leaves of the graph (with their edges) and `removeNodes` of one subtree (20 to 200 nodes), each the first write of a stretch (a
//! layout follows every one and is measured too), and the floor of an order-preserving removal in place: the time and allocator bytes
//! of taking 10 edges out of the flat edge list and of the positional `ends` list (O(E) moves, nothing renumbered else). The last line is
//! the digest of the answers and of the state after the layouts, which a build that edits in place and one that copies must give alike.
//!
//! With STRETCHES `mixed` (#528) the driver measures one write group that removes 10 edges and 10 leaves, adds 10 nodes and 10 edges and
//! changes 10 labels (each the first write of a stretch, a layout after it). With `local` the group stays inside single top-level
//! containers, so that with `communities` it touches no divided container: it removes 10 edges and 10 leaves, adds 10 nodes and 10
//! edges, changes 10 labels, the weight of 10 edges and one membership group. With `changes` it changes 10 edges (weight and kind,
//! new ends inside the container) and one membership group.
//! With the 7th argument `shared` (#1239) a clone of the snapshot is held across each write, as another reader holds it, so that
//! no write edits in place. With `now-defer` the groups of `now` are sent deferred, to compare the pair (write, layout).
//! With `far` it removes 10 edges between top-level containers: with `communities` a divided container is touched.
//!
//! With STRETCHES `first` the driver measures the first write in place of the session alone (the `now` write that makes the patch cache)
//! and the bytes the session holds after import and layout (allocated less freed).
//!
//! With STRETCHES (a list such as `1,4,10,100`) the driver measures stretches instead: W deferred writes (10 nodes and 10 edges each)
//! and then the layout, REPS times for each W; one line per W with the bytes, calls and instructions of the writes and of the layout.
//!
//! One JSON line per operation: the allocator's bytes and calls per request (p50; they do not depend on the load), the instructions
//! retired (macOS), the time and the 1-minute load. The last line is a digest of the answers and of the state after the next layout
//! (snapshot export, rows, content), which two builds must give alike.
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};
use std::alloc::{GlobalAlloc, Layout, System};
use std::fmt::Write;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Instant;

static BYTES: AtomicU64 = AtomicU64::new(0);
static CALLS: AtomicU64 = AtomicU64::new(0);
/// Bytes held now (allocated less freed), for the memory a session keeps.
static LIVE: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);

struct Counting;

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        BYTES.fetch_add(layout.size() as u64, Relaxed);
        LIVE.fetch_add(layout.size() as i64, Relaxed);
        CALLS.fetch_add(1, Relaxed);
        System.alloc(layout)
    }
    unsafe fn dealloc(&self, p: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size() as i64, Relaxed);
        System.dealloc(p, layout);
    }
    unsafe fn realloc(&self, p: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        BYTES.fetch_add(size as u64, Relaxed);
        LIVE.fetch_add(size as i64 - layout.size() as i64, Relaxed);
        CALLS.fetch_add(1, Relaxed);
        System.realloc(p, layout, size)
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

/// What the removals of the driver take out of the graph: leaves, and containers with a small subtree (none nested in another).
struct Shape {
    leaves: Vec<usize>,
    subtrees: Vec<usize>,
    /// Leaves all of whose edges stay below their top-level container, and edges that stay below one (not at such a leaf).
    local_leaves: Vec<usize>,
    local_edges: Vec<(usize, usize, usize)>,
    /// Edges between two top-level containers.
    far_edges: Vec<usize>,
}

/// Containment tree: roots, each container with fan-out 0..12 while nodes remain; edges mostly local, a quarter far.
fn graph(nodes: usize, edges: usize, drop_edges: &[usize]) -> (String, Shape) {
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
    let mut size = vec![1usize; nodes];
    let mut has_children = vec![false; nodes];
    for i in (0..nodes).rev() {
        if let Some(p) = parent[i] {
            size[p] += size[i];
            has_children[p] = true;
        }
    }
    let leaves: Vec<usize> = (0..nodes)
        .filter(|&i| parent[i].is_some() && !has_children[i])
        .collect();
    // Subtrees of 20 to 200 nodes, none inside another one chosen: the roots of the nested ones are skipped.
    let mut taken = vec![false; nodes];
    let mut subtrees = Vec::new();
    for i in 0..nodes {
        if parent[i].is_none() || !(20..=200).contains(&size[i]) {
            continue;
        }
        let mut up = parent[i];
        let mut nested = false;
        while let Some(p) = up {
            nested |= taken[p];
            up = parent[p];
        }
        if !nested {
            taken[i] = true;
            subtrees.push(i);
        }
    }
    let mut root: Vec<usize> = (0..nodes).collect();
    for i in 0..nodes {
        if let Some(p) = parent[i] {
            root[i] = root[p];
        }
    }
    let mut far = vec![false; nodes];
    let mut inside: Vec<(usize, usize, usize)> = Vec::new();
    let mut far_edges = Vec::new();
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
        if root[a] != root[b] {
            far[a] = true;
            far[b] = true;
            far_edges.push(e);
        } else if a != b && parent[a].is_some() && parent[b].is_some() {
            inside.push((e, a, b));
        }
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
    t.push(']');
    // #1220: with PORTS set, every 20th node has a port, the first edge out of such a node is bound to it, and two buses.
    if std::env::var_os("PORTS").is_some() {
        let ports: Vec<String> = (0..nodes)
            .step_by(20)
            .map(|i| {
                format!("{{\"id\":\"p{i}\",\"nodeId\":\"n{i}\",\"side\":\"right\",\"offset\":0.5}}")
            })
            .collect();
        write!(t, ",\"ports\":[{}]", ports.join(",")).unwrap();
        let mut bound = vec![false; nodes];
        let mut bindings = Vec::new();
        let mut rng = Rng(551);
        let _ = &mut rng;
        for part in t[t.find("\"edges\":[").unwrap()..t.find("],\"ports\"").unwrap()].split("},{") {
            let field = |name: &str| {
                part.split(&format!("\"{name}\":\""))
                    .nth(1)
                    .map(|x| x.split('"').next().unwrap().to_string())
            };
            let (Some(id), Some(source)) = (field("id"), field("source")) else {
                continue;
            };
            let n: usize = source[1..].parse().unwrap();
            if n % 20 == 0 && !bound[n] {
                bound[n] = true;
                bindings.push(format!(
                    "{{\"edgeId\":\"{id}\",\"sourcePort\":\"p{n}\",\"targetPort\":null}}"
                ));
            }
        }
        write!(t, ",\"edgePorts\":[{}]", bindings.join(",")).unwrap();
    }
    t.push('}');
    let local_leaves: Vec<usize> = leaves.iter().copied().filter(|&i| !far[i]).collect();
    let is_leaf: Vec<bool> = {
        let mut v = vec![false; nodes];
        local_leaves.iter().for_each(|&i| v[i] = true);
        v
    };
    let local_edges = inside
        .into_iter()
        .filter(|&(_, a, b)| !is_leaf[a] && !is_leaf[b])
        .collect();
    (
        t,
        Shape {
            leaves,
            subtrees,
            local_leaves,
            local_edges,
            far_edges,
        },
    )
}

static DIGEST: AtomicU64 = AtomicU64::new(0xcbf29ce484222325);

fn fold(text: &str) {
    let mut h = DIGEST.load(Relaxed);
    for b in text.bytes() {
        h = (h ^ u64::from(b)).wrapping_mul(0x100000001b3);
    }
    DIGEST.store(h, Relaxed);
}

fn run(s: &mut EngineSession, request: &Value) -> Value {
    let text = s.run(&request.to_string());
    fold(&text);
    let a: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(
        a["ok"],
        true,
        "{}",
        a.to_string().chars().take(300).collect::<String>()
    );
    a
}

fn p50<T: Ord + Copy>(mut v: Vec<T>) -> T {
    v.sort();
    v[v.len() / 2]
}

/// Runs `reps` requests made by `make` and prints the p50 of their allocator bytes and calls, instructions and time.
fn measure(name: &str, s: &mut EngineSession, reps: usize, mut make: impl FnMut(usize) -> Value) {
    let (mut bytes, mut calls, mut instr, mut micros) = (vec![], vec![], vec![], vec![]);
    let mut phases: std::collections::BTreeMap<&'static str, f64> = Default::default();
    let _ = arqlet_runtime::patch::phases::take();
    for r in 0..reps {
        let request = make(r);
        let (b0, c0, i0, t0) = (
            BYTES.load(Relaxed),
            CALLS.load(Relaxed),
            instructions(),
            Instant::now(),
        );
        run(s, &request);
        let t = t0.elapsed().as_micros() as u64;
        for (name, ms) in arqlet_runtime::patch::phases::take() {
            *phases.entry(name).or_default() += ms / reps as f64;
        }
        let i = instructions().zip(i0).map(|(a, b)| a - b).unwrap_or(0);
        bytes.push(BYTES.load(Relaxed) - b0);
        calls.push(CALLS.load(Relaxed) - c0);
        instr.push(i);
        micros.push(t);
    }
    println!(
        "{}",
        json!({"op": name, "reps": reps, "allocBytesP50": p50(bytes), "allocCallsP50": p50(calls),
            "minstrP50": p50(instr) / 1_000_000, "msP50": p50(micros) as f64 / 1000., "load": load(),
            "phasesMeanMs": phases.iter().map(|(k, v)| (k.to_string(), (v * 1000.).round() / 1000.)).collect::<std::collections::BTreeMap<_, _>>()})
    );
}

/// Runs `reps` stretches of `w` deferred writes and one layout, and prints the p50 of the writes (all of a stretch) and of the layout.
fn stretch(s: &mut EngineSession, w: usize, reps: usize, counter: &mut usize) {
    let mut writes: Vec<(u64, u64, u64, u64)> = vec![];
    let mut layouts: Vec<(u64, u64, u64, u64)> = vec![];
    let now = || {
        (
            BYTES.load(Relaxed),
            CALLS.load(Relaxed),
            instructions().unwrap_or(0),
            Instant::now(),
        )
    };
    for _ in 0..reps {
        let (b0, c0, i0, t0) = now();
        for _ in 0..w {
            *counter += 1;
            let k = *counter;
            let nodes: Vec<Value> = (0..10)
                .map(|i| json!({"id": format!("s{k}_{i}"), "kind": "fn", "label": "a", "parentId": format!("n{}", (i * 37 + k) % 50)}))
                .collect();
            let edges: Vec<Value> = (0..10)
                .map(|i| json!({"id": format!("se{k}_{i}"), "kind": "calls", "source": format!("s{k}_{i}"), "target": format!("n{}", (i * 37 + k) % 50)}))
                .collect();
            run(
                s,
                &json!({"op": "patch", "patch": {"nodes": nodes, "edges": edges}, "layout": "defer", "scene": false}),
            );
        }
        let (b1, c1, i1, t1) = now();
        run(s, &json!({"op": "layout", "scene": false}));
        let (b2, c2, i2, t2) = now();
        writes.push((b1 - b0, c1 - c0, i1 - i0, (t1 - t0).as_micros() as u64));
        layouts.push((b2 - b1, c2 - c1, i2 - i1, (t2 - t1).as_micros() as u64));
    }
    let p = |v: &[(u64, u64, u64, u64)], f: fn(&(u64, u64, u64, u64)) -> u64| {
        p50(v.iter().map(f).collect())
    };
    println!(
        "{}",
        json!({"stretch": w, "reps": reps,
            "writesAllocBytesP50": p(&writes, |x| x.0), "writesAllocCallsP50": p(&writes, |x| x.1),
            "writesMinstrP50": p(&writes, |x| x.2) / 1_000_000, "writesMsP50": p(&writes, |x| x.3) as f64 / 1000.,
            "layoutAllocBytesP50": p(&layouts, |x| x.0), "layoutAllocCallsP50": p(&layouts, |x| x.1),
            "layoutMinstrP50": p(&layouts, |x| x.2) / 1_000_000, "layoutMsP50": p(&layouts, |x| x.3) as f64 / 1000.,
            "load": load()})
    );
}

/// Removals (#1046): each request is the first write of a stretch (a layout follows it, measured as well), `reps` times each.
fn removals(s: &mut EngineSession, reps: usize, shape: &Shape, mode: &str, shared: bool) {
    let mut layouts: Vec<(u64, u64, u64, u64)> = vec![];
    let mut each = |name: &str, s: &mut EngineSession, make: &dyn Fn(usize) -> Value| {
        let (mut bytes, mut calls, mut instr, mut micros) = (vec![], vec![], vec![], vec![]);
        layouts.clear();
        let mut phases: std::collections::BTreeMap<&'static str, f64> = Default::default();
        for r in 0..reps {
            let _ = arqlet_runtime::patch::phases::take();
            let request = make(r);
            let held = if shared { s.snapshot().cloned() } else { None };
            let (b0, c0, i0, t0) = (
                BYTES.load(Relaxed),
                CALLS.load(Relaxed),
                instructions(),
                Instant::now(),
            );
            run(s, &request);
            micros.push(t0.elapsed().as_micros() as u64);
            for (name, ms) in arqlet_runtime::patch::phases::take() {
                *phases.entry(name).or_default() += ms / reps as f64;
            }
            instr.push(instructions().zip(i0).map(|(a, b)| a - b).unwrap_or(0));
            bytes.push(BYTES.load(Relaxed) - b0);
            calls.push(CALLS.load(Relaxed) - c0);
            drop(held);
            let (b0, c0, i0, t0) = (
                BYTES.load(Relaxed),
                CALLS.load(Relaxed),
                instructions().unwrap_or(0),
                Instant::now(),
            );
            run(s, &json!({"op": "layout", "scene": false}));
            layouts.push((
                BYTES.load(Relaxed) - b0,
                CALLS.load(Relaxed) - c0,
                instructions().unwrap_or(0) - i0,
                t0.elapsed().as_micros() as u64,
            ));
        }
        println!(
            "{}",
            json!({"op": name, "reps": reps, "allocBytesP50": p50(bytes), "allocCallsP50": p50(calls),
                "minstrP50": p50(instr) / 1_000_000, "msP50": p50(micros) as f64 / 1000.,
                "layoutAllocBytesP50": p50(layouts.iter().map(|x| x.0).collect()),
                "layoutAllocCallsP50": p50(layouts.iter().map(|x| x.1).collect()),
                "layoutMinstrP50": p50(layouts.iter().map(|x| x.2).collect()) / 1_000_000,
                "layoutMsP50": p50(layouts.iter().map(|x| x.3).collect()) as f64 / 1000., "load": load(),
                "phasesMeanMs": phases.iter().map(|(k, v)| (k.to_string(), (v * 1000.).round() / 1000.)).collect::<std::collections::BTreeMap<_, _>>()})
        );
    };
    let ids = |list: &[usize], from: usize, count: usize| -> Vec<Value> {
        list[from..from + count]
            .iter()
            .map(|i| json!(format!("n{i}")))
            .collect()
    };
    let write =
        |patch: Value| json!({"op": "patch", "layout": "defer", "scene": false, "patch": patch});
    if mode == "local" || mode == "changes" {
        let stride = shape.local_leaves.len() / (reps * 10 + 1);
        let leaves: Vec<usize> = (0..reps * 10)
            .map(|k| shape.local_leaves[k * stride])
            .collect();
        let step = shape.local_edges.len() / (reps * 20 + 1);
        let edges: Vec<(usize, usize, usize)> = (0..reps * 20)
            .map(|k| shape.local_edges[k * step])
            .collect();
        let group = |r: usize| json!({"dimensions": [{"id": "team", "groups": [{"id": "g", "members": [format!("n{r}")]}]}]});
        if mode == "changes" {
            each("defer_change_10_edges_memberships", s, &|r| {
                let c: Vec<Value> = (0..10)
                    .map(|i| {
                        let (e, a, _) = edges[r * 20 + i];
                        if i % 2 == 0 {
                            json!({"id": format!("e{e}"), "weight": 3, "kind": "uses"})
                        } else {
                            json!({"id": format!("e{e}"), "source": format!("n{}", edges[r * 20 + i - 1].1), "target": format!("n{a}")})
                        }
                    })
                    .collect();
                write(json!({"changeEdges": c, "memberships": group(r)}))
            });
        } else {
            each("defer_local_group", s, &|r| {
                let removed: Vec<Value> = (0..10)
                    .map(|i| json!(format!("e{}", edges[r * 20 + i].0)))
                    .collect();
                let changed: Vec<Value> = (10..20)
                    .map(|i| json!({"id": format!("e{}", edges[r * 20 + i].0), "weight": 9}))
                    .collect();
                let nodes: Vec<Value> = (0..10)
                    .map(|i| json!({"id": format!("a{r}_{i}"), "kind": "fn", "label": "a", "parentId": format!("n{}", edges[r * 20 + i].1)}))
                    .collect();
                let added: Vec<Value> = (0..10)
                    .map(|i| json!({"id": format!("ae{r}_{i}"), "kind": "calls", "source": format!("a{r}_{i}"), "target": format!("n{}", edges[r * 20 + i].1)}))
                    .collect();
                let labels: Vec<Value> = (10..20)
                    .map(|i| json!({"id": format!("n{}", edges[r * 20 + i].1), "label": format!("x{r}_{i}")}))
                    .collect();
                write(
                    json!({"removeEdges": removed, "removeNodes": ids(&leaves, r * 10, 10), "nodes": nodes, "edges": added,
                    "changeNodes": labels, "changeEdges": changed, "memberships": group(r)}),
                )
            });
        }
        for request in [json!({"op": "export"}), json!({"op": "content"})] {
            run(s, &request);
        }
        println!(
            "{}",
            json!({"measure": "digest", "answersAndState": format!("{:016x}", DIGEST.load(Relaxed))})
        );
        return;
    }
    if mode == "far" {
        each("defer_remove_10_far_edges", s, &|r| {
            let ids: Vec<Value> = (0..10)
                .map(|i| json!(format!("e{}", shape.far_edges[r * 10 + i])))
                .collect();
            write(json!({"removeEdges": ids}))
        });
        return;
    }
    if mode == "moves" || mode == "moves-mixed" || mode == "now" || mode == "now-defer" {
        let layout = if mode == "now" { "now" } else { "defer" };
        // #1220: 10 leaves move to another container (`moves`), the same beside removed leaves and new edge ends (`moves-mixed`), and
        // removals and changed edges with `layout: "now"` (`now`).
        let stride = shape.local_leaves.len() / (reps * 30 + 1);
        let leaves: Vec<usize> = (0..reps * 30)
            .map(|k| shape.local_leaves[k * stride])
            .collect();
        let step = shape.local_edges.len() / (reps * 20 + 1);
        let edges: Vec<(usize, usize, usize)> = (0..reps * 20)
            .map(|k| shape.local_edges[k * step])
            .collect();
        let moves = |r: usize| -> Vec<Value> {
            (0..10)
                .map(|i| json!({"id": format!("n{}", leaves[r * 30 + i]), "parentId": format!("n{}", edges[r * 20 + i].1)}))
                .collect()
        };
        if mode == "moves" {
            each("defer_move_10_leaves", s, &|r| {
                write(json!({"changeNodes": moves(r)}))
            });
        } else if mode == "moves-mixed" {
            each("defer_move_remove_reend", s, &|r| {
                let changed: Vec<Value> = (0..10)
                    .map(|i| json!({"id": format!("e{}", edges[r * 20 + i].0), "source": format!("n{}", edges[r * 20 + 10 + i].1), "target": format!("n{}", edges[r * 20 + i].1)}))
                    .collect();
                write(
                    json!({"changeNodes": moves(r), "removeNodes": ids(&leaves, r * 30 + 10, 10), "changeEdges": changed}),
                )
            });
        } else {
            each("now_remove_10_edges_10_leaves", s, &|r| {
                let removed: Vec<Value> = (0..10)
                    .map(|i| json!(format!("e{}", edges[r * 20 + i].0)))
                    .collect();
                json!({"op": "patch", "layout": layout, "scene": false,
                    "patch": {"removeEdges": removed, "removeNodes": ids(&leaves, r * 30, 10)}})
            });
            each("now_change_10_edges", s, &|r| {
                let changed: Vec<Value> = (10..20)
                    .map(|i| json!({"id": format!("e{}", edges[r * 20 + i].0), "weight": 9}))
                    .collect();
                json!({"op": "patch", "layout": layout, "scene": false, "patch": {"changeEdges": changed}})
            });
        }
        for request in [json!({"op": "export"}), json!({"op": "content"})] {
            run(s, &request);
        }
        println!(
            "{}",
            json!({"measure": "digest", "answersAndState": format!("{:016x}", DIGEST.load(Relaxed))})
        );
        return;
    }
    if mode == "mixed" {
        // One group: 10 edges and 10 leaves go (with their edges), 10 nodes and 10 edges come, 10 labels change (#528).
        let stride = shape.leaves.len() / (reps * 10 + 1);
        let spread: Vec<usize> = (0..reps * 10).map(|k| shape.leaves[k * stride]).collect();
        each("defer_mixed_group", s, &|r| {
            let edge_ids: Vec<Value> = (0..10)
                .map(|i| json!(format!("e{}", 1000 + r * 10 + i)))
                .collect();
            let nodes: Vec<Value> = (0..10)
                .map(|i| json!({"id": format!("a{r}_{i}"), "kind": "fn", "label": "a", "parentId": format!("n{}", (i * 37) % 50)}))
                .collect();
            let edges: Vec<Value> = (0..10)
                .map(|i| json!({"id": format!("ae{r}_{i}"), "kind": "calls", "source": format!("a{r}_{i}"), "target": format!("n{}", (i * 37) % 50)}))
                .collect();
            let changes: Vec<Value> = (0..10)
                .map(|i| json!({"id": format!("n{}", 100 + i * 13), "label": format!("x{r}_{i}")}))
                .collect();
            write(
                json!({"removeEdges": edge_ids, "removeNodes": ids(&spread, r * 10, 10),
                "nodes": nodes, "edges": edges, "changeNodes": changes}),
            )
        });
        for request in [json!({"op": "export"}), json!({"op": "content"})] {
            run(s, &request);
        }
        println!(
            "{}",
            json!({"measure": "digest", "answersAndState": format!("{:016x}", DIGEST.load(Relaxed))})
        );
        return;
    }
    each("defer_remove_10_edges", s, &|r| {
        let edge_ids: Vec<Value> = (0..10)
            .map(|i| json!(format!("e{}", 1000 + r * 10 + i)))
            .collect();
        write(json!({"removeEdges": edge_ids}))
    });
    // Leaves spread over the list (each rep another ten, a stride apart).
    let stride = shape.leaves.len() / (reps * 10 + 1);
    let spread: Vec<usize> = (0..reps * 10).map(|k| shape.leaves[k * stride]).collect();
    each("defer_remove_10_leaves", s, &|r| {
        write(json!({"removeNodes": ids(&spread, r * 10, 10)}))
    });
    assert!(shape.subtrees.len() >= reps, "subtrees to remove");
    let step = shape.subtrees.len() / reps;
    let picked: Vec<usize> = (0..reps).map(|r| shape.subtrees[r * step]).collect();
    each("defer_remove_subtree", s, &|r| {
        write(json!({"removeNodes": ids(&picked, r, 1)}))
    });
    for request in [json!({"op": "export"}), json!({"op": "content"})] {
        run(s, &request);
    }
    println!(
        "{}",
        json!({"measure": "digest", "answersAndState": format!("{:016x}", DIGEST.load(Relaxed))})
    );
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let nodes: usize = args[1].parse().unwrap();
    let edges: usize = args[2].parse().unwrap();
    let reps: usize = args.get(3).and_then(|r| r.parse().ok()).unwrap_or(5);
    let communities: usize = args.get(4).and_then(|r| r.parse().ok()).unwrap_or(40);
    let (text, shape) = graph(nodes, edges, &[]);
    // A 7th argument `expect` sets `expectWrites` (#528): import keeps the edge id table for the first write.
    let expect = if args.get(6).is_some_and(|a| a == "expect") {
        ",\"expectWrites\":true"
    } else {
        ""
    };
    let import = format!("{{\"op\":\"import\",\"graph\":{text},\"limit\":10000,\"options\":{{\"levelOfDetail\":{{\"depth\":0}},\"communities\":{communities}{expect}}},\"layout\":\"defer\",\"scene\":false}}");
    drop(text);
    println!(
        "{}",
        json!({"measure": "environment", "nodes": nodes, "edges": edges, "reps": reps, "communities": communities, "load": load()})
    );
    arqlet_model::clock::install(|| {
        use std::sync::OnceLock;
        static T: OnceLock<Instant> = OnceLock::new();
        T.get_or_init(Instant::now).elapsed().as_secs_f64() * 1e3
    });
    let mut s = EngineSession::new();
    let a: Value = serde_json::from_str(&s.run(&import)).unwrap();
    assert_eq!(a["ok"], true);
    drop(import);
    run(&mut s, &json!({"op": "layout", "scene": false}));
    let first = args.get(5).is_some_and(|a| a == "first");
    if first {
        println!(
            "{}",
            json!({"measure": "liveBytesAfterImportAndLayout", "bytes": LIVE.load(Relaxed)})
        );
    }
    // One immediate write: the session keeps the structure of its source graph from then on. It is the first write in place of
    // the session (the patch cache is made by it): `first` measures it alone.
    let warm = json!({"op": "patch", "layout": "now", "scene": false,
        "patch": {"nodes": [{"id": "warm", "kind": "fn", "label": "warm", "parentId": "n1"}]}});
    if first {
        measure("first_write_now_add_node", &mut s, 1, |_| warm.clone());
    } else {
        run(&mut s, &warm);
    }
    if let Some(mode) = args.get(5).filter(|a| {
        [
            "removals",
            "mixed",
            "local",
            "changes",
            "far",
            "moves",
            "moves-mixed",
            "now",
            "now-defer",
        ]
        .contains(&a.as_str())
    }) {
        let shared = args.get(6).is_some_and(|a| a == "shared");
        removals(&mut s, reps, &shape, mode, shared);
        return;
    }
    if let Some(list) = args.get(5).filter(|a| *a != "first") {
        let mut counter = 0;
        for w in list.split(',') {
            stretch(&mut s, w.parse().unwrap(), reps, &mut counter);
        }
        for request in [json!({"op": "export"}), json!({"op": "content"})] {
            run(&mut s, &request);
        }
        println!(
            "{}",
            json!({"measure": "digest", "answersAndState": format!("{:016x}", DIGEST.load(Relaxed))})
        );
        return;
    }
    let defer =
        |patch: Value| json!({"op": "patch", "patch": patch, "layout": "defer", "scene": false});
    measure("defer_add_10_nodes_10_edges", &mut s, reps, |r| {
        let nodes: Vec<Value> = (0..10)
            .map(|i| json!({"id": format!("a{r}_{i}"), "kind": "fn", "label": "a", "parentId": format!("n{}", (i * 37) % 50)}))
            .collect();
        let edges: Vec<Value> = (0..10)
            .map(|i| json!({"id": format!("ae{r}_{i}"), "kind": "calls", "source": format!("a{r}_{i}"), "target": format!("n{}", (i * 37) % 50)}))
            .collect();
        defer(json!({"nodes": nodes, "edges": edges}))
    });
    measure("defer_change_10_labels", &mut s, reps, |r| {
        let c: Vec<Value> = (0..10)
            .map(|i| json!({"id": format!("n{}", 100 + i * 13), "label": format!("x{r}_{i}")}))
            .collect();
        defer(json!({"changeNodes": c}))
    });
    measure("defer_add_10_edges", &mut s, reps, |r| {
        let e: Vec<Value> = (0..10)
            .map(|i| json!({"id": format!("w{r}_{i}"), "kind": "uses", "source": format!("n{}", 200 + i * 7), "target": format!("n{}", 900 + i * 11)}))
            .collect();
        defer(json!({"edges": e}))
    });
    measure("change_defer_add_node_with_payload", &mut s, reps, |r| {
        json!({"op": "change", "layout": "defer", "scene": false,
            "patch": {"nodes": [{"id": format!("c{r}"), "kind": "fn", "label": "c", "parentId": "n3"}]},
            "payload": {"set": {"nodes": {format!("c{r}"): {"owner": "ann"}}}}})
    });
    run(&mut s, &json!({"op": "layout", "scene": false}));
    for request in [json!({"op": "export"}), json!({"op": "content"})] {
        run(&mut s, &request);
    }
    println!(
        "{}",
        json!({"measure": "digest", "answersAndState": format!("{:016x}", DIGEST.load(Relaxed))})
    );
}
