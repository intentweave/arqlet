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
        Ok(expand::Outcome::Expanded(e)) => json!({
            "partial": serde_json::to_value(&e.partial).unwrap(),
            "nodes": e.nodes, "edges": e.edges, "reparent": e.reparent, "at": e.at,
            "remove": e.remove, "orphan": e.orphan, "page": e.page,
            "size": e.size.map(|s| s.json()),
        }),
    }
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
