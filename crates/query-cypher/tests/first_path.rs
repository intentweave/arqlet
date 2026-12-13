//! #313: a `LIMIT 1` on a variable-length path takes the first path of a breadth-first search, and the edges of a reach set
//! spelled through a path variable (`UNWIND relationships(p)`) go breadth first like `UNWIND r`. Both against the generic
//! plan (the path walk, forced by a condition that reads the list of edges) on small random graphs with cycles, self-loops and
//! parallel edges, and on a large graph where the walk runs out of its budget (the steps counted are the evidence).
use arqlet_query::{
    execute_counted, explain, Direction, EdgeId, EdgeRef, ErrorClass, GraphStore, Limits, NodeId,
    Plan, Value,
};
use arqlet_query_cypher::lower;
use arqlet_testkit::{check, Config, Outcome, Source};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

/// A graph with its adjacency read once: nodes `n0..`, labels A or B, an integer `w`, edges with a type.
struct Mem {
    labels: Vec<&'static str>,
    w: Vec<i64>,
    edges: Vec<(&'static str, u32, u32)>,
    out: Vec<Vec<EdgeRef>>,
    inn: Vec<Vec<EdgeRef>>,
    both: Vec<Vec<EdgeRef>>,
}

impl Mem {
    fn new(labels: Vec<&'static str>, w: Vec<i64>, edges: Vec<(&'static str, u32, u32)>) -> Mem {
        let n = labels.len();
        let (mut out, mut inn, mut both) = (vec![vec![]; n], vec![vec![]; n], vec![vec![]; n]);
        for (i, (_, s, t)) in edges.iter().enumerate() {
            let edge = EdgeId(i as u32);
            out[*s as usize].push(EdgeRef {
                edge,
                other: NodeId(*t),
            });
            inn[*t as usize].push(EdgeRef {
                edge,
                other: NodeId(*s),
            });
            both[*s as usize].push(EdgeRef {
                edge,
                other: NodeId(*t),
            });
            if s != t {
                both[*t as usize].push(EdgeRef {
                    edge,
                    other: NodeId(*s),
                });
            }
        }
        Mem {
            labels,
            w,
            edges,
            out,
            inn,
            both,
        }
    }
}

impl GraphStore for Mem {
    fn node_count(&self) -> usize {
        self.labels.len()
    }
    fn node_label(&self, n: NodeId) -> std::borrow::Cow<'_, str> {
        std::borrow::Cow::from(self.labels[n.0 as usize])
    }
    fn node_property(&self, n: NodeId, key: &str) -> Value {
        match key {
            "id" => Value::String(format!("n{}", n.0)),
            "w" => Value::Int(self.w[n.0 as usize]),
            _ => Value::Null,
        }
    }
    fn nodes_by_id(&self, id: &str) -> Option<Vec<NodeId>> {
        let k = id.strip_prefix('n').and_then(|k| k.parse::<u32>().ok());
        Some(
            k.filter(|k| format!("n{k}") == id && (*k as usize) < self.labels.len())
                .map(NodeId)
                .into_iter()
                .collect(),
        )
    }
    fn edge_count(&self) -> usize {
        self.edges.len()
    }
    fn edge_type(&self, e: EdgeId) -> std::borrow::Cow<'_, str> {
        std::borrow::Cow::from(self.edges[e.0 as usize].0)
    }
    fn edge_property(&self, e: EdgeId, key: &str) -> Value {
        match key {
            "id" => Value::String(format!("e{}", e.0)),
            _ => Value::Null,
        }
    }
    fn edges_of(&self, node: NodeId, direction: Direction) -> Vec<EdgeRef> {
        let table = match direction {
            Direction::Out => &self.out,
            Direction::In => &self.inn,
            Direction::Both => &self.both,
        };
        table[node.0 as usize].clone()
    }
}

fn small(src: &mut Source) -> Mem {
    let n = 2 + src.index(7);
    let m = src.index(15);
    Mem::new(
        (0..n).map(|_| *src.pick(&["A", "A", "B"])).collect(),
        (0..n).map(|_| src.below(3) as i64).collect(),
        (0..m)
            .map(|_| {
                (
                    *src.pick(&["K", "L", "K"]),
                    src.below(n as u64) as u32,
                    src.below(n as u64) as u32,
                )
            })
            .collect(),
    )
}

type Rows = Vec<Vec<Value>>;

fn run(q: &str, g: &Mem, limits: Limits) -> (Result<Rows, ErrorClass>, u64) {
    let plan: Plan = lower(q).unwrap_or_else(|e| panic!("{q}: {}", e.message));
    let (r, steps) = execute_counted(&plan, g, &BTreeMap::new(), limits, false);
    (r.map(|(set, ..)| set.rows).map_err(|e| e.class), steps)
}

fn plan_text(q: &str, g: &Mem) -> String {
    explain(&lower(q).unwrap(), g, &BTreeMap::new())
}

fn path_of(v: &Value) -> (&[NodeId], &[EdgeId]) {
    match v {
        Value::Path(p) => (&p.nodes, &p.edges),
        other => panic!("not a path: {other:?}"),
    }
}

/// `LIMIT 1` on a path: the first path of the search against every path of the walk.
static CASES: AtomicU32 = AtomicU32::new(0);
static SEARCHED: AtomicU32 = AtomicU32::new(0);

fn limit_one(src: &mut Source) -> Outcome {
    let g = small(src);
    let n = g.labels.len() as u64;
    let (l, r) = *src.pick(&[("-", "->"), ("<-", "-"), ("-", "-")]);
    let types = *src.pick(&["", ":K", ":K|L"]);
    let min = src.below(3);
    let max = if src.chance(1, 5) {
        None
    } else {
        Some(min + src.below(4))
    };
    let hops = match max {
        Some(m) => format!("*{min}..{m}"),
        None => format!("*{min}.."),
    };
    let start = if src.chance(1, 2) {
        format!("(a {{id: 'n{}'}})", src.below(n))
    } else {
        "(a)".to_string()
    };
    let (end, filter) = match src.below(5) {
        0 => (format!("(b {{id: 'n{}'}})", src.below(n)), ""),
        1 => ("(b:B)".to_string(), ""),
        2 => ("(b)".to_string(), "b.w >= 1"),
        3 => ("(b)".to_string(), "b.w >= 1 AND a.w <> 1"),
        _ => ("(b)".to_string(), ""),
    };
    let fast_where = if filter.is_empty() {
        String::new()
    } else {
        format!(" WHERE {filter}")
    };
    let walk_where = if filter.is_empty() {
        " WHERE size(r) >= 0".to_string()
    } else {
        format!(" WHERE {filter} AND size(r) >= 0")
    };
    let fast = format!("MATCH p = {start}{l}[r{types}{hops}]{r}{end}{fast_where} RETURN p LIMIT 1");
    let all = format!("MATCH p = {start}{l}[r{types}{hops}]{r}{end}{walk_where} RETURN p");
    let (a, _) = run(&fast, &g, Limits::default());
    let (b, _) = run(&all, &g, Limits::default());
    let (a, b) = match (a, b) {
        (Ok(a), Ok(b)) => (a, b),
        // The unbounded `*` stops at the hop limit where a path could go on, and the search may reach it a little earlier or
        // later than the walk (as `shortestPath` does): the only error allowed.
        (Err(class), b) => {
            if max.is_none() && class == ErrorClass::Limit {
                return Ok(());
            }
            return Err(format!(
                "{fast}\n the search failed ({class:?}), the walk gave {:?}",
                b.map(|r| r.len())
            ));
        }
        (Ok(_), Err(_)) => return Ok(()), // the walk ran out of its hop limit or budget
    };
    if a.len() != b.len().min(1) {
        return Err(format!(
            "{fast}\n {} rows against {} on {:?}",
            a.len(),
            b.len(),
            g.edges
        ));
    }
    let Some(row) = a.first() else {
        return Ok(());
    };
    if !b.contains(row) {
        return Err(format!(
            "{fast}\n the path {row:?} is not one of the walk's {b:?}"
        ));
    }
    // The first start node that has a path, and the fewest edges among the paths from it.
    let (nodes, edges) = path_of(&row[0]);
    let first_start = path_of(&b[0][0]).0[0];
    if nodes[0] != first_start {
        return Err(format!(
            "{fast}\n starts at {:?}, the walk's first row starts at {first_start:?}",
            nodes[0]
        ));
    }
    // Only where the plan takes the first path of the search is the path a shortest one (a path that returns to its start is
    // the walk's first, see `Run::first_path`).
    let searched = plan_text(&fast, &g).contains("first path of a LIMIT 1");
    CASES.fetch_add(1, Relaxed);
    if searched {
        SEARCHED.fetch_add(1, Relaxed);
    }
    if !searched || (nodes.len() > 1 && nodes[0] == *nodes.last().unwrap()) {
        return Ok(());
    }
    // (To a node other than the start: the search finds the start itself, reached by a closed trail, only when nothing else
    // fits.)
    let fewest = b
        .iter()
        .map(|r| path_of(&r[0]))
        .filter(|(ns, _)| ns[0] == nodes[0] && !(ns.len() > 1 && ns.last() == ns.first()))
        .map(|(_, es)| es.len())
        .min();
    let Some(fewest) = fewest else {
        return Ok(());
    };
    if edges.len() != fewest {
        return Err(format!(
            "{fast}\n {} edges, the fewest of the walk is {fewest}\n {row:?}\n on labels {:?} w {:?} edges {:?}",
            edges.len(),
            g.labels,
            g.w,
            g.edges
        ));
    }
    Ok(())
}

#[test]
fn limit_one_on_a_path_is_one_of_the_walks_paths_and_a_shortest_one() {
    check(
        "limit_one_on_a_path_is_one_of_the_walks_paths_and_a_shortest_one",
        Config::cases(600),
        limit_one,
    );
    let (cases, searched) = (CASES.load(Relaxed), SEARCHED.load(Relaxed));
    assert!(
        searched * 4 >= cases,
        "only {searched} of {cases} cases took the first path of the search"
    );
}

/// The edges of a reach set through a path variable: the same edges as the walk, and as `UNWIND r`.
fn edge_ids(src: &mut Source) -> Outcome {
    let g = small(src);
    let n = g.labels.len() as u64;
    let (l, r) = *src.pick(&[("-", "->"), ("<-", "-"), ("-", "-")]);
    let types = *src.pick(&["", ":K", ":K|L"]);
    let min = src.below(2);
    let max = if src.chance(1, 5) {
        None
    } else {
        Some(min + src.below(4))
    };
    let hops = match max {
        Some(m) => format!("*{min}..{m}"),
        None => format!("*{min}.."),
    };
    let start = if src.chance(1, 2) {
        format!("(a {{id: 'n{}'}})", src.below(n))
    } else {
        "(a:A)".to_string()
    };
    let tail = *src.pick(&[
        "RETURN DISTINCT e.id AS v ORDER BY v",
        "RETURN count(DISTINCT e) AS v",
        "RETURN DISTINCT e.id AS v ORDER BY v LIMIT 3",
    ]);
    let plain =
        format!("MATCH p = {start}{l}[{types}{hops}]{r}(b) UNWIND relationships(p) AS e {tail}");
    let named = format!("MATCH {start}{l}[r{types}{hops}]{r}(b) UNWIND r AS e {tail}");
    let walk = format!(
        "MATCH p = {start}{l}[r{types}{hops}]{r}(b) WHERE size(r) >= 0 UNWIND relationships(p) AS e {tail}"
    );
    let (x, _) = run(&plain, &g, Limits::default());
    let (y, _) = run(&named, &g, Limits::default());
    let (z, _) = run(&walk, &g, Limits::default());
    if let (Ok(x), Ok(y), Ok(z)) = (&x, &y, &z) {
        if x != y || x != z {
            return Err(format!(
                "{plain}\n plain {x:?}\n named {y:?}\n walk {z:?}\n on {:?}",
                g.edges
            ));
        }
    } else if x.is_ok() != y.is_ok() && z.is_ok() {
        // The hop limit of an unbounded `*` is the one place where the plans may differ (documented, #313).
        return Err(format!("{plain}\n plain {x:?} but named {y:?}"));
    }
    Ok(())
}

#[test]
fn the_edges_of_a_reach_set_through_a_path_variable_equal_the_walk() {
    check(
        "the_edges_of_a_reach_set_through_a_path_variable_equal_the_walk",
        Config::cases(600),
        edge_ids,
    );
}

/// A graph where the walk is hopeless: `n` nodes with `deg` pseudo-random out-edges each (a 64-bit LCG, seed 7).
fn random(n: u32, deg: u32) -> Mem {
    let mut s: u64 = 7;
    let mut next = move || {
        s = s
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (s >> 33) as u32
    };
    let mut edges = Vec::new();
    for i in 0..n {
        for _ in 0..deg {
            edges.push(("calls", i, next() % n));
        }
    }
    Mem::new(vec!["A"; n as usize], vec![0; n as usize], edges)
}

/// A graph where a depth-first walk from `n0` is lost: four of the edges of `n0` lead into a dense random blob of `blob`
/// nodes (8 edges each, no way back to `n0` within a few edges), and the last edge of `n0` starts a chain of 6 edges to the
/// target `n{blob + 6}`. The walk (the edges of a node in the order of their ids) tries the blob's subtrees first; a search
/// by levels finds the chain at its sixth level.
fn funnel(blob: u32) -> (Mem, u32) {
    let mut s: u64 = 7;
    let mut next = move || {
        s = s
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (s >> 33) as u32
    };
    let n = blob + 7;
    let mut edges: Vec<(&'static str, u32, u32)> = (1..=4).map(|c| ("calls", 0, c)).collect();
    for i in 1..=blob {
        for _ in 0..8 {
            edges.push(("calls", i, 1 + next() % blob));
        }
    }
    edges.push(("calls", 0, blob + 1));
    for c in blob + 1..blob + 6 {
        edges.push(("calls", c, c + 1));
    }
    (
        Mem::new(vec!["A"; n as usize], vec![0; n as usize], edges),
        blob + 6,
    )
}

#[test]
fn limit_one_in_both_directions_stops_at_the_first_path_where_the_walk_runs_out_of_budget() {
    let (g, target) = funnel(5000);
    let walk = format!("MATCH p = (a {{id: 'n0'}})-[r*1..8]-(b {{id: 'n{target}'}}) WHERE size(r) >= 0 RETURN p LIMIT 1");
    let fast =
        format!("MATCH p = (a {{id: 'n0'}})-[*1..8]-(b {{id: 'n{target}'}}) RETURN p LIMIT 1");
    // The walk of the same pattern (a condition that reads the list of edges) cannot answer within the budget.
    let small_budget = || Limits {
        max_steps: 2_000_000,
        ..Limits::default()
    };
    let (w, walk_steps) = run(&walk, &g, small_budget());
    assert_eq!(w.unwrap_err(), ErrorClass::Limit, "{walk_steps} steps");
    let (f, steps) = run(&fast, &g, Limits::default());
    let rows = f.unwrap();
    assert_eq!(rows.len(), 1);
    let (nodes, edges) = path_of(&rows[0][0]);
    assert_eq!(
        (nodes[0], *nodes.last().unwrap()),
        (NodeId(0), NodeId(target))
    );
    // shortestPath finds a path of the same length.
    let sp = format!(
        "MATCH p = shortestPath((a {{id: 'n0'}})-[*1..8]-(b {{id: 'n{target}'}})) RETURN length(p)"
    );
    let (s, sp_steps) = run(&sp, &g, Limits::default());
    assert_eq!(s.unwrap(), vec![vec![Value::Int(edges.len() as i64)]]);
    assert_eq!(edges.len(), 6);
    // The first path looks at the edges of the levels it needs once, from the start (a small part of the budget);
    // shortestPath between two bound ends meets in the middle (#429), so it costs no more than that.
    assert!(
        sp_steps <= steps + 8,
        "{steps} steps (shortestPath {sp_steps})"
    );
    assert!(steps < walk_steps / 20, "{steps} against {walk_steps}");
    println!("limit 1 undirected: walk {walk_steps} steps (budget), first path {steps}, shortestPath {sp_steps}");
    let text = plan_text(&fast, &g);
    assert!(text.contains("first path of a LIMIT 1"), "{text}");
    let text = plan_text(&walk, &g);
    assert!(
        text.contains("path walk") && text.contains("shortestPath"),
        "{text}"
    );
    // Out of budget the error names the spelling that works.
    let message = {
        let plan = lower(&walk).unwrap();
        let (r, _) = execute_counted(&plan, &g, &BTreeMap::new(), small_budget(), false);
        r.unwrap_err().message
    };
    assert!(message.contains("shortestPath"), "{message}");
}

#[test]
fn the_plain_spelling_of_the_edges_of_a_reach_set_is_as_cheap_as_unwind_r() {
    let g = random(30_000, 6);
    let plain = "MATCH p = (a {id: 'n0'})-[*1..8]-(b) UNWIND relationships(p) AS e RETURN count(DISTINCT e) AS n";
    let named = "MATCH (a {id: 'n0'})-[r*1..8]-(b) UNWIND r AS e RETURN count(DISTINCT e) AS n";
    let walk = "MATCH p = (a {id: 'n0'})-[r*1..8]-(b) WHERE size(r) >= 0 UNWIND relationships(p) AS e RETURN count(DISTINCT e) AS n";
    let (x, x_steps) = run(plain, &g, Limits::default());
    let (y, y_steps) = run(named, &g, Limits::default());
    let (z, z_steps) = run(
        walk,
        &g,
        Limits {
            max_steps: 5_000_000,
            ..Limits::default()
        },
    );
    assert_eq!(z.unwrap_err(), ErrorClass::Limit, "{z_steps} steps");
    assert_eq!(x.unwrap(), y.unwrap());
    // The same plan, the same steps (the fused projection of the path costs none).
    assert_eq!(x_steps, y_steps);
    println!(
        "edge ids: walk {z_steps} steps (budget), plain spelling {x_steps}, UNWIND r {y_steps}"
    );
    let text = plan_text(plain, &g);
    assert!(text.contains("breadth-first reach of the edges"), "{text}");
    assert!(text.contains("fused into the step above"), "{text}");
}

#[test]
fn the_path_of_the_reach_set_stays_on_the_walk_where_it_is_read() {
    let g = random(50, 2);
    // `p` is returned, so the paths are observed: the walk, and the text says why.
    let q = "MATCH p = (a {id: 'n0'})-[*1..3]->(b) UNWIND relationships(p) AS e RETURN DISTINCT e.id AS v, p";
    let text = plan_text(q, &g);
    assert!(text.contains("path walk"), "{text}");
    let q = "MATCH p = (a {id: 'n0'})-[*1..3]->(b) UNWIND relationships(p) AS e RETURN DISTINCT e.id AS v ORDER BY v";
    assert!(plan_text(q, &g).contains("breadth-first reach of the edges"));
}

#[test]
fn a_limit_one_that_may_drop_the_first_path_keeps_the_walk() {
    let g = random(50, 2);
    for q in [
        // a later filter on the path, a SKIP, a DISTINCT, an ORDER BY, another number
        "MATCH p = (a {id: 'n0'})-[*1..3]->(b) WITH p WHERE length(p) > 1 RETURN p LIMIT 1",
        "MATCH p = (a {id: 'n0'})-[*1..3]->(b) RETURN p SKIP 1 LIMIT 1",
        "MATCH p = (a {id: 'n0'})-[*1..3]->(b) RETURN DISTINCT p LIMIT 1",
        "MATCH p = (a {id: 'n0'})-[*1..3]->(b) RETURN p ORDER BY length(p) DESC LIMIT 1",
        "MATCH p = (a {id: 'n0'})-[*1..3]->(b) RETURN p LIMIT 2",
        "MATCH p = (a {id: 'n0'})-[*2..3]->(b) RETURN p LIMIT 1",
        "MATCH p = (a {id: 'n0'})-[*1..3]->(b) WHERE length(p) > 1 RETURN p LIMIT 1",
    ] {
        let text = plan_text(q, &g);
        assert!(!text.contains("first path of a LIMIT 1"), "{q}\n{text}");
    }
}

#[test]
fn a_limit_parameter_of_one_is_resolved_alike_by_explain_and_the_executor() {
    let (g, target) = funnel(500);
    let q = format!("MATCH p = (a {{id: 'n0'}})-[*1..8]-(b {{id: 'n{target}'}}) RETURN p LIMIT $k");
    let plan = lower(&q).unwrap();
    for (k, first) in [(1, true), (2, false)] {
        let params = BTreeMap::from([("k".to_string(), Value::Int(k))]);
        let text = explain(&plan, &g, &params);
        assert_eq!(
            text.contains("first path of a LIMIT 1"),
            first,
            "k = {k}\n{text}"
        );
        let limits = Limits {
            max_steps: 200_000,
            ..Limits::default()
        };
        let (r, steps) = execute_counted(&plan, &g, &params, limits, false);
        if first {
            assert_eq!(r.unwrap().0.rows.len(), 1);
            assert!(steps < 20_000, "{steps} steps");
        } else {
            // The walk of this graph does not finish within the small budget.
            assert_eq!(r.unwrap_err().class, ErrorClass::Limit, "k = {k}");
        }
    }
}

/// A `LIMIT 1` path between two nodes that the pattern names by id (`{id: ..}` or the node bound before) is searched from
/// both ends (#411, after #429): a shortest path as `shortestPath` gives, at the steps of that search, where the search from
/// the start alone (`one_sided_shortest_reference`) looks at about the square of that.
#[test]
fn limit_one_between_two_named_nodes_is_searched_from_both_ends() {
    let g = random(20_000, 3);
    let limits = Limits {
        max_steps: 50_000_000,
        ..Limits::default()
    };
    let pairs = [(7u32, 19_999u32), (123, 4_567), (5, 15_000)];
    for (a, b) in pairs {
        for (l, r) in [("-", "->"), ("-", "-"), ("<-", "-")] {
            let spellings = [
                format!("MATCH p = (a {{id: 'n{a}'}}){l}[*]{r}(b {{id: 'n{b}'}}) RETURN p LIMIT 1"),
                format!("MATCH (a {{id: 'n{a}'}}) MATCH (b {{id: 'n{b}'}}) MATCH p = (a){l}[*]{r}(b) RETURN p LIMIT 1"),
            ];
            let shortest = format!(
                "MATCH p = shortestPath((a {{id: 'n{a}'}}){l}[*]{r}(b {{id: 'n{b}'}})) RETURN p"
            );
            let (want, _) = run(&shortest, &g, limits);
            let want = want.expect("shortestPath");
            for q in &spellings {
                assert!(plan_text(q, &g).contains("first path of a LIMIT 1"), "{q}");
                let (two, two_steps) = run(q, &g, limits);
                arqlet_query::one_sided_shortest_reference(true);
                let (one, one_steps) = run(q, &g, limits);
                arqlet_query::one_sided_shortest_reference(false);
                let (two, one) = (two.expect("both ends"), one.expect("one side"));
                assert_eq!(two.len(), want.len(), "{q}");
                assert_eq!(one.len(), want.len(), "{q}");
                if let Some(row) = two.first() {
                    let len = |v: &Value| path_of(v).1.len();
                    assert_eq!(len(&row[0]), len(&want[0][0]), "{q}");
                    assert_eq!(len(&one[0][0]), len(&want[0][0]), "{q}");
                    let (nodes, _) = path_of(&row[0]);
                    assert_eq!(
                        (nodes[0], *nodes.last().unwrap()),
                        (NodeId(a), NodeId(b)),
                        "{q}"
                    );
                }
                assert!(
                    two_steps * 4 < one_steps || one_steps < 2_000,
                    "{q}: {two_steps} steps from both ends, {one_steps} from the start"
                );
            }
        }
    }
}
