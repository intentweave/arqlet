//! Provisional (#296, ADR 0034 section 17): the overview option `colorBy` and the purity of each cluster. The members of an
//! overview get a value of a second partition (kind, an ancestor at a depth, a membership dimension) as an index into a
//! sorted table; a cluster has the most common value of its members, and its purity is that value's share. Labels only: the
//! clusters and their places are the same under every source. The expected values are worked out by hand (see the ADR).
use arqlet_runtime::dispatch;
use arqlet_runtime::overview::OverviewSession;
use arqlet_runtime::shared_views::SharedViewStore;
use serde_json::{json, Value};

/// A crate `Alpha` of three rings of 20 functions with chords (the graph of `overview_naming.rs`): the clustering finds the
/// three rings as its communities. Kinds: ring 0 has 15 `fn` and 5 `method` (k % 4 == 0), ring 1 only `method`, ring 2 ten of
/// each. The dimension `team`: `blue` = r0n00..r0n09 and r2n00..r2n04; `green` = r0n00 (also blue, which is declared first),
/// r0n10..r0n19 and all of ring 1. Ring 2's other 15 nodes and `Alpha` are in no group.
fn graph() -> Value {
    let mut nodes = vec![json!({"id": "Alpha", "kind": "crate", "label": "Alpha"})];
    let mut edges = Vec::new();
    for r in 0..3 {
        for k in 0..20 {
            let kind = match r {
                0 if k % 4 == 0 => "method",
                0 => "fn",
                1 => "method",
                _ if k % 2 == 0 => "fn",
                _ => "method",
            };
            let id = format!("r{r}n{k:02}");
            let label = match (r, k) {
                (0, 3) => "helper".to_string(),
                (_, 7) => format!("gate{r}"),
                _ => format!("f{r}_{k}"),
            };
            nodes.push(json!({"id": id, "kind": kind, "label": label, "parentId": "Alpha"}));
            for (tag, step) in [("a", 1), ("b", 5)] {
                edges.push(
                    json!({"id": format!("{tag}{r}_{k}"), "kind": "calls", "source": id,
                    "target": format!("r{r}n{:02}", (k + step) % 20)}),
                );
            }
        }
        if r == 0 {
            for k in (0..20).filter(|&k| k != 3) {
                edges.push(
                    json!({"id": format!("h{k}"), "kind": "calls", "source": "r0n03",
                    "target": format!("r0n{k:02}")}),
                );
            }
        }
        for t in 0..3 {
            edges.push(
                json!({"id": format!("g{r}_{t}"), "kind": "calls", "source": format!("r{r}n07"),
                "target": format!("r{}n{:02}", (r + 1) % 3, 10 + t)}),
            );
        }
    }
    let ring = |r: usize, ks: std::ops::Range<usize>| -> Vec<String> {
        ks.map(|k| format!("r{r}n{k:02}")).collect()
    };
    let mut blue = ring(0, 0..10);
    blue.extend(ring(2, 0..5));
    let mut green = vec!["r0n00".to_string()];
    green.extend(ring(0, 10..20));
    green.extend(ring(1, 0..20));
    json!({"nodes": nodes, "edges": edges, "memberships": {"dimensions": [{"id": "team", "groups": [
        {"id": "blue", "members": blue}, {"id": "green", "members": green}]}]}})
}

fn request(options: Value) -> Value {
    let mut o = json!({"communities": 30});
    for (k, v) in options.as_object().unwrap() {
        o[k] = v.clone();
    }
    json!({"op": "overview", "graph": graph(), "options": o})
}

fn answer(request: &Value) -> Value {
    serde_json::from_str(&dispatch(&request.to_string())).unwrap()
}

fn call(request: &Value) -> Value {
    let r = answer(request);
    assert_eq!(r["ok"], json!(true), "{r}");
    r["overview"].clone()
}

fn ids(o: &Value) -> Vec<String> {
    o["ids"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i.as_str().unwrap().to_string())
        .collect()
}

/// The name of the value of node `i` under `colors`, `None` for no value (-1).
fn color_name(o: &Value, i: usize) -> Option<String> {
    let c = o["colors"]["color"][i].as_i64().unwrap();
    (c >= 0).then(|| {
        o["colors"]["values"][c as usize]
            .as_str()
            .unwrap()
            .to_string()
    })
}

fn value_of(o: &Value, id: &str) -> Option<String> {
    let at = ids(o)
        .iter()
        .position(|i| i == id)
        .unwrap_or_else(|| panic!("no node {id}"));
    color_name(o, at)
}

fn values(o: &Value) -> Vec<String> {
    o["colors"]["values"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect()
}

/// The cluster that holds ring `ring` (the parent of its first function: the clustering puts the members straight below it).
fn cluster_of_ring(o: &Value, ring: usize) -> usize {
    let leaf = ids(o)
        .iter()
        .position(|i| *i == format!("r{ring}n00"))
        .unwrap();
    o["parent"][leaf].as_i64().unwrap() as usize
}

fn share(o: &Value, ring: usize) -> f64 {
    o["purity"]["share"][cluster_of_ring(o, ring)]
        .as_f64()
        .unwrap()
}

fn shares(o: &Value) -> (f64, f64, f64) {
    (share(o, 0), share(o, 1), share(o, 2))
}

#[test]
fn an_answer_without_the_option_is_the_answer_with_it_null() {
    let plain = call(&request(json!({})));
    assert!(
        plain.get("colors").is_none() && plain.get("purity").is_none(),
        "{plain}"
    );
    let nulled = call(&request(json!({"colorBy": null})));
    assert_eq!(plain.to_string(), nulled.to_string());
}

#[test]
fn kind_gives_each_node_its_kind_and_each_cluster_its_most_common() {
    let o = call(&request(json!({"colorBy": "kind"})));
    assert_eq!(values(&o), ["crate", "fn", "method"]);
    assert_eq!(o["colors"]["source"], json!("kind"));
    assert_eq!(value_of(&o, "Alpha").as_deref(), Some("crate"));
    assert_eq!(value_of(&o, "r0n00").as_deref(), Some("method"));
    assert_eq!(value_of(&o, "r0n01").as_deref(), Some("fn"));
    assert_eq!(value_of(&o, "r1n05").as_deref(), Some("method"));
    // The clusters: fn (15 of 20), method (20 of 20), a tie of ten that goes to the smaller text, fn.
    let name = |ring| color_name(&o, cluster_of_ring(&o, ring));
    assert_eq!(name(0).as_deref(), Some("fn"));
    assert_eq!(name(1).as_deref(), Some("method"));
    assert_eq!(name(2).as_deref(), Some("fn"));
    assert_eq!(shares(&o), (0.75, 1.0, 0.5));
    // The purity is -1 for the 61 nodes that are no cluster.
    let all = o["purity"]["share"].as_array().unwrap();
    assert_eq!(all.len(), 64);
    assert_eq!(all.iter().filter(|s| s.as_f64() == Some(-1.)).count(), 61);
}

#[test]
fn depth_gives_the_ancestor_at_that_depth() {
    let o = call(&request(json!({"colorBy": "depth:0"})));
    assert_eq!(values(&o), ["Alpha"]);
    assert!(
        o["colors"]["color"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c == &json!(0)),
        "{o}"
    );
    assert_eq!(shares(&o), (1.0, 1.0, 1.0));
    let o = call(&request(json!({"colorBy": "depth:1"})));
    let want: Vec<String> = (0..3)
        .flat_map(|r| (0..20).map(move |k| format!("r{r}n{k:02}")))
        .collect();
    assert_eq!(values(&o), want);
    // Above depth 1 there is no value: `Alpha` has none.
    assert_eq!(value_of(&o, "Alpha"), None);
    assert_eq!(value_of(&o, "r1n07").as_deref(), Some("r1n07"));
    // One of twenty each; the tie goes to the smallest id.
    assert_eq!(shares(&o), (0.05, 0.05, 0.05));
    assert_eq!(
        color_name(&o, cluster_of_ring(&o, 1)).as_deref(),
        Some("r1n00")
    );
}

#[test]
fn a_dimension_gives_the_first_declared_group_and_leaves_unlisted_nodes_without() {
    let o = call(&request(json!({"colorBy": "dimension:team"})));
    assert_eq!(values(&o), ["blue", "green"]);
    assert_eq!(value_of(&o, "Alpha"), None);
    // Listed by both groups: blue is declared first.
    assert_eq!(value_of(&o, "r0n00").as_deref(), Some("blue"));
    assert_eq!(value_of(&o, "r0n10").as_deref(), Some("green"));
    assert_eq!(value_of(&o, "r2n04").as_deref(), Some("blue"));
    assert_eq!(value_of(&o, "r2n05"), None);
    // Ring 0: ten each (a tie, blue); ring 1: green; ring 2: five blue among twenty members, the unlisted count in the total.
    let name = |ring| color_name(&o, cluster_of_ring(&o, ring));
    assert_eq!(name(0).as_deref(), Some("blue"));
    assert_eq!(name(1).as_deref(), Some("green"));
    assert_eq!(name(2).as_deref(), Some("blue"));
    assert_eq!(shares(&o), (0.5, 1.0, 0.25));
}

#[test]
fn colors_change_labels_only() {
    let plain = call(&request(json!({})));
    for by in ["kind", "depth:1", "dimension:team"] {
        let mut o = call(&request(json!({"colorBy": by})));
        o.as_object_mut().unwrap().remove("colors");
        o.as_object_mut().unwrap().remove("purity");
        assert_eq!(o, plain, "{by}");
    }
}

#[test]
fn purity_follows_the_naming_rule_when_it_is_asked_for_and_there_is_no_colorby() {
    let o = call(&request(json!({"naming": "parent", "purity": true})));
    assert!(o.get("colors").is_none(), "{o}");
    assert_eq!(o["purity"]["source"], json!("naming:parent"));
    assert_eq!(shares(&o), (1.0, 1.0, 1.0));
    let o = call(&request(json!({"naming": "property:kind", "purity": true})));
    assert_eq!(o["purity"]["source"], json!("naming:property:kind"));
    assert_eq!(shares(&o), (0.75, 1.0, 0.5));
    // A rule that is no partition has none to ask for.
    for options in [
        json!({"naming": "hubs-excluded", "purity": true}),
        json!({"purity": true}),
        json!({"purity": 1}),
    ] {
        let r = answer(&request(options.clone()));
        assert_eq!(r["ok"], json!(false), "{options}: {r}");
        assert!(r["error"].as_str().unwrap().contains("purity"), "{r}");
    }
    // `colorBy` wins over the rule.
    let o = call(&request(
        json!({"naming": "property:kind", "colorBy": "dimension:team"}),
    ));
    assert_eq!(o["purity"]["source"], json!("dimension:team"));
    assert_eq!(shares(&o), (0.5, 1.0, 0.25));
}

#[test]
fn a_cut_answer_holds_the_colors_and_purity_of_the_uncut_one() {
    for by in ["kind", "dimension:team"] {
        let full = call(&request(json!({"colorBy": by})));
        let mut r = request(json!({"colorBy": by}));
        r["nodeBudget"] = json!(10);
        let cut = call(&r);
        let (full_ids, cut_ids) = (ids(&full), ids(&cut));
        // The table of the cut answer is the values its nodes use, in byte order.
        let mut used: Vec<String> = (0..cut_ids.len())
            .filter_map(|i| color_name(&cut, i))
            .collect();
        used.sort();
        used.dedup();
        assert_eq!(values(&cut), used, "{by}: the table of the shown nodes");
        assert!(cut_ids.len() < full_ids.len(), "{by}: a cut");
        assert!(
            !cut["cut"]["collapsed"].as_array().unwrap().is_empty(),
            "{by}: a collapsed node"
        );
        assert_eq!(
            cut["colors"]["color"].as_array().unwrap().len(),
            cut_ids.len()
        );
        assert_eq!(
            cut["purity"]["share"].as_array().unwrap().len(),
            cut_ids.len()
        );
        for (i, id) in cut_ids.iter().enumerate() {
            let at = full_ids.iter().position(|f| f == id).unwrap();
            assert_eq!(color_name(&cut, i), color_name(&full, at), "{by}: {id}");
            assert_eq!(
                cut["purity"]["share"][i], full["purity"]["share"][at],
                "{by}: {id}"
            );
        }
        // A cluster is among the shown nodes, with its purity as in the uncut answer.
        assert!(
            (0..cut_ids.len()).any(|i| cut["purity"]["share"][i].as_f64().unwrap() >= 0.),
            "{by}: a cluster is shown"
        );
    }
}

#[test]
fn a_request_with_colorby_is_answered_whole_even_with_positions_only() {
    let mut session = OverviewSession::default();
    let first = session.run(&request(json!({"colorBy": "kind"})), 1);
    assert_eq!(first["ok"], json!(true), "{first}");
    let again = |s: &mut OverviewSession, options: Value| {
        let mut r =
            json!({"op": "overview", "options": options, "start": {}, "positionsOnly": true});
        r["options"]["communities"] = json!(30);
        s.run(&r, 1)
    };
    let with = again(&mut session, json!({"colorBy": "kind"}));
    assert_eq!(with["ok"], json!(true), "{with}");
    assert_eq!(
        with["overview"]["colors"]["source"],
        json!("kind"),
        "{with}"
    );
    assert!(with["overview"].get("positionsOnly").is_none());
    // Without `colorBy` the same request is positions only (the control).
    let without = again(&mut session, json!({}));
    assert_eq!(without["ok"], json!(true), "{without}");
    assert_eq!(
        without["overview"]["positionsOnly"],
        json!(true),
        "{without}"
    );
}

#[test]
fn the_source_is_part_of_the_cache_key() {
    let mut session = OverviewSession::default();
    let ask = |s: &mut OverviewSession, with_graph: bool, by: &str| {
        let mut r = json!({"op": "overview", "options": {"communities": 30, "colorBy": by}});
        if with_graph {
            r["graph"] = graph();
        }
        s.run(&r, 1)
    };
    let a = ask(&mut session, true, "kind");
    let b = ask(&mut session, false, "dimension:team");
    let c = ask(&mut session, false, "kind");
    assert_eq!(a["ok"], json!(true), "{a}");
    assert_eq!(b["ok"], json!(true), "{b}");
    assert_ne!(a["overview"]["colors"], b["overview"]["colors"]);
    assert_eq!(a["overview"]["colors"], c["overview"]["colors"]);
    assert_eq!(a["overview"]["purity"], c["overview"]["purity"]);
    let (_, hits, _) = session.result_cache_stats();
    assert!(hits >= 1, "hits {hits}");
}

#[test]
fn a_source_that_is_not_one_is_refused() {
    for by in [
        json!("dimension:zone"),
        json!("size"),
        json!("depth:x"),
        json!("depth:-1"),
        json!("dimension:"),
        json!(3),
    ] {
        let r = answer(&request(json!({"colorBy": by})));
        assert_eq!(r["ok"], json!(false), "{by}: {r}");
        assert!(
            r["error"].as_str().unwrap().contains("colorBy"),
            "{by}: {r}"
        );
    }
}

#[test]
fn a_lens_view_reads_the_option_of_its_lens() {
    // A lens that puts the functions of each ring in a group: the groups are no source nodes and have no value.
    let groups: serde_json::Map<String, Value> = (0..3)
        .flat_map(|r| (0..20).map(move |k| (format!("r{r}n{k:02}"), json!([format!("ring{r}")]))))
        .collect();
    let lenses =
        json!({"rings": {"groups": groups, "options": {"communities": 0, "colorBy": "kind"}}});
    let store = SharedViewStore::default();
    let parse = |text: String| -> Value { serde_json::from_str(&text).unwrap() };
    let opened = parse(store.open_source(&json!({"graph": graph(), "lenses": lenses}).to_string()));
    assert_eq!(opened["ok"], json!(true), "{opened}");
    let view = parse(store.open_view(
        opened["source"].as_u64().unwrap(),
        &json!({"lens": "rings"}).to_string(),
    ));
    assert_eq!(view["ok"], json!(true), "{view}");
    let got = parse(store.view_run(
        view["view"].as_u64().unwrap(),
        &json!({"op": "overview"}).to_string(),
    ));
    assert_eq!(got["ok"], json!(true), "{got}");
    let mut session = OverviewSession::default();
    let want = session.run(
        &json!({"op": "overview", "graph": graph(), "lens": "rings", "lenses": lenses}),
        1,
    );
    assert_eq!(want["ok"], json!(true), "{want}");
    let (o, w) = (&got["overview"], &want["overview"]);
    assert_eq!(o["colors"], w["colors"]);
    assert_eq!(o["purity"], w["purity"]);
    assert_eq!(values(o), ["crate", "fn", "method"]);
    assert_eq!(value_of(o, "r1n05").as_deref(), Some("method"));
    let budgeted = parse(store.view_run(
        view["view"].as_u64().unwrap(),
        &json!({"op": "overview", "nodeBudget": 100}).to_string(),
    ));
    assert_eq!(budgeted["ok"], json!(true), "{budgeted}");
    assert_eq!(
        value_of(&budgeted["overview"], "r1n05").as_deref(),
        Some("method")
    );
    let none_cut = (0..ids(&budgeted["overview"]).len())
        .filter(|&i| color_name(&budgeted["overview"], i).is_none())
        .count();
    assert_eq!(none_cut, 3, "the groups have none in a cut answer too");
    // The three groups the lens added have no value, and no cluster is there to have a purity.
    let n = ids(o).len();
    let none = (0..n).filter(|&i| color_name(o, i).is_none()).count();
    assert_eq!(none, 3, "{o}");
    assert!(o["purity"]["share"]
        .as_array()
        .unwrap()
        .iter()
        .all(|s| s.as_f64() == Some(-1.)));
}

#[test]
fn the_colors_are_the_same_for_any_thread_count() {
    for by in ["kind", "depth:1", "dimension:team"] {
        let mut want = None;
        for threads in [1, 2, 4, 8] {
            let mut r = request(json!({"colorBy": by}));
            r["threads"] = json!(threads);
            let text = call(&r).to_string();
            assert_eq!(want.get_or_insert(text.clone()), &text, "{by} at {threads}");
        }
    }
}

#[test]
fn a_request_with_only_a_naming_rule_has_no_purity() {
    // As before this option existed: the naming rules change names only.
    for naming in ["parent", "property:kind", "hubs-excluded"] {
        let o = call(&request(json!({"naming": naming})));
        assert!(
            o.get("purity").is_none() && o.get("colors").is_none(),
            "{naming}: {o}"
        );
        let off = call(&request(json!({"naming": naming, "purity": false})));
        assert_eq!(o.to_string(), off.to_string(), "{naming}");
    }
}

#[test]
fn positions_only_with_the_purity_opt_in_is_answered_whole() {
    let mut session = OverviewSession::default();
    let first = session.run(&request(json!({"naming": "parent", "purity": true})), 1);
    assert_eq!(first["ok"], json!(true), "{first}");
    let again = |s: &mut OverviewSession, options: Value| {
        let mut r =
            json!({"op": "overview", "options": options, "start": {}, "positionsOnly": true});
        r["options"]["communities"] = json!(30);
        r["options"]["naming"] = json!("parent");
        s.run(&r, 1)
    };
    let with = again(&mut session, json!({"purity": true}));
    assert_eq!(
        with["overview"]["purity"]["source"],
        json!("naming:parent"),
        "{with}"
    );
    let without = again(&mut session, json!({}));
    assert_eq!(
        without["overview"]["positionsOnly"],
        json!(true),
        "{without}"
    );
}

/// The ring graph with every kind emptied.
fn graph_without_kinds() -> Value {
    let mut g = graph();
    for n in g["nodes"].as_array_mut().unwrap() {
        n["kind"] = json!("");
    }
    g
}

#[test]
fn an_empty_kind_is_no_value_and_a_cluster_without_values_has_share_zero() {
    let mut r = request(json!({"colorBy": "kind"}));
    r["graph"] = graph_without_kinds();
    let o = call(&r);
    assert_eq!(values(&o), Vec::<String>::new());
    assert!(o["colors"]["color"]
        .as_array()
        .unwrap()
        .iter()
        .all(|c| c == &json!(-1)));
    // Twenty members, none with a value: a share of 0, and the colour is -1.
    assert_eq!(shares(&o), (0.0, 0.0, 0.0));
}

#[test]
fn depth_beyond_a_nodes_depth_is_no_value_and_a_cycle_of_parents_ends() {
    let o = call(&request(json!({"colorBy": "depth:5"})));
    assert_eq!(values(&o), Vec::<String>::new());
    assert!(o["colors"]["color"]
        .as_array()
        .unwrap()
        .iter()
        .all(|c| c == &json!(-1)));
    // Two nodes that are each other's parent: the walk up ends, whatever the answer is.
    let g = json!({"nodes": [
        {"id": "a", "kind": "fn", "parentId": "b"}, {"id": "b", "kind": "fn", "parentId": "a"},
        {"id": "c", "kind": "fn"}], "edges": []});
    let r = answer(&json!({"op": "overview", "graph": g, "options": {"colorBy": "depth:0"}}));
    let again = answer(&json!({"op": "overview", "graph": g, "options": {"colorBy": "depth:0"}}));
    assert_eq!(r, again, "{r}");
}

#[test]
fn an_empty_graph_has_empty_colors() {
    let r = answer(
        &json!({"op": "overview", "graph": {"nodes": [], "edges": []},
        "options": {"colorBy": "kind"}}),
    );
    assert_eq!(r["ok"], json!(true), "{r}");
    assert_eq!(r["overview"]["colors"]["values"], json!([]));
    assert_eq!(r["overview"]["colors"]["color"], json!([]));
}

#[test]
fn malformed_and_overflowing_depths_are_refused() {
    for by in [
        "depth:+1",
        "depth:1.0",
        "depth: 1",
        "depth:99999999999999999999",
        "depth:",
        "depth:1 ",
    ] {
        let r = answer(&request(json!({"colorBy": by})));
        assert_eq!(r["ok"], json!(false), "{by}: {r}");
        assert!(
            r["error"].as_str().unwrap().contains("colorBy"),
            "{by}: {r}"
        );
    }
}

const KINDS: [&str; 5] = ["a", "b", "c", "d", "e"];

#[test]
fn a_cut_answer_has_the_table_of_its_shown_nodes_and_none_for_what_has_no_value() {
    // Five roots and a budget of three: three of them shown and `cut:rest` that gathers the others.
    let nodes: Vec<Value> = (0..5)
        .map(|i| json!({"id": format!("n{i}"), "kind": KINDS[i], "label": format!("n{i}")}))
        .collect();
    let r = answer(
        &json!({"op": "overview", "graph": {"nodes": nodes, "edges": []},
        "options": {"communities": 0, "colorBy": "kind"}, "nodeBudget": 3}),
    );
    assert_eq!(r["ok"], json!(true), "{r}");
    let o = &r["overview"];
    let at = ids(o)
        .iter()
        .position(|i| i == "cut:rest")
        .expect("cut:rest");
    assert_eq!(o["colors"]["color"][at], json!(-1));
    assert_eq!(o["purity"]["share"][at], json!(-1.0));
    // The table holds the kinds of the shown roots only, in byte order; every index is in it.
    let table = values(o);
    assert!(
        table.len() < 5 && table.windows(2).all(|w| w[0] < w[1]),
        "{table:?}"
    );
    for (i, id) in ids(o).iter().enumerate() {
        if id != "cut:rest" {
            assert_eq!(
                color_name(o, i).as_deref(),
                Some(KINDS[id[1..].parse::<usize>().unwrap()]),
                "{id}"
            );
        }
    }
}

#[test]
fn a_node_in_no_group_has_none_in_a_cut_answer_too() {
    let mut r = request(json!({"colorBy": "dimension:team"}));
    r["nodeBudget"] = json!(64);
    let o = call(&r);
    assert_eq!(ids(&o).len(), 64);
    assert_eq!(value_of(&o, "r2n05"), None);
    assert_eq!(value_of(&o, "Alpha"), None);
    assert_eq!(value_of(&o, "r2n04").as_deref(), Some("blue"));
}
