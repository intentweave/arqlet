//! Provisional (#530, ADR 0034 section 13): the containment mode of an overview lens (`options.containment`): the hierarchy is the
//! canonical containment, and communities divide only a container with more children than `containment.split` (none for
//! `true`) and a graph without any containment.
use arqlet_runtime::overview::OverviewSession;
use arqlet_runtime::shared_views::SharedViewStore;
use serde_json::{json, Value};

/// The answer without the version (its epoch differs between sessions).
fn norm(mut answer: Value) -> Value {
    answer["overview"]["version"] = Value::Null;
    answer
}

fn run(request: Value) -> Value {
    let mut session = OverviewSession::default();
    let answer = session.run(&request, 1);
    assert_eq!(answer["ok"], json!(true), "{answer}");
    norm(answer)
}

fn node(id: &str, parent: Option<&str>) -> Value {
    json!({"id": id, "kind": "fn", "label": id, "parentId": parent})
}

/// Two cliques of `k` nodes joined by one edge, as the children of `parent`.
fn cliques(
    prefix: &str,
    parent: Option<&str>,
    k: usize,
    nodes: &mut Vec<Value>,
    edges: &mut Vec<Value>,
) {
    for half in 0..2 {
        for i in 0..k {
            nodes.push(node(&format!("{prefix}{half}-{i}"), parent));
            for j in 0..i {
                edges.push(json!({"id": format!("{prefix}{half}-{i}-{j}"), "kind": "call",
                    "source": format!("{prefix}{half}-{i}"), "target": format!("{prefix}{half}-{j}")}));
            }
        }
    }
    edges.push(json!({"id": format!("{prefix}bridge"), "kind": "call",
        "source": format!("{prefix}0-0"), "target": format!("{prefix}1-0")}));
}

/// Three folders of three modules of five functions, calls inside.
fn tree() -> Value {
    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    for t in 0..3 {
        nodes.push(node(&format!("t{t}"), None));
        for m in 0..3 {
            nodes.push(node(&format!("t{t}m{m}"), Some(&format!("t{t}"))));
            for l in 0..5 {
                nodes.push(node(&format!("t{t}m{m}n{l}"), Some(&format!("t{t}m{m}"))));
                edges.push(json!({"id": format!("e{t}{m}{l}"), "kind": "call",
                    "source": format!("t{t}m{m}n{l}"), "target": format!("t{t}m{m}n{}", (l + 1) % 5)}));
            }
        }
    }
    json!({"nodes": nodes, "edges": edges})
}

fn flat() -> Value {
    let (mut nodes, mut edges) = (Vec::new(), Vec::new());
    cliques("f", None, 12, &mut nodes, &mut edges);
    json!({"nodes": nodes, "edges": edges})
}

/// One oversized container (`big`, 48 children in two cliques) beside a small one (`small`, 6 children).
fn mixed() -> Value {
    let (mut nodes, mut edges) = (Vec::new(), Vec::new());
    nodes.push(node("big", None));
    nodes.push(node("small", None));
    cliques("b", Some("big"), 24, &mut nodes, &mut edges);
    for i in 0..6 {
        nodes.push(node(&format!("s{i}"), Some("small")));
        if i > 0 {
            edges.push(json!({"id": format!("se{i}"), "kind": "call", "source": format!("s{i}"), "target": format!("s{}", i - 1)}));
        }
    }
    json!({"nodes": nodes, "edges": edges})
}

fn ids(answer: &Value) -> Vec<String> {
    answer["overview"]["ids"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i.as_str().unwrap().to_string())
        .collect()
}

/// (id, parent id) of every node of the answer.
fn parents(answer: &Value) -> Vec<(String, Option<String>)> {
    let ids = ids(answer);
    answer["overview"]["parent"]
        .as_array()
        .unwrap()
        .iter()
        .zip(&ids)
        .map(|(p, id)| {
            (
                id.clone(),
                p.as_i64()
                    .filter(|p| *p >= 0)
                    .map(|p| ids[p as usize].clone()),
            )
        })
        .collect()
}

fn communities(answer: &Value) -> Vec<String> {
    ids(answer)
        .into_iter()
        .filter(|id| id.starts_with("community:"))
        .collect()
}

#[test]
fn a_pure_containment_tree_is_its_containment() {
    let plain = run(json!({"op": "overview", "graph": tree(), "options": {"communities": 0}}));
    // Whatever `communities` says, a containment lens divides nothing without a node budget ...
    for k in [0, 2, 4] {
        let got = run(json!({"op": "overview", "graph": tree(),
            "options": {"containment": true, "communities": k}}));
        assert_eq!(got, plain, "communities {k}");
        assert!(communities(&got).is_empty());
    }
    // ... and nothing with a split that every container fits.
    let cut = run(json!({"op": "overview", "graph": tree(), "nodeBudget": 100,
        "options": {"containment": {"split": 100}, "communities": 2}}));
    let cut_plain = run(json!({"op": "overview", "graph": tree(), "nodeBudget": 100,
        "options": {"communities": 0}}));
    assert_eq!(cut["overview"]["ids"], cut_plain["overview"]["ids"]);
    assert_eq!(parents(&cut), parents(&cut_plain));
}

#[test]
fn a_flat_graph_is_divided_as_today() {
    let want = run(json!({"op": "overview", "graph": flat(), "options": {"communities": 8}}));
    assert!(!communities(&want).is_empty(), "the graph has communities");
    let got = run(
        json!({"op": "overview", "graph": flat(), "options": {"containment": true, "communities": 8}}),
    );
    assert_eq!(got, want);
    // With a budget too: the flat graph has no containment to follow, whatever the budget says.
    let want = run(
        json!({"op": "overview", "graph": flat(), "nodeBudget": 500, "options": {"communities": 8}}),
    );
    let got = run(json!({"op": "overview", "graph": flat(), "nodeBudget": 500,
        "options": {"containment": true, "communities": 8}}));
    assert_eq!(got, want);
}

#[test]
fn communities_appear_only_in_the_oversized_container() {
    // `big` has 48 children, `small` 6: a split of 40 is exceeded by `big` alone.
    let a = run(json!({"op": "overview", "graph": mixed(), "nodeBudget": 40,
        "expand": ["big", "small"], "options": {"containment": {"split": 40}}}));
    let found = parents(&a);
    let under = |p: &str| -> Vec<&String> {
        found
            .iter()
            .filter(|(_, parent)| parent.as_deref() == Some(p))
            .map(|(id, _)| id)
            .collect()
    };
    // `small` keeps its six functions as children.
    assert_eq!(under("small").len(), 6, "{found:?}");
    assert!(under("small").iter().all(|id| id.starts_with('s')));
    // `big` holds communities, and the functions below them.
    let big = under("big");
    assert!(
        !big.is_empty() && big.iter().all(|id| id.starts_with("community:big")),
        "{big:?}"
    );
    // The communities are named for their container and none of them is anywhere else.
    assert!(communities(&a)
        .iter()
        .all(|id| id.starts_with("community:big")));
    // The tree above the communities is the containment.
    assert!(
        found.contains(&("big".to_string(), None)) && found.contains(&("small".to_string(), None))
    );
    // A split that `big` fits divides nothing, and so does `true` (no split) or an empty object.
    for options in [
        json!({"containment": {"split": 60}}),
        json!({"containment": true}),
        json!({"containment": {}}),
    ] {
        let b = run(
            json!({"op": "overview", "graph": mixed(), "nodeBudget": 40, "expand": ["big", "small"],
            "options": options}),
        );
        assert!(communities(&b).is_empty(), "{options}");
    }
}

#[test]
fn a_change_of_the_node_budget_does_not_change_the_division() {
    let divided = |budget: u64| {
        let a = run(
            json!({"op": "overview", "graph": mixed(), "nodeBudget": budget,
            "expand": ["big", "small"], "options": {"containment": {"split": 40}}}),
        );
        communities(&a)
    };
    // Whatever the budget, `big` (48 children) is divided and `small` (6) is not: a budget no longer says where.
    let base = divided(500);
    assert!(!base.is_empty());
    for budget in [60, 100, 200] {
        assert_eq!(divided(budget), base, "budget {budget}");
    }
    // One session keeps one hierarchy for every budget (the hierarchy key holds the split, not the budget).
    let mut session = OverviewSession::default();
    let mut first = json!({"op": "overview", "graph": mixed(), "nodeBudget": 100, "expand": ["big"],
        "options": {"containment": {"split": 40}}});
    assert_eq!(session.run(&first, 1)["ok"], json!(true));
    first.as_object_mut().unwrap().remove("graph");
    first["nodeBudget"] = json!(200);
    assert_eq!(session.run(&first, 1)["ok"], json!(true));
    // One base, and no second hierarchy for the other budget.
    let stats = session.derived().index_stats();
    assert_eq!((stats.0, stats.1), (1, 1), "{stats:?}");
}

#[test]
fn the_option_is_validated() {
    for bad in [
        json!({"split": 0}),
        json!({"split": "a"}),
        json!({"split": 1.5}),
        json!({"other": 1}),
        json!(3),
    ] {
        let a = OverviewSession::default().run(
            &json!({"op": "overview", "graph": tree(), "options": {"containment": bad}}),
            1,
        );
        assert_eq!(a["ok"], json!(false), "{bad}: {a}");
    }
}

#[test]
fn the_answer_is_the_same_for_any_thread_count() {
    for (graph, budget) in [(mixed(), 40), (flat(), 0), (tree(), 20)] {
        let mut r = json!({"op": "overview", "graph": graph, "options": {"containment": {"split": 20}, "communities": 8}});
        if budget > 0 {
            r["nodeBudget"] = json!(budget);
        }
        let one = norm(OverviewSession::default().run(&r, 1));
        for threads in [2, 4, 8] {
            assert_eq!(
                norm(OverviewSession::default().run(&r, threads)),
                one,
                "{threads} threads"
            );
        }
    }
}

#[test]
fn the_index_keeps_a_containment_lens_apart_from_a_plain_one() {
    let mut session = OverviewSession::default();
    fn ask(session: &mut OverviewSession, options: Value) -> Value {
        let mut r =
            json!({"op": "overview", "nodeBudget": 40, "expand": ["big"], "options": options});
        if session.derived().index_stats().0 == 0 {
            r["graph"] = mixed();
        }
        let a = session.run(&r, 1);
        assert_eq!(a["ok"], json!(true), "{a}");
        a
    }
    // A plain lens is the communities mode: `containment: false` (an absent option is the default containment lens since 2026-12-12).
    let plain = ask(&mut session, json!({"containment": false}));
    let plain_ids = ids(&plain);
    let contained = ask(
        &mut session,
        json!({"containment": {"split": 40}, "communities": 10}),
    );
    // Two lenses of one graph: two bases, and each answer is its own.
    assert_eq!(session.derived().index_stats().0, 2);
    assert_ne!(ids(&contained), plain_ids);
    // Asked again, each is served from its own entry and answers as before.
    let hits = session.derived().index_stats().2;
    assert_eq!(
        ids(&ask(&mut session, json!({"containment": false}))),
        plain_ids
    );
    assert_eq!(
        ids(&ask(
            &mut session,
            json!({"containment": {"split": 40}, "communities": 10})
        )),
        ids(&contained)
    );
    assert!(session.derived().index_stats().2 > hits);
    // A cleared index gives the same answers (nothing stale is served).
    session.derived().clear_index();
    session.drop_results();
    assert_eq!(
        ids(&ask(
            &mut session,
            json!({"containment": {"split": 40}, "communities": 10})
        )),
        ids(&contained)
    );
}

#[test]
fn focus_carry_and_expand_work_on_a_containment_lens() {
    let options = json!({"containment": {"split": 40}});
    let mut session = OverviewSession::default();
    let first = session.run(
        &json!({"op": "overview", "graph": mixed(), "nodeBudget": 40, "options": options}),
        1,
    );
    assert_eq!(first["ok"], json!(true), "{first}");
    let carried = session.run(
        &json!({"op": "overview", "nodeBudget": 40, "options": options, "start": {"carry": true},
            "expand": ["big"]}),
        1,
    );
    assert_eq!(carried["ok"], json!(true), "{carried}");
    assert!(
        ids(&carried)
            .iter()
            .any(|id| id.starts_with("community:big")),
        "{:?}",
        ids(&carried)
    );
    let focus = ids(&carried).remove(0);
    let focused = session.run(
        &json!({"op": "overview", "nodeBudget": 40, "options": options, "start": {"carry": true},
            "expand": ["big"], "focus": focus}),
        1,
    );
    assert_eq!(focused["ok"], json!(true), "{focused}");
}

#[test]
fn cycles_self_loops_and_parallel_edges_across_containers() {
    let extra = |graph: &mut Value, pairs: &[(&str, &str, &str)]| {
        for (id, s, t) in pairs {
            graph["edges"]
                .as_array_mut()
                .unwrap()
                .push(json!({"id": id, "kind": "call", "source": s, "target": t}));
        }
    };
    let cross = [
        ("self", "t0m0n0", "t0m0n0"),
        ("par1", "t0m0n0", "t1m0n0"),
        ("par2", "t0m0n0", "t1m0n0"),
        ("back", "t1m0n0", "t0m0n0"),
        ("far", "t1m0n0", "t2m1n3"),
        ("close", "t2m1n3", "t0m0n0"),
    ];
    let mut graph = tree();
    extra(&mut graph, &cross);
    let plain = run(json!({"op": "overview", "graph": graph, "options": {"communities": 0}}));
    let got = run(json!({"op": "overview", "graph": graph, "options": {"containment": true}}));
    assert_eq!(got, plain);
    // In an oversized container the same edges are answered (aggregated inside communities, so fewer, never none).
    let mut mixed = mixed();
    extra(
        &mut mixed,
        &[
            ("l", "b0-1", "b0-1"),
            ("p1", "s1", "b0-1"),
            ("p2", "s1", "b0-1"),
            ("q", "b0-1", "s1"),
        ],
    );
    let split = run(json!({"op": "overview", "graph": mixed, "nodeBudget": 40,
        "expand": ["big", "small"], "options": {"containment": {"split": 40}}}));
    assert!(!communities(&split).is_empty());
    assert!(split["overview"]["stats"]["edges"].as_u64().unwrap() > 0);
}

#[test]
fn a_lens_set_with_derived_data_round_trips() {
    let store = SharedViewStore::default();
    let opened: Value = serde_json::from_str(
        &store.open_source(
            &json!({"graph": mixed(), "lenses": {"contained": {"options": {"containment": {"split": 40}}},
            "plain": {"options": {"communities": 120, "containment": false}}}})
            .to_string(),
        ),
    )
    .unwrap();
    assert_eq!(opened["ok"], json!(true), "{opened}");
    let source = opened["source"].as_u64().unwrap();
    let view = |s: &SharedViewStore, source: u64, lens: &str| {
        serde_json::from_str::<Value>(&s.open_view(source, &json!({"lens": lens}).to_string()))
            .unwrap()["view"]
            .as_u64()
            .unwrap()
    };
    let ask = |s: &SharedViewStore, v: u64| {
        let a: Value = serde_json::from_str(&s.view_run(
            v,
            &json!({"op": "overview", "nodeBudget": 40, "expand": ["big"]}).to_string(),
        ))
        .unwrap();
        assert_eq!(a["ok"], json!(true), "{a}");
        let mut o = a["overview"].clone();
        o["version"] = Value::Null;
        o
    };
    let (contained, plain) = (
        view(&store, source, "contained"),
        view(&store, source, "plain"),
    );
    let (want_contained, want_plain) = (ask(&store, contained), ask(&store, plain));
    assert_ne!(want_contained["ids"], want_plain["ids"]);
    let exported: Value = serde_json::from_str(&store.source_run(
        source,
        r#"{"op":"exportLenses","full":true,"derived":true}"#,
    ))
    .unwrap();
    assert_eq!(exported["ok"], json!(true), "{exported}");
    assert_eq!(exported["derivedExport"]["bases"], json!(2), "{exported}");
    let other = SharedViewStore::default();
    let opened: Value = serde_json::from_str(
        &other.open_source(&json!({"lensSet": exported["snapshot"]}).to_string()),
    )
    .unwrap();
    assert_eq!(opened["ok"], json!(true), "{opened}");
    assert_eq!(
        opened["derived"]["taken"]["bases"],
        json!(2),
        "taken: {opened}"
    );
    assert!(opened["derived"].get("discarded").is_none(), "{opened}");
    let sid = opened["source"].as_u64().unwrap();
    assert_eq!(ask(&other, view(&other, sid, "contained")), want_contained);
    assert_eq!(ask(&other, view(&other, sid, "plain")), want_plain);
    // The key of a containment lens without its mark is not a valid entry: the set opens, the derived data is discarded.
    let mut tampered = exported["snapshot"].clone();
    let bases = tampered["derived"]["index"]["bases"]
        .as_array_mut()
        .unwrap();
    assert!(bases
        .iter()
        .any(|b| b["key"].as_str().unwrap().contains("containment")));
    for b in bases.iter_mut() {
        let key = b["key"]
            .as_str()
            .unwrap()
            .replace(",\"containment\":true", "");
        b["key"] = json!(key);
    }
    let opened: Value =
        serde_json::from_str(&other.open_source(&json!({"lensSet": tampered}).to_string()))
            .unwrap();
    assert_eq!(opened["ok"], json!(true), "{opened}");
    assert!(opened["derived"].get("discarded").is_some(), "{opened}");
    // Crafted `split` values in the hierarchy keys (`index.fresh`): the set opens, the derived data is discarded with a reason, no panic.
    let fresh = exported["snapshot"]["derived"]["index"]["fresh"]
        .as_array()
        .expect("fresh hierarchies");
    assert!(
        fresh
            .iter()
            .any(|f| f["key"].as_str().unwrap().contains("\"split\"")),
        "a containment hierarchy key: {exported}"
    );
    for (what, crafted) in [
        ("split 0", json!(0)),
        ("split as a string", json!("40")),
        ("split above u32::MAX", json!(u64::from(u32::MAX) + 1)),
        ("containment false", json!(false)),
    ] {
        let mut crafted_set = exported["snapshot"].clone();
        for f in crafted_set["derived"]["index"]["fresh"]
            .as_array_mut()
            .unwrap()
        {
            let mut key: Value = serde_json::from_str(f["key"].as_str().unwrap()).unwrap();
            if key.get("containment").is_none() {
                continue;
            }
            if what == "containment false" {
                key["containment"] = crafted.clone();
            } else {
                key["split"] = crafted.clone();
            }
            f["key"] = json!(key.to_string());
        }
        let opened: Value =
            serde_json::from_str(&other.open_source(&json!({"lensSet": crafted_set}).to_string()))
                .unwrap();
        assert_eq!(opened["ok"], json!(true), "{what}: {opened}");
        assert!(
            opened["derived"].get("discarded").is_some(),
            "{what}: {opened}"
        );
    }
}

#[test]
fn a_request_without_the_option_opens_on_the_containment_lens_with_split_120() {
    // The default decided on 2026-12-12 (#530): absent is `{split: 120}`, and `false` is the communities mode.
    let (mut nodes, mut edges) = (Vec::new(), Vec::new());
    nodes.push(node("wide", None));
    // 130 children of one container, in two cliques of 65: above the split of 120.
    cliques("w", Some("wide"), 65, &mut nodes, &mut edges);
    let wide = json!({"nodes": nodes, "edges": edges});
    let default = run(json!({"op": "overview", "graph": wide}));
    assert!(
        !communities(&default).is_empty(),
        "130 children are above 120"
    );
    let split =
        run(json!({"op": "overview", "graph": wide, "options": {"containment": {"split": 120}}}));
    assert_eq!(default, split);
    let old = run(json!({"op": "overview", "graph": wide, "options": {"containment": false}}));
    assert_eq!(default, old);
    // A split of the container's size divides nothing, and so does `true`.
    let none =
        run(json!({"op": "overview", "graph": wide, "options": {"containment": {"split": 130}}}));
    assert!(communities(&none).is_empty());
    assert_eq!(
        none,
        run(json!({"op": "overview", "graph": wide, "options": {"containment": true}}))
    );
}

#[test]
fn the_default_divides_at_the_requests_communities_and_false_is_the_old_mode() {
    let g = mixed();
    // `big` has 48 children: under 120 nothing is divided, with `communities: 40` it is, as the old default did.
    let default = run(json!({"op": "overview", "graph": g}));
    assert!(communities(&default).is_empty());
    let at_40 = run(json!({"op": "overview", "graph": g, "options": {"communities": 40}}));
    assert!(!communities(&at_40).is_empty());
    assert_eq!(
        at_40,
        run(
            json!({"op": "overview", "graph": g, "options": {"communities": 40, "containment": false}})
        )
    );
    assert_eq!(
        at_40,
        run(json!({"op": "overview", "graph": g, "options": {"containment": {"split": 40}}}))
    );
    // `communities: 0` divides nothing, as before.
    let never = run(json!({"op": "overview", "graph": g, "options": {"communities": 0}}));
    assert!(communities(&never).is_empty());
}
