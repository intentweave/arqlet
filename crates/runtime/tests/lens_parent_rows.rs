//! Provisional (#908, #909): a lens defined by parent rows (`parents`), with host containers that are not nodes of the source graph,
//! and `parentsDelta`, the entry of `setLenses` that changes the rows only. The expected answers are those of the same hierarchy as
//! `groups` (full paths): the rows are another way to give it, not another hierarchy.
use arqlet_runtime::overview::OverviewSession;
use arqlet_runtime::shared_views::SharedViewStore;
use serde_json::{json, Value};

const N: usize = 40;

/// Cycles, a self-loop and parallel edges; no node has a `parentId`.
fn graph() -> Value {
    let nodes: Vec<Value> = (0..N)
        .map(|i| json!({"id": format!("n{i}"), "kind": "fn", "label": format!("n{i}"), "parentId": null}))
        .collect();
    let mut edges = Vec::new();
    for i in 0..N {
        edges.push(json!({"id": format!("e{i}"), "kind": "call", "source": format!("n{i}"), "target": format!("n{}", (i * 7 + 1) % N)}));
    }
    edges.push(json!({"id": "loop", "kind": "call", "source": "n0", "target": "n0"}));
    edges.push(json!({"id": "par1", "kind": "call", "source": "n1", "target": "n2"}));
    edges.push(json!({"id": "par2", "kind": "call", "source": "n1", "target": "n2"}));
    edges.push(json!({"id": "cyc1", "kind": "call", "source": "n4", "target": "n5"}));
    edges.push(json!({"id": "cyc2", "kind": "call", "source": "n5", "target": "n4"}));
    json!({"nodes": nodes, "edges": edges})
}

/// The hierarchy: two top containers, three below, nodes in the leaves; n0 and n1 stay at the top (a `null` parent).
fn containers() -> Value {
    json!([
        ["A", null, "Alpha"],
        ["B", null, "Beta"],
        ["A1", "A", "Alpha one"],
        ["A2", "A", "Alpha two"],
        ["B1", "B", "Beta one"]
    ])
}

fn parent_of(i: usize) -> Option<&'static str> {
    match i {
        0 | 1 => None,
        _ => Some(["A1", "A2", "B1", "A", "B"][i % 5]),
    }
}

fn path_of(parent: &str) -> Value {
    let label = |c: &str| match c {
        "A" => "Alpha",
        "B" => "Beta",
        "A1" => "Alpha one",
        "A2" => "Alpha two",
        _ => "Beta one",
    };
    let mut steps = vec![json!({"id": parent, "label": label(parent)})];
    if let Some(top) = match parent {
        "A1" | "A2" => Some("A"),
        "B1" => Some("B"),
        _ => None,
    } {
        steps.insert(0, json!({"id": top, "label": label(top)}));
    }
    json!(steps)
}

fn rows(f: impl Fn(usize) -> Option<&'static str>) -> Value {
    let nodes: Vec<Value> = (0..N).map(|i| json!([format!("n{i}"), f(i)])).collect();
    json!({"nodes": nodes, "containers": containers()})
}

fn paths(f: impl Fn(usize) -> Option<&'static str>) -> Value {
    let mut groups = serde_json::Map::new();
    for i in 0..N {
        if let Some(p) = f(i) {
            groups.insert(format!("n{i}"), path_of(p));
        }
    }
    Value::Object(groups)
}

fn parse(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or_else(|e| panic!("{e}: {text}"))
}

fn open_source(store: &SharedViewStore, lenses: Value) -> u64 {
    let answer =
        parse(&store.open_source(&json!({"graph": graph(), "lenses": lenses}).to_string()));
    assert_eq!(answer["ok"], json!(true), "{answer}");
    answer["source"].as_u64().unwrap()
}

fn open_lens(store: &SharedViewStore, source: u64, lens: &str) -> u64 {
    let answer = parse(&store.open_view(source, &json!({"lens": lens}).to_string()));
    assert_eq!(answer["ok"], json!(true), "{answer}");
    answer["view"].as_u64().unwrap()
}

fn overview(store: &SharedViewStore, view: u64) -> Value {
    let mut answer = parse(&store.view_run(
        view,
        &json!({"op": "overview", "options": {"communities": 0}}).to_string(),
    ));
    assert_eq!(answer["ok"], true, "{answer}");
    for key in ["sourceRevision", "viewKey", "caughtUp"] {
        answer.as_object_mut().unwrap().remove(key);
    }
    answer
}

fn set_lenses(store: &SharedViewStore, source: u64, lenses: Value) -> Value {
    parse(&store.source_run(
        source,
        &json!({"op": "lenses", "lenses": lenses}).to_string(),
    ))
}

fn session_overview(lens: Value) -> Value {
    let mut session = OverviewSession::default();
    session.run(
        &json!({"op": "overview", "options": {"communities": 0}, "graph": graph(), "lens": "l", "lenses": {"l": lens}}),
        1,
    )
}

#[test]
fn parent_rows_give_the_overview_the_full_paths_give() {
    let by_rows = session_overview(json!({"parents": rows(parent_of)}));
    let by_paths = session_overview(json!({"groups": paths(parent_of)}));
    assert_eq!(by_rows["ok"], true, "{by_rows}");
    assert!(by_rows["overview"]["ids"]
        .as_array()
        .unwrap()
        .iter()
        .any(|id| id == "A1"));
    assert_eq!(by_rows, by_paths);
    // With a depth cut and compressed groups too (the options read the same groups).
    for extra in [
        json!({"depth": 1}),
        json!({"options": {"compressGroups": true}}),
    ] {
        let mut a = json!({"parents": rows(parent_of)});
        let mut b = json!({"groups": paths(parent_of)});
        for (k, v) in extra.as_object().unwrap() {
            a[k] = v.clone();
            b[k] = v.clone();
        }
        assert_eq!(session_overview(a), session_overview(b), "{extra}");
    }
}

#[test]
fn lens_views_of_rows_answer_what_views_of_paths_answer_and_the_order_of_rows_is_free() {
    let store = SharedViewStore::default();
    let mut shuffled = rows(parent_of);
    shuffled["nodes"].as_array_mut().unwrap().reverse();
    shuffled["containers"].as_array_mut().unwrap().reverse();
    let source = open_source(
        &store,
        json!({"rows": {"parents": rows(parent_of)}, "shuffled": {"parents": shuffled},
               "paths": {"groups": paths(parent_of)}}),
    );
    let keys = set_lenses(&store, source, json!({}));
    assert_eq!(keys["lenses"]["rows"], keys["lenses"]["shuffled"]);
    let (a, b, c) = (
        open_lens(&store, source, "rows"),
        open_lens(&store, source, "shuffled"),
        open_lens(&store, source, "paths"),
    );
    let want = overview(&store, c);
    assert_eq!(overview(&store, a), want);
    assert_eq!(overview(&store, b), want);
}

#[test]
fn a_delta_equals_the_full_new_definition() {
    let moved = |i: usize| match i {
        3 => Some("B1"),
        4 => None,
        _ => parent_of(i),
    };
    let store = SharedViewStore::default();
    let source = open_source(&store, json!({"l": {"parents": rows(parent_of)}}));
    // n3 moves to B1, n4 leaves its container, the container A2 is renamed and C is added with n5 below.
    let mut full = rows(moved);
    full["containers"]
        .as_array_mut()
        .unwrap()
        .retain(|c| c[0] != "A2");
    full["containers"]
        .as_array_mut()
        .unwrap()
        .extend([json!(["A2", "A", "Alpha 2"]), json!(["C", "B", "Gamma"])]);
    full["nodes"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .filter(|r| r[0] == "n5")
        .for_each(|r| r[1] = json!("C"));
    let delta = json!({"nodes": [["n3", "B1"], ["n4", null], ["n5", "C"]],
        "containers": [["A2", "A", "Alpha 2"], ["C", "B", "Gamma"]]});
    let answer = set_lenses(&store, source, json!({"l": {"parentsDelta": delta}}));
    assert_eq!(answer["ok"], true, "{answer}");
    let by_delta_key = answer["lenses"]["l"].clone();
    let other = SharedViewStore::default();
    let source2 = open_source(&other, json!({"l": {"parents": full}}));
    let key2 = set_lenses(&other, source2, json!({}))["lenses"]["l"].clone();
    assert_eq!(
        by_delta_key, key2,
        "the delta's result is the full definition"
    );
    let (v1, v2) = (
        open_lens(&store, source, "l"),
        open_lens(&other, source2, "l"),
    );
    assert_eq!(overview(&store, v1), overview(&other, v2));
    // Removals: a node row and a container (once nothing is below it).
    let answer = set_lenses(
        &store,
        source,
        json!({"l": {"parentsDelta": {"removeNodes": ["n5"], "removeContainers": ["C"]}}}),
    );
    assert_eq!(answer["ok"], true, "{answer}");
}

#[test]
fn a_delta_that_does_not_make_a_lens_changes_nothing_and_says_why() {
    let store = SharedViewStore::default();
    let source = open_source(
        &store,
        json!({"l": {"parents": rows(parent_of)}, "g": {"groups": paths(parent_of)}}),
    );
    let before = set_lenses(&store, source, json!({}))["lenses"].clone();
    let refused = |lenses: Value, needle: &str| {
        let answer = set_lenses(&store, source, lenses);
        assert_eq!(answer["ok"], false, "{answer}");
        assert!(
            answer["error"].as_str().unwrap().contains(needle),
            "{answer}"
        );
        assert_eq!(set_lenses(&store, source, json!({}))["lenses"], before);
    };
    refused(
        json!({"l": {"parentsDelta": {"nodes": [["n3", "nowhere"]]}}}),
        "nowhere",
    );
    refused(
        json!({"l": {"parentsDelta": {"removeContainers": ["A"]}}}),
        "not a container",
    );
    refused(
        json!({"l": {"parentsDelta": {"containers": [["A", "A1", "Loop"]]}}}),
        "own ancestor",
    );
    refused(
        json!({"g": {"parentsDelta": {"nodes": []}}}),
        "has no parents",
    );
    refused(
        json!({"nope": {"parentsDelta": {"nodes": []}}}),
        "not registered",
    );
    refused(
        json!({"l": {"parentsDelta": {"nodes": [["n3", "A"]]}, "depth": 1}}),
        "parentsDelta",
    );
    // One refused entry stops the whole call.
    refused(
        json!({"l": {"parentsDelta": {"nodes": [["n3", "B"]]}}, "x": {"parents": {"nodes": [["n1", "zz"]]}}}),
        "zz",
    );
}

#[test]
fn definitions_that_are_not_hierarchies_are_refused_by_name() {
    let run = |lens: Value, graph: Value| {
        OverviewSession::default().run(
            &json!({"op": "overview", "options": {"communities": 0}, "graph": graph, "lens": "l", "lenses": {"l": lens}}),
            1,
        )
    };
    let error = |answer: Value, needle: &str| {
        assert_eq!(answer["ok"], false, "{answer}");
        assert!(
            answer["error"].as_str().unwrap().contains(needle),
            "{answer}"
        );
    };
    // A host container with the id of a node of the graph.
    let mut clash = rows(parent_of);
    clash["containers"]
        .as_array_mut()
        .unwrap()
        .push(json!(["n7", null, "Seven"]));
    error(run(json!({"parents": clash}), graph()), "n7");
    // A node row that is a container, a node twice, a cycle, a parent that is no container, groups beside parents.
    error(
        run(
            json!({"parents": {"nodes": [["A", null]], "containers": containers()}}),
            graph(),
        ),
        "A",
    );
    error(
        run(
            json!({"parents": {"nodes": [["n1", "A"], ["n1", "B"]], "containers": containers()}}),
            graph(),
        ),
        "n1",
    );
    error(
        run(
            json!({"parents": {"containers": [["X", "Y", "x"], ["Y", "X", "y"]]}}),
            graph(),
        ),
        "own ancestor",
    );
    error(
        run(json!({"parents": {"nodes": [["n1", "n2"]]}}), graph()),
        "n2",
    );
    error(
        run(
            json!({"parents": rows(parent_of), "groups": paths(parent_of)}),
            graph(),
        ),
        "groups and parents",
    );
}

/// The graph with a source hierarchy of its own: n10 to n19 are in n9, and n9 is in n8.
fn nested_graph() -> Value {
    let mut g = graph();
    for i in 9..20 {
        g["nodes"][i]["parentId"] = json!(format!("n{}", if i == 9 { 8 } else { 9 }));
    }
    g
}

fn plain_overview(graph: Value) -> Value {
    OverviewSession::default().run(
        &json!({"op": "overview", "options": {"communities": 0}, "graph": graph}),
        1,
    )
}

#[test]
fn rows_replace_the_graphs_parent_id_in_their_lens_only() {
    let lens = json!({"parents": rows(parent_of)});
    let ask = |graph: Value| {
        OverviewSession::default().run(
            &json!({"op": "overview", "options": {"communities": 0}, "graph": graph, "lens": "l", "lenses": {"l": lens.clone()}}),
            1,
        )
    };
    // Beside a `parentId`: the answer of the same hierarchy on a graph without it (a node without a row is at the top).
    let want = ask(graph());
    assert_eq!(want["ok"], true, "{want}");
    assert_eq!(ask(nested_graph()), want);
    // Through a source: the lens view gives that answer; the source's graph and a request without the lens keep the `parentId`.
    let store = SharedViewStore::default();
    let opened =
        parse(&store.open_source(
            &json!({"graph": nested_graph(), "lenses": {"l": lens.clone()}}).to_string(),
        ));
    let source = opened["source"].as_u64().unwrap();
    let view = open_lens(&store, source, "l");
    assert_eq!(overview(&store, view), want);
    assert_ne!(plain_overview(nested_graph()), plain_overview(graph()));
    // A plain view of the source still has the source hierarchy.
    let plain_view = parse(&store.open_view(source, &json!({"limit": 50}).to_string()));
    let details = parse(&store.view_run(
        plain_view["view"].as_u64().unwrap(),
        &json!({"op": "details", "nodeId": "n10"}).to_string(),
    ));
    assert!(details.to_string().contains("n9"), "{details}");
}

#[test]
fn the_rules_that_read_the_hierarchy_read_the_lens_hierarchy_not_the_graphs_parent_id() {
    let lens = json!({"parents": rows(parent_of)});
    for options in [
        json!({"communities": 0, "colorBy": "depth:1"}),
        json!({"communities": 0, "colorBy": "depth:0"}),
        json!({"communities": 0, "naming": "parent", "purity": true}),
        json!({"communities": 0, "naming": "property:parentId", "purity": true}),
        json!({"communities": 0, "naming": "parent", "colorBy": "kind"}),
    ] {
        let ask = |graph: Value| {
            OverviewSession::default().run(
                &json!({"op": "overview", "options": options, "graph": graph, "lens": "l", "lenses": {"l": lens.clone()}}),
                1,
            )
        };
        let want = ask(graph());
        assert_eq!(want["ok"], true, "{options}: {want}");
        assert_eq!(ask(nested_graph()), want, "{options}");
    }
    // The colours really are the lens's: nodes in Alpha and Beta get different ones by depth 1.
    let colored = OverviewSession::default().run(
        &json!({"op": "overview", "options": {"communities": 0, "colorBy": "depth:1"}, "graph": nested_graph(), "lens": "l", "lenses": {"l": lens}}),
        1,
    );
    assert!(colored["overview"]["colors"].is_object(), "{colored}");
    assert!(colored.to_string().contains("A1") || colored.to_string().contains("\"A\""));
}

#[test]
fn a_container_with_the_id_of_a_node_is_refused_when_the_lens_is_registered() {
    let store = SharedViewStore::default();
    let source = open_source(&store, json!({}));
    let mut clash = rows(parent_of);
    clash["containers"]
        .as_array_mut()
        .unwrap()
        .push(json!(["n7", null, "Seven"]));
    for lens in [
        json!({"parents": clash.clone()}),
        // With a subgraph that leaves n7 out: still the whole graph's ids.
        json!({"parents": clash.clone(), "subgraph": {"seeds": {"subtree": "n0"}}}),
    ] {
        let answer = set_lenses(&store, source, json!({"c": lens}));
        assert_eq!(answer["ok"], false, "{answer}");
        assert!(answer["error"].as_str().unwrap().contains("n7"), "{answer}");
    }
    // A delta that adds one, and a source opened with one.
    set_lenses(&store, source, json!({"l": {"parents": rows(parent_of)}}));
    let answer = set_lenses(
        &store,
        source,
        json!({"l": {"parentsDelta": {"containers": [["n9", null, "Nine"]]}}}),
    );
    assert_eq!(answer["ok"], false, "{answer}");
    assert!(answer["error"].as_str().unwrap().contains("n9"), "{answer}");
    let opened =
        parse(&store.open_source(
            &json!({"graph": graph(), "lenses": {"c": {"parents": clash}}}).to_string(),
        ));
    assert_eq!(opened["ok"], false, "{opened}");
}

#[test]
fn a_delta_is_refused_for_an_id_given_twice_and_a_null_parent_is_no_row() {
    let store = SharedViewStore::default();
    let source = open_source(&store, json!({"l": {"parents": rows(parent_of)}}));
    for delta in [
        json!({"nodes": [["n3", "A"], ["n3", "B"]]}),
        json!({"containers": [["C", null, "c"], ["C", null, "d"]]}),
    ] {
        let answer = set_lenses(&store, source, json!({"l": {"parentsDelta": delta}}));
        assert_eq!(answer["ok"], false, "{answer}");
        assert!(
            answer["error"].as_str().unwrap().contains("two"),
            "{answer}"
        );
    }
    // `[n, null]` and no row are one hierarchy: one key, whether given in full or by a delta.
    let key_of = |lens: Value| {
        let other = SharedViewStore::default();
        let s = open_source(&other, json!({"l": lens}));
        set_lenses(&other, s, json!({}))["lenses"]["l"].clone()
    };
    let none = |i: usize| if i == 3 { None } else { parent_of(i) };
    let null_row = |i: usize| if i == 3 { None } else { parent_of(i) };
    let mut without = rows(none);
    without["nodes"]
        .as_array_mut()
        .unwrap()
        .retain(|r| r[0] != "n3");
    assert_eq!(
        key_of(json!({"parents": rows(null_row)})),
        key_of(json!({"parents": without}))
    );
    let by_delta = set_lenses(
        &store,
        source,
        json!({"l": {"parentsDelta": {"nodes": [["n3", null]]}}}),
    );
    assert_eq!(
        by_delta["lenses"]["l"],
        key_of(json!({"parents": rows(none)})),
        "{by_delta}"
    );
}

#[test]
fn open_views_keep_their_definition_until_they_are_opened_again() {
    let store = SharedViewStore::default();
    let source = open_source(&store, json!({"l": {"parents": rows(parent_of)}}));
    let revision =
        parse(&store.source_run(source, &json!({"op": "lenses", "lenses": {}}).to_string()))
            ["sourceRevision"]
            .clone();
    let open = open_lens(&store, source, "l");
    let first = overview(&store, open);
    let answer = set_lenses(
        &store,
        source,
        json!({"l": {"parentsDelta": {"nodes": [["n3", "B1"], ["n4", "B1"]]}}}),
    );
    assert_eq!(answer["ok"], true, "{answer}");
    // No revision, no new graph; the view that is open still draws its own definition, and a view opened now follows the delta.
    assert_eq!(answer["sourceRevision"], revision);
    assert_eq!(overview(&store, open), first);
    let reopened = open_lens(&store, source, "l");
    let again = overview(&store, reopened);
    assert_ne!(again, first, "the moved nodes are drawn elsewhere");
    let moved = |i: usize| match i {
        3 | 4 => Some("B1"),
        _ => parent_of(i),
    };
    let mut want = OverviewSession::default();
    let want = want.run(
        &json!({"op": "overview", "options": {"communities": 0}, "graph": graph(), "lens": "l", "lenses": {"l": {"groups": paths(moved)}}}),
        1,
    );
    assert_eq!(again, want);
}

#[test]
fn opening_a_parent_rows_lens_does_not_take_the_source_again_and_closing_it_frees_its_memory() {
    let store = SharedViewStore::default();
    let source = open_source(&store, json!({"l": {"parents": rows(parent_of)}}));
    let (source_bytes, _) = store.weights(source, None);
    let idle = store.bytes();
    let view = open_lens(&store, source, "l");
    overview(&store, view);
    let drawn = store.bytes();
    assert!(drawn > idle);
    assert_eq!(
        store.weights(source, Some(view)).0,
        source_bytes,
        "the source is as it was"
    );
    assert!(store.close_view(view));
    assert_eq!(store.bytes(), idle, "closing the view frees what it held");
    assert_eq!(store.weights(source, None).0, source_bytes);
}
