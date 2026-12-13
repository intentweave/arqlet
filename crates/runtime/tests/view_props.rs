//! Property tests of the view cache (#385, ADR 0033 step 4), on the harness of `arqlet-testkit`; the requests are those of
//! `view_cache.rs`. Three named properties:
//!
//! - `view_key_is_a_function_of_the_normalized_state`: a sequence of edits and the same sequence with an edit made twice or a
//!   direction set and then superseded (each right before the edit that cancels or replaces it) end at the same `viewKey`.
//! - `lease_extension_never_shortens`: whatever the order of the `now` of the requests, a lease ends at the later of its
//!   end and `now + ttl`; it never moves back, and a request at or after its end finds it gone.
//! - `key_hit_never_sees_foreign_edits`: edits by other clients (on the shared key or on a private leased copy, with
//!   other keys reached on the way) leave every shared view answering exactly what it answered when its key was made.
use super::view_cache::{ask, first, graph, open_source, plain};
use arqlet_runtime::shared_views::SharedViewStore;
use arqlet_testkit::{check, Config, Outcome, Source};
use serde_json::{json, Value};

const DIRS: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Edit {
    Toggle(usize),
    Direction(usize, &'static str),
}

impl Edit {
    fn request(&self) -> Value {
        match self {
            Edit::Toggle(d) => json!({"op": "toggle", "nodeId": format!("d{d}")}),
            Edit::Direction(d, dir) => {
                json!({"op": "direction", "nodeId": format!("d{d}"), "direction": dir})
            }
        }
    }
}

fn edit(src: &mut Source) -> Edit {
    let d = src.index(DIRS);
    if src.chance(1, 2) {
        Edit::Toggle(d)
    } else {
        Edit::Direction(d, src.pick(&["lr", "tb"]))
    }
}

/// Runs the edits one after the other from the first state; the key reached.
fn key_after(store: &SharedViewStore, source: u64, edits: &[Edit]) -> Result<String, String> {
    let mut key = first(store, source)["viewKey"]
        .as_str()
        .unwrap()
        .to_string();
    for e in edits {
        let a = ask(
            store,
            source,
            1,
            json!({"viewKey": key, "request": e.request()}),
        );
        if a["ok"] != json!(true) {
            return Err(format!("{e:?} failed: {a}"));
        }
        key = a["viewKey"].as_str().unwrap().to_string();
    }
    Ok(key)
}

fn normalized(src: &mut Source) -> Outcome {
    let store = SharedViewStore::default();
    let source = open_source(&store, &graph(DIRS, 24));
    let edits = src.vec(0, 7, edit);
    // The same state by another way, within what the normalization promises (`normalized_edits`: an edit right after the
    // one it cancels or replaces; this property swaps no edits, `commuting_edits_are_normalized` does): ...
    let mut other: Vec<Edit> = Vec::new();
    for e in &edits {
        // ... a toggle made twice before it,
        if src.chance(1, 4) {
            let t = Edit::Toggle(src.index(DIRS));
            other.extend([t, t]);
        }
        // ... a direction set to the other value first and superseded,
        if let Edit::Direction(d, dir) = e {
            if src.chance(1, 3) {
                other.push(Edit::Direction(*d, if *dir == "lr" { "tb" } else { "lr" }));
            }
        }
        other.push(*e);
    }
    let (a, b) = (
        key_after(&store, source, &edits)?,
        key_after(&store, source, &other)?,
    );
    if a == b {
        Ok(())
    } else {
        Err(format!(
            "edits {edits:?} and {other:?} reach different keys {a} and {b}"
        ))
    }
}

#[test]
fn view_key_is_a_function_of_the_normalized_state() {
    check(
        "view_key_is_a_function_of_the_normalized_state",
        Config::cases(60),
        normalized,
    );
}

fn lease(src: &mut Source) -> Outcome {
    let store = SharedViewStore::default();
    let source = open_source(&store, &graph(DIRS, 24));
    let key = first(&store, source)["viewKey"]
        .as_str()
        .unwrap()
        .to_string();
    let t0 = src.below(1000);
    let ttl0 = 1 + src.below(500);
    let made = ask(
        &store,
        source,
        t0,
        json!({"viewKey": key, "lease": {"ttlMs": ttl0, "token": "t"}, "request": {"op": "toggle", "nodeId": "d0"}}),
    );
    if made["ok"] != json!(true) {
        return Err(format!("lease not made: {made}"));
    }
    let mut ends = t0 + ttl0;
    // A request that gives no `ttlMs` extends by the ttl of the lease as it stands, which the last one that gave one set.
    let mut current = ttl0;
    if made["lease"]["expiresAt"] != json!(ends) {
        return Err(format!("first lease {made}, expected {ends}"));
    }
    for _ in 0..src.index(10) {
        // Mostly inside the lease and out of order, sometimes later than its end.
        let now = if src.chance(1, 8) {
            ends + src.below(300)
        } else {
            src.below(ends)
        };
        let ttl = src.chance(1, 2).then(|| 1 + src.below(500));
        let mut request = json!({"leaseToken": "t"});
        if let Some(t) = ttl {
            request["lease"] = json!({"ttlMs": t});
        }
        let a = ask(&store, source, now, request);
        if now >= ends {
            if a["unknown"] != json!("lease") {
                return Err(format!(
                    "now {now} is at or after the end {ends}, the lease answered: {a}"
                ));
            }
            return Ok(());
        }
        let got = a["lease"]["expiresAt"].as_u64();
        current = ttl.unwrap_or(current);
        let expected = ends.max(now + current);
        if got != Some(expected) || expected < ends {
            return Err(format!(
                "now {now}, ttl {ttl:?}: expiresAt {got:?}, expected {expected} (end was {ends}): {a}"
            ));
        }
        ends = expected;
    }
    Ok(())
}

#[test]
fn lease_extension_never_shortens() {
    check("lease_extension_never_shortens", Config::cases(150), lease);
}

fn foreign(src: &mut Source) -> Outcome {
    let store = SharedViewStore::default();
    let source = open_source(&store, &graph(DIRS, 24));
    let scene = |key: &str| {
        ask(
            &store,
            source,
            1,
            json!({"viewKey": key, "request": {"op": "scene"}}),
        )
    };
    let base = first(&store, source)["viewKey"]
        .as_str()
        .unwrap()
        .to_string();
    // Every shared key reached, with what it answered when it was made.
    let mut keys: Vec<(String, Value)> = vec![(base.clone(), plain(scene(&base)))];
    let mut tokens = 0;
    for step in 0..1 + src.index(6) {
        let from = keys[src.index(keys.len())].0.clone();
        let e = edit(src);
        let leased = src.chance(1, 3);
        let mut request = json!({"viewKey": from, "request": e.request()});
        if leased {
            tokens += 1;
            request["lease"] = json!({"ttlMs": 100, "token": format!("t{tokens}")});
        }
        let a = ask(&store, source, 1, request);
        if a["ok"] != json!(true) {
            return Err(format!("step {step}: {e:?} failed: {a}"));
        }
        if leased {
            // Edits on the private copy by its token.
            let more = ask(
                &store,
                source,
                2,
                json!({"leaseToken": format!("t{tokens}"), "request": edit(src).request()}),
            );
            if more["ok"] != json!(true) {
                return Err(format!("step {step}: lease edit failed: {more}"));
            }
        } else {
            let k = a["viewKey"].as_str().unwrap().to_string();
            if !keys.iter().any(|(known, _)| *known == k) {
                let s = plain(scene(&k));
                keys.push((k, s));
            }
        }
        // No shared view shows another's edits.
        for (key, was) in &keys {
            let now = plain(scene(key));
            if &now != was {
                return Err(format!(
                    "after step {step} ({e:?}, leased {leased}) the view of key {key} answers differently"
                ));
            }
        }
    }
    Ok(())
}

#[test]
fn key_hit_never_sees_foreign_edits() {
    check(
        "key_hit_never_sees_foreign_edits",
        Config::cases(25),
        foreign,
    );
}

/// Runs the raw edit requests one after the other from the first state of `source`; the key reached.
fn key_after_requests(
    store: &SharedViewStore,
    source: u64,
    requests: &[Value],
) -> Result<String, String> {
    let mut key = first(store, source)["viewKey"]
        .as_str()
        .unwrap()
        .to_string();
    for r in requests {
        let a = ask(store, source, 1, json!({"viewKey": key, "request": r}));
        if a["ok"] != json!(true) {
            return Err(format!("{r} failed: {a}"));
        }
        key = a["viewKey"].as_str().unwrap().to_string();
    }
    Ok(key)
}

fn toggle(d: &str) -> Value {
    json!({"op": "toggle", "nodeId": d})
}

fn direction(d: Option<&str>, dir: &str) -> Value {
    match d {
        Some(d) => json!({"op": "direction", "nodeId": d, "direction": dir}),
        None => json!({"op": "direction", "direction": dir}),
    }
}

/// #425: the edits that commute (toggles of unrelated containers, directions of different containers) are recognized: the same state has one key, however it was reached. `normalized_edits` lists which commute and why.
#[test]
fn commuting_edits_are_normalized() {
    let store = SharedViewStore::default();
    let source = open_source(&store, &graph(DIRS, 24));
    let key = |r: &[Value]| key_after_requests(&store, source, r).unwrap();
    // `toggle d0, toggle d1, toggle d0` is `toggle d1` (the case #368 recorded).
    assert_eq!(
        key(&[toggle("d0"), toggle("d1"), toggle("d0")]),
        key(&[toggle("d1")])
    );
    // Two toggles in either order.
    assert_eq!(
        key(&[toggle("d0"), toggle("d1")]),
        key(&[toggle("d1"), toggle("d0")])
    );
    // Directions of two containers (and the root) in either order, and a superseded one of another container in between.
    assert_eq!(
        key(&[
            direction(Some("d0"), "tb"),
            direction(None, "lr"),
            direction(Some("d1"), "tb")
        ]),
        key(&[
            direction(Some("d1"), "tb"),
            direction(Some("d0"), "lr"),
            direction(None, "lr"),
            direction(Some("d0"), "tb")
        ])
    );
    // And what it still tells apart: another state.
    assert_ne!(key(&[toggle("d0")]), key(&[toggle("d1")]));
    assert_ne!(key(&[toggle("d0"), toggle("d1")]), key(&[toggle("d0")]));
}

/// #425: where edits do not commute the order stays in the key.
#[test]
fn edits_that_do_not_commute_keep_their_order() {
    let store = SharedViewStore::default();
    let source = open_source(&store, &graph(DIRS, 24));
    let key = |r: &[Value]| key_after_requests(&store, source, r).unwrap();
    // The same container's direction: the last one wins, so the order is the state.
    assert_ne!(
        key(&[direction(Some("d0"), "lr"), direction(Some("d0"), "tb")]),
        key(&[direction(Some("d0"), "tb"), direction(Some("d0"), "lr")])
    );
    // A toggle and a direction do not commute (a rebuild with them swapped drew differently): each ends the other's run.
    assert_ne!(
        key(&[toggle("d2"), direction(Some("d1"), "tb")]),
        key(&[direction(Some("d1"), "tb"), toggle("d2")])
    );
    // An edit of another kind between two toggles is a barrier: nothing moves across it (here a direction; the same for the rest).
    let barrier = direction(None, "tb");
    assert_ne!(
        key(&[toggle("d0"), barrier.clone(), toggle("d1")]),
        key(&[toggle("d1"), barrier.clone(), toggle("d0")])
    );
    assert_ne!(
        key(&[toggle("d0"), barrier.clone(), toggle("d0")]),
        key(&[barrier.clone()])
    );
}

/// #425: a toggle inside a container needs that container to be visible: toggles of nested containers do not commute.
#[test]
fn toggles_of_nested_containers_keep_their_order() {
    let store = SharedViewStore::default();
    let mut nodes = vec![
        json!({"id": "p", "kind": "directory", "label": "P"}),
        json!({"id": "c", "kind": "directory", "label": "C", "parentId": "p"}),
        json!({"id": "q", "kind": "directory", "label": "Q"}),
    ];
    for f in 0..4 {
        let parent = if f % 2 == 0 { "c" } else { "q" };
        nodes.push(json!({"id": format!("f{f}"), "kind": "file", "label": format!("f{f}"), "parentId": parent}));
    }
    let source = open_source(&store, &json!({"nodes": nodes, "edges": []}));
    let key = |r: &[Value]| key_after_requests(&store, source, r);
    // Inner first, then the outer: both collapse. The other order is refused (the inner one is no longer visible).
    let inner_outer = key(&[toggle("c"), toggle("p")]).unwrap();
    assert!(key(&[toggle("p"), toggle("c")]).is_err());
    assert_ne!(inner_outer, key(&[toggle("c")]).unwrap());
    assert_ne!(inner_outer, key(&[toggle("p")]).unwrap());
    // Unrelated containers around a nested pair still commute with it.
    assert_eq!(
        key(&[toggle("q"), toggle("c"), toggle("p")]).unwrap(),
        key(&[toggle("c"), toggle("q"), toggle("p")]).unwrap()
    );
    // A pair of the outer container after the inner one's toggle reduces as before.
    assert_eq!(
        key(&[toggle("c"), toggle("p"), toggle("p")]).unwrap(),
        key(&[toggle("c")]).unwrap()
    );
}

/// #425: the sequences that reach one key draw one scene: the commuted toggles give the scene of the state, whichever order
/// made it (each sequence in a store of its own, so that no cache hit stands in for the drawing).
#[test]
fn commuted_edits_draw_the_same_scene() {
    let scene_after = |requests: &[Value]| -> Value {
        let store = SharedViewStore::default();
        let source = open_source(&store, &graph(DIRS, 24));
        let mut key = first(&store, source)["viewKey"]
            .as_str()
            .unwrap()
            .to_string();
        let mut last = Value::Null;
        for r in requests {
            last = ask(&store, source, 1, json!({"viewKey": key, "request": r}));
            assert_eq!(last["ok"], json!(true), "{r}: {last}");
            key = last["viewKey"].as_str().unwrap().to_string();
        }
        assert!(last["scene"].is_object(), "{last}");
        // The scene counts the edits made (`layoutVersion`), which differ by the way: the rest is the drawing.
        let mut scene = last["scene"].clone();
        scene.as_object_mut().unwrap().remove("layoutVersion");
        scene
    };
    assert_eq!(
        scene_after(&[toggle("d0"), toggle("d1"), toggle("d0")]),
        scene_after(&[toggle("d1")])
    );
    assert_eq!(
        scene_after(&[toggle("d0"), toggle("d1")]),
        scene_after(&[toggle("d1"), toggle("d0")])
    );
    assert_eq!(
        scene_after(&[direction(Some("d0"), "tb"), direction(Some("d1"), "tb")]),
        scene_after(&[direction(Some("d1"), "tb"), direction(Some("d0"), "tb")])
    );
}

/// #425: a view opened from the normalized descriptor of a commuted toggle run and of a direction run draws what the original
/// view (made in the other order) draws.
#[test]
fn a_view_rebuilt_from_a_normalized_descriptor_draws_the_original() {
    for requests in [
        vec![toggle("d1"), toggle("d0"), toggle("d2"), toggle("d2")],
        vec![direction(Some("d1"), "tb"), direction(Some("d0"), "tb")],
    ] {
        let store = SharedViewStore::default();
        let source = open_source(&store, &graph(DIRS, 24));
        let mut key = first(&store, source)["viewKey"]
            .as_str()
            .unwrap()
            .to_string();
        let mut last = Value::Null;
        for r in &requests {
            last = ask(&store, source, 1, json!({"viewKey": key, "request": r}));
            key = last["viewKey"].as_str().unwrap().to_string();
        }
        let d = ask(
            &store,
            source,
            2,
            json!({"viewKey": key, "request": {"op": "descriptor"}}),
        );
        // The descriptor lists the edits in the canonical order, not the order made.
        assert_ne!(d["descriptor"]["edits"], json!(requests), "{d}");
        let other = SharedViewStore::default();
        let source2 = open_source(&other, &graph(DIRS, 24));
        let opened = ask(
            &other,
            source2,
            1,
            json!({"descriptor": d["descriptor"], "request": {"op": "scene"}}),
        );
        assert_eq!(opened["ok"], json!(true), "{opened}");
        let strip = |a: &Value| {
            let mut s = a["scene"].clone();
            s.as_object_mut().unwrap().remove("layoutVersion");
            s
        };
        assert_eq!(strip(&last), strip(&opened));
    }
}

/// #425: a `configure` in the list switches the toggle reduction off (the final state cannot tell what each toggle ran under):
/// both toggles ran under `localToggle`, so the order stays in the key. (`filter`, `reveal` and `restore` are covered by the
/// unit test `views::tests::toggles_keep_their_order_around_configure_filter_reveal_restore`.)
#[test]
fn toggles_keep_their_order_around_configure() {
    let store = SharedViewStore::default();
    let source = open_source(&store, &graph(DIRS, 24));
    let key = |r: &[Value]| key_after_requests(&store, source, r).unwrap();
    let on = json!({"op": "configure", "options": {"localToggle": true}});
    let off = json!({"op": "configure", "options": {"localToggle": false}});
    // A: both toggles ran under localToggle.
    assert_ne!(
        key(&[on.clone(), toggle("d1"), toggle("d0"), off.clone()]),
        key(&[on.clone(), toggle("d0"), toggle("d1"), off.clone()])
    );
}
