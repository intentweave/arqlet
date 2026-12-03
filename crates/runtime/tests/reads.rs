//! #352: `neighbourhood`, `details` and `find` answered from the structures a session keeps (the id table and edge rows of the
//! query index, the tree of the nodes, the property indexes) against the same operations over the whole graph
//! (`EngineSession::read_whole_graph`, the functions that build what they need for the request). Seeded random sessions (a
//! graph with a hierarchy, cycles, self-loops, parallel and unresolved edges, a partial first view, payloads of every type,
//! patches that add and remove, toggles and reveals, on-demand loading) take random reads; every answer, errors and demands
//! included, must be the same text. The session counts the reads it answered from its kept structures
//! (`query_index_stats().reads_kept`), and every scenario asserts how many that were: a read that silently took the whole-graph
//! path would otherwise pass. The structures are not behind the cargo feature `query`, so this runs in the default build.
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};

fn next(rng: &mut u64) -> u64 {
    *rng = rng
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1_442_695_040_888_963_407);
    *rng >> 33
}

fn pick<T: Clone>(rng: &mut u64, list: &[T]) -> T {
    list[next(rng) as usize % list.len()].clone()
}

const WORDS: [&str; 8] = ["alpha", "beta", "Alpha", "gamma", "", "épsilon", "a-b", "b"];
const KEYS: [&str; 7] = [
    "k_int", "k_str", "k_bool", "k_float", "k_mixed", "k_sparse", "k_num",
];

fn graph(rng: &mut u64, variant: &str) -> Value {
    let mut nodes = Vec::new();
    let mut ids: Vec<String> = Vec::new();
    for d in 0..4 {
        nodes
            .push(json!({"id": format!("d{d}"), "kind": "directory", "label": format!("Dir {d}")}));
        ids.push(format!("d{d}"));
    }
    for f in 0..10 {
        let parent = format!("d{}", next(rng) % 4);
        nodes.push(
            json!({"id": format!("f{f}"), "kind": "file", "label": format!("file-{f}.rs"),
            "parentId": parent}),
        );
        ids.push(format!("f{f}"));
    }
    for s in 0..46 {
        let parent = format!("f{}", next(rng) % 10);
        nodes.push(
            json!({"id": format!("s{s}"), "kind": if s % 5 == 0 { "type" } else { "symbol" },
            "label": format!("Sym{s} {}", pick(rng, &WORDS)), "parentId": parent}),
        );
        ids.push(format!("s{s}"));
    }
    let mut edges = Vec::new();
    for e in 0..110 {
        let pick = |rng: &mut u64| ids[next(rng) as usize % ids.len()].clone();
        let (source, mut target) = (pick(rng), pick(rng));
        match e % 23 {
            1 => target = source.clone(),
            _ => {}
        }
        // An unresolved edge: no target.
        let target = if e % 23 == 3 {
            Value::Null
        } else {
            json!(target)
        };
        let kind = ["calls", "uses", "data"][e % 3];
        edges.push(json!({"id": format!("e{e}"), "kind": kind,
            "source": source, "target": target}));
        // A parallel edge with its own id.
        if e % 17 == 0 {
            edges.push(json!({"id": format!("e{e}b"), "kind": "calls", "source": source, "target": target}));
        }
    }
    let mut g = json!({"nodes": nodes, "edges": edges});
    match variant {
        // Memberships: a dimension the grouping priority can put first.
        "priority" => {
            g["memberships"] = json!({"dimensions": [{"id": "team", "label": "Team", "groups": [
                {"id": "red", "label": "Red", "members": ["s1", "s2", "s3", "f1"]},
                {"id": "blue", "label": "Blue", "members": ["s4", "s5", "s2"]}]}]});
        }
        // A bus given as members (no edges): the graph the reads take the whole-graph path for.
        "bus" => {
            let taps: Vec<Value> = (0..4)
                .map(|i| json!({"edge": format!("t{i}"), "node": format!("s{}", i + 6), "toBus": true, "kind": "connects"}))
                .collect();
            g["buses"] =
                json!([{"id": "can", "edges": [], "label": "CAN", "kind": "bus", "taps": taps}]);
        }
        // A bus drawn as one shared line (edges and taps): the graph stays the source.
        "trunk" => {
            let taps: Vec<Value> = (0..3)
                .map(|i| json!({"edge": format!("e{}", i * 4), "node": format!("s{}", i + 1), "toBus": true, "kind": "calls"}))
                .collect();
            g["buses"] = json!([{"id": "can", "edges": ["e0", "e4", "e8"], "label": "CAN", "kind": "bus", "taps": taps}]);
        }
        _ => {}
    }
    g
}

fn value(key: &str, rng: &mut u64) -> Value {
    let w = pick(rng, &WORDS);
    match key {
        "k_int" => json!(next(rng) % 12),
        "k_str" => json!(w),
        "k_bool" => json!(next(rng) % 2 == 0),
        "k_float" => json!(pick(rng, &[0.0, -0.0, 1.5, 2.5, -3.25])),
        // Whole numbers and fractions in one column: no typed index, the scan answers.
        "k_num" => {
            if next(rng) % 2 == 0 {
                json!(next(rng) % 5)
            } else {
                json!(0.5 + (next(rng) % 3) as f64)
            }
        }
        "k_mixed" => pick(
            rng,
            &[json!(1), json!("one"), json!(1.5), Value::Null, json!([1])],
        ),
        _ => json!(next(rng) % 4),
    }
}

fn payload(rng: &mut u64, ids: &[String]) -> Value {
    let mut nodes = serde_json::Map::new();
    for _ in 0..next(rng) % 40 {
        let id = ids[next(rng) as usize % ids.len()].clone();
        let mut props = serde_json::Map::new();
        for _ in 0..1 + next(rng) % 3 {
            let key = pick(rng, &KEYS);
            if key == "k_sparse" && next(rng) % 3 != 0 {
                continue;
            }
            props.insert(key.into(), value(key, rng));
        }
        nodes.insert(id, Value::Object(props));
    }
    let mut edges = serde_json::Map::new();
    for _ in 0..next(rng) % 10 {
        edges.insert(
            format!("e{}", next(rng) % 110),
            json!({"k_int": next(rng) % 5}),
        );
    }
    json!({"op": "payload", "scene": false, "set": {"nodes": nodes, "edges": edges}})
}

fn live(s: &mut EngineSession) -> (Vec<String>, Vec<String>) {
    let snapshot = s.snapshot().expect("a snapshot");
    let g = snapshot.source_graph.as_deref().unwrap_or(&snapshot.graph);
    (
        g.nodes.iter().map(|n| n.id.clone()).collect(),
        g.edges.iter().map(|e| e.id.clone()).collect(),
    )
}

fn patch(s: &mut EngineSession, rng: &mut u64, serial: &mut u64) -> Value {
    let (nodes, edges) = live(s);
    let mut patch = serde_json::Map::new();
    let roll = next(rng) % 5;
    let mut gone: Vec<String> = Vec::new();
    if roll == 1 || roll == 4 {
        for _ in 0..1 + next(rng) % 3 {
            let id = nodes[next(rng) as usize % nodes.len()].clone();
            if !gone.contains(&id) {
                gone.push(id);
            }
        }
        patch.insert("removeNodes".into(), json!(gone));
    }
    if roll == 2 {
        let mut e: Vec<&String> = Vec::new();
        for _ in 0..1 + next(rng) % 3 {
            let id = &edges[next(rng) as usize % edges.len()];
            if !e.contains(&id) {
                e.push(id);
            }
        }
        patch.insert("removeEdges".into(), json!(e));
    }
    let stays: Vec<&String> = nodes.iter().filter(|n| !gone.contains(*n)).collect();
    if roll != 1 && roll != 2 || next(rng) % 2 == 0 {
        let mut added = Vec::new();
        let mut fresh = Vec::new();
        for _ in 0..1 + next(rng) % 4 {
            *serial += 1;
            let id = format!("p{serial}");
            let parent = stays[next(rng) as usize % stays.len()].clone();
            let mut node =
                json!({"id": id, "kind": format!("kind{}", next(rng) % 3), "label": "added"});
            if next(rng) % 2 == 0 {
                node["parentId"] = json!(parent);
            }
            added.push(node);
            fresh.push(id);
        }
        patch.insert("nodes".into(), json!(added));
        let ends: Vec<&String> = stays.iter().copied().chain(fresh.iter()).collect();
        let e: Vec<Value> = (0..next(rng) % 4)
            .map(|_| {
                *serial += 1;
                json!({"id": format!("pe{serial}"), "kind": "uses",
                    "source": ends[next(rng) as usize % ends.len()],
                    "target": ends[next(rng) as usize % ends.len()]})
            })
            .collect();
        if !e.is_empty() {
            patch.insert("edges".into(), json!(e));
        }
    }
    if roll >= 3 && !stays.is_empty() {
        let id = stays[next(rng) as usize % stays.len()];
        patch.insert(
            "changeNodes".into(),
            json!([{"id": id, "kind": format!("kind{}", next(rng) % 3)}]),
        );
    }
    json!({"op": "patch", "patch": patch, "scene": false})
}

fn reads(s: &mut EngineSession, rng: &mut u64) -> Vec<Value> {
    let (nodes, edges) = live(s);
    let (lines, collapsed): (Vec<String>, Vec<String>) = {
        let snapshot = s.snapshot().expect("a snapshot");
        (
            snapshot.routes.iter().map(|r| r.id.clone()).collect(),
            snapshot.collapsed_ids.clone(),
        )
    };
    reads_of(&nodes, &edges, &lines, &collapsed, rng)
}

/// Random reads of the elements named (a session that must not lay out first gives its ids from the graph it imported).
fn reads_of(
    nodes: &[String],
    edges: &[String],
    lines: &[String],
    collapsed: &[String],
    rng: &mut u64,
) -> Vec<Value> {
    let node = |rng: &mut u64| match next(rng) % 12 {
        0 => "ghost".to_string(),
        1 if !collapsed.is_empty() => collapsed[next(rng) as usize % collapsed.len()].clone(),
        _ => nodes[next(rng) as usize % nodes.len()].clone(),
    };
    let edge = |rng: &mut u64| match next(rng) % 10 {
        0 => "eghost".to_string(),
        1 if !lines.is_empty() => lines[next(rng) as usize % lines.len()].clone(),
        _ => edges[next(rng) as usize % edges.len()].clone(),
    };
    let mut out = Vec::new();
    for _ in 0..6 {
        let mut n = json!({"op": "neighbourhood"});
        if next(rng) % 4 == 0 {
            n["nodeIds"] = json!([node(rng), node(rng)]);
        } else {
            n["nodeId"] = json!(node(rng));
        }
        if next(rng) % 2 == 0 {
            n["hops"] = json!(next(rng) % 4);
        }
        if next(rng) % 2 == 0 {
            n["direction"] = json!(pick(rng, &["out", "in", "both"]));
        }
        if next(rng) % 3 == 0 {
            n["edgeKinds"] = json!([pick(rng, &["calls", "uses", "data"])]);
        }
        out.push(n);
        let mut t = json!({"op": "trace", "from": node(rng), "to": node(rng)});
        if next(rng) % 3 == 0 {
            t["mode"] = json!("all");
        }
        if next(rng) % 3 == 0 {
            t["edgeKinds"] = json!([pick(rng, &["calls", "uses", "data"])]);
        }
        match next(rng) % 6 {
            0 => t["maxSteps"] = json!(next(rng) % 40),
            1 => {
                t["maxSteps"] = json!(next(rng) % 40);
                t["overBudget"] = json!("answer");
            }
            _ => {}
        }
        out.push(t);
        out.push(json!({"op": "details", "nodeId": node(rng)}));
        out.push(json!({"op": "details", "edgeId": edge(rng), "limit": pick(rng, &[1, 3, 50])}));
        let words = [
            "s1", "S", "file", "dir", "é", "--", "a-b", "alpha", "1", "1.5", "0", "zz", " Sym", "e",
        ];
        let mut f = json!({"op": "find", "query": pick(rng, &words)});
        if next(rng) % 2 == 0 {
            f["key"] = json!(pick(rng, &KEYS));
        }
        if next(rng) % 3 == 0 {
            f["nodeKinds"] = json!([pick(rng, &["symbol", "file", "type", "directory"])]);
        }
        if next(rng) % 2 == 0 {
            f["limit"] = json!(pick(rng, &[0, 1, 3, 1000]));
        }
        out.push(f);
    }
    // Requests that are refused.
    out.push(json!({"op": "neighbourhood"}));
    out.push(json!({"op": "trace", "from": "d0"}));
    out.push(json!({"op": "trace", "from": "d0", "to": "d1", "mode": "some"}));
    out.push(json!({"op": "neighbourhood", "nodeId": "d0", "hops": 5000}));
    out.push(json!({"op": "details"}));
    out.push(json!({"op": "find", "query": "  "}));
    out
}

/// One seed's session: an import with a partial view (`limit`), options per seed, then steps.
fn run(seed: u64, options: Value, ondemand: bool, variant: &str) -> (usize, usize, [usize; 5]) {
    let mut rng = seed * 7919 + 13;
    let g = graph(&mut rng, variant);
    let mut s = EngineSession::new();
    // "bounded": more roots than the limit, so the view is a selection of the whole import (#349); "deferred": no first layout
    // (#350), the reads answer from the placeholder.
    let limit = if variant == "bounded" { 3 } else { 18 };
    let mut request =
        json!({"op": "import", "graph": g, "limit": limit, "options": options, "scene": false});
    if variant == "deferred" {
        request["layout"] = json!("defer");
    }
    let a = s.run_value(&request);
    assert_eq!(a["ok"], true, "{variant}: {a}");
    if variant == "deferred" {
        assert!(s.layout_pending(), "the import was not deferred");
        let ids = |part: &str| -> Vec<String> {
            g[part]
                .as_array()
                .unwrap()
                .iter()
                .map(|x| x["id"].as_str().unwrap().to_string())
                .collect()
        };
        let (nodes, edges) = (ids("nodes"), ids("edges"));
        let mut checked = 0;
        for request in reads_of(&nodes, &edges, &[], &[], &mut rng) {
            if request["edgeId"].is_string() {
                continue; // an edge's details need the drawing
            }
            let mut fast = s.run_value(&request);
            let whole = s.read_whole_graph(&request);
            // The answer of a pending layout says so (`layoutPending`, `layoutRevision`, `pendingPatches`).
            if let Some(map) = fast.as_object_mut() {
                if request["op"] == "details" || map.contains_key("layoutPending") {
                    for key in ["layoutPending", "layoutRevision", "pendingPatches"] {
                        map.remove(key);
                    }
                }
            }
            assert_eq!(fast.to_string(), whole.to_string(), "deferred: {request}");
            checked += 1;
        }
        assert!(checked > 10 && s.layout_pending(), "{checked}");
        assert!(
            s.query_index_stats().reads_kept > 5,
            "the placeholder's reads did not use the kept structures"
        );
    }
    if variant == "nosource" || variant == "dangling" {
        // A snapshot with no shared source graph, or whose source names a parent it lacks: loaded as a host may.
        let mut snapshot = s.snapshot().expect("a snapshot").clone();
        if variant == "dangling" {
            let source =
                std::sync::Arc::make_mut(snapshot.source_graph.as_mut().expect("a source graph"));
            for node in source
                .nodes
                .iter_mut()
                .filter(|n| n.id.ends_with('3') || n.id == "s7")
            {
                node.parent_id = Some("missing-parent".into());
            }
        } else {
            snapshot.source_graph = None;
            snapshot.full_graph = None;
            snapshot.structure = None;
        }
        let mut fresh = EngineSession::new();
        fresh.load(snapshot);
        s = fresh;
    }
    if ondemand {
        let a = s.run_value(&json!({"op": "payload", "scene": false,
            "loaded": {"columns": [{"on": "nodes", "key": "k_int", "kinds": ["symbol"]}]}}));
        assert_eq!(a["ok"], true, "{a}");
    }
    let mut serial = 0u64;
    let mut compared = 0usize;
    // What the answers covered: neighbourhoods of more than one node, lines that carry edges, nodes with children, finds by key
    // with matches, demands.
    let mut seen = [0usize; 5];
    for step in 0..14 {
        let (nodes, _) = live(&mut s);
        match next(&mut rng) % 5 {
            0 | 1 => {
                let p = payload(&mut rng, &nodes);
                let _ = s.run_value(&p);
            }
            2 => {
                let p = patch(&mut s, &mut rng, &mut serial);
                // Refused when it removes a parent of a node that stays: the session is unchanged.
                let _ = s.run_value(&p);
            }
            3 => {
                let _ = s.run_value(&json!({"op": "reveal", "nodeIds": [nodes[next(&mut rng) as usize % nodes.len()]], "scene": false}));
            }
            _ => {
                let _ = s.run_value(&json!({"op": "toggle", "nodeId": nodes[next(&mut rng) as usize % nodes.len()], "scene": false}));
            }
        }
        if step % 3 == 0 {
            let _ = s.run_value(&json!({"op": "query", "query": "MATCH (n) RETURN count(n)"}));
        }
        for request in reads(&mut s, &mut rng) {
            let fast = s.run_value(&request);
            let whole = s.read_whole_graph(&request);
            assert_eq!(
                fast.to_string(),
                whole.to_string(),
                "seed {seed} step {step}: {request}"
            );
            compared += 1;
            if compared % 7 == 0 {
                assert_eq!(
                    s.heap_estimate(),
                    s.heap_estimate_fresh(),
                    "seed {seed} step {step}"
                );
            }
            seen[0] += usize::from(fast["nodes"].as_array().is_some_and(|n| n.len() > 1));
            seen[1] += usize::from(fast["route"]["edgeCount"].as_u64().is_some_and(|n| n > 0));
            seen[2] += usize::from(fast["node"]["children"].as_u64().is_some_and(|n| n > 0));
            seen[3] += usize::from(
                request["key"].is_string() && fast["total"].as_u64().is_some_and(|n| n > 0),
            );
            seen[4] += usize::from(fast["demand"].is_object());
        }
        s.verify_query_index()
            .expect("the kept index equals a fresh one");
    }
    (compared, s.query_index_stats().reads_kept, seen)
}

#[test]
fn kept_reads_answer_as_the_whole_graph_does() {
    // (options, graph variant, on demand, whether the reads are answered from the kept structures)
    let scenarios: Vec<(Value, &str, bool, Option<bool>)> = vec![
        (json!({}), "plain", false, Some(true)),
        // Communities above any container: the source is the structure.
        (json!({"communities": 1000}), "plain", false, Some(true)),
        // Communities that divide: a derived structure, read from the session's structure.
        (json!({"communities": 3}), "plain", false, Some(true)),
        (
            json!({"communities": 3, "levelOfDetail": {"depth": 1}}),
            "plain",
            true,
            Some(true),
        ),
        (
            json!({"levelOfDetail": {"depth": 1}}),
            "plain",
            false,
            Some(true),
        ),
        // A compacting filter and a plain one.
        (
            json!({"hidden": {"nodeKinds": ["type"], "compact": true}}),
            "plain",
            false,
            Some(true),
        ),
        (
            json!({"hidden": {"nodeKinds": ["type"], "nodes": ["s2"]}}),
            "plain",
            false,
            Some(true),
        ),
        // Given groups.
        (
            json!({"groups": {"s1": ["Alpha"], "s2": ["Alpha"], "s3": ["Alpha", "Inner"], "s9": ["Beta"]}}),
            "plain",
            false,
            Some(true),
        ),
        // A grouping priority (the groupings of a node are the whole-graph path's).
        (
            json!({"groupingPriority": [{"by": "team"}, {"by": "parent"}]}),
            "priority",
            false,
            Some(true),
        ),
        // A snapshot with no shared source graph; a source with a dangling parent.
        // A bounded import (the view is a selection of the whole graph) and a deferred one, also with derived structures.
        (json!({}), "bounded", false, Some(true)),
        (json!({"communities": 3}), "bounded", false, Some(true)),
        (json!({}), "deferred", false, Some(true)),
        (json!({"communities": 3}), "deferred", false, Some(true)),
        (json!({}), "nosource", false, Some(true)),
        (json!({"communities": 3}), "dangling", false, Some(true)),
        // A bus drawn as one shared line; buses given as members (the whole-graph path).
        (json!({"busStyle": "trunk"}), "trunk", false, None),
        (json!({}), "bus", false, Some(false)),
    ];
    let mut compared = 0;
    let mut seen = [0usize; 5];
    for (seed, (options, variant, ondemand, kept)) in scenarios.into_iter().enumerate() {
        let (n, answered, covered) = run(seed as u64, options.clone(), ondemand, variant);
        compared += n;
        for (total, c) in seen.iter_mut().zip(covered) {
            *total += c;
        }
        if kept == Some(true) {
            // Most requests are reads of a known element; a few are refused before they read.
            assert!(
                answered * 2 > n,
                "{variant} {options}: {answered} of {n} reads came from the kept structures"
            );
        } else if kept == Some(false) {
            assert_eq!(
                answered, 0,
                "{variant} {options}: expected the whole-graph path"
            );
        }
    }
    assert!(compared > 1000, "{compared}");
    assert!(seen.iter().all(|&c| c > 20), "covered too little: {seen:?}");
}

/// Partial reveals (the drill-down) and communities together, many of them: the structure the session reads is the one the view
/// was made from, and the reads equal the whole-graph path after every reveal and toggle.
#[test]
fn reveals_and_communities_read_the_sessions_structure() {
    let mut partial = 0;
    for seed in 200..206u64 {
        let mut rng = seed * 17 + 3;
        let g = graph(&mut rng, "plain");
        let options = if seed % 2 == 0 {
            json!({"communities": 3})
        } else {
            json!({})
        };
        let mut s = EngineSession::new();
        let a = s.run_value(
            &json!({"op": "import", "graph": g, "limit": 12, "options": options, "scene": false}),
        );
        assert_eq!(a["ok"], true, "{a}");
        for step in 0..10 {
            let (nodes, _) = live(&mut s);
            let id = nodes[next(&mut rng) as usize % nodes.len()].clone();
            let op = if step % 3 == 0 { "toggle" } else { "reveal" };
            let _ = s.run_value(&if op == "reveal" {
                json!({"op": op, "nodeIds": [id], "scene": false})
            } else {
                json!({"op": op, "nodeId": id, "scene": false})
            });
            partial += usize::from(s.snapshot().is_some_and(|x| !x.options.partial.is_empty()));
            for request in reads(&mut s, &mut rng) {
                assert_eq!(
                    s.run_value(&request).to_string(),
                    s.read_whole_graph(&request).to_string(),
                    "seed {seed} step {step}: {request}"
                );
            }
        }
        assert!(s.query_index_stats().reads_kept > 100);
    }
    assert!(partial > 10, "too few views shown in part: {partial}");
}

/// A session that answers from kept structures and one that has them dropped before every read (the structures are built
/// again from the graph) answer alike across patches: what a patch carries or drops is exact.
#[test]
fn reads_after_patches_equal_reads_on_fresh_structures() {
    for seed in 100..104u64 {
        let mut rng = seed * 31 + 5;
        let g = graph(&mut rng, "plain");
        let new = || EngineSession::new();
        let (mut a, mut b) = (new(), new());
        for s in [&mut a, &mut b] {
            let r = s.run_value(
                &json!({"op": "import", "graph": g.clone(), "limit": 18, "scene": false}),
            );
            assert_eq!(r["ok"], true, "{r}");
        }
        let mut serial = 0u64;
        for _ in 0..8 {
            let p = patch(&mut a, &mut rng, &mut serial);
            assert_eq!(a.run_value(&p).to_string(), b.run_value(&p).to_string());
            let mut r2 = rng;
            let requests = reads(&mut a, &mut rng);
            let _ = reads(&mut b, &mut r2);
            for request in requests {
                b.drop_query_index();
                assert_eq!(
                    a.run_value(&request).to_string(),
                    b.run_value(&request).to_string(),
                    "seed {seed}: {request}"
                );
            }
        }
    }
}

/// #407: a trace lists its nodes and edges along the path, from `from` to `to`, also when only the way back has a path
/// (`reversed` says so), and a kept session answers as the whole-graph path does, with a budget too.
#[test]
fn a_trace_lists_the_path_from_start_to_end() {
    // The chain c0 -> c1 -> ... -> c5 is listed in the reverse of the order of the graph's nodes, and a shortcut c0 -> c3 makes
    // the shortest path c0, c3, c4, c5; a parallel edge and a self-loop on c3 do not change the nodes.
    let mut nodes: Vec<Value> = (0..6)
        .rev()
        .map(|i| json!({"id": format!("c{i}"), "kind": "n", "label": "x"}))
        .collect();
    nodes.push(json!({"id": "far", "kind": "n", "label": "x"}));
    let mut edges: Vec<Value> = (0..5)
        .map(|i| json!({"id": format!("e{i}"), "kind": "calls", "source": format!("c{i}"), "target": format!("c{}", i + 1)}))
        .collect();
    edges.push(json!({"id": "short", "kind": "calls", "source": "c0", "target": "c3"}));
    edges.push(json!({"id": "again", "kind": "calls", "source": "c3", "target": "c4"}));
    edges.push(json!({"id": "loop", "kind": "calls", "source": "c3", "target": "c3"}));
    let mut s = EngineSession::new();
    let a = s.run_value(
        &json!({"op": "import", "graph": {"nodes": nodes, "edges": edges}, "limit": 50, "scene": false}),
    );
    assert_eq!(a["ok"], true, "{a}");
    let ids = |v: &Value| -> Vec<String> {
        v.as_array()
            .unwrap()
            .iter()
            .map(|x| x.as_str().unwrap().to_string())
            .collect()
    };
    let forward = s.run_value(&json!({"op": "trace", "from": "c0", "to": "c5"}));
    assert_eq!(
        ids(&forward["nodes"]),
        ["c0", "c3", "c4", "c5"],
        "{forward}"
    );
    assert_eq!(
        ids(&forward["edges"]),
        ["short", "e3", "again", "e4"],
        "{forward}"
    );
    assert_eq!(forward["reversed"], false);
    // The other way: no path from c5 to c0, the path runs from c0 to c5 (`reversed`), and is listed from c5 to c0.
    let back = s.run_value(&json!({"op": "trace", "from": "c5", "to": "c0"}));
    assert_eq!(back["reversed"], true, "{back}");
    assert_eq!(ids(&back["nodes"]), ["c5", "c4", "c3", "c0"], "{back}");
    assert_eq!(
        ids(&back["edges"]),
        ["e4", "again", "e3", "short"],
        "{back}"
    );
    assert_eq!(back["length"], 3);
    // All walks, a budget, no path, an unknown node, and the whole-graph path: the same text.
    let requests = [
        json!({"op": "trace", "from": "c0", "to": "c5", "mode": "all"}),
        json!({"op": "trace", "from": "c5", "to": "c0", "mode": "all"}),
        json!({"op": "trace", "from": "c0", "to": "far"}),
        json!({"op": "trace", "from": "c0", "to": "c5", "maxSteps": 3}),
        json!({"op": "trace", "from": "c0", "to": "c5", "maxSteps": 3, "overBudget": "answer"}),
        json!({"op": "trace", "from": "c5", "to": "c0", "maxSteps": 6, "overBudget": "answer"}),
        json!({"op": "trace", "from": "c0", "to": "ghost"}),
    ];
    let before = s.query_index_stats().reads_kept;
    for request in requests {
        let fast = s.run_value(&request);
        assert_eq!(
            fast.to_string(),
            s.read_whole_graph(&request).to_string(),
            "{request}"
        );
    }
    assert!(s.query_index_stats().reads_kept >= before + 6);
    let all = s.run_value(&json!({"op": "trace", "from": "c0", "to": "c5", "mode": "all"}));
    assert_eq!(
        ids(&all["nodes"]),
        ["c0", "c3", "c1", "c4", "c2", "c5"],
        "{all}"
    );
}

/// #407: a node of shape `busLine` is a shared medium: a trace runs node, bus, node over edges that all point at the bus, and
/// the kept path follows it as the whole-graph path does.
#[test]
fn a_trace_crosses_a_bus_line_node_as_the_whole_graph_path_does() {
    let node = |id: &str, shape: &str| json!({"id": id, "kind": "n", "label": id, "shape": shape});
    let edge =
        |id: &str, s: &str, t: &str| json!({"id": id, "kind": "calls", "source": s, "target": t});
    let graph = json!({
        "nodes": [node("a", "rect"), node("bus", "busLine"), node("b", "rect"), node("c", "rect")],
        "edges": [edge("ea", "a", "bus"), edge("eb", "b", "bus"), edge("ec", "bus", "c")],
    });
    let mut s = EngineSession::new();
    let a = s.run_value(&json!({"op": "import", "graph": graph, "limit": 50, "scene": false}));
    assert_eq!(a["ok"], true, "{a}");
    for (from, to, mode) in [
        ("a", "b", "shortest"),
        ("b", "a", "all"),
        ("c", "a", "shortest"),
        ("a", "c", "all"),
    ] {
        let request = json!({"op": "trace", "from": from, "to": to, "mode": mode});
        let fast = s.run_value(&request);
        assert_eq!(fast["found"], true, "{fast}");
        assert_eq!(
            fast.to_string(),
            s.read_whole_graph(&request).to_string(),
            "{request}"
        );
    }
    let ab = s.run_value(&json!({"op": "trace", "from": "a", "to": "b"}));
    assert_eq!(ab["nodes"], json!(["a", "bus", "b"]), "{ab}");
    assert_eq!(ab["edges"], json!(["ea", "eb"]), "{ab}");
}
