//! ADR 0049 addendum (#726, #803), provisional: the other renderings of a lens. `render.strategy` `pack` (and `overview`, its other
//! name) and `organic` (the pack of the groups with the members set loosely inside each group, A2 decision 7) answer with the
//! overview in place of a scene; the layered rendering draws the graph's buses and the 1 to N nets as bus lines when `render` has
//! `busStyle` or `trunks`. Requests and answers go through `dispatch` and a session. The expected members, groups, references,
//! the counts of the edges between boxes, and the edges of each bus and net are those of the independent oracle
//! (`examples/lens/oracle.py` computes `examples/lens/expected.json`; the engine takes no part in it).
use arqlet_runtime::dispatch;
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

const PEOPLE: &str = include_str!("../../../examples/lens/people.json");
const VEHICLE: &str = include_str!("../../../examples/lens/vehicle.json");
const EXPECTED: &str = include_str!("../../../examples/lens/expected.json");

fn graph_of(want: &Value) -> Value {
    let text = if want["graph"] == json!("vehicle") {
        VEHICLE
    } else {
        PEOPLE
    };
    serde_json::from_str(text).unwrap()
}

fn expected(name: &str) -> Value {
    let all: Value = serde_json::from_str(EXPECTED).unwrap();
    assert!(all.get(name).is_some(), "the oracle has no case {name}");
    all[name].clone()
}

fn call(request: Value) -> Value {
    serde_json::from_str(&dispatch(&request.to_string())).unwrap()
}

fn request(name: &str) -> Value {
    let want = expected(name);
    json!({"op": "lens", "graph": graph_of(&want), "lens": want["lens"].clone()})
}

fn open(name: &str) -> Value {
    let answer = call(request(name));
    assert_eq!(answer["ok"], json!(true), "{name}: {answer}");
    answer
}

fn with_render(name: &str, render: Value) -> Value {
    let mut r = request(name);
    r["lens"]["render"] = render;
    r
}

fn strings(v: &Value) -> BTreeSet<String> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|s| s.as_str().unwrap().to_string())
        .collect()
}

fn ids_of(values: &Value, key: &str) -> BTreeSet<String> {
    values
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v[key].as_str().unwrap().to_string())
        .collect()
}

fn scene_ids(answer: &Value) -> BTreeSet<String> {
    ids_of(&answer["scene"]["nodes"], "id")
}

/// The links of an overview as the oracle states them: (container, a, b) with a < b, to the number of edges. The container of a
/// link is the parent of its two children (null at the top level).
fn links_of(overview: &Value) -> BTreeMap<(Option<String>, String, String), u64> {
    let ids: Vec<&str> = overview["ids"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s.as_str().unwrap())
        .collect();
    let parent: Vec<i64> = overview["parent"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p.as_i64().unwrap())
        .collect();
    let links: Vec<f64> = overview["links"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_f64().unwrap())
        .collect();
    let mut out = BTreeMap::new();
    for t in links.chunks(3) {
        let (a, b) = (t[0] as usize, t[1] as usize);
        assert_eq!(parent[a], parent[b], "a link joins two children of one box");
        let container = usize::try_from(parent[a]).ok().map(|p| ids[p].to_string());
        let mut pair = [ids[a].to_string(), ids[b].to_string()];
        pair.sort();
        let [x, y] = pair;
        *out.entry((container, x, y)).or_insert(0) += t[2] as u64;
    }
    out
}

fn oracle_links(want: &Value) -> BTreeMap<(Option<String>, String, String), u64> {
    want["links"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| {
            (
                (
                    l["container"].as_str().map(String::from),
                    l["a"].as_str().unwrap().to_string(),
                    l["b"].as_str().unwrap().to_string(),
                ),
                l["count"].as_u64().unwrap(),
            )
        })
        .collect()
}

/// What the oracle says of a pack or organic lens, checked on an answer.
fn assert_packed_like_the_oracle(answer: &Value, name: &str) {
    let want = expected(name);
    assert_eq!(
        answer["render"], want["render"],
        "{name}: the form is named"
    );
    let overview = &answer["overview"];
    assert!(answer.get("scene").is_none(), "{name}: no scene");
    let ids: Vec<&str> = overview["ids"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s.as_str().unwrap())
        .collect();
    let members = strings(&want["members"]);
    let group_ids = ids_of(&want["groups"], "id");
    let reference_ids = ids_of(&want["references"], "id");
    // Every box once: the members, the groups and the references, no other.
    let all: BTreeSet<String> = members
        .iter()
        .chain(&group_ids)
        .chain(&reference_ids)
        .cloned()
        .collect();
    assert_eq!(ids.len(), all.len(), "{name}: every id once");
    assert_eq!(
        ids.iter().map(|s| s.to_string()).collect::<BTreeSet<_>>(),
        all,
        "{name}: members, groups and references"
    );
    assert_eq!(ids_of(&answer["groups"], "id"), group_ids, "{name}");
    assert_eq!(
        answer["groups"], want["groups"],
        "{name}: groups, with their nodes"
    );
    assert_eq!(
        answer["references"].as_array().unwrap().len(),
        reference_ids.len()
    );
    for r in want["references"].as_array().unwrap() {
        assert!(
            answer["references"].as_array().unwrap().contains(r),
            "{name}: reference {r}"
        );
    }
    assert_eq!(
        answer["dropped"], want["dropped"],
        "{name}: nothing dropped silently"
    );
    // Each member is a child of its primary group, each group of its parent; inside the disc of that parent.
    let at = |id: &str| ids.iter().position(|i| *i == id).unwrap();
    let f = |key: &str, i: usize| overview[key][i].as_f64().unwrap();
    let parent_of = |id: &str| overview["parent"][at(id)].as_i64().unwrap();
    for m in want["members"].as_array().unwrap() {
        let m = m.as_str().unwrap();
        let primary = want["places"][m][0].as_str().unwrap();
        assert_eq!(
            parent_of(m),
            at(primary) as i64,
            "{name}: {m} is in {primary}"
        );
    }
    for g in want["groups"].as_array().unwrap() {
        let id = g["id"].as_str().unwrap();
        let want_parent = g["parent"].as_str().map_or(-1, |p| at(p) as i64);
        assert_eq!(parent_of(id), want_parent, "{name}: group {id}");
    }
    for r in want["references"].as_array().unwrap() {
        assert_eq!(
            parent_of(r["id"].as_str().unwrap()),
            at(r["group"].as_str().unwrap()) as i64
        );
    }
    for (i, id) in ids.iter().enumerate() {
        let Some(p) = usize::try_from(overview["parent"][i].as_i64().unwrap()).ok() else {
            continue;
        };
        let d = (f("x", i) - f("x", p)).hypot(f("y", i) - f("y", p));
        assert!(
            d + f("r", i) <= f("r", p) + 1e-6,
            "{name}: {id} lies inside its group {}",
            ids[p]
        );
    }
    // The edges between boxes, aggregated with counts: those of the oracle.
    assert_eq!(links_of(overview), oracle_links(&want), "{name}: links");
}

#[test]
fn pack_and_organic_draw_the_oracles_members_groups_references_and_counts() {
    for name in [
        "packByInstitution",
        "overviewByInstitution",
        "organicByInstitution",
        "packNested",
        "organicByKindThenInstitution",
        // the vehicle graph: a self-loop, parallel edges and a bus given by taps (no node of the pack)
        "packByZone",
        "organicByZoneFiltered",
    ] {
        let answer = open(name);
        assert_packed_like_the_oracle(&answer, name);
        assert!(
            answer.get("snapshot").is_none(),
            "{name}: a pack has no layered snapshot to give back"
        );
    }
}

#[test]
fn every_rendering_has_the_same_members_groups_and_references() {
    // Criterion 1 and 3: the layered, organic and pack renderings of one lens name the same boxes.
    let layered = call(with_render(
        "packByInstitution",
        json!({"strategy": "layered", "as": "containers"}),
    ));
    assert_eq!(layered["ok"], json!(true), "{layered}");
    for name in ["packByInstitution", "organicByInstitution"] {
        let packed = open(name);
        let ids: BTreeSet<String> = strings(&packed["overview"]["ids"]);
        assert_eq!(ids, scene_ids(&layered), "{name}");
        assert_eq!(packed["groups"], layered["groups"], "{name}");
        assert_eq!(packed["references"], layered["references"], "{name}");
    }
    // The pack and `overview` are one rendering under two names.
    let (pack, overview) = (open("packByInstitution"), open("overviewByInstitution"));
    assert_eq!(pack["overview"], overview["overview"]);
    assert_eq!(pack["render"], overview["render"]);
}

#[test]
fn the_pack_is_the_overview_of_the_same_grouping() {
    // Criterion 2: the same request as the `overview` operation, made from the oracle's members and places.
    let want = expected("packNested");
    let people = graph_of(&want);
    let members = strings(&want["members"]);
    let nodes: Vec<&Value> = people["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|n| members.contains(n["id"].as_str().unwrap()))
        .collect();
    let edge_ids = ids_of(&want["edges"], "id");
    let edges: Vec<&Value> = people["edges"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| edge_ids.contains(e["id"].as_str().unwrap()))
        .collect();
    let groups: BTreeMap<&str, &Value> = want["groups"]
        .as_array()
        .unwrap()
        .iter()
        .map(|g| (g["id"].as_str().unwrap(), g))
        .collect();
    let path = |last: &str| -> Value {
        let mut steps = Vec::new();
        let mut at = Some(last);
        while let Some(g) = at {
            steps.push(json!({"id": g, "label": groups[g]["label"]}));
            at = groups[g]["parent"].as_str();
        }
        steps.reverse();
        Value::Array(steps)
    };
    let mut by_member = serde_json::Map::new();
    for m in &members {
        let places: Vec<Value> = want["places"][m]
            .as_array()
            .unwrap()
            .iter()
            .map(|g| path(g.as_str().unwrap()))
            .collect();
        by_member.insert(m.clone(), Value::Array(places));
    }
    let direct = call(json!({
        "op": "overview", "graph": {"nodes": nodes, "edges": edges}, "leafShape": "box",
        "options": {"groups": by_member, "communities": 0}}));
    assert_eq!(direct["ok"], json!(true), "{direct}");
    let packed = open("packNested");
    assert_eq!(packed["overview"], direct["overview"]);
    // Organic is the same boxes and links with the members set by other forces.
    let organic = call(with_render("packNested", json!({"strategy": "organic"})));
    assert_eq!(organic["overview"]["ids"], packed["overview"]["ids"]);
    assert_eq!(organic["overview"]["links"], packed["overview"]["links"]);
    assert_ne!(organic["overview"]["x"], packed["overview"]["x"]);
    assert_eq!(organic["render"]["form"], json!("pack"));
    assert_eq!(organic["render"]["inside"], json!("organic"));
    assert!(packed["render"].get("inside").is_none());
}

fn run(session: &mut EngineSession, request: Value) -> Value {
    serde_json::from_str(&session.run(&request.to_string())).unwrap()
}

fn session_of(graph: Value) -> EngineSession {
    let mut session = EngineSession::new();
    let answer = run(
        &mut session,
        json!({"op": "import", "graph": graph, "limit": 100, "layout": "defer"}),
    );
    assert_eq!(answer["ok"], json!(true), "{answer}");
    session
}

/// The answer without what counts versions of a view (they differ between a view that was switched and a new one).
fn without_versions(mut answer: Value) -> Value {
    for key in ["lensVersion", "layoutVersion"] {
        answer.as_object_mut().unwrap().remove(key);
    }
    answer
}

#[test]
fn switching_layered_organic_pack_layered_keeps_members_groups_and_references_and_a_b_a_is_fresh() {
    // Criterion 3, on a session: the same lens under four renderings.
    let lens = expected("byInstitution")["lens"].clone();
    let with = |render: Value| {
        let mut l = lens.clone();
        l["render"] = render;
        json!({"op": "lens", "lens": l})
    };
    let layered = json!({"strategy": "layered", "as": "containers"});
    let mut session = session_of(serde_json::from_str(PEOPLE).unwrap());
    let a = run(&mut session, with(layered.clone()));
    let organic = run(&mut session, with(json!({"strategy": "organic"})));
    let pack = run(&mut session, with(json!({"strategy": "pack"})));
    let again = run(&mut session, with(layered));
    for answer in [&a, &organic, &pack, &again] {
        assert_eq!(answer["ok"], json!(true), "{answer}");
        assert_eq!(answer["groups"], a["groups"]);
        assert_eq!(answer["references"], a["references"]);
    }
    assert_eq!(strings(&organic["overview"]["ids"]), scene_ids(&a));
    assert_eq!(strings(&pack["overview"]["ids"]), scene_ids(&a));
    assert_eq!(organic["render"]["form"], json!("pack"));
    assert_eq!(pack["render"]["form"], json!("pack"));
    assert_eq!(again["render"]["form"], json!("layered"));
    // Each switch is a change of the lens view: its version advances.
    let versions: Vec<u64> = [&a, &organic, &pack, &again]
        .iter()
        .map(|x| x["lensVersion"].as_u64().unwrap())
        .collect();
    assert!(versions.windows(2).all(|w| w[0] < w[1]), "{versions:?}");
    // A, B, A equals a fresh request (stateless and in a new session).
    assert_eq!(
        without_versions(again.clone()),
        without_versions(run(
            &mut session_of(serde_json::from_str(PEOPLE).unwrap()),
            with(json!({"strategy": "layered", "as": "containers"}))
        ))
    );
    let fresh = open("byInstitution");
    assert_eq!(again["scene"], fresh["scene"]);
    let fresh_pack = open("packByInstitution");
    assert_eq!(pack["overview"], fresh_pack["overview"]);
}

#[test]
fn pack_and_organic_answer_the_same_for_any_thread_count() {
    for name in ["packNested", "organicByKindThenInstitution"] {
        let one = call(request(name));
        for threads in [2, 4, 8] {
            let mut r = request(name);
            r["threads"] = json!(threads);
            assert_eq!(call(r), one, "{name} with {threads} threads");
        }
    }
}

/// #726 criterion 9: the layered lens (containers and lanes) answers the same for any `threads`.
#[test]
fn a_layered_lens_answers_the_same_for_any_thread_count() {
    for name in ["byInstitution", "byKind"] {
        let one = call(request(name));
        assert_eq!(one["ok"], json!(true), "{one}");
        for threads in [2, 4, 8] {
            let mut r = request(name);
            r["threads"] = json!(threads);
            assert_eq!(call(r), one, "{name} with {threads} threads");
        }
    }
}

fn refusal(request: Value) -> String {
    let answer = call(request);
    assert_eq!(answer["ok"], json!(false), "{answer}");
    answer["error"].as_str().unwrap().to_string()
}

#[test]
fn what_a_pack_or_organic_view_does_not_allow_is_refused_naming_operation_and_strategy() {
    // Criterion 5: a toggle (also `containers`) of a pack or organic lens, statelessly and in a session.
    for strategy in ["pack", "organic", "overview"] {
        let shown = if strategy == "overview" {
            "pack"
        } else {
            strategy
        };
        let mut r = with_render("byInstitution", json!({"strategy": strategy}));
        r["toggle"] = json!("i1");
        let e = refusal(r);
        assert!(
            e.contains("toggle") && e.contains(&format!("strategy {shown}")),
            "{e}"
        );
        let mut r = with_render("byInstitution", json!({"strategy": strategy}));
        r["containers"] = json!("all");
        r["to"] = json!("collapsed");
        let e = refusal(r);
        assert!(e.contains("toggle") && e.contains(shown), "{e}");

        let mut session = session_of(serde_json::from_str(PEOPLE).unwrap());
        let mut lens = expected("byInstitution")["lens"].clone();
        lens["render"] = json!({"strategy": strategy});
        let opened = run(&mut session, json!({"op": "lens", "lens": lens.clone()}));
        assert_eq!(opened["ok"], json!(true), "{opened}");
        let e = run(&mut session, json!({"op": "lens", "toggle": "i1"}));
        assert_eq!(e["ok"], json!(false));
        let e = e["error"].as_str().unwrap();
        assert!(e.contains("toggle") && e.contains(shown), "{e}");
        // The view is as it was: asking again answers it.
        let again = run(&mut session, json!({"op": "lens", "lens": lens}));
        assert_eq!(again["overview"], opened["overview"]);
    }
    // A strategy that is not built is refused naming the built ones; the strategies of this step are built.
    let e = refusal(with_render("byInstitution", json!({"strategy": "radial"})));
    for named in ["radial", "layered", "pack", "overview", "organic"] {
        assert!(e.contains(named), "{e}");
    }
    // Lanes are the layered rendering's; bus options too.
    let e = refusal(with_render(
        "byInstitution",
        json!({"strategy": "pack", "as": "lanes"}),
    ));
    assert!(e.contains("pack") && e.contains("lanes"), "{e}");
    let e = refusal(with_render(
        "byInstitution",
        json!({"strategy": "organic", "trunks": "sourcePort"}),
    ));
    assert!(e.contains("trunks") && e.contains("organic"), "{e}");
    for (key, value) in [("busStyle", json!("roads")), ("trunks", json!("all"))] {
        let e = refusal(with_render(
            "byInstitution",
            json!({"strategy": "layered", key: value}),
        ));
        assert!(e.contains(key), "{e}");
    }
    // Places are not carried to or from a pack (#749): refused, not silently a new layout.
    let mut session = session_of(serde_json::from_str(PEOPLE).unwrap());
    let layered = expected("byInstitution")["lens"].clone();
    run(&mut session, json!({"op": "lens", "lens": layered}));
    let mut lens = expected("byInstitution")["lens"].clone();
    lens["render"] = json!({"strategy": "pack"});
    let e = run(
        &mut session,
        json!({"op": "lens", "lens": lens, "start": {"carry": true}}),
    );
    assert_eq!(e["ok"], json!(false), "{e}");
    assert!(e["error"].as_str().unwrap().contains("pack"), "{e}");
}

#[test]
fn a_pack_view_in_a_session_is_stale_checked_as_a_layered_one() {
    let mut session = session_of(serde_json::from_str(PEOPLE).unwrap());
    let mut lens = expected("byInstitution")["lens"].clone();
    lens["render"] = json!({"strategy": "organic"});
    let first = run(&mut session, json!({"op": "lens", "lens": lens.clone()}));
    assert_eq!(first["ok"], json!(true), "{first}");
    let version = first["lensVersion"].as_u64().unwrap();
    let e = run(
        &mut session,
        json!({"op": "lens", "lens": lens.clone(), "lensVersion": version + 4}),
    );
    assert_eq!(e["ok"], json!(false));
    assert!(e["error"]
        .as_str()
        .unwrap()
        .contains(&(version + 4).to_string()));
    let e = run(
        &mut session,
        json!({"op": "lens", "lens": lens.clone(), "revision": 77}),
    );
    assert!(e["error"].as_str().unwrap().contains("77"), "{e}");
    // The same lens again is the same view: same version, same drawing.
    let again = run(&mut session, json!({"op": "lens", "lens": lens}));
    assert_eq!(again, first);
    // An import ends the view, as for a layered lens.
    let imported = run(
        &mut session,
        json!({"op": "import", "graph": serde_json::from_str::<Value>(PEOPLE).unwrap(), "limit": 100, "layout": "defer"}),
    );
    assert_eq!(imported["ok"], json!(true));
    let e = run(&mut session, json!({"op": "lens", "toggle": "i1"}));
    assert_eq!(e["ok"], json!(false));
}

/// The ids of the edges a scene route stands for, counted: every drawn edge is in one route (a lifted route stands for several, in
/// `weight` and `backWeight`).
fn accounted(answer: &Value) -> u64 {
    answer["scene"]["routes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["weight"].as_u64().unwrap_or(1) + r["backWeight"].as_u64().unwrap_or(0))
        .sum()
}

fn buses_of(answer: &Value) -> BTreeSet<Vec<String>> {
    answer["scene"]["buses"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|b| {
            let mut v: Vec<String> = b
                .as_array()
                .unwrap()
                .iter()
                .map(|s| s.as_str().unwrap().to_string())
                .collect();
            v.sort();
            v
        })
        .filter(|v| !v.is_empty()) // a bus given by taps has no edge: it is a bus line
        .collect()
}

fn assert_buses_like_the_oracle(answer: &Value, name: &str) {
    let want = expected(name);
    let drawn = want["edges"].as_array().unwrap();
    // Every member edge is accounted for, in its logical direction (a route that is one edge goes from its source to its target).
    assert_eq!(accounted(answer), drawn.len() as u64, "{name}");
    let edges: BTreeMap<&str, (&str, &str)> = drawn
        .iter()
        .map(|e| {
            (
                e["id"].as_str().unwrap(),
                (e["source"].as_str().unwrap(), e["target"].as_str().unwrap()),
            )
        })
        .collect();
    for r in answer["scene"]["routes"].as_array().unwrap() {
        if r["weight"].as_u64().unwrap_or(1) == 1 && r["backWeight"].as_u64().unwrap_or(0) == 0 {
            let id = r["id"].as_str().unwrap();
            // The route runs from the box of the edge's source (the member, or the group that holds it) to that of its target.
            let chain = |member: &str| -> Vec<String> {
                let mut out = vec![member.to_string()];
                let mut at = want["places"][member][0].as_str().map(String::from);
                while let Some(g) = at {
                    at = want["groups"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .find(|x| x["id"] == json!(g))
                        .and_then(|x| x["parent"].as_str().map(String::from));
                    out.push(g);
                }
                out
            };
            let (source, target) = edges[id];
            assert!(
                chain(source).contains(&r["source"].as_str().unwrap().to_string())
                    && chain(target).contains(&r["target"].as_str().unwrap().to_string()),
                "{name}: {id} keeps its direction"
            );
        }
    }
    // The buses and the nets are the oracle's: the edges of each, as the scene lists its buses (a net is a bus of the scene) and nets.
    let mut want_buses: BTreeSet<Vec<String>> = BTreeSet::new();
    for (_, edges) in want["buses"].as_object().unwrap() {
        want_buses.insert(strings(edges).into_iter().collect());
    }
    for (_, edges) in want["nets"].as_object().unwrap() {
        want_buses.insert(strings(edges).into_iter().collect());
    }
    assert_eq!(buses_of(answer), want_buses, "{name}: buses and nets");
    let nets: BTreeMap<String, BTreeSet<String>> = answer["scene"]["nets"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|n| {
            (
                n["id"].as_str().unwrap().to_string(),
                ids_of(&n["edges"], "edge"),
            )
        })
        .collect();
    let want_nets: BTreeMap<String, BTreeSet<String>> = want["nets"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(id, edges)| (id.clone(), strings(edges)))
        .collect();
    assert_eq!(nets, want_nets, "{name}: nets");
    // A bus given by taps: its bar is drawn with the taps the oracle keeps, and a bus with nothing left is counted as dropped.
    let lines: BTreeMap<String, BTreeSet<String>> = answer["scene"]["busLines"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|l| {
            (
                l["id"].as_str().unwrap().to_string(),
                ids_of(&l["taps"], "edge"),
            )
        })
        .collect();
    let want_taps: BTreeMap<String, BTreeSet<String>> = want["tapBuses"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(id, edges)| (id.clone(), strings(edges)))
        .collect();
    assert_eq!(lines, want_taps, "{name}: bus lines");
    assert_eq!(
        answer["dropped"]["buses"].as_u64().unwrap_or(0),
        want["droppedBuses"].as_u64().unwrap(),
        "{name}: dropped buses"
    );
    // 0 line-node hits, and the members, groups and references of the oracle.
    assert_eq!(
        answer["scene"]["conflicts"]
            .as_array()
            .map_or(0, |c| c.len()),
        0,
        "{name}: no conflicts"
    );
    let members = strings(&want["members"]);
    let groups = ids_of(&want["groups"], "id");
    let references = ids_of(&want["references"], "id");
    let all: BTreeSet<String> = members
        .iter()
        .chain(&groups)
        .chain(&references)
        .cloned()
        .collect();
    assert_eq!(scene_ids(answer), all, "{name}");
    assert_eq!(
        answer["snapshot"]["geometryIssues"]
            .as_array()
            .map_or(0, |c| c.len()),
        0,
        "{name}: valid geometry"
    );
}

#[test]
fn a_layered_lens_with_bus_options_draws_the_buses_and_nets_of_the_oracle() {
    for name in [
        "busByZone",
        "netsByZone",
        "busAndNetsByZone",
        "busByZoneFiltered",
        "busByKind",
        "tapsFilteredKind",
        "tapsFilteredNode",
    ] {
        let answer = open(name);
        assert_buses_like_the_oracle(&answer, name);
    }
    // The options are named in the answer where they are not the default.
    let nets = open("netsByZone");
    assert_eq!(nets["render"]["trunks"], json!("sourcePort"));
    assert!(nets["scene"]["nets"][0]["id"] == json!("net:gw"));
    // A net draws its edges on one trunk: more than one junction-bearing branch, and the net's edges are real routes.
    assert!(!nets["scene"]["nets"][0]["junctions"]
        .as_array()
        .unwrap()
        .is_empty());
    // `busStyle` and `trunks` are the layout options of the same names: `lines` draws the buses as lines with no bar.
    let lines = call(with_render(
        "busByZone",
        json!({"strategy": "layered", "busStyle": "lines"}),
    ));
    assert_eq!(lines["ok"], json!(true), "{lines}");
    assert_eq!(lines["render"]["busStyle"], json!("lines"));
    assert!(
        lines["scene"]["busLines"].is_null()
            || lines["scene"]["busLines"].as_array().unwrap().is_empty()
    );
    // As lines the taps of a bus given by taps are routes besides the edges, except the tap at the bus's head: the line starts at
    // the head node (here ecu1, the node of tap t1), so that tap has no route of its own. A plain import of the same members
    // with `busStyle: "lines"` draws the same 11 routes (engine behaviour, not the lens's).
    let want = expected("busByZone");
    let taps: usize = want["tapBuses"]
        .as_object()
        .unwrap()
        .values()
        .map(|t| t.as_array().unwrap().len())
        .sum();
    let heads = want["tapBuses"].as_object().unwrap().len();
    let edges = want["edges"].as_array().unwrap().len();
    assert_eq!(
        accounted(&lines),
        (edges + taps - heads) as u64,
        "{edges} edges and {taps} taps, the head of each of {heads} tap bus(es) without a route"
    );
    let ids: BTreeSet<&str> = lines["scene"]["routes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["id"].as_str().unwrap())
        .collect();
    assert!(ids.contains("t2") && ids.contains("t3") && !ids.contains("t1"));
}

#[test]
fn without_bus_options_a_layered_lens_is_as_it_was() {
    // The answer has no bus echo and no `dropped.buses`; the graph's own bus is listed as before, also where the filter dropped one
    // of its edges (the engine keeps the bus whole: that is what the option corrects).
    let plain = open("noBusOptions");
    assert!(plain["render"].get("busStyle").is_none() && plain["render"].get("trunks").is_none());
    assert!(plain["dropped"].get("buses").is_none());
    assert!(plain["scene"].get("nets").is_none());
    let mut filtered = request("busByZoneFiltered");
    filtered["lens"]["render"] = json!({"strategy": "layered", "as": "containers"});
    let without = call(filtered);
    assert_eq!(without["ok"], json!(true), "{without}");
    assert_eq!(
        buses_of(&without),
        BTreeSet::from([vec!["b1".to_string(), "b2".to_string(), "b3".to_string()]])
    );
    let with = open("busByZoneFiltered");
    assert_eq!(
        buses_of(&with),
        BTreeSet::from([vec!["b1".to_string(), "b2".to_string()]])
    );
    // A session answers the same scene as the stateless request.
    let mut session = session_of(serde_json::from_str(VEHICLE).unwrap());
    let in_session = run(
        &mut session,
        json!({"op": "lens", "lens": expected("busAndNetsByZone")["lens"].clone()}),
    );
    assert_eq!(in_session["ok"], json!(true), "{in_session}");
    assert_eq!(in_session["scene"], open("busAndNetsByZone")["scene"]);
    // A bus left with no drawn edge is not drawn and is counted.
    let mut r = request("busByZone");
    r["lens"]["filter"] = json!({"nodes": ["ecu1", "ecu2", "ecu3"]});
    let gone = call(r);
    assert_eq!(gone["ok"], json!(true), "{gone}");
    assert_eq!(gone["dropped"]["buses"], json!(1));
    assert!(buses_of(&gone).is_empty());
}

#[test]
fn a_stateless_switch_to_pack_or_organic_answers_the_overview() {
    // The layered snapshot of one lens switched, with graph and lens, to a pack: the answer is the pack's, not a blank drawing.
    let layered = open("busAndNetsByZone");
    for name in ["packByZone", "organicByZoneFiltered"] {
        let want = expected(name);
        let answer = call(
            json!({"op": "lens", "graph": graph_of(&want), "lens": want["lens"].clone(),
            "snapshot": layered["snapshot"].clone(), "revision": layered["revision"]}),
        );
        assert_eq!(answer["ok"], json!(true), "{answer}");
        assert_packed_like_the_oracle(&answer, name);
    }
}

/// ADR 0055 L1 (#726): `render` is a key of the request; the lens carries a default.
#[test]
fn the_request_names_the_rendering_of_a_stored_lens_and_every_rendering_has_the_oracles_boxes() {
    let want = expected("byInstitution");
    let mut stored = want["lens"].clone();
    stored["render"] = json!({"strategy": "layered", "as": "containers"});
    let ask = |render: Option<Value>| {
        let mut r = json!({"op": "lens", "lens": "people", "lenses": {"people": stored.clone()}});
        if let Some(render) = render {
            r["render"] = render;
        }
        r
    };
    let mut session = session_of(serde_json::from_str(PEOPLE).unwrap());
    let a = run(&mut session, ask(None));
    let organic = run(&mut session, ask(Some(json!({"strategy": "organic"}))));
    let pack = run(&mut session, ask(Some(json!({"strategy": "pack"}))));
    let again = run(&mut session, ask(Some(json!({"strategy": "layered"}))));
    let mut drawn: Vec<BTreeSet<String>> = Vec::new();
    for answer in [&a, &organic, &pack, &again] {
        assert_eq!(answer["ok"], json!(true), "{answer}");
        // Group ids and reference ids are the oracle's, in every rendering.
        assert_eq!(answer["references"], want["references"]);
        assert_eq!(
            ids_of(&answer["groups"], "id"),
            ids_of(&want["groups"], "id")
        );
        drawn.push(if answer.get("scene").is_some() {
            scene_ids(answer)
        } else {
            strings(&answer["overview"]["ids"])
        });
    }
    // Members: every box of the oracle (members, references and groups) is drawn in all four.
    let mut boxes: BTreeSet<String> = strings(&want["members"]);
    boxes.extend(ids_of(&want["references"], "id"));
    boxes.extend(ids_of(&want["groups"], "id"));
    for d in &drawn {
        assert_eq!(*d, boxes);
    }
    assert_eq!(organic["render"]["inside"], json!("organic"));
    assert_eq!(pack["render"]["form"], json!("pack"));
    assert_eq!(again["render"]["form"], json!("layered"));
    // A request's `render` does not change the stored lens; each switch advances the version of the view.
    let versions: Vec<u64> = [&a, &organic, &pack, &again]
        .iter()
        .map(|x| x["lensVersion"].as_u64().unwrap())
        .collect();
    assert!(versions.windows(2).all(|w| w[0] < w[1]), "{versions:?}");
    // The second layered answer is a fresh request's.
    let fresh = run(
        &mut session_of(serde_json::from_str(PEOPLE).unwrap()),
        ask(None),
    );
    assert_eq!(without_versions(again), without_versions(fresh.clone()));
    assert_eq!(without_versions(a), without_versions(fresh));
    // A stateless request takes the key too.
    let stateless = call(
        json!({"op": "lens", "graph": serde_json::from_str::<Value>(PEOPLE).unwrap(),
        "lens": stored.clone(), "render": {"strategy": "pack"}}),
    );
    assert_eq!(stateless["render"]["form"], json!("pack"), "{stateless}");
}

fn refusal_in(session: &mut EngineSession, request: Value) -> String {
    let answer = run(session, request);
    assert_eq!(answer["ok"], json!(false), "{answer}");
    answer["error"].as_str().unwrap().to_string()
}

#[test]
fn a_rendering_the_strategy_does_not_allow_is_refused_naming_both_and_a_lens_without_the_key_is_as_before(
) {
    let want = expected("byInstitution");
    let mut session = session_of(serde_json::from_str(PEOPLE).unwrap());
    let e = refusal_in(
        &mut session,
        json!({"op": "lens", "lens": want["lens"].clone(), "render": {"strategy": "organic", "as": "lanes"}}),
    );
    assert!(e.contains("organic") && e.contains("lanes"), "{e}");
    let e = refusal_in(
        &mut session,
        json!({"op": "lens", "lens": want["lens"].clone(), "render": "pack"}),
    );
    assert!(e.contains("render"), "{e}");
    // `render: null` is no key: the lens's own rendering answers.
    let plain = run(
        &mut session,
        json!({"op": "lens", "lens": want["lens"].clone()}),
    );
    let null = run(
        &mut session_of(serde_json::from_str(PEOPLE).unwrap()),
        json!({"op": "lens", "lens": want["lens"].clone(), "render": null}),
    );
    assert_eq!(plain["ok"], json!(true), "{plain}");
    assert_eq!(without_versions(plain), without_versions(null));
}

/// ADR 0055 L1: a request's `render` replaces the stored one wholesale (its `as` and bus options are not kept).
#[test]
fn a_request_render_replaces_the_stored_render_wholesale() {
    let want = expected("byInstitution");
    let mut stored = want["lens"].clone();
    stored["render"] = json!({"strategy": "layered", "as": "lanes"});
    let mut session = session_of(serde_json::from_str(PEOPLE).unwrap());
    let lanes = run(&mut session, json!({"op": "lens", "lens": stored.clone()}));
    assert_eq!(lanes["render"]["as"], json!("lanes"), "{lanes}");
    let by_request = run(
        &mut session,
        json!({"op": "lens", "lens": stored.clone(), "render": {"strategy": "layered"}}),
    );
    assert_eq!(by_request["ok"], json!(true), "{by_request}");
    assert_eq!(by_request["render"]["as"], json!("containers"));
    assert_eq!(by_request["groups"], lanes["groups"]);
    // Bus options of the stored render are not kept either.
    stored["render"] = json!({"strategy": "layered", "as": "containers", "busStyle": "lines"});
    let with_bus = run(&mut session, json!({"op": "lens", "lens": stored.clone()}));
    assert_eq!(with_bus["render"]["busStyle"], json!("lines"), "{with_bus}");
    let replaced = run(
        &mut session,
        json!({"op": "lens", "lens": stored, "render": {"strategy": "layered"}}),
    );
    assert!(replaced["render"].get("busStyle").is_none(), "{replaced}");
    // `strategy` is required, as in a lens's own render.
    let e = refusal_in(
        &mut session,
        json!({"op": "lens", "lens": want["lens"].clone(), "render": {"as": "lanes"}}),
    );
    assert!(e.contains("strategy"), "{e}");
}
