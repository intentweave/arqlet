//! #724 (provisional): the organic drawing together with a grouping (`groupingPriority`, ADR 0022) as containers. Requests and
//! answers through `dispatch`; the expected owner of each node is computed here from the memberships (the value order, then the
//! declared order), not by the engine. Lanes with the organic strategy are not drawn as bands: the report says so.
use arqlet_runtime::dispatch;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

const ORG: &str = include_str!("../../../examples/fixtures/memberships/org-chart-projects.json");
const POOLS: &str = include_str!("../../../examples/fixtures/memberships/pools-and-lanes.json");

fn call(request: Value) -> Value {
    serde_json::from_str(&dispatch(&request.to_string())).unwrap()
}

/// `n` nodes in `k` groups of one dimension `team` (every 11th node is also in the next group), a cycle, parallel edges and a
/// self-loop among the edges.
fn grouped(n: usize, k: usize, m: usize) -> Value {
    let mut x: u32 = 1;
    let mut rnd = move || {
        x = x.wrapping_mul(1664525).wrapping_add(1013904223);
        x as f64 / 4294967296.0
    };
    let nodes: Vec<Value> = (0..n)
        .map(|i| json!({"id": format!("n{i}"), "kind": "person", "label": format!("n{i}")}))
        .collect();
    let mut edges: Vec<Value> = (0..m)
        .map(|i| {
            let a = (rnd() * n as f64) as usize;
            let b = if rnd() < 0.7 {
                (a + (rnd() * 7.0) as usize).saturating_sub(3).min(n - 1)
            } else {
                (rnd() * n as f64) as usize
            };
            json!({"id": format!("e{i}"), "kind": "knows", "source": format!("n{a}"), "target": format!("n{b}")})
        })
        .collect();
    for (id, s, t) in [("p1", 0, 1), ("p2", 0, 1), ("loop", 2, 2), ("back", 1, 0)] {
        edges.push(json!({"id": id, "kind": "knows", "source": format!("n{s}"), "target": format!("n{t}")}));
    }
    let mut groups: Vec<Vec<String>> = vec![Vec::new(); k];
    for i in 0..n {
        let g = i * k / n;
        groups[g].push(format!("n{i}"));
        if i % 11 == 0 {
            groups[(g + 1) % k].push(format!("n{i}"));
        }
    }
    let groups: Vec<Value> = groups
        .into_iter()
        .enumerate()
        .map(|(g, m)| json!({"id": format!("g{g}"), "label": format!("Group {g}"), "members": m}))
        .collect();
    json!({"nodes": nodes, "edges": edges, "defaultDirection": "lr", "defaultStrategy": "organic",
        "memberships": {"dimensions": [{"id": "team", "label": "Team", "groups": groups}]}})
}

fn organic(fixture: &str) -> Value {
    let mut g: Value = serde_json::from_str(fixture).unwrap();
    g["defaultStrategy"] = "organic".into();
    g
}

fn containers(by: &str, values: &[&str]) -> Value {
    json!({"groupingPriority": [{"by": by, "values": values}, {"by": "parent"}]})
}

fn import(graph: &Value, options: Value) -> Value {
    let answer = call(json!({"op": "import", "graph": graph, "limit": 5000, "options": options}));
    assert_eq!(answer["ok"], json!(true), "{}", answer["error"]);
    answer
}

fn scene(snapshot: &Value) -> Value {
    call(json!({"op": "scene", "snapshot": snapshot}))["scene"].clone()
}

/// The owner group of each node of a flat dimension: the first of `values`, then of the declared order, that lists it.
fn owners(graph: &Value, dimension: &str, values: &[&str]) -> BTreeMap<String, String> {
    let dim = graph["memberships"]["dimensions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["id"] == dimension)
        .unwrap();
    let mut order: Vec<String> = values.iter().map(|s| s.to_string()).collect();
    for g in dim["groups"].as_array().unwrap() {
        let id = g["id"].as_str().unwrap().to_string();
        if !order.contains(&id) {
            order.push(id);
        }
    }
    let mut out = BTreeMap::new();
    for id in order {
        let group = dim["groups"]
            .as_array()
            .unwrap()
            .iter()
            .find(|g| g["id"] == id.as_str());
        for m in group.map_or(vec![], |g| g["members"].as_array().unwrap().clone()) {
            out.entry(m.as_str().unwrap().to_string())
                .or_insert_with(|| id.clone());
        }
    }
    out
}

fn bounds(n: &Value) -> [f64; 4] {
    let b = &n["bounds"];
    ["x", "y", "width", "height"].map(|k| b[k].as_f64().unwrap())
}

/// Criterion 1 for one graph: the containers, every member inside its owner's container, complete routes in logical direction,
/// no line through a node, no geometry issue.
fn check(name: &str, graph: &Value, dimension: &str, values: &[&str]) -> Value {
    let answer = import(graph, containers(dimension, values));
    let snapshot = &answer["snapshot"];
    let scene = scene(snapshot);
    let nodes = scene["nodes"].as_array().unwrap();
    let by_id: BTreeMap<&str, &Value> = nodes
        .iter()
        .map(|n| (n["id"].as_str().unwrap(), n))
        .collect();
    let owner = owners(graph, dimension, values);
    let expected: BTreeSet<&String> = owner.values().collect();
    for group in &expected {
        let id = format!("membership:{dimension}/{group}");
        assert!(by_id.contains_key(id.as_str()), "{name}: no container {id}");
    }
    for (node, group) in &owner {
        let n = by_id[node.as_str()];
        let id = format!("membership:{dimension}/{group}");
        assert_eq!(n["parentId"], json!(id), "{name}: owner of {node}");
        let (c, m) = (bounds(by_id[id.as_str()]), bounds(n));
        assert!(
            m[0] >= c[0] - 0.5
                && m[1] >= c[1] - 0.5
                && m[0] + m[2] <= c[0] + c[2] + 0.5
                && m[1] + m[3] <= c[1] + c[3] + 0.5,
            "{name}: {node} lies outside {id}"
        );
    }
    // Complete and in logical direction: one route per edge, from the source to the target, with the source's end first.
    let routes: BTreeMap<&str, &Value> = scene["routes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| (r["id"].as_str().unwrap(), r))
        .collect();
    for e in graph["edges"].as_array().unwrap() {
        let r = routes
            .get(e["id"].as_str().unwrap())
            .unwrap_or_else(|| panic!("{name}: no route for {}", e["id"]));
        assert_eq!(
            (&r["source"], &r["target"]),
            (&e["source"], &e["target"]),
            "{name}: {}",
            e["id"]
        );
        assert!(
            r["points"].as_array().unwrap().len() >= 2,
            "{name}: {}",
            e["id"]
        );
    }
    assert_eq!(
        routes.len(),
        graph["edges"].as_array().unwrap().len(),
        "{name}"
    );
    let s: arqlet_model::Snapshot = serde_json::from_value(snapshot.clone()).unwrap();
    let m = arqlet_layout::published_metrics(&s).unwrap();
    assert_eq!(m.line_node_hits, 0, "{name}: line-node hits");
    assert!(
        s.geometry_issues.is_empty(),
        "{name}: {:?}",
        s.geometry_issues
    );
    answer
}

#[test]
fn organic_with_a_grouping_as_containers_holds_every_member_in_its_container() {
    check("org chart", &organic(ORG), "project", &[]);
    check(
        "org chart, values",
        &organic(ORG),
        "project",
        &["zeus", "apollo", "hermes"],
    );
    check("40 nodes", &grouped(40, 4, 60), "team", &[]);
    check("90 nodes", &grouped(90, 6, 130), "team", &[]);
}

/// #1146: above about 100 nodes the repair grid of the whole view is over its bound; a route the windows around it found no way
/// for ran through other containers' contents. Generated graphs of 1.5 edges per node, as the #724 measurement.
#[test]
fn routes_between_containers_avoid_the_contents_of_other_containers_at_200_and_300_nodes() {
    for (n, k) in [(200, 8), (300, 10)] {
        let name = format!("{n} nodes");
        let graph = grouped(n, k, n * 3 / 2);
        let answer = check(&name, &graph, "team", &[]);
        let scene = scene(&answer["snapshot"]);
        let invalid = scene["routes"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| r["invalid"] == json!(true))
            .count();
        assert_eq!(invalid, 0, "{name}: invalid routes");
        // The same answer for any thread count.
        let four = call(
            json!({"op": "import", "graph": graph, "limit": 5000, "options": containers("team", &[]), "threads": 4}),
        );
        assert_eq!(answer, four, "{name}: threads");
    }
}

#[test]
fn a_person_in_two_groups_is_drawn_once_in_the_group_the_value_order_chooses() {
    // Dora is in apollo and zeus: declared order puts her in apollo, the value order of the criterion in zeus.
    for (values, group) in [(vec![], "apollo"), (vec!["zeus"], "zeus")] {
        let answer = check("two groups", &organic(ORG), "project", &values);
        let scene = scene(&answer["snapshot"]);
        let dora: Vec<&Value> = scene["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|n| n["id"] == "dora")
            .collect();
        assert_eq!(dora.len(), 1);
        assert_eq!(
            dora[0]["parentId"],
            json!(format!("membership:project/{group}"))
        );
        let report = &scene["membershipReport"][0];
        assert_eq!(report["multipleOwners"], json!(1), "{report}");
    }
}

#[test]
fn lanes_with_the_organic_strategy_are_not_drawn_as_bands_and_the_report_says_so() {
    let answer = import(
        &organic(POOLS),
        json!({"groupingPriority": [{"by": "pool", "as": "lanes"}, {"by": "parent"}]}),
    );
    let scene = scene(&answer["snapshot"]);
    assert!(scene
        .get("membershipLanes")
        .is_none_or(|l| l.as_array().unwrap().is_empty()));
    let report = &scene["membershipReport"][0];
    assert_eq!(report["applied"], json!(false));
    assert!(report["summary"].as_str().unwrap().len() > 10, "{report}");
    assert!(scene["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .all(|n| n["kind"] != "lane"));
}

#[test]
fn the_answer_is_identical_for_any_thread_count() {
    let graph = grouped(60, 5, 90);
    let options = containers("team", &[]);
    let a = import(&graph, options.clone());
    let b = call(
        json!({"op": "import", "graph": graph, "limit": 5000, "options": options, "threads": 4}),
    );
    assert_eq!(a, b);
    let refine = |threads: u64| {
        call(
            json!({"op": "refine", "snapshot": a["snapshot"], "expectedRevision": a["snapshot"]["revision"],
            "expectedLayoutVersion": a["snapshot"]["layoutVersion"].as_u64().unwrap_or(0), "threads": threads}),
        )
    };
    let (one, four) = (refine(1), refine(4));
    assert_eq!(one["ok"], json!(true), "{}", one["error"]);
    assert_eq!(one, four);
}

#[test]
fn a_group_collapses_and_expands_in_an_organic_view() {
    let a = import(&grouped(40, 4, 60), containers("team", &[]));
    let s = &a["snapshot"];
    let toggle = |s: &Value| {
        call(
            json!({"op": "toggle", "snapshot": s, "expectedRevision": s["revision"],
            "expectedLayoutVersion": s["layoutVersion"].as_u64().unwrap_or(0), "nodeId": "membership:team/g1"}),
        )
    };
    let closed = toggle(s);
    assert_eq!(closed["ok"], json!(true), "{}", closed["error"]);
    let open = toggle(&closed["snapshot"]);
    assert_eq!(open["ok"], json!(true), "{}", open["error"]);
    let ids = |s: &Value| scene(s)["nodes"].as_array().unwrap().len();
    assert!(ids(&closed["snapshot"]) < ids(s));
    assert_eq!(ids(&open["snapshot"]), ids(s));
}
