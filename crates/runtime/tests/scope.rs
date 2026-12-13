//! The operations `openScope` and `referenceBlocks` (#448, provisional): a scoped context from adjacency blocks the host
//! supplies, with stubs and boundary edges; against a reachable subgraph computed independently here.
use arqlet_runtime::dispatch;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

fn call(request: Value) -> Value {
    serde_json::from_str(&dispatch(&request.to_string())).unwrap()
}

fn node(id: &str, parent: Option<&str>) -> Value {
    let mut n = json!({"id": id, "kind": "k", "label": id});
    if let Some(p) = parent {
        n["parentId"] = json!(p);
    }
    n
}

fn edge(id: &str, kind: &str, s: &str, t: Option<&str>) -> Value {
    let mut e = json!({"id": id, "kind": kind, "source": s});
    if let Some(t) = t {
        e["target"] = json!(t);
    }
    e
}

/// A deterministic graph: containers, cycles, self-loops, parallel edges, an edge to an id the store does not have, an edge
/// from one, and an edge without target.
fn reference_graph() -> Value {
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    let mut next = move |n: u64| {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (state >> 33) % n
    };
    let mut nodes = Vec::new();
    for i in 0..60u64 {
        let parent = if i >= 6 && next(3) == 0 {
            Some(format!("n{}", next(i.min(6))))
        } else {
            None
        };
        nodes.push(node(&format!("n{i}"), parent.as_deref()));
    }
    let mut edges = Vec::new();
    for i in 0..130u64 {
        let (s, t) = (next(60), next(60));
        let kind = ["calls", "owns", "reads"][next(3) as usize];
        edges.push(edge(
            &format!("e{i}"),
            kind,
            &format!("n{s}"),
            Some(&format!("n{t}")),
        ));
    }
    edges.push(edge("loop", "calls", "n3", Some("n3")));
    edges.push(edge("par1", "calls", "n4", Some("n5")));
    edges.push(edge("par2", "calls", "n4", Some("n5")));
    edges.push(edge("back", "calls", "n5", Some("n4")));
    edges.push(edge("dangling", "calls", "n4", Some("ghost")));
    edges.push(edge("orphan", "calls", "phantom", Some("n5")));
    edges.push(edge("open", "calls", "n5", None));
    json!({"nodes": nodes, "edges": edges})
}

struct Oracle {
    nodes: BTreeMap<String, Option<String>>,
    edges: Vec<(String, String, String, Option<String>)>,
}

impl Oracle {
    fn new(g: &Value) -> Self {
        Oracle {
            nodes: g["nodes"]
                .as_array()
                .unwrap()
                .iter()
                .map(|n| {
                    (
                        n["id"].as_str().unwrap().into(),
                        n["parentId"].as_str().map(Into::into),
                    )
                })
                .collect(),
            edges: g["edges"]
                .as_array()
                .unwrap()
                .iter()
                .map(|e| {
                    (
                        e["id"].as_str().unwrap().into(),
                        e["kind"].as_str().unwrap().into(),
                        e["source"].as_str().unwrap().into(),
                        e["target"].as_str().map(Into::into),
                    )
                })
                .collect(),
        }
    }

    /// Plain breadth-first reachability over the whole edge list.
    fn members(
        &self,
        anchors: &[&str],
        hops: usize,
        direction: &str,
        kinds: Option<&[&str]>,
    ) -> BTreeSet<String> {
        let mut seen: BTreeSet<String> = anchors.iter().map(|a| a.to_string()).collect();
        let mut layer = seen.clone();
        for _ in 0..hops {
            let mut next = BTreeSet::new();
            for (_, kind, s, t) in &self.edges {
                if kinds.is_some_and(|k| !k.contains(&kind.as_str())) {
                    continue;
                }
                let Some(t) = t else { continue };
                if !self.nodes.contains_key(s) || !self.nodes.contains_key(t) {
                    continue;
                }
                if direction != "in" && layer.contains(s) && !seen.contains(t) {
                    next.insert(t.clone());
                }
                if direction != "out" && layer.contains(t) && !seen.contains(s) {
                    next.insert(s.clone());
                }
            }
            seen.extend(next.iter().cloned());
            layer = next;
        }
        seen
    }
}

/// How the host loads: the demand split into chunks of `chunk` ids, in an order mixed by `seed`, with `pad` extra ids (a host
/// may answer with more than asked).
struct Host {
    chunk: usize,
    seed: u64,
    pad: usize,
}

fn open(graph: &Value, scope: Value, revision: u64, host: &Host) -> Value {
    let mut blocks: Vec<Value> = Vec::new();
    for round in 0..40 {
        let answer = call(
            json!({"op": "openScope", "scope": scope, "revision": revision, "blocks": blocks, "round": round}),
        );
        if answer["ok"] == true || answer["error"] != "demand" {
            return answer;
        }
        assert_eq!(answer["demand"]["round"], round + 1);
        let mut ids: Vec<String> = answer["demand"]["blocks"][0]["ids"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i.as_str().unwrap().to_string())
            .collect();
        let mix = host.seed.wrapping_add(round);
        ids.sort_by_key(|id| {
            id.bytes().fold(mix, |h, b| {
                h.wrapping_mul(6364136223846793005)
                    .wrapping_add(b as u64 + 1)
            }) >> 20
        });
        let all: Vec<String> = graph["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| n["id"].as_str().unwrap().into())
            .collect();
        let demands: Vec<Value> = ids
            .chunks(host.chunk.max(1))
            .enumerate()
            .map(|(i, c)| {
                let mut c = c.to_vec();
                for p in 0..host.pad {
                    c.push(all[(host.seed as usize + i * 7 + p * 13) % all.len()].clone());
                }
                json!({"on": "adjacency", "ids": c})
            })
            .collect();
        let loaded = call(
            json!({"op": "referenceBlocks", "graph": graph, "revision": revision, "demands": demands}),
        );
        assert_eq!(loaded["ok"], true, "{loaded}");
        blocks.extend(loaded["blocks"].as_array().unwrap().iter().cloned());
    }
    panic!("the demand never ended");
}

fn ids(v: &Value) -> BTreeSet<String> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|n| n["id"].as_str().unwrap().into())
        .collect()
}

const HOST: Host = Host {
    chunk: 1000,
    seed: 1,
    pad: 0,
};

fn check_against_oracle(
    graph: &Value,
    anchors: &[&str],
    hops: usize,
    direction: &str,
    kinds: Option<&[&str]>,
) {
    let oracle = Oracle::new(graph);
    let mut scope =
        json!({"kind": "neighbourhood", "anchors": anchors, "hops": hops, "direction": direction});
    if let Some(k) = kinds {
        scope["edgeTypes"] = json!(k);
    }
    let a = open(graph, scope, 7, &HOST);
    assert_eq!(a["ok"], true, "{a}");
    let members = oracle.members(anchors, hops, direction, kinds);
    assert_eq!(
        ids(&a["graph"]["nodes"]),
        members,
        "members of {anchors:?} {hops} {direction} {kinds:?}"
    );

    // The edges among members, by id.
    let inner: BTreeSet<String> = oracle
        .edges
        .iter()
        .filter(|(_, _, s, t)| {
            members.contains(s) && t.as_ref().is_some_and(|t| members.contains(t))
        })
        .map(|e| e.0.clone())
        .collect();
    assert_eq!(ids(&a["graph"]["edges"]), inner);

    // Every cut edge once, with its direction; none of them is a resolved edge.
    let mut cut: BTreeMap<String, (String, &str, &str)> = BTreeMap::new();
    for (id, kind, s, t) in &oracle.edges {
        // An edge of a kind the scope does not follow is no open end of it (#716).
        if kinds.is_some_and(|k| !k.contains(&kind.as_str())) {
            continue;
        }
        let s_in = members.contains(s);
        let t_in = t.as_ref().is_some_and(|t| members.contains(t));
        if s_in == t_in {
            continue;
        }
        let (member, direction, other) = if s_in {
            (s.clone(), "out", t.clone())
        } else {
            (t.clone().unwrap(), "in", Some(s.clone()))
        };
        let end = match &other {
            None => "noTarget",
            Some(o) if oracle.nodes.contains_key(o) => "stub",
            Some(_) => "unresolved",
        };
        cut.insert(id.clone(), (member, direction, end));
    }
    let boundary = a["boundary"].as_array().unwrap();
    assert_eq!(boundary.len(), cut.len(), "every cut edge once");
    let mut seen = BTreeSet::new();
    for b in boundary {
        let id = b["edge"].as_str().unwrap();
        assert!(seen.insert(id.to_string()), "{id} twice");
        let (member, direction, end) = &cut[id];
        assert_eq!(
            (
                b["member"].as_str().unwrap(),
                b["direction"].as_str().unwrap(),
                b["end"].as_str().unwrap()
            ),
            (member.as_str(), *direction, *end)
        );
        assert!(!inner.contains(id), "a cut edge is not resolved");
    }
    // Counts agree with the list.
    let counted: u64 = a["boundaryCounts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["count"].as_u64().unwrap())
        .sum();
    assert_eq!(counted as usize, cut.len());

    // Stubs: the existing far ends and the ancestors outside the scope.
    let mut stubs: BTreeSet<String> = cut
        .iter()
        .filter(|(_, v)| v.2 == "stub")
        .map(|(id, _)| {
            let e = oracle.edges.iter().find(|e| &e.0 == id).unwrap();
            if members.contains(&e.2) {
                e.3.clone().unwrap()
            } else {
                e.2.clone()
            }
        })
        .collect();
    for id in members.iter().cloned().chain(stubs.clone()) {
        let mut at = oracle.nodes[&id].clone();
        while let Some(p) = at {
            if !members.contains(&p) {
                stubs.insert(p.clone());
            }
            at = oracle.nodes[&p].clone();
        }
    }
    assert_eq!(ids(&a["stubs"]), stubs);
    // A member never has a dangling parent: it is a member's, or listed as reparented to a stub.
    for n in a["graph"]["nodes"].as_array().unwrap() {
        if let Some(p) = n["parentId"].as_str() {
            assert!(members.contains(p));
        }
    }
    for r in a["reparented"].as_array().unwrap() {
        assert!(stubs.contains(r["parentId"].as_str().unwrap()));
    }
    assert_eq!(a["completeness"]["boundary"], cut.len());
    assert_eq!(
        a["completeness"]["complete"],
        cut.is_empty() && stubs.is_empty()
    );
}

#[test]
fn a_scope_equals_the_reachable_subgraph_computed_independently() {
    let g = reference_graph();
    for hops in 0..=4 {
        for direction in ["out", "in", "both"] {
            check_against_oracle(&g, &["n4"], hops, direction, None);
        }
    }
    check_against_oracle(&g, &["n0", "n9", "n30"], 2, "both", None);
    check_against_oracle(&g, &["n0", "n9"], 3, "out", Some(&["calls"]));
    check_against_oracle(&g, &["n7"], 2, "both", Some(&["owns", "reads"]));
}

#[test]
fn the_answer_does_not_depend_on_how_the_host_loads() {
    let g = reference_graph();
    let scope = json!({"kind": "neighbourhood", "anchors": ["n4", "n21"], "hops": 3});
    let first = open(&g, scope.clone(), 3, &HOST);
    assert_eq!(first["ok"], true);
    for (chunk, seed, pad) in [(1, 5, 0), (3, 9, 2), (7, 123, 5), (2, 77, 40)] {
        let again = open(&g, scope.clone(), 3, &Host { chunk, seed, pad });
        // Everything but the number of rounds: a host that answers with more than asked needs fewer of them.
        let strip = |mut v: Value| {
            v.as_object_mut().unwrap().remove("rounds");
            v.to_string()
        };
        assert_eq!(
            strip(first.clone()),
            strip(again),
            "chunk {chunk}, seed {seed}, pad {pad}"
        );
    }
}

#[test]
fn cycles_self_loops_and_parallel_edges_across_the_border() {
    let g = json!({
        "nodes": [node("a", None), node("b", None), node("c", None), node("d", None)],
        "edges": [
            edge("ab", "k", "a", Some("b")), edge("ba", "k", "b", Some("a")), edge("bb", "k", "b", Some("b")),
            edge("bc1", "k", "b", Some("c")), edge("bc2", "k", "b", Some("c")), edge("cb", "k", "c", Some("b")),
            edge("cc", "k", "c", Some("c")), edge("cd", "k", "c", Some("d")),
        ]
    });
    let a = open(
        &g,
        json!({"kind": "neighbourhood", "anchors": ["a"], "hops": 1}),
        1,
        &HOST,
    );
    assert_eq!(
        ids(&a["graph"]["nodes"]),
        ["a", "b"].map(String::from).into()
    );
    // The cycle and the self-loop are inside.
    assert_eq!(
        ids(&a["graph"]["edges"]),
        ["ab", "ba", "bb"].map(String::from).into()
    );
    // The parallel edges and the edge back are cut, each once, with its direction; the self-loop of c is not in the session.
    let cut: BTreeMap<&str, (&str, &str)> = a["boundary"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| {
            (
                b["edge"].as_str().unwrap(),
                (
                    b["direction"].as_str().unwrap(),
                    b["other"].as_str().unwrap(),
                ),
            )
        })
        .collect();
    assert_eq!(
        cut,
        BTreeMap::from([
            ("bc1", ("out", "c")),
            ("bc2", ("out", "c")),
            ("cb", ("in", "c"))
        ])
    );
    assert_eq!(ids(&a["stubs"]), ["c"].map(String::from).into());
    assert_eq!(
        a["stubs"][0]["adjacency"],
        json!({"out": "notLoaded", "in": "notLoaded"})
    );
    // The edge's own direction stays: the source and the target are as in the store.
    assert_eq!(a["boundary"][0]["source"], "b");
    assert_eq!(a["boundary"][0]["target"], "c");
    assert_eq!(
        a["completeness"],
        json!({"complete": false, "reason": "frontier", "stubs": 1, "boundary": 3})
    );
    // A scope that holds everything is complete.
    let all = open(
        &g,
        json!({"kind": "neighbourhood", "anchors": ["a"], "hops": 3}),
        1,
        &HOST,
    );
    assert_eq!(all["boundary"], json!([]));
    assert_eq!(
        all["completeness"],
        json!({"complete": true, "stubs": 0, "boundary": 0})
    );
}

#[test]
fn open_ends_are_told_apart_and_never_resolved() {
    let g = reference_graph();
    let a = open(
        &g,
        json!({"kind": "neighbourhood", "anchors": ["n4", "n5"], "hops": 0}),
        1,
        &HOST,
    );
    let by_edge: BTreeMap<&str, &str> = a["boundary"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| (b["edge"].as_str().unwrap(), b["end"].as_str().unwrap()))
        .collect();
    assert_eq!(by_edge["dangling"], "unresolved");
    assert_eq!(by_edge["orphan"], "unresolved");
    assert_eq!(by_edge["open"], "noTarget");
    let orphan = a["boundary"]
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["edge"] == "orphan")
        .unwrap();
    assert_eq!(
        (orphan["direction"].as_str(), orphan["other"].as_str()),
        (Some("in"), Some("phantom"))
    );
    // An unresolved end is not a stub: no node.
    assert!(!ids(&a["stubs"]).contains("ghost") && !ids(&a["stubs"]).contains("phantom"));
}

#[test]
fn the_first_request_demands_the_anchors_and_each_round_the_next_depth() {
    let g = reference_graph();
    let scope = json!({"kind": "neighbourhood", "anchors": ["n9", "n4"], "hops": 2});
    let d = call(json!({"op": "openScope", "scope": scope, "revision": 1}));
    assert_eq!(d["ok"], false);
    assert_eq!(d["error"], "demand");
    assert_eq!(
        d["demand"],
        json!({"blocks": [{"on": "adjacency", "ids": ["n4", "n9"], "direction": "both"}], "round": 1})
    );
    assert_eq!(d["demandSize"], 2);
    // Over the limit: nothing is loaded.
    let big = call(json!({"op": "openScope", "scope": scope, "revision": 1, "maxDemand": 1}));
    assert_eq!(
        (big["error"].as_str(), big["maxDemand"].as_u64()),
        (Some("demandTooLarge"), Some(1))
    );
    let a = open(&g, scope, 1, &HOST);
    assert_eq!(a["rounds"], 3, "one round of demand per depth, hops + 1");
    let missing = open(
        &g,
        json!({"kind": "neighbourhood", "anchors": ["nope"], "hops": 1}),
        1,
        &HOST,
    );
    assert_eq!(missing["error"], "unknownAnchor");
}

#[test]
fn stale_or_malformed_blocks_are_refused_and_nothing_is_answered() {
    let g = reference_graph();
    let scope = json!({"kind": "neighbourhood", "anchors": ["n4"], "hops": 1});
    let block = |revision: u64, ids: Value| {
        let l = call(
            json!({"op": "referenceBlocks", "graph": g, "revision": revision, "demands": [{"on": "adjacency", "ids": ids}]}),
        );
        l["blocks"][0].clone()
    };
    let run = |blocks: Vec<Value>, revision: Value| {
        call(json!({"op": "openScope", "scope": scope, "revision": revision, "blocks": blocks}))
    };
    // A block of another revision than the scope is read at.
    let stale = run(vec![block(2, json!(["n4"]))], json!(3));
    assert_eq!(
        (stale["ok"].clone(), stale["error"].as_str()),
        (json!(false), Some("stale"))
    );
    // Blocks of two revisions, whatever the request says.
    let mixed = run(
        vec![block(2, json!(["n4"])), block(3, json!(["n5"]))],
        Value::Null,
    );
    assert_eq!(mixed["error"], "stale");
    assert_eq!(mixed["block"], 1);
    // A block that is not complete.
    let mut b = block(1, json!(["n4"]));
    b["complete"] = json!(false);
    assert_eq!(run(vec![b], json!(1))["error"], "blockMismatch");
    // The host's count does not match what the block carries.
    let mut b = block(1, json!(["n4"]));
    b["counts"]["n4"]["out"] = json!(99);
    assert_eq!(run(vec![b], json!(1))["error"], "blockMismatch");
    // A block that drops an edge of an id it states complete.
    let mut b = block(1, json!(["n4"]));
    b["edges"]
        .as_array_mut()
        .unwrap()
        .retain(|e| e["id"] != "par1");
    let other = block(1, json!(["n5"]));
    assert_eq!(run(vec![b, other], json!(1))["error"], "blockMismatch");
    // A node whose parent chain is not carried.
    let mut b = block(1, json!(["n4"]));
    b["nodes"][0]["parentId"] = json!("nowhere");
    assert_eq!(run(vec![b], json!(1))["error"], "blockMismatch");
    // A well-formed block of the scope's revision is accepted (and asks for the next depth).
    let ok = run(vec![block(3, json!(["n4"]))], json!(3));
    assert_eq!(ok["error"], "demand");
}

#[test]
fn unsupported_scopes_are_refused_not_guessed() {
    for scope in [
        json!({"kind": "query", "text": "MATCH (n) RETURN n"}),
        json!({"kind": "neighbourhood", "anchors": [], "hops": 1}),
        json!({"kind": "neighbourhood", "anchors": ["a"], "hops": 99}),
        json!({"kind": "neighbourhood", "anchors": ["a"], "hops": 1, "direction": "up"}),
    ] {
        let a = call(json!({"op": "openScope", "scope": scope}));
        assert_eq!(
            (a["ok"].clone(), a["error"].as_str()),
            (json!(false), Some("scope")),
            "{scope}"
        );
    }
}

fn small() -> Value {
    json!({"nodes": [node("a", None), node("b", None)],
        "edges": [edge("ab", "k", "a", Some("b")), edge("ag", "k", "a", Some("ghost"))]})
}

fn one_block(g: &Value, ids: Value) -> Value {
    let l = call(
        json!({"op": "referenceBlocks", "graph": g, "revision": 1, "demands": [{"on": "adjacency", "ids": ids}]}),
    );
    assert_eq!(l["ok"], true, "{l}");
    l["blocks"][0].clone()
}

fn run_a(blocks: Vec<Value>) -> Value {
    call(json!({"op": "openScope", "revision": 1, "blocks": blocks,
        "scope": {"kind": "neighbourhood", "anchors": ["a"], "hops": 0}}))
}

#[test]
fn a_block_certifies_itself_or_is_refused() {
    let g = small();
    let good = one_block(&g, json!(["a"]));
    assert_eq!(good["missing"], json!(["ghost"]));
    // A real dangling edge, declared by the host, is an unresolved boundary entry (and no stub, no resolved edge).
    let ok = run_a(vec![good.clone()]);
    assert_eq!(ok["ok"], true, "{ok}");
    let ends: BTreeMap<&str, &str> = ok["boundary"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| (b["edge"].as_str().unwrap(), b["end"].as_str().unwrap()))
        .collect();
    assert_eq!(ends, BTreeMap::from([("ab", "stub"), ("ag", "unresolved")]));
    assert_eq!(ids(&ok["graph"]["edges"]), BTreeSet::new());
    // The same host writes `dangling`.
    let mut alias = good.clone();
    let m = alias["missing"].take();
    alias["dangling"] = m;
    alias.as_object_mut().unwrap().remove("missing");
    assert_eq!(run_a(vec![alias])["ok"], true);
    // An existing far end left out of `nodes` and not declared missing: refused, no member disappears.
    let mut b = good.clone();
    b["nodes"]
        .as_array_mut()
        .unwrap()
        .retain(|n| n["id"] != "b");
    let r = run_a(vec![b]);
    assert_eq!(r["error"], "blockMismatch", "{r}");
    // A node declared missing while the block carries it.
    let mut b = good.clone();
    b["missing"] = json!(["ghost", "b"]);
    assert_eq!(run_a(vec![b])["error"], "blockMismatch");
    // No counts.
    let mut b = good.clone();
    b.as_object_mut().unwrap().remove("counts");
    assert_eq!(run_a(vec![b])["error"], "blockMismatch");
    // Edges dropped while the counts say otherwise, and no second block covers them.
    let mut b = good.clone();
    b["edges"]
        .as_array_mut()
        .unwrap()
        .retain(|e| e["id"] != "ab");
    assert_eq!(run_a(vec![b])["error"], "blockMismatch");
    // Edges dropped and the counts lowered to match; a second block that carries the edge catches it, and names itself.
    let mut b = good.clone();
    b["edges"]
        .as_array_mut()
        .unwrap()
        .retain(|e| e["id"] != "ab");
    b["counts"]["a"] = json!({"out": 1, "in": 0});
    let other = one_block(&g, json!(["b"]));
    let r = run_a(vec![b, other]);
    assert_eq!(r["error"], "blockMismatch");
    assert_eq!(r["block"], 1, "the block that carried the edge");
}

/// The host's certified out and in counts are checked against the block's edges, self-loops (both ends) and parallel edges included;
/// the refusal names the block and the first id (in id order) whose counts differ.
#[test]
fn a_count_that_disagrees_with_the_block_edges_is_refused_with_its_id() {
    let g = json!({"nodes": [node("a", None), node("b", None)],
        "edges": [edge("ab", "k", "a", Some("b")), edge("ab2", "k", "a", Some("b")),
                  edge("aa", "k", "a", Some("a")), edge("ba", "k", "b", Some("a"))]});
    let good = one_block(&g, json!(["a", "b"]));
    assert_eq!(good["counts"]["a"], json!({"out": 3, "in": 2}), "{good}");
    assert_eq!(good["counts"]["b"], json!({"out": 1, "in": 2}), "{good}");
    assert_eq!(run_a(vec![good.clone()])["ok"], true);
    let refused = |counts: Value| {
        let mut b = good.clone();
        b["counts"] = counts;
        let r = run_a(vec![b]);
        assert_eq!(r["error"], "blockMismatch", "{r}");
        assert_eq!(r["block"], 0);
        r["message"].as_str().unwrap_or_default().to_string()
    };
    let wrong_out = refused(json!({"a": {"out": 2, "in": 2}, "b": {"out": 1, "in": 2}}));
    assert!(
        wrong_out.contains("node a: the host counts 2 out and 2 in, the block carries 3 and 2"),
        "{wrong_out}"
    );
    let wrong_in = refused(json!({"a": {"out": 3, "in": 2}, "b": {"out": 1, "in": 1}}));
    assert!(
        wrong_in.contains("node b: the host counts 1 out and 1 in, the block carries 1 and 2"),
        "{wrong_in}"
    );
    // The self-loop counts once as out and once as in: counting it once overall is refused.
    let loop_once = refused(json!({"a": {"out": 3, "in": 1}, "b": {"out": 1, "in": 2}}));
    assert!(loop_once.contains("node a:"), "{loop_once}");
    // Both ids wrong: the first in id order.
    let both = refused(json!({"a": {"out": 0, "in": 0}, "b": {"out": 0, "in": 0}}));
    assert!(both.contains("node a:"), "{both}");
}

#[test]
fn a_parent_cycle_is_refused_never_walked() {
    let cyclic = json!({"nodes": [node("a", Some("b")), node("b", Some("a"))], "edges": []});
    let selfp = json!({"nodes": [node("a", Some("a"))], "edges": []});
    for g in [cyclic, selfp] {
        let r = call(
            json!({"op": "referenceBlocks", "graph": g, "revision": 1, "demands": [{"on": "adjacency", "ids": ["a"]}]}),
        );
        assert_eq!(
            (r["ok"].clone(), r["error"].as_str()),
            (json!(false), Some("blockMismatch")),
            "{r}"
        );
        // A host that supplies such a block by hand.
        let b = json!({"on": "adjacency", "ids": ["a"], "revision": 1, "complete": true, "missing": [],
            "edges": [], "counts": {"a": {"out": 0, "in": 0}}, "nodes": g["nodes"]});
        let r = run_a(vec![b]);
        assert_eq!(r["error"], "blockMismatch", "{r}");
    }
}

#[test]
fn the_scope_key_text_is_pinned() {
    let a = run_a(vec![one_block(&small(), json!(["a"]))]);
    assert_eq!(
        a["scopeKey"],
        r#"{"anchors":["a"],"hops":0,"kind":"neighbourhood"}"#
    );
}
