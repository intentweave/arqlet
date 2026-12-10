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

/// A payload naming ids that were there, are gone, or come later: ignored counts must agree with a fresh index (a stale id
/// table entry for a removed id would count it as known).
fn universe(size: usize) -> Payload {
    let mut nodes = serde_json::Map::new();
    for i in 0..size {
        nodes.insert(format!("n{i}"), json!({"a": 1}));
    }
    let mut edges = serde_json::Map::new();
    for e in 0..size * 2 {
        edges.insert(format!("e{e}"), json!({"a": 1}));
    }
    for k in 1..400 {
        nodes.insert(format!("x{k}"), json!({"a": 1}));
        edges.insert(format!("y{k}"), json!({"a": 1}));
    }
    nodes.insert("ghost".into(), json!({"a": 1}));
    Payload::from_json(&json!({"nodes": nodes, "edges": edges})).unwrap()
}

fn assert_same_ignored(index: &ModelIndex, fresh: &ModelIndex, graph: &Graph, payload: &Payload) {
    assert_eq!(
        index.ignored_payload(graph, payload),
        fresh.ignored_payload(graph, payload)
    );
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
        let payload = universe([12, 40, 200, 1500][seed as usize % 4]);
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
            assert_same_ignored(&index, &fresh, &next_graph, &payload);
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

/// Runs `patch` through `index` (carried: it must be), and checks it against a fresh one, ignored counts included.
fn step(
    index: &mut ModelIndex,
    json: &mut Value,
    graph: &mut Box<Graph>,
    patch: Value,
    payload: &Payload,
) {
    let next_json = apply(json, &patch);
    let next = graph_of(&next_json);
    let parsed: GraphPatch = serde_json::from_value(patch.clone()).unwrap();
    index
        .apply_patch(graph, &next, &parsed)
        .unwrap_or_else(|e| panic!("{e}: {patch}"));
    let fresh = ModelIndex::new(&next);
    index.equivalent(&fresh, &next).unwrap();
    assert_same_reads(index, &fresh, &next);
    assert_same_ignored(index, &fresh, &next, payload);
    *json = next_json;
    *graph = next;
}

fn payload_of(nodes: &[&str], edges: &[&str]) -> Payload {
    let n: serde_json::Map<String, Value> = nodes
        .iter()
        .map(|i| (i.to_string(), json!({"a": 1})))
        .collect();
    let e: serde_json::Map<String, Value> = edges
        .iter()
        .map(|i| (i.to_string(), json!({"a": 1})))
        .collect();
    Payload::from_json(&json!({"nodes": n, "edges": e})).unwrap()
}

#[test]
fn a_node_and_an_edge_removed_and_added_again_in_one_patch_or_across_patches() {
    let mut json = json!({"nodes": [
        {"id": "a", "kind": "k", "label": "a"}, {"id": "b", "kind": "k", "label": "b", "parentId": "a"},
        {"id": "c", "kind": "m", "label": "c"}, {"id": "d", "kind": "m", "label": "d"}],
        "edges": [{"id": "ab", "kind": "r", "source": "a", "target": "b"},
                  {"id": "cd", "kind": "r", "source": "c", "target": "d"},
                  {"id": "dd", "kind": "r", "source": "d", "target": "d"}]});
    let mut graph = graph_of(&json);
    let mut index = ModelIndex::new(&graph);
    let payload = payload_of(&["a", "b", "c", "d"], &["ab", "cd", "dd"]);
    // One patch: c goes (its edge cd with it) and c and cd come back, with other ends and another kind.
    step(
        &mut index,
        &mut json,
        &mut graph,
        json!({
        "removeNodes": ["c"], "removeEdges": ["dd"],
        "nodes": [{"id": "c", "kind": "k", "label": "again"}],
        "edges": [{"id": "cd", "kind": "r", "source": "d", "target": "c"}, {"id": "dd", "kind": "r", "source": "c", "target": "c"}]}),
        &payload,
    );
    // Across patches: removed, queried (ignored count), added again.
    step(
        &mut index,
        &mut json,
        &mut graph,
        json!({"removeNodes": ["d"]}),
        &payload,
    );
    step(
        &mut index,
        &mut json,
        &mut graph,
        json!({"removeNodes": ["a"]}),
        &payload,
    );
    step(
        &mut index,
        &mut json,
        &mut graph,
        json!({"nodes": [{"id": "d", "kind": "m", "label": "d"}, {"id": "a", "kind": "z", "label": "a"}],
        "edges": [{"id": "ab", "kind": "r", "source": "a", "target": "d"}]}),
        &payload,
    );
    step(
        &mut index,
        &mut json,
        &mut graph,
        json!({"removeEdges": ["ab"]}),
        &payload,
    );
    step(
        &mut index,
        &mut json,
        &mut graph,
        json!({"edges": [{"id": "ab", "kind": "r", "source": "d", "target": "a"}]}),
        &payload,
    );
}

/// 16-byte ASCII ids that all have one `arqlet_model::ids::hash_id` (the hash is unseeded and its steps invertible).
fn colliding_ids(count: usize) -> Vec<String> {
    const K: u64 = 0x9e37_79b9_7f4a_7c15;
    let mut inverse: u64 = 1;
    for _ in 0..6 {
        inverse = inverse.wrapping_mul(2u64.wrapping_sub(K.wrapping_mul(inverse)));
    }
    let target: u64 = 0x0123_4567_89ab_cdef;
    let h0 = 16u64.wrapping_mul(K);
    let mut out = Vec::new();
    let mut c: u64 = 0;
    while out.len() < count {
        c += 1;
        let mut w1 = 0u64;
        for k in 0..8 {
            w1 |= ((c >> (7 * k)) & 0x7f) << (8 * k);
        }
        let h1 = (h0.rotate_left(5) ^ w1).wrapping_mul(K);
        let w2 = target.wrapping_mul(inverse) ^ h1.rotate_left(5);
        if w2.to_le_bytes().iter().all(|b| *b < 0x80) {
            let mut bytes = w1.to_le_bytes().to_vec();
            bytes.extend_from_slice(&w2.to_le_bytes());
            out.push(String::from_utf8(bytes).expect("ascii"));
        }
    }
    out
}

#[test]
fn colliding_ids_go_through_renumbered_and_extended_tables() {
    let ids = colliding_ids(8_000);
    let (node_ids, edge_ids) = (&ids[..4_000], &ids[4_000..]);
    let nodes: Vec<Value> = node_ids
        .iter()
        .map(|i| json!({"id": i, "kind": "k", "label": "n"}))
        .collect();
    let edges: Vec<Value> = (0..4_000)
        .map(|e| json!({"id": edge_ids[e], "kind": "r", "source": node_ids[e], "target": node_ids[(e + 1) % 4_000]}))
        .collect();
    let mut json = json!({"nodes": nodes, "edges": edges});
    let mut graph = graph_of(&json);
    let mut index = ModelIndex::new(&graph);
    assert!(
        !index.is_hashed(),
        "the collisions gave way to sorted lists"
    );
    // Ids that are in the graph, were removed, or are not there at all.
    let all: Vec<&str> = ids.iter().map(String::as_str).collect();
    let payload = payload_of(&all, &all);
    let fresh_ids = colliding_ids(8_004);
    let (new_node, new_edge) = (&fresh_ids[8_000], &fresh_ids[8_001]);
    // extended: an addition only.
    step(
        &mut index,
        &mut json,
        &mut graph,
        json!({"nodes": [{"id": new_node, "kind": "k", "label": "x"}],
        "edges": [{"id": new_edge, "kind": "r", "source": new_node, "target": node_ids[5]}]}),
        &payload,
    );
    // renumbered: removals, then the same ids back, in one patch and across.
    step(
        &mut index,
        &mut json,
        &mut graph,
        json!({"removeNodes": [node_ids[10], node_ids[11]], "removeEdges": [edge_ids[40]],
        "nodes": [{"id": node_ids[10], "kind": "m", "label": "back"}]}),
        &payload,
    );
    step(
        &mut index,
        &mut json,
        &mut graph,
        json!({"removeNodes": [node_ids[10]]}),
        &payload,
    );
    step(
        &mut index,
        &mut json,
        &mut graph,
        json!({"nodes": [{"id": node_ids[10], "kind": "k", "label": "again"}, {"id": node_ids[11], "kind": "k", "label": "again"}],
        "edges": [{"id": edge_ids[40], "kind": "r", "source": node_ids[10], "target": node_ids[11]}],
        "changeNodes": [{"id": node_ids[3], "kind": "m"}]}),
        &payload,
    );
    assert!(!index.is_hashed());
}

/// (#521, d2) The same random patches over the chunked graph of a bounded session (`SourceGraph`; the sizes of 1 500 nodes and
/// 3 000 edges and more cross chunk borders): an index carried over chunks is the flat graph's carried index and a fresh one's, and
/// its reads and ignored counts are theirs.
#[test]
fn a_carried_index_over_chunks_equals_the_flat_graphs_and_a_fresh_one() {
    use arqlet_model::SourceGraph;
    let mut carried = 0;
    for seed in 0..24u64 {
        let mut rng = 5000 + seed;
        let size = [12, 40, 200, 1500, 2600, 3300][seed as usize % 6];
        let payload = universe(size);
        let mut serial = 0usize;
        let mut json = start(&mut rng, size);
        let mut graph = graph_of(&json);
        let mut chunked = Box::new(SourceGraph::from_graph((*graph).clone()));
        let mut flat_index = ModelIndex::new(&graph);
        let mut index = ModelIndex::new(&chunked);
        index.equivalent(&flat_index, &chunked).unwrap();
        for step in 0..12 {
            let patch = random_patch(&json, &mut rng, &mut serial, step % 6 == 5);
            let next_json = apply(&json, &patch);
            let next_graph = graph_of(&next_json);
            let next_chunked = Box::new(SourceGraph::from_graph((*next_graph).clone()));
            let parsed: GraphPatch = serde_json::from_value(patch.clone()).unwrap();
            let flat_result = flat_index.apply_patch(&graph, &next_graph, &parsed);
            let result = index.apply_patch(&chunked, &next_chunked, &parsed);
            // Carried or refused as the flat graph's index is.
            assert_eq!(
                flat_result.is_ok(),
                result.is_ok(),
                "seed {seed} step {step}: {patch}"
            );
            if result.is_ok() {
                carried += 1;
            } else {
                flat_index = ModelIndex::new(&next_graph);
                index = ModelIndex::new(&next_chunked);
            }
            let fresh = ModelIndex::new(&next_chunked);
            index
                .equivalent(&fresh, &next_chunked)
                .unwrap_or_else(|e| panic!("seed {seed} step {step}: {e}\n{patch}"));
            index
                .equivalent(&flat_index, &next_chunked)
                .unwrap_or_else(|e| panic!("seed {seed} step {step} (flat): {e}\n{patch}"));
            // Reads through the store: the chunked store and the flat one answer alike.
            let none = Payload::default();
            let (a, b) = (
                ModelStore::with_index(&next_chunked, &index, &none, 0),
                ModelStore::with_index(&*next_graph, &flat_index, &none, 0),
            );
            assert_eq!(a.label_counts(), b.label_counts());
            for n in (0..a.node_count() as u32).step_by(7) {
                assert_eq!(a.node_id(NodeId(n)), b.node_id(NodeId(n)));
                for d in [Direction::Out, Direction::In, Direction::Both] {
                    assert_eq!(a.edges_of(NodeId(n), d), b.edges_of(NodeId(n), d));
                }
            }
            assert_eq!(
                index.ignored_payload(&next_chunked, &payload),
                flat_index.ignored_payload(&next_graph, &payload)
            );
            json = next_json;
            graph = next_graph;
            chunked = next_chunked;
        }
    }
    assert!(carried > 100, "most patches are carried: {carried}");
}
