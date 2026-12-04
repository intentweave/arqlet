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
    // one it cancels or replaces; edits that merely commute are not recognized, see `commuting_edits_are_not_normalized`): ...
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

/// Finding of the first run of `view_key_is_a_function_of_the_normalized_state` with commuting edits swapped (shrunk to
/// three edits): the descriptor reduces only an edit right after the one it cancels or replaces, so the same state reached
/// by `toggle d0, toggle d1, toggle d0` and by `toggle d1` has two keys: a second view of one state, not a wrong answer.
/// #425. Documented, not pinned: the test does not fail when the normalization is improved.
#[test]
fn commuting_edits_are_not_normalized() {
    let store = SharedViewStore::default();
    let source = open_source(&store, &graph(DIRS, 24));
    let a = key_after(&store, source, &[Edit::Toggle(1)]).unwrap();
    let b = key_after(
        &store,
        source,
        &[Edit::Toggle(0), Edit::Toggle(1), Edit::Toggle(0)],
    )
    .unwrap();
    // Both reach a key (16 hex digits). Not asserted: that they differ. Remove this test when #425 is fixed (they may then be
    // equal, and the property can swap commuting edits too).
    assert!(a.len() == 16 && b.len() == 16, "#425: {a} {b}");
}
