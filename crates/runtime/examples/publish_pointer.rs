//! ADR 0041, steps a and b: what the publish pointer and the removed rollback copy cost. Provisional measurement aid; it records no
//! result by itself (`benchmarks/results/publish-pointer-*.md` holds the numbers with their load).
//!
//! `cargo run --profile fast -p arqlet-runtime --features query --example publish_pointer -- NODES [WRITES] [READS]`
//!
//! A generated graph (roots of 10 nodes: a container with 9 children, chained, with cross edges; seed fixed) is imported into a
//! `SharedSessionStore` session with limit min(NODES, 10000): up to 10000 nodes the view is the whole graph (unbounded), above it is
//! bounded (`fullGraph`, #349). It then times
//!   * `change` (one node and one edge added) and, with the feature `query`, `queryWrite` with `apply: true` (one node, one edge);
//!   * the latency of a small read (`details` of one node) beside a writer that runs `change` back to back, and without one.
//!
//! One JSON line is printed. The same file runs against any revision of the runtime that has `SharedSessionStore::run`.
use arqlet_runtime::shared_sessions::SharedSessionStore;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

fn graph(roots: usize) -> (String, usize) {
    let mut text = String::from("{\"nodes\":[");
    let mut count = 0;
    let mut next = {
        let mut x: u64 = 1;
        move |bound: usize| {
            x = x
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((x >> 33) as usize) % bound
        }
    };
    for r in 0..roots {
        if r > 0 {
            text.push(',');
        }
        write!(
            text,
            "{{\"id\":\"r{r}\",\"kind\":\"pkg\",\"label\":\"r{r}\"}}"
        )
        .unwrap();
        count += 1;
        for f in 0..9 {
            write!(
                text,
                ",{{\"id\":\"r{r}n{f}\",\"kind\":\"fn\",\"label\":\"r{r}n{f}\",\"parentId\":\"r{r}\"}}"
            )
            .unwrap();
            count += 1;
        }
    }
    text.push_str("],\"edges\":[");
    let mut first = true;
    let mut edge = |text: &mut String, a: String, b: String, i: &mut usize| {
        if !first {
            text.push(',');
        }
        first = false;
        write!(
            text,
            "{{\"id\":\"e{i}\",\"kind\":\"calls\",\"source\":\"{a}\",\"target\":\"{b}\"}}"
        )
        .unwrap();
        *i += 1;
    };
    let mut i = 0;
    for r in 0..roots {
        for f in 1..9 {
            edge(
                &mut text,
                format!("r{r}n{}", f - 1),
                format!("r{r}n{f}"),
                &mut i,
            );
        }
        edge(
            &mut text,
            format!("r{r}n0"),
            format!("r{}n1", (r + 1) % roots),
            &mut i,
        );
        let near = (r + 1 + next(50)) % roots;
        edge(
            &mut text,
            format!("r{r}n{}", next(9)),
            format!("r{near}n{}", next(9)),
            &mut i,
        );
        for _ in 0..10 {
            edge(
                &mut text,
                format!("r{r}n{}", next(9)),
                format!("r{r}n{}", next(9)),
                &mut i,
            );
        }
    }
    text.push_str("]}");
    (text, count)
}

fn ms(d: Duration) -> f64 {
    (d.as_secs_f64() * 1e6).round() / 1e3
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    sorted[((sorted.len() - 1) as f64 * p).round() as usize]
}

fn summary(mut v: Vec<f64>) -> serde_json::Value {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    serde_json::json!({"n": v.len(), "min": v[0], "p50": percentile(&v, 0.5), "p90": percentile(&v, 0.9),
        "p99": percentile(&v, 0.99), "max": v[v.len() - 1]})
}

fn change(name: &str, root: usize) -> String {
    format!(
        "{{\"op\":\"change\",\"scene\":false,\"patch\":{{\"nodes\":[{{\"id\":\"{name}\",\"kind\":\"fn\",\"label\":\"{name}\",\"parentId\":\"r{root}\"}}],\"edges\":[{{\"id\":\"e{name}\",\"kind\":\"calls\",\"source\":\"{name}\",\"target\":\"r{root}n3\"}}]}}}}"
    )
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let nodes: usize = args.get(1).and_then(|n| n.parse().ok()).expect("NODES");
    let writes: usize = args.get(2).and_then(|n| n.parse().ok()).unwrap_or(15);
    let reads: usize = args.get(3).and_then(|n| n.parse().ok()).unwrap_or(300);
    let roots = nodes / 10;
    let (text, count) = graph(roots);
    let store = SharedSessionStore::default();
    let id = store.open();
    let started = Instant::now();
    let answer = store.run(
        id,
        &format!(
            "{{\"op\":\"import\",\"graph\":{text},\"limit\":{},\"scene\":false}}",
            count.min(10_000)
        ),
    );
    assert!(
        answer.contains("\"ok\":true"),
        "{}",
        &answer[..answer.len().min(300)]
    );
    drop(text);
    let import_ms = ms(started.elapsed());
    // The first writes derive the structure the in-place path edits; they are not measured.
    for k in 0..2 {
        let a = store.run(id, &change(&format!("warm{k}"), k));
        assert!(a.contains("\"ok\":true"), "{a}");
    }
    let mut row = serde_json::json!({"nodes": count, "importMs": import_ms});

    let mut times = vec![];
    for k in 0..writes {
        let request = change(&format!("c{k}"), 10 + k);
        let t = Instant::now();
        let a = store.run(id, &request);
        times.push(ms(t.elapsed()));
        assert!(a.contains("\"ok\":true"), "{a}");
    }
    row["changeMs"] = summary(times);

    #[cfg(feature = "query")]
    {
        let mut times = vec![];
        for k in 0..writes {
            let root = 10 + writes + k;
            let request = serde_json::json!({"op": "queryWrite", "apply": true, "scene": false,
                "query": format!("MATCH (a {{id: 'r{root}n1'}}) CREATE (n:fn {{id: 'q{k}', label: 'Q', parentId: 'r{root}'}})-[:calls {{id: 'eq{k}'}}]->(a)")});
            let t = Instant::now();
            let a = store.run(id, &request.to_string());
            times.push(ms(t.elapsed()));
            assert!(a.contains("\"ok\":true"), "{a}");
        }
        row["queryWriteMs"] = summary(times);
    }

    // A small read beside a writer that changes back to back.
    let small = "{\"op\":\"details\",\"nodeId\":\"r3n3\"}".to_string();
    let a = store.run(id, &small);
    assert!(a.contains("\"ok\":true"), "{a}");
    let idle: Vec<f64> = (0..reads)
        .map(|_| {
            let t = Instant::now();
            store.run(id, &small);
            ms(t.elapsed())
        })
        .collect();
    row["smallReadIdleMs"] = summary(idle);
    let stop = AtomicBool::new(false);
    let (during, written) = std::thread::scope(|scope| {
        let writer = scope.spawn(|| {
            let mut k = 0;
            while !stop.load(Ordering::Relaxed) {
                let a = store.run(id, &change(&format!("b{k}"), 100 + k % 50));
                assert!(a.contains("\"ok\":true"), "{a}");
                k += 1;
            }
            k
        });
        // Let the writer start, then read while it writes.
        std::thread::sleep(Duration::from_millis(50));
        let during: Vec<f64> = (0..reads)
            .map(|_| {
                let t = Instant::now();
                let a = store.run(id, &small);
                let took = ms(t.elapsed());
                assert!(a.contains("\"ok\":true"), "{a}");
                std::thread::sleep(Duration::from_micros(500));
                took
            })
            .collect();
        stop.store(true, Ordering::Relaxed);
        (during, writer.join().unwrap())
    });
    row["smallReadDuringWritesMs"] = summary(during);
    row["writesDuringReads"] = serde_json::json!(written);
    row["exclusiveReads"] = serde_json::json!(store.exclusive_reads());
    println!("{row}");
}
