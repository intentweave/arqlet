//! Provisional (#907): an overview started from the previous revision with `start.settle: "changed"` settles only the
//! containers that gained, lost or moved nodes and their ancestors. Over several revisions the root radius stays near a
//! fresh layout's, unchanged containers keep their places exactly, nothing overlaps, and the work follows the change.
use arqlet_runtime::dispatch;
use serde_json::{json, Value};
use std::collections::BTreeMap;

pub const GROUPS: usize = 8;
pub const FILES: usize = 8;
pub const LEAVES: usize = 14;
pub const REVISIONS: usize = 5;

fn base() -> (Vec<Value>, Vec<Value>) {
    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    for g in 0..GROUPS {
        nodes.push(json!({"id": format!("g{g}"), "kind": "dir", "label": format!("g{g}")}));
        for f in 0..FILES {
            let file = format!("g{g}/f{f}");
            nodes.push(
                json!({"id": file, "kind": "file", "label": file, "parentId": format!("g{g}")}),
            );
            for l in 0..LEAVES {
                nodes.push(json!({"id": format!("{file}/n{l}"), "kind": "fn", "label": "n", "parentId": file}));
                edges.push(json!({"id": format!("{file}/r{l}"), "kind": "call", "source": format!("{file}/n{l}"),
                    "target": format!("{file}/n{}", (l + 1) % LEAVES)}));
            }
            if f > 0 {
                edges.push(json!({"id": format!("{file}/up"), "kind": "call", "source": format!("{file}/n0"),
                    "target": format!("g{g}/f{}/n1", f - 1)}));
            }
        }
        edges.push(
            json!({"id": format!("g{g}/x"), "kind": "call", "source": format!("g{g}/f0/n2"),
            "target": format!("g{}/f1/n3", (g + 1) % GROUPS)}),
        );
    }
    (nodes, edges)
}

/// The graph at revision `r` (0 = the base): each revision removes three leaves, moves two to another file, relabels two
/// and adds two (about 1 % of the leaves), on top of the earlier ones.
pub fn revision(r: usize) -> Value {
    let (mut nodes, mut edges) = base();
    for k in 1..=r {
        let at = |a: usize, b: usize| {
            format!(
                "g{}/f{}/n{}",
                (k * a) % GROUPS,
                (k * b + a) % FILES,
                4 + (k * a + b) % (LEAVES - 5)
            )
        };
        for i in 0..3 {
            let id = at(3 + i, 5 + i);
            nodes.retain(|n| n["id"] != json!(id));
            edges.retain(|e| e["source"] != json!(id) && e["target"] != json!(id));
        }
        for i in 0..2 {
            let id = at(2 + i, 7 + i);
            let to = format!("g{}/f{}", (k + i + 3) % GROUPS, (k * 3 + i) % FILES);
            if let Some(n) = nodes.iter_mut().find(|n| n["id"] == json!(id)) {
                n["parentId"] = json!(to);
            }
        }
        for i in 0..2 {
            let id = at(5 + i, 2 + i);
            if let Some(n) = nodes.iter_mut().find(|n| n["id"] == json!(id)) {
                n["label"] = json!(format!("renamed{k}"));
            }
        }
        for i in 0..2 {
            let file = format!("g{}/f{}", (k + 2 * i) % GROUPS, (k + 3 * i + 1) % FILES);
            let id = format!("{file}/added{k}x{i}");
            nodes.push(json!({"id": id, "kind": "fn", "label": "new", "parentId": file}));
            edges.push(json!({"id": format!("{id}/e"), "kind": "call", "source": id, "target": format!("{file}/n1")}));
        }
    }
    json!({"nodes": nodes, "edges": edges})
}

pub fn run(graph: &Value, start: Option<Value>) -> Value {
    let mut request = json!({"op": "overview", "graph": graph, "threads": 1, "workBudget": 1_000_000_000u64,
        "options": {"canonicalOrder": true}});
    if let Some(start) = start {
        request["start"] = start;
    }
    let response: Value = serde_json::from_str(&dispatch(&request.to_string())).unwrap();
    assert_eq!(response["ok"], true, "{response}");
    response["overview"].clone()
}

pub fn places(o: &Value) -> Value {
    let mut map = serde_json::Map::new();
    for (i, id) in o["ids"].as_array().unwrap().iter().enumerate() {
        let mut p = json!({"x": o["x"][i], "y": o["y"][i], "r": o["r"][i]});
        if let Some(q) = o["parent"][i].as_i64().filter(|q| *q >= 0) {
            p["parent"] = o["ids"][q as usize].clone();
        }
        map.insert(id.as_str().unwrap().to_string(), p);
    }
    Value::Object(map)
}

pub fn used(o: &Value) -> u64 {
    o["work"]["used"].as_u64().unwrap()
}

pub struct Step {
    pub root: f64,
    pub work: u64,
    pub overlaps: u64,
    pub o: Value,
}

/// The five revisions, each started from the answer for the one before in `mode` (extra keys of `start`).
pub fn chain(mode: Option<Value>) -> Vec<Step> {
    let mut steps = Vec::new();
    let mut o = run(&revision(0), None);
    for r in 1..=REVISIONS {
        let graph = revision(r);
        o = match &mode {
            Some(m) => {
                let mut s = json!({"nodes": places(&o)});
                for (k, v) in m.as_object().unwrap() {
                    s[k] = v.clone();
                }
                run(&graph, Some(s))
            }
            None => run(&graph, None),
        };
        steps.push(Step {
            root: o["rootRadius"].as_f64().unwrap(),
            work: used(&o),
            overlaps: o["stats"]["overlaps"].as_u64().unwrap(),
            o: o.clone(),
        });
    }
    steps
}

pub fn by_id(o: &Value) -> BTreeMap<String, (f64, f64, f64, Option<String>)> {
    o["ids"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
        .map(|(i, id)| {
            let q = o["parent"][i]
                .as_i64()
                .filter(|q| *q >= 0)
                .map(|q| o["ids"][q as usize].as_str().unwrap().to_string());
            (
                id.as_str().unwrap().to_string(),
                (
                    o["x"][i].as_f64().unwrap(),
                    o["y"][i].as_f64().unwrap(),
                    o["r"][i].as_f64().unwrap(),
                    q,
                ),
            )
        })
        .collect()
}

fn children(graph: &Value) -> BTreeMap<String, Vec<String>> {
    let mut map: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for n in graph["nodes"].as_array().unwrap() {
        let id = n["id"].as_str().unwrap().to_string();
        map.entry(id.clone()).or_default();
        if let Some(p) = n["parentId"].as_str() {
            map.entry(p.to_string()).or_default().push(id);
        }
    }
    map.values_mut().for_each(|c| c.sort());
    map
}

/// The containers that gained, lost or moved children from revision `r - 1` to `r`, and their ancestors.
fn changed_containers(r: usize) -> std::collections::BTreeSet<String> {
    let (before, after) = (revision(r - 1), revision(r));
    let (old, new) = (children(&before), children(&after));
    let parent: BTreeMap<String, String> = after["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|n| {
            Some((
                n["id"].as_str()?.to_string(),
                n["parentId"].as_str()?.to_string(),
            ))
        })
        .collect();
    let mut changed = std::collections::BTreeSet::new();
    for (id, kids) in &new {
        if old.get(id) != Some(kids) && !kids.is_empty() {
            let mut at = Some(id.clone());
            while let Some(c) = at {
                at = parent.get(&c).cloned();
                changed.insert(c);
            }
        }
    }
    changed
}

fn bounded() -> Vec<Step> {
    chain(Some(json!({"settle": "changed"})))
}

#[test]
fn the_root_radius_stays_near_a_fresh_layouts_over_five_revisions() {
    let fresh = chain(None);
    let plain = chain(Some(json!({})));
    let bounded = bounded();
    let mean = fresh.iter().map(|s| s.root).sum::<f64>() / REVISIONS as f64;
    for (r, step) in bounded.iter().enumerate() {
        assert!(
            step.root <= mean * 1.10 && step.root >= mean * 0.90,
            "revision {}: {} against {mean}",
            r + 1,
            step.root
        );
        assert_eq!(step.overlaps, 0, "revision {}", r + 1);
    }
    // Without settling the radius grows past the bound (the drift of the issue).
    assert!(
        plain[REVISIONS - 1].root > mean * 1.10,
        "{} against {mean}",
        plain[REVISIONS - 1].root
    );
}

/// Unchanged containers keep their arrangement exactly (every child at the same place inside its parent); those outside
/// every changed group also keep their absolute places, as the other children of a changed container are held.
#[test]
fn unchanged_containers_keep_their_places_exactly() {
    let steps = bounded();
    let mut before = run(&revision(0), None);
    for r in 1..=REVISIONS {
        let changed = changed_containers(r);
        let (old, new) = (by_id(&before), by_id(&steps[r - 1].o));
        let (mut inside, mut absolute) = (0, 0);
        for (id, (x, y, rad, parent)) in &new {
            let (Some(p), Some(was)) = (parent, old.get(id)) else {
                continue;
            };
            if changed.contains(p) || changed.contains(id) || was.3.as_ref() != Some(p) {
                continue;
            }
            let (px, py, _, _) = new[p];
            let (qx, qy, _, _) = old[p];
            assert!(
                ((x - px) - (was.0 - qx)).abs() < 0.03 && ((y - py) - (was.1 - qy)).abs() < 0.03 && (rad - was.2).abs() <= 0.02,
                "revision {r}: {id} moved inside {p}: {was:?} -> {x} {y} {rad}, parent {:?} -> {px} {py}, changed {changed:?}",
                old[p]
            );
            inside += 1;
            let top = p.split('/').next().unwrap();
            if !changed.contains(top) {
                assert_eq!(
                    (was.0, was.1),
                    (*x, *y),
                    "revision {r}: {id} left its place"
                );
                absolute += 1;
            }
        }
        assert!(
            inside > 500 && absolute > 100,
            "revision {r}: {inside} {absolute} nodes checked"
        );
        before = steps[r - 1].o.clone();
    }
}

#[test]
fn the_work_follows_the_changed_containers() {
    let fresh = chain(None);
    let all = chain(Some(json!({"settle": true})));
    let steps = bounded();
    for r in 0..REVISIONS {
        assert!(
            steps[r].work * 2 < all[r].work,
            "revision {}: {} against {}",
            r + 1,
            steps[r].work,
            all[r].work
        );
        assert!(steps[r].work * 10 < fresh[r].work, "revision {}", r + 1);
    }
    // One leaf added to one file costs far less than the delta of a revision, and nothing changed costs the least.
    let o0 = run(&revision(0), None);
    let start = |extra: Value| {
        let mut s = json!({"nodes": places(&o0), "settle": "changed"});
        s.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        s
    };
    let same = used(&run(&revision(0), Some(start(json!({})))));
    let mut one = revision(0);
    one["nodes"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": "g1/f1/late", "kind": "fn", "label": "late", "parentId": "g1/f1"}));
    one["edges"].as_array_mut().unwrap().push(
        json!({"id": "late/e", "kind": "call", "source": "g1/f1/late", "target": "g1/f1/n3"}),
    );
    let single = run(&one, Some(start(json!({}))));
    assert_eq!(single["stats"]["overlaps"], 0);
    assert!(
        same < used(&single) && used(&single) * 3 < steps[0].work,
        "{same} {} {}",
        used(&single),
        steps[0].work
    );
}

#[test]
fn the_bounded_settle_is_identical_for_any_thread_count() {
    let o = run(&revision(0), None);
    let graph = revision(1);
    let answer = |threads: u64| {
        let request = json!({"op": "overview", "graph": graph, "threads": threads,
            "options": {"canonicalOrder": true}, "start": {"nodes": places(&o), "settle": "changed"}});
        serde_json::from_str::<Value>(&dispatch(&request.to_string())).unwrap()
    };
    assert_eq!(answer(1), answer(4));
}

#[test]
fn a_start_without_the_option_is_as_before() {
    let o = run(&revision(0), None);
    let graph = revision(1);
    let plain = run(&graph, Some(json!({"nodes": places(&o)})));
    let off = run(&graph, Some(json!({"nodes": places(&o), "settle": false})));
    assert_eq!(plain, off);
    assert_ne!(
        plain,
        run(
            &graph,
            Some(json!({"nodes": places(&o), "settle": "changed"}))
        )
    );
}
