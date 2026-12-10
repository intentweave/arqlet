//! Measurement driver for #508 and #507 (ADR 0041, provisional, measures only): publishing with marks of on-demand loading, what a
//! write costs on a shared session while a reader holds the revision, where the snapshot copy of a write beside the revision falls,
//! and what a reader that arrives during a write waits, with and without `set_in_place_from`.
//!
//!   cargo run --profile fast -p arqlet-runtime --example revisions_take_out -- SIZE
//!
//! The graph and the bounded import are those of `write_bounded` (10 modules, SIZE leaves, 2.2 edges per leaf, `limit 1000`, seed 493),
//! imported into a `SharedSessionStore` session. `SAMPLES` (default 10) writes per measure. One JSON line per measure. Where the
//! platform tells (macOS, `proc_pid_rusage`) each line carries the instructions retired and the cycles of the whole process per
//! sample, which hold on a loaded machine where the times do not, and the 1-minute load average.
use arqlet_runtime::shared_sessions::SharedSessionStore;
use serde_json::{json, Value};
use std::hint::black_box;
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

const SEED: u64 = 493;
const KINDS: usize = 10;

fn next(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn graph_text(n: usize) -> String {
    let mut rng = SEED;
    let mut out = String::with_capacity(n * 140 + n * 22 / 10 * 110);
    out.push_str("{\"nodes\":[");
    for k in 0..KINDS {
        if k > 0 {
            out.push(',');
        }
        out.push_str(&format!(
            "{{\"id\":\"c{k}\",\"kind\":\"module\",\"label\":\"module {k}\"}}"
        ));
    }
    for i in 0..n {
        let k = i % KINDS;
        out.push_str(&format!(
            ",{{\"id\":\"n{i}\",\"kind\":\"kind{k}\",\"label\":\"node {i}\",\"parentId\":\"c{k}\"}}"
        ));
    }
    out.push_str("],\"edges\":[");
    for e in 0..n * 22 / 10 {
        let a = next(&mut rng) as usize % n;
        let b = next(&mut rng) as usize % n;
        if e > 0 {
            out.push(',');
        }
        out.push_str(&format!(
            "{{\"id\":\"e{e}\",\"kind\":\"{}\",\"source\":\"n{a}\",\"target\":\"n{b}\"}}",
            if e % 3 == 0 { "uses" } else { "calls" }
        ));
    }
    out.push_str("]}");
    out
}

/// (instructions retired, cycles) of this process so far, on macOS.
#[cfg(target_os = "macos")]
fn counters() -> Option<(u64, u64)> {
    extern "C" {
        fn getpid() -> i32;
        fn proc_pid_rusage(pid: i32, flavor: i32, buffer: *mut u64) -> i32;
    }
    let mut buffer = [0u64; 64];
    // RUSAGE_INFO_V4: ri_uuid (16 bytes), then u64 fields; ri_instructions is the 30th and ri_cycles the 31st of them.
    let ok = unsafe { proc_pid_rusage(getpid(), 4, buffer.as_mut_ptr()) } == 0;
    ok.then(|| (buffer[2 + 29], buffer[2 + 30]))
}

#[cfg(not(target_os = "macos"))]
fn counters() -> Option<(u64, u64)> {
    None
}

/// The 1-minute load average, on Unix; 0 elsewhere (Windows has no `getloadavg`).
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

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1e3
}

fn round(x: f64) -> f64 {
    (x * 1000.).round() / 1000.
}

fn p50(times: &mut [f64]) -> f64 {
    times.sort_by(|a, b| a.partial_cmp(b).unwrap());
    times[times.len() / 2]
}

/// Runs `f` `samples` times and prints one line: the times (mean, p50, max) and the instructions and cycles per sample.
fn measure(n: usize, name: &str, extra: Value, samples: usize, mut f: impl FnMut(usize) -> f64) {
    let _ = arqlet_runtime::patch::phases::take();
    let mut phases: std::collections::BTreeMap<&'static str, f64> = Default::default();
    let before = counters();
    let mut times: Vec<f64> = (0..samples)
        .map(|i| {
            let took = f(i);
            for (name, t) in arqlet_runtime::patch::phases::take() {
                *phases.entry(name).or_default() += t;
            }
            took
        })
        .collect();
    let after = counters();
    let mean = times.iter().sum::<f64>() / times.len() as f64;
    let max = times.iter().cloned().fold(0., f64::max);
    let mut line = json!({"size": n, "measure": name, "samples": samples, "meanMs": round(mean),
        "p50Ms": round(p50(&mut times)), "maxMs": round(max), "load": round(load()), "detail": extra,
        "phasesMeanMs": phases.iter().map(|(k, v)| (k.to_string(), round(v / samples as f64))).collect::<std::collections::BTreeMap<_, _>>()});
    if let (Some(a), Some(b)) = (before, after) {
        // Includes what the helper threads did (the holders and the readers), which is next to nothing.
        line["instructionsPerSample"] = json!((b.0 - a.0) / samples as u64);
        line["cyclesPerSample"] = json!((b.1 - a.1) / samples as u64);
    }
    println!("{line}");
}

fn change(i: usize, tag: &str, scene: bool) -> String {
    format!(
        "{{\"op\":\"change\",\"scene\":{scene},\"patch\":{{\"nodes\":[{{\"id\":\"{tag}{i}\",\"kind\":\"kind1\",\"label\":\"w\",\"parentId\":\"c{}\"}}],\"edges\":[{{\"id\":\"{tag}e{i}\",\"kind\":\"calls\",\"source\":\"n{}\",\"target\":\"{tag}{i}\"}}]}}}}",
        i % KINDS,
        i % 900
    )
}

fn run_ok(store: &SharedSessionStore, id: u64, request: &str) -> f64 {
    let t = Instant::now();
    let answer = store.run(id, request);
    let took = ms(t.elapsed());
    assert!(
        answer.contains("\"ok\":true"),
        "{}",
        &answer[..answer.len().min(300)]
    );
    took
}

fn main() {
    let n: usize = std::env::args()
        .nth(1)
        .and_then(|x| x.parse().ok())
        .expect("SIZE");
    let samples: usize = std::env::var("SAMPLES")
        .ok()
        .and_then(|x| x.parse().ok())
        .unwrap_or(10);
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    START.get_or_init(Instant::now);
    arqlet_model::clock::install(|| START.get().unwrap().elapsed().as_secs_f64() * 1e3);
    println!(
        "{}",
        json!({"measure": "environment", "size": n, "seed": SEED, "samples": samples, "load": round(load()),
            "counters": counters().is_some()})
    );
    let text = graph_text(n);
    let store = SharedSessionStore::default();
    let id = store.open();
    let import = format!("{{\"op\":\"import\",\"graph\":{text},\"limit\":1000,\"scene\":false}}");
    drop(text);
    let t = Instant::now();
    run_ok(&store, id, &import);
    drop(import);
    println!(
        "{}",
        json!({"size": n, "measure": "import", "ms": round(ms(t.elapsed()))})
    );
    store.set_in_place_from(usize::MAX);

    // ---- #508: publishing with marks of on-demand loading ----
    let marks = (n / 10).min(100_000);
    let mut at = 0;
    while at < marks {
        let end = (at + 50_000).min(marks);
        let ids: Vec<String> = (at..end).map(|i| format!("n{i}")).collect();
        let request = json!({"op":"payload","loaded":{"rows":{"nodes": ids}},"scene":false});
        run_ok(&store, id, &request.to_string());
        at = end;
    }
    let held = store
        .with_session_shared(id, |s| s.loaded_marks().map_or(0, |l| l.heap_bytes()))
        .unwrap();
    println!(
        "{}",
        json!({"size": n, "measure": "marks", "rowMarks": marks, "heapBytes": held})
    );
    // The deep clone of the marks (what `read_revision` and every `Content::apply` did before) against the count (now).
    let mut deep = Vec::new();
    let mut arc = Vec::new();
    for _ in 0..samples.max(10) {
        store
            .with_session_shared(id, |s| {
                let marks = s.loaded_marks().unwrap();
                let t = Instant::now();
                let copy = black_box((*marks).clone());
                deep.push(ms(t.elapsed()));
                drop(copy);
                let t = Instant::now();
                let count = black_box(std::sync::Arc::clone(&marks));
                arc.push(ms(t.elapsed()));
                drop(count);
            })
            .unwrap();
    }
    let shared_publish: Vec<f64> = (0..samples.max(10))
        .map(|_| ms(store.publish_cost(id).unwrap().0))
        .collect();
    println!(
        "{}",
        json!({"size": n, "measure": "marks_clone", "rowMarks": marks,
            "deepCloneMsP50": round(p50(&mut deep)), "arcCloneMsP50": round(p50(&mut arc)),
            "publishMsP50": round(p50(&mut shared_publish.clone()))})
    );
    // A write that marks nothing, with the marks there: the time of a `payload` set (the marks were cloned for every apply).
    measure(
        n,
        "payload_set_with_marks",
        json!({"rowMarks": marks}),
        samples.max(20),
        |i| {
            let request = json!({"op":"payload","set":{"nodes":{format!("n{}", i + 5): {"k": i}}},"scene":false});
            run_ok(&store, id, &request.to_string())
        },
    );

    // ---- #507: a write on a shared session ----
    let mut serial = 0usize;
    for (name, in_place, reader) in [
        ("write_beside_default", false, false),
        ("write_beside_reader_holds", false, true),
        ("write_in_place_alone", true, false),
        ("write_in_place_reader_holds", true, true),
    ] {
        store.set_in_place_from(if in_place { 0 } else { usize::MAX });
        // One write first, so that the first of the measure does not carry the first edit's one-off costs.
        run_ok(&store, id, &change(serial, "warm", false));
        serial += 1;
        let taken_before = store.publish_stats(id).unwrap().1;
        measure(
            n,
            name,
            json!({"inPlaceFrom": if in_place {0} else {-1}, "readerHolds": reader}),
            samples,
            |_| {
                serial += 1;
                let request = change(serial, "w", false);
                if reader {
                    let (held_tx, held_rx) = channel::<()>();
                    let (release_tx, release_rx) = channel::<()>();
                    std::thread::scope(|scope| {
                        let store = &store;
                        scope.spawn(move || {
                            store
                                .with_session_shared(id, |_| {
                                    held_tx.send(()).unwrap();
                                    release_rx.recv().unwrap();
                                })
                                .unwrap();
                        });
                        held_rx.recv().unwrap();
                        let took = run_ok(store, id, &request);
                        release_tx.send(()).unwrap();
                        took
                    })
                } else {
                    run_ok(&store, id, &request)
                }
            },
        );
        let (_, taken) = store.publish_stats(id).unwrap();
        println!(
            "{}",
            json!({"size": n, "measure": "taken", "name": name, "writesTakenOut": taken - taken_before})
        );
    }

    // The scene of the answer, on the default path (the share of building it).
    store.set_in_place_from(usize::MAX);
    measure(n, "write_beside_with_scene", json!({}), samples, |_| {
        serial += 1;
        run_ok(&store, id, &change(serial, "ws", true))
    });

    // Where the snapshot copy falls: the copy of the whole snapshot a write beside the revision makes, and of its parts.
    let snapshot = store
        .with_session_shared(id, |s| s.snapshot_copy_for_measurement())
        .unwrap()
        .expect("snapshot");
    let reps = samples.max(10);
    let time = |f: &dyn Fn()| -> f64 {
        let mut v: Vec<f64> = (0..reps)
            .map(|_| {
                let t = Instant::now();
                f();
                ms(t.elapsed())
            })
            .collect();
        round(p50(&mut v))
    };
    let before = counters();
    let whole = time(&|| {
        black_box(snapshot.clone());
    });
    let after = counters();
    let mut parts = serde_json::Map::new();
    macro_rules! part {
        ($($field:ident),*) => {$(
            parts.insert(stringify!($field).into(), json!(time(&|| { black_box(snapshot.$field.clone()); })));
        )*};
    }
    part!(
        graph,
        boxes,
        routes,
        labels,
        layered_plans,
        placement_boxes,
        placement_plans,
        bus_boxes,
        bus_lines,
        resolved_ports,
        boundary_crossings,
        geometry_issues,
        corridor_gaps,
        routing_issues,
        straight_edges,
        collapsed_ids,
        options
    );
    // The whole source graph is chunked since #521 (d1): a write beside the revision copies the chunks it touches; this is the cost of a flat copy of it.
    if let Some(full) = snapshot.full_graph.as_ref() {
        let before = counters();
        let t = time(&|| {
            black_box(full.to_graph());
        });
        let after = counters();
        parts.insert("full_graph_deep".into(), json!(t));
        if let (Some(a), Some(b)) = (before, after) {
            parts.insert(
                "full_graph_deep_instructions".into(),
                json!((b.0 - a.0) / reps as u64),
            );
        }
        parts.insert("full_graph_nodes".into(), json!(full.nodes().len()));
        parts.insert("full_graph_edges".into(), json!(full.edges().len()));
    }
    let mut line = json!({"size": n, "measure": "snapshot_copy", "wholeMsP50": whole, "partsMsP50": parts,
        "viewNodes": snapshot.graph.nodes.len(), "viewEdges": snapshot.graph.edges.len(),
        "boxes": snapshot.boxes.len(), "routes": snapshot.routes.len()});
    if let (Some(a), Some(b)) = (before, after) {
        line["wholeInstructions"] = json!((b.0 - a.0) / reps as u64);
    }
    println!("{line}");
    // What a publish costs as built (content, query store, pending flag; the snapshot is a count).
    let mut publish: Vec<f64> = (0..reps)
        .map(|_| ms(store.publish_cost(id).unwrap().0))
        .collect();
    println!(
        "{}",
        json!({"size": n, "measure": "publish", "msP50": round(p50(&mut publish))})
    );

    // ---- #507: what a reader that arrives during a write waits ----
    for (name, in_place) in [
        ("reader_wait_default", false),
        ("reader_wait_in_place", true),
    ] {
        store.set_in_place_from(if in_place { 0 } else { usize::MAX });
        run_ok(
            &store,
            id,
            &change(
                {
                    serial += 1;
                    serial
                },
                "rw",
                false,
            ),
        );
        let mut waits = Vec::new();
        let mut writes = Vec::new();
        for _ in 0..samples {
            serial += 1;
            let request = change(serial, "rw", false);
            let (started_tx, started_rx) = channel::<()>();
            std::thread::scope(|scope| {
                let store = &store;
                let reader = scope.spawn(move || {
                    started_rx.recv().unwrap();
                    // Let the writer take the revision out (it does so first thing).
                    std::thread::sleep(Duration::from_millis(3));
                    let t = Instant::now();
                    store.with_session_shared(id, |_| ()).unwrap();
                    ms(t.elapsed())
                });
                started_tx.send(()).unwrap();
                writes.push(run_ok(store, id, &request));
                waits.push(reader.join().unwrap());
            });
        }
        let (_, taken) = store.publish_stats(id).unwrap();
        println!(
            "{}",
            json!({"size": n, "measure": name, "samples": samples, "readerWaitMsP50": round(p50(&mut waits.clone())),
                "readerWaitMsMax": round(waits.iter().cloned().fold(0., f64::max)),
                "writeMsP50": round(p50(&mut writes.clone())), "takenSoFar": taken, "load": round(load())})
        );
    }
}
