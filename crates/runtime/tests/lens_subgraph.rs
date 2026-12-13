//! ADR 0050 (proposed), step 1, provisional (#657): the key `subgraph` of a lens, `{seeds, expand?}`. Requests and answers through
//! `dispatch` and an overview session; the expected members come from a brute-force evaluation on the whole graph in this file (not
//! the engine's code). The explorer's case (#706): a lens over the persons of a graph of persons, institutions, awards and fields
//! answers an overview without a node of another kind and with the edges among the persons only.
//!
//! Seeds of a `query` need the cargo feature `query`. Not yet (and refused with a reason): `community` and `search` seeds, set
//! operations, and the evaluation on a scope session with a token that names the expression.
use arqlet_runtime::overview::OverviewSession;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

fn call(request: Value) -> Value {
    serde_json::from_str(&arqlet_runtime::dispatch(&request.to_string())).unwrap()
}

fn node(id: &str, kind: &str, parent: Option<&str>) -> Value {
    json!({"id": id, "kind": kind, "label": id, "parentId": parent})
}

fn edge(id: &str, kind: &str, s: &str, t: &str) -> Value {
    json!({"id": id, "kind": kind, "source": s, "target": t})
}

/// Persons with a cycle (p1 p2 p3), a parallel edge, a self-loop and a person in a group; institutions and an award and a field
/// that the persons are tied to. Enough nodes that the default lens does not collapse anything.
fn graph() -> Value {
    json!({
        "nodes": [
            node("g", "group", None), node("p1", "person", Some("g")), node("p2", "person", Some("g")),
            node("p3", "person", None), node("p4", "person", None), node("p5", "person", None), node("p6", "person", None),
            node("i1", "institution", None), node("i2", "institution", None),
            node("w1", "award", None), node("f1", "field", None),
        ],
        "edges": [
            edge("c12", "cites", "p1", "p2"), edge("c12b", "cites", "p1", "p2"), edge("c23", "cites", "p2", "p3"),
            edge("c31", "cites", "p3", "p1"), edge("c44", "cites", "p4", "p4"), edge("c45", "cites", "p4", "p5"),
            edge("m1", "memberOf", "p1", "i1"), edge("m2", "memberOf", "p2", "i1"), edge("m3", "memberOf", "p4", "i2"),
            edge("m4", "memberOf", "p6", "i2"), edge("a1", "won", "p3", "w1"), edge("a2", "won", "i1", "w1"),
            edge("s1", "studies", "p1", "f1"), edge("s2", "studies", "p5", "f1"), edge("i12", "partOf", "i1", "i2"),
        ]
    })
}

fn lens(subgraph: Value) -> Value {
    json!({"subgraph": subgraph})
}

fn overview_request(graph: &Value, lens: Value) -> Value {
    json!({"op": "overview", "graph": graph, "lens": "x", "lenses": {"x": lens},
        "options": {"communities": 0}, "edgeIds": true})
}

fn ids_of(answer: &Value) -> BTreeSet<String> {
    answer["overview"]["ids"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i.as_str().unwrap().to_string())
        .collect()
}

fn edge_ids_of(answer: &Value) -> BTreeSet<String> {
    answer["overview"]["edgeIds"]
        .as_array()
        .map(|l| l.iter().map(|i| i.as_str().unwrap().to_string()).collect())
        .unwrap_or_default()
}

fn set(items: &[&str]) -> BTreeSet<String> {
    items.iter().map(|s| s.to_string()).collect()
}

/// The members of a rule, straight from the whole graph: breadth first by level over the allowed edges, to nodes of the kinds
/// allowed, within `limit` added (candidates of a level in id order), and the edges among the members.
fn brute(
    g: &Value,
    seeds: &[&str],
    hops: usize,
    node_kinds: Option<&[&str]>,
    limit: Option<usize>,
) -> (BTreeSet<String>, BTreeSet<String>) {
    let kind: BTreeMap<&str, &str> = g["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| (n["id"].as_str().unwrap(), n["kind"].as_str().unwrap()))
        .collect();
    let edges = g["edges"].as_array().unwrap();
    let mut members: BTreeSet<String> = seeds.iter().map(|s| s.to_string()).collect();
    let mut level = members.clone();
    let mut added = 0usize;
    for _ in 0..hops {
        let mut found: BTreeSet<String> = BTreeSet::new();
        for e in edges {
            let (s, t) = (e["source"].as_str().unwrap(), e["target"].as_str().unwrap());
            for (from, to) in [(s, t), (t, s)] {
                if level.contains(from)
                    && !members.contains(to)
                    && node_kinds.is_none_or(|k| k.contains(&kind[to]))
                {
                    found.insert(to.to_string());
                }
            }
        }
        let room = limit.map_or(usize::MAX, |l| l - added);
        let taken: BTreeSet<String> = found.into_iter().take(room).collect();
        added += taken.len();
        members.extend(taken.iter().cloned());
        level = taken;
    }
    let inner = edges
        .iter()
        .filter(|e| {
            members.contains(e["source"].as_str().unwrap())
                && members.contains(e["target"].as_str().unwrap())
        })
        .map(|e| e["id"].as_str().unwrap().to_string())
        .collect();
    (members, inner)
}

const PERSONS: &str = "MATCH (n) WHERE n.kind = 'person' RETURN n";
const INSTITUTIONS: &str = "MATCH (n) WHERE n.kind = 'institution' RETURN n";

// The explorer's case: a lens over the persons only.
#[cfg(feature = "query")]
#[test]
fn a_lens_over_the_persons_holds_no_node_of_another_kind_and_the_edges_among_them() {
    let g = graph();
    let answer = call(overview_request(
        &g,
        lens(json!({"seeds": {"query": PERSONS}, "expand": {"hops": 0}})),
    ));
    assert_eq!(answer["ok"], true, "{answer}");
    let (members, edges) = brute(&g, &["p1", "p2", "p3", "p4", "p5", "p6"], 0, None, None);
    assert_eq!(ids_of(&answer), members);
    assert_eq!(edge_ids_of(&answer), edges);
    // The cycle, the parallel edge and the self-loop stay; no edge to an institution, an award or a field.
    assert_eq!(edges, set(&["c12", "c12b", "c23", "c31", "c44", "c45"]));
    assert_eq!(
        answer["overview"]["subgraph"]["members"], 6,
        "{}",
        answer["overview"]["subgraph"]
    );
    assert_eq!(answer["overview"]["subgraph"]["edges"], 6);
}

// Institutions plus the persons around them: `nodeKinds` selects which kinds an expansion enters.
#[cfg(feature = "query")]
#[test]
fn institutions_plus_their_persons_by_node_kinds() {
    let g = graph();
    let answer = call(overview_request(
        &g,
        lens(
            json!({"seeds": {"query": INSTITUTIONS}, "expand": {"hops": 1, "nodeKinds": ["person"]}}),
        ),
    ));
    assert_eq!(answer["ok"], true, "{answer}");
    let (members, edges) = brute(&g, &["i1", "i2"], 1, Some(&["person"]), None);
    assert_eq!(ids_of(&answer), members);
    assert_eq!(edge_ids_of(&answer), edges);
    assert!(!ids_of(&answer).contains("w1") && !ids_of(&answer).contains("f1"));
    assert!(edges.contains("i12") && edges.contains("m4"));
}

#[test]
fn a_subtree_seed_with_an_expansion() {
    let g = graph();
    let answer = call(overview_request(
        &g,
        lens(
            json!({"seeds": {"subtree": "g"}, "expand": {"hops": 1, "nodeKinds": ["person", "institution"]}}),
        ),
    ));
    assert_eq!(answer["ok"], true, "{answer}");
    let (members, edges) = brute(
        &g,
        &["g", "p1", "p2"],
        1,
        Some(&["person", "institution"]),
        None,
    );
    assert_eq!(ids_of(&answer), members);
    assert_eq!(edge_ids_of(&answer), edges);
    // Without `expand` the members are the seeds: the group and its children.
    let seeds_only = call(overview_request(
        &g,
        lens(json!({"seeds": {"subtree": "g"}})),
    ));
    assert_eq!(ids_of(&seeds_only), set(&["g", "p1", "p2"]));
    assert_eq!(edge_ids_of(&seeds_only), set(&["c12", "c12b"]));
}

#[test]
fn a_limit_is_reported_apart_and_the_members_do_not_depend_on_the_order_of_the_nodes() {
    let g = graph();
    let lens_of = || lens(json!({"seeds": {"subtree": "g"}, "expand": {"hops": 2, "limit": 3}}));
    let answer = call(overview_request(&g, lens_of()));
    assert_eq!(answer["ok"], true, "{answer}");
    let (members, edges) = brute(&g, &["g", "p1", "p2"], 2, None, Some(3));
    assert_eq!(ids_of(&answer), members);
    assert_eq!(edge_ids_of(&answer), edges);
    let report = &answer["overview"]["subgraph"];
    assert_eq!(report["bound"]["limit"], 3, "{report}");
    assert_eq!(report["bound"]["reached"], true);
    assert!(report["bound"]["left"].as_u64().unwrap() > 0);
    assert_eq!(report["q"].as_str().unwrap().len(), 16);
    // The same graph with its nodes and edges in another order: the same members, the same report.
    let mut shuffled = g.clone();
    shuffled["nodes"].as_array_mut().unwrap().reverse();
    shuffled["edges"].as_array_mut().unwrap().reverse();
    let again = call(overview_request(&shuffled, lens_of()));
    assert_eq!(ids_of(&again), members);
    assert_eq!(
        again["overview"]["subgraph"],
        answer["overview"]["subgraph"]
    );
}

#[test]
fn the_hash_names_the_expression() {
    let g = graph();
    let q = |sub: Value| call(overview_request(&g, lens(sub)))["overview"]["subgraph"]["q"].clone();
    let a = q(json!({"seeds": {"subtree": "g"}, "expand": {"hops": 1}}));
    assert_eq!(
        a,
        q(json!({"seeds": {"subtree": "g"}, "expand": {"hops": 1}}))
    );
    assert_ne!(
        a,
        q(json!({"seeds": {"subtree": "g"}, "expand": {"hops": 2}}))
    );
    assert_ne!(
        a,
        q(json!({"seeds": {"subtree": "g"}, "expand": {"hops": 1, "nodeKinds": ["person"]}}))
    );
}

#[test]
fn switching_the_grouping_keeps_the_members_and_a_lens_without_a_subgraph_is_the_whole_graph() {
    let g = graph();
    let sub = json!({"seeds": {"subtree": "g"}, "expand": {"hops": 1}});
    let groups = json!({"p1": ["team"], "p2": ["team"], "p3": ["team"]});
    let mut grouped = lens(sub.clone());
    grouped["groups"] = groups;
    let plain = call(overview_request(&g, lens(sub)));
    let with_groups = call(overview_request(&g, grouped));
    assert_eq!(with_groups["ok"], true, "{with_groups}");
    // The group is a node of the overview besides the members.
    let members: BTreeSet<String> = ids_of(&with_groups)
        .into_iter()
        .filter(|i| !i.starts_with("group:"))
        .collect();
    assert_eq!(members, ids_of(&plain));
    // No subgraph: every node.
    let whole = call(overview_request(&g, json!({"options": {}})));
    assert_eq!(ids_of(&whole).len(), 11);
    assert!(whole["overview"].get("subgraph").is_none());
}

// A session: the same answer as the stateless request, and a request without the subgraph is the whole graph again (no hierarchy of
// the members is reused for it).
#[test]
fn a_session_answers_as_the_stateless_request_and_forgets_the_subgraph_with_the_lens() {
    let g = graph();
    let lenses = json!({
        "sub": {"subgraph": {"seeds": {"subtree": "g"}, "expand": {"hops": 1}}},
        "all": {"options": {}},
    });
    let mut session = OverviewSession::default();
    let first = session.run(
        &json!({"graph": g, "lenses": lenses, "lens": "sub", "options": {"communities": 0}, "edgeIds": true}),
        1,
    );
    assert_eq!(first["ok"], true, "{first}");
    let stateless = call(overview_request(
        &g,
        lens(json!({"seeds": {"subtree": "g"}, "expand": {"hops": 1}})),
    ));
    assert_eq!(first["overview"], stateless["overview"]);
    let again = session.run(
        &json!({"lens": "sub", "options": {"communities": 0}, "edgeIds": true}),
        1,
    );
    assert_eq!(again["overview"]["ids"], first["overview"]["ids"]);
    let all = session.run(
        &json!({"lens": "all", "options": {"communities": 0}, "edgeIds": true}),
        1,
    );
    assert_eq!(all["ok"], true, "{all}");
    assert_eq!(ids_of(&all).len(), 11);
    assert!(all["overview"].get("subgraph").is_none());
    let back = session.run(
        &json!({"lens": "sub", "options": {"communities": 0}, "edgeIds": true}),
        1,
    );
    assert_eq!(back["overview"]["ids"], first["overview"]["ids"]);
}

#[test]
fn what_the_form_does_not_take_is_refused_with_a_reason() {
    let g = graph();
    let refused = |sub: Value, needle: &str| {
        let answer = call(overview_request(&g, lens(sub.clone())));
        assert_eq!(answer["ok"], false, "{sub}: {answer}");
        let message = answer["error"].as_str().unwrap();
        assert!(message.contains(needle), "{sub}: {message}");
    };
    refused(
        json!({"seeds": {"community": "c1"}}),
        "later steps of ADR 0050",
    );
    refused(
        json!({"seeds": {"search": {"mode": "keyword", "text": "x"}}}),
        "later steps of ADR 0050",
    );
    refused(json!({"union": []}), "set operation");
    refused(json!({"seeds": {"subtree": "g"}, "where": {}}), "no key");
    refused(
        json!({"seeds": {"subtree": "g"}, "expand": {"depth": 2}}),
        "no key",
    );
    refused(
        json!({"seeds": {"subtree": "g"}, "expand": {"hops": 17}}),
        "limit",
    );
    refused(json!({"expand": {"hops": 1}}), "needs seeds");
    // A subgraph given twice (the lens and the request) is refused, not merged.
    let mut twice = overview_request(&g, lens(json!({"seeds": {"subtree": "g"}})));
    twice["subgraph"] = json!({"seeds": {"subtree": "p3"}});
    let answer = call(twice);
    assert_eq!(answer["ok"], false, "{answer}");
    assert!(
        answer["error"].as_str().unwrap().contains("subgraph"),
        "{answer}"
    );
}

// A lens view of a shared source answers what a session with that lens answers (the subgraph is evaluated over the source's graph).
#[test]
fn a_lens_view_answers_what_a_session_answers() {
    use arqlet_runtime::shared_views::SharedViewStore;
    let g = graph();
    let lenses = json!({"sub": {"subgraph": {"seeds": {"subtree": "g"}, "expand": {"hops": 1, "nodeKinds": ["person"]}}}});
    let store = SharedViewStore::default();
    let opened: Value = serde_json::from_str(
        &store.open_source(&json!({"graph": g, "lenses": lenses}).to_string()),
    )
    .unwrap();
    assert_eq!(opened["ok"], true, "{opened}");
    let source = opened["source"].as_u64().unwrap();
    let view: Value =
        serde_json::from_str(&store.open_view(source, &json!({"lens": "sub"}).to_string()))
            .unwrap();
    assert_eq!(view["ok"], true, "{view}");
    let request = json!({"op": "overview", "options": {"communities": 0}, "edgeIds": true});
    let got: Value =
        serde_json::from_str(&store.view_run(view["view"].as_u64().unwrap(), &request.to_string()))
            .unwrap();
    assert_eq!(got["ok"], true, "{got}");
    let mut wanted = request.clone();
    wanted["graph"] = g.clone();
    wanted["lenses"] = lenses;
    wanted["lens"] = json!("sub");
    let want = OverviewSession::default().run(&wanted, 1);
    assert_eq!(got["overview"], want["overview"]);
    assert_eq!(ids_of(&got), set(&["g", "p1", "p2", "p3"]));
    // A lens the engine cannot read is refused when the source registers it.
    let refused: Value = serde_json::from_str(
        &SharedViewStore::default().open_source(
            &json!({"graph": g, "lenses": {"bad": {"subgraph": {"seeds": {"community": "c"}}}}})
                .to_string(),
        ),
    )
    .unwrap();
    assert_eq!(refused["ok"], false, "{refused}");
}

// #740: a session keeps the restricted graph and what is derived from it, keyed by the expression's hash and the graph it was
// restricted from.
fn sub_a() -> Value {
    json!({"seeds": {"subtree": "g"}, "expand": {"hops": 1}})
}

fn sub_b() -> Value {
    json!({"seeds": {"subtree": "p4"}, "expand": {"hops": 1}})
}

fn session_request(lens_name: &str) -> Value {
    json!({"lens": lens_name, "options": {"communities": 0}, "edgeIds": true})
}

fn first_request(g: &Value, lens_name: &str) -> Value {
    let mut r = session_request(lens_name);
    r["graph"] = g.clone();
    r["lenses"] =
        json!({"a": {"subgraph": sub_a()}, "b": {"subgraph": sub_b()}, "all": {"options": {}}});
    r
}

fn stateless(g: &Value, sub: Value) -> Value {
    call(overview_request(g, lens(sub)))
}

#[test]
fn the_same_subgraph_lens_twice_hits_the_result_cache_and_reuses_the_restriction() {
    let g = graph();
    let mut session = OverviewSession::default();
    let first = session.run(&first_request(&g, "a"), 1);
    assert_eq!(first["ok"], true, "{first}");
    assert_eq!(session.result_cache_stats().1, 0);
    assert_eq!(session.subgraph_cache_stats(), (0, 1));
    let second = session.run(&session_request("a"), 1);
    assert_eq!(second["ok"], true, "{second}");
    assert_eq!(second["overview"], first["overview"]);
    assert_eq!(first["overview"], stateless(&g, sub_a())["overview"]);
    assert_eq!(
        session.result_cache_stats().1,
        1,
        "the second request hits the cache"
    );
    assert_eq!(session.subgraph_cache_stats(), (1, 1));
}

#[test]
fn another_expression_a_revision_and_no_subgraph_each_answer_as_the_stateless_request() {
    let g = graph();
    let mut session = OverviewSession::default();
    let a = session.run(&first_request(&g, "a"), 1);
    let b = session.run(&session_request("b"), 1);
    let all = session.run(&session_request("all"), 1);
    let a_again = session.run(&session_request("a"), 1);
    assert_eq!(a["overview"], stateless(&g, sub_a())["overview"]);
    assert_eq!(b["overview"], stateless(&g, sub_b())["overview"]);
    assert_ne!(a["overview"]["ids"], b["overview"]["ids"]);
    assert_eq!(ids_of(&all).len(), 11);
    assert!(all["overview"].get("subgraph").is_none());
    assert_eq!(a_again["overview"], a["overview"]);
    // A new revision of the graph (a person more in the group): the old restriction is not served.
    let mut g2 = g.clone();
    g2["nodes"]
        .as_array_mut()
        .unwrap()
        .push(node("p7", "person", Some("g")));
    g2["edges"]
        .as_array_mut()
        .unwrap()
        .push(edge("c17", "cites", "p1", "p7"));
    let mut request = session_request("a");
    request["graph"] = g2.clone();
    let revised = session.run(&request, 1);
    assert_eq!(revised["overview"], stateless(&g2, sub_a())["overview"]);
    assert!(ids_of(&revised).contains("p7"));
    assert_eq!(
        session.run(&session_request("a"), 1)["overview"],
        revised["overview"]
    );
}

#[test]
fn switching_only_the_grouping_reuses_the_restriction() {
    let g = graph();
    let mut session = OverviewSession::default();
    let plain = session.run(&first_request(&g, "a"), 1);
    assert_eq!(session.subgraph_cache_stats(), (0, 1));
    let groups = json!({"p1": ["team"], "p2": ["team"]});
    let mut grouped = session_request("a");
    grouped["lenses"] = json!({"a": {"subgraph": sub_a(), "groups": groups}});
    let with_groups = session.run(&grouped, 1);
    assert_eq!(with_groups["ok"], true, "{with_groups}");
    assert_eq!(
        session.subgraph_cache_stats(),
        (1, 1),
        "the restriction is reused"
    );
    let mut expected = lens(sub_a());
    expected["groups"] = groups;
    assert_eq!(
        with_groups["overview"],
        call(overview_request(&g, expected))["overview"]
    );
    assert_ne!(with_groups["overview"]["ids"], plain["overview"]["ids"]);
}

#[test]
fn a_node_budget_cuts_a_subgraph_lens_and_answers_as_the_stateless_request() {
    let g = graph();
    let sub = json!({"seeds": {"subtree": "g"}, "expand": {"hops": 2}});
    let whole = call(overview_request(&g, lens(sub.clone())));
    assert!(ids_of(&whole).len() > 3, "{whole}");
    let mut request = overview_request(&g, lens(sub));
    request["nodeBudget"] = json!(3);
    request.as_object_mut().unwrap().remove("edgeIds");
    let cut = call(request.clone());
    assert_eq!(cut["ok"], true, "{cut}");
    assert!(ids_of(&cut).len() <= 3, "{cut}");
    assert!(!ids_of(&cut).is_empty());
    // No node of the whole graph outside the members, and a session gives the same cut, also from its caches.
    let shown: BTreeSet<String> = ids_of(&cut)
        .into_iter()
        .filter(|i| i != "cut:rest")
        .collect();
    assert!(shown.is_subset(&ids_of(&whole)), "{shown:?}");
    assert!(ids_of(&cut).contains("cut:rest"), "{cut}");
    let mut session = OverviewSession::default();
    let s1 = session.run(&request, 1);
    let mut again = request.clone();
    again.as_object_mut().unwrap().remove("graph");
    let s2 = session.run(&again, 1);
    // The layout version counts the session's answers; the rest is the same.
    let bare = |a: &Value| {
        let mut o = a["overview"].clone();
        o.as_object_mut().unwrap().remove("version");
        o
    };
    assert_eq!(bare(&s1), bare(&cut));
    assert_eq!(bare(&s2), bare(&cut));
}
