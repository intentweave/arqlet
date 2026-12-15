//! ADR 0048 stage 2, PR 4: `expand` and `overlay::build` are generic over `GraphRead`. The expected answer of each is the one on
//! the flat graph (the baseline and oracle); the same call on the `CompactGraph` built from it must give the same answer, round
//! by round (a demand, a refusal and an accepted expansion alike), on a graph with a cycle, a self-loop, parallel edges and a
//! containment tree.
use super::*;
use arqlet_model::compact::CompactGraph;

fn source() -> Value {
    let node = |id: &str, kind: &str, parent: Option<&str>| {
        let mut n = json!({"id": id, "kind": kind, "label": id});
        if let Some(p) = parent {
            n["parentId"] = json!(p);
        }
        n
    };
    let edge = |id: &str, s: &str, t: &str, kind: &str| json!({"id": id, "kind": kind, "source": s, "target": t});
    json!({
        "nodes": [
            node("root", "module", None),
            node("a", "fn", Some("root")),
            node("b", "fn", Some("root")),
            node("c", "fn", Some("sub")),
            node("sub", "module", Some("root")),
            node("d", "sig", Some("c")),
            node("e", "fn", None),
            node("f", "sig", None),
            node("g", "fn", None),
        ],
        "edges": [
            edge("ab", "a", "b", "calls"),
            edge("bc", "b", "c", "calls"),
            edge("cd", "c", "d", "calls"),
            edge("de", "d", "e", "calls"),
            edge("ea", "e", "a", "calls"),
            edge("ee", "e", "e", "calls"),
            edge("ab2", "a", "b", "uses"),
            edge("ab3", "a", "b", "calls"),
            edge("ef", "e", "f", "uses"),
            edge("fg", "f", "g", "calls"),
        ],
    })
}

fn blocks_for(demand: &Value, revision: u64) -> Vec<Value> {
    let answer: Value = serde_json::from_str(&crate::dispatch(
        &json!({"op": "referenceBlocks", "graph": source(), "revision": revision,
            "demands": demand["demand"]["blocks"]})
        .to_string(),
    ))
    .unwrap();
    answer["blocks"].as_array().unwrap().clone()
}

/// Opens `scope` on the source (answering demands from the reference adapter): its record and its member graph.
fn open(scope: Value) -> (PartialScope, Graph) {
    let mut blocks: Vec<Value> = Vec::new();
    for round in 0..20 {
        let request = json!({"op": "openScope", "open": true, "revision": 7, "scope": scope,
            "blocks": blocks, "round": round});
        let answer = open_scope_capped(&request, &Cap::default(), None);
        if answer["error"] == "demand" {
            blocks.extend(blocks_for(&answer, 7));
            continue;
        }
        assert_eq!(answer["ok"], true, "{answer}");
        let graph: Graph = serde_json::from_value(answer["graph"].clone()).unwrap();
        return (partial_of(&answer).unwrap(), graph);
    }
    panic!("the demand never ended");
}

fn compact(g: &Graph) -> CompactGraph {
    CompactGraph::build(&g.nodes, &g.edges).unwrap()
}

/// What an expansion decided, as comparable JSON.
fn shown(r: &Result<expand::Outcome, Value>) -> Value {
    match r {
        Err(v) => json!({"err": v}),
        Ok(expand::Outcome::Nothing) => json!("nothing"),
        Ok(expand::Outcome::Expanded(e)) => shown_merge(e),
    }
}

fn shown_merge(e: &expand::Expanded) -> Value {
    json!({
        "partial": serde_json::to_value(&e.partial).unwrap(),
        "nodes": e.nodes, "edges": e.edges, "reparent": e.reparent, "at": e.at,
        "remove": e.remove, "orphan": e.orphan, "page": e.page,
        "size": e.size.map(|s| s.json()),
    })
}

/// Runs `request` through the demand protocol on the flat and on the compact members, asserting equal answers in every round.
/// Returns the final answer (so a test can assert that it was an expansion, not only that both agree).
fn both(partial: &PartialScope, members: &Graph, request: Value) -> Value {
    let compact = compact(members);
    let mut blocks: Vec<Value> = Vec::new();
    for round in 0..20 {
        let mut r = request.clone();
        r["blocks"] = json!(blocks);
        r["round"] = json!(round);
        let flat = shown(&expand::expand(partial, members, &r));
        let other = shown(&expand::expand(partial, &compact, &r));
        assert_eq!(flat, other, "round {round} of {request}");
        if flat["err"]["error"] == "demand" {
            blocks.extend(blocks_for(&flat["err"], 7));
            continue;
        }
        return flat;
    }
    panic!("the demand never ended");
}

#[test]
fn expand_on_a_compact_graph_equals_the_flat_one() {
    // A neighbourhood, grown by hops and from a named node; a refused request (a stale store revision).
    let (partial, members) = open(json!({"kind": "neighbourhood", "anchors": ["a"], "hops": 1}));
    let grown = both(&partial, &members, json!({"moreHops": 2}));
    assert!(grown["partial"].is_object(), "{grown}");
    assert!(!grown["nodes"].as_array().unwrap().is_empty());
    both(&partial, &members, json!({"at": ["e"], "hops": 1}));
    let stale = both(
        &partial,
        &members,
        json!({"moreHops": 1, "storeRevision": 99}),
    );
    assert_eq!(stale["err"]["error"], "stale", "{stale}");

    // A subtree, deeper.
    let (partial, members) = open(json!({"kind": "subtree", "root": "root", "depth": 1}));
    let deeper = both(&partial, &members, json!({"moreDepth": 1}));
    assert!(deeper["partial"].is_object(), "{deeper}");

    // A labels scope: one kind more.
    let (partial, members) = open(json!({"kind": "labels", "kinds": ["module"]}));
    let more = both(&partial, &members, json!({"moreKinds": ["fn"]}));
    assert!(more["partial"].is_object(), "{more}");

    // Nothing to add: the traversal reaches no new node.
    let (partial, members) = open(json!({"kind": "neighbourhood", "anchors": ["a"], "hops": 9}));
    let nothing = both(&partial, &members, json!({"moreHops": 1}));
    assert_eq!(nothing, json!("nothing"));
}

#[cfg(feature = "query")]
#[test]
fn overlay_build_on_a_compact_graph_equals_the_flat_one() {
    let show = |r: &Result<overlay::Overlay, Value>| match r {
        Err(v) => json!({"err": v}),
        Ok(o) => json!({
            "graph": serde_json::to_value(&o.graph).unwrap(), "open": o.ends.open, "absent": o.ends.absent,
            "outsideNodes": o.outside_nodes, "outsideEdges": o.outside_edges,
            "loaded": [o.loaded_nodes, o.loaded_edges],
        }),
    };
    for scope in [
        json!({"kind": "neighbourhood", "anchors": ["a"], "hops": 1}),
        json!({"kind": "subtree", "root": "sub"}),
    ] {
        let (partial, members) = open(scope);
        let compact = compact(&members);
        // The members alone, then with the blocks of the open ends, then a stale request.
        let alone = json!({"blocks": [], "round": 0});
        let flat = overlay::build(&partial, &members, || members.shell(), &alone);
        let other = overlay::build(&partial, &compact, || members.shell(), &alone);
        assert_eq!(show(&flat), show(&other));
        let open: Vec<String> = flat.unwrap().ends.open.into_iter().collect();
        assert!(!open.is_empty(), "the scope has open ends");
        let demand =
            json!({"demand": {"blocks": [{"on": "adjacency", "ids": open, "direction": "both"}]}});
        let loaded = json!({"blocks": blocks_for(&demand, 7), "round": 1});
        let flat = overlay::build(&partial, &members, || members.shell(), &loaded);
        let other = overlay::build(&partial, &compact, || members.shell(), &loaded);
        assert!(flat.is_ok());
        assert_eq!(show(&flat), show(&other));
        let stale = json!({"storeRevision": 99});
        let flat = overlay::build(&partial, &members, || members.shell(), &stale);
        let other = overlay::build(&partial, &compact, || members.shell(), &stale);
        assert!(flat.is_err());
        assert_eq!(show(&flat), show(&other));
    }
}

/// The accepted expansion of `request` on the flat members (answering the demands), as the session holds it before it makes room.
fn expansion(partial: &PartialScope, members: &Graph, request: &Value) -> expand::Expanded {
    let mut blocks: Vec<Value> = Vec::new();
    for round in 0..20 {
        let mut r = request.clone();
        r["blocks"] = json!(blocks);
        r["round"] = json!(round);
        match expand::expand(partial, members, &r) {
            Ok(expand::Outcome::Expanded(e)) => return *e,
            Err(v) if v["error"] == "demand" => blocks.extend(blocks_for(&v, 7)),
            other => panic!("{}", shown(&other)),
        }
    }
    panic!("the demand never ended");
}

/// The session after it accepts `expanded`: the members it holds then (the new ones with their parents, the reparenting applied).
fn grown(members: &Graph, expanded: expand::Expanded) -> (PartialScope, Graph) {
    let mut graph = members.clone();
    for (id, parent) in &expanded.reparent {
        if let Some(n) = graph.nodes.iter_mut().find(|n| n.id == *id) {
            n.parent_id = Some(parent.clone());
        }
    }
    graph.nodes.extend(expanded.nodes);
    graph.edges.extend(expanded.edges);
    (expanded.partial, graph)
}

fn shown_result(r: Result<expand::Expanded, Value>) -> Value {
    match r {
        Ok(e) => shown_merge(&e),
        Err(v) => json!({"err": v}),
    }
}

/// A session opened on `scope` and grown by an expansion that its budget-less scope accepted: the members beyond the declared
/// scope are what an eviction may take.
fn grown_session(scope: &Value, first: &Value) -> (PartialScope, Graph) {
    let (partial, members) = open(scope.clone());
    let e = expansion(&partial, &members, first);
    grown(&members, e)
}

#[test]
fn make_room_on_a_compact_graph_equals_the_flat_one() {
    let mut evicting = 0;
    for (scope, first, request) in [
        (
            json!({"kind": "neighbourhood", "anchors": ["a"], "hops": 1}),
            json!({"at": ["e"], "hops": 1}),
            json!({"at": ["f"], "hops": 1}),
        ),
        (
            json!({"kind": "neighbourhood", "anchors": ["e"], "hops": 1}),
            json!({"at": ["a"], "hops": 1}),
            json!({"at": ["g"], "hops": 1}),
        ),
        (
            json!({"kind": "subtree", "root": "root", "depth": 0}),
            json!({"moreDepth": 1}),
            json!({"moreDepth": 3}),
        ),
    ] {
        for budget in [
            json!({"nodes": 3}),
            json!({"nodes": 5}),
            json!({"nodes": 7}),
            json!({"bytes": 3000}),
            json!({"bytes": 1800}),
            json!({"nodes": 6, "bytes": 2600}),
        ] {
            for keep in [
                vec![],
                vec!["b".to_string()],
                vec!["d".to_string(), "zz".to_string()],
            ] {
                let (mut partial, members) = grown_session(&scope, &first);
                partial.budget = Some(budget.clone());
                let compact = compact(&members);
                let flat = evict::make_room(
                    &partial,
                    &members,
                    expansion(&partial, &members, &request),
                    &keep,
                );
                let other = evict::make_room(
                    &partial,
                    &compact,
                    expansion(&partial, &members, &request),
                    &keep,
                );
                let (flat, other) = (shown_result(flat), shown_result(other));
                assert_eq!(flat, other, "{scope} {request} {budget} {keep:?}");
                if flat["remove"].as_array().is_some_and(|r| !r.is_empty()) {
                    evicting += 1;
                }
            }
        }
    }
    assert!(evicting >= 6, "only {evicting} cases evict");
}

#[test]
fn explicit_eviction_on_a_compact_graph_equals_the_flat_one() {
    let show = |r: Result<(Option<expand::Expanded>, Vec<String>), Value>| match r {
        Err(v) => json!({"err": v}),
        Ok((merge, absent)) => json!({"merge": merge.as_ref().map(shown_merge), "absent": absent}),
    };
    let mut evicting = 0;
    for (scope, first) in [
        (
            json!({"kind": "neighbourhood", "anchors": ["a"], "hops": 1}),
            json!({"moreHops": 3}),
        ),
        (
            json!({"kind": "neighbourhood", "anchors": ["e"], "hops": 1}),
            json!({"at": ["c"], "hops": 2}),
        ),
        (
            json!({"kind": "subtree", "root": "sub", "depth": 0}),
            json!({"moreDepth": 1}),
        ),
        (
            json!({"kind": "labels", "kinds": ["module"]}),
            json!({"moreKinds": ["fn"]}),
        ),
    ] {
        let (partial, members) = grown_session(&scope, &first);
        let compact = compact(&members);
        for request in [
            json!({"keep": []}),
            json!({"keep": ["d"]}),
            json!({"keep": ["c", "nope"]}),
            json!({"keep": ["e", "f", "g"]}),
            json!({"drop": ["b"]}),
            json!({"drop": ["d", "c", "nope"]}),
            json!({"drop": ["a"]}),
            json!({"drop": ["e", "g", "sub"]}),
            json!({"drop": []}),
            json!({"keep": [], "drop": []}),
            json!({"keep": "a"}),
        ] {
            let flat = show(evict::explicit(&partial, &members, &request));
            let other = show(evict::explicit(&partial, &compact, &request));
            assert_eq!(flat, other, "{scope} {request}");
            if flat["merge"]["remove"]
                .as_array()
                .is_some_and(|r| !r.is_empty())
            {
                evicting += 1;
            }
        }
    }
    assert!(evicting >= 8, "only {evicting} cases evict");
}
