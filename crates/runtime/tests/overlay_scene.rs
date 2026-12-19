//! `openOverlay` (#650, ADR 0049 section 5a, provisional): the scene of an overlay (a layout of the whole model, made earlier)
//! from the top level of its groups, with members loaded when a group is opened, never the structure beneath the cut.
//! The expected answers come from an independent evaluator over the graph's edges, not from the engine's own lifting.
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) fn call(request: Value) -> Value {
    serde_json::from_str(&arqlet_runtime::dispatch(&request.to_string())).unwrap()
}

pub(crate) fn node(id: &str, parent: Option<&str>) -> Value {
    let mut n = json!({"id": id, "kind": "k", "label": format!("label {id}")});
    if let Some(p) = parent {
        n["parentId"] = json!(p);
    }
    n
}

pub(crate) fn edge(id: &str, s: &str, t: &str) -> Value {
    json!({"id": id, "kind": "calls", "source": s, "target": t})
}

/// A > {A1 > {a11, a12}, A2}, B > {b1, b2 > {b21}}, C, D. Edges: parallel (a11 to b1 twice), a cycle (a11, b1), self-loops
/// (a12, A2), an edge inside a group (a11 to a12), an edge from a container to its own descendant (A1 to a11), edges between
/// the roots and across the levels (a12 to C, b21 to a11, A2 to D).
pub(crate) fn graph() -> Value {
    json!({
        "nodes": [node("A", None), node("A1", Some("A")), node("a11", Some("A1")), node("a12", Some("A1")), node("A2", Some("A")),
                  node("B", None), node("b1", Some("B")), node("b2", Some("B")), node("b21", Some("b2")),
                  node("C", None), node("D", None)],
        "edges": [
            edge("e1", "a11", "b1"), edge("e2", "a11", "b1"), edge("e3", "b1", "a11"), edge("e4", "a12", "a12"),
            edge("e5", "a11", "a12"), edge("e6", "A1", "a11"), edge("e7", "a12", "C"), edge("e8", "b21", "a11"),
            edge("e9", "A2", "D"), edge("e10", "b1", "b21"), edge("e11", "C", "D"), edge("e12", "A2", "A2"),
        ]
    })
}

pub(crate) fn parents(g: &Value) -> BTreeMap<String, Option<String>> {
    g["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| {
            (
                n["id"].as_str().unwrap().to_string(),
                n["parentId"].as_str().map(str::to_string),
            )
        })
        .collect()
}

/// The path from the root to the node, the node last.
pub(crate) fn path(p: &BTreeMap<String, Option<String>>, id: &str) -> Vec<String> {
    let mut out = vec![id.to_string()];
    while let Some(Some(up)) = p.get(out.last().unwrap()) {
        out.push(up.clone());
    }
    out.reverse();
    out
}

/// The ends an edge attaches to, by a rule stated apart from the engine's: the outermost ancestor-or-self of each end that is not an
/// ancestor-or-self of the other end; an end with none (a container whose descendant is the other end, or a self-loop) stays itself.
pub(crate) fn attach(p: &BTreeMap<String, Option<String>>, s: &str, t: &str) -> (String, String) {
    let (cs, ct) = (path(p, s), path(p, t));
    let outermost = |mine: &[String], other: &[String], me: &str| {
        mine.iter()
            .find(|a| !other.contains(a))
            .cloned()
            .unwrap_or_else(|| me.to_string())
    };
    (outermost(&cs, &ct, s), outermost(&ct, &cs, t))
}

/// The lifted links of `graph()` written out by hand, one line per edge's kind of case: (source, target, count).
fn hand_links() -> BTreeSet<(String, String, u64)> {
    [
        ("A", "B", 2),     // e1, e2: a11 to b1, parallel
        ("B", "A", 2),     // e3 b1 to a11, e8 b21 to a11
        ("a12", "a12", 1), // e4: a self-loop stays at its node
        ("a11", "a12", 1), // e5: siblings
        ("A1", "a11", 1),  // e6: a container to its own child
        ("A", "C", 1),     // e7: a12 to C
        ("A", "D", 1),     // e9: A2 to D
        ("b1", "b2", 1),   // e10: b1 to b21
        ("C", "D", 1),     // e11
        ("A2", "A2", 1),   // e12
    ]
    .iter()
    .map(|(s, t, c)| (s.to_string(), t.to_string(), *c))
    .collect()
}

#[test]
fn the_lifted_links_are_the_hand_written_ones() {
    let o = overlay(&graph(), 7, true);
    let links: BTreeSet<_> = o["links"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| {
            (
                l["source"].as_str().unwrap().to_string(),
                l["target"].as_str().unwrap().to_string(),
                l["count"].as_u64().unwrap(),
            )
        })
        .collect();
    assert_eq!(links, hand_links());
}

pub(crate) fn overlay(g: &Value, revision: u64, with_links: bool) -> Value {
    let p = parents(g);
    let nodes: Vec<Value> = p
        .iter()
        .enumerate()
        .map(|(i, (id, parent))| {
            let mut n = json!({"id": id, "x": 10.0 * i as f64, "y": 5.5 * i as f64 + 1.25,
                "width": 40.0 + i as f64, "height": 20.0});
            if let Some(up) = parent {
                n["parentId"] = json!(up);
            }
            n
        })
        .collect();
    let mut o = json!({"revision": revision, "nodes": nodes});
    if with_links {
        let mut count: BTreeMap<(String, String), u64> = BTreeMap::new();
        for e in g["edges"].as_array().unwrap() {
            let ends = attach(
                &p,
                e["source"].as_str().unwrap(),
                e["target"].as_str().unwrap(),
            );
            *count.entry(ends).or_default() += 1;
        }
        o["links"] = count
            .into_iter()
            .map(|((s, t), c)| json!({"source": s, "target": t, "count": c}))
            .collect();
    }
    o
}

pub(crate) type Counted = BTreeSet<(String, String, u64)>;

/// The scene's edges and inside counts by the evaluator: each edge's attached ends, lifted to the visible cut.
pub(crate) fn expected(g: &Value, open: &[&str]) -> (Counted, BTreeMap<String, u64>) {
    let p = parents(g);
    let mut opened: BTreeSet<String> = BTreeSet::new();
    for o in open {
        // A node without children is ignored by the engine, and so by the evaluator.
        if !p.values().any(|up| up.as_deref() == Some(o)) {
            continue;
        }
        for a in path(&p, o) {
            opened.insert(a);
        }
    }
    let visible =
        |id: &str| p[id].is_none() || p[id].as_ref().is_some_and(|up| opened.contains(up));
    let rep = |id: &str| path(&p, id).into_iter().rev().find(|a| visible(a)).unwrap();
    let mut edges: BTreeMap<(String, String), u64> = BTreeMap::new();
    let mut inside: BTreeMap<String, u64> = BTreeMap::new();
    for e in g["edges"].as_array().unwrap() {
        let (a, b) = attach(
            &p,
            e["source"].as_str().unwrap(),
            e["target"].as_str().unwrap(),
        );
        let (ra, rb) = (rep(&a), rep(&b));
        if ra != rb || (a == b && visible(&a)) {
            *edges.entry((ra, rb)).or_default() += 1;
        } else {
            *inside.entry(ra).or_default() += 1;
        }
    }
    (
        edges.into_iter().map(|((s, t), c)| (s, t, c)).collect(),
        inside,
    )
}

/// Runs the demand protocol with the reference adapter over `store`. Returns the answer, the demanded ids of each round and the
/// blocks held at the end (a host keeps the blocks it has: the next request sends them again).
pub(crate) fn serve(
    request: Value,
    store: &Value,
    revision: u64,
    mut blocks: Vec<Value>,
) -> (Value, Vec<Vec<String>>, Vec<Value>) {
    let mut demanded = Vec::new();
    for round in 0..20 {
        let mut r = request.clone();
        r["blocks"] = json!(blocks);
        r["round"] = json!(round);
        let answer = call(r);
        if answer["error"] != "demand" {
            return (answer, demanded, blocks);
        }
        let list = answer["demand"]["blocks"].clone();
        for b in list.as_array().unwrap() {
            demanded.push(
                b["ids"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|i| i.as_str().unwrap().to_string())
                    .collect(),
            );
        }
        let loaded = call(
            json!({"op": "referenceBlocks", "graph": store, "revision": revision, "demands": list}),
        );
        blocks.extend(loaded["blocks"].as_array().unwrap().clone());
    }
    panic!("the demand never ended");
}

pub(crate) fn ids_of(list: &Value) -> BTreeSet<String> {
    list.as_array()
        .unwrap()
        .iter()
        .map(|n| n["id"].as_str().unwrap().to_string())
        .collect()
}

pub(crate) fn set(ids: &[&str]) -> BTreeSet<String> {
    ids.iter().map(|s| s.to_string()).collect()
}

pub(crate) fn edge_set(answer: &Value) -> Counted {
    answer["edges"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            (
                e["source"].as_str().unwrap().to_string(),
                e["target"].as_str().unwrap().to_string(),
                e["count"].as_u64().unwrap(),
            )
        })
        .collect()
}

pub(crate) fn inside_of(answer: &Value) -> BTreeMap<String, u64> {
    answer["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|n| Some((n["id"].as_str()?.to_string(), n["edgesInside"].as_u64()?)))
        .filter(|(_, c)| *c > 0)
        .collect()
}

pub(crate) fn check_positions(answer: &Value, o: &Value) {
    let boxes: BTreeMap<&str, &Value> = o["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| (n["id"].as_str().unwrap(), n))
        .collect();
    for n in answer["nodes"].as_array().unwrap() {
        let b = boxes[n["id"].as_str().unwrap()];
        for key in ["x", "y", "width", "height"] {
            assert_eq!(n[key], b[key], "{} {key}", n["id"]);
        }
    }
}

fn demanded_set(d: &[String]) -> BTreeSet<String> {
    d.iter().cloned().collect()
}

#[test]
fn the_top_level_scene_follows_a_demand_for_the_top_level_only() {
    let g = graph();
    let o = overlay(&g, 7, true);
    let request = json!({"op": "openOverlay", "overlay": o, "revision": 7});
    let (answer, demanded, blocks) = serve(request, &g, 7, vec![]);
    assert_eq!(answer["ok"], true, "{answer}");
    let roots = set(&["A", "B", "C", "D"]);
    assert_eq!(demanded.len(), 1);
    assert_eq!(demanded_set(&demanded[0]), roots);
    // A block states the adjacency of its ids: below the top level it carries only the far ends of those edges (and their
    // ancestors), never the members of a group.
    let mut ends = BTreeSet::new();
    for b in &blocks {
        assert!(b["ids"]
            .as_array()
            .unwrap()
            .iter()
            .all(|i| roots.contains(i.as_str().unwrap())));
        for e in b["edges"].as_array().unwrap() {
            for end in ["source", "target"] {
                for a in path(&parents(&g), e[end].as_str().unwrap()) {
                    ends.insert(a);
                }
            }
        }
        let below: BTreeSet<_> = ids_of(&b["nodes"]).difference(&roots).cloned().collect();
        assert!(
            below.is_subset(&ends),
            "a block carries a member that no edge reaches: {below:?}"
        );
    }
    assert_eq!(ids_of(&answer["nodes"]), roots);
    check_positions(&answer, &o);
    let (edges, inside) = expected(&g, &[]);
    assert_eq!(edge_set(&answer), edges);
    assert_eq!(inside_of(&answer), inside);
    let a = &answer["nodes"].as_array().unwrap()[0];
    assert_eq!(
        (a["id"].as_str(), a["label"].as_str()),
        (Some("A"), Some("label A"))
    );
    assert_eq!(a["below"], 4);
    assert_eq!(answer["detail"]["nodesDrawn"], 4);
    assert_eq!(answer["detail"]["total"], 11);
}

#[test]
fn opening_a_group_demands_that_group_only_and_keeps_the_overlays_places() {
    let g = graph();
    let o = overlay(&g, 7, true);
    let (_, _, held) = serve(
        json!({"op": "openOverlay", "overlay": o, "revision": 7}),
        &g,
        7,
        vec![],
    );
    let request = json!({"op": "openOverlay", "overlay": o, "revision": 7, "expand": ["A"]});
    let (answer, demanded, blocks) = serve(request, &g, 7, held);
    assert_eq!(answer["ok"], true, "{answer}");
    assert_eq!(demanded.len(), 1);
    assert_eq!(demanded_set(&demanded[0]), set(&["A1", "A2"]));
    assert_eq!(
        ids_of(&answer["nodes"]),
        set(&["A", "B", "C", "D", "A1", "A2"])
    );
    check_positions(&answer, &o);
    let (edges, inside) = expected(&g, &["A"]);
    assert_eq!(edge_set(&answer), edges);
    assert_eq!(inside_of(&answer), inside);
    // Below the top level: the ancestors open with it, and only the children not held yet are demanded.
    let request = json!({"op": "openOverlay", "overlay": o, "revision": 7, "expand": ["A1"]});
    let (answer, demanded, _) = serve(request, &g, 7, blocks);
    assert_eq!(demanded.len(), 1);
    assert_eq!(demanded_set(&demanded[0]), set(&["a11", "a12"]));
    assert_eq!(
        ids_of(&answer["nodes"]),
        set(&["A", "B", "C", "D", "A1", "A2", "a11", "a12"])
    );
    let (edges, inside) = expected(&g, &["A1"]);
    assert_eq!(edge_set(&answer), edges);
    assert_eq!(inside_of(&answer), inside);
}

#[test]
fn the_answer_equals_that_on_the_fully_resident_model() {
    let g = graph();
    for open in [vec![], vec!["A"], vec!["A1", "B"], vec!["b2", "A2", "C"]] {
        let o = overlay(&g, 7, true);
        let request = json!({"op": "openOverlay", "overlay": o, "revision": 7, "expand": open});
        let (partial, _, _) = serve(request.clone(), &g, 7, vec![]);
        assert_eq!(partial["ok"], true, "{partial}");
        let mut resident = request.clone();
        resident["graph"] = g.clone();
        let resident_answer = call(resident.clone());
        assert_eq!(resident_answer["ok"], true, "{resident_answer}");
        let strip = |mut a: Value| {
            a.as_object_mut().unwrap().remove("loaded");
            a
        };
        assert_eq!(strip(partial.clone()), strip(resident_answer), "{open:?}");
        // An overlay without its links: the resident model lifts them, to the same answer.
        resident["overlay"] = overlay(&g, 7, false);
        assert_eq!(
            strip(partial.clone()),
            strip(call(resident)),
            "links lifted, {open:?}"
        );
        let (edges, inside) = expected(&g, &open);
        assert_eq!(edge_set(&partial), edges, "{open:?}");
        assert_eq!(inside_of(&partial), inside, "{open:?}");
    }
}

#[test]
fn a_stale_overlay_revision_is_refused() {
    let g = graph();
    let o = overlay(&g, 7, true);
    let answer = call(json!({"op": "openOverlay", "overlay": o, "revision": 8}));
    assert_eq!(answer["error"], "stale", "{answer}");
    assert_eq!(answer["storeRevision"], 7);
    // Blocks read at another revision than the overlay's are stale too, and nothing is applied.
    let (answer, _, _) = serve(json!({"op": "openOverlay", "overlay": o}), &g, 8, vec![]);
    assert_eq!(answer["error"], "stale", "{answer}");
    assert_eq!(answer["storeRevision"], 7);
}

#[test]
fn what_contradicts_the_overlay_is_refused() {
    let g = graph();
    let o = overlay(&g, 7, true);
    // The store lacks a top-level group the overlay names.
    let mut store = g.clone();
    store["nodes"]
        .as_array_mut()
        .unwrap()
        .retain(|n| n["id"] != "D");
    store["edges"]
        .as_array_mut()
        .unwrap()
        .retain(|e| e["target"] != "D" && e["source"] != "D");
    let (answer, _, _) = serve(
        json!({"op": "openOverlay", "overlay": o}),
        &store,
        7,
        vec![],
    );
    assert_eq!(answer["error"], "blockMismatch", "{answer}");
    // Another parent than the overlay's.
    let mut store = g.clone();
    store["nodes"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|n| n["id"] == "A2")
        .unwrap()["parentId"] = json!("B");
    let (answer, _, _) = serve(
        json!({"op": "openOverlay", "overlay": o, "expand": ["A"]}),
        &store,
        7,
        vec![],
    );
    assert_eq!(answer["error"], "blockMismatch", "{answer}");
    // A malformed overlay, an unknown group to open, a leaf (ignored, and said).
    let mut bad = o.clone();
    bad["nodes"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": "z", "parentId": "nowhere", "x": 0, "y": 0, "width": 1, "height": 1}));
    let answer = call(json!({"op": "openOverlay", "overlay": bad, "graph": g}));
    assert_eq!(answer["error"], "overlay", "{answer}");
    let answer = call(json!({"op": "openOverlay", "overlay": o, "graph": g, "expand": ["nope"]}));
    assert_eq!(answer["error"], "expand", "{answer}");
    let answer = call(json!({"op": "openOverlay", "overlay": o, "graph": g, "expand": ["C"]}));
    assert_eq!(answer["ok"], true, "{answer}");
    assert_eq!(answer["expandIgnored"], json!(["C"]));
}

#[test]
fn an_overlay_that_is_not_a_tree_is_refused() {
    let g = graph();
    let b = |id: &str, parent: Option<&str>| {
        let mut n = json!({"id": id, "x": 0, "y": 0, "width": 1, "height": 1});
        if let Some(p) = parent {
            n["parentId"] = json!(p);
        }
        n
    };
    let with = |extra: Vec<Value>, edit: &dyn Fn(&mut Value)| {
        let mut o = overlay(&g, 7, true);
        o["nodes"].as_array_mut().unwrap().extend(extra);
        edit(&mut o);
        call(json!({"op": "openOverlay", "overlay": o, "graph": g}))
    };
    let none: &dyn Fn(&mut Value) = &|_| {};
    // A parent cycle, a self-parent, a duplicate id, a negative size, a link or a count that cannot be.
    for extra in [
        vec![b("p", Some("q")), b("q", Some("p"))],
        vec![b("p", Some("p"))],
        vec![b("A", None)],
        vec![json!({"id": "n", "x": 0, "y": 0, "width": -1, "height": 1})],
    ] {
        let answer = with(extra.clone(), none);
        assert_eq!(answer["error"], "overlay", "{extra:?}: {answer}");
    }
    let answer = with(vec![], &|o| {
        o["links"]
            .as_array_mut()
            .unwrap()
            .push(json!({"source": "A", "target": "ghost", "count": 1}));
    });
    assert_eq!(answer["error"], "overlay", "{answer}");
    let answer = with(vec![], &|o| {
        o["links"].as_array_mut().unwrap()[0]["count"] = json!(0);
    });
    assert_eq!(answer["error"], "overlay", "{answer}");
    // The revision is required.
    let answer = with(vec![], &|o| {
        o.as_object_mut().unwrap().remove("revision");
    });
    assert_eq!(answer["error"], "overlay", "{answer}");
    // Without links and without the whole model the overlay says so before any demand.
    let answer = call(json!({"op": "openOverlay", "overlay": overlay(&g, 7, false)}));
    assert_eq!(answer["error"], "overlay", "{answer}");
}

#[test]
fn a_stale_block_in_a_later_round_is_refused() {
    let g = graph();
    let o = overlay(&g, 7, true);
    let (_, _, held) = serve(json!({"op": "openOverlay", "overlay": o}), &g, 7, vec![]);
    let request = json!({"op": "openOverlay", "overlay": o, "expand": ["A"]});
    let demand = call({
        let mut r = request.clone();
        r["blocks"] = json!(held);
        r
    });
    assert_eq!(demand["error"], "demand");
    let late = call(
        json!({"op": "referenceBlocks", "graph": g, "revision": 8, "demands": demand["demand"]["blocks"]}),
    );
    let mut r = request.clone();
    r["blocks"] = json!([held.clone(), late["blocks"].as_array().unwrap().clone()].concat());
    r["round"] = json!(1);
    let answer = call(r);
    assert_eq!(answer["error"], "stale", "{answer}");
    assert_eq!(answer["storeRevision"], 7);
}

#[test]
fn edges_with_an_end_outside_the_overlay_are_left_out_and_duplicates_are_refused() {
    let g = graph();
    let o = overlay(&g, 7, false);
    let plain = call(json!({"op": "openOverlay", "overlay": o, "graph": g}));
    let mut more = g.clone();
    more["edges"]
        .as_array_mut()
        .unwrap()
        .push(edge("x1", "a11", "ghost"));
    more["edges"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": "x2", "kind": "calls", "source": "a11"}));
    assert_eq!(
        call(json!({"op": "openOverlay", "overlay": o, "graph": more})),
        plain
    );
    // A resident model with one id twice is refused, not read last-wins.
    let mut twice = g.clone();
    twice["nodes"].as_array_mut().unwrap().push(node("A", None));
    let answer = call(json!({"op": "openOverlay", "overlay": o, "graph": twice}));
    assert_eq!(answer["error"], "graph", "{answer}");
}

#[test]
fn scene_edge_ids_do_not_collide() {
    let nodes = ["a>b", "c", "a", "b>c"];
    let g = json!({
        "nodes": nodes.iter().map(|i| node(i, None)).collect::<Vec<_>>(),
        "edges": [edge("e1", "a>b", "c"), edge("e2", "a", "b>c")],
    });
    let answer = call(json!({"op": "openOverlay", "overlay": overlay(&g, 1, true), "graph": g}));
    assert_eq!(answer["ok"], true, "{answer}");
    let ids = ids_of(&answer["edges"]);
    assert_eq!(answer["edges"].as_array().unwrap().len(), 2);
    assert_eq!(ids.len(), 2, "{ids:?}");
}

#[test]
fn a_very_deep_chain_is_answered() {
    // One group inside the next, 100,000 deep: depth, sizes and the walk to the visible node are linear, not quadratic.
    let n = 100_000usize;
    let id = |i: usize| format!("n{i}");
    let nodes: Vec<Value> = (0..n)
        .map(|i| {
            let up = id(i.saturating_sub(1));
            node(&id(i), (i > 0).then_some(up.as_str()))
        })
        .collect();
    let edges: Vec<Value> = (1..n)
        .map(|i| edge(&format!("e{i}"), &id(i - 1), &id(i)))
        .collect();
    let g = json!({"nodes": nodes, "edges": edges});
    let o = overlay(&g, 1, false);
    let top = call(json!({"op": "openOverlay", "overlay": o, "graph": g}));
    assert_eq!(top["ok"], true);
    assert_eq!(top["nodes"].as_array().unwrap().len(), 1);
    assert_eq!(top["nodes"][0]["below"], n - 1);
    assert_eq!(top["nodes"][0]["edgesInside"], n - 1);
    let deep = call(json!({"op": "openOverlay", "overlay": o, "graph": g, "expand": [id(n - 2)]}));
    assert_eq!(deep["ok"], true);
    assert_eq!(deep["nodes"].as_array().unwrap().len(), n);
    assert_eq!(deep["edges"].as_array().unwrap().len(), n - 1);
}
