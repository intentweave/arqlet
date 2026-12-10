//! Provisional (#296, ADR 0034 addendum): the overview option `naming`. A community is named after its most connected member
//! (the default), after its most connected member that is not a hub (`hubs-excluded`), after the most common container of its
//! members in the source graph (`parent`), or after the most common value of a node property (`property:<key>`), the last two
//! with their share. Names only: the clusters and their places are the same under every rule.
use arqlet_runtime::dispatch;
use arqlet_runtime::overview::OverviewSession;
use serde_json::{json, Value};

/// A crate `Alpha` of three rings of 20 functions with chords, and the function `helper` (ring 0) linked to every function of
/// ring 0: the most connected member of its community by far. Every ring has one `gate` (its 8th function) with three edges to
/// the next ring: the most connected member of its ring that is not `helper`. Kinds: ring 0 has 15 `fn` and 5 `method`, ring 1
/// only `method`, ring 2 ten of each.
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
    json!({"nodes": nodes, "edges": edges})
}

fn request(options: Value) -> Value {
    let mut o = json!({"communities": 30});
    for (k, v) in options.as_object().unwrap() {
        o[k] = v.clone();
    }
    json!({"op": "overview", "graph": graph(), "options": o})
}

fn call(request: &Value) -> Value {
    let r: Value = serde_json::from_str(&dispatch(&request.to_string())).unwrap();
    assert_eq!(r["ok"], json!(true), "{r}");
    r["overview"].clone()
}

/// The labels of the communities the overview added, sorted.
fn names(o: &Value) -> Vec<String> {
    let mut out: Vec<String> = o["labels"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l.as_str().unwrap().to_string())
        .filter(|l| l.starts_with("≈ "))
        .collect();
    out.sort();
    out
}

/// The answer without its names of communities: what a naming rule must leave alone.
fn without_names(mut o: Value) -> Value {
    for l in o["labels"].as_array_mut().unwrap() {
        if l.as_str().unwrap().starts_with("≈ ") {
            *l = json!("");
        }
    }
    o
}

#[test]
fn the_default_names_a_community_after_its_most_connected_member() {
    let n = names(&call(&request(json!({}))));
    assert_eq!(n.len(), 3, "{n:?}");
    // Ring 0's community is named after `helper`, the hub.
    assert!(n.contains(&"≈ helper".to_string()), "{n:?}");
}

#[test]
fn an_answer_without_the_option_is_the_answer_with_it_null() {
    let plain = call(&request(json!({})));
    let nulled = call(&request(json!({"naming": null})));
    assert_eq!(plain.to_string(), nulled.to_string());
}

#[test]
fn hubs_excluded_names_a_community_after_a_member_that_is_not_a_hub() {
    let o = call(&request(json!({"naming": "hubs-excluded"})));
    let n = names(&o);
    assert!(!n.contains(&"≈ helper".to_string()), "{n:?}");
    assert_eq!(n.len(), 3, "{n:?}");
    // Only the names differ.
    let plain = call(&request(json!({})));
    assert_eq!(without_names(o), without_names(plain));
}

#[test]
fn hubs_excluded_takes_the_hubs_of_the_request_when_it_names_some() {
    // Named a hub, `helper` is out of the clustering and of the names, whichever rule names the rest.
    let hubs = json!({"nodes": ["r0n03"]});
    let o = call(&request(json!({"naming": "hubs-excluded", "hubs": hubs})));
    assert!(!names(&o).contains(&"≈ helper".to_string()));
}

#[test]
fn parent_names_a_community_after_the_most_common_source_container_with_its_share() {
    // The members of a community share their container here, so the share is whole.
    let o = call(&request(json!({"naming": "parent"})));
    assert_eq!(names(&o), vec!["≈ Alpha (100 %)"; 3]);
    let plain = call(&request(json!({})));
    assert_eq!(without_names(o), without_names(plain));
}

#[test]
fn property_names_a_community_after_the_most_common_value_with_its_share() {
    let o = call(&request(json!({"naming": "property:kind"})));
    // Ring 0: fn 15 of 20 (75 %), ring 1: method (100 %), ring 2: ten of each, a tie that goes to the smaller text.
    assert_eq!(
        names(&o),
        vec!["≈ fn (50 %)", "≈ fn (75 %)", "≈ method (100 %)"]
    );
    let o = call(&request(json!({"naming": "property:parentId"})));
    assert_eq!(names(&o), vec!["≈ Alpha (100 %)"; 3]);
    let o = call(&request(json!({"naming": "property:label"})));
    // Every label is its own value: a tie of one in twenty, which goes to the smallest text.
    assert!(
        names(&o).iter().all(|l| l.ends_with("(5 %)")),
        "{:?}",
        names(&o)
    );
}

#[test]
fn a_rule_that_is_not_one_is_refused() {
    for naming in [json!("loudest"), json!(3), json!("property:weight")] {
        let r: Value =
            serde_json::from_str(&dispatch(&request(json!({"naming": naming})).to_string()))
                .unwrap();
        assert_eq!(r["ok"], json!(false), "{r}");
        assert!(r["error"].as_str().unwrap().contains("naming"), "{r}");
    }
}

#[test]
fn the_rule_is_part_of_the_key_so_cached_results_never_mix_namings() {
    let mut session = OverviewSession::default();
    let first = session.run(&request(json!({})), 1);
    let again = |s: &mut OverviewSession, naming: Value| {
        let mut r = json!({"op": "overview", "options": {"communities": 30}});
        if !naming.is_null() {
            r["options"]["naming"] = naming;
        }
        s.run(&r, 1)
    };
    let by_default = again(&mut session, Value::Null);
    let by_parent = again(&mut session, json!("parent"));
    let by_hubs = again(&mut session, json!("hubs-excluded"));
    let by_default_again = again(&mut session, Value::Null);
    let by_parent_again = again(&mut session, json!("parent"));
    for a in [&first, &by_default, &by_parent, &by_hubs] {
        assert_eq!(a["ok"], json!(true), "{a}");
    }
    let n = |a: &Value| names(&a["overview"]);
    assert_eq!(n(&first), n(&by_default));
    assert_ne!(n(&by_default), n(&by_parent));
    assert_ne!(n(&by_default), n(&by_hubs));
    assert_ne!(n(&by_parent), n(&by_hubs));
    assert_eq!(n(&by_default), n(&by_default_again));
    assert_eq!(n(&by_parent), n(&by_parent_again));
    // The repeated request of an earlier naming is served from the cache, with its own names.
    let (_, hits, _) = session.result_cache_stats();
    assert!(hits >= 1, "hits {hits}");
}

#[test]
fn the_names_are_the_same_for_any_thread_count() {
    for naming in ["hubs-excluded", "parent", "property:kind"] {
        let mut want = None;
        for threads in [1, 2, 4, 8] {
            let mut r = request(json!({"naming": naming}));
            r["threads"] = json!(threads);
            let o = call(&r);
            let text = o.to_string();
            assert_eq!(
                want.get_or_insert(text.clone()),
                &text,
                "{naming} at {threads}"
            );
        }
    }
}
