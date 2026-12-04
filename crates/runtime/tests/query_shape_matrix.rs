//! #411: the shape matrix of the query layer. Every supported shape of a traversal (direction, depth, `min`, what is returned)
//! and a list of non-traversal shapes (seeks, counts, order, aggregation, filters, `EXISTS`, `UNION`, …) over synthetic graphs
//! of four shapes (tree, sparse random, dense hub, long chain) at a few sizes, through the operation `query` of a resident
//! session. One line of JSON per cell: the plan (the text of `explain`), the steps of the run (deterministic, the primary
//! measure), the number of rows, the time (indicative only: the machine is shared and the time includes the JSON of the
//! answer), the error if the query stopped, and `truncated`.
//!
//! Ignored by default. Run it as
//!
//! `QM_OUT=/tmp/matrix.jsonl QM_SIZES=10000,200000 cargo test -j 2 --profile fast -p arqlet-runtime --features query --test all query_shape_matrix -- --ignored --nocapture`
//!
//! Environment: `QM_SIZES` (nodes, default `10000,200000`), `QM_SHAPES` (default `tree,sparse,hub,chain`), `QM_BLOCK` (`A`: the
//! traversals, `B`: the others, `C`: shortest paths and path variables (#427), default all), `QM_MAX_STEPS` (default: the engine's
//! 20 000 000), `QM_OUT` (the file; default the standard output only). `benchmarks/query_shape_matrix_summary.py` turns the file into the table of the results.
//!
//! The graphs are generated from a seed with integer arithmetic only (splitmix64), so every run builds the same graphs. Nodes
//! `n0…`, kinds `k0…k3` by `i % 4`, edge kinds `calls` and `uses`; every node has the payload keys `score` (0..9) and `tag`
//! (`t0…t3`), every edge `w` (0..3). The start node of an anchored query is `n0` (the root of the tree, the head of the
//! chain, hub 0, a node of the random graph), and for the incoming direction the last node (the deepest leaf, the tail of the
//! chain; the hubs are dense in both directions, so there it is `n0` for all), so that every direction has something to walk.
#![cfg(feature = "query")]
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};
use std::io::Write;
use std::time::Instant;

const SEED: u64 = 411;

fn next(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// The edges `(source, target)` of a shape over `n` nodes.
fn edges_of(shape: &str, n: usize) -> Vec<(usize, usize)> {
    let mut rng = SEED;
    let mut edges = Vec::new();
    match shape {
        // A tree of branching 3, from the parent to the child.
        "tree" => {
            for i in 1..n {
                edges.push(((i - 1) / 3, i));
            }
        }
        // Two random edges per node.
        "sparse" => {
            for _ in 0..n * 2 {
                edges.push((next(&mut rng) as usize % n, next(&mut rng) as usize % n));
            }
        }
        // Eight hubs: every other node points to one of them (and back from it) and to a random node; the hubs form a ring.
        "hub" => {
            for h in 0..8 {
                edges.push((h, (h + 1) % 8));
            }
            for i in 8..n {
                edges.push((i, i % 8));
                edges.push((i % 8, i));
                edges.push((i, next(&mut rng) as usize % n));
            }
        }
        // One chain through every node.
        "chain" => {
            for i in 0..n - 1 {
                edges.push((i, i + 1));
            }
        }
        other => panic!("unknown shape {other}"),
    }
    edges
}

fn graph(shape: &str, n: usize) -> (Value, Vec<(usize, usize)>) {
    let nodes: Vec<Value> = (0..n)
        .map(|i| json!({"id": format!("n{i}"), "kind": format!("k{}", i % 4), "label": format!("node {i}")}))
        .collect();
    let list = edges_of(shape, n);
    let edges: Vec<Value> = list
        .iter()
        .enumerate()
        .map(|(e, (a, b))| {
            json!({"id": format!("e{e}"), "kind": if e % 3 == 0 {"uses"} else {"calls"},
                "source": format!("n{a}"), "target": format!("n{b}")})
        })
        .collect();
    (json!({"nodes": nodes, "edges": edges}), list)
}

struct Cell {
    block: &'static str,
    shape_name: String,
    query: String,
    start: &'static str,
}

/// Block A: a traversal from the start node, in every direction and depth, returning every kind of thing.
fn traversals() -> Vec<Cell> {
    let dirs = [("out", "-", "->"), ("in", "<-", "-"), ("both", "-", "-")];
    let depths: [(&str, &str); 7] = [
        ("1 hop", ""),
        ("*1..3", "*1..3"),
        ("*1..6", "*1..6"),
        ("*", "*"),
        ("*2..3", "*2..3"),
        ("*2..6", "*2..6"),
        ("*0..3", "*0..3"),
    ];
    let returns: [(&str, &str); 10] = [
        ("count(DISTINCT b)", "RETURN count(DISTINCT b) AS c"),
        (
            "DISTINCT id ORDER BY",
            "RETURN DISTINCT id(b) AS i ORDER BY i",
        ),
        ("DISTINCT id", "RETURN DISTINCT id(b) AS i"),
        (
            "DISTINCT id ORDER BY LIMIT 10",
            "RETURN DISTINCT id(b) AS i ORDER BY i LIMIT 10",
        ),
        ("count(b)", "RETURN count(b) AS c"),
        ("b.id LIMIT 10", "RETURN b.id AS i LIMIT 10"),
        ("DISTINCT b.score", "RETURN DISTINCT b.score AS s"),
        (
            "edge ids of the reach set",
            "UNWIND r AS e RETURN DISTINCT id(e) AS i",
        ),
        ("path list LIMIT 3", "RETURN r LIMIT 3"),
        (
            "count by kind",
            "RETURN b.kind AS k, count(DISTINCT b) AS c",
        ),
    ];
    let mut cells = Vec::new();
    for (dir, left, right) in dirs {
        for (depth_name, depth) in depths {
            for (ret_name, ret) in returns {
                // `UNWIND r` and `RETURN r` need the list of edges: for one hop `r` is a single edge, so they stay out.
                if depth.is_empty()
                    && (ret_name.starts_with("edge ids") || ret_name.starts_with("path list"))
                {
                    continue;
                }
                let query = format!("MATCH (a {{id: $x}}){left}[r{depth}]{right}(b) {ret}");
                cells.push(Cell {
                    block: "A",
                    shape_name: format!("{dir} {depth_name} {ret_name}"),
                    query,
                    start: if dir == "in" { "tail" } else { "head" },
                });
            }
        }
    }
    cells
}

/// Block B: the other shapes.
fn others() -> Vec<Cell> {
    let list: [(&str, &str); 39] = [
        ("count all", "MATCH (n) RETURN count(*)"),
        ("count by kind", "MATCH (n) RETURN n.kind AS k, count(*) AS c"),
        ("count label", "MATCH (n:k1) RETURN count(*)"),
        ("range seek", "MATCH (n) WHERE n.score > 7 RETURN count(*)"),
        ("equality seek (WHERE)", "MATCH (n) WHERE n.score = 3 RETURN count(*)"),
        ("equality seek (props)", "MATCH (n {score: 3}) RETURN count(n)"),
        ("STARTS WITH seek", "MATCH (n) WHERE n.tag STARTS WITH 't1' RETURN count(*)"),
        ("IN seek", "MATCH (n) WHERE n.score IN [1, 2] RETURN count(*)"),
        ("id seek", "MATCH (n {id: $x}) RETURN n.id"),
        ("id IN seek", "MATCH (n) WHERE id(n) IN [$x, 'n1', 'n2'] RETURN n.id"),
        ("ordered page", "MATCH (n) RETURN n.id ORDER BY n.score DESC LIMIT 10"),
        ("top-k heap (two keys)", "MATCH (n) RETURN n.id ORDER BY n.score, n.tag LIMIT 10"),
        ("full sort", "MATCH (n) RETURN n.id ORDER BY n.tag"),
        ("limit without order", "MATCH (n) RETURN n.id LIMIT 10"),
        ("DISTINCT property", "MATCH (n) RETURN DISTINCT n.tag"),
        (
            "numeric aggregates",
            "MATCH (n) RETURN sum(n.score) AS s, avg(n.score) AS a, min(n.score) AS lo, max(n.score) AS hi",
        ),
        ("count DISTINCT property", "MATCH (n) RETURN count(DISTINCT n.score)"),
        ("one hop, ids", "MATCH (a {id: $x})-[r]->(b) RETURN b.id"),
        ("one hop both, count DISTINCT", "MATCH (a {id: $x})-[r]-(b) RETURN count(DISTINCT b)"),
        ("edge type filter", "MATCH (a {id: $x})-[r:calls]->(b) RETURN count(b)"),
        ("edge property filter", "MATCH (a {id: $x})-[r {w: 1}]->(b) RETURN count(b)"),
        ("two fixed hops", "MATCH (a {id: $x})-[]->(b)-[]->(c) RETURN count(DISTINCT c)"),
        ("join of two labels", "MATCH (a:k0)-[r]->(b:k1) RETURN count(*)"),
        ("join with node filter", "MATCH (a:k0)-[r]->(b) WHERE b.score > 8 RETURN count(*)"),
        ("EXISTS one hop", "MATCH (a:k0) WHERE EXISTS { (a)-[]->(:k1) } RETURN count(*)"),
        (
            "EXISTS variable length",
            "MATCH (a:k0) WHERE EXISTS { (a)-[*1..3]->(:k1 {score: 9}) } RETURN count(*)",
        ),
        (
            "OPTIONAL MATCH",
            "MATCH (a {id: $x}) OPTIONAL MATCH (a)-[]->(b) RETURN a.id AS i, count(b) AS c",
        ),
        (
            "node filter in traversal",
            "MATCH (a {id: $x})-[*1..3]->(b) WHERE b.score > 5 RETURN count(DISTINCT b)",
        ),
        (
            "label filter in traversal",
            "MATCH (a {id: $x})-[*1..3]->(b:k1) RETURN count(DISTINCT b)",
        ),
        (
            "edge type filter in traversal",
            "MATCH (a {id: $x})-[:calls*1..4]->(b) RETURN count(DISTINCT b)",
        ),
        (
            "edge property filter in traversal",
            "MATCH (a {id: $x})-[r*1..4 {w: 1}]->(b) RETURN count(DISTINCT b)",
        ),
        (
            "UNION",
            "MATCH (n {id: $x}) RETURN n.id AS i UNION MATCH (n {id: 'n1'}) RETURN n.id AS i",
        ),
        ("two anchors", "MATCH (a {id: $x}) MATCH (b {id: 'n1'}) RETURN a.id, b.id"),
        (
            "filter then sort limit",
            "MATCH (n) WHERE n.score > 7 RETURN n.id ORDER BY n.id LIMIT 5",
        ),
        ("count all edges", "MATCH ()-[r]->() RETURN count(*)"),
        ("count DISTINCT targets", "MATCH (a)-[r]->(b) RETURN count(DISTINCT b)"),
        (
            "targets sorted LIMIT",
            "MATCH (a)-[r]->(b) RETURN b.id AS i ORDER BY i LIMIT 10",
        ),
        (
            "group by kind over edges",
            "MATCH (a)-[r]->(b) RETURN a.kind AS k, count(*) AS c",
        ),
        (
            "SKIP LIMIT",
            "MATCH (n:k2) RETURN n.id AS i ORDER BY i SKIP 5 LIMIT 5",
        ),
    ];
    list.iter()
        .map(|(name, query)| Cell {
            block: "B",
            shape_name: (*name).to_string(),
            query: (*query).to_string(),
            start: "head",
        })
        .collect()
}

/// Block C (#427): `shortestPath`, `allShortestPaths` and path variables. Both ends are fixed (`$x` and `$y`: the head and the
/// tail of the graph, swapped for the incoming direction), so every cell has a path to find where the graph has one.
fn paths() -> Vec<Cell> {
    let dirs = [("out", "-", "->"), ("in", "<-", "-"), ("both", "-", "-")];
    let selectors = [
        ("shortestPath", "shortestPath"),
        ("allShortestPaths", "allShortestPaths"),
    ];
    let ranges = [("*", "*"), ("*..6", "*..6"), (":calls*", ":calls*")];
    let returns = [
        ("length", "RETURN length(p) AS l"),
        ("count", "RETURN count(p) AS c"),
        ("nodes", "RETURN size(nodes(p)) AS n"),
        ("p", "RETURN p"),
    ];
    let mut cells = Vec::new();
    for (dir, left, right) in dirs {
        for (sel_name, sel) in selectors {
            for (range_name, range) in ranges {
                for (ret_name, ret) in returns {
                    let (types, depth) = match range.strip_prefix(':') {
                        Some(t) => (format!(":{}", t.trim_end_matches('*')), "*".to_string()),
                        None => (String::new(), range.to_string()),
                    };
                    cells.push(Cell {
                        block: "C",
                        shape_name: format!("{dir} {sel_name} {range_name} {ret_name}"),
                        query: format!(
                            "MATCH p = {sel}((a {{id: $x}}){left}[{types}{depth}]{right}(b {{id: $y}})) {ret}"
                        ),
                        start: if dir == "in" { "tail" } else { "head" },
                    });
                }
            }
        }
    }
    // The path variable of a variable-length pattern, the end not fixed.
    for (name, query) in [
        (
            "path variable *1..3 count",
            "MATCH p = (a {id: $x})-[*1..3]->(b) RETURN count(p) AS c",
        ),
        (
            "path variable *1..3 length LIMIT",
            "MATCH p = (a {id: $x})-[*1..3]->(b) RETURN length(p) AS l LIMIT 10",
        ),
        (
            "path variable *1..3 count DISTINCT",
            "MATCH p = (a {id: $x})-[*1..3]->(b) RETURN count(DISTINCT p) AS c",
        ),
        (
            "path variable one hop",
            "MATCH p = (a {id: $x})-[]->(b) RETURN length(p) AS l",
        ),
        (
            "shortestPath to a label (end scanned)",
            "MATCH p = shortestPath((a {id: $x})-[*..4]->(b:k1)) RETURN count(p) AS c",
        ),
        (
            "the same by reach (fast spelling)",
            "MATCH (a {id: $x})-[*1..4]->(b:k1) RETURN count(DISTINCT b) AS c",
        ),
    ] {
        cells.push(Cell {
            block: "C",
            shape_name: name.to_string(),
            query: query.to_string(),
            start: "head",
        });
    }
    cells
}

fn stopped_after(error: &str) -> Option<u64> {
    let at = error.find("stopped after ")? + "stopped after ".len();
    error[at..].split(' ').next()?.parse().ok()
}

#[test]
#[ignore]
fn query_shape_matrix() {
    let env = |key: &str, default: &str| std::env::var(key).unwrap_or_else(|_| default.to_string());
    let sizes: Vec<usize> = env("QM_SIZES", "10000,200000")
        .split(',')
        .map(|s| s.trim().parse().unwrap())
        .collect();
    let shapes = env("QM_SHAPES", "tree,sparse,hub,chain");
    let block = env("QM_BLOCK", "ABC");
    let max_steps: Option<u64> = std::env::var("QM_MAX_STEPS")
        .ok()
        .map(|s| s.parse().unwrap());
    let mut out = std::env::var("QM_OUT")
        .ok()
        .map(|path| std::fs::File::create(path).unwrap());
    let mut cells = Vec::new();
    if block.contains('A') {
        cells.extend(traversals());
    }
    if block.contains('B') {
        cells.extend(others());
    }
    if block.contains('C') {
        cells.extend(paths());
    }
    for n in sizes {
        for shape in shapes.split(',') {
            let (g, list) = graph(shape, n);
            let mut s = EngineSession::new();
            let a = s.run_value(&json!({"op": "import", "graph": g, "limit": 1000,
                "options": {"levelOfDetail": {"depth": 0}}, "scene": false}));
            assert_eq!(a["ok"], true, "{a}");
            let mut rng = SEED + 1;
            for chunk in (0..n).collect::<Vec<_>>().chunks(10_000) {
                let nodes: serde_json::Map<String, Value> = chunk
                    .iter()
                    .map(|&i| {
                        (
                            format!("n{i}"),
                            json!({"score": (next(&mut rng) % 10) as i64, "tag": format!("t{}", next(&mut rng) % 4)}),
                        )
                    })
                    .collect();
                let a =
                    s.run_value(&json!({"op": "payload", "set": {"nodes": nodes}, "scene": false}));
                assert_eq!(a["ok"], true, "{a}");
            }
            for chunk in (0..list.len()).collect::<Vec<_>>().chunks(10_000) {
                let edges: serde_json::Map<String, Value> = chunk
                    .iter()
                    .map(|&e| (format!("e{e}"), json!({"w": (next(&mut rng) % 4) as i64})))
                    .collect();
                let a =
                    s.run_value(&json!({"op": "payload", "set": {"edges": edges}, "scene": false}));
                assert_eq!(a["ok"], true, "{a}");
            }
            // Warm up the property indexes (built on first use), so that no cell pays for them.
            for q in [
                "MATCH (n) WHERE n.score = 1 RETURN count(*)",
                "MATCH (n) WHERE n.tag = 't1' RETURN count(*)",
                "MATCH (n) RETURN n.id ORDER BY n.score LIMIT 1",
                "MATCH (a)-[r {w: 1}]->(b) RETURN count(*) LIMIT 1",
            ] {
                s.run_value(&json!({"op": "query", "query": q}));
            }
            for cell in &cells {
                let start = match cell.start {
                    // The hubs are dense in both directions, so `n0` is the start for every direction there.
                    "tail" if shape != "hub" => format!("n{}", n - 1),
                    _ => "n0".to_string(),
                };
                // The other end of a path: the head when the start is the tail, else the tail.
                let end = if start == "n0" {
                    format!("n{}", n - 1)
                } else {
                    "n0".to_string()
                };
                let mut request =
                    json!({"op": "query", "query": cell.query, "params": {"x": start, "y": end}});
                if let Some(m) = max_steps {
                    request["maxSteps"] = json!(m);
                }
                let mut explained = request.clone();
                explained["explain"] = json!(true);
                let plan = s.run_value(&explained);
                let mut ran = request.clone();
                ran["plan"] = json!(true);
                let t = Instant::now();
                let answer = s.run_value(&ran);
                let ms = t.elapsed().as_secs_f64() * 1e3;
                let error = answer["error"].as_str().map(str::to_string);
                let steps = answer["steps"]
                    .as_u64()
                    .or_else(|| error.as_deref().and_then(stopped_after));
                let line = json!({
                    "block": cell.block,
                    "graph": shape,
                    "nodes": n,
                    "edges": list.len(),
                    "shape": cell.shape_name,
                    "query": cell.query,
                    "start": start,
                    "plan": plan["plan"],
                    "steps": steps,
                    "rows": answer["rowCount"],
                    "ms": (ms * 10.0).round() / 10.0,
                    "error": error,
                });
                let text = line.to_string();
                if let Some(f) = out.as_mut() {
                    writeln!(f, "{text}").unwrap();
                }
                println!(
                    "{shape} {n} | {} | steps {:?} rows {} | {ms:.1} ms | {}",
                    cell.shape_name,
                    steps,
                    answer["rowCount"],
                    answer["error"].as_str().unwrap_or("")
                );
            }
        }
    }
}
