//! The memory budget of a scope session and its eviction (#448, step 6, provisional): `openScope` with `budget`, an expansion that
//! makes room, `evictScope`. After an eviction the session holds what one holds that never loaded the evicted part.
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

fn call(request: Value) -> Value {
    serde_json::from_str(&arqlet_runtime::dispatch(&request.to_string())).unwrap()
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

/// A chain a-b-c-d-e-f with a cycle, a self-loop and parallel edges across the border between b and c, a container `pkg` that
/// holds a and b, an edge to an id the store lacks and an edge without a target.
fn chain() -> Value {
    json!({
        "nodes": [node("pkg", None), node("a", Some("pkg")), node("b", Some("pkg")), node("c", None), node("d", None),
                  node("e", None), node("f", None)],
        "edges": [
            edge("ab", "calls", "a", Some("b")), edge("ba", "calls", "b", Some("a")), edge("bb", "calls", "b", Some("b")),
            edge("bc1", "calls", "b", Some("c")), edge("bc2", "owns", "b", Some("c")), edge("cb", "calls", "c", Some("b")),
            edge("cc", "calls", "c", Some("c")), edge("cd", "calls", "c", Some("d")), edge("de", "calls", "d", Some("e")),
            edge("ed", "calls", "e", Some("d")), edge("ef", "calls", "e", Some("f")),
            edge("ghost", "calls", "d", Some("nowhere")), edge("open", "calls", "e", None),
        ]
    })
}

/// org > app > {mod1 > {f1, f2 > g1}, mod2 > f3}, org > other > x, and a top-level y; a cycle, a self-loop, parallel edges, an
/// edge to an id the store lacks and one without a target across the borders.
fn tree() -> Value {
    json!({
        "nodes": [node("org", None), node("app", Some("org")), node("mod1", Some("app")), node("mod2", Some("app")),
                  node("f1", Some("mod1")), node("f2", Some("mod1")), node("g1", Some("f2")), node("f3", Some("mod2")),
                  node("other", Some("org")), node("x", Some("other")), node("y", None)],
        "edges": [
            edge("f1f2", "calls", "f1", Some("f2")), edge("f2f1", "calls", "f2", Some("f1")), edge("f1f1", "calls", "f1", Some("f1")),
            edge("f2g1", "calls", "f2", Some("g1")),
            edge("f1x1", "calls", "f1", Some("x")), edge("f1x2", "owns", "f1", Some("x")), edge("xf1", "calls", "x", Some("f1")),
            edge("f3y", "calls", "f3", Some("y")), edge("g1ghost", "calls", "g1", Some("nowhere")), edge("f3open", "calls", "f3", None),
            edge("m2m1", "calls", "mod2", Some("mod1")), edge("appother", "calls", "app", Some("other")),
            edge("xx", "calls", "x", Some("x")),
        ]
    })
}

fn near(anchors: &[&str], hops: u64) -> Value {
    json!({"kind": "neighbourhood", "anchors": anchors, "hops": hops})
}

fn below(root: &str, depth: Option<u64>) -> Value {
    let mut s = json!({"kind": "subtree", "root": root});
    if let Some(d) = depth {
        s["depth"] = json!(d);
    }
    s
}

/// Answers the demands of a request from the reference adapter, as a host would from a store. `tamper` changes each round's
/// blocks (order, padding).
fn serve_with(
    session: &mut EngineSession,
    request: Value,
    graph: &Value,
    text: bool,
    tamper: &dyn Fn(&mut Vec<Value>),
) -> Value {
    let mut blocks: Vec<Value> = Vec::new();
    for round in 0..40 {
        let mut r = request.clone();
        r["blocks"] = json!(blocks);
        r["round"] = json!(round);
        let answer = if text {
            serde_json::from_str(&session.run(&r.to_string())).unwrap()
        } else {
            session.run_value(&r)
        };
        if answer["error"] != "demand" {
            return answer;
        }
        let loaded = call(
            json!({"op": "referenceBlocks", "graph": graph, "revision": 7,
            "demands": answer["demand"]["blocks"]}),
        );
        let mut new: Vec<Value> = loaded["blocks"].as_array().unwrap().clone();
        tamper(&mut new);
        blocks.extend(new);
    }
    panic!("the demand never ended");
}

fn serve(session: &mut EngineSession, request: Value, graph: &Value) -> Value {
    serve_with(session, request, graph, false, &|_| {})
}

fn merged(mut base: Value, extra: Value) -> Value {
    for (k, v) in extra.as_object().unwrap() {
        base[k] = v.clone();
    }
    base
}

fn open(graph: &Value, scope: &Value, extra: Value) -> (EngineSession, Value) {
    let mut session = EngineSession::default();
    let request = merged(
        json!({"op": "openScope", "open": true, "scope": scope, "revision": 7}),
        extra,
    );
    let answer = serve(&mut session, request, graph);
    assert_eq!(answer["ok"], true, "{answer}");
    (session, answer)
}

fn expand(s: &mut EngineSession, g: &Value, request: Value) -> Value {
    serve(s, merged(json!({"op": "expandScope"}), request), g)
}

fn evict(s: &mut EngineSession, request: Value) -> Value {
    s.run_value(&merged(json!({"op": "evictScope"}), request))
}

fn export(s: &mut EngineSession) -> Value {
    s.run_value(&json!({"op": "export"}))
}

fn sorted(mut l: Vec<Value>) -> Vec<Value> {
    l.sort_by_key(|n| n["id"].as_str().unwrap().to_string());
    l
}

/// What a session is, minus how it got there: the members and their edges (sorted), and the scope's own record without the
/// declared scope and its history (`scope`, `scopeKey`, `expansions`, `evictions`, `budget`).
fn state(s: &mut EngineSession) -> Value {
    let e = export(s);
    let g = &e["snapshot"]["sourceGraph"];
    let g = if g.is_null() {
        &e["snapshot"]["graph"]
    } else {
        g
    };
    let mut partial = e["snapshot"]["partial"].clone();
    for k in ["expansions", "evictions", "budget", "scope", "scopeKey"] {
        partial.as_object_mut().unwrap().remove(k);
    }
    json!({"nodes": sorted(g["nodes"].as_array().unwrap().clone()),
        "edges": sorted(g["edges"].as_array().unwrap().clone()), "partial": partial})
}

fn members(s: &mut EngineSession) -> BTreeSet<String> {
    state(s)["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["id"].as_str().unwrap().to_string())
        .collect()
}

fn set(ids: &[&str]) -> BTreeSet<String> {
    ids.iter().map(|s| s.to_string()).collect()
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|s| s.as_str().unwrap().to_string())
        .collect()
}

/// An independent evaluator of what a session on the members `m` of `g` must say: the edges among them, the boundary (every
/// edge with exactly one member end, once, with the member's direction), the stubs (far ends, the children a subtree cuts off,
/// the ancestors outside), and `reparented`.
fn assert_state_of(s: &mut EngineSession, g: &Value, subtree: bool, what: &str) {
    let st = state(s);
    let m: BTreeSet<String> = st["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["id"].as_str().unwrap().to_string())
        .collect();
    let all: BTreeMap<String, Option<String>> = g["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| {
            (
                n["id"].as_str().unwrap().to_string(),
                n["parentId"].as_str().map(str::to_string),
            )
        })
        .collect();
    let mut inner = BTreeSet::new();
    let mut boundary: BTreeMap<String, (String, String, String)> = BTreeMap::new();
    let mut far: BTreeSet<String> = BTreeSet::new();
    for e in g["edges"].as_array().unwrap() {
        let id = e["id"].as_str().unwrap().to_string();
        let source = e["source"].as_str().unwrap();
        let target = e["target"].as_str();
        let (s_in, t_in) = (m.contains(source), target.is_some_and(|t| m.contains(t)));
        if s_in && t_in {
            inner.insert(id);
        } else if s_in || t_in {
            let (member, direction, other) = if s_in {
                (source, "out", target)
            } else {
                (target.unwrap(), "in", Some(source))
            };
            let end = match other {
                None => "noTarget",
                Some(o) if all.contains_key(o) => {
                    far.insert(o.to_string());
                    "stub"
                }
                Some(_) => "unresolved",
            };
            boundary.insert(
                id,
                (member.to_string(), direction.to_string(), end.to_string()),
            );
        }
    }
    let got_inner: BTreeSet<String> = st["edges"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["id"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(got_inner, inner, "{what}: edges");
    let got_boundary: BTreeMap<String, (String, String, String)> = st["partial"]["boundary"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| {
            (
                b["edge"].as_str().unwrap().to_string(),
                (
                    b["member"].as_str().unwrap().to_string(),
                    b["direction"].as_str().unwrap().to_string(),
                    b["end"].as_str().unwrap().to_string(),
                ),
            )
        })
        .collect();
    assert_eq!(got_boundary, boundary, "{what}: boundary");
    let mut stubs = far.clone();
    if subtree {
        for (id, parent) in &all {
            if parent.as_ref().is_some_and(|p| m.contains(p)) && !m.contains(id) {
                stubs.insert(id.clone());
            }
        }
    }
    let mut ancestors = BTreeSet::new();
    for id in m.iter().chain(stubs.iter()) {
        let mut at = all[id].clone();
        while let Some(p) = at {
            if !m.contains(&p) {
                ancestors.insert(p.clone());
            }
            at = all[&p].clone();
        }
    }
    stubs.extend(ancestors);
    let got_stubs: BTreeSet<String> = st["partial"]["stubs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["id"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(got_stubs, stubs, "{what}: stubs");
    let reparented: BTreeMap<String, String> = m
        .iter()
        .filter_map(|id| {
            let p = all[id].clone()?;
            (!m.contains(&p)).then(|| (id.clone(), p))
        })
        .collect();
    let got_reparented: BTreeMap<String, String> = st["partial"]["reparented"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            (
                r["id"].as_str().unwrap().to_string(),
                r["parentId"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    assert_eq!(got_reparented, reparented, "{what}: reparented");
    for n in st["nodes"].as_array().unwrap() {
        let id = n["id"].as_str().unwrap();
        let want = all[id].clone().filter(|p| m.contains(p));
        assert_eq!(
            n["parentId"].as_str().map(str::to_string),
            want,
            "{what}: parent of {id}"
        );
    }
}

/// Evicting a part and loading it again is what never loading it is (members, edges, stubs, boundary, counts, reparenting,
/// completeness), and with `layout: "fresh"` the scene is the same too.
#[test]
fn evicting_then_expanding_again_equals_never_having_evicted() {
    let g = chain();
    // (declared, expansion, evicted by drop, the scope opened at once for what stays)
    let cases: Vec<(Value, Value, Vec<&str>, Value)> = vec![
        (
            near(&["a"], 1),
            json!({"moreHops": 2}),
            vec!["c", "d"],
            near(&["a"], 1),
        ),
        (
            near(&["a"], 1),
            json!({"moreHops": 2}),
            vec!["d"],
            near(&["a"], 2),
        ),
        (
            near(&["a"], 1),
            json!({"moreHops": 4}),
            vec!["c", "d", "e", "f"],
            near(&["a"], 1),
        ),
        // A container joins and goes again: its members stay on top, the stub is their parent.
        (
            near(&["b"], 1),
            json!({"at": ["pkg"]}),
            vec!["pkg"],
            near(&["b"], 1),
        ),
        (
            near(&["a", "e"], 1),
            json!({"at": ["c"], "hops": 1}),
            vec!["c"],
            near(&["a", "e"], 1),
        ),
    ];
    for (declared, expansion, gone, direct_scope) in cases {
        for fresh in [true, false] {
            let what = format!("{declared} + {expansion} - {gone:?} fresh={fresh}");
            let layout = json!(if fresh { "fresh" } else { "patch" });
            let (mut direct, d) = open(&g, &direct_scope, json!({}));
            let (mut s, _) = open(&g, &declared, json!({}));
            let grown = expand(
                &mut s,
                &g,
                merged(expansion.clone(), json!({"layout": layout})),
            );
            assert_eq!(grown["ok"], true, "{what}: {grown}");
            let larger = state(&mut s);
            let larger_scene = s.run_value(&json!({"op": "scene"}));
            let done = evict(&mut s, json!({"drop": gone, "layout": layout}));
            assert_eq!(done["ok"], true, "{what}: {done}");
            assert_eq!(done["changed"], true, "{what}");
            assert_eq!(strings(&done["evicted"]), gone, "{what}");
            assert_eq!(state(&mut s), state(&mut direct), "{what}");
            assert_eq!(done["stubs"], d["stubs"], "{what}");
            assert_eq!(done["boundary"], d["boundary"], "{what}");
            assert_eq!(done["boundaryCounts"], d["boundaryCounts"], "{what}");
            assert_eq!(done["reparented"], d["reparented"], "{what}");
            assert_eq!(done["completeness"], d["completeness"], "{what}");
            assert_eq!(done["scope"], declared, "{what}");
            assert_state_of(&mut s, &g, false, &what);
            // The reads agree as well.
            for id in members(&mut direct) {
                for request in [
                    json!({"op": "neighbourhood", "nodeId": id, "hops": 2}),
                    json!({"op": "details", "nodeId": id}),
                ] {
                    let (a, b) = (s.run_value(&request), direct.run_value(&request));
                    if fresh {
                        assert_eq!(a, b, "{what}: {request}");
                    } else {
                        assert_eq!(a["completeness"], b["completeness"], "{what}: {request}");
                    }
                }
            }
            if fresh {
                assert_eq!(
                    s.run_value(&json!({"op": "scene"})),
                    direct.run_value(&json!({"op": "scene"})),
                    "{what}: scene"
                );
            }
            // Expanding again gives the larger state back.
            let again = expand(
                &mut s,
                &g,
                merged(expansion.clone(), json!({"layout": layout})),
            );
            assert_eq!(again["ok"], true, "{what}: {again}");
            assert_eq!(state(&mut s), larger, "{what}: again");
            if fresh {
                assert_eq!(
                    s.run_value(&json!({"op": "scene"})),
                    larger_scene,
                    "{what}: scene again"
                );
            }
            // The record keeps the history.
            let partial = export(&mut s)["snapshot"]["partial"].clone();
            assert_eq!(
                partial["evictions"],
                json!([{"ids": gone, "reason": "explicit"}]),
                "{what}"
            );
        }
    }
}

/// `keep` evicts everything that is not the declared scope, kept or the container of one of those.
#[test]
fn keep_takes_everything_else_back_to_stubs() {
    let g = chain();
    let (mut s, _) = open(&g, &near(&["a"], 1), json!({}));
    let (mut direct2, _) = open(&g, &near(&["a"], 2), json!({}));
    expand(&mut s, &g, json!({"moreHops": 4}));
    assert_eq!(members(&mut s), set(&["a", "b", "c", "d", "e", "f"]));
    let r = evict(&mut s, json!({"keep": ["c", "nowhere"]}));
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(strings(&r["evicted"]), ["d", "e", "f"]);
    assert_eq!(strings(&r["absent"]), ["nowhere"]);
    assert_eq!(state(&mut s), state(&mut direct2));
    // Nothing beyond the declared scope is left with an empty `keep`.
    let r = evict(&mut s, json!({"keep": []}));
    assert_eq!(strings(&r["evicted"]), ["c"]);
    assert_eq!(members(&mut s), set(&["a", "b"]));
    // Nothing to evict changes nothing, not even the revision.
    let before = export(&mut s);
    let r = evict(&mut s, json!({"keep": []}));
    assert_eq!(r["ok"], true);
    assert_eq!(r["changed"], false);
    assert_eq!(r["evicted"], json!([]));
    assert_eq!(export(&mut s), before);
    // A container that holds a member that stays, stays with `keep`; `drop` takes it, and its members go on top.
    let (mut s, _) = open(&g, &near(&["b"], 1), json!({}));
    expand(&mut s, &g, json!({"at": ["pkg", "d"]}));
    assert!(members(&mut s).contains("pkg"));
    let r = evict(&mut s, json!({"keep": ["a"]}));
    assert_eq!(strings(&r["evicted"]), ["d"], "{r}");
    assert!(
        members(&mut s).contains("pkg"),
        "pkg holds a member that stays"
    );
    let r = evict(&mut s, json!({"drop": ["pkg"]}));
    assert_eq!(strings(&r["evicted"]), ["pkg"], "{r}");
    assert_state_of(&mut s, &g, false, "pkg dropped");
}

/// Every set of members that can leave (a chain, a tree) leaves a state that an independent evaluator derives from the member set.
#[test]
fn every_eviction_leaves_what_the_members_say() {
    let g = chain();
    let loose = ["c", "d", "e", "f"];
    for mask in 0u32..16 {
        let gone: Vec<&str> = (0..4)
            .filter(|i| mask & (1 << i) != 0)
            .map(|i| loose[i])
            .collect();
        for fresh in [false, true] {
            let (mut s, _) = open(&g, &near(&["a"], 1), json!({}));
            expand(&mut s, &g, json!({"moreHops": 4}));
            let r = evict(
                &mut s,
                json!({"drop": gone, "layout": if fresh {"fresh"} else {"patch"}}),
            );
            assert_eq!(r["ok"], true, "{gone:?}: {r}");
            assert_state_of(&mut s, &g, false, &format!("{gone:?} fresh={fresh}"));
        }
    }
    let t = tree();
    let loose = ["mod1", "mod2", "f1", "f2", "g1", "f3"];
    for mask in 0u32..64 {
        let gone: Vec<&str> = (0..6)
            .filter(|i| mask & (1 << i) != 0)
            .map(|i| loose[i])
            .collect();
        let (mut s, _) = open(&t, &below("app", Some(0)), json!({}));
        let grown = expand(&mut s, &t, json!({"moreDepth": 3}));
        assert_eq!(grown["ok"], true, "{grown}");
        assert_eq!(members(&mut s).len(), 7);
        let r = evict(&mut s, json!({"drop": gone}));
        assert_eq!(r["ok"], true, "{gone:?}: {r}");
        assert_state_of(&mut s, &t, true, &format!("subtree {gone:?}"));
    }
}

/// A subtree scope: evicting levels gives the shallower scope back, and expanding again the deeper one.
#[test]
fn a_subtree_session_evicts_and_grows_again() {
    let t = tree();
    for fresh in [false, true] {
        let layout = json!(if fresh { "fresh" } else { "patch" });
        let (mut direct, d) = open(&t, &below("app", Some(1)), json!({}));
        let (mut s, _) = open(&t, &below("app", Some(1)), json!({}));
        expand(&mut s, &t, json!({"moreDepth": 2, "layout": layout}));
        let deep = state(&mut s);
        assert_eq!(members(&mut s).len(), 7);
        let r = evict(
            &mut s,
            json!({"drop": ["f1", "f2", "g1", "f3"], "layout": layout}),
        );
        assert_eq!(r["ok"], true, "{r}");
        assert_eq!(state(&mut s), state(&mut direct));
        assert_eq!(r["stubs"], d["stubs"]);
        assert_eq!(r["completeness"], d["completeness"]);
        assert_state_of(&mut s, &t, true, "subtree");
        let r = expand(&mut s, &t, json!({"moreDepth": 2, "layout": layout}));
        assert_eq!(r["ok"], true, "{r}");
        assert_eq!(state(&mut s), deep);
        // The child stubs are the way back in.
        evict(&mut s, json!({"keep": [], "layout": layout}));
        let r = expand(&mut s, &t, json!({"layout": layout}));
        assert_eq!(r["ok"], true, "{r}");
        assert_eq!(
            state(&mut s),
            state(&mut open(&t, &below("app", Some(2)), json!({})).0)
        );
    }
}

/// A budget in nodes: an expansion over it evicts the farthest unpinned members, `keep` pins what the host shows, the anchors and
/// the declared scope stay.
#[test]
fn an_expansion_over_the_budget_evicts_the_farthest() {
    let g = chain();
    let budget = json!({"nodes": 4});
    let (mut s, opened) = open(&g, &near(&["a"], 1), json!({"budget": budget}));
    assert_eq!(opened["budget"], budget);
    assert_eq!(opened["scopeSize"]["nodes"], 2);
    for step in ["c", "d"] {
        let r = expand(&mut s, &g, json!({}));
        assert_eq!(r["ok"], true, "{step}: {r}");
        assert!(r.get("evicted").is_none(), "{r}");
    }
    assert_eq!(members(&mut s), set(&["a", "b", "c", "d"]));
    // e joins: the budget is 4, so the farthest of the old members from the anchor a and the point e goes: c (two hops from both).
    let r = expand(&mut s, &g, json!({}));
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(strings(&r["evicted"]), ["c"]);
    assert_eq!(r["added"]["nodes"], 1);
    assert_eq!(r["scopeSize"]["nodes"], 4);
    assert_eq!(members(&mut s), set(&["a", "b", "d", "e"]));
    assert_state_of(&mut s, &g, false, "after the eviction");
    // The evicted member is a stub again, with its edges counted at the member that stays.
    let stubs: BTreeSet<String> = r["stubs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["id"].as_str().unwrap().to_string())
        .collect();
    assert!(stubs.contains("c"), "{stubs:?}");
    let export = export(&mut s);
    assert_eq!(export["snapshot"]["partial"]["budget"], budget);
    assert_eq!(
        export["snapshot"]["partial"]["evictions"],
        json!([{"ids": ["c"], "reason": "budget"}])
    );

    // The host pins c (it is on screen): d is the one that goes.
    let (mut s, _) = open(&g, &near(&["a"], 1), json!({"budget": budget}));
    expand(&mut s, &g, json!({}));
    expand(&mut s, &g, json!({}));
    let r = expand(&mut s, &g, json!({"keep": ["c"]}));
    assert_eq!(strings(&r["evicted"]), ["d"], "{r}");
    assert_eq!(members(&mut s), set(&["a", "b", "c", "e"]));
    assert_state_of(&mut s, &g, false, "pinned c");
    // The declared scope stays whatever the sequence of expansions.
    let (mut s, _) = open(&g, &near(&["a"], 1), json!({"budget": {"nodes": 5}}));
    for _ in 0..3 {
        for at in ["e", "f", "d", "c"] {
            let r = expand(&mut s, &g, json!({"at": [at], "keep": ["c", "d"]}));
            assert_eq!(r["ok"], true, "{at}: {r}");
            let m = members(&mut s);
            assert!(m.contains("a") && m.contains("b") && m.len() <= 5, "{m:?}");
            assert_state_of(&mut s, &g, false, at);
        }
    }
}

/// Pinned members survive any number of budget evictions: the declared scope, `keep`, and the containers of both.
#[test]
fn pinned_members_are_never_evicted() {
    let t = tree();
    let (mut s, _) = open(&t, &below("app", Some(1)), json!({"budget": {"nodes": 6}}));
    let declared = set(&["app", "mod1", "mod2"]);
    // Grows into the leaves with `f1` pinned: f1 and its container mod1 stay in every step.
    for at in ["f1", "f2", "f3", "g1", "f2", "f3"] {
        let r = expand(&mut s, &t, json!({"at": [at], "keep": ["f1"]}));
        assert_eq!(r["ok"], true, "{at}: {r}");
        let m = members(&mut s);
        assert!(m.is_superset(&declared), "{m:?}");
        assert!(m.contains("f1"), "{at}: f1 is pinned: {m:?}");
        assert!(m.len() <= 6, "{m:?}");
        assert_state_of(&mut s, &t, true, at);
    }
    // Asking an explicit eviction of the declared scope is refused, with nothing applied.
    let before = export(&mut s);
    let r = evict(&mut s, json!({"drop": ["mod1", "f1"]}));
    assert_eq!(r["error"], "pinned", "{r}");
    assert_eq!(r["pinned"], json!(["mod1"]));
    assert_eq!(export(&mut s), before);
    // A neighbourhood's anchors, too.
    let g = chain();
    let (mut s, _) = open(&g, &near(&["a"], 1), json!({}));
    let r = evict(&mut s, json!({"drop": ["a"]}));
    assert_eq!(r["error"], "pinned", "{r}");
}

/// A budget that cannot be met without evicting what is pinned refuses the request, says why with the sizes, and applies
/// nothing: at the opening, and at an expansion.
#[test]
fn an_impossible_budget_is_refused_with_the_sizes() {
    let g = chain();
    // The declared scope alone is over the budget: not opened.
    let mut s = EngineSession::default();
    let before = export(&mut s);
    let r = serve(
        &mut s,
        json!({"op": "openScope", "open": true, "scope": near(&["a"], 1), "revision": 7, "budget": {"nodes": 1}}),
        &g,
    );
    assert_eq!(r["ok"], false, "{r}");
    assert_eq!(r["error"], "budget", "{r}");
    assert_eq!(r["pinned"]["nodes"], 2);
    assert_eq!(r["budget"], json!({"nodes": 1, "bytes": null}));
    assert!(r["message"].as_str().unwrap().contains("1 nodes"), "{r}");
    assert_eq!(export(&mut s), before);
    let r = serve(
        &mut s,
        json!({"op": "openScope", "open": true, "scope": near(&["a"], 1), "revision": 7, "budget": {"bytes": 100}}),
        &g,
    );
    assert_eq!(r["error"], "budget", "{r}");
    assert!(r["pinned"]["bytes"].as_u64().unwrap() > 100);
    assert_eq!(export(&mut s), before);

    // An expansion whose own members and pins do not fit.
    let (mut s, _) = open(&g, &near(&["a"], 1), json!({"budget": {"nodes": 3}}));
    let before = export(&mut s);
    let r = expand(&mut s, &g, json!({"moreHops": 2}));
    assert_eq!(r["ok"], false, "{r}");
    assert_eq!(r["error"], "budget", "{r}");
    assert_eq!(r["wanted"]["nodes"], 4);
    assert!(r["pinned"]["nodes"].as_u64().unwrap() >= 4);
    assert_eq!(export(&mut s), before, "nothing is applied");
    // The same with a pin that does not leave room.
    let r = expand(&mut s, &g, json!({}));
    assert_eq!(r["ok"], true, "{r}");
    let before = export(&mut s);
    let r = expand(&mut s, &g, json!({"at": ["d"], "keep": ["c"]}));
    assert_eq!(r["error"], "budget", "{r}");
    assert_eq!(export(&mut s), before);
    // A budget that is no budget is refused when it is read.
    for bad in [
        json!({}),
        json!({"nodes": 0}),
        json!({"nodes": "3"}),
        json!({"pages": 3}),
        json!(3),
    ] {
        let r = serve(
            &mut EngineSession::default(),
            json!({"op": "openScope", "open": true, "scope": near(&["a"], 1), "revision": 7, "budget": bad}),
            &g,
        );
        assert_eq!(r["ok"], false, "{bad}: {r}");
        assert!(
            r["error"].as_str().unwrap().contains("budget"),
            "{bad}: {r}"
        );
    }
}

/// A budget in bytes (a portable model, the same on every platform) evicts too.
#[test]
fn a_byte_budget_evicts() {
    let g = chain();
    let big = json!({"budget": {"bytes": 1_000_000}});
    // The sizes of the model, as an opening and an eviction with a generous budget report them: a, b and c; then a, b and d
    // (c is a stub again, and its three edges to b and one to d are boundary entries, which cost more than the member did);
    // then a, b, c and d.
    let (_, three) = open(&g, &near(&["a"], 2), big.clone());
    let (_, four) = open(&g, &near(&["a"], 3), big.clone());
    let (mut other, _) = open(&g, &near(&["a"], 1), big.clone());
    expand(&mut other, &g, json!({"at": ["c", "d"]}));
    let abd = evict(&mut other, json!({"drop": ["c"]}))["scopeSize"]["bytes"]
        .as_u64()
        .unwrap();
    let (three, four) = (
        three["scopeSize"]["bytes"].as_u64().unwrap(),
        four["scopeSize"]["bytes"].as_u64().unwrap(),
    );
    assert!(three < abd && abd < four, "{three} {abd} {four}");
    let (mut s, o) = open(&g, &near(&["a"], 1), json!({"budget": {"bytes": abd}}));
    assert!(o["scopeSize"]["bytes"].as_u64().unwrap() < three);
    let r = expand(&mut s, &g, json!({}));
    assert_eq!(r["ok"], true, "{r}");
    assert!(r.get("evicted").is_none(), "{r}");
    // d joins: the four members do not fit, so the farthest of the old ones (c) goes, as with a budget of four nodes.
    let r = expand(&mut s, &g, json!({}));
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(strings(&r["evicted"]), ["c"], "{r}");
    assert_eq!(r["scopeSize"]["bytes"], abd);
    assert_eq!(members(&mut s), set(&["a", "b", "d"]));
    assert_state_of(&mut s, &g, false, "bytes");
    // Bytes and nodes together: both must hold.
    let (mut s, _) = open(
        &g,
        &near(&["a"], 1),
        json!({"budget": {"bytes": 1_000_000, "nodes": 3}}),
    );
    expand(&mut s, &g, json!({}));
    let r = expand(&mut s, &g, json!({}));
    assert_eq!(strings(&r["evicted"]), ["c"], "{r}");
}

/// The eviction order is a function of the state and the request, not of block order, padding or the path the request took.
#[test]
fn eviction_is_deterministic() {
    let g = chain();
    let run = |text: bool, shuffled: bool| {
        let tamper: Box<dyn Fn(&mut Vec<Value>)> = if shuffled {
            Box::new(|blocks| {
                blocks.reverse();
                let wide = call(
                    json!({"op": "referenceBlocks", "graph": chain(), "revision": 7,
                    "demands": [{"on": "adjacency", "ids": ["a", "b", "c", "d", "e", "f", "pkg"]}]}),
                );
                blocks.push(wide["blocks"][0].clone());
            })
        } else {
            Box::new(|_| {})
        };
        let mut s = EngineSession::default();
        let r = serve_with(
            &mut s,
            json!({"op": "openScope", "open": true, "scope": near(&["a"], 1), "revision": 7, "budget": {"nodes": 4}}),
            &g,
            text,
            &*tamper,
        );
        assert_eq!(r["ok"], true, "{r}");
        let mut answers = vec![r];
        for request in [
            json!({"op": "expandScope"}),
            json!({"op": "expandScope"}),
            json!({"op": "expandScope"}),
            json!({"op": "expandScope", "at": ["f"], "keep": ["d"]}),
            json!({"op": "expandScope", "moreHops": 2}),
        ] {
            answers.push(serve_with(&mut s, request, &g, text, &*tamper));
        }
        answers.push(export(&mut s));
        answers
    };
    let reference = run(false, false);
    assert_eq!(run(false, false), reference, "twice");
    assert_eq!(run(true, false), reference, "text path");
    // Shuffled and padded blocks give the same evictions and the same state (the answers' `rounds` and block order do not enter).
    let shuffled = run(false, true);
    for (a, b) in reference.iter().zip(&shuffled) {
        assert_eq!(a["evicted"], b["evicted"]);
        assert_eq!(a["stubs"], b["stubs"]);
        assert_eq!(a["boundary"], b["boundary"]);
    }
    assert_eq!(reference.last(), shuffled.last());
    // At least one eviction happened.
    let all: Vec<Value> = reference
        .iter()
        .filter_map(|a| a.get("evicted"))
        .cloned()
        .collect();
    assert!(!all.is_empty(), "{all:?}");
}

/// Two members at the same distance go in the order of their ids.
#[test]
fn ties_go_by_id() {
    // A star: the anchor `hub` with four leaves, all at the same distance from it and from the expansion point.
    let nodes: Vec<Value> = ["hub", "l1", "l2", "l3", "l4", "new"]
        .iter()
        .map(|i| node(i, None))
        .collect();
    let edges: Vec<Value> = ["l1", "l2", "l3", "l4", "new"]
        .iter()
        .map(|l| edge(&format!("e-{l}"), "k", "hub", Some(l)))
        .collect();
    let g = json!({"nodes": nodes, "edges": edges});
    let (mut s, _) = open(&g, &near(&["hub"], 0), json!({"budget": {"nodes": 4}}));
    let r = expand(&mut s, &g, json!({"at": ["l4", "l2", "l3"]}));
    assert_eq!(r["ok"], true, "{r}");
    assert!(r.get("evicted").is_none(), "{r}");
    let r = expand(&mut s, &g, json!({"at": ["new"]}));
    assert_eq!(strings(&r["evicted"]), ["l2"], "{r}");
    assert_eq!(members(&mut s), set(&["hub", "l3", "l4", "new"]));
    let r = expand(&mut s, &g, json!({"at": ["l1"]}));
    assert_eq!(strings(&r["evicted"]), ["l3"], "{r}");
}

/// Export and load carry the budget and the evictions: a replica restores the session and goes on as it does.
#[test]
fn a_budgeted_session_round_trips() {
    let g = chain();
    let (mut s, _) = open(&g, &near(&["a"], 1), json!({"budget": {"nodes": 4}}));
    for _ in 0..3 {
        expand(&mut s, &g, json!({}));
    }
    let exported = export(&mut s);
    let partial = &exported["snapshot"]["partial"];
    assert_eq!(partial["budget"], json!({"nodes": 4}));
    assert_eq!(
        partial["evictions"],
        json!([{"ids": ["c"], "reason": "budget"}])
    );
    for text in [true, false] {
        let mut replica = EngineSession::default();
        let load = json!({"op": "load", "snapshot": exported["snapshot"]});
        let loaded = if text {
            serde_json::from_str(&replica.run(&load.to_string())).unwrap()
        } else {
            replica.run_value(&load)
        };
        assert_eq!(loaded["ok"], true, "{loaded}");
        assert_eq!(export(&mut replica), exported);
        // Both go on the same way: the restored budget evicts as the original's.
        let mut original = EngineSession::default();
        original.run_value(&load);
        let ra = expand(&mut original, &g, json!({}));
        let rb = expand(&mut replica, &g, json!({}));
        assert_eq!(ra, rb);
        assert_eq!(export(&mut original), export(&mut replica));
        assert_eq!(strings(&rb["evicted"]), ["d", "e"], "{rb}");
    }
    // A scope without a budget or an eviction exports as before.
    let (mut plain, _) = open(&g, &near(&["a"], 1), json!({}));
    expand(&mut plain, &g, json!({}));
    let p = export(&mut plain);
    for key in ["budget", "evictions"] {
        assert!(p["snapshot"]["partial"].get(key).is_none(), "{key}");
    }
    // A damaged budget or eviction record is refused before the session changes.
    for (key, bad) in [
        ("budget", json!({"nodes": 0})),
        ("budget", json!({"bytes": "many"})),
        ("budget", json!([1])),
        ("evictions", json!([{"ids": [1], "reason": "budget"}])),
        ("evictions", json!([{"ids": ["c"]}])),
        ("evictions", json!("c")),
    ] {
        let mut snapshot = exported["snapshot"].clone();
        snapshot["partial"][key] = bad.clone();
        for text in [true, false] {
            let mut replica = EngineSession::default();
            let before = export(&mut replica);
            let load = json!({"op": "load", "snapshot": snapshot});
            let r: Value = if text {
                serde_json::from_str(&replica.run(&load.to_string())).unwrap()
            } else {
                replica.run_value(&load)
            };
            assert_eq!(r["ok"], false, "{key} {bad}: {r}");
            assert!(
                r["error"].as_str().unwrap().contains("partial"),
                "{key} {bad}: {r}"
            );
            assert_eq!(export(&mut replica), before);
        }
    }
}

/// A host that manages the budget itself: the request's own errors, the stateless refusal, the session invariants.
#[test]
fn evict_scope_the_request_and_the_session_invariants() {
    let g = chain();
    let stateless = call(json!({"op": "evictScope", "keep": []}));
    assert_eq!(stateless["error"], "session");
    let mut full = EngineSession::default();
    full.run_value(&json!({"op": "import", "graph": g, "limit": 100}));
    let r = full.run_value(&json!({"op": "evictScope", "keep": []}));
    assert_eq!(r["ok"], false);
    assert!(
        r["error"].as_str().unwrap().contains("scope session"),
        "{r}"
    );

    let (mut s, _) = open(&g, &near(&["a"], 1), json!({}));
    expand(&mut s, &g, json!({"moreHops": 3}));
    let before = export(&mut s);
    for bad in [
        json!({}),
        json!({"keep": [], "drop": []}),
        json!({"drop": "c"}),
        json!({"keep": [1]}),
    ] {
        let r = evict(&mut s, bad.clone());
        assert_eq!(r["ok"], false, "{bad}: {r}");
        assert_eq!(r["error"], "scope", "{bad}: {r}");
        assert_eq!(export(&mut s), before);
    }
    let r = evict(&mut s, json!({"keep": [], "layout": "sideways"}));
    assert_eq!(r["ok"], false);
    assert_eq!(export(&mut s), before);
    let r = evict(&mut s, json!({"drop": ["c"], "storeRevision": 8}));
    assert_eq!(r["error"], "stale", "{r}");
    assert_eq!(export(&mut s), before);
    let r = evict(&mut s, json!({"drop": ["c"], "expectedRevision": 99999}));
    assert_eq!(r["ok"], false, "{r}");
    assert_eq!(export(&mut s), before);
    // Absent ids are reported, not guessed.
    let r = evict(&mut s, json!({"drop": ["zzz", "e"]}));
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(strings(&r["absent"]), ["zzz"]);
    assert_eq!(strings(&r["evicted"]), ["e"]);

    // A replica that follows `changesSince` is told to resync, the writes stay refused, the revision moves by one change.
    let head = s.run_value(&json!({"op": "changesSince", "sequence": 0}));
    let since = head["sequence"].as_u64().unwrap_or(0);
    let revision = s.run_value(&json!({"op": "export"}))["snapshot"]["revision"].clone();
    let r = evict(&mut s, json!({"drop": ["d"]}));
    assert_eq!(r["ok"], true, "{r}");
    let after = s.run_value(&json!({"op": "changesSince", "sequence": since}));
    assert_eq!(after["resync"], true, "{after}");
    let now = s.run_value(&json!({"op": "export"}))["snapshot"]["revision"].clone();
    assert_ne!(now, revision);
    for op in [
        json!({"op": "patch", "patch": {"nodes": [node("n1", None)]}}),
        json!({"op": "add", "nodeIds": ["c"]}),
        json!({"op": "queryWrite", "query": "CREATE (n:K)"}),
    ] {
        let r = s.run_value(&op);
        assert_eq!(r["ok"], false, "{op}: {r}");
    }
    // Reads still answer after the eviction (open ends are not enabled here; `the_open_ends_follow_an_eviction` covers them).
    let scene = s.run_value(&json!({"op": "scene"}));
    assert_eq!(scene["ok"], true, "{scene}");
    let counts: u64 = r["boundaryCounts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["count"].as_u64().unwrap())
        .sum();
    assert_eq!(counts as usize, r["boundary"].as_array().unwrap().len());
}

/// The text path and the value path of an eviction give the same answer and the same session.
#[test]
fn the_text_path_and_the_value_path_agree() {
    let g = chain();
    let go = |text: bool| {
        let (mut s, _) = open(&g, &near(&["a"], 1), json!({}));
        expand(&mut s, &g, json!({"moreHops": 3}));
        let r = json!({"op": "evictScope", "drop": ["c", "d"]});
        let answer: Value = if text {
            serde_json::from_str(&s.run(&r.to_string())).unwrap()
        } else {
            s.run_value(&r)
        };
        (answer, export(&mut s))
    };
    let (a, ea) = go(true);
    let (b, eb) = go(false);
    assert_eq!(a["ok"], true, "{a}");
    assert_eq!(a, b);
    assert_eq!(ea, eb);
}

/// Open ends in the scene follow the eviction: one per boundary entry.
#[test]
fn the_open_ends_follow_an_eviction() {
    let g = chain();
    let options = json!({"appearance": {"openEnds": "unresolved"}});
    let (mut s, _) = open(&g, &near(&["a"], 1), json!({"options": options}));
    expand(&mut s, &g, json!({"moreHops": 2}));
    let r = evict(&mut s, json!({"drop": ["c", "d"]}));
    assert_eq!(r["ok"], true, "{r}");
    let (mut direct, _) = open(&g, &near(&["a"], 1), json!({"options": options}));
    let (a, b) = (
        s.run_value(&json!({"op": "scene"})),
        direct.run_value(&json!({"op": "scene"})),
    );
    assert_eq!(a["openEnds"], b["openEnds"]);
}
