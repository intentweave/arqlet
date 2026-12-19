//! The follow-ups of `openOverlay` (#836, ADR 0049 section 5a, provisional): a session form, the real edges of an opened child, the
//! payload of the members, an overlay delivered in pieces and the refresh to a newer revision. An overlay here is the precomputed
//! layer of the whole model (#650); it is not the overlay of #708 (`overlayAdd`), which shows hidden aspects of the drawing.
//! The expected answers come from the same request on the full graph (`graph` in the request) and from evaluators in this file
//! that attach each edge by a rule stated apart from the engine's.
use super::overlay_scene::{
    attach, call, check_positions, edge, edge_set, expected, graph, ids_of, inside_of, node,
    overlay, parents, path, set, Counted,
};
use arqlet_runtime::engine_session::EngineSession;
use arqlet_runtime::session_store::SessionStore;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

/// An answer without what only a session form (or a payload demand) adds.
fn strip(mut a: Value) -> Value {
    for key in ["loaded", "held", "refreshed", "expandDropped"] {
        a.as_object_mut().unwrap().remove(key);
    }
    a
}

/// One request on a session, answering each demand from the reference adapter over `store` (with `payload` when the demand asks
/// for it). A round sends only the blocks that the last answer's demand loaded: the session holds the earlier ones.
fn drive(
    s: &mut EngineSession,
    request: Value,
    store: &Value,
    revision: u64,
    payload: Option<&Value>,
) -> (Value, Vec<BTreeSet<String>>) {
    let mut demanded = Vec::new();
    let mut blocks: Vec<Value> = Vec::new();
    for round in 0..20 {
        let mut r = request.clone();
        if round > 0 {
            // The session holds the overlay now: the request goes on without it.
            r["op"] = json!("openOverlay");
            for key in ["overlay", "open", "done", "cursor"] {
                r.as_object_mut().unwrap().remove(key);
            }
        }
        if !blocks.is_empty() {
            r["blocks"] = json!(blocks);
        }
        r["round"] = json!(round);
        let answer = s.run_value(&r);
        if answer["error"] != "demand" {
            return (answer, demanded);
        }
        let list = answer["demand"]["blocks"].clone();
        for b in list.as_array().unwrap() {
            demanded.push(set_of(&b["ids"]));
        }
        let mut d =
            json!({"op": "referenceBlocks", "graph": store, "revision": revision, "demands": list});
        if let Some(p) = payload {
            d["payload"] = p.clone();
        }
        blocks = call(d)["blocks"].as_array().unwrap().clone();
    }
    panic!("the demand never ended");
}

/// The same request on the full graph, without what only a blocks path adds.
fn oracle(request: &Value, g: &Value) -> Value {
    let mut a = resident(request, g);
    a.as_object_mut().unwrap().remove("loaded");
    a
}

fn set_of(list: &Value) -> BTreeSet<String> {
    list.as_array()
        .unwrap()
        .iter()
        .map(|i| i.as_str().unwrap().to_string())
        .collect()
}

/// The stateless form on a store: the blocks are sent again with every round.
fn serve_stateless(
    request: Value,
    store: &Value,
    revision: u64,
    payload: Option<&Value>,
) -> (Value, Vec<BTreeSet<String>>) {
    let mut demanded = Vec::new();
    let mut blocks: Vec<Value> = Vec::new();
    for round in 0..20 {
        let mut r = request.clone();
        r["blocks"] = json!(blocks);
        r["round"] = json!(round);
        let answer = call(r);
        if answer["error"] != "demand" {
            return (answer, demanded);
        }
        let list = answer["demand"]["blocks"].clone();
        for b in list.as_array().unwrap() {
            demanded.push(set_of(&b["ids"]));
        }
        let mut d =
            json!({"op": "referenceBlocks", "graph": store, "revision": revision, "demands": list});
        if let Some(p) = payload {
            d["payload"] = p.clone();
        }
        blocks.extend(call(d)["blocks"].as_array().unwrap().clone());
    }
    panic!("the demand never ended");
}

fn resident(request: &Value, g: &Value) -> Value {
    let mut r = request.clone();
    r["graph"] = g.clone();
    r.as_object_mut().unwrap().remove("blocks");
    call(r)
}

// 1. A session form ------------------------------------------------------------------------------------------------------

#[test]
fn a_session_holds_the_overlay_and_its_blocks_between_requests() {
    let g = graph();
    let o = overlay(&g, 7, true);
    let mut s = EngineSession::default();
    // Open: the whole overlay once; the demand is the top level only.
    let open = json!({"op": "openOverlay", "open": true, "overlay": o, "revision": 7});
    let (answer, demanded) = drive(&mut s, open, &g, 7, None);
    assert_eq!(answer["ok"], true, "{answer}");
    assert_eq!(demanded, vec![set(&["A", "B", "C", "D"])]);
    assert_eq!(answer["held"]["revision"], 7);
    let plain = json!({"op": "openOverlay", "overlay": o, "revision": 7});
    assert_eq!(strip(answer), oracle(&plain, &g));
    // Opening a group: no overlay and no blocks in the request; only that group's children are demanded.
    let (answer, demanded) = drive(
        &mut s,
        json!({"op": "openOverlay", "expand": ["A"]}),
        &g,
        7,
        None,
    );
    assert_eq!(answer["ok"], true, "{answer}");
    assert_eq!(demanded, vec![set(&["A1", "A2"])]);
    let mut with_a = plain.clone();
    with_a["expand"] = json!(["A"]);
    let expected_a = oracle(&with_a, &g);
    assert_eq!(strip(answer.clone()), expected_a);
    assert_eq!(answer["held"]["expand"], json!(["A"]));
    // The set that is open stays open when a request names none; a request that names an empty list closes them.
    let (again, demanded) = drive(&mut s, json!({"op": "openOverlay"}), &g, 7, None);
    assert!(demanded.is_empty(), "{demanded:?}");
    assert_eq!(strip(again), expected_a);
    let (closed, _) = drive(
        &mut s,
        json!({"op": "openOverlay", "expand": []}),
        &g,
        7,
        None,
    );
    assert_eq!(strip(closed), oracle(&plain, &g));
    // A deeper group demands its own children only (A's are held), the ancestors open with it.
    let (deep, demanded) = drive(
        &mut s,
        json!({"op": "openOverlay", "expand": ["A1"]}),
        &g,
        7,
        None,
    );
    assert_eq!(demanded, vec![set(&["a11", "a12"])]);
    let mut with_a1 = plain.clone();
    with_a1["expand"] = json!(["A1"]);
    assert_eq!(strip(deep.clone()), oracle(&with_a1, &g));
    check_positions(&deep, &o);
    // The stateless request with its blocks sent each time gives that answer.
    let (stateless, _) = serve_stateless(with_a1.clone(), &g, 7, None);
    assert_eq!(strip(stateless), oracle(&with_a1, &g));
}

#[test]
fn the_session_form_refuses_what_it_cannot_continue() {
    let g = graph();
    let o = overlay(&g, 7, true);
    let mut s = EngineSession::default();
    // Nothing held: the request says so.
    let answer = s.run_value(&json!({"op": "openOverlay", "expand": ["A"]}));
    assert_eq!(answer["error"], "overlay", "{answer}");
    let answer = s.run_value(&json!({"op": "refreshOverlay", "overlay": o}));
    assert_eq!(answer["error"], "overlay", "{answer}");
    // Held at 7: a request for 8 is stale and nothing is applied.
    drive(
        &mut s,
        json!({"op": "openOverlay", "open": true, "overlay": o}),
        &g,
        7,
        None,
    );
    let answer = s.run_value(&json!({"op": "openOverlay", "revision": 8}));
    assert_eq!(answer["error"], "stale", "{answer}");
    assert_eq!(answer["storeRevision"], 7);
    // An unknown group is refused and the open set stays as it was.
    drive(
        &mut s,
        json!({"op": "openOverlay", "expand": ["A"]}),
        &g,
        7,
        None,
    );
    let answer = s.run_value(&json!({"op": "openOverlay", "expand": ["nope"]}));
    assert_eq!(answer["error"], "expand", "{answer}");
    let answer = s.run_value(&json!({"op": "openOverlay"}));
    assert_eq!(answer["held"]["expand"], json!(["A"]), "{answer}");
    // The stateless operation has no session: the two operations that need one say so.
    for op in ["refreshOverlay", "overlayPiece"] {
        let answer = call(json!({"op": op, "overlay": o, "revision": 7}));
        assert_eq!(answer["error"], "session", "{op}: {answer}");
    }
    // Without `open` an overlay in the request is used for that request only and held nowhere.
    let mut fresh = EngineSession::default();
    let answer = fresh.run_value(&json!({"op": "openOverlay", "overlay": o}));
    assert_eq!(answer["error"], "demand", "{answer}");
    assert_eq!(
        fresh.run_value(&json!({"op": "openOverlay"}))["error"],
        "overlay"
    );
}

#[test]
fn the_session_store_of_the_line_protocol_runs_the_same_requests() {
    // `layout-command --sessions` is `SessionStore::handle_line` over standard input.
    let g = graph();
    let o = overlay(&g, 7, true);
    let mut store = SessionStore::default();
    let opened: Value = serde_json::from_str(&store.handle_line(r#"{"session":"open"}"#)).unwrap();
    let id = opened["session"].clone();
    let mut send = |request: Value| -> Value {
        serde_json::from_str(
            &store.handle_line(&json!({"session": id, "request": request}).to_string()),
        )
        .unwrap()
    };
    let first = send(json!({"op": "openOverlay", "open": true, "overlay": o, "revision": 7}));
    assert_eq!(first["error"], "demand", "{first}");
    let blocks = call(
        json!({"op": "referenceBlocks", "graph": g, "revision": 7, "demands": first["demand"]["blocks"]}),
    );
    let answer = send(json!({"op": "openOverlay", "blocks": blocks["blocks"], "round": 1}));
    assert_eq!(answer["ok"], true, "{answer}");
    let mut oracle = resident(
        &json!({"op": "openOverlay", "overlay": o, "revision": 7}),
        &g,
    );
    oracle.as_object_mut().unwrap().remove("loaded");
    assert_eq!(strip(answer), oracle);
}

// 2. Real edges of an opened child -------------------------------------------------------------------------------------------

/// The scene's edges by a rule stated apart from the engine's: an edge is drawn from the nodes that show its ends when one end is a
/// visible child of an open group and the other end is outside that group; every other edge attaches at the outermost differing
/// containers. Returns the edges and the inside counts as `expected` does.
fn expected_real(g: &Value, open: &[&str]) -> (Counted, BTreeMap<String, u64>) {
    let p = parents(g);
    let mut opened: BTreeSet<String> = BTreeSet::new();
    for o in open {
        if !p.values().any(|up| up.as_deref() == Some(o)) {
            continue;
        }
        opened.extend(path(&p, o));
    }
    let visible =
        |id: &str| p[id].is_none() || p[id].as_ref().is_some_and(|up| opened.contains(up));
    let rep = |id: &str| path(&p, id).into_iter().rev().find(|a| visible(a)).unwrap();
    let outside = |x: &str, y: &str| match &p[x] {
        Some(group) => visible(x) && !path(&p, y).contains(group),
        None => false,
    };
    let mut edges: BTreeMap<(String, String), u64> = BTreeMap::new();
    let mut inside: BTreeMap<String, u64> = BTreeMap::new();
    for e in g["edges"].as_array().unwrap() {
        let (s, t) = (e["source"].as_str().unwrap(), e["target"].as_str().unwrap());
        let (a, b) = if outside(s, t) || outside(t, s) {
            (s.to_string(), t.to_string())
        } else {
            attach(&p, s, t)
        };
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

#[test]
fn an_opened_child_has_its_real_edges_to_nodes_outside_its_group() {
    let g = graph();
    let o = overlay(&g, 7, true);
    // Hand-written for A and A1 open: a12 to C is the edge of a12 (not of A); a11 and B exchange e1, e2 and e3, e8 (b21 is in B,
    // closed); A2 to D is the edge of A2; the edge inside A1 (e5) and the container's own (e6) stay where they are.
    let request = json!({"op": "openOverlay", "overlay": o, "revision": 7, "expand": ["A1"], "realEdges": true});
    let (answer, demanded) = serve_stateless(request.clone(), &g, 7, None);
    assert_eq!(answer["ok"], true, "{answer}");
    assert_eq!(
        demanded,
        vec![set(&["A", "A1", "A2", "B", "C", "D", "a11", "a12"])]
    );
    let hand: Counted = [
        ("a11", "B", 2),
        ("B", "a11", 2),
        ("a12", "a12", 1),
        ("a11", "a12", 1),
        ("A1", "a11", 1),
        ("a12", "C", 1),
        ("A2", "D", 1),
        ("B", "B", 0),
        ("C", "D", 1),
        ("A2", "A2", 1),
    ]
    .iter()
    .filter(|(_, _, c)| *c > 0)
    .map(|(s, t, c)| (s.to_string(), t.to_string(), *c))
    .collect();
    // b1 to b21 (e10) is inside the closed group B.
    assert_eq!(edge_set(&answer), hand);
    assert_eq!(inside_of(&answer), BTreeMap::from([("B".to_string(), 1)]));
    // The count of real edges is stated on the edge.
    let real: BTreeMap<(String, String), u64> = answer["edges"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|e| {
            Some((
                (
                    e["source"].as_str()?.to_string(),
                    e["target"].as_str()?.to_string(),
                ),
                e["real"].as_u64()?,
            ))
        })
        .collect();
    assert_eq!(real[&("a12".to_string(), "C".to_string())], 1);
    assert_eq!(real[&("a11".to_string(), "B".to_string())], 2);
    assert!(!real.contains_key(&("a11".to_string(), "a12".to_string())));
    // Without the option the same request draws the container's edges, as before.
    let mut plain = request.clone();
    plain.as_object_mut().unwrap().remove("realEdges");
    let (default, _) = serve_stateless(plain, &g, 7, None);
    assert!(edge_set(&default).contains(&("A".to_string(), "C".to_string(), 1)));
    assert!(!edge_set(&default).contains(&("a12".to_string(), "C".to_string(), 1)));
    assert!(default["edges"]
        .as_array()
        .unwrap()
        .iter()
        .all(|e| e.get("real").is_none()));
}

#[test]
fn real_edges_equal_the_evaluator_and_the_full_graph_for_every_cut() {
    let g = graph();
    for open in [
        vec![],
        vec!["A"],
        vec!["A1"],
        vec!["A1", "B"],
        vec!["b2", "A2", "C"],
        vec!["A", "B", "b2", "A1"],
    ] {
        let o = overlay(&g, 7, true);
        let request = json!({"op": "openOverlay", "overlay": o, "revision": 7, "expand": open, "realEdges": true});
        let (partial, _) = serve_stateless(request.clone(), &g, 7, None);
        assert_eq!(partial["ok"], true, "{partial}");
        let full = resident(&request, &g);
        let mut full_less = full.clone();
        full_less.as_object_mut().unwrap().remove("loaded");
        let mut partial_less = partial.clone();
        partial_less.as_object_mut().unwrap().remove("loaded");
        assert_eq!(partial_less, full_less, "{open:?}");
        let (edges, inside) = expected_real(&g, &open);
        assert_eq!(edge_set(&partial), edges, "{open:?}");
        assert_eq!(inside_of(&partial), inside, "{open:?}");
        // Links lifted by the engine (no `links` in the overlay) give the same answer on the full graph.
        let mut lifted = request.clone();
        lifted["overlay"] = overlay(&g, 7, false);
        let mut lifted_answer = resident(&lifted, &g);
        lifted_answer.as_object_mut().unwrap().remove("loaded");
        assert_eq!(lifted_answer, full_less, "{open:?}");
        // The edges of the default are the same where no child is open.
        if open.is_empty() {
            let (plain, plain_inside) = expected(&g, &open);
            assert_eq!(
                (edge_set(&partial), inside_of(&partial)),
                (plain, plain_inside)
            );
        }
    }
}

#[test]
fn real_edges_work_in_a_session_and_refuse_a_wrong_option() {
    let g = graph();
    let o = overlay(&g, 7, true);
    let mut s = EngineSession::default();
    drive(
        &mut s,
        json!({"op": "openOverlay", "open": true, "overlay": o}),
        &g,
        7,
        None,
    );
    let (answer, _) = drive(
        &mut s,
        json!({"op": "openOverlay", "expand": ["A1"], "realEdges": true}),
        &g,
        7,
        None,
    );
    let (edges, inside) = expected_real(&g, &["A1"]);
    assert_eq!(edge_set(&answer), edges);
    assert_eq!(inside_of(&answer), inside);
    let answer = call(json!({"op": "openOverlay", "overlay": o, "graph": g, "realEdges": "yes"}));
    assert_eq!(answer["error"], "realEdges", "{answer}");
}

// 3. Payload of the members ---------------------------------------------------------------------------------------------------

fn payload_of(g: &Value) -> Value {
    // One entry per node but D (a node without payload), with structure so that equality means something.
    let nodes: serde_json::Map<String, Value> = g["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|n| n["id"] != "D")
        .map(|n| {
            let id = n["id"].as_str().unwrap();
            (
                id.to_string(),
                json!({"owner": format!("team-{id}"), "size": id.len(), "tags": ["x", id]}),
            )
        })
        .collect();
    json!({"nodes": nodes})
}

#[test]
fn the_payload_of_the_shown_members_comes_with_them_and_only_theirs() {
    let g = graph();
    let o = overlay(&g, 7, true);
    let payload = payload_of(&g);
    for open in [vec![], vec!["A"], vec!["A1", "B"]] {
        let request = json!({"op": "openOverlay", "overlay": o, "revision": 7, "expand": open, "withPayload": true});
        let mut resident_request = request.clone();
        resident_request["payload"] = payload.clone();
        let full = resident(&resident_request, &g);
        assert_eq!(full["ok"], true, "{full}");
        let (partial, demanded) = serve_stateless(request.clone(), &g, 7, Some(&payload));
        assert_eq!(partial["ok"], true, "{partial}");
        let mut a = partial.clone();
        a.as_object_mut().unwrap().remove("loaded");
        let mut b = full.clone();
        b.as_object_mut().unwrap().remove("loaded");
        assert_eq!(a, b, "{open:?}");
        // Every shown node has its payload, from the store's (D has none).
        for n in partial["nodes"].as_array().unwrap() {
            let id = n["id"].as_str().unwrap();
            assert_eq!(n.get("payload"), payload["nodes"].get(id), "{id}");
        }
        // What was demanded is what is shown: the top level, then the group's children (nothing below the cut).
        let shown = ids_of(&partial["nodes"]);
        let asked: BTreeSet<String> = demanded.iter().flatten().cloned().collect();
        assert_eq!(asked, shown, "{open:?}");
        // Without the flag nothing is demanded beyond the adjacency and no node carries a payload.
        let mut plain = request.clone();
        plain.as_object_mut().unwrap().remove("withPayload");
        let (plain_answer, _) = serve_stateless(plain, &g, 7, None);
        assert!(plain_answer["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .all(|n| n.get("payload").is_none()));
    }
}

#[test]
fn a_block_that_states_no_payload_is_asked_again_and_a_wrong_one_is_refused() {
    let g = graph();
    let o = overlay(&g, 7, true);
    let payload = payload_of(&g);
    // Blocks held from a request without payload: the next request with the flag demands the payload of the same ids again.
    let plain = call(json!({"op": "openOverlay", "overlay": o, "withPayload": true}));
    let demand = &plain["demand"]["blocks"][0];
    assert_eq!(plain["error"], "demand");
    assert_eq!(demand["payload"], true, "{plain}");
    let mut s = EngineSession::default();
    let blocks_without = call(
        json!({"op": "referenceBlocks", "graph": g, "revision": 7, "demands": [{"on": "adjacency", "ids": ["A", "B", "C", "D"], "direction": "both"}]}),
    );
    let held = s.run_value(&json!({"op": "openOverlay", "open": true, "overlay": o, "withPayload": true, "blocks": blocks_without["blocks"]}));
    assert_eq!(
        held["error"], "demand",
        "a block without payload does not state it: {held}"
    );
    assert_eq!(held["demand"]["blocks"][0]["payload"], true);
    // A payload for an id the block does not list is refused.
    let mut wrong = call(
        json!({"op": "referenceBlocks", "graph": g, "revision": 7, "payload": payload, "demands": [{"on": "adjacency", "ids": ["A"], "direction": "both", "payload": true}]}),
    );
    wrong["blocks"][0]["payload"]["nodes"]["B"] = json!({"owner": "other"});
    let answer = call(
        json!({"op": "openOverlay", "overlay": o, "withPayload": true, "blocks": wrong["blocks"]}),
    );
    assert_eq!(answer["error"], "blockMismatch", "{answer}");
    // A block of another revision is stale, as for any block.
    let late = call(
        json!({"op": "referenceBlocks", "graph": g, "revision": 8, "payload": payload, "demands": [{"on": "adjacency", "ids": ["A"], "direction": "both", "payload": true}]}),
    );
    let answer = call(
        json!({"op": "openOverlay", "overlay": o, "withPayload": true, "blocks": late["blocks"]}),
    );
    assert_eq!(answer["error"], "stale", "{answer}");
    // A malformed flag.
    let answer = call(json!({"op": "openOverlay", "overlay": o, "graph": g, "withPayload": 3}));
    assert_eq!(answer["error"], "withPayload", "{answer}");
}

#[test]
fn payload_in_a_session_is_held_with_the_blocks() {
    let g = graph();
    let o = overlay(&g, 7, true);
    let payload = payload_of(&g);
    let mut s = EngineSession::default();
    drive(
        &mut s,
        json!({"op": "openOverlay", "open": true, "overlay": o, "withPayload": true}),
        &g,
        7,
        Some(&payload),
    );
    let (answer, demanded) = drive(
        &mut s,
        json!({"op": "openOverlay", "expand": ["A"], "withPayload": true}),
        &g,
        7,
        Some(&payload),
    );
    assert_eq!(demanded, vec![set(&["A1", "A2"])]);
    let a1 = answer["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["id"] == "A1")
        .unwrap();
    assert_eq!(a1["payload"], payload["nodes"]["A1"]);
    // Closed again and opened: held, no demand.
    drive(
        &mut s,
        json!({"op": "openOverlay", "expand": []}),
        &g,
        7,
        Some(&payload),
    );
    let (_, demanded) = drive(
        &mut s,
        json!({"op": "openOverlay", "expand": ["A"], "withPayload": true}),
        &g,
        7,
        Some(&payload),
    );
    assert!(demanded.is_empty(), "{demanded:?}");
}

// 4. An overlay delivered in pieces -----------------------------------------------------------------------------------------

/// The items of an overlay in the order of delivery: its nodes, then its links.
fn items(o: &Value) -> Vec<(&'static str, Value)> {
    let mut out: Vec<(&'static str, Value)> = o["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| ("nodes", n.clone()))
        .collect();
    out.extend(
        o["links"]
            .as_array()
            .unwrap()
            .iter()
            .map(|l| ("links", l.clone())),
    );
    out
}

fn piece(o: &Value, from: usize, count: usize, revision: u64, done_at_end: bool) -> Value {
    let all = items(o);
    let end = (from + count).min(all.len());
    let mut p = json!({"op": "overlayPiece", "revision": revision, "cursor": from, "nodes": [], "links": []});
    for (kind, item) in &all[from..end] {
        p[*kind].as_array_mut().unwrap().push(item.clone());
    }
    if done_at_end && end == all.len() {
        p["done"] = json!(true);
    }
    p
}

#[test]
fn an_overlay_in_pieces_equals_the_whole_overlay() {
    let g = graph();
    let o = overlay(&g, 7, true);
    let total = items(&o).len();
    for page in [1usize, 4, 7, total] {
        let mut s = EngineSession::default();
        let mut cursor = 0;
        let mut last = Value::Null;
        while cursor < total {
            let answer = s.run_value(&piece(&o, cursor, page, 7, true));
            assert_eq!(answer["ok"], true, "{answer}");
            cursor = answer["cursor"].as_u64().unwrap() as usize;
            last = answer;
        }
        assert_eq!(cursor, total);
        assert_eq!(last["done"], true, "{last}");
        // The scene of the delivered overlay equals the whole one, with the same demand.
        let (answer, demanded) = drive(
            &mut s,
            json!({"op": "openOverlay", "expand": ["A"]}),
            &g,
            7,
            None,
        );
        assert_eq!(
            demanded,
            vec![set(&["A", "A1", "A2", "B", "C", "D"])],
            "page {page}"
        );
        let mut oracle = resident(
            &json!({"op": "openOverlay", "overlay": o, "revision": 7, "expand": ["A"]}),
            &g,
        );
        oracle.as_object_mut().unwrap().remove("loaded");
        assert_eq!(strip(answer), oracle, "page {page}");
    }
}

#[test]
fn a_piece_states_its_cursor_and_a_wrong_or_stale_piece_applies_nothing() {
    let g = graph();
    let o = overlay(&g, 7, true);
    let mut s = EngineSession::default();
    let first = s.run_value(&piece(&o, 0, 5, 7, true));
    assert_eq!(first["ok"], true, "{first}");
    assert_eq!(first["cursor"], 5);
    assert_eq!(first["done"], false);
    assert_eq!(first["received"], json!({"nodes": 5, "links": 0}));
    // The same piece again (a retry that the engine saw), and ones that go back or skip ahead: refused with the cursor it expects.
    for wrong in [0usize, 3, 9] {
        let answer = s.run_value(&piece(&o, wrong, 3, 7, true));
        assert_eq!(answer["error"], "cursor", "{wrong}: {answer}");
        assert_eq!(answer["expected"], 5);
    }
    // A piece of another revision than the delivery began at is stale; the delivery goes on from where it was.
    let answer = s.run_value(&piece(&o, 5, 3, 8, true));
    assert_eq!(answer["error"], "stale", "{answer}");
    assert_eq!(answer["storeRevision"], 7);
    let answer = s.run_value(&piece(&o, 5, 3, 7, true));
    assert_eq!(answer["cursor"], 8, "{answer}");
    // The overlay is not usable before the delivery is done.
    let answer = s.run_value(&json!({"op": "openOverlay"}));
    assert_eq!(answer["error"], "overlay", "{answer}");
    assert!(
        answer["message"].as_str().unwrap().contains("delivered"),
        "{answer}"
    );
    // A delivery that is marked done before its nodes are all there is refused when the whole is checked (a link names a node
    // that was never delivered), and the delivery is dropped.
    let all_links = json!(o["links"]);
    let answer = s.run_value(&json!({"op": "overlayPiece", "revision": 7, "cursor": 8, "links": all_links, "done": true}));
    assert_eq!(answer["error"], "overlay", "{answer}");
    // The refused end dropped the delivery: a first piece begins a new one, and it can be completed.
    let total = items(&o).len();
    let answer = s.run_value(&piece(&o, 0, total, 7, true));
    assert_eq!(answer["done"], true, "{answer}");
    let (answer, _) = drive(&mut s, json!({"op": "openOverlay"}), &g, 7, None);
    assert_eq!(answer["ok"], true, "{answer}");
}

#[test]
fn a_new_delivery_leaves_the_held_overlay_until_it_is_done() {
    let g = graph();
    let o = overlay(&g, 7, true);
    let mut s = EngineSession::default();
    drive(
        &mut s,
        json!({"op": "openOverlay", "open": true, "overlay": o}),
        &g,
        7,
        None,
    );
    // A delivery of an older revision is refused at its first piece, a newer one replaces the held overlay when it is done.
    let total = items(&o).len();
    let answer = s.run_value(&piece(&o, 0, total, 6, true));
    assert_eq!(answer["error"], "stale", "{answer}");
    assert_eq!(answer["storeRevision"], 7);
    let o2 = overlay(&g, 8, true);
    let half = s.run_value(&piece(&o2, 0, 10, 8, true));
    assert_eq!(half["done"], false);
    // While it is on its way the scene is the held overlay's.
    let (during, _) = drive(&mut s, json!({"op": "openOverlay"}), &g, 7, None);
    assert_eq!(during["overlay"]["revision"], 7, "{during}");
    let done = s.run_value(&piece(&o2, 10, total, 8, true));
    assert_eq!(done["done"], true, "{done}");
    assert_eq!(done["refreshed"], json!({"from": 7, "to": 8}));
    let (after, _) = drive(&mut s, json!({"op": "openOverlay"}), &g, 8, None);
    assert_eq!(after["overlay"]["revision"], 8);
}

// 5. Refresh to a newer revision --------------------------------------------------------------------------------------------

/// The model at revision 8: a node and an edge added, a label changed, a group and its member removed with their edges.
fn newer(g: &Value) -> Value {
    let mut h = g.clone();
    h["nodes"]
        .as_array_mut()
        .unwrap()
        .retain(|n| n["id"] != "b2" && n["id"] != "b21");
    h["edges"]
        .as_array_mut()
        .unwrap()
        .retain(|e| e["id"] != "e8" && e["id"] != "e10");
    h["nodes"].as_array_mut().unwrap().push(node("E", None));
    h["edges"]
        .as_array_mut()
        .unwrap()
        .push(edge("e13", "a11", "E"));
    for n in h["nodes"].as_array_mut().unwrap() {
        if n["id"] == "D" {
            n["label"] = json!("renamed D");
        }
    }
    h
}

#[test]
fn a_refresh_brings_the_session_to_the_newer_overlay_and_equals_it_opened_there() {
    let g = graph();
    let h = newer(&g);
    let (o7, o8) = (overlay(&g, 7, true), overlay(&h, 8, true));
    let mut s = EngineSession::default();
    drive(
        &mut s,
        json!({"op": "openOverlay", "open": true, "overlay": o7}),
        &g,
        7,
        None,
    );
    let (open, _) = drive(
        &mut s,
        json!({"op": "openOverlay", "expand": ["A", "b2"]}),
        &g,
        7,
        None,
    );
    assert_eq!(open["ok"], true, "{open}");
    // The refresh keeps the groups that are open and still there, and says which went.
    let (answer, demanded) = drive(
        &mut s,
        json!({"op": "refreshOverlay", "overlay": o8, "revision": 8}),
        &h,
        8,
        None,
    );
    assert_eq!(answer["ok"], true, "{answer}");
    assert_eq!(answer["refreshed"], json!({"from": 7, "to": 8}));
    assert_eq!(answer["expandDropped"], json!(["b2"]));
    // The blocks of revision 7 are not reused: every shown node is demanded again, in one round (top level and the children of A).
    assert_eq!(demanded, vec![set(&["A", "A1", "A2", "B", "C", "D", "E"])]);
    let expected_scene = oracle(
        &json!({"op": "openOverlay", "overlay": o8, "revision": 8, "expand": ["A"]}),
        &h,
    );
    assert_eq!(strip(answer.clone()), expected_scene);
    let d = answer["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["id"] == "D")
        .unwrap();
    assert_eq!(d["label"], "renamed D");
    let (edges, inside) = expected(&h, &["A"]);
    assert_eq!(edge_set(&answer), edges);
    assert_eq!(inside_of(&answer), inside);
    check_positions(&answer, &o8);
    // The session reads at 8 now.
    let (again, demanded) = drive(&mut s, json!({"op": "openOverlay"}), &h, 8, None);
    assert!(demanded.is_empty());
    assert_eq!(strip(again), expected_scene);
}

#[test]
fn a_stale_answer_after_a_refresh_is_refused_and_nothing_is_applied() {
    let g = graph();
    let h = newer(&g);
    let (o7, o8) = (overlay(&g, 7, true), overlay(&h, 8, true));
    let mut s = EngineSession::default();
    drive(
        &mut s,
        json!({"op": "openOverlay", "open": true, "overlay": o7}),
        &g,
        7,
        None,
    );
    // A refresh to the same or an older revision, or to one that is not a number, is refused; the session stays at 7.
    for bad in [overlay(&g, 7, true), overlay(&g, 6, true)] {
        let answer = s.run_value(&json!({"op": "refreshOverlay", "overlay": bad}));
        assert_eq!(answer["error"], "stale", "{answer}");
        assert_eq!(answer["storeRevision"], 7);
    }
    let mut named = overlay(&g, 8, true);
    named["revision"] = json!("rev-8");
    let answer = s.run_value(&json!({"op": "refreshOverlay", "overlay": named}));
    assert_eq!(answer["error"], "refresh", "{answer}");
    let answer = s.run_value(&json!({"op": "refreshOverlay", "overlay": {"nodes": []}}));
    assert_eq!(answer["error"], "overlay", "{answer}");
    let (still, _) = drive(
        &mut s,
        json!({"op": "openOverlay", "revision": 7}),
        &g,
        7,
        None,
    );
    assert_eq!(still["ok"], true, "{still}");
    // The refresh demands the new revision; a late answer of the old one (the host answered before the refresh) is stale.
    let first = s.run_value(&json!({"op": "refreshOverlay", "overlay": o8, "revision": 8}));
    assert_eq!(first["error"], "demand", "{first}");
    let late = call(
        json!({"op": "referenceBlocks", "graph": g, "revision": 7, "demands": first["demand"]["blocks"]}),
    );
    let answer = s.run_value(&json!({"op": "openOverlay", "blocks": late["blocks"], "round": 1}));
    assert_eq!(answer["error"], "stale", "{answer}");
    assert_eq!(answer["storeRevision"], 8);
    // A request without `round` is answered from the held overlay (revision 7), which the refresh has not replaced yet; a request for
    // revision 8 that does not continue the refresh is stale there. Neither changed the session: the right blocks complete it.
    let answer = s.run_value(&json!({"op": "openOverlay", "revision": 7}));
    assert_eq!(answer["held"]["revision"], 7, "{answer}");
    let answer = s.run_value(&json!({"op": "openOverlay", "revision": 8}));
    assert_eq!(answer["error"], "stale", "{answer}");
    let right = call(
        json!({"op": "referenceBlocks", "graph": h, "revision": 8, "demands": first["demand"]["blocks"]}),
    );
    let done = s.run_value(
        &json!({"op": "openOverlay", "revision": 8, "blocks": right["blocks"], "round": 1}),
    );
    assert_eq!(done["ok"], true, "{done}");
    assert_eq!(done["overlay"]["revision"], 8);
    // The stateless form refuses a block of another revision than its overlay's, as before.
    let answer = call(json!({"op": "openOverlay", "overlay": o8, "blocks": late["blocks"]}));
    assert_eq!(answer["error"], "stale", "{answer}");
}

#[test]
fn a_refresh_keeps_the_options_of_the_session() {
    // Real edges and payload are asked per request; the open groups are what the session keeps.
    let g = graph();
    let h = newer(&g);
    let (o7, o8) = (overlay(&g, 7, true), overlay(&h, 8, true));
    let payload = payload_of(&h);
    let mut s = EngineSession::default();
    drive(
        &mut s,
        json!({"op": "openOverlay", "open": true, "overlay": o7, "expand": ["A1"]}),
        &g,
        7,
        None,
    );
    drive(
        &mut s,
        json!({"op": "refreshOverlay", "overlay": o8}),
        &h,
        8,
        Some(&payload),
    );
    let (answer, _) = drive(
        &mut s,
        json!({"op": "openOverlay", "realEdges": true, "withPayload": true}),
        &h,
        8,
        Some(&payload),
    );
    let (edges, inside) = expected_real(&h, &["A1"]);
    assert_eq!(edge_set(&answer), edges);
    assert_eq!(inside_of(&answer), inside);
    let a11 = answer["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["id"] == "a11")
        .unwrap();
    assert_eq!(a11["payload"], payload["nodes"]["a11"]);
}

// Review findings of #1010 --------------------------------------------------------------------------------------------------

/// A session that holds `o` (opened and completed).
fn holding(g: &Value, o: &Value, revision: u64) -> EngineSession {
    let mut s = EngineSession::default();
    let (answer, _) = drive(
        &mut s,
        json!({"op": "openOverlay", "open": true, "overlay": o}),
        g,
        revision,
        None,
    );
    assert_eq!(answer["ok"], true, "{answer}");
    s
}

fn held_revision(s: &mut EngineSession) -> Value {
    s.run_value(&json!({"op": "openOverlay"}))["held"]["revision"].clone()
}

#[test]
fn a_delivery_of_an_older_revision_never_installs_over_a_newer_overlay() {
    let g = graph();
    let h = newer(&g);
    let total = items(&overlay(&g, 5, true)).len();
    // Order 1: the delivery for 5 begins at 3; a refresh to 7 completes; the end of the delivery is stale and nothing is applied.
    let mut s = holding(&g, &overlay(&g, 3, true), 3);
    let o5 = overlay(&g, 5, true);
    assert_eq!(s.run_value(&piece(&o5, 0, 4, 5, true))["ok"], true);
    let (refreshed, _) = drive(
        &mut s,
        json!({"op": "refreshOverlay", "overlay": overlay(&h, 7, true)}),
        &h,
        7,
        None,
    );
    assert_eq!(refreshed["ok"], true, "{refreshed}");
    let end = s.run_value(&piece(&o5, 4, total, 5, true));
    assert_eq!(end["error"], "stale", "{end}");
    assert_eq!(end["storeRevision"], 7);
    assert_eq!(held_revision(&mut s), 7);
    // The refresh dropped the delivery: a piece that goes on with it is stale too, not a cursor error.
    let mut s = holding(&g, &overlay(&g, 3, true), 3);
    assert_eq!(s.run_value(&piece(&o5, 0, 4, 5, true))["ok"], true);
    drive(
        &mut s,
        json!({"op": "refreshOverlay", "overlay": overlay(&h, 7, true)}),
        &h,
        7,
        None,
    );
    let go_on = s.run_value(&piece(&o5, 4, 2, 5, true));
    assert_eq!(go_on["error"], "stale", "{go_on}");
    // A refresh that has only begun (its demand is out) also stands in the way of an older end.
    let mut s = holding(&g, &overlay(&g, 3, true), 3);
    assert_eq!(s.run_value(&piece(&o5, 0, 4, 5, true))["ok"], true);
    let begun = s.run_value(&json!({"op": "refreshOverlay", "overlay": overlay(&h, 7, true)}));
    assert_eq!(begun["error"], "demand", "{begun}");
    assert_eq!(
        s.run_value(&piece(&o5, 4, total, 5, true))["error"],
        "stale"
    );
    // Order 2: the refresh first, then a piece of 5 begins: stale.
    let first = s.run_value(&piece(&o5, 0, 3, 5, true));
    assert_eq!(first["error"], "stale", "{first}");
}

#[test]
fn a_refused_restart_changes_nothing() {
    let g = graph();
    let mut s = holding(&g, &overlay(&g, 7, true), 7);
    let o8 = overlay(&g, 8, true);
    assert_eq!(s.run_value(&piece(&o8, 0, 4, 8, true))["cursor"], 4);
    // A restart of an older revision is refused and the delivery goes on from its cursor.
    let mut restart = piece(&o8, 0, 2, 6, true);
    restart["restart"] = json!(true);
    assert_eq!(s.run_value(&restart)["error"], "stale");
    let mut restart = piece(&o8, 3, 2, 8, true);
    restart["restart"] = json!(true);
    assert_eq!(s.run_value(&restart)["error"], "cursor");
    let total = items(&o8).len();
    let rest = s.run_value(&piece(&o8, 4, total, 8, true));
    assert_eq!(rest["done"], true, "{rest}");
}

#[test]
fn an_open_or_refresh_holds_the_old_state_until_the_new_one_completes() {
    let g = graph();
    let h = newer(&g);
    let mut s = holding(&g, &overlay(&g, 7, true), 7);
    // A refresh whose demand is abandoned: a request that is not its continuation (no `round`) is answered from the held overlay.
    let begun = s.run_value(&json!({"op": "refreshOverlay", "overlay": overlay(&h, 8, true)}));
    assert_eq!(begun["error"], "demand", "{begun}");
    let still = s.run_value(&json!({"op": "openOverlay"}));
    assert_eq!(still["held"]["revision"], 7, "{still}");
    assert_eq!(
        strip(still),
        oracle(
            &json!({"op": "openOverlay", "overlay": overlay(&g, 7, true), "revision": 7}),
            &g
        )
    );
    // The refusal of a continuation (a late block) changes neither state; the right blocks then complete the refresh.
    let late = call(
        json!({"op": "referenceBlocks", "graph": g, "revision": 7, "demands": begun["demand"]["blocks"]}),
    );
    let refused = s.run_value(&json!({"op": "openOverlay", "blocks": late["blocks"], "round": 1}));
    assert_eq!(refused["error"], "stale", "{refused}");
    assert_eq!(held_revision(&mut s), 7);
    let right = call(
        json!({"op": "referenceBlocks", "graph": h, "revision": 8, "demands": begun["demand"]["blocks"]}),
    );
    let done = s.run_value(&json!({"op": "openOverlay", "blocks": right["blocks"], "round": 1}));
    assert_eq!(done["ok"], true, "{done}");
    assert_eq!(done["held"]["revision"], 8);
    // An open whose demand is abandoned, and one that is refused, leave the held overlay too.
    let open9 =
        s.run_value(&json!({"op": "openOverlay", "open": true, "overlay": overlay(&h, 9, true)}));
    assert_eq!(open9["error"], "demand");
    let refused = s.run_value(
        &json!({"op": "openOverlay", "open": true, "overlay": overlay(&h, 9, true), "revision": 5}),
    );
    assert_eq!(refused["error"], "stale");
    assert_eq!(held_revision(&mut s), 8);
}

#[test]
fn the_refresh_note_belongs_to_the_refresh_alone() {
    let g = graph();
    let h = newer(&g);
    // An unrelated open after an abandoned refresh does not say `refreshed`.
    let mut s = holding(&g, &overlay(&g, 7, true), 7);
    let begun = s.run_value(&json!({"op": "refreshOverlay", "overlay": overlay(&h, 8, true)}));
    assert_eq!(begun["refreshed"], json!({"from": 7, "to": 8}));
    let first =
        s.run_value(&json!({"op": "openOverlay", "open": true, "overlay": overlay(&h, 9, true)}));
    assert_eq!(first["error"], "demand", "{first}");
    assert!(first.get("refreshed").is_none(), "{first}");
    let (opened, _) = drive(
        &mut s,
        json!({"op": "openOverlay", "open": true, "overlay": overlay(&h, 9, true)}),
        &h,
        9,
        None,
    );
    assert_eq!(opened["ok"], true, "{opened}");
    assert!(opened.get("refreshed").is_none(), "{opened}");
    // A refused refresh keeps the note a delivery left for the next answer.
    let mut s = holding(&g, &overlay(&g, 7, true), 7);
    let o8 = overlay(&h, 8, true);
    let total = items(&o8).len();
    assert_eq!(
        s.run_value(&piece(&o8, 0, total, 8, true))["refreshed"],
        json!({"from": 7, "to": 8})
    );
    assert_eq!(
        s.run_value(&json!({"op": "refreshOverlay", "overlay": overlay(&g, 3, true)}))["error"],
        "stale"
    );
    let (next, _) = drive(&mut s, json!({"op": "openOverlay"}), &h, 8, None);
    assert_eq!(next["refreshed"], json!({"from": 7, "to": 8}), "{next}");
}

#[test]
fn an_import_ends_the_overlay_the_session_held() {
    let g = graph();
    let mut s = holding(&g, &overlay(&g, 7, true), 7);
    let o8 = overlay(&g, 8, true);
    assert_eq!(s.run_value(&piece(&o8, 0, 3, 8, true))["ok"], true);
    let small = json!({"nodes": [node("x", None)], "edges": []});
    assert_eq!(
        s.run_value(&json!({"op": "import", "graph": small, "limit": 10, "scene": false}))["ok"],
        true
    );
    assert_eq!(
        s.run_value(&json!({"op": "openOverlay"}))["error"],
        "overlay"
    );
    // The delivery went with it: a piece that goes on is a cursor error from a session that has none.
    assert_eq!(s.run_value(&piece(&o8, 3, 3, 8, true))["error"], "cursor");
}

#[test]
fn a_session_with_a_cap_refuses_an_overlay_that_does_not_fit() {
    let nodes: Vec<Value> = (0..400)
        .map(|i| json!({"id": format!("node-{i}"), "x": i, "y": i, "width": 10, "height": 10}))
        .collect();
    let mut s = EngineSession::default();
    s.set_max_bytes(Some(6_000));
    let mut cursor = 0;
    let mut refused = None;
    while cursor < nodes.len() {
        let answer = s.run_value(&json!({"op": "overlayPiece", "revision": 1, "cursor": cursor, "nodes": &nodes[cursor..cursor + 10]}));
        if answer["ok"] != true {
            refused = Some(answer);
            break;
        }
        cursor = answer["cursor"].as_u64().unwrap() as usize;
    }
    let refused = refused.expect("the delivery fits in 6,000 bytes?");
    assert_eq!(refused["error"], "tooLarge", "{refused}");
    assert_eq!(refused["cap"], 6_000);
    assert!(refused["bytes"].as_u64() > refused["cap"].as_u64());
    // The delivery stays where it was.
    let again =
        s.run_value(&json!({"op": "overlayPiece", "revision": 1, "cursor": 0, "nodes": []}));
    assert_eq!(again["expected"], cursor, "{again}");
    // A whole overlay that does not fit is refused on open and holds nothing.
    let mut s = EngineSession::default();
    s.set_max_bytes(Some(6_000));
    let big = json!({"revision": 1, "nodes": nodes, "links": []});
    let answer = s.run_value(&json!({"op": "openOverlay", "open": true, "overlay": big}));
    assert_eq!(answer["error"], "tooLarge", "{answer}");
    assert_eq!(
        s.run_value(&json!({"op": "openOverlay"}))["error"],
        "overlay"
    );
}

#[test]
fn the_overlay_operations_run_beside_an_open_batch_and_a_scope_session() {
    let g = graph();
    let o = overlay(&g, 7, true);
    // A batch that is open: the overlay reads no graph, so the allow-list names the operations and they run.
    let mut s = EngineSession::default();
    let small = json!({"nodes": [node("x", None)], "edges": []});
    assert_eq!(
        s.run_value(&json!({"op": "import", "graph": small, "limit": 10, "scene": false}))["ok"],
        true
    );
    assert_eq!(
        s.run_value(&json!({"op": "batch", "action": "begin"}))["ok"],
        true
    );
    let (answer, _) = drive(
        &mut s,
        json!({"op": "openOverlay", "open": true, "overlay": o}),
        &g,
        7,
        None,
    );
    assert_eq!(answer["ok"], true, "{answer}");
    let total = items(&o).len();
    assert_eq!(
        s.run_value(&piece(&overlay(&g, 8, true), 0, total, 8, true))["done"],
        true
    );
    // A scope session reads one store revision (`storeRevision`); the overlay's own `revision` is not that.
    let (mut scoped, opened) =
        super::scope_session::open_with(&g, &super::scope_session::scope("a11", 1), json!({}));
    assert_eq!(opened["ok"], true, "{opened}");
    let piece_answer = scoped.run_value(&piece(&o, 0, total, 99, true));
    assert_eq!(piece_answer["done"], true, "{piece_answer}");
    let (answer, _) = drive(
        &mut scoped,
        json!({"op": "openOverlay", "revision": 99}),
        &g,
        99,
        None,
    );
    assert_eq!(answer["ok"], true, "{answer}");
}

#[test]
fn links_that_count_fewer_edges_than_the_blocks_carry_are_refused() {
    let g = graph();
    let mut o = overlay(&g, 7, true);
    let link = o["links"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|l| l["source"] == "A" && l["target"] == "B")
        .unwrap();
    link["count"] = json!(1);
    let mut s = EngineSession::default();
    let (answer, _) = drive(
        &mut s,
        json!({"op": "openOverlay", "open": true, "overlay": o, "expand": ["A1"]}),
        &g,
        7,
        None,
    );
    assert_eq!(answer["error"], "overlay", "{answer}");
    assert!(
        answer["message"].as_str().unwrap().contains("A"),
        "{answer}"
    );
}
