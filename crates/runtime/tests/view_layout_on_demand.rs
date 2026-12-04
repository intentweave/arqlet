//! Provisional (#366, step 2): layout on demand for views over a shared source. A write never lays a view out by itself (unless the
//! view asks, `layoutOn: "write"`); a view that is behind catches up on the first request that needs it (writes coalesced); under
//! `layoutOn: "draw"` a `query` is answered from the new graph and `memory` by the view as it is, both saying that the view is
//! behind; `ifBehind: "answer"` gives the old drawing marked as behind; and the source stages each write once for all its views.
use arqlet_runtime::shared_views::SharedViewStore;
use serde_json::{json, Value};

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

fn open_source_with(store: &SharedViewStore, graph: &Value, shared_staging: bool) -> u64 {
    let mut request = json!({"graph": graph});
    if !shared_staging {
        request["sharedStaging"] = json!(false);
    }
    let answer = parse(&store.open_source(&request.to_string()));
    assert_eq!(answer["ok"], json!(true), "{answer}");
    answer["source"].as_u64().unwrap()
}

fn open_source(store: &SharedViewStore, graph: &Value) -> u64 {
    open_source_with(store, graph, true)
}

fn open_view(store: &SharedViewStore, source: u64, request: Value) -> u64 {
    let answer = parse(&store.open_view(source, &request.to_string()));
    assert_eq!(answer["ok"], json!(true), "{answer}");
    answer["view"].as_u64().unwrap()
}

fn write_answer(store: &SharedViewStore, source: u64, patch: &Value) -> Value {
    let answer =
        parse(&store.source_run(source, &json!({"op": "patch", "patch": patch}).to_string()));
    assert_eq!(answer["ok"], json!(true), "{answer}");
    answer
}

fn write(store: &SharedViewStore, source: u64, patch: &Value) {
    write_answer(store, source, patch);
}

fn run(store: &SharedViewStore, view: u64, request: Value) -> Value {
    parse(&store.view_run(view, &request.to_string()))
}

fn scene_of(store: &SharedViewStore, view: u64) -> Value {
    run(store, view, json!({"op": "scene"}))
}

/// A scene without the fields the view layer adds.
fn bare(mut v: Value) -> Value {
    if let Some(map) = v.as_object_mut() {
        for key in [
            "sourceRevision",
            "caughtUp",
            "view",
            "viewKey",
            "behind",
            "viewRevision",
            "laidOut",
        ] {
            map.remove(key);
        }
    }
    v
}

fn rename(id: &str, label: &str) -> Value {
    json!({"changeNodes": [{"id": id, "label": label}]})
}

/// A patch that adds a node and an edge to it, so that it changes the drawing of a view that shows `id`.
fn grow(n: usize, id: &str) -> Value {
    json!({"nodes": [{"id": format!("g{n}"), "kind": "file", "label": format!("g{n}"), "parentId": "d1"}],
        "edges": [{"id": format!("ge{n}"), "kind": "calls", "source": id, "target": format!("g{n}")}]})
}

#[test]
fn a_write_lays_no_view_out_and_the_first_drawing_request_catches_up_once_for_all_writes() {
    let g = graph(6, 40);
    let store = SharedViewStore::default();
    let source = open_source(&store, &g);
    for catch_up in ["redraw", "patch"] {
        let view = open_view(
            &store,
            source,
            json!({"limit": 100, "catchUp": catch_up, "layoutOn": "draw"}),
        );
        let before = scene_of(&store, view);
        let first = before["sourceRevision"].as_u64().unwrap();
        for n in 0..5 {
            let w = write_answer(&store, source, &grow(1000 * first as usize + n, "f2"));
            assert!(w.get("laidOut").is_none(), "{w}");
        }
        let last = first + 5;
        // Nothing has laid the view out: it says it is behind, and holds the revision of its drawing.
        let memory = run(&store, view, json!({"op": "memory"}));
        assert_eq!(memory["behind"], json!(true), "{memory}");
        assert_eq!(memory["viewRevision"], json!(first));
        assert_eq!(memory["sourceRevision"], json!(last));
        assert!(memory.get("caughtUp").is_none());
        // The first request that needs the drawing catches up once, for the five writes.
        let after = scene_of(&store, view);
        let done = &after["caughtUp"];
        assert_eq!(done["from"], json!(first), "{after}");
        assert_eq!(done["to"], json!(last));
        if catch_up == "patch" {
            assert_eq!(done["catchUp"], json!("patch"), "{after}");
            assert_eq!(done["patches"], json!(5));
        } else {
            assert_eq!(done["catchUp"], json!("redraw"));
        }
        assert!(after.get("behind").is_none());
        assert!(scene_of(&store, view).get("caughtUp").is_none());
        let memory = run(&store, view, json!({"op": "memory"}));
        assert!(memory.get("behind").is_none(), "{memory}");
    }
}

#[test]
fn the_default_catches_up_on_the_first_request_of_any_kind_as_before() {
    let g = graph(6, 40);
    let store = SharedViewStore::default();
    let source = open_source(&store, &g);
    let view = open_view(&store, source, json!({"limit": 100, "layoutOn": "request"}));
    let plain = open_view(&store, source, json!({"limit": 100}));
    write(&store, source, &grow(1, "f2"));
    // `memory` is a request: the view catches up first (both spellings of the default are one view).
    for v in [view, plain] {
        let memory = run(&store, v, json!({"op": "memory"}));
        assert_eq!(memory["caughtUp"]["to"], json!(2), "{memory}");
        assert!(memory.get("behind").is_none());
    }
    let key = |v: u64| run(&store, v, json!({"op": "descriptor"}))["viewKey"].clone();
    assert_eq!(key(view), key(plain));
    let d = run(&store, view, json!({"op": "descriptor"}));
    assert!(d["descriptor"].get("layoutOn").is_none(), "{d}");
}

#[test]
fn layout_on_is_part_of_the_descriptor_and_a_bad_value_is_refused() {
    let g = graph(6, 40);
    let store = SharedViewStore::default();
    let source = open_source(&store, &g);
    let draw = open_view(&store, source, json!({"limit": 20, "layoutOn": "draw"}));
    let eager = open_view(&store, source, json!({"limit": 20, "layoutOn": "write"}));
    let plain = open_view(&store, source, json!({"limit": 20}));
    let d = |v: u64| run(&store, v, json!({"op": "descriptor"}));
    let (a, b, c) = (d(draw), d(eager), d(plain));
    assert_eq!(a["descriptor"]["layoutOn"], json!("draw"));
    assert_eq!(b["descriptor"]["layoutOn"], json!("write"));
    assert_ne!(a["viewKey"], b["viewKey"]);
    assert_ne!(a["viewKey"], c["viewKey"]);
    let again =
        parse(&store.open_view(source, &json!({"descriptor": a["descriptor"]}).to_string()));
    assert_eq!(again["viewKey"], a["viewKey"], "{again}");
    let bad = parse(&store.open_view(
        source,
        &json!({"limit": 5, "layoutOn": "later"}).to_string(),
    ));
    assert_eq!(bad["ok"], json!(false), "{bad}");
    let beside = parse(&store.open_view(
        source,
        &json!({"descriptor": a["descriptor"], "layoutOn": "draw"}).to_string(),
    ));
    assert_eq!(beside["ok"], json!(false), "{beside}");
}

#[test]
fn eager_views_are_laid_out_by_the_write_and_draw_what_a_lazy_view_draws() {
    let g = graph(6, 40);
    for catch_up in ["redraw", "patch"] {
        let store = SharedViewStore::default();
        let source = open_source(&store, &g);
        let eager = open_view(
            &store,
            source,
            json!({"limit": 100, "catchUp": catch_up, "layoutOn": "write"}),
        );
        let lazy = open_view(&store, source, json!({"limit": 100, "catchUp": catch_up}));
        let w = write_answer(&store, source, &grow(1, "f2"));
        assert_eq!(w["laidOut"], json!([eager]), "{w}");
        // Eager: already on the new revision, nothing left to catch up, and no `behind`.
        let revision = w["sourceRevision"].as_u64().unwrap();
        let drawn = scene_of(&store, eager);
        assert!(drawn.get("caughtUp").is_none(), "{drawn}");
        assert_eq!(drawn["sourceRevision"], json!(revision));
        // Lazy: catches up when read; the same drawing, byte for byte, apart from the report of the catch-up.
        let later = scene_of(&store, lazy);
        assert!(later.get("caughtUp").is_some());
        assert_eq!(bare(drawn), bare(later), "{catch_up}");
        // A write that publishes no revision (a refused one) lays nothing out and says nothing.
        let refused = parse(&store.source_run(
            source,
            &json!({"op": "patch", "patch": {"removeNodes": ["nope"]}}).to_string(),
        ));
        assert!(refused.get("laidOut").is_none(), "{refused}");
        // Nor does one that answers `ok` without publishing a revision (a `diff` that is not applied).
        let dry = parse(&store.source_run(
            source,
            &json!({"op": "diff", "graph": g, "apply": false}).to_string(),
        ));
        assert_eq!(dry["ok"], json!(true), "{dry}");
        assert!(dry.get("laidOut").is_none(), "{dry}");
    }
}

#[test]
fn a_view_that_cannot_be_laid_out_by_the_write_is_named_not_hidden() {
    // An eager view whose catch-up fails is reported by the write; the write itself stands.
    let g = graph(6, 40);
    let store = SharedViewStore::default();
    let source = open_source(&store, &g);
    let eager = open_view(&store, source, json!({"limit": 100, "layoutOn": "write"}));
    let w = write_answer(&store, source, &grow(1, "f2"));
    assert_eq!(w["laidOut"], json!([eager]));
    assert!(w.get("layoutFailed").is_none());
}

#[cfg(feature = "query")]
#[test]
fn a_query_to_a_view_that_is_behind_is_answered_from_the_new_graph_without_a_layout() {
    let g = graph(6, 40);
    let store = SharedViewStore::default();
    let source = open_source(&store, &g);
    let draw = open_view(&store, source, json!({"limit": 100, "layoutOn": "draw"}));
    let request =
        json!({"op": "query", "query": "MATCH (n {label: 'brand new'}) RETURN n.id AS id"});
    write(
        &store,
        source,
        &json!({"nodes": [{"id": "fnew", "kind": "file", "label": "brand new", "parentId": "d1"}],
            "edges": [{"id": "enew", "kind": "calls", "source": "f2", "target": "fnew"}]}),
    );
    let answer = run(&store, draw, request.clone());
    assert_eq!(answer["ok"], json!(true), "{answer}");
    assert_eq!(answer["behind"], json!(true));
    assert_eq!(answer["viewRevision"], json!(1));
    assert_eq!(answer["sourceRevision"], json!(2));
    assert_eq!(answer["answeredBy"], json!("source"));
    assert!(answer.get("caughtUp").is_none());
    // The view was not laid out: it is still behind.
    let memory = run(&store, draw, json!({"op": "memory"}));
    assert_eq!(memory["behind"], json!(true), "{memory}");
    // It is the answer of the source, and the answer a caught-up view gives, apart from what names the revision it came from.
    let from_source = parse(&store.source_read(source, &request.to_string()));
    let strip = |mut v: Value| {
        if let Some(map) = v.as_object_mut() {
            for key in ["behind", "viewRevision", "answeredBy"] {
                map.remove(key);
            }
        }
        v
    };
    assert_eq!(strip(answer.clone()), from_source);
    let lazy = open_view(&store, source, json!({"limit": 100}));
    assert_eq!(strip(run(&store, lazy, request.clone())), from_source);
    assert_eq!(answer["rows"].as_array().map(Vec::len), Some(1), "{answer}");
    // A request that needs the drawing catches it up, and the next query is an ordinary one.
    assert!(scene_of(&store, draw)["caughtUp"].is_object());
    let after = run(&store, draw, request);
    assert!(
        after.get("behind").is_none() && after.get("answeredBy").is_none(),
        "{after}"
    );
}

#[test]
fn if_behind_answer_gives_the_old_drawing_marked_as_behind_and_applies_nothing() {
    let g = graph(6, 40);
    let store = SharedViewStore::default();
    let source = open_source(&store, &g);
    let view = open_view(&store, source, json!({"limit": 100, "catchUp": "patch"}));
    let before = scene_of(&store, view);
    // Up to date: the option changes nothing.
    let same = run(&store, view, json!({"op": "scene", "ifBehind": "answer"}));
    assert!(same.get("behind").is_none(), "{same}");
    assert_eq!(bare(same), bare(before.clone()));
    write(&store, source, &grow(1, "f2"));
    write(&store, source, &rename("f3", "renamed"));
    let old = run(&store, view, json!({"op": "scene", "ifBehind": "answer"}));
    assert_eq!(old["ok"], json!(true), "{old}");
    assert_eq!(old["behind"], json!(true));
    assert_eq!(old["viewRevision"], json!(1));
    assert_eq!(old["sourceRevision"], json!(3));
    assert!(old.get("caughtUp").is_none());
    // The drawing the host had, with its revisions: it can draw it, and its own edits are still checked against it.
    assert_eq!(bare(old.clone()), bare(before.clone()));
    assert_eq!(old["scene"]["revision"], before["scene"]["revision"]);
    // Asking again, or reading memory, still finds it behind: nothing was caught up.
    let again = run(&store, view, json!({"op": "scene", "ifBehind": "answer"}));
    assert_eq!(again["behind"], json!(true));
    // Only a scene is answered so; anything else needs the view caught up, and says so without changing the view.
    let details = run(
        &store,
        view,
        json!({"op": "details", "nodeId": "f2", "ifBehind": "answer"}),
    );
    assert_eq!(details["ok"], json!(false), "{details}");
    assert_eq!(details["behind"], json!(true));
    assert!(details["error"].as_str().unwrap().contains("ifBehind"));
    let bad = run(&store, view, json!({"op": "scene", "ifBehind": "maybe"}));
    assert_eq!(bad["ok"], json!(false), "{bad}");
    // Then the request that does need the drawing catches up (both writes, once) and the old one is gone.
    let now = scene_of(&store, view);
    assert_eq!(now["caughtUp"]["to"], json!(3), "{now}");
    assert_eq!(now["caughtUp"]["patches"], json!(2));
    assert!(now["scene"]["revision"].as_u64() > before["scene"]["revision"].as_u64());
    // A request that names the old drawing after the catch-up is refused as stale, never applied.
    let stale = run(
        &store,
        view,
        json!({"op": "toggle", "nodeId": "d1", "expectedRevision": before["scene"]["revision"]}),
    );
    assert_eq!(stale["ok"], json!(false), "{stale}");
}

#[test]
fn if_behind_answer_has_no_drawing_to_give_while_the_first_layout_is_pending() {
    let g = graph(6, 40);
    let store = SharedViewStore::default();
    let source = open_source(&store, &g);
    let view = open_view(&store, source, json!({"limit": 100, "layout": "defer"}));
    write(&store, source, &grow(1, "f2"));
    let answer = run(&store, view, json!({"op": "scene", "ifBehind": "answer"}));
    assert_eq!(answer["ok"], json!(false), "{answer}");
    assert_eq!(answer["behind"], json!(true));
}

/// The scene a view of the source draws after the writes, with the report of the catch-up of its last request.
fn run_writes(
    shared: bool,
    options: Option<Value>,
    limit: u64,
    writes: &[Value],
) -> (Value, Vec<Value>) {
    let g = graph(6, 40);
    let store = SharedViewStore::default();
    let source = open_source_with(&store, &g, shared);
    let mut request = json!({"limit": limit, "catchUp": "patch"});
    if let Some(options) = options {
        request["options"] = options;
    }
    let views: Vec<u64> = (0..3)
        .map(|_| open_view(&store, source, request.clone()))
        .collect();
    for patch in writes {
        write(&store, source, patch);
    }
    let mut last = Value::Null;
    let mut reports = Vec::new();
    for view in views {
        let scene = scene_of(&store, view);
        reports.push(scene["caughtUp"].clone());
        if last.is_null() {
            last = scene;
        } else {
            assert_eq!(
                bare(last.clone()),
                bare(scene),
                "views of one request agree"
            );
        }
    }
    (last, reports)
}

#[test]
fn shared_staging_gives_the_drawings_of_the_unshared_path_byte_for_byte() {
    let writes: Vec<Value> = vec![
        grow(1, "f2"),
        rename("f3", "three"),
        json!({"removeEdges": ["cyc2"], "edges": [{"id": "x1", "kind": "calls", "source": "f6", "target": "f6"},
            {"id": "x2", "kind": "calls", "source": "f7", "target": "f8"},
            {"id": "x3", "kind": "calls", "source": "f7", "target": "f8"}]}),
        json!({"nodes": [{"id": "gz", "kind": "file", "label": "gz", "parentId": "d4"}]}),
        grow(5, "f9"),
        json!({"removeNodes": ["f20"]}),
        grow(7, "f8"),
        rename("f1", "one"),
    ];
    for (options, limit) in [
        (None, 100u64),
        (
            Some(json!({"incrementalPatch": true, "fixedBlocks": true})),
            100,
        ),
        (None, 30),
    ] {
        for n in [1usize, 2, 8] {
            let (shared, shared_reports) = run_writes(true, options.clone(), limit, &writes[..n]);
            let (own, own_reports) = run_writes(false, options.clone(), limit, &writes[..n]);
            assert_eq!(
                bare(shared),
                bare(own),
                "{n} writes, limit {limit}, options {options:?}"
            );
            for (a, b) in shared_reports.iter().zip(&own_reports) {
                assert_eq!(a["catchUp"], b["catchUp"]);
                if a["catchUp"] == json!("patch") {
                    assert_eq!(a["sharedStagings"], json!(n), "{a}");
                    assert_eq!(b["sharedStagings"], json!(0), "{b}");
                }
            }
        }
    }
}

#[test]
fn staging_is_shared_by_views_that_open_between_the_writes() {
    // Views on different revisions: each takes the stagings from the one it is on.
    let g = graph(6, 40);
    let store = SharedViewStore::default();
    let source = open_source(&store, &g);
    let early = open_view(&store, source, json!({"limit": 100, "catchUp": "patch"}));
    write(&store, source, &grow(1, "f2"));
    write(&store, source, &grow(2, "f3"));
    let middle = open_view(&store, source, json!({"limit": 100, "catchUp": "patch"}));
    write(&store, source, &grow(3, "f4"));
    for (view, patches) in [(early, 3), (middle, 1)] {
        let scene = scene_of(&store, view);
        assert_eq!(scene["caughtUp"]["catchUp"], json!("patch"), "{scene}");
        assert_eq!(scene["caughtUp"]["patches"], json!(patches));
        assert_eq!(scene["caughtUp"]["sharedStagings"], json!(patches));
    }
}

#[test]
fn a_write_that_is_not_one_patch_is_staged_by_the_view() {
    // A `change` with a patch is one patch; a content write has none: a view behind both takes the patch's staging and the content
    // write costs it nothing. (The writer's staging is kept only when exactly one patch was staged for the write.)
    let g = graph(6, 40);
    let store = SharedViewStore::default();
    let source = open_source(&store, &g);
    let view = open_view(&store, source, json!({"limit": 100, "catchUp": "patch"}));
    let change = json!({"op": "change", "patch": grow(1, "f2"),
        "payload": {"set": {"nodes": {"f2": {"k": 1}}}}});
    let w = parse(&store.source_run(source, &change.to_string()));
    assert_eq!(w["ok"], json!(true), "{w}");
    let scene = scene_of(&store, view);
    assert_eq!(scene["caughtUp"]["catchUp"], json!("patch"), "{scene}");
    assert_eq!(scene["caughtUp"]["sharedStagings"], json!(1));
}

#[test]
fn many_writes_on_a_large_source_patch_when_the_staging_is_shared_and_redraw_when_it_is_not() {
    // Eight writes on a source of 40 000 nodes: staged by every view, 320 000 nodes (more than the 300 000 the rule allows) and a
    // redraw; staged once by the source, the views only lay out.
    let n = 40_000usize;
    let nodes: Vec<Value> = (0..n)
        .map(|i| json!({"id": format!("n{i}"), "kind": "x", "label": format!("n{i}")}))
        .collect();
    let edges: Vec<Value> = (0..n)
        .map(|i| json!({"id": format!("e{i}"), "kind": "x", "source": format!("n{i}"), "target": format!("n{}", (i * 7 + 1) % n)}))
        .collect();
    let g = json!({"nodes": nodes, "edges": edges});
    let mut outcome = Vec::new();
    for shared in [true, false] {
        let store = SharedViewStore::default();
        let source = open_source_with(&store, &g, shared);
        let view = open_view(&store, source, json!({"limit": 60, "catchUp": "patch"}));
        let shown = scene_of(&store, view);
        let id = shown["scene"]["nodes"][0]["id"]
            .as_str()
            .unwrap()
            .to_string();
        for i in 0..8 {
            write(&store, source, &rename(&id, &format!("w{i}")));
        }
        let scene = scene_of(&store, view);
        outcome.push((
            scene["caughtUp"]["catchUp"].clone(),
            scene["caughtUp"]["reason"].clone(),
        ));
    }
    assert_eq!(outcome[0].0, json!("patch"), "{outcome:?}");
    assert_eq!(outcome[1].0, json!("redraw"), "{outcome:?}");
    assert!(outcome[1]
        .1
        .as_str()
        .unwrap()
        .contains("not staged by the source"));
}

#[test]
fn edge_direction_cycles_loops_and_parallel_edges_survive_a_lazy_catch_up() {
    let g = graph(6, 40);
    let store = SharedViewStore::default();
    let source = open_source(&store, &g);
    let view = open_view(
        &store,
        source,
        json!({"limit": 100, "catchUp": "patch", "layoutOn": "draw"}),
    );
    write(
        &store,
        source,
        &json!({"edges": [
            {"id": "n1", "kind": "calls", "source": "f6", "target": "f6"},
            {"id": "n2", "kind": "calls", "source": "f7", "target": "f8"},
            {"id": "n3", "kind": "calls", "source": "f7", "target": "f8"},
            {"id": "n4", "kind": "calls", "source": "f8", "target": "f7"}]}),
    );
    write(&store, source, &grow(1, "f6"));
    let old = run(&store, view, json!({"op": "scene", "ifBehind": "answer"}));
    assert_eq!(old["behind"], json!(true));
    let scene = scene_of(&store, view);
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
        assert!(edge["points"].as_array().is_some_and(|p| p.len() >= 2));
    }
}

#[test]
fn several_views_each_catch_up_when_read_and_not_before() {
    let g = graph(6, 40);
    let store = SharedViewStore::default();
    let source = open_source(&store, &g);
    let modes = [
        json!({"limit": 100, "layoutOn": "draw"}),
        json!({"limit": 100, "layoutOn": "draw", "catchUp": "patch"}),
        json!({"limit": 30, "layoutOn": "request"}),
        json!({"limit": 100, "layoutOn": "write", "catchUp": "patch"}),
    ];
    let views: Vec<u64> = modes
        .iter()
        .map(|m| open_view(&store, source, m.clone()))
        .collect();
    for n in 0..4 {
        let w = write_answer(&store, source, &grow(n, "f2"));
        // Only the eager view is laid out by a write.
        assert_eq!(w["laidOut"], json!([views[3]]), "{w}");
    }
    for view in &views[..3] {
        let memory = run(&store, *view, json!({"op": "memory"}));
        let lazy = memory.get("behind") == Some(&json!(true));
        // `request` catches up on this very request; `draw` stays behind.
        assert_eq!(lazy, *view != views[2], "{memory}");
    }
    for view in &views {
        let scene = scene_of(&store, *view);
        assert_eq!(scene["sourceRevision"], json!(5));
        assert!(scene.get("behind").is_none());
    }
}

#[test]
fn a_lazy_catch_up_gives_the_same_bytes_for_any_thread_count() {
    let g = graph(6, 40);
    let mut seen: Option<String> = None;
    for threads in [1u64, 2, 4] {
        let store = SharedViewStore::default();
        let source = open_source(&store, &g);
        let view = open_view(
            &store,
            source,
            json!({"limit": 100, "catchUp": "patch", "layoutOn": "draw",
                "options": {"incrementalPatch": true, "threads": threads}}),
        );
        write(&store, source, &grow(1, "f2"));
        write(&store, source, &json!({"removeEdges": ["cyc1"]}));
        let old = run(&store, view, json!({"op": "scene", "ifBehind": "answer"}));
        assert_eq!(old["behind"], json!(true));
        let scene = scene_of(&store, view);
        let text = bare(scene).to_string();
        match &seen {
            None => seen = Some(text),
            Some(first) => assert_eq!(first, &text, "threads {threads}"),
        }
    }
}
