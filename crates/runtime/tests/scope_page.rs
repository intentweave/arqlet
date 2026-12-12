//! Paged expansion at hubs (#584, ADR 0043 step 6b, provisional): `expandScope` with `limit`, `after` and `maxNew`. The pages of a
//! hub join to give what the unpaged expansion gives, whatever the order of the blocks; a step over the cap is refused with its size and
//! nothing is applied.
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};

const HUB: usize = 2400;

fn call(request: Value) -> Value {
    serde_json::from_str(&arqlet_runtime::dispatch(&request.to_string())).unwrap()
}

fn node(id: &str) -> Value {
    json!({"id": id, "kind": "k", "label": id})
}

fn edge(id: &str, kind: &str, s: &str, t: &str) -> Value {
    json!({"id": id, "kind": kind, "source": s, "target": t})
}

/// A hub `h` with 2,400 neighbours: the first 1,600 by `calls` edges out of it, the rest by `owns` edges into it; a neighbour with a
/// second (parallel) edge, a self-loop on the hub, and a root `r` that reaches it.
fn graph() -> Value {
    let mut nodes = vec![node("r"), node("h")];
    let mut edges = vec![
        edge("a-root", "calls", "r", "h"),
        edge("a-loop", "calls", "h", "h"),
    ];
    for i in 0..HUB {
        let n = format!("n{i:04}");
        nodes.push(node(&n));
        if i < 1600 {
            edges.push(edge(&format!("e{i:05}"), "calls", "h", &n));
        } else {
            edges.push(edge(&format!("f{i:05}"), "owns", &n, "h"));
        }
    }
    // A second edge to a neighbour that a page takes early, and one between two neighbours.
    edges.push(edge("e99999", "owns", "n0003", "h"));
    edges.push(edge("x-link", "calls", "n0001", "n0002"));
    json!({"nodes": nodes, "edges": edges})
}

fn serve_with(session: &mut EngineSession, request: Value, graph: &Value, reversed: bool) -> Value {
    fn flip(v: &mut Value) {
        match v {
            Value::Array(l) => {
                l.reverse();
                l.iter_mut().for_each(flip);
            }
            Value::Object(m) => m.values_mut().for_each(flip),
            _ => {}
        }
    }
    let mut blocks: Vec<Value> = Vec::new();
    for round in 0..20 {
        let mut r = request.clone();
        r["blocks"] = json!(blocks);
        r["round"] = json!(round);
        let answer = session.run_value(&r);
        if answer["error"] != "demand" {
            return answer;
        }
        let loaded = call(
            json!({"op": "referenceBlocks", "graph": graph, "revision": 7,
            "demands": answer["demand"]["blocks"]}),
        );
        let mut more: Vec<Value> = loaded["blocks"].as_array().unwrap().clone();
        if reversed {
            more.iter_mut().for_each(flip);
            more.reverse();
        }
        blocks.extend(more);
    }
    panic!("the demand never ended");
}

fn open(graph: &Value, scope: &Value) -> EngineSession {
    let mut session = EngineSession::default();
    let request = json!({"op": "openScope", "open": true, "scope": scope, "revision": 7, "layout": "defer", "scene": false,
        "autoPage": false}); // these tests are of the explicit page and of the unpaged expansion: the default automatic page is off
    let answer = serve_with(&mut session, request, graph, false);
    assert_eq!(answer["ok"], true, "{answer}");
    session
}

fn expand(s: &mut EngineSession, g: &Value, request: Value, reversed: bool) -> Value {
    let mut r = json!({"op": "expandScope", "scene": false});
    for (k, v) in request.as_object().unwrap() {
        r[k] = v.clone();
    }
    serve_with(s, r, g, reversed)
}

fn snapshot_graph(s: &mut EngineSession) -> Value {
    let e = s.run_value(&json!({"op": "export"}));
    let g = &e["snapshot"]["sourceGraph"];
    let g = if g.is_null() {
        &e["snapshot"]["graph"]
    } else {
        g
    };
    let mut nodes: Vec<Value> = g["nodes"].as_array().unwrap().clone();
    let mut edges: Vec<Value> = g["edges"].as_array().unwrap().clone();
    nodes.sort_by_key(|n| n["id"].as_str().unwrap().to_string());
    edges.sort_by_key(|n| n["id"].as_str().unwrap().to_string());
    json!({"nodes": nodes, "edges": edges})
}

/// What the scope says of itself (the answer of an expansion or an opening).
fn state(v: &Value) -> Value {
    json!({"stubs": v["stubs"], "boundary": v["boundary"], "boundaryCounts": v["boundaryCounts"],
        "reparented": v["reparented"], "completeness": v["completeness"]})
}

fn scope(anchors: &[&str], hops: u64) -> Value {
    json!({"kind": "neighbourhood", "anchors": anchors, "hops": hops})
}

/// All the pages of `at: [h]`, `hops: 1` with the filters in `extra`, until the cursor ends; the answers of the pages.
fn pages(
    s: &mut EngineSession,
    g: &Value,
    limit: usize,
    extra: Value,
    reversed: bool,
) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    let mut after = Value::Null;
    for _ in 0..40 {
        let mut request = json!({"at": ["h"], "hops": 1, "limit": limit});
        if !after.is_null() {
            request["after"] = after.clone();
            request["storeRevision"] = json!(7);
        }
        for (k, v) in extra.as_object().unwrap() {
            request[k] = v.clone();
        }
        let answer = expand(s, g, request, reversed);
        assert_eq!(answer["ok"], true, "{answer}");
        after = answer["page"]["next"].clone();
        out.push(answer);
        if after.is_null() {
            return out;
        }
    }
    panic!("the pages never ended");
}

fn added(answer: &Value) -> u64 {
    answer["added"]["nodes"].as_u64().unwrap_or(0)
}

#[test]
fn the_pages_of_a_hub_join_to_the_unpaged_expansion() {
    let g = graph();
    for hub_is_member in [true, false] {
        // The hub is a member of the opening (its whole adjacency is held) or a stub the first page brings in.
        let opened = if hub_is_member {
            scope(&["r"], 1)
        } else {
            scope(&["r"], 0)
        };
        let mut whole = open(&g, &opened);
        let unpaged = expand(&mut whole, &g, json!({"at": ["h"], "hops": 1}), false);
        assert_eq!(unpaged["ok"], true, "{unpaged}");
        assert!(
            unpaged["page"].is_null(),
            "an unpaged expansion has no page"
        );
        for reversed in [false, true] {
            let mut paged = open(&g, &opened);
            let answers = pages(&mut paged, &g, 500, json!({}), reversed);
            // 2,400 neighbours in pages of 500: five pages, none larger than the limit, the last one smaller.
            assert_eq!(answers.len(), 5, "hub member: {hub_is_member}");
            let counts: Vec<u64> = answers.iter().map(added).collect();
            assert!(counts.iter().all(|c| *c <= 500 + 1), "{counts:?}");
            assert_eq!(
                answers
                    .iter()
                    .map(|a| a["page"]["remaining"].as_u64().unwrap())
                    .collect::<Vec<_>>(),
                vec![1900, 1400, 900, 400, 0],
                "{counts:?}"
            );
            // What is still unloaded is told by direction and type; it shrinks to nothing.
            assert_eq!(
                answers[0]["page"]["unloaded"],
                json!([
                    {"node": "h", "direction": "in", "type": "owns", "count": 800},
                    {"node": "h", "direction": "out", "type": "calls", "count": 1100},
                ]),
                "{}",
                answers[0]["page"]
            );
            assert_eq!(answers[4]["page"]["unloaded"], json!([]));
            let last = answers.last().unwrap();
            assert_eq!(state(last), state(&unpaged), "hub member {hub_is_member}");
            assert_eq!(
                snapshot_graph(&mut paged),
                snapshot_graph(&mut whole),
                "hub member {hub_is_member} reversed {reversed}"
            );
            // Completeness is exact on every page: what is not a member yet is a boundary entry of the hub.
            for a in &answers[..4] {
                assert_eq!(a["completeness"]["complete"], false);
            }
        }
    }
}

#[test]
fn a_page_does_not_depend_on_the_order_of_the_blocks() {
    let g = graph();
    for opened in [scope(&["r"], 1), scope(&["r"], 0)] {
        let (mut a, mut b) = (open(&g, &opened), open(&g, &opened));
        let first = pages(&mut a, &g, 700, json!({}), false);
        let second = pages(&mut b, &g, 700, json!({}), true);
        assert_eq!(first, second);
        assert_eq!(snapshot_graph(&mut a), snapshot_graph(&mut b));
    }
}

#[test]
fn a_direction_and_a_type_page_on_their_own() {
    let g = graph();
    let mut s = open(&g, &scope(&["r"], 1));
    // Out, type calls: 1,600 neighbours (and the loop, which is no new member): four pages of 450 and one of 250 less.
    let out = pages(
        &mut s,
        &g,
        450,
        json!({"direction": "out", "edgeTypes": ["calls"]}),
        false,
    );
    assert_eq!(
        out.len(),
        4,
        "{:?}",
        out.iter().map(added).collect::<Vec<_>>()
    );
    let nodes = |s: &mut EngineSession| snapshot_graph(s)["nodes"].as_array().unwrap().len();
    // r, h and 1,600 neighbours; the `owns` neighbours stay stubs of the hub's boundary.
    assert_eq!(nodes(&mut s), 2 + 1600);
    let c = out.last().unwrap()["boundaryCounts"].clone();
    assert!(c.as_array().unwrap().iter().any(|x| x["node"] == "h"
        && x["direction"] == "in"
        && x["end"] == "stub"
        && x["count"] == 800));
    // The rest by their own filter.
    let rest = pages(
        &mut s,
        &g,
        400,
        json!({"direction": "in", "edgeTypes": ["owns"]}),
        false,
    );
    assert_eq!(rest.len(), 2);
    assert_eq!(nodes(&mut s), 2 + HUB);
    assert_eq!(rest.last().unwrap()["completeness"]["complete"], true);
}

#[test]
fn a_step_over_the_cap_is_refused_with_its_size_and_changes_nothing() {
    let g = graph();
    let mut s = open(&g, &scope(&["r"], 1));
    // The first export lays the deferred drawing out; the one after it is the state to compare.
    let _ = s.run_value(&json!({"op": "export"}));
    let before = s.run_value(&json!({"op": "export"}));
    let refused = expand(
        &mut s,
        &g,
        json!({"at": ["h"], "hops": 1, "maxNew": 1000}),
        false,
    );
    assert_eq!(refused["ok"], false, "{refused}");
    assert_eq!(refused["error"], "expansionTooLarge");
    assert_eq!(refused["wanted"], HUB);
    assert_eq!(refused["limit"], 1000);
    assert_eq!(
        refused["boundaryCounts"],
        json!([
            {"node": "h", "direction": "in", "type": "owns", "count": 801},
            {"node": "h", "direction": "out", "type": "calls", "count": 1600},
        ]),
        "{refused}"
    );
    assert_eq!(s.run_value(&json!({"op": "export"})), before);
    // A page under the cap goes through, a page over it does not, and a filter that makes the step small does too.
    let small = expand(
        &mut s,
        &g,
        json!({"at": ["h"], "hops": 1, "limit": 500, "maxNew": 1000}),
        false,
    );
    assert_eq!(small["ok"], true, "{small}");
    assert_eq!(small["page"]["limit"], 500);
    let big = expand(
        &mut s,
        &g,
        json!({"at": ["h"], "hops": 1, "limit": 1500, "maxNew": 1000, "after": small["page"]["next"], "storeRevision": 7}),
        false,
    );
    assert_eq!(big["error"], "expansionTooLarge", "{big}");
    let filtered = expand(
        &mut s,
        &g,
        json!({"at": ["h"], "hops": 1, "edgeTypes": ["owns"], "maxNew": 1000}),
        false,
    );
    assert_eq!(filtered["ok"], true, "{filtered}");
}

#[test]
fn a_page_is_a_function_of_the_state_and_the_request() {
    let g = graph();
    let (mut a, mut b) = (open(&g, &scope(&["r"], 1)), open(&g, &scope(&["r"], 1)));
    let request = json!({"at": ["h"], "hops": 1, "limit": 300});
    let (x, y) = (
        expand(&mut a, &g, request.clone(), false),
        expand(&mut b, &g, request, false),
    );
    assert_eq!(x["page"], y["page"]);
    // The first page takes the neighbours of the first edges by id: the `calls` edges e00000.. (n0000..), as the cursor says.
    assert_eq!(x["page"]["next"], "e00299", "{}", x["page"]);
    assert_eq!(snapshot_graph(&mut a), snapshot_graph(&mut b));
    // The expansion is recorded with its page.
    let exported = a.run_value(&json!({"op": "export"}));
    let last = exported["snapshot"]["partial"]["expansions"]
        .as_array()
        .unwrap()
        .last()
        .unwrap()
        .clone();
    assert_eq!(last["limit"], 300, "{last}");
}

#[test]
fn the_page_parameters_are_read_strictly() {
    let g = graph();
    let mut s = open(&g, &scope(&["r"], 1));
    // The first export lays the deferred drawing out; the one after it is the state to compare.
    let _ = s.run_value(&json!({"op": "export"}));
    let before = s.run_value(&json!({"op": "export"}));
    for bad in [
        json!({"at": ["h"], "hops": 1, "limit": 0}),
        json!({"at": ["h"], "hops": 1, "limit": "ten"}),
        json!({"at": ["h"], "hops": 1, "after": "e00001"}),
        json!({"at": ["h"], "hops": 1, "limit": 5, "after": "e00001"}),
        json!({"at": ["h"], "hops": 1, "limit": 5, "after": 7}),
        json!({"at": ["h"], "hops": 2, "limit": 5}),
        json!({"at": ["h"], "limit": 5}),
        json!({"at": ["h"], "maxNew": 5}),
        json!({"moreHops": 1, "limit": 5}),
        json!({"at": ["h"], "hops": 1, "maxNew": 0}),
    ] {
        let answer = expand(&mut s, &g, bad.clone(), false);
        assert_eq!(answer["ok"], false, "{bad}: {answer}");
        assert_eq!(answer["error"], "scope", "{bad}: {answer}");
    }
    assert_eq!(s.run_value(&json!({"op": "export"})), before);
}

#[test]
fn a_subtree_scope_takes_no_page() {
    let g = json!({"nodes": [node("p"), {"id": "c", "kind": "k", "label": "c", "parentId": "p"}], "edges": []});
    let mut s = open(&g, &json!({"kind": "subtree", "root": "p", "depth": 0}));
    let answer = expand(&mut s, &g, json!({"limit": 5}), false);
    assert_eq!(answer["error"], "scope", "{answer}");
}

#[test]
fn a_cursor_is_good_for_the_store_revision_of_its_page_only() {
    let g = graph();
    let mut s = open(&g, &scope(&["r"], 1));
    let _ = s.run_value(&json!({"op": "export"}));
    let first = expand(
        &mut s,
        &g,
        json!({"at": ["h"], "hops": 1, "limit": 500}),
        false,
    );
    assert_eq!(first["ok"], true, "{first}");
    assert_eq!(first["page"]["storeRevision"], 7, "{}", first["page"]);
    let next = first["page"]["next"].clone();
    let before = s.run_value(&json!({"op": "export"}));
    // The store moved between the pages (revision 8), or the host sent no revision back: refused, nothing changes.
    let moved = expand(
        &mut s,
        &g,
        json!({"at": ["h"], "hops": 1, "limit": 500, "after": next, "storeRevision": 8}),
        false,
    );
    assert_eq!(moved["ok"], false, "{moved}");
    assert_eq!(moved["error"], "stale", "{moved}");
    let none = expand(
        &mut s,
        &g,
        json!({"at": ["h"], "hops": 1, "limit": 500, "after": next}),
        false,
    );
    assert_eq!(none["error"], "scope", "{none}");
    assert_eq!(s.run_value(&json!({"op": "export"})), before);
    let ok = expand(
        &mut s,
        &g,
        json!({"at": ["h"], "hops": 1, "limit": 500, "after": next, "storeRevision": first["page"]["storeRevision"]}),
        false,
    );
    assert_eq!(ok["ok"], true, "{ok}");
}

#[test]
fn pages_in_both_directions_join_to_the_unpaged_expansion() {
    let g = graph();
    let mut whole = open(&g, &scope(&["r"], 1));
    let unpaged = expand(
        &mut whole,
        &g,
        json!({"at": ["h"], "hops": 1, "direction": "both"}),
        false,
    );
    let mut paged = open(&g, &scope(&["r"], 1));
    let answers = pages(&mut paged, &g, 700, json!({"direction": "both"}), false);
    assert_eq!(answers.len(), 4);
    assert_eq!(state(answers.last().unwrap()), state(&unpaged));
    assert_eq!(snapshot_graph(&mut paged), snapshot_graph(&mut whole));
}

#[test]
fn unresolved_and_target_less_edges_at_a_hub_are_no_neighbours() {
    let mut nodes = vec![node("r"), node("h")];
    let mut edges = vec![edge("a-root", "calls", "r", "h")];
    for i in 0..30 {
        let n = format!("n{i:02}");
        nodes.push(node(&n));
        edges.push(edge(&format!("e{i:02}"), "calls", "h", &n));
    }
    // An edge to a node that does not exist, one from such a node, and one without a target.
    edges.push(edge("e10x", "calls", "h", "ghost"));
    edges.push(edge("e11x", "calls", "ghost", "h"));
    edges.push(json!({"id": "e12x", "kind": "calls", "source": "h"}));
    let g = json!({"nodes": nodes, "edges": edges});
    let mut whole = open(&g, &scope(&["r"], 1));
    let unpaged = expand(&mut whole, &g, json!({"at": ["h"], "hops": 1}), false);
    assert_eq!(unpaged["ok"], true, "{unpaged}");
    let mut paged = open(&g, &scope(&["r"], 1));
    let answers = pages(&mut paged, &g, 10, json!({}), false);
    assert_eq!(answers.len(), 3);
    assert_eq!(
        answers
            .iter()
            .map(|a| a["page"]["remaining"].as_u64().unwrap())
            .collect::<Vec<_>>(),
        vec![20, 10, 0]
    );
    assert_eq!(snapshot_graph(&mut paged), snapshot_graph(&mut whole));
}

#[test]
fn a_page_that_passes_the_view_limit_is_refused_and_changes_nothing() {
    // A hub with 10,100 neighbours: a page of 10,050 would make 10,052 members, over the view limit of 10,000.
    let mut nodes = vec![node("r"), node("h")];
    let mut edges = vec![edge("a-root", "calls", "r", "h")];
    for i in 0..10_100 {
        let n = format!("n{i:05}");
        nodes.push(node(&n));
        edges.push(edge(&format!("e{i:05}"), "calls", "h", &n));
    }
    let g = json!({"nodes": nodes, "edges": edges});
    let mut s = open(&g, &scope(&["r"], 1));
    let _ = s.run_value(&json!({"op": "export"}));
    let before = s.run_value(&json!({"op": "export"}));
    let refused = expand(
        &mut s,
        &g,
        json!({"at": ["h"], "hops": 1, "limit": 10_050}),
        false,
    );
    assert_eq!(refused["ok"], false, "{refused}");
    assert_eq!(refused["error"], "viewLimit");
    assert_eq!(refused["limit"], 10_000);
    assert_eq!(refused["wanted"], 10_052);
    assert_eq!(refused["atLeast"], true, "{refused}");
    assert_eq!(s.run_value(&json!({"op": "export"})), before);
    // maxNew is checked first: a cap under the page's size answers expansionTooLarge.
    let capped = expand(
        &mut s,
        &g,
        json!({"at": ["h"], "hops": 1, "limit": 10_050, "maxNew": 5}),
        false,
    );
    assert_eq!(capped["error"], "expansionTooLarge", "{capped}");
    // A page under the limit still goes through.
    let ok = expand(
        &mut s,
        &g,
        json!({"at": ["h"], "hops": 1, "limit": 500}),
        false,
    );
    assert_eq!(ok["ok"], true, "{ok}");
}
