//! Measurement for #363 (provisional): what an interactive edit of a bounded session costs. A generated graph (the
//! generator of `import_modes`, 10 nodes and 20 edges per root, seed 1) is imported with its first layout (limit 10 000);
//! then, in this order, in `layoutMode` immediate and again in `onDemand`: a small `patch` (10 nodes and 10 edges added,
//! 5 nodes removed), a `diff` with `apply` of a revision that changes about 1 % of the nodes (a label), `shape`, `direction`.
//! Each is timed alone (wall clock of `EngineSession::run`, request text built before). Mode `whole` times the whole-graph
//! work alone, in process: `Graph::clone`, `validate`, `follow_source`, five repetitions.
//!
//!   cargo run --release -p arqlet-runtime --example bounded_edits -- NODES ops|whole
//!
//! Prints one JSON line.
use arqlet_runtime::engine_session::EngineSession;
use std::fmt::Write;
use std::time::Instant;

fn graph_text(nodes: usize, variant: u32) -> (String, usize, usize) {
    let roots = nodes / 10;
    let mut seed: u64 = 1;
    let mut next = move |bound: usize| {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((seed >> 33) as usize) % bound
    };
    let mut text = String::with_capacity(nodes * 140);
    text.push_str("{\"nodes\":[");
    let mut count = 0;
    for r in 0..roots {
        if r > 0 {
            text.push(',');
        }
        write!(
            text,
            "{{\"id\":\"r{r}\",\"kind\":\"package\",\"label\":\"package {r}\"}}"
        )
        .unwrap();
        count += 1;
        for f in 0..9 {
            write!(
                text,
                ",{{\"id\":\"r{r}n{f}\",\"kind\":\"fn\",\"label\":\"fn {r}.{f}{tag}\",\"parentId\":\"r{r}\"}}",
                tag = if variant > 0 && (r * 10 + f) % 100 == 0 { format!(" v{variant}") } else { String::new() }
            )
            .unwrap();
            count += 1;
        }
    }
    text.push_str("],\"edges\":[");
    let mut edges = 0;
    let mut edge = |text: &mut String, a: String, b: String| {
        if edges > 0 {
            text.push(',');
        }
        write!(
            text,
            "{{\"id\":\"e{edges}\",\"kind\":\"calls\",\"source\":\"{a}\",\"target\":\"{b}\"}}"
        )
        .unwrap();
        edges += 1;
    };
    for r in 0..roots {
        for f in 1..9 {
            edge(&mut text, format!("r{r}n{}", f - 1), format!("r{r}n{f}"));
        }
        edge(
            &mut text,
            format!("r{r}n0"),
            format!("r{}n1", (r + 1) % roots),
        );
        let near = (r + 1 + next(50)) % roots;
        edge(
            &mut text,
            format!("r{r}n{}", next(9)),
            format!("r{near}n{}", next(9)),
        );
        for _ in 0..10 {
            edge(
                &mut text,
                format!("r{r}n{}", next(9)),
                format!("r{r}n{}", next(9)),
            );
        }
    }
    text.push_str("]}");
    (text, count, edges)
}

fn ms(started: Instant) -> f64 {
    (started.elapsed().as_secs_f64() * 1000. * 10.).round() / 10.
}

fn run(session: &mut EngineSession, request: &str) -> (f64, serde_json::Value) {
    let started = Instant::now();
    let answer: serde_json::Value = serde_json::from_str(&session.run(request)).unwrap();
    (ms(started), answer)
}

fn expected(session: &mut EngineSession) -> (u64, u64) {
    let snapshot = session.snapshot().expect("a snapshot");
    (snapshot.revision as u64, snapshot.layout_version as u64)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let nodes: usize = args.get(1).and_then(|n| n.parse().ok()).expect("NODES");
    let mode = args.get(2).map(String::as_str).expect("MODE");
    let (graph, node_count, edge_count) = graph_text(nodes, 0);
    if mode == "whole" {
        let full: arqlet_model::Graph = serde_json::from_str(&graph).unwrap();
        let mut before = full.shell();
        before.nodes = full.nodes.iter().take(10_000).cloned().collect();
        let mut after = before.clone();
        after.nodes[1].shape = arqlet_model::NodeShape::Circle;
        let (mut clone, mut validate, mut follow) = (vec![], vec![], vec![]);
        for _ in 0..5 {
            let t = Instant::now();
            let copy = full.clone();
            clone.push(ms(t));
            drop(copy);
            let t = Instant::now();
            arqlet_model::validate(&full).unwrap();
            validate.push(ms(t));
            let t = Instant::now();
            let followed = arqlet_model::follow_source(&before, &after, &full);
            follow.push(ms(t));
            assert_eq!(followed.nodes.len(), full.nodes.len());
        }
        println!(
            "{}",
            serde_json::json!({"nodes": node_count, "edges": edge_count, "mode": mode, "cloneMs": clone, "validateMs": validate, "followMs": follow})
        );
        return;
    }
    // `LIMIT` (default 10000; 0 takes every node, so the view is not bounded) and `OPTIONS` (a JSON object of layout options, default
    // none) for the unbounded twin and for runs under `incrementalPatch`.
    let limit: usize = std::env::var("LIMIT")
        .ok()
        .and_then(|l| l.parse().ok())
        .unwrap_or(10_000);
    let options = std::env::var("OPTIONS").unwrap_or_else(|_| "{}".into());
    let limit = format!("\"limit\":{},", if limit == 0 { node_count } else { limit });
    let request = format!(
        "{{\"op\":\"import\",\"graph\":{graph},{limit}\"options\":{options},\"scene\":false}}"
    );
    drop(graph);
    let mut session = EngineSession::new();
    let (import_ms, answer) = run(&mut session, &request);
    drop(request);
    assert_eq!(answer["ok"], true, "{answer}");
    let mut row = serde_json::json!({"nodes": node_count, "edges": edge_count, "mode": mode, "importMs": import_ms,
        "kept": answer["kept"]});
    let mut variant = 0;
    for (t, block) in ["immediate", "onDemand"].into_iter().enumerate() {
        let (_, a) = run(
            &mut session,
            &format!("{{\"op\":\"layoutMode\",\"mode\":\"{block}\"}}"),
        );
        assert_eq!(a["ok"], true, "{a}");
        if t > 0 {
            // Not timed: back to the default direction, so the generated revision of the diff says what the source says.
            let (rev, ver) = expected(&mut session);
            let (_, a) = run(&mut session, &format!("{{\"op\":\"direction\",\"direction\":\"lr\",\"expectedRevision\":{rev},\"expectedLayoutVersion\":{ver},\"scene\":false}}"));
            assert_eq!(a["ok"], true, "{a}");
        }
        // patch: 10 nodes and 10 edges added in the first roots (the view), 5 leaves removed.
        let mut added = String::new();
        let mut edges = String::new();
        for i in 0..10 {
            if i > 0 {
                added.push(',');
                edges.push(',');
            }
            write!(added, "{{\"id\":\"p{t}_{i}\",\"kind\":\"fn\",\"label\":\"p{t}_{i}\",\"parentId\":\"r{i}\"}}").unwrap();
            write!(edges, "{{\"id\":\"pe{t}_{i}\",\"kind\":\"calls\",\"source\":\"p{t}_{i}\",\"target\":\"r{}n3\"}}", i + 1).unwrap();
        }
        let removed: Vec<String> = (0..5)
            .map(|i| format!("\"r{}n8\"", 20 + 5 * t + i))
            .collect();
        let patch = format!("{{\"op\":\"patch\",\"patch\":{{\"nodes\":[{added}],\"edges\":[{edges}],\"removeNodes\":[{}]}},\"scene\":false}}", removed.join(","));
        let (patch_ms, a) = run(&mut session, &patch);
        row[format!("{block}.patch")] =
            serde_json::json!({"ms": patch_ms, "ok": a["ok"], "error": a["error"]});
        // diff: a revision that differs by about 1 % of the nodes (a label), plus the patch's own changes against it.
        variant += 1;
        let (revision, _, _) = graph_text(nodes, variant);
        let text =
            format!("{{\"op\":\"diff\",\"graph\":{revision},\"apply\":true,\"scene\":false}}");
        drop(revision);
        let (diff_ms, a) = run(&mut session, &text);
        drop(text);
        row[format!("{block}.diff")] = serde_json::json!({"ms": diff_ms, "ok": a["ok"], "error": a["error"], "applied": a["applied"],
            "expressible": a["expressible"], "reasons": a["reasons"], "nodes": a["nodes"], "edges": a["edges"]});
        let (rev, ver) = expected(&mut session);
        let node = session
            .snapshot()
            .unwrap()
            .graph
            .nodes
            .iter()
            .filter(|n| n.parent_id.is_some())
            .nth(10 + t)
            .unwrap()
            .id
            .clone();
        let shape = format!("{{\"op\":\"shape\",\"nodeId\":\"{node}\",\"shape\":\"circle\",\"expectedRevision\":{rev},\"expectedLayoutVersion\":{ver},\"scene\":false}}");
        let (shape_ms, a) = run(&mut session, &shape);
        row[format!("{block}.shape")] =
            serde_json::json!({"ms": shape_ms, "ok": a["ok"], "error": a["error"]});
        let (rev, ver) = expected(&mut session);
        let dir = "tb";
        let direction = format!("{{\"op\":\"direction\",\"direction\":\"{dir}\",\"expectedRevision\":{rev},\"expectedLayoutVersion\":{ver},\"scene\":false}}");
        let (dir_ms, a) = run(&mut session, &direction);
        row[format!("{block}.direction")] =
            serde_json::json!({"ms": dir_ms, "ok": a["ok"], "error": a["error"]});
    }
    println!("{row}");
}
