//! #314: an index carried over a patch (`ModelIndex::apply_patch`) must answer exactly as an index built from scratch for the
//! patched graph. A reference applier (the order the runtime's patch has: changes in place, removals with their subtrees and
//! the edges at them, additions) makes the graphs; seeded random sequences of patches run through both.
use arqlet_model::{Graph, GraphPatch};
use arqlet_query::{Direction, GraphStore, NodeId};
use arqlet_query_model::{Applied, ModelIndex, ModelStore, Payload};
use serde_json::{json, Value};
use std::collections::BTreeSet;

fn next(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

const KINDS: [&str; 4] = ["fn", "type", "mod", "const"];

/// The reference: `patch` applied to the JSON of a graph.
fn apply(graph: &Value, patch: &Value) -> Value {
    let mut nodes = graph["nodes"].as_array().unwrap().clone();
    let mut edges = graph["edges"].as_array().unwrap().clone();
    for c in patch["changeNodes"].as_array().into_iter().flatten() {
        let n = nodes.iter_mut().find(|n| n["id"] == c["id"]).unwrap();
        for k in ["kind", "label", "parentId"] {
            if let Some(v) = c.get(k) {
                n[k] = v.clone();
            }
        }
    }
    for c in patch["changeEdges"].as_array().into_iter().flatten() {
        let e = edges.iter_mut().find(|e| e["id"] == c["id"]).unwrap();
        for k in ["kind", "source", "target"] {
            if let Some(v) = c.get(k) {
                e[k] = v.clone();
            }
        }
    }
    let mut gone: BTreeSet<String> = patch["removeNodes"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|v| v.as_str().unwrap().to_string())
        .collect();
    loop {
        let before = gone.len();
        for n in &nodes {
            if let Some(p) = n["parentId"].as_str() {
                if gone.contains(p) {
                    gone.insert(n["id"].as_str().unwrap().to_string());
                }
            }
        }
        if gone.len() == before {
            break;
        }
    }
    let dropped: BTreeSet<&str> = patch["removeEdges"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|v| v.as_str().unwrap())
        .collect();
    nodes.retain(|n| !gone.contains(n["id"].as_str().unwrap()));
    edges.retain(|e| {
        !dropped.contains(e["id"].as_str().unwrap())
            && !gone.contains(e["source"].as_str().unwrap())
            && e["target"].as_str().is_none_or(|t| !gone.contains(t))
    });
    nodes.extend(patch["nodes"].as_array().into_iter().flatten().cloned());
    edges.extend(
        patch["edges"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|e| !e["target"].is_null())
            .cloned(),
    );
    json!({"nodes": nodes, "edges": edges})
}

fn start(rng: &mut u64, n: usize) -> Value {
    let mut nodes = Vec::new();
    for i in 0..n {
        let mut node = json!({"id": format!("n{i}"), "kind": KINDS[next(rng) as usize % 4], "label": format!("l{i}")});
        if i > 3 && next(rng) % 3 == 0 {
            node["parentId"] = json!(format!("n{}", next(rng) as usize % i));
        }
        nodes.push(node);
    }
    let mut edges = Vec::new();
    for e in 0..n * 2 {
        let a = next(rng) as usize % n;
        // Self-loops and parallel edges happen; some edges end at an id the graph does not have.
        let b = if next(rng) % 25 == 0 {
            json!("ghost")
        } else {
            json!(format!("n{}", next(rng) as usize % n))
        };
        edges.push(
            json!({"id": format!("e{e}"), "kind": "k", "source": format!("n{a}"), "target": b}),
        );
    }
    json!({"nodes": nodes, "edges": edges})
}

fn ids(graph: &Value, part: &str) -> Vec<String> {
    graph[part]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["id"].as_str().unwrap().to_string())
        .collect()
}

/// A random patch for `graph` (mixed operations; `big` makes it touch many nodes).
fn random_patch(graph: &Value, rng: &mut u64, serial: &mut usize, big: bool) -> Value {
    let nodes = ids(graph, "nodes");
    let edges = ids(graph, "edges");
    if nodes.len() < 6 {
        let fresh: Vec<Value> = (0..8)
            .map(|_| {
                *serial += 1;
                json!({"id": format!("x{serial}"), "kind": "fn", "label": "x"})
            })
            .collect();
        return json!({"nodes": fresh});
    }
    let mut patch = json!({});
    let pick = |rng: &mut u64, v: &Vec<String>| v[next(rng) as usize % v.len()].clone();
    let count = |rng: &mut u64| {
        if big {
            40 + next(rng) as usize % 40
        } else {
            1 + next(rng) as usize % 3
        }
    };
    let mut touched: BTreeSet<String> = BTreeSet::new();
    let mut touched_edges: BTreeSet<String> = BTreeSet::new();
    if next(rng) % 3 == 0 && nodes.len() > 8 {
        let mut removed = Vec::new();
        for _ in 0..count(rng) / 2 + 1 {
            let id = pick(rng, &nodes);
            touched.insert(id.clone());
            removed.push(id);
        }
        // Everything below goes, so nothing is named that goes with them.
        patch["removeNodes"] = json!(removed);
        let reference = apply(graph, &patch);
        let left: BTreeSet<String> = ids(&reference, "nodes").into_iter().collect();
        for n in &nodes {
            if !left.contains(n) {
                touched.insert(n.clone());
            }
        }
    }
    if next(rng) % 3 == 0 && edges.len() > 8 {
        let mut removed = Vec::new();
        for _ in 0..count(rng) {
            let id = pick(rng, &edges);
            if touched_edges.insert(id.clone()) {
                removed.push(id);
            }
        }
        patch["removeEdges"] = json!(removed);
    }
    if next(rng) % 2 == 0 {
        let mut changes = Vec::new();
        for _ in 0..count(rng) {
            let id = pick(rng, &nodes);
            if touched.insert(id.clone()) {
                changes.push(json!({"id": id, "kind": KINDS[next(rng) as usize % 4]}));
            }
        }
        patch["changeNodes"] = json!(changes);
    }
    let mut fresh = Vec::new();
    if next(rng) % 2 == 0 {
        for _ in 0..count(rng) {
            *serial += 1;
            let mut node = json!({"id": format!("x{serial}"), "kind": KINDS[next(rng) as usize % 4], "label": "x"});
            let parent = pick(rng, &nodes);
            if !touched.contains(&parent) && next(rng) % 2 == 0 {
                node["parentId"] = json!(parent);
            }
            fresh.push(node);
        }
        patch["nodes"] = json!(fresh);
    }
    let alive: Vec<String> = nodes
        .iter()
        .filter(|n| !touched.contains(*n))
        .cloned()
        .collect();
    let added: Vec<String> = fresh
        .iter()
        .map(|n| n["id"].as_str().unwrap().to_string())
        .collect();
    let pool: Vec<String> = alive.iter().chain(added.iter()).cloned().collect();
    if !pool.is_empty() && next(rng) % 4 != 0 {
        let mut fresh_edges = Vec::new();
        for _ in 0..count(rng) {
            *serial += 1;
            let target = if next(rng) % 10 == 0 {
                Value::Null // omitted at once, as a patch counts it
            } else {
                json!(pick(rng, &pool))
            };
            fresh_edges.push(json!({"id": format!("y{serial}"), "kind": "k", "source": pick(rng, &pool), "target": target}));
        }
        patch["edges"] = json!(fresh_edges);
    }
    if next(rng) % 3 == 0 {
        // New ends for edges that stay (and stay resolved: ends are nodes that stay).
        let stays: Vec<String> = edges
            .iter()
            .filter(|e| !touched_edges.contains(*e))
            .cloned()
            .collect();
        let resolved: Vec<&Value> = graph["edges"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| {
                stays.contains(&e["id"].as_str().unwrap().to_string())
                    && e["target"]
                        .as_str()
                        .is_some_and(|t| nodes.contains(&t.to_string()))
                    && !touched.contains(e["source"].as_str().unwrap())
                    && !touched.contains(e["target"].as_str().unwrap())
            })
            .collect();
        let mut changes = Vec::new();
        let mut seen = BTreeSet::new();
        for _ in 0..count(rng) {
            if resolved.is_empty() || alive.is_empty() {
                break;
            }
            let e = resolved[next(rng) as usize % resolved.len()];
            let id = e["id"].as_str().unwrap().to_string();
            if !seen.insert(id.clone()) {
                continue;
            }
            let mut c = json!({"id": id});
            if next(rng) % 2 == 0 {
                c["source"] = json!(pick(rng, &alive));
            }
            if next(rng) % 2 == 0 {
                c["target"] = json!(pick(rng, &alive));
            }
            changes.push(c);
        }
        patch["changeEdges"] = json!(changes);
    }
    patch
}

fn graph_of(v: &Value) -> Box<Graph> {
    Box::new(serde_json::from_value(v.clone()).unwrap())
}

fn assert_same_reads(index: &ModelIndex, fresh: &ModelIndex, graph: &Graph) {
    let payload = Payload::default();
    let (a, b) = (
        ModelStore::with_index(graph, index, &payload, 0),
        ModelStore::with_index(graph, fresh, &payload, 0),
    );
    assert_eq!(a.label_counts(), b.label_counts());
    for n in 0..a.node_count() as u32 {
        for d in [Direction::Out, Direction::In, Direction::Both] {
            assert_eq!(
                a.edges_of(NodeId(n), d),
                b.edges_of(NodeId(n), d),
                "node {n} {d:?}"
            );
        }
    }
}

#[test]
fn a_carried_index_equals_a_fresh_one_after_every_random_patch() {
    let (mut carried, mut rebuilt, mut compacted, mut overlay) = (0, 0, 0, 0);
    let mut errors = std::collections::BTreeMap::new();
    for seed in 0..40u64 {
        let mut rng = 1000 + seed;
        let mut serial = 0usize;
        let size = [12, 40, 200, 1500][seed as usize % 4];
        let mut json = start(&mut rng, size);
        let mut graph = graph_of(&json);
        let mut index = ModelIndex::new(&graph);
        for step in 0..25 {
            let big = step % 8 == 7;
            let patch = random_patch(&json, &mut rng, &mut serial, big);
            let next_json = apply(&json, &patch);
            let next_graph = graph_of(&next_json);
            let parsed: GraphPatch = serde_json::from_value(patch.clone()).unwrap();
            match index.apply_patch(&graph, &next_graph, &parsed) {
                Ok(Applied::Compacted) => {
                    carried += 1;
                    compacted += 1;
                }
                Ok(Applied::Overlay) => {
                    carried += 1;
                    overlay += 1;
                }
                Err(why) => {
                    rebuilt += 1;
                    *errors.entry(why).or_insert(0) += 1;
                    index = ModelIndex::new(&next_graph);
                }
            }
            let fresh = ModelIndex::new(&next_graph);
            if let Err(e) = index.equivalent(&fresh, &next_graph) {
                panic!("seed {seed} step {step}: {e}\n{patch}");
            }
            assert_same_reads(&index, &fresh, &next_graph);
            json = next_json;
            graph = next_graph;
        }
    }
    println!("carried {carried} (compacted {compacted}, overlay {overlay}), rebuilt {rebuilt}: {errors:?}");
    assert!(
        carried > rebuilt * 3,
        "most patches are carried: {carried} against {rebuilt} {errors:?}"
    );
    assert!(compacted > 0 && overlay > 0);
}

#[test]
fn a_node_that_ends_an_edge_left_out_before_makes_the_index_say_no() {
    let json = json!({"nodes": [{"id": "a", "kind": "k", "label": "a"}],
        "edges": [{"id": "e", "kind": "k", "source": "a", "target": "b"}]});
    let graph = graph_of(&json);
    let mut index = ModelIndex::new(&graph);
    let patch = json!({"nodes": [{"id": "b", "kind": "k", "label": "b"}]});
    let next = graph_of(&apply(&json, &patch));
    let parsed: GraphPatch = serde_json::from_value(patch).unwrap();
    assert!(index.apply_patch(&graph, &next, &parsed).is_err());
}

#[test]
fn an_index_that_does_not_describe_the_old_graph_is_refused() {
    let json = json!({"nodes": [{"id": "a", "kind": "k", "label": "a"}], "edges": []});
    let graph = graph_of(&json);
    let other = graph_of(&json);
    let mut index = ModelIndex::new(&other);
    let patch = json!({"nodes": [{"id": "b", "kind": "k", "label": "b"}]});
    let next = graph_of(&apply(&json, &patch));
    let parsed: GraphPatch = serde_json::from_value(patch).unwrap();
    assert!(index.apply_patch(&graph, &next, &parsed).is_err());
}

#[test]
fn many_small_patches_fold_the_overlay() {
    let mut rng = 7;
    let mut json = start(&mut rng, 600);
    let mut graph = graph_of(&json);
    let mut index = ModelIndex::new(&graph);
    let mut folded = false;
    let mut serial = 0;
    for k in 0..400 {
        serial += 1;
        let patch = json!({"edges": [{"id": format!("z{serial}"), "kind": "k",
            "source": format!("n{}", (k * 7) % 600), "target": format!("n{}", (k * 13 + 5) % 600)}]});
        let next_json = apply(&json, &patch);
        let next = graph_of(&next_json);
        let parsed: GraphPatch = serde_json::from_value(patch).unwrap();
        folded |= index.apply_patch(&graph, &next, &parsed).unwrap() == Applied::Compacted;
        assert!(index.overlay_rows() <= 2 * (600 / 8 + 64 + 1));
        graph = next;
        json = next_json;
    }
    assert!(folded, "more touched rows than the limit fold the overlay");
    index.equivalent(&ModelIndex::new(&graph), &graph).unwrap();
}
