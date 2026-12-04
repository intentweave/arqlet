//! ADR 0033 step 4 (#368): the view cache with leases. Keys hit and share, an edit works on a copy, a lease lives by the time the
//! host passes, the weight limit evicts, an older source revision is caught up and never answered as current.
use arqlet_runtime::shared_views::SharedViewStore;
use serde_json::{json, Value};

pub(crate) fn graph(dirs: usize, files: usize) -> Value {
    let mut nodes = Vec::new();
    for d in 0..dirs {
        nodes
            .push(json!({"id": format!("d{d}"), "kind": "directory", "label": format!("Dir {d}")}));
    }
    for f in 0..files {
        nodes.push(
            json!({"id": format!("f{f}"), "kind": "file", "label": format!("file-{f}.rs"),
            "parentId": format!("d{}", f % dirs)}),
        );
    }
    let edges: Vec<Value> = (0..files)
        .map(|f| json!({"id": format!("e{f}"), "kind": "calls", "source": format!("f{f}"), "target": format!("f{}", (f * 7 + 3) % files)}))
        .collect();
    json!({"nodes": nodes, "edges": edges})
}

pub(crate) fn parse(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or_else(|e| panic!("{e}: {text}"))
}

pub(crate) fn open_source(store: &SharedViewStore, g: &Value) -> u64 {
    parse(&store.open_source(&json!({"graph": g}).to_string()))["source"]
        .as_u64()
        .unwrap()
}

pub(crate) fn ask(store: &SharedViewStore, source: u64, now: u64, mut request: Value) -> Value {
    request["now"] = json!(now);
    parse(&store.cache_request_text(source, &request.to_string()))
}

/// An answer without what only the cache adds.
pub(crate) fn plain(mut v: Value) -> Value {
    if let Some(map) = v.as_object_mut() {
        map.remove("cache");
        map.remove("lease");
    }
    v
}

pub(crate) fn first(store: &SharedViewStore, source: u64) -> Value {
    ask(
        store,
        source,
        0,
        json!({"limit": 12, "request": {"op": "scene"}}),
    )
}

#[test]
fn the_same_descriptor_is_a_hit_and_costs_no_second_view() {
    let store = SharedViewStore::default();
    let source = open_source(&store, &graph(6, 40));
    let a = first(&store, source);
    assert_eq!(a["ok"], json!(true), "{a}");
    assert_eq!(a["cache"]["hit"], json!(false));
    assert_eq!(a["cache"]["shared"], json!(true));
    let key = a["viewKey"].as_str().unwrap().to_string();
    // By the first state again, by the key alone, and by the descriptor: all hits, the same answer.
    let b = first(&store, source);
    assert_eq!(b["cache"]["hit"], json!(true));
    assert_eq!(plain(a.clone()), plain(b));
    let c = ask(
        &store,
        source,
        1,
        json!({"viewKey": key, "request": {"op": "scene"}}),
    );
    assert_eq!(c["cache"]["hit"], json!(true), "{c}");
    assert_eq!(plain(a.clone()), plain(c));
    let d = ask(
        &store,
        source,
        1,
        json!({"viewKey": key, "request": {"op": "descriptor"}}),
    );
    let e = ask(
        &store,
        source,
        2,
        json!({"descriptor": d["descriptor"], "request": {"op": "scene"}}),
    );
    assert_eq!(e["cache"]["hit"], json!(true), "{e}");
    assert_eq!(plain(a), plain(e));
    assert_eq!(parse(&store.list())["views"].as_array().unwrap().len(), 1);
    let stats = parse(&store.cache_stats());
    assert_eq!(
        (stats["hits"].as_u64(), stats["misses"].as_u64()),
        (Some(4), Some(1))
    );
    // An unknown key is `unknown view`, and the host sends the descriptor.
    let unknown = ask(&store, source, 2, json!({"viewKey": "0000000000000000"}));
    assert_eq!(unknown["unknown"], json!("view"));
    // The time is the host's.
    let no_now = parse(&store.cache_request_text(source, r#"{"limit":12}"#));
    assert_eq!(no_now["ok"], json!(false));
}

#[test]
fn an_edit_works_on_a_copy_and_a_key_hit_does_not_see_foreign_edits() {
    let store = SharedViewStore::default();
    let source = open_source(&store, &graph(6, 40));
    let a = first(&store, source);
    let key = a["viewKey"].as_str().unwrap().to_string();
    let edit = json!({"viewKey": key, "request": {"op": "toggle", "nodeId": "d0"}});
    let edited = ask(&store, source, 1, edit.clone());
    assert_eq!(edited["ok"], json!(true), "{edited}");
    assert_eq!(edited["cache"]["forked"], json!(true));
    let new_key = edited["viewKey"].as_str().unwrap().to_string();
    assert_ne!(new_key, key);
    // The shared view is as it was.
    let again = ask(
        &store,
        source,
        2,
        json!({"viewKey": key, "request": {"op": "scene"}}),
    );
    assert_eq!(plain(a), plain(again));
    // The same edit by another client is a hit on the state the first one reached (no second copy of it).
    let views = parse(&store.list())["views"].as_array().unwrap().len();
    let other = ask(&store, source, 3, edit);
    assert_eq!(other["viewKey"], json!(new_key));
    assert_eq!(
        parse(&store.list())["views"].as_array().unwrap().len(),
        views
    );
    let by_new = ask(
        &store,
        source,
        3,
        json!({"viewKey": new_key, "request": {"op": "scene"}}),
    );
    assert_eq!(by_new["cache"]["hit"], json!(true), "{by_new}");
    assert_eq!(by_new["scene"], edited["scene"]);
    // A refused edit leaves no copy and no new key.
    let before = parse(&store.list())["views"].as_array().unwrap().len();
    let refused = ask(
        &store,
        source,
        4,
        json!({"viewKey": key, "request": {"op": "toggle", "nodeId": "nope"}}),
    );
    assert_eq!(refused["ok"], json!(false), "{refused}");
    assert_eq!(
        parse(&store.list())["views"].as_array().unwrap().len(),
        before
    );
}

#[test]
fn equal_states_reached_by_different_edits_have_one_key() {
    let store = SharedViewStore::default();
    let source = open_source(&store, &graph(6, 40));
    let base = first(&store, source);
    let mut key = base["viewKey"].as_str().unwrap().to_string();
    for _ in 0..2 {
        let step = ask(
            &store,
            source,
            1,
            json!({"viewKey": key, "request": {"op": "toggle", "nodeId": "d1"}}),
        );
        assert_eq!(step["ok"], json!(true), "{step}");
        key = step["viewKey"].as_str().unwrap().to_string();
    }
    assert_eq!(
        key,
        base["viewKey"].as_str().unwrap(),
        "toggle twice is the state it started from"
    );
    // Direction twice: the last one is the state.
    let one = ask(
        &store,
        source,
        2,
        json!({"viewKey": key, "request": {"op": "direction", "direction": "tb"}}),
    );
    let k1 = one["viewKey"].as_str().unwrap().to_string();
    let lr = ask(
        &store,
        source,
        2,
        json!({"viewKey": k1, "request": {"op": "direction", "direction": "lr"}}),
    );
    let tb = ask(
        &store,
        source,
        2,
        json!({"viewKey": lr["viewKey"], "request": {"op": "direction", "direction": "tb"}}),
    );
    assert_eq!(tb["viewKey"], json!(k1));
}

#[test]
fn directions_of_different_containers_are_both_kept() {
    let store = SharedViewStore::default();
    let source = open_source(&store, &graph(6, 40));
    let base = first(&store, source);
    let key = base["viewKey"].as_str().unwrap().to_string();
    let a = ask(
        &store,
        source,
        1,
        json!({"viewKey": key, "request": {"op": "direction", "nodeId": "d0", "direction": "lr"}}),
    );
    assert_eq!(a["ok"], json!(true), "{a}");
    let both = ask(
        &store,
        source,
        1,
        json!({"viewKey": a["viewKey"], "request": {"op": "direction", "nodeId": "d1", "direction": "tb"}}),
    );
    assert_eq!(both["ok"], json!(true), "{both}");
    let only_b = ask(
        &store,
        source,
        1,
        json!({"viewKey": key, "request": {"op": "direction", "nodeId": "d1", "direction": "tb"}}),
    );
    assert_eq!(only_b["ok"], json!(true), "{only_b}");
    assert_ne!(
        both["viewKey"], only_b["viewKey"],
        "two containers, two states"
    );
    let read = ask(
        &store,
        source,
        1,
        json!({"viewKey": both["viewKey"], "request": {"op": "descriptor"}}),
    );
    assert_eq!(
        read["descriptor"]["edits"].as_array().unwrap().len(),
        2,
        "{read}"
    );
}

#[test]
fn a_lease_lives_by_the_hosts_time_and_is_extended_on_use() {
    let store = SharedViewStore::default();
    let source = open_source(&store, &graph(6, 40));
    let base = first(&store, source);
    let key = base["viewKey"].as_str().unwrap().to_string();
    let leased = ask(
        &store,
        source,
        1000,
        json!({"viewKey": key, "lease": {"ttlMs": 100}, "request": {"op": "toggle", "nodeId": "d0"}}),
    );
    assert_eq!(leased["ok"], json!(true), "{leased}");
    let token = leased["lease"]["token"].as_str().unwrap().to_string();
    assert_eq!(leased["lease"]["expiresAt"], json!(1100));
    // Used at 1090: extended to 1190; so it still lives at 1150 (it would have ended at 1100).
    let used = ask(
        &store,
        source,
        1090,
        json!({"leaseToken": token, "request": {"op": "toggle", "nodeId": "d1"}}),
    );
    assert_eq!(used["ok"], json!(true), "{used}");
    assert_eq!(used["lease"]["expiresAt"], json!(1190));
    let read = ask(
        &store,
        source,
        1150,
        json!({"leaseToken": token, "request": {"op": "descriptor"}}),
    );
    assert_eq!(read["ok"], json!(true), "{read}");
    assert_eq!(
        read["descriptor"]["edits"].as_array().unwrap().len(),
        2,
        "edits stay on the leased view"
    );
    // The shared view saw none of it.
    let shared = ask(
        &store,
        source,
        1150,
        json!({"viewKey": key, "request": {"op": "descriptor"}}),
    );
    assert!(shared["descriptor"].get("edits").is_none(), "{shared}");
    // Not used until after the end: gone, and the host sends its descriptor.
    let late = ask(&store, source, 1500, json!({"leaseToken": token}));
    assert_eq!(late["unknown"], json!("lease"), "{late}");
    assert_eq!(parse(&store.cache_stats())["expiredLeases"], json!(1));
    assert_eq!(parse(&store.cache_stats())["leases"], json!(0));
    // A sweep without a request drops what ended.
    let again = ask(
        &store,
        source,
        2000,
        json!({"viewKey": key, "lease": {"ttlMs": 10}}),
    );
    assert_eq!(again["ok"], json!(true));
    assert_eq!(store.cache_sweep(2009), 0);
    assert_eq!(store.cache_sweep(2010), 1);
    // A ttl is required.
    let bad = ask(&store, source, 1, json!({"viewKey": key, "lease": {}}));
    assert_eq!(bad["ok"], json!(false));
}

#[test]
fn a_given_token_names_one_view_and_an_extension_never_shortens() {
    let store = SharedViewStore::default();
    let source = open_source(&store, &graph(6, 40));
    let base = first(&store, source);
    let key = base["viewKey"].as_str().unwrap().to_string();
    let mine = ask(
        &store,
        source,
        100,
        json!({"viewKey": key, "lease": {"ttlMs": 50, "token": "t"}, "request": {"op": "toggle", "nodeId": "d0"}}),
    );
    assert_eq!(mine["ok"], json!(true), "{mine}");
    let views = parse(&store.cache_stats())["views"].clone();
    let theirs = ask(
        &store,
        source,
        100,
        json!({"viewKey": key, "lease": {"ttlMs": 50, "token": "t"}, "request": {"op": "toggle", "nodeId": "d1"}}),
    );
    assert_eq!(theirs["ok"], json!(false), "{theirs}");
    assert_eq!(theirs["conflict"], json!("lease"));
    assert_eq!(
        parse(&store.cache_stats())["views"],
        views,
        "the refused copy is dropped"
    );
    // The token still reaches the first view, with its edit only.
    let read = ask(
        &store,
        source,
        120,
        json!({"leaseToken": "t", "request": {"op": "descriptor"}}),
    );
    assert_eq!(
        read["descriptor"]["edits"].as_array().unwrap().len(),
        1,
        "{read}"
    );
    assert_eq!(read["lease"]["expiresAt"], json!(170));
    // A request with an earlier `now` arriving later keeps the end already given.
    let late = ask(&store, source, 110, json!({"leaseToken": "t"}));
    assert_eq!(late["lease"]["expiresAt"], json!(170), "{late}");
}

#[test]
fn the_weight_limit_evicts_views_and_refuses_what_does_not_fit() {
    let g = graph(6, 40);
    let probe = SharedViewStore::default();
    let ps = open_source(&probe, &g);
    let _ = first(&probe, ps);
    let (source_bytes, view_bytes) = {
        let list = parse(&probe.list());
        let id = list["views"][0]["view"].as_u64();
        let (s, v) = probe.weights(ps, id);
        (s.unwrap(), v.unwrap())
    };
    let store = SharedViewStore::with_limit(Some(source_bytes + view_bytes * 5 / 2));
    let source = open_source(&store, &g);
    for (n, limit) in [12, 13, 14, 15, 16, 17].into_iter().enumerate() {
        let a = ask(
            &store,
            source,
            n as u64,
            json!({"limit": limit, "request": {"op": "descriptor"}}),
        );
        assert_eq!(a["ok"], json!(true), "{a}");
    }
    let stats = parse(&store.cache_stats());
    assert!(stats["evictedViews"].as_u64().unwrap() > 0, "{stats}");
    assert!(
        store.bytes() <= source_bytes + view_bytes * 5 / 2,
        "{} bytes",
        store.bytes()
    );
    // Evicted is only a miss: the descriptor builds it again.
    let again = ask(
        &store,
        source,
        9,
        json!({"limit": 12, "request": {"op": "descriptor"}}),
    );
    assert_eq!(again["ok"], json!(true));
    // A view that cannot fit beside its source is answered and not kept.
    let tight = SharedViewStore::with_limit(Some(source_bytes + 1));
    let s2 = open_source(&tight, &g);
    let refused = ask(
        &tight,
        s2,
        0,
        json!({"limit": 12, "request": {"op": "scene"}}),
    );
    assert_eq!(refused["ok"], json!(true), "{refused}");
    assert_eq!(refused["cache"]["admitted"], json!(false));
    assert_eq!(parse(&tight.list())["views"].as_array().unwrap().len(), 0);
    assert_eq!(parse(&tight.cache_stats())["notAdmitted"], json!(1));
}

#[test]
fn an_older_revision_catches_up_and_is_never_answered_as_current() {
    let store = SharedViewStore::default();
    let source = open_source(&store, &graph(6, 40));
    let base = ask(
        &store,
        source,
        0,
        json!({"limit": 12, "request": {"op": "descriptor"}}),
    );
    let key = base["viewKey"].as_str().unwrap().to_string();
    let descriptor = base["descriptor"].clone();
    assert_eq!(base["sourceRevision"], json!(1));
    let patch = json!({"nodes": [{"id": "fnew", "kind": "file", "label": "file-new.rs", "parentId": "d1"}],
        "edges": [{"id": "enew", "kind": "calls", "source": "f1", "target": "fnew"}]});
    let write =
        parse(&store.source_run(source, &json!({"op": "patch", "patch": patch}).to_string()));
    assert_eq!(write["sourceRevision"], json!(2), "{write}");
    let caught = ask(
        &store,
        source,
        1,
        json!({"viewKey": key, "request": {"op": "details", "nodeId": "fnew"}}),
    );
    assert_eq!(caught["ok"], json!(true), "{caught}");
    assert_eq!(caught["sourceRevision"], json!(2));
    assert_eq!(caught["caughtUp"]["from"], json!(1), "{caught}");
    assert_ne!(caught["viewKey"], json!(key));
    // The caught-up view is held under its new key, which hits now; the old key still names revision 1 and catches up again.
    let new_key = caught["viewKey"].as_str().unwrap().to_string();
    let hit = ask(
        &store,
        source,
        2,
        json!({"viewKey": new_key, "request": {"op": "scene"}}),
    );
    assert_eq!(hit["cache"]["hit"], json!(true), "{hit}");
    assert_eq!(hit["sourceRevision"], json!(2));
    let old = ask(
        &store,
        source,
        2,
        json!({"viewKey": key, "request": {"op": "scene"}}),
    );
    assert_eq!(old["sourceRevision"], json!(2), "{old}");
    assert_eq!(old["viewKey"], json!(new_key));
    // A descriptor of revision 1 on a source that has left it: stale, with the current revision.
    let stale = ask(&store, source, 3, json!({"descriptor": descriptor}));
    assert_eq!(stale["ok"], json!(false), "{stale}");
    assert_eq!(stale["stale"], json!(true));
    assert_eq!(stale["sourceRevision"], json!(2));
    // A lease on a stale view answers its revision too.
    assert!(parse(&store.cache_stats())["catchUps"].as_u64().unwrap() >= 1);
}

#[test]
fn answers_are_identical_for_any_thread_count() {
    let g = graph(6, 60);
    let requests: Vec<Value> = (0..12)
        .map(|n| match n % 4 {
            0 => json!({"limit": 14, "request": {"op": "scene"}}),
            1 => json!({"limit": 14, "request": {"op": "toggle", "nodeId": "d0"}}),
            2 => {
                json!({"limit": 16, "request": {"op": "neighbourhood", "nodeId": "f1", "hops": 2}})
            }
            _ => json!({"limit": 16, "request": {"op": "direction", "direction": "tb"}}),
        })
        .collect();
    let sequential = {
        let store = SharedViewStore::default();
        let source = open_source(&store, &g);
        requests
            .iter()
            .map(|r| plain(ask(&store, source, 0, r.clone())))
            .collect::<Vec<_>>()
    };
    for threads in [2usize, 4, 8] {
        let store = std::sync::Arc::new(SharedViewStore::default());
        let source = open_source(&store, &g);
        let handles: Vec<_> = (0..threads)
            .map(|t| {
                let (store, requests) = (store.clone(), requests.clone());
                std::thread::spawn(move || {
                    let mut out = vec![Value::Null; requests.len()];
                    for k in 0..requests.len() {
                        let i = (k + t * 5) % requests.len();
                        out[i] = plain(ask(&store, source, 0, requests[i].clone()));
                    }
                    out
                })
            })
            .collect();
        for h in handles {
            let got = h.join().unwrap();
            for (i, (a, b)) in got.iter().zip(&sequential).enumerate() {
                if a != b {
                    let (ao, bo) = (a.as_object().unwrap(), b.as_object().unwrap());
                    let diff: Vec<_> = ao
                        .keys()
                        .chain(bo.keys())
                        .filter(|k| ao.get(*k) != bo.get(*k))
                        .collect();
                    panic!("threads {threads}, request {i}: differing fields {diff:?}; {:?} against {:?}", ao.get("viewKey"), bo.get("viewKey"));
                }
            }
        }
    }
}

/// The flow `examples/view-cache/view-cache.test.mjs` runs through the WASM module and asserts to the same keys: a key is the
/// hash of a descriptor, so equal keys on every platform and engine mean equal descriptors and equal answers.
#[test]
fn the_keys_of_a_fixed_flow_are_those_of_the_wasm_module() {
    let graph: Value =
        serde_json::from_str(include_str!("../../../examples/fixtures/small.json")).unwrap();
    let store = SharedViewStore::default();
    let source = open_source(&store, &graph);
    let base = ask(&store, source, 0, json!({"limit": 3}));
    let key = base["viewKey"].as_str().unwrap().to_string();
    let toggled = ask(
        &store,
        source,
        1,
        json!({"viewKey": key, "request": {"op": "toggle", "nodeId": "root"}}),
    );
    let patch = json!({"nodes": [{"id": "z", "kind": "symbol", "label": "Z", "parentId": "root"}], "edges": []});
    store.source_run(source, &json!({"op": "patch", "patch": patch}).to_string());
    let caught = ask(
        &store,
        source,
        2,
        json!({"viewKey": key, "request": {"op": "scene"}}),
    );
    let keys: Vec<&str> = [&base, &toggled, &caught]
        .iter()
        .map(|a| a["viewKey"].as_str().unwrap())
        .collect();
    assert_eq!(caught["sourceRevision"], json!(2));
    assert_eq!(
        keys,
        ["5e0b7d6d2e80f3f7", "a88272b35a571bba", "5e0d107588eb2bb5"]
    );
}

/// Measurement for `benchmarks/results/view-cache-368-*.md` (run with `--release -- --ignored --nocapture view_cache_bench`):
/// 64 clients and 8 distinct views of one source, through the cache and as private views, on a graph of the size below.
#[test]
#[ignore = "measurement"]
fn view_cache_bench() {
    let g = graph(24, 4000);
    let store = SharedViewStore::default();
    let source = open_source(&store, &g);
    let limits: Vec<u64> = (0..8).map(|i| 60 + i * 10).collect();
    let clock = std::time::Instant::now();
    let mut miss_ms = Vec::new();
    let mut hit_us = Vec::new();
    for client in 0..64usize {
        let limit = limits[client % 8];
        let t = std::time::Instant::now();
        let a = ask(
            &store,
            source,
            0,
            json!({"limit": limit, "request": {"op": "scene"}}),
        );
        assert_eq!(a["ok"], json!(true));
        let took = t.elapsed();
        if a["cache"]["hit"] == json!(true) {
            hit_us.push(took.as_micros());
        } else {
            miss_ms.push(took.as_secs_f64() * 1000.0);
        }
    }
    let total_ms = clock.elapsed().as_secs_f64() * 1000.0;
    let cached_bytes = store.bytes();
    let stats = parse(&store.cache_stats());
    // The same 64 clients with a private view each (what `openView` gives without the cache).
    let private = SharedViewStore::default();
    let ps = open_source(&private, &g);
    let t = std::time::Instant::now();
    for client in 0..64usize {
        let r = parse(&private.open_view(
            ps,
            &json!({"limit": limits[client % 8], "scene": false}).to_string(),
        ));
        assert_eq!(r["ok"], json!(true));
    }
    let private_ms = t.elapsed().as_secs_f64() * 1000.0;
    // A copy-on-write edit against opening and editing a view from its descriptor.
    let key = ask(&store, source, 0, json!({"limit": 60}))["viewKey"]
        .as_str()
        .unwrap()
        .to_string();
    let t = std::time::Instant::now();
    let edited = ask(
        &store,
        source,
        0,
        json!({"viewKey": key, "request": {"op": "toggle", "nodeId": "d0"}}),
    );
    let fork_ms = t.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(edited["cache"]["forked"], json!(true));
    hit_us.sort_unstable();
    println!(
        "nodes {} edges {}; 64 clients, 8 distinct views\n cache: {total_ms:.1} ms total, {} misses (mean {:.1} ms), {} hits (median {} us), store {cached_bytes} bytes\n private views: {private_ms:.1} ms, store {} bytes\n copy-on-write toggle: {fork_ms:.2} ms; stats {stats}",
        g["nodes"].as_array().unwrap().len(),
        g["edges"].as_array().unwrap().len(),
        miss_ms.len(),
        miss_ms.iter().sum::<f64>() / miss_ms.len() as f64,
        hit_us.len(),
        hit_us[hit_us.len() / 2],
        private.bytes()
    );
}
