//! ADR 0055 L3 (provisional, #726): several layered lens views side by side in one session, over overlapping `subgraph`s. The session
//! holds the union of their members, each once, with a count of the views that need it. Requests and answers through
//! `EngineSession::run` (the operation `lens` with `view`, `close`, and `memory`); the expected members, counts and edges come from a
//! brute-force evaluation on the whole graph in this file (subtree, then hops over the edges), not from the engine's code.
use arqlet_runtime::dispatch;
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

fn graph() -> Value {
    let mut nodes = vec![];
    let mut edges = vec![];
    for a in 1..=3 {
        let area = format!("a{a}");
        nodes.push(json!({"id": area, "kind": "area", "label": area}));
        for t in 0..2 {
            nodes.push(json!({"id": format!("{area}.t{t}"), "kind": "team", "label": format!("Team {area}.t{t}"), "parentId": area}));
        }
        for p in 0..6 {
            nodes.push(json!({"id": format!("{area}.p{p}"), "kind": "person", "label": format!("{area}.p{p}"), "parentId": area}));
            edges.push(json!({"id": format!("{area}.m{p}"), "kind": "memberOf", "source": format!("{area}.p{p}"), "target": format!("{area}.t{}", p % 2)}));
            let next = (p + 1) % 6;
            edges.push(json!({"id": format!("{area}.k{p}"), "kind": "knows", "source": format!("{area}.p{p}"), "target": format!("{area}.p{next}")}));
        }
        // A parallel edge and a self-loop.
        edges.push(json!({"id": format!("{area}.kk"), "kind": "knows", "source": format!("{area}.p0"), "target": format!("{area}.p1")}));
        edges.push(json!({"id": format!("{area}.loop"), "kind": "knows", "source": format!("{area}.p0"), "target": format!("{area}.p0")}));
    }
    // Persons of one area who are members of a team of the next area.
    edges.push(json!({"id": "x12", "kind": "memberOf", "source": "a1.p5", "target": "a2.t0"}));
    edges.push(json!({"id": "x23", "kind": "memberOf", "source": "a2.p5", "target": "a3.t0"}));
    json!({"nodes": nodes, "edges": edges})
}

fn lens(root: &str, hops: u64) -> Value {
    json!({"grouping": [{"by": {"relation": "memberOf", "container": "target"}}],
        "render": {"strategy": "layered", "as": "containers"},
        "subgraph": {"seeds": {"subtree": root}, "expand": {"hops": hops}}})
}

fn run(s: &mut EngineSession, r: Value) -> Value {
    serde_json::from_str(&s.run(&r.to_string())).unwrap()
}

fn session() -> EngineSession {
    let mut s = EngineSession::new();
    let a = run(
        &mut s,
        json!({"op": "import", "graph": graph(), "limit": 100, "layout": "defer"}),
    );
    assert_eq!(a["ok"], true, "{a}");
    s
}

fn open(s: &mut EngineSession, view: &str, lens: Value) -> Value {
    let a = run(s, json!({"op": "lens", "view": view, "lens": lens}));
    assert_eq!(a["ok"], true, "{view}: {a}");
    a
}

/// The members of `subgraph {subtree root, hops}`, from the graph in the request: the root and what lies below it by `parentId`,
/// then `hops` levels over the edges in both directions.
fn members(root: &str, hops: u64) -> BTreeSet<String> {
    let g = graph();
    let g = &g;
    let parent: BTreeMap<String, Option<String>> = g["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| {
            (
                n["id"].as_str().unwrap().to_string(),
                n["parentId"].as_str().map(String::from),
            )
        })
        .collect();
    let below = |start: &str| {
        let mut id = start.to_string();
        loop {
            if id == root {
                return true;
            }
            match &parent[&id] {
                Some(p) => id = p.clone(),
                None => return false,
            }
        }
    };
    let mut set: BTreeSet<String> = parent.keys().filter(|id| below(id)).cloned().collect();
    for _ in 0..hops {
        let mut found = BTreeSet::new();
        for e in g["edges"].as_array().unwrap() {
            let (s, t) = (e["source"].as_str().unwrap(), e["target"].as_str().unwrap());
            for (from, to) in [(s, t), (t, s)] {
                if set.contains(from) && !set.contains(to) {
                    found.insert(to.to_string());
                }
            }
        }
        set.extend(found);
    }
    set
}

fn scene_ids(a: &Value) -> BTreeSet<String> {
    a["scene"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["id"].as_str().unwrap().to_string())
        // The group of a member without a team, and the references of a member in two teams (ADR 0049 section 15).
        .filter(|id| !id.starts_with("none:") && !id.starts_with("ref:"))
        .collect()
}

/// The edges among `members` that the lens draws (the grouping relation `memberOf` is the groups, not an edge), with their ends.
fn drawn_edges(members: &BTreeSet<String>) -> Vec<(String, String)> {
    graph()["edges"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["kind"] != "memberOf")
        .filter(|e| {
            members.contains(e["source"].as_str().unwrap())
                && members.contains(e["target"].as_str().unwrap())
        })
        .map(|e| {
            (
                e["source"].as_str().unwrap().to_string(),
                e["target"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

fn union(s: &mut EngineSession) -> Value {
    let m = run(s, json!({"op": "memory"}));
    assert_eq!(m["ok"], true, "{m}");
    m["lensUnion"].clone()
}

fn set_of(items: &[&BTreeSet<String>]) -> BTreeSet<String> {
    items.iter().flat_map(|s| s.iter().cloned()).collect()
}

#[test]
fn the_oracle_itself_overlaps_as_intended() {
    // A reaches a2.t0 over x12, B reaches a1.p5 and a3.t0: two members shared.
    let (a, b) = (members("a1", 1), members("a2", 1));
    let shared: Vec<&String> = a.intersection(&b).collect();
    assert_eq!(shared, ["a1.p5", "a2.t0"]);
    assert!(members("a3", 0).is_disjoint(&a));
}

#[test]
fn each_view_has_its_members_groups_and_routes_and_equals_the_same_lens_alone() {
    let mut s = session();
    let a = open(&mut s, "A", lens("a1", 1));
    let b = open(&mut s, "B", lens("a2", 1));
    assert_eq!(a["view"], "A");
    for (answer, root, definition) in [(&a, "a1", lens("a1", 1)), (&b, "a2", lens("a2", 1))] {
        let want = members(root, 1);
        assert_eq!(scene_ids(answer), want, "members of {root}");
        // A group that is a node: one container carrying the node's label, never also a leaf.
        for node in answer["scene"]["nodes"].as_array().unwrap() {
            let id = node["id"].as_str().unwrap();
            if id.ends_with(".t0") || id.ends_with(".t1") {
                assert_eq!(node["container"], true, "{id}");
                assert_eq!(node["label"], format!("Team {id}"), "{id}");
            }
        }
        // Routes: complete, in the direction of the edges, as many as the edges among the members (a lifted route counts them).
        let drawn = drawn_edges(&want);
        let mut counted = 0u64;
        for r in answer["scene"]["routes"].as_array().unwrap() {
            counted += r["weight"].as_u64().unwrap_or(1) + r["backWeight"].as_u64().unwrap_or(0);
        }
        assert_eq!(counted as usize, drawn.len(), "routes of {root}");
        // The same lens alone: a fresh session with that view only, and the stateless operation.
        let mut alone = session();
        let one = open(&mut alone, "only", definition.clone());
        assert_eq!(answer["scene"], one["scene"], "scene of {root} alone");
        let stateless: Value = serde_json::from_str(&dispatch(
            &json!({"op": "lens", "graph": graph(), "lens": definition}).to_string(),
        ))
        .unwrap();
        assert_eq!(answer["scene"], stateless["scene"], "stateless {root}");
    }
}

#[test]
fn the_union_names_members_counts_and_bytes_each_shared_member_once() {
    let mut s = session();
    open(&mut s, "A", lens("a1", 1));
    open(&mut s, "B", lens("a2", 1));
    open(&mut s, "C", lens("a3", 0));
    let (a, b, c) = (members("a1", 1), members("a2", 1), members("a3", 0));
    let u = union(&mut s);
    let all = set_of(&[&a, &b, &c]);
    assert_eq!(u["views"], 3);
    assert_eq!(u["members"], all.len());
    assert_eq!(u["memberRefs"], a.len() + b.len() + c.len());
    let count = |m: &str| [&a, &b, &c].iter().filter(|s| s.contains(m)).count();
    let mut hist: BTreeMap<usize, usize> = BTreeMap::new();
    for m in &all {
        *hist.entry(count(m)).or_default() += 1;
    }
    let want: Value = hist
        .iter()
        .map(|(k, v)| (k.to_string(), json!(v)))
        .collect::<serde_json::Map<_, _>>()
        .into();
    assert_eq!(u["counts"], want);
    assert_eq!(u["shared"], hist.get(&2).copied().unwrap_or(0));
    let per: BTreeMap<String, u64> = u["perView"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| {
            (
                p["view"].as_str().unwrap().to_string(),
                p["members"].as_u64().unwrap(),
            )
        })
        .collect();
    assert_eq!(per["A"], a.len() as u64);
    assert_eq!(per["B"], b.len() as u64);
    assert_eq!(per["C"], c.len() as u64);
    // Held once, the union is smaller than the views apart by exactly what the overlap duplicates.
    assert!(u["bytes"].as_u64() < u["bytesApart"].as_u64(), "{u}");
    let sum: u64 = u["perView"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["bytes"].as_u64().unwrap())
        .sum();
    assert_eq!(u["bytesApart"].as_u64().unwrap(), sum);
}

#[test]
fn disjoint_views_share_nothing_and_identical_views_count_twice() {
    let mut s = session();
    open(&mut s, "A", lens("a1", 0));
    open(&mut s, "C", lens("a3", 0));
    let u = union(&mut s);
    assert_eq!(u["shared"], 0);
    assert_eq!(u["bytes"], u["bytesApart"], "{u}");
    // Two views of one lens count twice (ADR 0055 6.2): closing one releases nothing.
    let mut s = session();
    open(&mut s, "A", lens("a1", 1));
    open(&mut s, "A2", lens("a1", 1));
    let n = members("a1", 1).len();
    let u = union(&mut s);
    assert_eq!(u["members"], n);
    assert_eq!(u["shared"], n);
    assert_eq!(u["counts"], json!({"2": n}));
    assert_eq!(
        u["bytesApart"].as_u64().unwrap(),
        2 * u["bytes"].as_u64().unwrap()
    );
    let closed = run(&mut s, json!({"op": "lens", "close": "A"}));
    assert_eq!(closed["ok"], true, "{closed}");
    assert_eq!(closed["released"], 0);
    assert_eq!(closed["kept"], n);
}

#[test]
fn closing_a_view_releases_only_the_members_no_other_view_needs() {
    let mut s = session();
    open(&mut s, "A", lens("a1", 1));
    open(&mut s, "B", lens("a2", 1));
    let (a, b) = (members("a1", 1), members("a2", 1));
    let closed = run(&mut s, json!({"op": "lens", "close": "A"}));
    assert_eq!(closed["ok"], true, "{closed}");
    assert_eq!(closed["closed"], "A");
    assert_eq!(closed["released"], a.difference(&b).count());
    assert_eq!(closed["kept"], b.len());
    assert_eq!(closed["union"]["members"], b.len());
    // B is untouched and equals the lens alone; A is gone.
    let after = run(
        &mut s,
        json!({"op": "lens", "view": "B", "lens": lens("a2", 1)}),
    );
    assert_eq!(
        after["lensVersion"], 1,
        "the same lens again is the same view"
    );
    assert_eq!(scene_ids(&after), b);
    let again = run(&mut s, json!({"op": "lens", "close": "A"}));
    assert_eq!(again["ok"], false);
    assert!(again["error"].as_str().unwrap().contains("A"), "{again}");
}

#[test]
fn redefining_a_view_adds_before_it_releases_and_carries_shared_members_by_id() {
    let mut s = session();
    open(&mut s, "A", lens("a1", 1));
    let first = open(&mut s, "B", lens("a2", 0));
    let (old, new) = (members("a2", 0), members("a2", 2));
    assert!(old.is_subset(&new));
    // The scope grows: every old member stays in the union and keeps its box; the new ones are added.
    let b = run(
        &mut s,
        json!({"op": "lens", "view": "B", "lens": lens("a2", 2), "start": {"carry": true}}),
    );
    assert_eq!(b["ok"], true, "{b}");
    assert_eq!(b["lensVersion"], 2);
    assert_eq!(scene_ids(&b), new);
    let carried = |key: &str| -> BTreeSet<String> {
        b[key]
            .as_array()
            .map(|l| {
                l.iter()
                    .map(|x| {
                        x.as_str()
                            .map_or_else(|| x["id"].as_str().unwrap().to_string(), String::from)
                    })
                    .collect()
            })
            .unwrap_or_default()
    };
    let (kept, moved, added) = (carried("kept"), carried("moved"), carried("added"));
    let before = scene_ids(&first);
    // Every box of the earlier drawing is kept or moved (never lost), none is both; the boxes of the new members are added.
    assert!(
        before
            .iter()
            .all(|id| kept.contains(id) || moved.contains(id)),
        "{b}"
    );
    assert!(kept.is_disjoint(&moved));
    for id in new.difference(&old) {
        assert!(added.contains(id), "{id} is added: {b}");
    }
    let a = members("a1", 1);
    let u = union(&mut s);
    assert_eq!(u["members"], a.union(&new).count());
    // The scope shrinks again: what B alone needed is released, what A needs stays.
    open(&mut s, "B", lens("a2", 0));
    let u = union(&mut s);
    assert_eq!(u["members"], a.union(&old).count());
}

#[test]
fn a_view_over_the_byte_cap_is_refused_naming_the_cap_and_no_view_is_closed() {
    let mut s = session();
    let first = open(&mut s, "A", lens("a1", 1));
    let held = run(&mut s, json!({"op": "sessionLimit"}))["bytes"]
        .as_u64()
        .unwrap();
    let set = run(&mut s, json!({"op": "sessionLimit", "maxBytes": held + 1}));
    assert_eq!(set["ok"], true, "{set}");
    let refused = run(
        &mut s,
        json!({"op": "lens", "view": "B", "lens": lens("a2", 1)}),
    );
    assert_eq!(refused["ok"], false, "{refused}");
    assert_eq!(refused["error"], "tooLarge");
    assert!(refused["message"].as_str().unwrap().contains("maxBytes"));
    // Nothing was closed or changed: A answers as before, B was not opened.
    let a = run(
        &mut s,
        json!({"op": "lens", "view": "A", "lens": lens("a1", 1)}),
    );
    assert_eq!(a["scene"], first["scene"]);
    assert_eq!(union(&mut s)["views"], 1);
}

#[test]
fn what_the_adr_refuses_is_refused_by_name() {
    let mut s = session();
    let e = run(
        &mut s,
        json!({"op": "lens", "view": "", "lens": lens("a1", 0)}),
    );
    assert_eq!(e["ok"], false);
    assert!(e["error"].as_str().unwrap().contains("view"), "{e}");
    // A set operation in the subgraph is a later step of ADR 0050.
    let mut definition = lens("a1", 0);
    definition["subgraph"] = json!({"union": [], "seeds": {"subtree": "a1"}});
    let e = run(
        &mut s,
        json!({"op": "lens", "view": "X", "lens": definition}),
    );
    assert_eq!(e["ok"], false);
    assert!(e["error"].as_str().unwrap().contains("union"), "{e}");
    // A refused request opened no view.
    assert!(run(&mut s, json!({"op": "memory"}))["lensUnion"].is_null());
    let e = run(&mut s, json!({"op": "lens", "close": "nothing"}));
    assert_eq!(e["ok"], false);
    assert!(e["error"].as_str().unwrap().contains("nothing"));
    // A toggle names the view it works on, and a stale version of that view is refused naming both.
    open(&mut s, "A", lens("a1", 1));
    let e = run(
        &mut s,
        json!({"op": "lens", "view": "A", "toggle": "a1.t0", "lensVersion": 9}),
    );
    assert_eq!(e["ok"], false);
    assert!(e["error"].as_str().unwrap().contains('9'), "{e}");
    let shut = run(
        &mut s,
        json!({"op": "lens", "view": "A", "toggle": "a1.t0", "lensVersion": 1}),
    );
    assert_eq!(shut["ok"], true, "{shut}");
    assert_eq!(shut["view"], "A");
}

#[test]
fn after_a_patch_the_views_are_behind_and_the_counts_use_their_recorded_members() {
    let mut s = session();
    open(&mut s, "A", lens("a1", 1));
    // B has no subgraph: it holds the whole graph as drawn, recorded at draw time.
    let whole = json!({"grouping": [{"by": "kind"}], "render": {"strategy": "layered", "as": "containers"}});
    open(&mut s, "W", whole);
    let a = members("a1", 1);
    let all: BTreeSet<String> = graph()["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["id"].as_str().unwrap().to_string())
        .collect();
    let revision =
        run(&mut s, json!({"op": "memory"}))["lensUnion"]["perView"][0]["sourceRevision"].clone();
    // The source adds a node and removes one of A's members (and its edges).
    let p = run(
        &mut s,
        json!({"op": "patch", "patch": {"nodes": [{"id": "new1", "kind": "person", "label": "new1"}],
            "removeEdges": ["a1.m3", "a1.k2", "a1.k3"], "removeNodes": ["a1.p3"]}}),
    );
    assert_eq!(p["ok"], true, "{p}");
    let u = union(&mut s);
    for view in u["perView"].as_array().unwrap() {
        assert_eq!(view["behind"], true, "{u}");
        assert_eq!(view["sourceRevision"], revision, "{u}");
    }
    // The views hold what they drew: the union is that, with the removed node still in it and the new one not.
    let want: BTreeSet<String> = a.union(&all).cloned().collect();
    assert_eq!(u["members"], want.len(), "{u}");
    let closed = run(&mut s, json!({"op": "lens", "close": "W"}));
    assert_eq!(closed["ok"], true, "{closed}");
    assert_eq!(closed["kept"], a.len());
    assert_eq!(closed["kept"], closed["union"]["members"]);
    assert_eq!(closed["released"], all.difference(&a).count());
}

#[test]
fn a_toggle_of_an_unknown_view_and_a_close_with_other_keys_are_refused_by_name() {
    let mut s = session();
    let e = run(
        &mut s,
        json!({"op": "lens", "view": "Nope", "toggle": "a1.t0"}),
    );
    assert_eq!(e["ok"], false);
    assert!(e["error"].as_str().unwrap().contains("Nope"), "{e}");
    open(&mut s, "A", lens("a1", 0));
    for extra in [json!({"view": "A"}), json!({"lens": lens("a1", 0)})] {
        let mut r = json!({"op": "lens", "close": "A"});
        for (k, v) in extra.as_object().unwrap() {
            r[k] = v.clone();
        }
        let e = run(&mut s, r);
        assert_eq!(e["ok"], false, "{e}");
        assert!(e["error"].as_str().unwrap().contains("close"), "{e}");
    }
    assert_eq!(union(&mut s)["views"], 1, "a refused close closed nothing");
}

#[test]
fn a_request_without_view_answers_as_before() {
    let mut s = session();
    let a = run(&mut s, json!({"op": "lens", "lens": lens("a1", 1)}));
    assert_eq!(a["ok"], true, "{a}");
    assert!(a.get("view").is_none());
    // The unnamed view is one of the views of the union, named null.
    let u = union(&mut s);
    assert_eq!(u["perView"][0]["view"], Value::Null);
    let mut plain = session();
    assert!(run(&mut plain, json!({"op": "memory"}))
        .get("lensUnion")
        .is_none());
}

/// A graph for the measurement: two blocks of `m` members each (chains inside), and `overlap` percent of the members of block `ba`
/// are linked from members of block `bb`, so that the view of `bb` with one hop holds them too.
fn measured_graph(m: usize, overlap: usize) -> Value {
    let mut nodes = vec![];
    let mut edges = vec![];
    for block in ["ba", "bb"] {
        nodes.push(json!({"id": block, "kind": "block", "label": block}));
        for i in 0..m {
            let kind = ["person", "tool", "doc"][i % 3];
            nodes.push(json!({"id": format!("{block}{i}"), "kind": kind, "label": format!("{block} {i}"), "parentId": block}));
            if i > 0 {
                edges.push(json!({"id": format!("{block}e{i}"), "kind": "links", "source": format!("{block}{}", i - 1), "target": format!("{block}{i}")}));
            }
        }
    }
    for i in 0..m * overlap / 100 {
        edges.push(json!({"id": format!("x{i}"), "kind": "links", "source": format!("bb{i}"), "target": format!("ba{i}")}));
    }
    json!({"nodes": nodes, "edges": edges})
}

fn measured_lens(root: &str, strategy: &str) -> Value {
    json!({"grouping": [{"by": "kind"}], "render": {"strategy": strategy, "as": "containers"},
        "subgraph": {"seeds": {"subtree": root}, "expand": {"hops": 1}}})
}

fn measured_session(m: usize, overlap: usize) -> EngineSession {
    let mut s = EngineSession::new();
    let a = run(
        &mut s,
        json!({"op": "import", "graph": measured_graph(m, overlap), "limit": 100, "layout": "defer", "scene": false}),
    );
    assert_eq!(a["ok"], true, "{a}");
    s
}

/// The memory measurement of ADR 0055 L3 (`benchmarks/results/lens-union-scope-*.md`): `LENS_UNION_SIZES=2000,20000
/// cargo test --profile fast -p arqlet-runtime --test all lens_union::measure -- --ignored --nocapture`. One table row per case:
/// the model bytes of the members held once and apart, and the estimated heap of the views' drawings in a session with both views
/// against two sessions with one.
#[test]
#[ignore = "a measurement, not a check"]
fn measure_the_union_against_two_single_lens_sessions() {
    let sizes: Vec<usize> = std::env::var("LENS_UNION_SIZES")
        .unwrap_or_else(|_| "2000,20000".into())
        .split(',')
        .map(|s| s.parse().unwrap())
        .collect();
    let strategy = std::env::var("LENS_UNION_STRATEGY").unwrap_or_else(|_| "layered".into());
    let memory = |s: &mut EngineSession| run(s, json!({"op": "memory"}));
    println!("| m per block | overlap % | members A | members B | shared | union bytes | apart bytes | drawings both | drawings A alone + B alone | session total (both) | session totals (two sessions) |");
    for m in sizes {
        for overlap in [0usize, 50, 100] {
            let mut both = measured_session(m, overlap);
            open(&mut both, "A", measured_lens("ba", &strategy));
            open(&mut both, "B", measured_lens("bb", &strategy));
            let u = union(&mut both);
            let after = memory(&mut both);
            let (mut a, mut b) = (measured_session(m, overlap), measured_session(m, overlap));
            open(&mut a, "A", measured_lens("ba", &strategy));
            open(&mut b, "B", measured_lens("bb", &strategy));
            let (ma, mb) = (memory(&mut a), memory(&mut b));
            if std::env::var("LENS_UNION_PARTS").is_ok() {
                println!(
                    "both {}\na {}\nb {}",
                    after["parts"], ma["parts"], mb["parts"]
                );
            }
            let per = u["perView"].as_array().unwrap();
            println!(
                "| {m} | {overlap} | {} | {} | {} | {} | {} | {} | {} | {} | {} |",
                per[0]["members"],
                per[1]["members"],
                u["shared"],
                u["bytes"],
                u["bytesApart"],
                after["parts"]["lensViews"],
                ma["parts"]["lensViews"].as_u64().unwrap()
                    + mb["parts"]["lensViews"].as_u64().unwrap(),
                after["total"],
                ma["total"].as_u64().unwrap() + mb["total"].as_u64().unwrap(),
            );
        }
    }
}
