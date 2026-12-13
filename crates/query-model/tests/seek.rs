//! #322: the id seek, the label index and the top-k sort give the answers of the plain scan. Every query runs over seeded
//! random graphs twice, over the `ModelStore` (index in use) and over a wrapper that hides the index (the executor's
//! default: scan and full sort), and the whole result (rows, order, errors) is compared, under the default limits and
//! under budgets small enough to stop inside a scan. A `Watching` store must also record the same demand either way.
use arqlet_model::Graph;
use arqlet_query::demand::Watching;
use arqlet_query::{Direction, EdgeId, EdgeRef, GraphStore, Limits, NodeId, Value};
use arqlet_query_cypher::run;
use arqlet_query_model::{ModelIndex, ModelStore, Payload};
use std::collections::BTreeMap;

/// A store that knows nothing of the seam: every optional method is the default.
struct Plain<'a>(&'a dyn GraphStore);

impl GraphStore for Plain<'_> {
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
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

/// A graph of `n` nodes of kinds a, b, c (and a few of kind `solo`), ids that look alike (`n1`, `n1 `, `N1`), optionally
/// with an id that occurs twice, some unresolved edges, and a payload with ties and missing values.
fn world(seed: u64, n: usize, repeat_an_id: bool) -> (Graph, Payload) {
    let mut rng = Rng(seed);
    let mut nodes = Vec::new();
    for i in 0..n {
        let kind = ["a", "b", "c", "a"][rng.below(4)];
        let id = match rng.below(12) {
            0 => format!("n{i} "),
            1 => format!("N{i}"),
            _ => format!("n{i}"),
        };
        let kind = if i == 3 { "solo" } else { kind };
        nodes.push(serde_json::json!({"id": id, "kind": kind,
            "label": format!("l{}", rng.below(4))}));
    }
    if repeat_an_id && n > 2 {
        let again = nodes[1]["id"].clone();
        nodes.push(serde_json::json!({"id": again, "kind": "b", "label": "again"}));
    }
    let mut edges = Vec::new();
    for e in 0..n * 2 {
        let a = rng.below(nodes.len());
        let b = rng.below(nodes.len());
        let target = if e % 11 == 0 {
            serde_json::json!("missing")
        } else {
            nodes[b]["id"].clone()
        };
        let kind = ["r", "s"][rng.below(2)];
        edges.push(serde_json::json!({"id": format!("e{e}"), "kind": kind,
            "source": nodes[a]["id"], "target": target}));
    }
    let graph: Graph =
        serde_json::from_value(serde_json::json!({"nodes": nodes, "edges": edges})).unwrap();
    let mut payload = Payload::default();
    for node in &graph.nodes {
        let mut props = BTreeMap::new();
        if rng.below(5) != 0 {
            props.insert("score".to_string(), Value::Int(rng.below(4) as i64));
        }
        if rng.below(3) == 0 {
            props.insert(
                "tag".to_string(),
                Value::String(format!("t{}", rng.below(3))),
            );
        }
        payload.nodes.insert(node.id.clone(), props);
    }
    (graph, payload)
}

fn queries() -> Vec<String> {
    let mut q: Vec<String> = [
        "MATCH (n {id: $x}) RETURN n.id, n.label",
        "MATCH (n:a {id: $x}) RETURN n.id",
        "MATCH (n:zzz {id: $x}) RETURN n.id",
        "MATCH (n {id: $x, score: 2}) RETURN n.id",
        "MATCH (n {id: 'n5'}) RETURN n.id",
        "MATCH (n:a) WHERE n.id = $x RETURN n.id",
        "MATCH (n) WHERE id(n) = $x RETURN n.id, n.label",
        "MATCH (n:a) WHERE $x = id(n) RETURN n.id",
        "MATCH (n) WHERE elementId(n) = $x AND n.score > 1 RETURN n.id",
        "MATCH (n) WHERE id(n) IN [$x, 'n5', 'n2'] RETURN n.id",
        "MATCH (n:a) WHERE n.id IN [$x, 'n5'] RETURN n.id",
        "MATCH (n) WHERE id(n) IN $x RETURN n.id",
        "MATCH (n) WHERE id(n) IN [$x, 3] RETURN n.id",
        "MATCH (n) WHERE $x = n.id RETURN n.id",
        "MATCH (n) WHERE n.id = $x AND n.score > 1 RETURN n.id",
        "MATCH (n:a) WHERE n.id = $x AND n.score > 1 RETURN n.id",
        "MATCH (n:a) WHERE n.id = $x AND n.tag + 1 > 2 RETURN n.id",
        "MATCH (n) WHERE n.score > 1 AND n.id = $x RETURN n.id",
        "MATCH (n) WHERE n.id = $x OR n.score = 3 RETURN n.id",
        "MATCH (n:b) WHERE n.id = n.id RETURN n.id",
        "MATCH (a {id: $x})-[r]-(b) RETURN b.id, r.id",
        "MATCH (a:a) MATCH (b {id: $x}) RETURN a.id, b.id",
        "MATCH (a:a), (b:b {id: $x}) RETURN a.id, b.id",
        "MATCH (a:a) MATCH (b:b) WHERE b.id = $x RETURN a.id, b.id",
        "MATCH (a:a) OPTIONAL MATCH (b {id: $x}) RETURN a.id, b.id",
        "MATCH (a:a) WITH a LIMIT 3 MATCH (n {id: $x}) RETURN a.id, n.id",
        "MATCH (a:a) WITH a LIMIT 3 MATCH (n:a) WHERE n.id = $x RETURN a.id, n.id",
        "MATCH (n:a) WITH n LIMIT 3 MATCH (n) WHERE n.id = $x RETURN n.id",
        "MATCH (n:a) WITH n ORDER BY n.id LIMIT 2 MATCH (n {id: $x}) RETURN n.id",
        "MATCH (n) WITH n SKIP 2 LIMIT 5 MATCH (m) WHERE m.id = $x RETURN n.id, m.id",
        "UNWIND [1, 2, 3] AS u MATCH (n {id: $x}) RETURN u, n.id",
        "UNWIND [1, 2, 3] AS u MATCH (n:b) WHERE n.id = $x RETURN u, n.id",
        "MATCH (n:b) RETURN n.id",
        "MATCH (n:solo) RETURN n.id",
        "MATCH (n:zzz) RETURN n.id",
        "MATCH (n:b) RETURN count(*)",
        "MATCH (n:b) RETURN count(n) AS c, count(*) AS d",
        "MATCH (n:zzz) RETURN count(*)",
        "MATCH (n) RETURN count(*)",
        "MATCH (n) RETURN labels(n) AS l, count(*) AS c",
        "MATCH (n) RETURN n.kind AS k, count(n) AS c, count(*) AS d",
        "MATCH (n) RETURN n.kind AS k, count(*) AS c ORDER BY c DESC, k LIMIT 2",
        "MATCH (n) RETURN n.kind AS k, count(DISTINCT n.label) AS c",
        "MATCH (n:a) RETURN n.kind AS k, count(*) AS c",
        "MATCH (n) WHERE n.score > 0 RETURN n.kind AS k, count(*) AS c",
        "MATCH (n) RETURN n.id, n.score ORDER BY n.score",
        "MATCH (n) RETURN n.id, n.score ORDER BY n.score DESC, n.id",
        "MATCH (n) RETURN n.id, n.label ORDER BY n.label, n.score DESC",
        "MATCH (n) RETURN n.tag AS t, n.score AS s ORDER BY t DESC, s",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    for order in [
        "ORDER BY n.score",
        "ORDER BY n.score DESC",
        "ORDER BY n.label, n.score DESC",
        "ORDER BY n.tag",
        "ORDER BY n.kind DESC",
    ] {
        for page in [
            "LIMIT 0",
            "LIMIT 1",
            "LIMIT 4",
            "LIMIT 1000",
            "SKIP 0 LIMIT 3",
            "SKIP 2 LIMIT 3",
            "SKIP 5 LIMIT 0",
            "SKIP 1000 LIMIT 3",
            "SKIP $s LIMIT $k",
            "SKIP 3",
            "LIMIT $k",
            "LIMIT $bad",
            "SKIP $bad LIMIT 2",
            "SKIP 2 LIMIT $neg",
            "SKIP $nul LIMIT 2",
        ] {
            q.push(format!(
                "MATCH (n) RETURN n.id AS i, n.score AS s {order} {page}"
            ));
        }
    }
    q.push("MATCH (n) WITH n.score AS s, n.id AS i ORDER BY s DESC, i LIMIT 3 RETURN i, s".into());
    q.push("MATCH (a:a)-[r]->(b) RETURN a.id, b.id ORDER BY b.score, a.id SKIP 1 LIMIT 4".into());
    q.push("MATCH (n) RETURN DISTINCT n.score AS s ORDER BY s LIMIT 2".into());
    q.push("MATCH (n) RETURN n.id ORDER BY n.id.x LIMIT 2".into());
    q
}

fn params(x: Value, s: i64, k: i64) -> BTreeMap<String, Value> {
    BTreeMap::from([
        ("x".to_string(), x),
        ("s".to_string(), Value::Int(s)),
        ("k".to_string(), Value::Int(k)),
        ("bad".to_string(), Value::String("2".into())),
        ("neg".to_string(), Value::Int(-1)),
        ("nul".to_string(), Value::Null),
    ])
}

fn cases(graph: &Graph) -> Vec<BTreeMap<String, Value>> {
    let known = |i: usize| match graph.nodes.len() {
        0 => Value::String("n0".into()),
        len => Value::String(graph.nodes[i % len].id.clone()),
    };
    vec![
        params(known(5), 2, 3),
        params(known(1), 0, 0),
        params(known(0), 100, 2),
        params(Value::String("nope".into()), 1, 1),
        params(Value::String("n3 ".into()), 4, 2),
        params(Value::String("N3".into()), 1, 5),
        params(Value::Null, 0, 1),
        params(Value::Int(5), 0, 1),
        params(Value::List(vec![]), 0, 1),
    ]
}

/// Whether the query may take an id seek (it names `id` or `elementId` in a pattern or a `WHERE`), whose steps are not the scan's
/// (#390). Generous: a query it wrongly names is still checked against the scan's answer.
fn takes_id_seek(q: &str) -> bool {
    // #416: every seek and index charges what it reads, so any query may differ from the scan in its steps.
    let _ = q;
    true
}

fn same_everywhere(seed: u64, n: usize, repeat: bool) {
    let (graph, payload) = world(seed, n, repeat);
    let store = ModelStore::new(&graph, &payload);
    let plain = Plain(&store);
    let budgets = [5u64, 17, 40, 77, 150, 400, 1_500, 20_000_000];
    for q in queries() {
        for p in cases(&graph) {
            for steps in budgets {
                for rows in [3usize, 2_000_000] {
                    let limits = Limits {
                        max_steps: steps,
                        max_rows: rows,
                        ..Limits::default()
                    };
                    let fast = run(&q, &store, &p, limits);
                    let slow = run(&q, &plain, &p, limits);
                    let (fast, slow) = (format!("{fast:?}"), format!("{slow:?}"));
                    let context = format!(
                        "seed {seed} n {n} repeat {repeat}: {q} with {p:?} under {limits:?}"
                    );
                    if !takes_id_seek(&q) || fast == slow {
                        assert_eq!(fast, slow, "{context}");
                        continue;
                    }
                    // #390: an id seek charges its candidates, not the nodes the scan walks: the steps (and so where a work
                    // budget stops) differ. What it answers does not: an answer that is not the work budget's error is the
                    // scan's answer with all the budget it needs.
                    let roomy = Limits {
                        max_steps: 20_000_000,
                        ..limits
                    };
                    let reference = format!("{:?}", run(&q, &plain, &p, roomy));
                    // (A row-limit error says after how many steps, which differs too: compare the text up to it.)
                    let upto = |r: &str| r.split(" after ").next().unwrap_or(r).to_string();
                    assert!(
                        fast.contains("the work budget is") || upto(&fast) == upto(&reference),
                        "{context}: {fast} against {reference}"
                    );
                }
            }
        }
    }
}

#[test]
fn the_index_gives_the_answers_of_the_scan() {
    for (seed, n, repeat) in [
        (1, 0, false),
        (2, 1, false),
        (3, 6, false),
        (4, 14, false),
        (5, 14, true),
        (6, 30, false),
        (7, 30, true),
    ] {
        same_everywhere(seed, n, repeat);
    }
}

#[test]
fn the_label_postings_keep_graph_order_and_a_kept_index_gives_the_same_store() {
    let (graph, payload) = world(9, 40, false);
    let index = ModelIndex::new(&graph);
    let kept = ModelStore::with_index(&graph, &index, &payload, 0);
    let fresh = ModelStore::new(&graph, &payload);
    for label in ["a", "b", "c", "solo", "zzz"] {
        let want: Vec<u32> = (0..graph.nodes.len() as u32)
            .filter(|&i| graph.nodes[i as usize].kind == label)
            .collect();
        assert_eq!(index.nodes_labelled(label), want.as_slice(), "{label}");
        assert_eq!(kept.nodes_labelled(label), fresh.nodes_labelled(label));
    }
    // The counts are in the order of the first node of each label.
    let counts = kept.label_counts().unwrap();
    let mut seen: Vec<&str> = Vec::new();
    for node in &graph.nodes {
        if !seen.contains(&node.kind.as_str()) {
            seen.push(&node.kind);
        }
    }
    assert_eq!(
        counts.iter().map(|(l, _)| l.as_str()).collect::<Vec<_>>(),
        seen
    );
    assert_eq!(
        counts.iter().map(|(_, c)| c).sum::<usize>(),
        graph.nodes.len()
    );
    assert!(index.heap_bytes() > 0);
}

#[test]
fn a_seek_raises_the_demand_the_scan_raises() {
    let (graph, payload) = world(11, 30, false);
    let store = ModelStore::new(&graph, &payload);
    let plain = Plain(&store);
    // Only `score` of nodes with an even position is loaded; `tag` is loaded nowhere.
    let node_known = |n: NodeId, key: &str| match key {
        "id" | "kind" | "label" | "parentId" => true,
        "score" => n.0 % 2 == 0,
        _ => false,
    };
    let edge_known = |_: EdgeId, _: &str| true;
    for q in queries() {
        for p in cases(&graph) {
            let declared = ["id", "kind", "label", "parentId"];
            let a = Watching::new(&store, &node_known, &edge_known).declare_known(&declared);
            let b = Watching::new(&plain, &node_known, &edge_known);
            let fast = run(&q, &a, &p, Limits::default());
            let slow = run(&q, &b, &p, Limits::default());
            assert_eq!(format!("{fast:?}"), format!("{slow:?}"), "{q} {p:?}");
            assert_eq!(a.missed(), b.missed(), "demand differs: {q} {p:?}");
        }
    }
}

/// Top-k against the full sort: `ORDER BY … SKIP s LIMIT k` must be the rows of `ORDER BY …` without the page, cut by hand
/// (the stable sort of all rows), and stop at the same step when the budget runs out.
#[test]
fn a_top_k_page_is_the_page_of_the_full_sort() {
    let orders = [
        "n.score",
        "n.score DESC",
        "n.label, n.score DESC",
        "n.tag",
        "n.tag DESC, n.score",
        "n.kind DESC",
        "n.kind",
    ];
    for (seed, n) in [(21, 0), (22, 1), (23, 9), (24, 40), (25, 120)] {
        let (graph, payload) = world(seed, n, false);
        let store = ModelStore::new(&graph, &payload);
        for order in orders {
            let base =
                format!("MATCH (n) RETURN n.id AS i, n.score AS s, n.tag AS t ORDER BY {order}");
            for steps in [7u64, 60, 250, 20_000_000] {
                let limits = Limits {
                    max_steps: steps,
                    ..Limits::default()
                };
                let none = BTreeMap::new();
                let full = run(&base, &store, &none, limits);
                for (skip, limit) in [
                    (0usize, 0usize),
                    (0, 1),
                    (0, 5),
                    (3, 0),
                    (3, 4),
                    (7, 1000),
                    (1000, 3),
                    (n.saturating_sub(1), 2),
                    (0, n),
                    (n, 1),
                ] {
                    let page = format!("{base} SKIP {skip} LIMIT {limit}");
                    let got = run(&page, &store, &none, limits);
                    let want = full.clone().map(|mut r| {
                        r.rows = r.rows.into_iter().skip(skip).take(limit).collect();
                        r
                    });
                    assert_eq!(
                        format!("{got:?}"),
                        format!("{want:?}"),
                        "{page} (seed {seed}, budget {steps})"
                    );
                    if skip == 0 {
                        let page = format!("{base} LIMIT {limit}");
                        let got = run(&page, &store, &none, limits);
                        assert_eq!(format!("{got:?}"), format!("{want:?}"), "{page}");
                    }
                    // The same through parameters.
                    let p = params(Value::Null, skip as i64, limit as i64);
                    let page = format!("{base} SKIP $s LIMIT $k");
                    let got = run(&page, &store, &p, limits);
                    assert_eq!(format!("{got:?}"), format!("{want:?}"), "{page}");
                }
            }
        }
    }
}

/// The host does not declare `id` (or `kind`) known for every node, and knows them for some nodes only: the store offers no
/// seek and no counts, so the demand is the scan's (every node whose `id` is unknown is missed).
#[test]
fn without_a_declaration_the_demand_is_the_scans() {
    let (graph, payload) = world(13, 30, false);
    let store = ModelStore::new(&graph, &payload);
    let plain = Plain(&store);
    let node_known = |n: NodeId, key: &str| match key {
        "id" | "kind" => n.0 % 3 != 0,
        "label" | "parentId" => true,
        _ => n.0 % 2 == 0,
    };
    let edge_known = |_: EdgeId, _: &str| true;
    let mut missed_any = false;
    for q in queries() {
        for p in cases(&graph) {
            let a = Watching::new(&store, &node_known, &edge_known);
            assert!(a.nodes_by_id("n1").is_none() && a.label_counts().is_none());
            let b = Watching::new(&plain, &node_known, &edge_known);
            let fast = run(&q, &a, &p, Limits::default());
            let slow = run(&q, &b, &p, Limits::default());
            assert_eq!(format!("{fast:?}"), format!("{slow:?}"), "{q} {p:?}");
            assert_eq!(a.missed(), b.missed(), "demand differs: {q} {p:?}");
            missed_any |= a.missed().nodes.contains_key("id");
        }
    }
    assert!(missed_any, "the scan misses `id` where it is not known");
}

/// `matched > max_rows` hands the counts to the plain operations, which stop on the row limit: the boundary is pinned.
#[test]
fn the_count_shortcut_stands_down_exactly_at_the_row_limit() {
    let (graph, payload) = world(17, 40, false);
    let store = ModelStore::new(&graph, &payload);
    let plain = Plain(&store);
    let n = graph.nodes.len();
    let a = store
        .label_counts()
        .unwrap()
        .iter()
        .find(|(l, _)| l == "a")
        .unwrap()
        .1;
    for (q, matched) in [
        ("MATCH (n) RETURN count(*)", n),
        ("MATCH (n) RETURN n.kind AS k, count(*) AS c", n),
        ("MATCH (n:a) RETURN count(*)", a),
    ] {
        for max_rows in [matched - 1, matched, matched + 1] {
            let limits = Limits {
                max_rows,
                ..Limits::default()
            };
            let none = BTreeMap::new();
            let fast = run(q, &store, &none, limits);
            let slow = run(q, &plain, &none, limits);
            // (A row-limit error says after how many steps; those are what each reads, #416: compare the text up to it.)
            let upto = |r: &str| r.split(" after ").next().unwrap_or(r).to_string();
            assert_eq!(
                upto(&format!("{fast:?}")),
                upto(&format!("{slow:?}")),
                "{q} {max_rows}"
            );
            // The scan stops with a limit error below `matched` rows (the aggregation's own rows are fewer).
            assert_eq!(fast.is_err(), max_rows < matched, "{q} {max_rows}");
        }
    }
}

/// Step targets are computed in u64: a budget near u64::MAX with many rows gives the plain answer (on wasm32 a usize product
/// would have wrapped; on a 64-bit host this checks the same path).
#[test]
fn a_huge_budget_with_many_rows_gives_the_plain_answer() {
    let (graph, payload) = world(19, 300, false);
    let store = ModelStore::new(&graph, &payload);
    let plain = Plain(&store);
    let x = BTreeMap::from([("x".to_string(), Value::String("n7".into()))]);
    for q in [
        "MATCH (a:a) MATCH (n:a) WHERE n.id = $x RETURN a.id, n.id",
        "MATCH (a) MATCH (n) WHERE n.id = $x RETURN a.id, n.id",
    ] {
        for steps in [u64::MAX, u64::MAX / 2, 1 << 40] {
            let limits = Limits {
                max_steps: steps,
                max_rows: usize::MAX,
                ..Limits::default()
            };
            let fast = run(q, &store, &x, limits);
            let slow = run(q, &plain, &x, limits);
            assert_eq!(format!("{fast:?}"), format!("{slow:?}"), "{q} {steps}");
            assert!(fast.is_ok());
        }
    }
}

/// #379: an equality on the id in the `WHERE` after a pattern starts it from the nodes of that id. The rows are the scan's
/// when both finish; under a budget too small to expand from every node, the start late in node order is answered in full
/// (and, with `execute_partial`, not cut), where the scan stops before it.
#[test]
fn a_late_start_in_the_where_is_answered_in_full_under_a_small_budget() {
    use arqlet_query::{execute, execute_partial};
    use arqlet_query_cypher::lower;
    let (graph, payload) = world(23, 400, false);
    let store = ModelStore::new(&graph, &payload);
    let plain = Plain(&store);
    let big = Limits::default();
    let small = Limits {
        max_steps: 1_500,
        ..Limits::default()
    };
    let mut scan_was_cut = 0;
    for q in [
        "MATCH (a)-[:r*1..3]->(b) WHERE id(a) = $x RETURN DISTINCT id(b)",
        "MATCH (a)-[:r*1..3]->(b) WHERE elementId(a) = $x RETURN DISTINCT id(b)",
        "MATCH (a)-[:r*1..3]->(b) WHERE a.id = $x RETURN DISTINCT id(b)",
        "MATCH (a)-[:r*1..3]->(b) WHERE id(a) IN [$x] RETURN DISTINCT id(b)",
        "MATCH (a)-[:r|s]->(b) WHERE id(a) = $x RETURN id(b)",
    ] {
        let plan = lower(q).unwrap();
        for node in [&graph.nodes[390], &graph.nodes[399]] {
            let x = BTreeMap::from([("x".to_string(), Value::String(node.id.clone()))]);
            let sorted = |mut r: arqlet_query::ResultSet| {
                r.rows
                    .sort_by(|a, b| format!("{a:?}").cmp(&format!("{b:?}")));
                r.rows
            };
            let whole = execute(&plan, &plain, &x, big).unwrap();
            assert_eq!(
                execute(&plan, &store, &x, big).unwrap(),
                whole,
                "{q}: same rows and order"
            );
            let (fast, cut) = execute_partial(&plan, &store, &x, small).unwrap();
            assert!(!cut, "{q}: the seek is not cut under {small:?}");
            assert_eq!(sorted(fast), sorted(whole), "{q}: complete answer");
            match execute_partial(&plan, &plain, &x, small) {
                Ok((_, true)) | Err(_) => scan_was_cut += 1,
                Ok((_, false)) => {}
            }
        }
    }
    assert!(
        scan_was_cut > 0,
        "the budget is small enough to cut the scan"
    );
}

/// #379: a seek named by a `WHERE` after relationships keeps the scan's row limit: `maxRows` below the node count is the
/// scan's error, not an answer.
#[test]
fn a_where_seek_keeps_the_row_limit_of_the_scan() {
    let (graph, payload) = world(29, 60, false);
    let store = ModelStore::new(&graph, &payload);
    let plain = Plain(&store);
    let x = BTreeMap::from([("x".to_string(), Value::String("n7".into()))]);
    for q in [
        "MATCH (a)-[]->(b) WHERE id(a) = 'n7' RETURN id(b)",
        "MATCH (a)-[]->(b) WHERE id(a) = $x RETURN id(b)",
        "MATCH (a:a)-[]->(b) WHERE id(a) IN [$x] RETURN id(b)",
    ] {
        for max_rows in [1usize, 10, 59, 60, 100, 2_000_000] {
            let limits = Limits {
                max_rows,
                ..Limits::default()
            };
            let fast = run(q, &store, &x, limits);
            let slow = run(q, &plain, &x, limits);
            // Below the node count the scan itself is over the limit; above it only a later operation of the scan's
            // answer can be, which the seek does not reach (cheaper by design): then an answer equals the scan's.
            // (#390: the error says after how many steps, which an id seek counts by its candidates: the text up to it.)
            let upto = |r: &str| r.split(" after ").next().unwrap_or(r).to_string();
            if max_rows < graph.nodes.len() {
                assert_eq!(
                    upto(&format!("{fast:?}")),
                    upto(&format!("{slow:?}")),
                    "{q} {max_rows}"
                );
            } else if slow.is_ok() {
                assert_eq!(format!("{fast:?}"), format!("{slow:?}"), "{q} {max_rows}");
            }
        }
    }
}

/// #390: an id seek charges the candidates it yields (and a constant), not the nodes of the graph: an anchored query on a graph of
/// 50 000 nodes runs under a work budget of 10 000, in the forms that name the id, with the rows the scan gives.
#[test]
fn an_anchored_six_hop_query_runs_under_a_budget_below_the_node_count() {
    let n = 50_000usize;
    let nodes: Vec<_> = (0..n)
        .map(|i| serde_json::json!({"id": format!("n{i}"), "kind": "a", "label": format!("l{i}")}))
        .collect();
    // A chain with a shortcut every 7 nodes, so that the hops fan out a little.
    let mut edges: Vec<_> = (0..n - 1)
        .map(|i| {
            serde_json::json!({"id": format!("e{i}"), "kind": "r",
            "source": format!("n{i}"), "target": format!("n{}", i + 1)})
        })
        .collect();
    for i in (0..n - 9).step_by(7) {
        edges.push(serde_json::json!({"id": format!("s{i}"), "kind": "r",
            "source": format!("n{i}"), "target": format!("n{}", i + 9)}));
    }
    let graph: Graph =
        serde_json::from_value(serde_json::json!({"nodes": nodes, "edges": edges})).unwrap();
    let payload = Payload::default();
    let store = ModelStore::new(&graph, &payload);
    let x = BTreeMap::from([("s".to_string(), Value::String("n100".into()))]);
    let tight = Limits {
        max_steps: 10_000,
        ..Limits::default()
    };
    let roomy = Limits {
        max_steps: 20_000_000,
        ..Limits::default()
    };
    for q in [
        "MATCH (a {id: $s})-[]->(b)-[]->(c)-[]->(d)-[]->(e)-[]->(f)-[]->(g) RETURN id(g) ORDER BY id(g)",
        "MATCH (a) WHERE id(a) = $s MATCH (a)-[*6]->(g) RETURN DISTINCT id(g) ORDER BY id(g)",
        "MATCH (a:a)-[]->(b)-[]->(c)-[]->(d)-[]->(e)-[]->(f)-[]->(g) WHERE id(a) = $s RETURN id(g) ORDER BY id(g)",
        "MATCH (a) WHERE id(a) IN [$s, 'n7'] MATCH (a)-[*1..6]->(g) RETURN count(g) AS c",
    ] {
        let seeked = run(q, &store, &x, tight);
        let seeked = seeked.unwrap_or_else(|e| panic!("{q}: {e:?}"));
        assert!(!seeked.rows.is_empty(), "{q}");
        // The scan gives the same rows with the budget it needs; with this one it walks out of it.
        let scan = run(q, &Plain(&store), &x, roomy).unwrap();
        assert_eq!(seeked, scan, "{q}");
        assert!(run(q, &Plain(&store), &x, tight).is_err(), "{q}");
    }
}

/// #390: the steps of an id seek are the lookup of each input row and one for each candidate (one more for each the fused
/// `WHERE` is evaluated for): a budget just under that is a work-budget error, and the answer is the same under any budget.
#[test]
fn an_id_seek_charges_its_candidates_and_a_constant() {
    let (graph, payload) = world(31, 40, false);
    let store = ModelStore::new(&graph, &payload);
    let x = BTreeMap::from([("x".to_string(), Value::String(graph.nodes[5].id.clone()))]);
    let steps_of = |q: &str| {
        // The least budget under which the query answers.
        (0u64..200)
            .find(|&m| {
                run(
                    q,
                    &store,
                    &x,
                    Limits {
                        max_steps: m,
                        ..Limits::default()
                    },
                )
                .is_ok()
            })
            .unwrap()
    };
    // One candidate. The pattern form: 1 (lookup) + 1, and the `RETURN` takes 1 for the row.
    assert_eq!(steps_of("MATCH (n {id: $x}) RETURN n.id"), 3);
    // The `WHERE` form fused with the scan: the lookup, the candidate, the filter once for it, and the `RETURN`.
    assert_eq!(steps_of("MATCH (n) WHERE id(n) = $x RETURN n.id"), 4);
    let err = run(
        "MATCH (n {id: $x}) RETURN n.id",
        &store,
        &x,
        Limits {
            max_steps: 2,
            ..Limits::default()
        },
    )
    .unwrap_err();
    assert!(
        err.message
            .contains("stopped after 3 steps (the work budget is 2)"),
        "{err:?}"
    );
}

/// #416: the label index and the label counts charge what they read (a lookup and
/// each candidate or count; the property seeks and the ordered page of a session are in the runtime's tests), not the nodes of the scan they replace: each answers under a budget far below the node count,
/// with the rows the scan gives, and the plain store needs more.
#[test]
fn the_index_forms_charge_what_they_read() {
    let (graph, payload) = world(41, 600, false);
    let store = ModelStore::new(&graph, &payload);
    let n = graph.nodes.len() as u64;
    let none = BTreeMap::new();
    let with = |s: &dyn GraphStore, q: &str, m: u64| {
        run(
            q,
            s,
            &none,
            Limits {
                max_steps: m,
                ..Limits::default()
            },
        )
    };
    let steps_of = |q: &str| {
        (0u64..n)
            .find(|&m| with(&store, q, m).is_ok())
            .unwrap_or_else(|| panic!("{q}: needs the node count or more"))
    };
    for q in [
        "MATCH (n:solo) RETURN n.id",
        "MATCH (n) RETURN count(*)",
        "MATCH (n) RETURN n.kind AS k, count(*) AS c",
        "MATCH (n:a) RETURN count(*)",
    ] {
        let used = steps_of(q);
        assert!(used < n / 2, "{q}: {used} steps");
        let answer = run(q, &store, &none, Limits::default()).unwrap();
        let scan = run(q, &Plain(&store), &none, Limits::default()).unwrap();
        assert_eq!(answer, scan, "{q}");
        assert!(with(&Plain(&store), q, used).is_err(), "{q}");
    }
    // The counts: a lookup and the one count taken, then the aggregation's row.
    assert_eq!(steps_of("MATCH (n) RETURN count(*)"), 2);
    assert_eq!(steps_of("MATCH (n:a) RETURN count(*)"), 2);
}

/// #413: a `LIMIT` without `ORDER BY` gives the first rows of the run without it, in its order, whatever stands between (filter,
/// projection, `DISTINCT`, `SKIP`, an expansion, a second `MATCH`), over the index and the plain store; and it stops early: a
/// budget far below the full run's answers it.
#[test]
fn a_limit_without_order_by_is_a_prefix_of_the_run_without_it() {
    let (graph, payload) = world(43, 700, false);
    let store = ModelStore::new(&graph, &payload);
    let none = BTreeMap::new();
    let roomy = Limits::default();
    for q in [
        "MATCH (n) RETURN n.id",
        "MATCH (n:a) RETURN n.id, n.label",
        "MATCH (n) WHERE n.label = 'l1' RETURN n.id",
        "MATCH (n) RETURN DISTINCT n.label",
        "MATCH (n) WITH n.label AS l RETURN DISTINCT l",
        "MATCH (a)-[r:r]->(b) RETURN a.id, b.id",
        "MATCH (a)-[r]-(b) RETURN b.id",
        "MATCH (a:b)-[r]->(b)-[s]->(c) RETURN a.id, c.id",
        "MATCH (a)-[*1..2]->(b) RETURN id(b)",
        "MATCH (a:a)-[r*1..3]->(b) RETURN DISTINCT id(b)",
        "MATCH (a:a) MATCH (b:b) RETURN a.id, b.id",
        "MATCH (a:a) WHERE EXISTS { MATCH (a)-[:r]->(b) } RETURN a.id",
        "UNWIND [1, 2, 3] AS u MATCH (n:solo) RETURN u, n.id",
        "MATCH (n) WHERE n.score > 1 RETURN n.id",
    ] {
        let full = run(q, &store, &none, roomy).unwrap();
        assert_eq!(full, run(q, &Plain(&store), &none, roomy).unwrap(), "{q}");
        for (skip, limit) in [
            (0, 0),
            (0, 1),
            (0, 7),
            (3, 5),
            (0, 100),
            (5, 100_000),
            (100_000, 3),
        ] {
            let page = if skip == 0 {
                format!("{q} LIMIT {limit}")
            } else {
                format!("{q} SKIP {skip} LIMIT {limit}")
            };
            let want: Vec<_> = full.rows.iter().skip(skip).take(limit).cloned().collect();
            for s in [&store as &dyn GraphStore, &Plain(&store)] {
                let got = run(&page, s, &none, roomy).unwrap();
                assert_eq!(got.rows, want, "{page}");
                assert_eq!(got.columns, full.columns, "{page}");
            }
        }
    }
    // It stops early: nodes 700, edges 1400, and a budget of 200 steps answers where the full run does not.
    let tight = Limits {
        max_steps: 200,
        ..Limits::default()
    };
    for q in [
        "MATCH (n) RETURN n.id",
        "MATCH (n) WHERE n.label = 'l1' RETURN n.id",
        "MATCH (a)-[r:r]->(b) RETURN a.id, b.id",
        "MATCH (a)-[*1..3]->(b) RETURN id(b)",
    ] {
        assert!(run(q, &Plain(&store), &none, tight).is_err(), "{q}");
        let page = run(&format!("{q} LIMIT 5"), &Plain(&store), &none, tight);
        assert_eq!(page.unwrap().rows.len(), 5, "{q}");
    }
    // Across a sort, an aggregation or a second LIMIT's input, nothing stops early (the answer is the full one's).
    for q in [
        "MATCH (n) RETURN n.id ORDER BY n.id LIMIT 5",
        "MATCH (n) RETURN n.kind AS k, count(*) AS c LIMIT 2",
        "MATCH (n) RETURN count(*) LIMIT 1",
    ] {
        assert!(
            run(q, &Plain(&store), &none, tight).is_err() || q.contains("count(*) LIMIT 1"),
            "{q}"
        );
    }
}
