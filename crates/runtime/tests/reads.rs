//! #352: `neighbourhood`, `details` and `find` answered from the structures a session keeps (the id table and edge rows of the
//! query index, the tree of the nodes, the property indexes) against the same operations over the whole graph
//! (`EngineSession::read_whole_graph`, the functions that build what they need for the request). Seeded random sessions (a
//! graph with a hierarchy, cycles, self-loops, parallel and unresolved edges, a partial first view, payloads of every type,
//! patches that add and remove, toggles and reveals, on-demand loading) take random reads; every answer, errors and demands
//! included, must be the same text. Without the cargo feature `query` the session has nothing to keep and both are the whole-graph
//! path (the test then only checks that); with it, it checks that the kept path was taken.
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
const KEYS: [&str; 6] = ["k_int", "k_str", "k_bool", "k_float", "k_mixed", "k_sparse"];

fn graph(rng: &mut u64) -> Value {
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
    json!({"nodes": nodes, "edges": edges})
}

fn value(key: &str, rng: &mut u64) -> Value {
    let w = pick(rng, &WORDS);
    match key {
        "k_int" => json!(next(rng) % 12),
        "k_str" => json!(w),
        "k_bool" => json!(next(rng) % 2 == 0),
        "k_float" => json!(pick(rng, &[0.0, -0.0, 1.5, 2.5, -3.25])),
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
    out.push(json!({"op": "neighbourhood", "nodeId": "d0", "hops": 5000}));
    out.push(json!({"op": "details"}));
    out.push(json!({"op": "find", "query": "  "}));
    out
}

/// One seed's session: an import with a partial view (`limit`), options per seed, then steps.
fn run(seed: u64, options: Value, ondemand: bool) -> (usize, bool, [usize; 5]) {
    let mut rng = seed * 7919 + 13;
    let g = graph(&mut rng);
    let mut s = EngineSession::new();
    let a = s.run_value(
        &json!({"op": "import", "graph": g, "limit": 18, "options": options, "scene": false}),
    );
    assert_eq!(a["ok"], true, "{a}");
    if ondemand {
        let a = s.run_value(&json!({"op": "payload", "scene": false,
            "loaded": {"columns": [{"on": "nodes", "key": "k_int", "kinds": ["symbol"]}]}}));
        assert_eq!(a["ok"], true, "{a}");
    }
    let mut serial = 0u64;
    let mut compared = 0usize;
    let mut kept = false;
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
                let _ = s.run_value(&json!({"op": "reveal", "nodeId": nodes[next(&mut rng) as usize % nodes.len()], "scene": false}));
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
        kept |= s.query_index_kept();
        s.verify_query_index()
            .expect("the kept index equals a fresh one");
    }
    (compared, kept, seen)
}

#[test]
fn kept_reads_answer_as_the_whole_graph_does() {
    let mut compared = 0;
    let mut seen = [0usize; 5];
    for seed in 0..12u64 {
        // Plain options; communities above any container (derives nothing, the source is the structure); communities that do
        // divide (the structure is derived: the whole-graph path); on-demand loading.
        let options = match seed % 4 {
            0 => json!({}),
            1 => json!({"communities": 1000}),
            2 => json!({"communities": 3}),
            _ => json!({"levelOfDetail": {"depth": 1}}),
        };
        let (n, kept, covered) = run(seed, options, seed % 6 == 5);
        compared += n;
        for (total, c) in seen.iter_mut().zip(covered) {
            *total += c;
        }
        if cfg!(feature = "query") && seed % 4 != 2 {
            assert!(
                kept,
                "seed {seed}: the reads did not use the kept structures"
            );
        }
    }
    assert!(compared > 1000, "{compared}");
    assert!(seen.iter().all(|&c| c > 20), "covered too little: {seen:?}");
}

/// A session that answers from kept structures and one that has them dropped before every read (the structures are built
/// again from the graph) answer alike across patches: what a patch carries or drops is exact.
#[test]
fn reads_after_patches_equal_reads_on_fresh_structures() {
    for seed in 100..104u64 {
        let mut rng = seed * 31 + 5;
        let g = graph(&mut rng);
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
