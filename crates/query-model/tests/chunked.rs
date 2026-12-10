//! (#521, d2) Queries over the chunked graph of a bounded session (`SourceGraph`) answer as over the flat graph, byte for byte, on
//! random graphs that cross chunk borders (the chunks hold 1 024 entries): scans, label and id seeks, expansions, aggregates,
//! property orders, and the order of the rows.
use arqlet_model::{Graph, SourceGraph};
use arqlet_query::Limits;
use arqlet_query_cypher::run;
use arqlet_query_model::{ModelStore, Payload};
use serde_json::json;
use std::collections::BTreeMap;

fn next(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// `n` nodes of four kinds, `m` edges (a few with a missing end, some parallel, some loops), and a payload for every third node.
fn random(seed: u64, n: usize, m: usize) -> (Graph, Payload) {
    let mut rng = seed;
    let kinds = ["fn", "type", "mod", "const"];
    let nodes: Vec<_> = (0..n)
        .map(|i| {
            let mut node = json!({"id": format!("n{i}"), "kind": kinds[next(&mut rng) as usize % 4],
                "label": format!("node {}", next(&mut rng) % 500)});
            if i > 4 && next(&mut rng) % 3 == 0 {
                node["parentId"] = json!(format!("n{}", next(&mut rng) as usize % i));
            }
            node
        })
        .collect();
    let edges: Vec<_> = (0..m)
        .map(|e| {
            let a = next(&mut rng) as usize % n;
            let b = if e % 41 == 0 {
                a
            } else {
                next(&mut rng) as usize % n
            };
            let mut edge = json!({"id": format!("e{e}"), "kind": if e % 2 == 0 { "calls" } else { "uses" }, "source": format!("n{a}"), "target": format!("n{b}")});
            if e % 97 == 0 {
                edge["target"] = json!(format!("missing{e}"));
            }
            edge
        })
        .collect();
    let graph: Graph = serde_json::from_value(json!({"nodes": nodes, "edges": edges})).unwrap();
    let rows: serde_json::Map<String, serde_json::Value> = (0..n)
        .step_by(3)
        .map(|i| {
            (
                format!("n{i}"),
                json!({"rank": (next(&mut rng) % 50) as i64, "tag": format!("t{}", i % 7)}),
            )
        })
        .collect();
    let payload = Payload::from_json(&json!({"nodes": rows, "edges": {}})).unwrap();
    (graph, payload)
}

#[test]
fn queries_over_chunks_answer_as_over_the_flat_graph() {
    let queries = [
        "MATCH (n) RETURN count(n)",
        "MATCH (n:fn) RETURN n.id ORDER BY n.id LIMIT 50",
        "MATCH (n) WHERE n.id = 'n1500' RETURN n.label, n.kind",
        "MATCH (n:type) RETURN n.id, n.rank ORDER BY n.rank DESC, n.id LIMIT 30",
        "MATCH (n) WHERE n.rank > 40 RETURN count(*)",
        "MATCH (n) WHERE n.tag = 't3' RETURN n.id LIMIT 20",
        "MATCH (a)-[r:calls]->(b) RETURN a.id, b.id, r.id ORDER BY r.id LIMIT 60",
        "MATCH (a:mod)-[r]->(b:const) RETURN count(r), count(DISTINCT a)",
        "MATCH (a {id: 'n7'})-[r*1..2]-(b) RETURN DISTINCT b.id ORDER BY b.id",
        "MATCH (a)-[r]->(a) RETURN a.id ORDER BY a.id",
        "MATCH (n) RETURN n.kind, count(n) ORDER BY n.kind",
        "MATCH (n)-[:uses]->(m) WHERE m.id = 'n2200' RETURN n.id ORDER BY n.id",
        "MATCH (n) RETURN n.id ORDER BY n.label, n.id SKIP 1000 LIMIT 40",
    ];
    for (seed, (n, m)) in [(2600, 5200), (1025, 2049), (1024, 1024), (3300, 3000)]
        .into_iter()
        .enumerate()
    {
        let (graph, payload) = random(seed as u64 + 1, n, m);
        let chunked = SourceGraph::from_graph(graph.clone());
        assert!(chunked.nodes().chunk_count() >= (n / 1024).max(1));
        let (flat_store, chunked_store) = (
            ModelStore::new(&graph, &payload),
            ModelStore::new(&chunked, &payload),
        );
        for query in queries {
            let a = run(query, &flat_store, &BTreeMap::new(), Limits::default());
            let b = run(query, &chunked_store, &BTreeMap::new(), Limits::default());
            assert!(a.is_ok(), "{query}: {a:?}");
            assert_eq!(format!("{a:?}"), format!("{b:?}"), "n {n}: {query}");
        }
    }
}
