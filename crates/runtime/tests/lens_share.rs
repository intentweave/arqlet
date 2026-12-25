//! #1132: lens views of one session share their member lists with the source and with each other. Sharing changes no answer:
//! each view answers as the same lens alone (and as the stateless operation, which shares nothing), across closes, writes and
//! toggles, for threads 1 and 4; `memory` and `maxBytes` count a shared part once.
use arqlet_runtime::dispatch;
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};

fn graph() -> Value {
    let mut nodes = vec![];
    let mut edges = vec![];
    for a in 1..=2 {
        let area = format!("a{a}");
        nodes.push(json!({"id": area, "kind": "area", "label": area}));
        for p in 0..16 {
            let kind = ["person", "tool", "doc", "team"][p % 4];
            nodes.push(json!({"id": format!("{area}.p{p}"), "kind": kind, "label": format!("Member {area}.p{p}"), "parentId": area}));
            edges.push(json!({"id": format!("{area}.k{p}"), "kind": "knows", "source": format!("{area}.p{p}"), "target": format!("{area}.p{}", (p + 1) % 16)}));
        }
        // A parallel edge and a self-loop.
        edges.push(json!({"id": format!("{area}.kk"), "kind": "reads", "source": format!("{area}.p0"), "target": format!("{area}.p1")}));
        edges.push(json!({"id": format!("{area}.loop"), "kind": "reads", "source": format!("{area}.p0"), "target": format!("{area}.p0")}));
    }
    json!({"nodes": nodes, "edges": edges})
}

/// The lenses of the views: one twice (all shared), one that leaves out one edge (the edges shared in part), one over a
/// `subgraph` and one without grouping.
fn lenses() -> Vec<(&'static str, Value)> {
    let all = json!({"grouping": [{"by": "kind"}], "render": {"strategy": "layered", "as": "containers"}});
    let mut part = all.clone();
    part["filter"] = json!({"nodes": ["a2.p5"]});
    let mut sub = all.clone();
    sub["subgraph"] = json!({"seeds": {"subtree": "a1"}, "expand": {"hops": 0}});
    let mut flat = sub.clone();
    flat["grouping"] = json!([]);
    vec![
        ("A", all.clone()),
        ("B", all),
        ("C", part),
        ("D", sub),
        ("E", flat),
    ]
}

fn run(s: &mut EngineSession, r: Value) -> Value {
    serde_json::from_str(&s.run(&r.to_string())).unwrap()
}

fn ok(s: &mut EngineSession, r: Value) -> Value {
    let a = run(s, r.clone());
    assert_eq!(a["ok"], true, "{r}: {a}");
    a
}

fn session() -> EngineSession {
    let mut s = EngineSession::new();
    ok(
        &mut s,
        json!({"op": "import", "graph": graph(), "limit": 100, "layout": "defer"}),
    );
    s
}

fn without_view(mut a: Value) -> Value {
    a.as_object_mut().unwrap().remove("view");
    a
}

/// One request on the view `name` of the session with all views and on the session that has only that view.
fn twin(all: &mut EngineSession, alone: &mut EngineSession, name: &str, mut r: Value) -> Value {
    r["op"] = json!("lens");
    r["view"] = json!(name);
    let shared = run(all, r.clone());
    assert_eq!(
        without_view(shared.clone()),
        without_view(run(alone, r.clone())),
        "{name}: {r}"
    );
    shared
}

fn writes() -> [Value; 2] {
    [
        json!({"op": "patch", "patch": {"nodes": [{"id": "new1", "kind": "person", "label": "new1", "parentId": "a1"}],
            "edges": [{"id": "ne", "kind": "knows", "source": "new1", "target": "a1.p1"}]}}),
        json!({"op": "patch", "patch": {"removeEdges": ["a1.k1", "ne", "a1.k3", "a1.k4"],
            "removeNodes": ["new1", "a1.p4"]}}),
    ]
}

#[test]
fn every_view_answers_as_the_same_lens_alone_across_toggles_closes_and_writes() {
    for threads in [1, 4] {
        let mut all = session();
        let mut alone: Vec<(&str, Value, EngineSession)> = lenses()
            .into_iter()
            .map(|(name, lens)| (name, lens, session()))
            .collect();
        for (name, lens, one) in &mut alone {
            let a = twin(
                &mut all,
                one,
                name,
                json!({"lens": lens, "threads": threads}),
            );
            assert_eq!(a["ok"], true, "{name}: {a}");
            // The stateless operation shares nothing.
            let stateless: Value = serde_json::from_str(&dispatch(
                &json!({"op": "lens", "graph": graph(), "lens": lens, "threads": threads})
                    .to_string(),
            ))
            .unwrap();
            assert_eq!(a["scene"], stateless["scene"], "{name}");
        }
        let toggle = |id: &str| json!({"toggle": id, "start": {"carry": true}});
        for (name, _, one) in &mut alone {
            let group = if *name == "E" { "a1.p0" } else { "kind:person" };
            twin(&mut all, one, name, toggle(group));
            twin(&mut all, one, name, toggle(group));
            // Refusals: a stale version and a box the drawing does not have.
            let stale = twin(
                &mut all,
                one,
                name,
                json!({"toggle": group, "lensVersion": 9}),
            );
            assert_eq!(stale["ok"], false);
            let unknown = twin(&mut all, one, name, toggle("nothing"));
            assert_eq!(unknown["ok"], false);
        }
        // One view closes; the others answer as before.
        ok(&mut all, json!({"op": "lens", "close": "A"}));
        alone.remove(0);
        for (name, lens, one) in &mut alone {
            twin(
                &mut all,
                one,
                name,
                json!({"lens": lens, "start": {"carry": true}}),
            );
        }
        for write in writes() {
            ok(&mut all, write.clone());
            for (name, lens, one) in &mut alone {
                ok(one, write.clone());
                let behind = twin(&mut all, one, name, toggle("kind:tool"));
                assert_eq!(behind["ok"], false, "{name}: {behind}");
                let a = twin(
                    &mut all,
                    one,
                    name,
                    json!({"lens": lens, "start": {"carry": true}}),
                );
                assert_eq!(a["ok"], true, "{name}: {a}");
            }
            // The source's reads are not changed by the views that hold its lists.
            let read = json!({"op": "neighbourhood", "nodeId": "a1.p1", "hops": 1});
            assert_eq!(ok(&mut all, read.clone()), ok(&mut alone[0].2, read));
        }
    }
}

fn view_bytes(s: &mut EngineSession) -> u64 {
    ok(s, json!({"op": "memory"}))["parts"]["lensViews"]
        .as_u64()
        .unwrap()
}

#[test]
fn memory_counts_a_shared_list_once() {
    let lens = &lenses()[0].1;
    let mut s = session();
    let open =
        |s: &mut EngineSession, v: &str| ok(s, json!({"op": "lens", "view": v, "lens": lens}));
    open(&mut s, "A");
    let one = view_bytes(&mut s);
    open(&mut s, "B");
    let two = view_bytes(&mut s);
    assert!(two - one < one * 3 / 4, "{one} then {two}");
    // Closing the view that was counted with the lists leaves them counted with the other.
    ok(&mut s, json!({"op": "lens", "close": "A"}));
    assert_eq!(view_bytes(&mut s), one);
}

#[test]
fn the_byte_cap_counts_a_shared_list_once() {
    let lens = &lenses()[0].1;
    let mut s = session();
    let open =
        |s: &mut EngineSession, v: &str| run(s, json!({"op": "lens", "view": v, "lens": lens}));
    let cap = |s: &mut EngineSession, n: u64| ok(s, json!({"op": "sessionLimit", "maxBytes": n}));
    let held = ok(&mut s, json!({"op": "sessionLimit"}))["bytes"]
        .as_u64()
        .unwrap();
    // What a view adds, from the refusal of a cap just above what the session holds.
    let added = |s: &mut EngineSession, v: &str, above: u64| {
        cap(s, above + 1);
        let a = open(s, v);
        assert_eq!(a["error"], "tooLarge", "{a}");
        a["bytes"].as_u64().unwrap() - a["held"].as_u64().unwrap()
    };
    let first = added(&mut s, "A", held);
    cap(&mut s, held + first);
    assert_eq!(open(&mut s, "A")["ok"], true);
    let second = added(&mut s, "B", held + first);
    assert!(second < first * 3 / 4, "{first} then {second}");
    cap(&mut s, held + first + second);
    assert_eq!(open(&mut s, "B")["ok"], true);
}

/// The weight of the open views is kept between messages: it is the weight made again after opening, reads, a toggle, a write and
/// closing.
#[test]
fn the_kept_weight_of_the_views_is_the_weight_made_again() {
    let mut s = EngineSession::new();
    let mut step = |request: Value| {
        let a = s.run_value(&request);
        assert_eq!(a["ok"], true, "{request}: {a}");
        assert_eq!(s.heap_estimate(), s.heap_estimate_fresh(), "{request}");
        s.heap_estimate()
    };
    let plain = step(json!({"op": "import", "graph": graph(), "limit": 100}));
    let lens = &lenses()[0].1;
    let one = step(json!({"op": "lens", "view": "A", "lens": lens}));
    let two = step(json!({"op": "lens", "view": "B", "lens": lens}));
    assert!(plain < one && one < two, "{plain} {one} {two}");
    assert!(step(json!({"op": "find", "query": "Member"})) >= two);
    step(json!({"op": "memory"}));
    step(
        json!({"op": "patch", "patch": {"nodes": [{"id": "new", "kind": "doc", "label": "new", "parentId": "a1"}]}}),
    );
    step(json!({"op": "lens", "view": "A", "lens": lens}));
    let three = step(json!({"op": "memory"}));
    step(json!({"op": "lens", "close": "A"}));
    assert!(step(json!({"op": "lens", "close": "B"})) < three);
}
