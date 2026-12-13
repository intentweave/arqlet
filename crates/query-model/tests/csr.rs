//! #314: the executor reads the index's CSR rows in place (`GraphStore::edge_row`) instead of copying the
//! edges of each node it meets into a per-run cache. The answers must not change: rows, their order, the error class and the
//! steps counted. Every query runs over seeded random graphs (parallel edges, self-loops, cycles, unresolved edges) and over
//! graphs after random patches (an index carried over each patch, its overlay rows included) three ways: the rows read in
//! place, the same store with the rows hidden (the per-run cache, what the executor did before), and a store with an index
//! built from scratch for the patched graph. The rows are also checked against an oracle computed from the raw graph JSON, and
//! the frontier of a partial graph (open ends) read through `Watching` is the same with either adjacency.
use arqlet_model::{Graph, GraphPatch};
use arqlet_query::demand::Watching;
use arqlet_query::{
    execute_counted, execute_frontier, Direction, EdgeId, EdgeRef, GraphStore, Limits, NodeId,
    Value,
};
use arqlet_query_cypher::lower;
use arqlet_query_model::{Applied, ModelIndex, ModelStore, Payload};
use serde_json::{json, Value as J};
use std::collections::BTreeMap;

/// Forwards what the executor reads of the graph and nothing else (no seek, no rows): the per-run adjacency cache.
struct Cached<'a>(&'a dyn GraphStore);

impl GraphStore for Cached<'_> {
    fn node_count(&self) -> usize {
        self.0.node_count()
    }
    fn node_label(&self, node: NodeId) -> std::borrow::Cow<'_, str> {
        self.0.node_label(node)
    }
    fn node_property(&self, node: NodeId, key: &str) -> Value {
        self.0.node_property(node, key)
    }
    fn edge_count(&self) -> usize {
        self.0.edge_count()
    }
    fn edge_type(&self, edge: EdgeId) -> std::borrow::Cow<'_, str> {
        self.0.edge_type(edge)
    }
    fn edge_property(&self, edge: EdgeId, key: &str) -> Value {
        self.0.edge_property(edge, key)
    }
    fn edges_of(&self, node: NodeId, direction: Direction) -> Vec<EdgeRef> {
        self.0.edges_of(node, direction)
    }
    fn open_end(&self, node: NodeId, direction: Direction) -> bool {
        self.0.open_end(node, direction)
    }
}

/// The same, with the rows of the inner store read in place.
struct InPlace<'a>(&'a dyn GraphStore);

impl GraphStore for InPlace<'_> {
    fn node_count(&self) -> usize {
        self.0.node_count()
    }
    fn node_label(&self, node: NodeId) -> std::borrow::Cow<'_, str> {
        self.0.node_label(node)
    }
    fn node_property(&self, node: NodeId, key: &str) -> Value {
        self.0.node_property(node, key)
    }
    fn edge_count(&self) -> usize {
        self.0.edge_count()
    }
    fn edge_type(&self, edge: EdgeId) -> std::borrow::Cow<'_, str> {
        self.0.edge_type(edge)
    }
    fn edge_property(&self, edge: EdgeId, key: &str) -> Value {
        self.0.edge_property(edge, key)
    }
    fn edges_of(&self, node: NodeId, direction: Direction) -> Vec<EdgeRef> {
        self.0.edges_of(node, direction)
    }
    fn open_end(&self, node: NodeId, direction: Direction) -> bool {
        self.0.open_end(node, direction)
    }
    fn edge_row(&self, node: NodeId, direction: Direction) -> Option<arqlet_query::EdgeRow<'_>> {
        self.0.edge_row(node, direction)
    }
}

fn next(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

const KINDS: [&str; 3] = ["calls", "uses", "owns"];

/// A random graph: self-loops and parallel edges happen, so do edges whose target the graph does not have.
fn random_graph(seed: u64, n: usize, edges: usize) -> J {
    let mut rng = seed;
    let nodes: Vec<J> = (0..n)
        .map(|i| json!({"id": format!("n{i}"), "kind": format!("k{}", i % 3), "label": format!("l{i}")}))
        .collect();
    let edges: Vec<J> = (0..edges)
        .map(|e| {
            let a = next(&mut rng) as usize % n;
            let b = match next(&mut rng) % 12 {
                0 => json!("ghost"),
                1 => json!(format!("n{a}")), // a self-loop
                _ => json!(format!("n{}", next(&mut rng) as usize % n)),
            };
            json!({"id": format!("e{e}"), "kind": KINDS[next(&mut rng) as usize % 3],
                "source": format!("n{a}"), "target": b})
        })
        .collect();
    json!({"nodes": nodes, "edges": edges})
}

fn queries(n: usize) -> Vec<String> {
    let a = n / 3;
    vec![
        "MATCH (a)-[r]->(b) RETURN a.id, r.id, b.id".into(),
        "MATCH (a)<-[r]-(b) RETURN a.id, r.id, b.id".into(),
        "MATCH (a)-[r]-(b) RETURN a.id, r.id, b.id".into(),
        "MATCH (a)-[:calls]->(b)-[:uses]->(c) RETURN a.id, c.id".into(),
        "MATCH (a)-[:owns]-(b)<-[:calls]-(c) RETURN count(*)".into(),
        format!("MATCH (a {{id: 'n{a}'}})-[r*1..3]->(b) RETURN b.id, size(r)"),
        format!("MATCH (a {{id: 'n{a}'}})<-[r*1..3]-(b) RETURN b.id, size(r)"),
        format!("MATCH (a {{id: 'n{a}'}})-[r*1..4]-(b) RETURN b.id, size(r)"),
        format!("MATCH (a {{id: 'n{a}'}})-[:calls*0..3]->(b) RETURN count(DISTINCT b)"),
        format!("MATCH (a {{id: 'n{a}'}})-[*2]->(b) RETURN b.id"),
        format!(
            "MATCH p = shortestPath((a {{id: 'n1'}})-[*]-(b {{id: 'n{}'}})) RETURN length(p)",
            n / 2
        ),
        format!(
            "MATCH p = shortestPath((a {{id: 'n2'}})-[:calls|uses*]->(b {{id: 'n{}'}})) RETURN length(p)",
            n - 1
        ),
        "MATCH (a)-[r]->(a) RETURN a.id, r.id".into(),
        "MATCH (a)-[r1]->(b), (a)-[r2]->(b) WHERE r1.id < r2.id RETURN a.id, r1.id, r2.id".into(),
    ]
}

/// Rows and order, or the class of the error; and the steps counted.
fn outcome(store: &dyn GraphStore, text: &str, limits: Limits) -> (String, u64) {
    let plan = lower(text).unwrap_or_else(|e| panic!("{text}: {e:?}"));
    let (result, steps) = execute_counted(&plan, store, &BTreeMap::new(), limits, false);
    let shown = match result {
        Ok((set, _, _)) => format!("{:?}", set.rows),
        Err(e) => format!("{:?}", e.class),
    };
    (shown, steps)
}

/// Every query, in place against the cache, and against a store over `fresh`; returns how many gave rows.
fn compare(graph: &Graph, index: &ModelIndex, fresh: &ModelIndex, what: &str) -> usize {
    let payload = Payload::default();
    let carried = ModelStore::with_index(graph, index, &payload, 0);
    let rebuilt = ModelStore::with_index(graph, fresh, &payload, 0);
    let hidden = Cached(&carried);
    let rows = InPlace(&carried);
    let rows_fresh = InPlace(&rebuilt);
    // A small step budget as well: a limit error must come at the same step with either adjacency.
    let tight = Limits {
        max_steps: 400,
        ..Limits::default()
    };
    let mut answered = 0;
    for limits in [Limits::default(), tight] {
        for q in queries(carried.node_count().max(6)) {
            let slow = outcome(&hidden, &q, limits);
            let fast = outcome(&rows, &q, limits);
            assert_eq!(fast, slow, "{what}: {q}");
            let again = outcome(&rows_fresh, &q, limits);
            assert_eq!(again, slow, "{what} (fresh index): {q}");
            // The store itself (seeks and rows) answers as the cache does where it takes the same plan.
            if limits.max_steps == Limits::default().max_steps {
                let whole = outcome(&carried, &q, limits);
                assert_eq!(whole.0, slow.0, "{what} (whole store): {q}");
            }
            if slow.0 != "[]" {
                answered += 1;
            }
        }
    }
    answered
}

/// The rows of every node, computed from the raw graph JSON without the index: the store holds the edges whose source and
/// target are nodes, numbered in graph order; a row lists them in ascending number with the node at the far end.
type Rows = Vec<Vec<(u32, u32)>>;

fn oracle(json: &J) -> (Rows, Rows) {
    let ids: Vec<&str> = json["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["id"].as_str().unwrap())
        .collect();
    let at = |id: &str| ids.iter().position(|n| *n == id).map(|p| p as u32);
    let mut out: Rows = vec![Vec::new(); ids.len()];
    let mut incoming: Rows = vec![Vec::new(); ids.len()];
    let mut number = 0u32;
    for e in json["edges"].as_array().unwrap() {
        let ends = (
            e["source"].as_str().and_then(at),
            e["target"].as_str().and_then(at),
        );
        if let (Some(s), Some(t)) = ends {
            out[s as usize].push((number, t));
            incoming[t as usize].push((number, s));
            number += 1;
        }
    }
    (out, incoming)
}

/// `edge_row` of every node and direction is the oracle's rows; `edges_of` lists the same for `Out` and `In`.
fn check_rows(store: &ModelStore<'_, Graph>, json: &J, what: &str) {
    let (out, incoming) = oracle(json);
    assert_eq!(store.node_count(), out.len(), "{what}");
    for n in 0..out.len() {
        for (d, want) in [(Direction::Out, &out[n]), (Direction::In, &incoming[n])] {
            let row = store.edge_row(NodeId(n as u32), d).unwrap();
            let got: Vec<(u32, u32)> = (0..row.len())
                .map(|k| {
                    let e = row.get(k);
                    (e.edge.0, e.other.0)
                })
                .collect();
            assert_eq!(&got, want, "{what}: node {n} {d:?}");
        }
    }
}

#[test]
fn rows_read_in_place_give_the_answers_of_the_per_run_cache() {
    let mut answered = 0;
    for (seed, n, edges) in [(1, 0, 0), (2, 1, 3), (3, 6, 20), (4, 12, 60), (5, 40, 160)] {
        if n == 0 {
            continue; // no node to anchor on; the empty graph is in the other tests
        }
        let json = random_graph(seed, n, edges);
        let graph: Graph = serde_json::from_value(json.clone()).unwrap();
        let index = ModelIndex::new(&graph);
        let payload = Payload::default();
        check_rows(
            &ModelStore::with_index(&graph, &index, &payload, 0),
            &json,
            &format!("seed {seed}"),
        );
        answered += compare(&graph, &index, &index, &format!("seed {seed}"));
    }
    assert!(answered > 80, "only {answered} queries gave rows");
}

/// The reference patch applier of `tests/patch.rs` is a long function; this one makes the patches it needs: edges added
/// (rows get overlay entries), nodes added, edges moved, edges and nodes removed.
fn patches(graph: &J, rng: &mut u64, serial: &mut usize) -> J {
    let nodes: Vec<String> = graph["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["id"].as_str().unwrap().to_string())
        .collect();
    // Removals first (nodes with the edges at them, edges), then everything else picks among what stays.
    let mut gone_nodes: Vec<String> = Vec::new();
    let mut gone_edges: Vec<String> = Vec::new();
    if nodes.len() > 10 {
        for _ in 0..next(rng) % 3 {
            let id = nodes[next(rng) as usize % nodes.len()].clone();
            if !gone_nodes.contains(&id) {
                gone_nodes.push(id);
            }
        }
        let all = graph["edges"].as_array().unwrap();
        for _ in 0..next(rng) % 4 {
            let id = all[next(rng) as usize % all.len()]["id"]
                .as_str()
                .unwrap()
                .to_string();
            if !gone_edges.contains(&id) {
                gone_edges.push(id);
            }
        }
    }
    let nodes: Vec<String> = nodes
        .into_iter()
        .filter(|n| !gone_nodes.contains(n))
        .collect();
    let pick = |rng: &mut u64| nodes[next(rng) as usize % nodes.len()].clone();
    *serial += 1;
    let fresh = format!("x{serial}");
    let mut edges = Vec::new();
    for _ in 0..1 + next(rng) % 4 {
        *serial += 1;
        let s = if next(rng) % 3 == 0 {
            fresh.clone()
        } else {
            pick(rng)
        };
        let t = match next(rng) % 5 {
            0 => s.clone(), // a self-loop
            1 => fresh.clone(),
            _ => pick(rng),
        };
        edges.push(
            json!({"id": format!("y{serial}"), "kind": KINDS[next(rng) as usize % 3],
            "source": s, "target": t}),
        );
    }
    // Edges that stay get a new source, a new target, or both: the far end kept in the rows of the other end changes too.
    let moved: Vec<&J> = graph["edges"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| {
            let end = |k: &str| e[k].as_str().unwrap().to_string();
            e["target"].as_str().is_some_and(|t| t != "ghost")
                && !gone_edges.contains(&end("id"))
                && !gone_nodes.contains(&end("source"))
                && !gone_nodes.contains(&end("target"))
        })
        .collect();
    let mut changes = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for _ in 0..1 + next(rng) % 3 {
        if moved.is_empty() {
            break;
        }
        let e = moved[next(rng) as usize % moved.len()];
        let id = e["id"].as_str().unwrap().to_string();
        if !seen.insert(id.clone()) {
            continue;
        }
        let mut c = json!({"id": id});
        match next(rng) % 3 {
            0 => c["source"] = json!(pick(rng)),
            1 => c["target"] = json!(pick(rng)),
            _ => {
                c["source"] = json!(pick(rng));
                c["target"] = json!(pick(rng));
            }
        }
        changes.push(c);
    }
    json!({"nodes": [{"id": fresh, "kind": "k1", "label": "x"}], "edges": edges, "changeEdges": changes,
        "removeNodes": gone_nodes, "removeEdges": gone_edges})
}

fn applied(graph: &J, patch: &J) -> J {
    let mut nodes = graph["nodes"].as_array().unwrap().clone();
    let mut edges = graph["edges"].as_array().unwrap().clone();
    for c in patch["changeEdges"].as_array().unwrap() {
        let e = edges.iter_mut().find(|e| e["id"] == c["id"]).unwrap();
        for k in ["source", "target"] {
            if let Some(v) = c.get(k) {
                e[k] = v.clone();
            }
        }
    }
    let names = |key: &str| -> Vec<J> { patch[key].as_array().unwrap().clone() };
    let (gone_nodes, gone_edges) = (names("removeNodes"), names("removeEdges"));
    nodes.retain(|n| !gone_nodes.contains(&n["id"]));
    edges.retain(|e| {
        !gone_edges.contains(&e["id"])
            && !gone_nodes.contains(&e["source"])
            && !gone_nodes.contains(&e["target"])
    });
    nodes.extend(patch["nodes"].as_array().unwrap().iter().cloned());
    edges.extend(patch["edges"].as_array().unwrap().iter().cloned());
    json!({"nodes": nodes, "edges": edges})
}

#[test]
fn rows_of_an_index_carried_over_patches_give_the_answers_of_the_per_run_cache() {
    let mut answered = 0;
    let (mut carried, mut compacted, mut overlay) = (0, 0, 0);
    let mut serial = 0;
    for seed in 0..12u64 {
        let mut rng = 500 + seed;
        let n = [8, 20, 60][seed as usize % 3];
        let mut json = random_graph(seed, n, n * 3);
        let mut graph: Box<Graph> = Box::new(serde_json::from_value(json.clone()).unwrap());
        let mut index = ModelIndex::new(&graph);
        for step in 0..6 {
            let patch = patches(&json, &mut rng, &mut serial);
            let next_json = applied(&json, &patch);
            let next: Box<Graph> = Box::new(serde_json::from_value(next_json.clone()).unwrap());
            let parsed: GraphPatch = serde_json::from_value(patch).unwrap();
            match index.apply_patch(&graph, &next, &parsed) {
                Ok(how) => {
                    carried += 1;
                    match how {
                        Applied::Compacted => compacted += 1,
                        Applied::Overlay => overlay += 1,
                    }
                }
                Err(_) => index = ModelIndex::new(&next),
            }
            let fresh = ModelIndex::new(&next);
            let payload = Payload::default();
            for (name, i) in [("carried", &index), ("fresh", &fresh)] {
                check_rows(
                    &ModelStore::with_index(&next, i, &payload, 0),
                    &next_json,
                    &format!("seed {seed} step {step} ({name})"),
                );
            }
            answered += compare(&next, &index, &fresh, &format!("seed {seed} step {step}"));
            json = next_json;
            graph = next;
        }
    }
    assert!(answered > 500, "only {answered} queries gave rows");
    assert!(
        carried > 40,
        "only {carried} of 72 patches were carried over"
    );
    assert!(
        compacted > 0 && overlay > 0,
        "compacted {compacted}, overlay {overlay}: both ways of keeping the rows must be met"
    );
}

#[test]
fn a_self_loop_and_parallel_edges_are_in_the_rows_of_both_directions_once() {
    let json = json!({"nodes": [{"id": "a", "kind": "k", "label": "a"}, {"id": "b", "kind": "k", "label": "b"}],
        "edges": [{"id": "l", "kind": "r", "source": "a", "target": "a"},
                  {"id": "p", "kind": "r", "source": "a", "target": "b"},
                  {"id": "q", "kind": "r", "source": "a", "target": "b"},
                  {"id": "u", "kind": "r", "source": "a", "target": "ghost"}]});
    let graph: Graph = serde_json::from_value(json).unwrap();
    let payload = Payload::default();
    let store = ModelStore::new(&graph, &payload);
    let row = |d| {
        let r = store.edge_row(NodeId(0), d).unwrap();
        (0..r.len()).map(|k| r.get(k)).collect::<Vec<_>>()
    };
    assert_eq!(
        row(Direction::Out),
        store.edges_of(NodeId(0), Direction::Out)
    );
    assert_eq!(row(Direction::In), store.edges_of(NodeId(0), Direction::In));
    assert_eq!(
        row(Direction::Out).len(),
        3,
        "the unresolved edge is not in the store"
    );
    assert_eq!(row(Direction::In).len(), 1);
    assert!(store.edge_row(NodeId(0), Direction::Both).is_none());
}

/// A partial graph: some nodes are open ends (the store holds them as stubs whose edges are not all loaded). The executor
/// records every node it reads through an open end, also one it reads again, so the frontier a host gets must be the same
/// whether the rows are read in place or from the per-run cache, directly and through `Watching`.
#[test]
fn the_frontier_of_open_ends_is_the_same_in_place_and_from_the_cache() {
    let mut nonempty = 0;
    for (seed, n, edges) in [(11, 8, 30), (12, 20, 90), (13, 40, 200)] {
        let json = random_graph(seed, n, edges);
        let graph: Graph = serde_json::from_value(json).unwrap();
        let payload = Payload::default();
        let open: std::collections::BTreeSet<String> =
            (0..n).step_by(3).map(|i| format!("n{i}")).collect();
        let store = ModelStore::new(&graph, &payload).with_open_ends(&open);
        let (cached, in_place) = (Cached(&store), InPlace(&store));
        let known = |_: NodeId, _: &str| true;
        let known_edge = |_: EdgeId, _: &str| true;
        let (watch_cached, watch_in_place) = (
            Watching::new(&cached, &known, &known_edge),
            Watching::new(&in_place, &known, &known_edge),
        );
        for q in queries(n) {
            let plan = lower(&q).unwrap();
            let limits = Limits::default();
            let run = |s: &dyn GraphStore| {
                let (result, steps, frontier) =
                    execute_frontier(&plan, s, &BTreeMap::new(), limits, false);
                let shown = match result {
                    Ok((set, _, _)) => format!("{:?}", set.rows),
                    Err(e) => format!("{:?}", e.class),
                };
                (shown, steps, frontier)
            };
            let want = run(&cached);
            assert_eq!(run(&in_place), want, "seed {seed}: {q}");
            assert_eq!(run(&watch_cached), want, "seed {seed} (Watching): {q}");
            assert_eq!(
                run(&watch_in_place),
                want,
                "seed {seed} (Watching, in place): {q}"
            );
            if !want.2.is_empty() {
                nonempty += 1;
            }
        }
    }
    assert!(nonempty > 20, "only {nonempty} runs read an open end");
}
