//! Provisional (#366): a view that catches up by patch (`catchUp: "patch"`) instead of a redraw. The patch path draws what a session
//! draws that applies the same patches; a write outside the view's projection costs no layout; the cases the rule sends to a
//! redraw say why; several views of one source each catch up; and the answers do not depend on the thread count.
use arqlet_runtime::engine_session::EngineSession;
use arqlet_runtime::shared_views::SharedViewStore;
use serde_json::{json, Value};

/// Directories with files, cycles, a self-loop, parallel edges and an unresolved edge.
fn graph(dirs: usize, files: usize) -> Value {
    let mut nodes = Vec::new();
    for d in 0..dirs {
        let mut node =
            json!({"id": format!("d{d}"), "kind": "directory", "label": format!("Dir {d}")});
        if d >= 3 {
            node["parentId"] = json!(format!("d{}", d % 3));
        }
        nodes.push(node);
    }
    for f in 0..files {
        nodes.push(
            json!({"id": format!("f{f}"), "kind": "file", "label": format!("file-{f}.rs"),
            "parentId": format!("d{}", f % dirs)}),
        );
    }
    let mut edges = Vec::new();
    for f in 0..files {
        edges.push(json!({"id": format!("e{f}"), "kind": "calls", "source": format!("f{f}"), "target": format!("f{}", (f * 7 + 3) % files)}));
    }
    edges.push(json!({"id": "loop", "kind": "calls", "source": "f0", "target": "f0"}));
    edges.push(json!({"id": "par1", "kind": "calls", "source": "f1", "target": "f2"}));
    edges.push(json!({"id": "par2", "kind": "calls", "source": "f1", "target": "f2"}));
    edges.push(json!({"id": "cyc1", "kind": "calls", "source": "f4", "target": "f5"}));
    edges.push(json!({"id": "cyc2", "kind": "calls", "source": "f5", "target": "f4"}));
    edges.push(json!({"id": "dangling", "kind": "calls", "source": "f3"}));
    json!({"nodes": nodes, "edges": edges})
}

fn parse(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or_else(|e| panic!("{e}: {text}"))
}

fn open_source(store: &SharedViewStore, graph: &Value) -> u64 {
    let answer = parse(&store.open_source(&json!({"graph": graph}).to_string()));
    assert_eq!(answer["ok"], json!(true), "{answer}");
    answer["source"].as_u64().unwrap()
}

fn open_view(
    store: &SharedViewStore,
    source: u64,
    limit: u64,
    options: Option<Value>,
    catch_up: Option<&str>,
) -> u64 {
    let mut request = json!({"limit": limit});
    if let Some(options) = options {
        request["options"] = options;
    }
    if let Some(mode) = catch_up {
        request["catchUp"] = json!(mode);
    }
    let answer = parse(&store.open_view(source, &request.to_string()));
    assert_eq!(answer["ok"], json!(true), "{answer}");
    answer["view"].as_u64().unwrap()
}

fn write(store: &SharedViewStore, source: u64, patch: &Value) -> Value {
    let answer =
        parse(&store.source_run(source, &json!({"op": "patch", "patch": patch}).to_string()));
    assert_eq!(answer["ok"], json!(true), "{answer}");
    answer
}

fn session(graph: &Value, limit: u64, options: Option<Value>) -> EngineSession {
    let mut session = EngineSession::new();
    let mut request = json!({"op": "import", "graph": graph, "limit": limit});
    if let Some(options) = options {
        request["options"] = options;
    }
    let answer = parse(&session.run(&request.to_string()));
    assert_eq!(answer["ok"], json!(true), "{answer}");
    session
}

/// The ids of the nodes a view draws, in the order of its scene.
fn drawn(scene: &Value) -> Vec<String> {
    scene["scene"]["nodes"]
        .as_array()
        .map(|nodes| {
            nodes
                .iter()
                .filter_map(|n| n["id"].as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

fn scene_of(store: &SharedViewStore, view: u64) -> Value {
    parse(&store.view_run(view, r#"{"op":"scene"}"#))
}

/// A scene without the fields that count the drawing's versions or the view adds.
fn bare(mut v: Value) -> Value {
    if let Some(map) = v.as_object_mut() {
        for key in ["sourceRevision", "caughtUp", "view", "viewKey"] {
            map.remove(key);
        }
    }
    v
}

/// A patch that changes the drawing of every view of `graph(6, 40)`: a label of a file and a new file with an edge to it.
fn touching() -> Value {
    json!({"changeNodes": [{"id": "f2", "label": "file-2-renamed.rs"}],
        "nodes": [{"id": "fnew", "kind": "file", "label": "file-new.rs", "parentId": "d2"}],
        "edges": [{"id": "enew", "kind": "calls", "source": "f2", "target": "fnew"}]})
}

fn catch_up_of(answer: &Value) -> &Value {
    &answer["caughtUp"]
}

#[test]
fn a_patched_catch_up_draws_what_a_session_draws_that_applies_the_same_patch() {
    for (limit, options) in [
        (100u64, None),
        (
            100,
            Some(json!({"incrementalPatch": true, "fixedBlocks": true})),
        ),
        (30, None),
        (
            30,
            Some(json!({"incrementalPatch": true, "stableOrder": true})),
        ),
    ] {
        let g = graph(6, 40);
        let store = SharedViewStore::default();
        let source = open_source(&store, &g);
        let view = open_view(&store, source, limit, options.clone(), Some("patch"));
        let mut twin = session(&g, limit, options.clone());
        // The view and its twin start from the same drawing.
        let before = scene_of(&store, view);
        assert_eq!(
            bare(before.clone()),
            bare(parse(&twin.run(r#"{"op":"scene"}"#)))
        );
        // Pick a node the view draws, so that the patch reaches it.
        let id = drawn(&before)
            .into_iter()
            .find(|id| id.starts_with('f'))
            .expect("a file is drawn");
        let patch = json!({"changeNodes": [{"id": id, "label": "renamed"}],
            "nodes": [{"id": "fnew", "kind": "file", "label": "file-new.rs", "parentId": "d2"}],
            "edges": [{"id": "enew", "kind": "calls", "source": id, "target": "fnew"}],
            "removeEdges": ["par2"]});
        write(&store, source, &patch);
        let twin_answer = parse(&twin.run(&json!({"op": "patch", "patch": patch}).to_string()));
        assert_eq!(twin_answer["ok"], json!(true), "{twin_answer}");
        let after = scene_of(&store, view);
        let done = catch_up_of(&after);
        assert_eq!(done["catchUp"], json!("patch"), "limit {limit}: {after}");
        assert_eq!(done["rebuilt"], json!(false));
        assert_eq!(done["patches"], json!(1));
        assert_eq!(after["sourceRevision"], json!(2));
        assert_eq!(
            bare(after),
            bare(parse(&twin.run(r#"{"op":"scene"}"#))),
            "limit {limit}, options {options:?}"
        );
        // The shared read structures follow: reads of the view agree with the twin's.
        for read in [
            json!({"op": "neighbourhood", "nodeId": id, "hops": 2}),
            json!({"op": "find", "text": "renamed"}),
        ] {
            assert_eq!(
                bare(parse(&store.view_run(view, &read.to_string()))),
                bare(parse(&twin.run(&read.to_string()))),
                "{read}"
            );
        }
        // A second request does not catch up again.
        assert!(scene_of(&store, view).get("caughtUp").is_none());
    }
}

#[test]
fn several_writes_behind_are_laid_out_once_as_a_session_that_defers_them() {
    let g = graph(6, 40);
    let options = Some(json!({"incrementalPatch": true}));
    let store = SharedViewStore::default();
    let source = open_source(&store, &g);
    let view = open_view(&store, source, 100, options.clone(), Some("patch"));
    let mut twin = session(&g, 100, options);
    let patches = [
        json!({"changeNodes": [{"id": "f3", "label": "three"}]}),
        json!({"nodes": [{"id": "fa", "kind": "file", "label": "a", "parentId": "d1"}],
            "edges": [{"id": "ea", "kind": "calls", "source": "f3", "target": "fa"}]}),
        json!({"removeEdges": ["cyc2"]}),
    ];
    for (n, patch) in patches.iter().enumerate() {
        write(&store, source, patch);
        let mut request = json!({"op": "patch", "patch": patch});
        if n + 1 < patches.len() {
            request["layout"] = json!("defer");
        }
        assert_eq!(parse(&twin.run(&request.to_string()))["ok"], json!(true));
    }
    let after = scene_of(&store, view);
    assert_eq!(catch_up_of(&after)["catchUp"], json!("patch"), "{after}");
    assert_eq!(catch_up_of(&after)["patches"], json!(3));
    assert_eq!(after["sourceRevision"], json!(4));
    assert_eq!(bare(after), bare(parse(&twin.run(r#"{"op":"scene"}"#))));
}

#[test]
fn a_write_outside_the_view_costs_no_layout() {
    // A view at its limit: a node added to the graph does not join it, and an edge to it is not drawn.
    let g = graph(6, 40);
    let store = SharedViewStore::default();
    let source = open_source(&store, &g);
    let view = open_view(&store, source, 12, None, Some("patch"));
    let before = scene_of(&store, view);
    let nodes = drawn(&before);
    assert!(nodes.len() >= 12, "the view is at its limit");
    let mut outsiders = (0..40)
        .map(|f| format!("f{f}"))
        .filter(|id| !nodes.contains(id));
    let outside = outsiders.next().expect("a file outside the view");
    let other = outsiders.next().expect("another file outside the view");
    write(
        &store,
        source,
        &json!({"nodes": [{"id": "fx", "kind": "file", "label": "x", "parentId": "d0"}],
            "edges": [{"id": "ex", "kind": "calls", "source": other, "target": "fx"}],
            "removeNodes": [outside.clone()]}),
    );
    let after = scene_of(&store, view);
    let done = catch_up_of(&after);
    assert_eq!(done["catchUp"], json!("none"), "{after}");
    assert!(done["reason"].is_string());
    assert_eq!(done["rebuilt"], json!(false));
    assert_eq!(after["sourceRevision"], json!(2));
    // The drawing is the one it was: same scene, same versions.
    assert_eq!(bare(after.clone()), bare(before));
    // The view reads the new graph (the node the write removed is gone, the new one is not drawn but exists).
    let gone = parse(&store.view_run(
        view,
        &json!({"op": "details", "nodeId": outside}).to_string(),
    ));
    assert_eq!(gone["ok"], json!(false), "{gone}");
    let new = parse(&store.view_run(view, &json!({"op": "details", "nodeId": "fx"}).to_string()));
    assert_eq!(new["ok"], json!(true), "{new}");
    assert_eq!(new["sourceRevision"], json!(2));
    // It then patches the next write that reaches it, from the graph it holds.
    let id = nodes.iter().find(|id| id.starts_with('f')).unwrap();
    write(
        &store,
        source,
        &json!({"changeNodes": [{"id": id, "label": "seen"}]}),
    );
    let later = scene_of(&store, view);
    assert_eq!(catch_up_of(&later)["catchUp"], json!("patch"), "{later}");
}

#[test]
fn many_writes_outside_the_view_cost_no_layout_either() {
    // More writes behind than a patch may take: none of them touches the view, so it takes the new graph and draws nothing.
    let g = graph(6, 40);
    let store = SharedViewStore::default();
    let source = open_source(&store, &g);
    let view = open_view(&store, source, 12, None, Some("patch"));
    let before = scene_of(&store, view);
    let nodes = drawn(&before);
    let outside = (0..40)
        .map(|f| format!("f{f}"))
        .find(|id| !nodes.contains(id))
        .expect("a file outside the view");
    for n in 0..20 {
        write(
            &store,
            source,
            &json!({"changeNodes": [{"id": outside, "label": format!("w{n}")}]}),
        );
    }
    let after = scene_of(&store, view);
    let done = catch_up_of(&after);
    assert_eq!(done["catchUp"], json!("none"), "{after}");
    assert_eq!(done["rebuilt"], json!(false));
    assert_eq!(bare(after), bare(before));
}

#[test]
fn the_fallbacks_redraw_and_say_why() {
    let g = graph(6, 40);
    let store = SharedViewStore::default();
    let source = open_source(&store, &g);
    let reason_of = |answer: &Value| -> String {
        let done = catch_up_of(answer);
        assert_eq!(done["catchUp"], json!("redraw"), "{answer}");
        assert_eq!(done["rebuilt"], json!(true));
        done["reason"].as_str().expect("a reason").to_string()
    };

    // The default: a redraw, as before, with no reason to give.
    let plain = open_view(&store, source, 100, None, None);
    // A view with edits and a write that removes a node of its selection.
    let edited = open_view(&store, source, 100, None, Some("patch"));
    let toggled = parse(&store.view_run(edited, r#"{"op":"toggle","nodeId":"d1"}"#));
    assert_eq!(toggled["ok"], json!(true), "{toggled}");
    // A view that abstracts.
    let abstracting = open_view(
        &store,
        source,
        100,
        Some(json!({"levelOfDetail": {"depth": 1}})),
        Some("patch"),
    );
    // A view that opened without a layout.
    let deferred = parse(&store.open_view(
        source,
        &json!({"limit": 100, "layout": "defer", "catchUp": "patch"}).to_string(),
    ));
    let deferred = deferred["view"].as_u64().unwrap();
    // A view that is behind a log the source has cut.
    let behind = open_view(&store, source, 100, None, Some("patch"));
    // One that changes more than a twentieth of itself.
    let big = open_view(&store, source, 100, None, Some("patch"));

    write(&store, source, &json!({"removeNodes": ["f9"]}));
    let answer = parse(&store.view_run(plain, r#"{"op":"scene"}"#));
    assert_eq!(catch_up_of(&answer)["catchUp"], json!("redraw"));
    assert!(catch_up_of(&answer).get("reason").is_none());
    let reason = reason_of(&parse(&store.view_run(edited, r#"{"op":"scene"}"#)));
    assert!(reason.contains("edits"), "{reason}");
    let reason = reason_of(&parse(&store.view_run(abstracting, r#"{"op":"scene"}"#)));
    assert!(reason.contains("abstracts"), "{reason}");
    let reason = reason_of(&parse(&store.view_run(deferred, r#"{"op":"scene"}"#)));
    assert!(reason.contains("pending"), "{reason}");

    // Too many writes behind.
    for n in 0..20 {
        write(
            &store,
            source,
            &json!({"changeNodes": [{"id": "f1", "label": format!("w{n}")}]}),
        );
    }
    let reason = reason_of(&parse(&store.view_run(behind, r#"{"op":"scene"}"#)));
    assert!(reason.contains("writes behind"), "{reason}");

    // Too many revisions behind for the source's history.
    for n in 0..70 {
        write(
            &store,
            source,
            &json!({"changeNodes": [{"id": "f1", "label": format!("v{n}")}]}),
        );
    }
    let reason = reason_of(&parse(&store.view_run(big, r#"{"op":"scene"}"#)));
    assert!(reason.contains("no longer holds"), "{reason}");

    // More than a twentieth of the view changes at once.
    let fresh = open_view(&store, source, 100, None, Some("patch"));
    let nodes: Vec<Value> = (0..80)
        .map(|n| json!({"id": format!("big{n}"), "kind": "file", "label": "b", "parentId": "d0"}))
        .collect();
    write(&store, source, &json!({"nodes": nodes}));
    let reason = reason_of(&parse(&store.view_run(fresh, r#"{"op":"scene"}"#)));
    assert!(reason.contains("more than one in"), "{reason}");

    // A view patched many revisions since it was drawn is drawn again (the drift limit).
    let drifting = open_view(&store, source, 100, None, Some("patch"));
    let mut redrawn = None;
    for n in 0..40 {
        write(
            &store,
            source,
            &json!({"changeNodes": [{"id": "f2", "label": format!("d{n}")}]}),
        );
        let answer = scene_of(&store, drifting);
        if catch_up_of(&answer)["catchUp"] == json!("redraw") {
            redrawn = Some((n, reason_of(&answer)));
            break;
        }
        assert_eq!(catch_up_of(&answer)["catchUp"], json!("patch"));
    }
    let (n, reason) = redrawn.expect("the drift limit redraws");
    assert_eq!(n, 32, "after 32 patched revisions: {reason}");
    assert!(reason.contains("since it was drawn"), "{reason}");
    // After a redraw it patches again.
    write(
        &store,
        source,
        &json!({"changeNodes": [{"id": "f2", "label": "after"}]}),
    );
    assert_eq!(
        catch_up_of(&scene_of(&store, drifting))["catchUp"],
        json!("patch")
    );
}

#[test]
fn a_content_write_is_none_in_either_mode() {
    let g = graph(6, 40);
    let store = SharedViewStore::default();
    let source = open_source(&store, &g);
    for mode in ["redraw", "patch"] {
        let view = open_view(&store, source, 100, None, Some(mode));
        let before = scene_of(&store, view);
        let w = parse(&store.source_run(
            source,
            &json!({"op": "payload", "set": [{"id": "f1", "properties": {"k": mode}}]}).to_string(),
        ));
        assert_eq!(w["ok"], json!(true), "{w}");
        let after = scene_of(&store, view);
        assert_eq!(catch_up_of(&after)["catchUp"], json!("none"), "{after}");
        assert_eq!(bare(after), bare(before));
    }
}

#[test]
fn several_views_over_one_source_each_catch_up_correctly() {
    let g = graph(6, 40);
    let store = SharedViewStore::default();
    let source = open_source(&store, &g);
    let specs: Vec<(u64, Option<Value>, Option<&str>)> = vec![
        (100, None, Some("patch")),
        (100, Some(json!({"incrementalPatch": true})), Some("patch")),
        (30, None, Some("patch")),
        (100, None, None),
    ];
    let views: Vec<u64> = specs
        .iter()
        .map(|(limit, options, mode)| open_view(&store, source, *limit, options.clone(), *mode))
        .collect();
    let mut twins: Vec<EngineSession> = specs
        .iter()
        .map(|(limit, options, _)| session(&g, *limit, options.clone()))
        .collect();
    let patch = touching();
    write(&store, source, &patch);
    // Each view catches up on its own request; the order does not matter.
    for n in [3usize, 1, 0, 2] {
        let (limit, _, mode) = &specs[n];
        let answer = scene_of(&store, views[n]);
        assert_eq!(answer["sourceRevision"], json!(2));
        let done = catch_up_of(&answer);
        if mode.is_some() && (*limit == 100 || done["catchUp"] == json!("patch")) {
            let twin = parse(&twins[n].run(&json!({"op": "patch", "patch": patch}).to_string()));
            assert_eq!(twin["ok"], json!(true), "{twin}");
            if done["catchUp"] == json!("patch") {
                assert_eq!(
                    bare(answer),
                    bare(parse(&twins[n].run(r#"{"op":"scene"}"#))),
                    "view {n}"
                );
            }
        } else {
            assert_eq!(done["catchUp"], json!("redraw"), "view {n}: {answer}");
        }
    }
    // Reads agree across the views that hold the new graph.
    for view in &views {
        let found = parse(&store.view_run(*view, r#"{"op":"details","nodeId":"fnew"}"#));
        assert_eq!(found["ok"], json!(true), "{found}");
    }
}

#[test]
fn edge_direction_cycles_loops_and_parallel_edges_survive_a_patched_catch_up() {
    let g = graph(6, 40);
    let store = SharedViewStore::default();
    let source = open_source(&store, &g);
    let view = open_view(&store, source, 100, None, Some("patch"));
    write(
        &store,
        source,
        &json!({"edges": [
            {"id": "n1", "kind": "calls", "source": "f6", "target": "f6"},
            {"id": "n2", "kind": "calls", "source": "f7", "target": "f8"},
            {"id": "n3", "kind": "calls", "source": "f7", "target": "f8"},
            {"id": "n4", "kind": "calls", "source": "f8", "target": "f7"}]}),
    );
    // Whichever path ran (the patched drawing of a small graph may be refused by the guard and drawn again), the edges are complete
    // and run the way they were written.
    let scene = scene_of(&store, view);
    assert!(
        ["patch", "redraw"].contains(&catch_up_of(&scene)["catchUp"].as_str().unwrap()),
        "{scene}"
    );
    let edges = scene["scene"]["routes"].as_array().expect("routes");
    for (id, source, target) in [
        ("n1", "f6", "f6"),
        ("n2", "f7", "f8"),
        ("n3", "f7", "f8"),
        ("n4", "f8", "f7"),
    ] {
        let edge = edges
            .iter()
            .find(|e| e["id"] == json!(id))
            .unwrap_or_else(|| panic!("{id} is drawn"));
        assert_eq!(edge["source"], json!(source), "{id}");
        assert_eq!(edge["target"], json!(target), "{id}");
        assert!(
            edge["points"].as_array().is_some_and(|p| p.len() >= 2),
            "{id} has a route: {edge}"
        );
    }
    assert!(scene["scene"]["routes"]
        .as_array()
        .unwrap()
        .iter()
        .all(|r| r["invalid"] == json!(false)));
}

#[test]
fn the_catch_up_option_is_part_of_the_descriptor_and_default_stays_out() {
    let g = graph(6, 40);
    let store = SharedViewStore::default();
    let source = open_source(&store, &g);
    let plain = open_view(&store, source, 20, None, None);
    let redraw = open_view(&store, source, 20, None, Some("redraw"));
    let patch = open_view(&store, source, 20, None, Some("patch"));
    let key = |view: u64| parse(&store.view_run(view, r#"{"op":"descriptor"}"#));
    let (a, b, c) = (key(plain), key(redraw), key(patch));
    assert_eq!(a["viewKey"], b["viewKey"], "the default is left out");
    assert!(a["descriptor"].get("catchUp").is_none());
    assert_ne!(a["viewKey"], c["viewKey"]);
    assert_eq!(c["descriptor"]["catchUp"], json!("patch"));
    // A descriptor opens a view with the option; a request beside a descriptor, or a bad value, is refused.
    let again =
        parse(&store.open_view(source, &json!({"descriptor": c["descriptor"]}).to_string()));
    assert_eq!(again["ok"], json!(true), "{again}");
    assert_eq!(again["viewKey"], c["viewKey"]);
    let bad = parse(&store.open_view(
        source,
        &json!({"limit": 5, "catchUp": "sometimes"}).to_string(),
    ));
    assert_eq!(bad["ok"], json!(false), "{bad}");
    let beside = parse(&store.open_view(
        source,
        &json!({"descriptor": c["descriptor"], "catchUp": "patch"}).to_string(),
    ));
    assert_eq!(beside["ok"], json!(false), "{beside}");
}

#[test]
fn a_patched_catch_up_gives_the_same_bytes_for_any_thread_count() {
    // The view layer is synchronous; `threads` is an option of refinement and of the layout's parallel phases.
    let g = graph(6, 40);
    let mut seen: Option<String> = None;
    for threads in [1u64, 2, 4] {
        let options = Some(json!({"incrementalPatch": true, "threads": threads}));
        let store = SharedViewStore::default();
        let source = open_source(&store, &g);
        let view = open_view(&store, source, 100, options, Some("patch"));
        write(&store, source, &touching());
        write(&store, source, &json!({"removeEdges": ["cyc1"]}));
        let scene = scene_of(&store, view);
        assert_eq!(catch_up_of(&scene)["catchUp"], json!("patch"), "{scene}");
        let text = bare(scene).to_string();
        match &seen {
            None => seen = Some(text),
            Some(first) => assert_eq!(first, &text, "threads {threads}"),
        }
    }
}

#[test]
fn a_view_never_takes_a_new_graph_for_the_old_one_whatever_the_writes_before() {
    // The source frees the graph of every revision it leaves; a view tells its graph by a counter of the writes, not by an address.
    let g = graph(6, 40);
    let store = SharedViewStore::default();
    let source = open_source(&store, &g);
    let views: Vec<u64> = ["redraw", "patch"]
        .iter()
        .map(|mode| open_view(&store, source, 100, None, Some(mode)))
        .collect();
    for round in 0..12 {
        let id = format!("n{round}");
        write(
            &store,
            source,
            &json!({"nodes": [{"id": id, "kind": "file", "label": "n", "parentId": "d0"}]}),
        );
        write(
            &store,
            source,
            &json!({"changeNodes": [{"id": id.clone(), "label": format!("renamed {round}")}]}),
        );
        for view in &views {
            let found =
                parse(&store.view_run(*view, &json!({"op": "details", "nodeId": id}).to_string()));
            assert_eq!(found["ok"], json!(true), "round {round}: {found}");
            assert_eq!(found["sourceRevision"], json!(1 + 2 * (round + 1)));
        }
    }
}

#[test]
fn a_patched_drawing_that_is_much_worse_than_the_one_before_is_drawn_again() {
    // Four edges added to a view of 46 nodes: a patch lays it out from the earlier places and has 100 crossings where the drawing
    // before had 22; the guard (half again, plus room) draws the view again, and the answer says so. It is the redraw that stays.
    let g = graph(6, 40);
    let store = SharedViewStore::default();
    let source = open_source(&store, &g);
    let view = open_view(&store, source, 100, None, Some("patch"));
    let twin_view = open_view(&store, source, 100, None, None);
    let edges: Vec<Value> = [
        ("n1", "f6", "f6"),
        ("n2", "f7", "f8"),
        ("n3", "f7", "f8"),
        ("n4", "f8", "f7"),
    ]
    .iter()
    .map(|(id, s, t)| json!({"id": id, "kind": "calls", "source": s, "target": t}))
    .collect();
    write(&store, source, &json!({"edges": edges}));
    let answer = scene_of(&store, view);
    let done = catch_up_of(&answer);
    assert_eq!(done["catchUp"], json!("redraw"), "{answer}");
    assert_eq!(done["rebuilt"], json!(true));
    let reason = done["reason"].as_str().unwrap();
    assert!(reason.contains("the patched drawing has"), "{reason}");
    // What stays is what a redraw gives: the drawing of the view that never patched.
    let redrawn = scene_of(&store, twin_view);
    let (mut a, mut b) = (bare(answer), bare(redrawn));
    for v in [&mut a, &mut b] {
        for key in ["revision", "layoutVersion"] {
            v["scene"].as_object_mut().unwrap().remove(key);
        }
    }
    assert_eq!(a, b);
}
