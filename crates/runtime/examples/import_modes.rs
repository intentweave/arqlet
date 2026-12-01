//! Measurement of the import (#349, #350): a generated graph with many roots (a root holds nine leaves; chains, calls to
//! the next root and random calls inside the neighbourhood, about two edges per node, seed 1 and a fixed generator) imported
//! into a session in one of three ways. One process per row, so the peak is the process's (`/usr/bin/time -l`).
//!
//!   cargo run --release -p arqlet-runtime --example import_modes -- NODES MODE [LIMIT]
//!
//! MODE: `immediate` (the import lays out the first view), `defer` (`layout: "defer"`, then one request that needs no drawing:
//! `memory`), `defer-scene` (`defer`, then `scene`, which makes the layout). LIMIT defaults to 10000 (`MAX_VIEW_LIMIT`).
//! Prints one JSON line. Times are wall clock of the session call, the request text built before; `defer` is not available
//! in engines before #350, where the line says `unsupported`.
use arqlet_runtime::engine_session::EngineSession;
use std::fmt::Write;
use std::time::Instant;

fn graph_text(nodes: usize) -> (String, usize, usize) {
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
                ",{{\"id\":\"r{r}n{f}\",\"kind\":\"fn\",\"label\":\"fn {r}.{f}\",\"parentId\":\"r{r}\"}}"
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

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let nodes: usize = args.get(1).and_then(|n| n.parse().ok()).expect("NODES");
    let mode = args.get(2).map(String::as_str).expect("MODE");
    let limit: usize = args.get(3).and_then(|n| n.parse().ok()).unwrap_or(10_000);
    let (graph, node_count, edge_count) = graph_text(nodes);
    // The whole-graph copy a view edit of a bounded view makes (`arqlet_model::follow_source`), timed alone: a selection of
    // the first 10 000 nodes, one shape changed, followed in the whole graph.
    if mode == "follow" {
        let full: arqlet_model::Graph = serde_json::from_str(&graph).unwrap();
        let mut before = full.shell();
        before.nodes = full.nodes.iter().take(limit).cloned().collect();
        let mut after = before.clone();
        after.nodes[1].shape = arqlet_model::NodeShape::Circle;
        let mut times = Vec::new();
        for _ in 0..3 {
            let started = Instant::now();
            let followed = arqlet_model::follow_source(&before, &after, &full);
            times.push(((started.elapsed().as_secs_f64() * 1000. * 10.).round() / 10.));
            assert_eq!(followed.nodes.len(), full.nodes.len());
        }
        println!(
            "{}",
            serde_json::json!({"nodes": node_count, "mode": mode, "followMs": times, "ok": true})
        );
        return;
    }
    let layout = match mode {
        "immediate" => String::new(),
        "defer" | "defer-scene" => ",\"layout\":\"defer\"".to_string(),
        // An import with its layout, then one interactive edit of the bounded view, timed alone.
        "edit-shape" | "edit-direction" | "edit-patch" => String::new(),
        other => panic!("unknown mode {other}"),
    };
    let request = format!(
        "{{\"op\":\"import\",\"graph\":{graph},\"limit\":{limit},\"scene\":false{layout}}}"
    );
    drop(graph);
    let mut session = EngineSession::new();
    let started = Instant::now();
    let answer: serde_json::Value = serde_json::from_str(&session.run(&request)).unwrap();
    let import_ms = started.elapsed().as_secs_f64() * 1000.;
    drop(request);
    let mut row = serde_json::json!({
        "nodes": node_count, "edges": edge_count, "roots": nodes / 10, "mode": mode, "limit": limit,
        "ok": answer["ok"], "importMs": (import_ms * 10.).round() / 10.,
        "layoutPending": answer["layoutPending"], "kept": answer["kept"], "dropped": answer["dropped"],
    });
    if answer["ok"] != true {
        row["error"] = answer["error"].clone();
    } else if mode.starts_with("defer") && answer["layoutPending"] != true {
        row["unsupported"] = true.into();
    } else {
        if mode.starts_with("defer") {
            let started = Instant::now();
            let memory: serde_json::Value =
                serde_json::from_str(&session.run("{\"op\":\"memory\"}")).unwrap();
            row["memoryOpMs"] =
                ((started.elapsed().as_secs_f64() * 1000. * 10.).round() / 10.).into();
            row["memoryNodes"] = memory["nodes"].clone();
        }
        if let Some(edit) = mode.strip_prefix("edit-") {
            let (revision, version, node) = {
                let snapshot = session.snapshot().expect("a snapshot");
                (
                    snapshot.revision,
                    snapshot.layout_version,
                    snapshot
                        .graph
                        .nodes
                        .iter()
                        .find(|n| n.parent_id.is_some())
                        .map(|n| n.id.clone())
                        .unwrap(),
                )
            };
            let request = match edit {
                "shape" => format!("{{\"op\":\"shape\",\"nodeId\":\"{node}\",\"shape\":\"circle\",\"expectedRevision\":{revision},\"expectedLayoutVersion\":{version},\"scene\":false}}"),
                "direction" => format!("{{\"op\":\"direction\",\"direction\":\"tb\",\"expectedRevision\":{revision},\"expectedLayoutVersion\":{version},\"scene\":false}}"),
                _ => "{\"op\":\"patch\",\"patch\":{\"nodes\":[{\"id\":\"zz\",\"kind\":\"fn\",\"label\":\"z\",\"parentId\":\"r5\"}]},\"scene\":false}".to_string(),
            };
            let started = Instant::now();
            let answer: serde_json::Value = serde_json::from_str(&session.run(&request)).unwrap();
            row["editMs"] = ((started.elapsed().as_secs_f64() * 1000. * 10.).round() / 10.).into();
            row["editOk"] = answer["ok"].clone();
            row["editError"] = answer["error"].clone();
        }
        if mode == "defer-scene" {
            let started = Instant::now();
            let scene = session.run("{\"op\":\"scene\"}");
            row["firstSceneMs"] =
                ((started.elapsed().as_secs_f64() * 1000. * 10.).round() / 10.).into();
            row["sceneBytes"] = scene.len().into();
        }
        // What the session holds (estimated), and the nodes the requests read: the source graph's.
        let memory: serde_json::Value =
            serde_json::from_str(&session.run("{\"op\":\"memory\"}")).unwrap();
        row["heldBytes"] = memory["total"].clone();
        row["graphNodesInSession"] = memory["nodes"].clone();
    }
    println!("{row}");
}
