//! ADR 0049 addendum (#726), step 1, provisional: the operation `lens` with `render: {strategy: "layered", as: "containers"}`.
//! Requests and answers through `dispatch` (stateless: the graph in the request, the lens snapshot in the answer) and through a
//! session (the lens view lives in the session, versions and stale checks as A7). The expected answers are those of the
//! independent oracle (`examples/lens/oracle.py` computes `examples/lens/expected.json` from `people.json`; the engine's code takes
//! no part in it). Criteria of A11 covered: 1, 2, 5 (toggle keeps places, within a first tolerance), 8 (the refusals of the
//! operation itself), 9 (stale), 12 (the other operations unchanged). Step 2 (#726): 3 (lanes), 6 (collapse all, by depth, a
//! list, equal to the toggles one by one) and 7 (switching the grouping or the filter keeps the places, within a stated
//! tolerance). The patch refusal of a lens view, switching renderings and partial graphs are later steps.
use arqlet_runtime::dispatch;
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

const PEOPLE: &str = include_str!("../../../examples/lens/people.json");
const EXPECTED: &str = include_str!("../../../examples/lens/expected.json");

pub(crate) fn people() -> Value {
    serde_json::from_str(PEOPLE).unwrap()
}

pub(crate) fn expected(name: &str) -> Value {
    let all: Value = serde_json::from_str(EXPECTED).unwrap();
    all[name].clone()
}

pub(crate) fn call(request: Value) -> Value {
    serde_json::from_str(&dispatch(&request.to_string())).unwrap()
}

pub(crate) fn open_request(name: &str) -> Value {
    json!({"op": "lens", "graph": people(), "lens": expected(name)["lens"].clone()})
}

pub(crate) fn open(name: &str) -> Value {
    let answer = call(open_request(name));
    assert_eq!(answer["ok"], json!(true), "{name}: {answer}");
    answer
}

fn ids(values: &[Value], key: &str) -> BTreeSet<String> {
    values
        .iter()
        .map(|v| v[key].as_str().unwrap().to_string())
        .collect()
}

pub(crate) fn nodes(answer: &Value) -> &Vec<Value> {
    answer["scene"]["nodes"].as_array().unwrap()
}

/// The scene's boxes in absolute coordinates, by id.
fn bounds(answer: &Value) -> BTreeMap<String, (f64, f64, f64, f64)> {
    nodes(answer)
        .iter()
        .map(|n| {
            let b = &n["bounds"];
            let f = |k: &str| b[k].as_f64().unwrap();
            (
                n["id"].as_str().unwrap().to_string(),
                (f("x"), f("y"), f("width"), f("height")),
            )
        })
        .collect()
}

/// The routes as the oracle states edges: (source, target) with the number of edges they stand for.
fn route_counts(answer: &Value) -> BTreeMap<(String, String), usize> {
    let mut out = BTreeMap::new();
    for r in answer["scene"]["routes"].as_array().unwrap() {
        let key = (
            r["source"].as_str().unwrap().to_string(),
            r["target"].as_str().unwrap().to_string(),
        );
        *out.entry(key.clone()).or_insert(0) += r["weight"].as_u64().unwrap_or(1) as usize;
        // A route of lifted edges that also stands for edges the other way says how many (`backWeight`).
        if let Some(back) = r["backWeight"].as_u64().filter(|b| *b > 0) {
            *out.entry((key.1, key.0)).or_insert(0) += back as usize;
        }
    }
    out
}

fn oracle_counts(side: &Value) -> BTreeMap<(String, String), usize> {
    side["edges"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            (
                (
                    e["source"].as_str().unwrap().to_string(),
                    e["target"].as_str().unwrap().to_string(),
                ),
                e["weight"].as_u64().unwrap() as usize,
            )
        })
        .collect()
}

/// What the oracle says of members, groups, places and references, checked on an answer's scene and lists.
pub(crate) fn assert_resolved_like_the_oracle(answer: &Value, name: &str) {
    let want = expected(name);
    let lanes = want["lens"]["render"]["as"] == json!("lanes");
    let scene_nodes = nodes(answer);
    let by_id: BTreeMap<&str, &Value> = scene_nodes
        .iter()
        .map(|n| (n["id"].as_str().unwrap(), n))
        .collect();
    assert_eq!(by_id.len(), scene_nodes.len(), "every id once: {name}");
    let group_ids = ids(want["groups"].as_array().unwrap(), "id");
    if lanes {
        assert_lanes_like_the_oracle(answer, name, &want);
    } else {
        assert_containers_like_the_oracle(answer, name, &want, &by_id);
    }
    assert_lists_like_the_oracle(answer, name, &want, &group_ids);
}

/// Lanes: no container, every leaf (a member or a reference) is a scene node of no parent, and the bands are the oracle's lanes
/// in their order, each with its leaves inside it across the flow.
fn assert_lanes_like_the_oracle(answer: &Value, name: &str, want: &Value) {
    let scene_nodes = nodes(answer);
    assert!(
        scene_nodes.iter().all(|n| n["container"] == json!(false)),
        "{name}: a lane is no container"
    );
    assert!(scene_nodes.iter().all(|n| n["parentId"].is_null()));
    let leaves: BTreeSet<String> = scene_nodes
        .iter()
        .map(|n| n["id"].as_str().unwrap().to_string())
        .collect();
    let mut want_leaves: BTreeSet<String> = want["members"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m.as_str().unwrap().to_string())
        .collect();
    want_leaves.extend(ids(want["references"].as_array().unwrap(), "id"));
    assert_eq!(leaves, want_leaves, "{name}: leaves");
    let bands = answer["scene"]["membershipLanes"].as_array().unwrap();
    let want_lanes = want["lanes"].as_array().unwrap();
    assert_eq!(bands.len(), want_lanes.len(), "{name}: one band per lane");
    let at = bounds(answer);
    for (band, lane) in bands.iter().zip(want_lanes) {
        assert_eq!(band["group"], lane["id"], "{name}: lane order");
        assert_eq!(band["label"], lane["label"], "{name}: lane label");
        assert_eq!(band["dimension"], json!("lens"));
        let (lo, hi) = {
            let r = &band["rect"];
            let f = |k: &str| r[k].as_f64().unwrap();
            if band["vertical"] == json!(true) {
                (f("x"), f("x") + f("width"))
            } else {
                (f("y"), f("y") + f("height"))
            }
        };
        for leaf in lane["leaves"].as_array().unwrap() {
            let b = at[leaf.as_str().unwrap()];
            let (from, to) = if band["vertical"] == json!(true) {
                (b.0, b.0 + b.2)
            } else {
                (b.1, b.1 + b.3)
            };
            assert!(
                from >= lo - 1e-6 && to <= hi + 1e-6,
                "{name}: {leaf} lies in the lane {}",
                lane["id"]
            );
        }
    }
    for r in want["references"].as_array().unwrap() {
        let node = scene_nodes.iter().find(|n| n["id"] == r["id"]).unwrap();
        assert_eq!(node["kind"], json!("reference"));
    }
}

fn assert_containers_like_the_oracle(
    answer: &Value,
    name: &str,
    want: &Value,
    by_id: &BTreeMap<&str, &Value>,
) {
    let scene_nodes = nodes(answer);
    // Containers are exactly the oracle's groups; leaves are its members and references.
    let group_ids = ids(want["groups"].as_array().unwrap(), "id");
    let containers: BTreeSet<String> = scene_nodes
        .iter()
        .filter(|n| n["container"] == json!(true))
        .map(|n| n["id"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(containers, group_ids, "{name}: containers");
    let leaves: BTreeSet<String> = scene_nodes
        .iter()
        .filter(|n| n["container"] == json!(false))
        .map(|n| n["id"].as_str().unwrap().to_string())
        .collect();
    let mut want_leaves: BTreeSet<String> = want["members"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m.as_str().unwrap().to_string())
        .collect();
    want_leaves.extend(ids(want["references"].as_array().unwrap(), "id"));
    assert_eq!(leaves, want_leaves, "{name}: leaves");
    // Labels and nesting of the groups; a group is one box with its node's label, never also a leaf.
    for g in want["groups"].as_array().unwrap() {
        let node = by_id[g["id"].as_str().unwrap()];
        assert_eq!(node["label"], g["label"], "{name}: label of {g}");
        assert_eq!(node["parentId"], g["parent"], "{name}: parent of {g}");
    }
    // Every member sits in its primary place; every reference in its group, with the label of the member.
    for (member, places) in want["places"].as_object().unwrap() {
        assert_eq!(
            by_id[member.as_str()]["parentId"],
            places[0],
            "{name}: place of {member}"
        );
    }
    for r in want["references"].as_array().unwrap() {
        let node = by_id[r["id"].as_str().unwrap()];
        assert_eq!(node["kind"], json!("reference"));
        assert_eq!(node["parentId"], r["group"]);
        assert_eq!(node["label"], by_id[r["of"].as_str().unwrap()]["label"]);
    }
}

fn assert_lists_like_the_oracle(
    answer: &Value,
    name: &str,
    want: &Value,
    group_ids: &BTreeSet<String>,
) {
    // What the lens leaves out is counted by reason.
    // (A session's graph holds no edge without a target: they are open ends beside it, so it cannot count them.)
    let mut counted = answer["dropped"].clone();
    if answer.get("snapshot").is_none() {
        counted["edges"]["unresolved"] = want["dropped"]["edges"]["unresolved"].clone();
    }
    assert_eq!(counted, want["dropped"], "{name}: dropped");
    // The answer names the references (`of` the member) and the groups with the node each stands for.
    assert_eq!(
        answer["references"], want["references"],
        "{name}: references"
    );
    let groups: BTreeMap<String, Value> = answer["groups"]
        .as_array()
        .unwrap()
        .iter()
        .map(|g| (g["id"].as_str().unwrap().to_string(), g.clone()))
        .collect();
    assert_eq!(
        &groups.keys().cloned().collect::<BTreeSet<_>>(),
        group_ids,
        "{name}: group list"
    );
    for g in want["groups"].as_array().unwrap() {
        let got = &groups[g["id"].as_str().unwrap()];
        assert_eq!(got["of"], g["of"], "{name}: of {g}");
        assert_eq!(got["parent"], g["parent"], "{name}: parent {g}");
    }
    // The edges as drawn between boxes (lifted to the outermost containers they differ in), against the oracle.
    assert_eq!(
        route_counts(answer),
        oracle_counts(&want["open"]),
        "{name}: edges"
    );
    assert_eq!(
        answer["scene"]["conflicts"]
            .as_array()
            .map_or(0, |c| c.len()),
        0,
        "{name}: no conflicts"
    );
}

#[test]
fn by_relation_draws_the_oracles_members_groups_and_references() {
    // Criterion 1: grouping by the workplace, the awards filtered out.
    let answer = open("byInstitution");
    assert_resolved_like_the_oracle(&answer, "byInstitution");
    assert_eq!(
        answer["render"],
        json!({"strategy": "layered", "as": "containers", "form": "layered"})
    );
    assert!(answer["collapsedIds"].as_array().unwrap().is_empty());
    assert!(nodes(&answer).iter().all(|n| n["kind"] != json!("award")));
    // i1 once, with the label of the node i1, as a container (no leaf i1); p1 has a place in i2 as a reference.
    let i1: Vec<&Value> = nodes(&answer).iter().filter(|n| n["id"] == "i1").collect();
    assert_eq!(i1.len(), 1);
    assert_eq!(i1[0]["label"], json!("Acme Lab"));
    assert_eq!(i1[0]["container"], json!(true));
    // p1 (i1, i2) and p5 (i1 and an institution whose id holds "/", ":" and "\\") have a reference each.
    assert_eq!(answer["references"].as_array().unwrap().len(), 2);
    assert_eq!(answer["references"][0]["of"], json!("p1"));
    // The group with no member of the relation is named, labelled "No group".
    let none = nodes(&answer).iter().find(|n| n["id"] == "none:0").unwrap();
    assert_eq!(none["label"], json!("No group"));
    // The scene is a valid drawing: no node of the snapshot has an issue, every route runs between its ends' boxes.
    assert_eq!(
        answer["snapshot"]["geometryIssues"]
            .as_array()
            .unwrap()
            .len(),
        0
    );
}

#[test]
fn nested_groupings_give_the_oracles_tree_without_a_priority() {
    // Criterion 2: workplace, then award, as nested containers.
    let answer = open("byInstitutionAndAward");
    assert_resolved_like_the_oracle(&answer, "byInstitutionAndAward");
    let want_ids: Vec<&str> = vec![
        "i1",
        "i1/a1",
        "i1/a2",
        "i2",
        "i2/a1",
        "i1/none:1",
        "i2/none:1",
        "inst/3:b\\c",
        "inst/3:b\\c/none:1",
        "none:0",
        "none:0/none:1",
    ];
    let got: BTreeSet<String> = answer["groups"]
        .as_array()
        .unwrap()
        .iter()
        .map(|g| g["id"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(got, want_ids.iter().map(|s| s.to_string()).collect());
    // p1 is primary in i1/a1 and has its reference in i2/a1; the reference id escapes ":" and keeps "/".
    let p1 = nodes(&answer).iter().find(|n| n["id"] == "p1").unwrap();
    assert_eq!(p1["parentId"], json!("i1/a1"));
    assert_eq!(answer["references"][0]["id"], json!("ref:i2/a1:p1"));
    assert_eq!(answer["references"][0]["group"], json!("i2/a1"));
}

#[test]
fn grouping_by_kind_and_then_by_relation() {
    assert_resolved_like_the_oracle(&open("byKind"), "byKind");
    let answer = open("byKindThenInstitution");
    assert_resolved_like_the_oracle(&answer, "byKindThenInstitution");
    // The id of a reference escapes the colon of the group id.
    assert_eq!(
        answer["references"][0]["id"],
        json!("ref:kind\\:person/i2:p1")
    );
    // Dropping an edge kind leaves no route of it.
    let plain = open("byInstitutionNoKnows");
    assert_resolved_like_the_oracle(&plain, "byInstitutionNoKnows");
    assert!(plain["scene"]["routes"]
        .as_array()
        .unwrap()
        .iter()
        .all(|r| r["kind"] != json!("knows")));
    assert_eq!(plain["dropped"]["edges"]["edge kind filtered"], json!(7));
}

fn toggle_request(lens: &Value, id: &str, extra: Value) -> Value {
    let mut request = json!({"op": "lens", "snapshot": lens["snapshot"].clone(), "toggle": id,
        "revision": lens["revision"], "layoutVersion": lens["layoutVersion"],
        "start": {"carry": true}});
    for (k, v) in extra.as_object().unwrap() {
        request[k] = v.clone();
    }
    request
}

fn assert_collapse_like_the_oracle(before: &Value, after: &Value, name: &str, group: &str) {
    let want = &expected(name)["collapse"][group];
    assert_eq!(after["collapsedIds"], json!([group]), "{name} {group}");
    let node = nodes(after).iter().find(|n| n["id"] == group).unwrap();
    assert_eq!(node["collapsed"], json!(true));
    assert_eq!(
        node["hiddenCount"], want["hiddenCount"][group],
        "{name} {group}: hiddenCount"
    );
    assert_eq!(
        route_counts(after),
        oracle_counts(want),
        "{name} {group}: edges between the visible boxes"
    );
    let kept = assert_partition(before, after);
    assert!(!kept.is_empty(), "something is kept");
    // What the group's own children were is gone from the scene, and none of them is listed as kept.
    let inside: BTreeSet<String> = nodes(before)
        .iter()
        .filter(|n| n["parentId"] == json!(group))
        .map(|n| n["id"].as_str().unwrap().to_string())
        .collect();
    let a = bounds(after);
    assert!(inside.iter().all(|id| !a.contains_key(id)));
    assert!(inside.iter().all(|id| !kept.contains(id)));
}

/// `kept` and `moved` tell exactly what the scenes show: a box present in both is kept when it did not move, moved when it did.
fn assert_partition(before: &Value, after: &Value) -> BTreeSet<String> {
    let (b, a) = (bounds(before), bounds(after));
    let moved: BTreeSet<String> = ids(after["moved"].as_array().unwrap(), "id");
    let kept: BTreeSet<String> = after["kept"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect();
    assert!(
        after["declined"].is_null(),
        "declined: {}",
        after["declined"]
    );
    for (id, at) in &a {
        let Some(was) = b.get(id) else { continue };
        let same = (at.0 - was.0).abs() < 1e-6 && (at.1 - was.1).abs() < 1e-6;
        assert_eq!(
            same,
            kept.contains(id),
            "{id}: kept is exactly what did not move"
        );
        assert_eq!(same, !moved.contains(id), "{id}: moved is what moved");
    }
    kept
}

#[test]
fn toggle_collapses_a_group_and_keeps_the_places() {
    // Criterion 5, on the people lens.
    let before = open("byInstitution");
    let after = call(toggle_request(&before, "i1", json!({})));
    assert_eq!(after["ok"], json!(true), "{after}");
    assert_collapse_like_the_oracle(&before, &after, "byInstitution", "i1");
    // The places were kept by the local toggle (ADR 0037), not by chance.
    assert!(
        after["snapshot"]["layoutDiagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d.as_str().unwrap().starts_with("Local toggle:")),
        "{}",
        after["snapshot"]["layoutDiagnostics"]
    );
    // Versions: the revision stays, the layout version goes up, the lens version stays.
    assert_eq!(after["revision"], before["revision"]);
    assert_eq!(
        after["layoutVersion"].as_u64().unwrap(),
        before["layoutVersion"].as_u64().unwrap() + 1
    );
    assert_eq!(after["lensVersion"], before["lensVersion"]);
    // The same request gives the same answer.
    assert_eq!(after, call(toggle_request(&before, "i1", json!({}))));
    // A second toggle opens the group again. Either it says it declined and why, or it kept the places of the collapsed drawing
    // (and says what moved). It does not promise the scene before the collapse: the neighbours that closed up stay closed up
    // (A5 allows `declined`; a restore is measured in step 2, with the tolerance).
    let again = call(toggle_request(&after, "i1", json!({})));
    assert_eq!(again["ok"], json!(true), "{again}");
    assert!(again["collapsedIds"].as_array().unwrap().is_empty());
    if again["declined"].is_null() {
        assert_partition(&after, &again);
    } else {
        assert!(again["declined"].as_str().unwrap().len() > 3);
    }
    // Without `start.carry` the toggle is the engine's own: no kept, moved or declined in the answer's claim.
    let plain = call(toggle_request(&before, "i1", json!({"start": null})));
    assert_eq!(plain["ok"], json!(true), "{plain}");
    assert_eq!(plain["collapsedIds"], json!(["i1"]));
    assert!(plain["declined"].is_null());
    // The nested lens collapses a top-level group the same way.
    let nested = open("byInstitutionAndAward");
    let shut = call(toggle_request(&nested, "i2", json!({})));
    assert_eq!(shut["ok"], json!(true), "{shut}");
    assert_collapse_like_the_oracle(&nested, &shut, "byInstitutionAndAward", "i2");
}

#[test]
fn a_toggle_that_must_carry_is_refused_when_it_cannot() {
    let before = open("byInstitution");
    // "required" never answers a new layout in place of a carried one: here the local path is taken, so it answers.
    let answer = call(toggle_request(
        &before,
        "i1",
        json!({"start": {"carry": "required"}}),
    ));
    assert!(
        answer["ok"] == json!(true) || answer["error"].as_str().unwrap().contains("carry"),
        "{answer}"
    );
    // An id that is not a group of the lens is refused naming it.
    let bad = call(toggle_request(&before, "p1", json!({})));
    assert_eq!(bad["ok"], json!(false));
    assert!(bad["error"].as_str().unwrap().contains("p1"), "{bad}");
    let nope = call(toggle_request(&before, "zz", json!({})));
    assert!(nope["error"].as_str().unwrap().contains("zz"), "{nope}");
}

fn refused(mut request: Value, edit: impl FnOnce(&mut Value)) -> String {
    edit(&mut request);
    let answer = call(request);
    assert_eq!(answer["ok"], json!(false), "{answer}");
    answer["error"].as_str().unwrap().to_string()
}

#[test]
fn the_refusals_name_what_is_wrong() {
    let base = open_request("byInstitution");
    // A strategy that is not built is named, with the built ones.
    for strategy in ["radial", "force"] {
        let e = refused(base.clone(), |r| {
            r["lens"]["render"]["strategy"] = json!(strategy)
        });
        assert!(e.contains(strategy) && e.contains("layered"), "{e}");
    }
    // Lanes are bands of the layered rendering only: with another strategy both are named.
    let e = refused(base.clone(), |r| {
        r["lens"]["render"] = json!({"strategy": "organic", "as": "lanes"})
    });
    assert!(e.contains("organic") && e.contains("lanes"), "{e}");
    // `groups` and `grouping` together: give it in one place, naming both.
    let e = refused(base.clone(), |r| r["lens"]["groups"] = json!({"p1": ["x"]}));
    assert!(
        e.contains("groups") && e.contains("grouping") && e.contains("one place"),
        "{e}"
    );
    // A key the lens does not have, a relation the graph lacks, a filter that compacts.
    let e = refused(base.clone(), |r| r["lens"]["subgrph"] = json!({}));
    assert!(e.contains("subgrph"), "{e}");
    let e = refused(base.clone(), |r| {
        r["lens"]["grouping"] = json!([{"by": {"relation": "memberOf", "container": "target"}}])
    });
    assert!(e.contains("memberOf"), "{e}");
    let e = refused(base.clone(), |r| {
        r["lens"]["filter"]["compact"] = json!(true)
    });
    assert!(e.contains("compact"), "{e}");
    let e = refused(base.clone(), |r| r["lens"]["filter"]["bogus"] = json!(1));
    assert!(e.contains("bogus"), "{e}");
    // A grouping step that is not built yet, and one that is nonsense.
    let e = refused(base.clone(), |r| {
        r["lens"]["grouping"] = json!([{"by": "containment"}])
    });
    assert!(e.contains("containment"), "{e}");
    let e = refused(base.clone(), |r| {
        r["lens"]["grouping"] = json!([{"by": {"relation": "worksAt", "container": "middle"}}])
    });
    assert!(e.contains("middle"), "{e}");
    // A lens named but not given.
    let e = refused(base, |r| r["lens"] = json!("nowhere"));
    assert!(e.contains("nowhere"), "{e}");
    // Without a lens or a graph there is nothing to render.
    let e = refused(json!({"op": "lens"}), |_| {});
    assert!(!e.is_empty());
}

#[test]
fn a_named_lens_is_the_same_as_the_lens_given() {
    let by_value = open("byInstitution");
    let mut request = open_request("byInstitution");
    let def = request["lens"].take();
    request["lens"] = json!("byInstitution");
    request["lenses"] = json!({"byInstitution": def});
    assert_eq!(call(request), by_value);
}

#[test]
fn stale_requests_are_refused_naming_both_values() {
    // Criterion 9, on a snapshot: an older revision or layout version is refused, nothing applied.
    let before = open("byInstitution");
    let revision = before["revision"].as_u64().unwrap();
    let layout = before["layoutVersion"].as_u64().unwrap();
    let e = refused(toggle_request(&before, "i1", json!({})), |r| {
        r["revision"] = json!(revision + 5)
    });
    assert!(
        e.contains(&revision.to_string()) && e.contains(&(revision + 5).to_string()),
        "{e}"
    );
    let e = refused(toggle_request(&before, "i1", json!({})), |r| {
        r["layoutVersion"] = json!(layout + 2)
    });
    assert!(
        e.contains(&layout.to_string()) && e.contains(&(layout + 2).to_string()),
        "{e}"
    );
}

fn session_with_people() -> EngineSession {
    let mut session = EngineSession::new();
    let answer: Value = serde_json::from_str(&session.run(
        &json!({"op": "import", "graph": people(), "limit": 100, "layout": "defer"}).to_string(),
    ))
    .unwrap();
    assert_eq!(answer["ok"], json!(true), "{answer}");
    session
}

fn run(session: &mut EngineSession, request: Value) -> Value {
    serde_json::from_str(&session.run(&request.to_string())).unwrap()
}

#[test]
fn a_session_holds_the_lens_view_and_follows_its_source() {
    let mut session = session_with_people();
    let lens = expected("byInstitution")["lens"].clone();
    let first = run(
        &mut session,
        json!({"op": "lens", "lens": lens.clone(), "revision": 0}),
    );
    assert_eq!(first["ok"], json!(true), "{first}");
    assert_resolved_like_the_oracle(&first, "byInstitution");
    assert!(
        first.get("snapshot").is_none(),
        "a session keeps the view itself"
    );
    // The same answer as the stateless one for the same graph.
    let alone = open("byInstitution");
    assert_eq!(first["scene"], alone["scene"]);
    // Toggle in the session: the view's own layout version, the source's revision.
    let version = first["lensVersion"].as_u64().unwrap();
    let shut = run(
        &mut session,
        json!({"op": "lens", "toggle": "i1", "revision": first["revision"],
               "lensVersion": version, "layoutVersion": first["layoutVersion"], "start": {"carry": true}}),
    );
    assert_eq!(shut["ok"], json!(true), "{shut}");
    assert_collapse_like_the_oracle(&first, &shut, "byInstitution", "i1");
    // A stale lens version or layout version is refused, naming both.
    let e = run(
        &mut session,
        json!({"op": "lens", "toggle": "i2", "lensVersion": version + 3}),
    );
    assert_eq!(e["ok"], json!(false));
    assert!(e["error"]
        .as_str()
        .unwrap()
        .contains(&format!("{}", version + 3)));
    let e = run(
        &mut session,
        json!({"op": "lens", "toggle": "i2", "layoutVersion": 99}),
    );
    assert!(e["error"].as_str().unwrap().contains("99"), "{e}");
    // A request for another source revision is refused, naming both.
    let e = run(
        &mut session,
        json!({"op": "lens", "lens": lens.clone(), "revision": 6}),
    );
    assert_eq!(e["ok"], json!(false));
    assert!(e["error"].as_str().unwrap().contains('6'), "{e}");
    // The source changes: p4 now works at i2. The next `lens` shows p4 in i2 and the lens version has advanced.
    let patched = run(
        &mut session,
        json!({"op": "patch", "patch": {"edges": [{"id": "w9", "kind": "worksAt", "source": "p4", "target": "i2"}]}}),
    );
    assert_eq!(patched["ok"], json!(true), "{patched}");
    let after = run(&mut session, json!({"op": "lens", "lens": lens}));
    assert_eq!(after["ok"], json!(true), "{after}");
    let p4 = nodes(&after).iter().find(|n| n["id"] == "p4").unwrap();
    assert_eq!(p4["parentId"], json!("i2"));
    assert!(after["lensVersion"].as_u64().unwrap() > version);
    assert!(after["revision"].as_u64().unwrap() > first["revision"].as_u64().unwrap());
    // The toggle of a view behind its source is refused until the lens is asked again.
    let e = run(
        &mut session,
        json!({"op": "lens", "toggle": "i1", "revision": first["revision"]}),
    );
    assert_eq!(e["ok"], json!(false), "{e}");
}

#[test]
fn a_session_without_a_source_has_nothing_to_render() {
    let mut session = EngineSession::new();
    let e = run(
        &mut session,
        json!({"op": "lens", "lens": expected("byKind")["lens"].clone()}),
    );
    assert_eq!(e["ok"], json!(false));
    let e = run(&mut session, json!({"op": "lens", "toggle": "i1"}));
    assert_eq!(e["ok"], json!(false));
}

#[test]
fn a_lens_over_a_graph_with_containers_draws_its_own_groups_only() {
    // The members' own containers are not kept (by containment is a later step): groups of one id are one box.
    let graph = json!({"nodes": [
        {"id": "m1", "kind": "mod", "label": "m1"}, {"id": "m2", "kind": "mod", "label": "m2"},
        {"id": "a", "kind": "fn", "label": "a", "parentId": "m1"},
        {"id": "b", "kind": "fn", "label": "b", "parentId": "m2"}],
        "edges": [{"id": "e", "kind": "calls", "source": "a", "target": "b"}]});
    let lens = json!({"grouping": [{"by": "kind"}], "render": {"strategy": "layered", "as": "containers"}});
    let answer = call(json!({"op": "lens", "graph": graph, "lens": lens}));
    assert_eq!(answer["ok"], json!(true), "{answer}");
    let parents: BTreeMap<String, Value> = nodes(&answer)
        .iter()
        .map(|n| (n["id"].as_str().unwrap().to_string(), n["parentId"].clone()))
        .collect();
    assert_eq!(parents["a"], json!("kind:fn"));
    assert_eq!(parents["b"], json!("kind:fn"));
    assert_eq!(parents["m1"], json!("kind:mod"));
    assert_eq!(parents["kind:fn"], Value::Null);
}

#[test]
fn reversed_deep_and_lost_cases_match_the_oracle_and_nothing_is_dropped_silently() {
    // `container: "source"`, three levels with ids holding "/", ":" and "\", a node that is a group of one step and is grouped by
    // the next (its places are not drawn, and the answer says so), and a relation of a node to itself.
    for name in [
        "byEmployee",
        "threeLevels",
        "institutionThenCity",
        "selfRelation",
    ] {
        let answer = open(name);
        assert_resolved_like_the_oracle(&answer, name);
    }
    let lost = open("institutionThenCity");
    assert_eq!(
        lost["dropped"]["nodes"]["group node: its own places in other steps are not drawn"],
        json!(1)
    );
    // A relation of a node to itself groups nothing: the node stays a member, and its edge is an edge.
    let own = open("selfRelation");
    assert!(nodes(&own).iter().any(|n| n["id"] == "p4"));
    assert!(own["scene"]["routes"]
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["source"] == "p4" && r["target"] == "p4"));
    // The edge to an id the graph lacks and the edge with no target are counted, never drawn.
    assert_eq!(own["dropped"]["edges"]["unresolved"], json!(2));
}

#[test]
fn a_collapsed_route_stands_for_its_edges_and_merges_opposite_directions() {
    // Lifted edges of one pair of boxes are one route: `weight` counts those one way, `backWeight` those the other way. The
    // ids of the edges are not listed (the first edge's id names the route).
    let nested = open("byInstitutionAndAward");
    let route = nested["scene"]["routes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["source"] == "i1/a1" && r["target"] == "i1/a2")
        .expect("a route between the two awards' groups");
    assert_eq!(route["weight"], json!(2));
    assert_eq!(route["backWeight"], json!(1));
}

#[test]
fn a_lens_over_a_graph_with_group_ids_that_collide_names_both() {
    let graph = json!({"nodes": [
        {"id": "a", "kind": "fn", "label": "a"},
        {"id": "kind:fn", "kind": "fn", "label": "a node that has the id of the lens's group"}],
        "edges": []});
    let lens = json!({"grouping": [{"by": "kind"}], "render": {"strategy": "layered", "as": "containers"}});
    let e = refused(json!({"op": "lens", "graph": graph, "lens": lens}), |_| {});
    assert!(
        e.contains("lens") && e.matches("kind:fn").count() >= 2 && e.contains("collides"),
        "{e}"
    );
    // An id the engine keeps for its own groups.
    let graph = json!({"nodes": [{"id": "p", "kind": "x", "label": "p"}, {"id": "group:g", "kind": "y", "label": "g"}],
        "edges": [{"id": "e", "kind": "in", "source": "p", "target": "group:g"}]});
    let lens = json!({"grouping": [{"by": {"relation": "in", "container": "target"}}], "render": {"strategy": "layered", "as": "containers"}});
    let e = refused(json!({"op": "lens", "graph": graph, "lens": lens}), |_| {});
    assert!(e.contains("group:g") && e.contains("lens"), "{e}");
}

#[test]
fn a_lens_that_would_draw_too_many_boxes_is_refused_naming_the_bound() {
    // One member with many values in two steps has one place for each pair: the references multiply.
    let n = 700;
    let mut nodes = vec![json!({"id": "m", "kind": "x", "label": "m"})];
    let mut edges = Vec::new();
    for i in 0..n {
        for kind in ["a", "b"] {
            nodes.push(json!({"id": format!("{kind}{i}"), "kind": "g", "label": "g"}));
            edges.push(json!({"id": format!("e{kind}{i}"), "kind": kind, "source": "m", "target": format!("{kind}{i}")}));
        }
    }
    let by = |k: &str| json!({"by": {"relation": k, "container": "target"}});
    let lens = json!({"grouping": [by("a"), by("b")], "render": {"strategy": "layered", "as": "containers"}});
    let e = refused(
        json!({"op": "lens", "graph": {"nodes": nodes, "edges": edges}, "lens": lens}),
        |_| {},
    );
    assert!(e.contains("200000") && e.contains("references"), "{e}");
}

#[test]
fn a_stateless_toggle_takes_only_a_lens_snapshot_and_its_version() {
    let opened = open("byInstitution");
    let e = refused(toggle_request(&opened, "i1", json!({})), |r| {
        r["lensVersion"] = json!(7)
    });
    assert!(e.contains('7') && e.contains("lensVersion"), "{e}");
    // A snapshot of a host's own view is not a lens view.
    let host = call(json!({"op": "import", "graph": people(), "limit": 100}));
    let e = refused(
        json!({"op": "lens", "snapshot": host["snapshot"].clone(), "toggle": "i1"}),
        |_| {},
    );
    assert!(e.contains("not a lens"), "{e}");
}

#[test]
fn an_import_ends_the_lens_view_even_when_the_revision_is_the_same_again() {
    // B1: the second import resets the revision to 0; the old view must not answer for the new graph.
    let mut session = session_with_people();
    let lens = expected("byInstitution")["lens"].clone();
    let first = run(&mut session, json!({"op": "lens", "lens": lens}));
    assert_eq!(first["ok"], json!(true), "{first}");
    let mut other = people();
    other["nodes"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": "p9", "kind": "person", "label": "New"}));
    // Through the text path of `run` (a plain import), and through `run_value`'s own.
    for layout in [json!("defer"), json!("now")] {
        let again = run(
            &mut session,
            json!({"op": "import", "graph": other, "limit": 100, "layout": layout}),
        );
        assert_eq!(again["ok"], json!(true), "{again}");
        let e = run(
            &mut session,
            json!({"op": "lens", "toggle": "i1", "revision": 0, "lensVersion": 1, "layoutVersion": first["layoutVersion"]}),
        );
        assert_eq!(e["ok"], json!(false), "{e}");
        // Asked again, the lens shows the new graph.
        let fresh = run(
            &mut session,
            json!({"op": "lens", "lens": expected("byInstitution")["lens"].clone()}),
        );
        assert!(nodes(&fresh).iter().any(|n| n["id"] == "p9"), "{fresh}");
    }
    // A load of an exported snapshot ends it too.
    let exported = run(&mut session, json!({"op": "export"}));
    let loaded = run(
        &mut session,
        json!({"op": "load", "snapshot": exported["snapshot"].clone()}),
    );
    assert_eq!(loaded["ok"], json!(true), "{loaded}");
    let e = run(&mut session, json!({"op": "lens", "toggle": "i1"}));
    assert_eq!(e["ok"], json!(false), "{e}");
}

#[test]
fn a_changed_label_or_kind_is_a_changed_lens() {
    // S1: the signature covers what is drawn, not only the structure.
    let mut session = session_with_people();
    let lens = expected("byInstitution")["lens"].clone();
    let first = run(&mut session, json!({"op": "lens", "lens": lens.clone()}));
    let patched = run(
        &mut session,
        json!({"op": "patch", "patch": {"changeNodes": [{"id": "p4", "label": "RENAMED"}]}}),
    );
    assert_eq!(patched["ok"], json!(true), "{patched}");
    let after = run(&mut session, json!({"op": "lens", "lens": lens}));
    let p4 = nodes(&after).iter().find(|n| n["id"] == "p4").unwrap();
    assert_eq!(p4["label"], json!("RENAMED"));
    assert!(after["lensVersion"].as_u64() > first["lensVersion"].as_u64());
}

#[test]
fn requests_without_the_lens_operation_are_answered_as_before() {
    // Criterion 12: the operations of the session do not know the lens view; an import of the same graph answers the same.
    let plain = call(json!({"op": "import", "graph": people(), "limit": 100}));
    assert_eq!(plain["ok"], json!(true));
    assert!(plain["snapshot"].get("lens").is_none());
    // Defaults are omitted: the lens's options (liftEdges, local toggle) are not in a plain import.
    let options = plain["snapshot"]["options"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    assert!(!options.contains_key("liftEdges") && !options.contains_key("localToggle"));
}

// ---- step 2 (#726): lanes, collapse in one request, switching with carry ----

#[test]
fn lanes_draw_one_band_per_group_with_a_reference_in_each_further_lane() {
    // Criterion 3: the lens as lanes. One band per group of the oracle, in the oracle's order; each member in its lane; p1's
    // reference is a box in the second lane.
    for name in ["lanesByInstitution", "lanesByInstitutionAll", "lanesByKind"] {
        let answer = open(name);
        assert_resolved_like_the_oracle(&answer, name);
        assert_eq!(
            answer["render"],
            json!({"strategy": "layered", "as": "lanes", "form": "layered"}),
            "{name}"
        );
        assert!(answer["collapsedIds"].as_array().unwrap().is_empty());
        assert_eq!(
            answer["snapshot"]["geometryIssues"]
                .as_array()
                .unwrap()
                .len(),
            0,
            "{name}"
        );
        assert_eq!(
            answer,
            open(name),
            "{name}: the same request, the same answer"
        );
    }
    let answer = open("lanesByInstitution");
    assert_eq!(answer["references"][0]["id"], json!("ref:i2:p1"));
    assert_eq!(answer["references"][0]["group"], json!("i2"));
    // The transient dimension is the lens's own: the graph the host sent has none, and the lens view's graph is not the source.
    assert!(people().get("memberships").is_none());
}

#[test]
fn lanes_are_refused_where_they_cannot_be_drawn_and_a_lane_is_not_collapsed_yet() {
    let base = open_request("lanesByInstitution");
    // Two grouping steps: lanes take one (ADR 0022 has two lane dimensions, across and along the flow).
    let e = refused(base.clone(), |r| {
        r["lens"]["grouping"] = expected("byInstitutionAndAward")["lens"]["grouping"].clone()
    });
    assert!(
        e.contains("lanes") && e.contains("one grouping step") && e.contains("ADR 0022"),
        "{e}"
    );
    // Lanes of nothing.
    let e = refused(base.clone(), |r| {
        r["lens"].as_object_mut().unwrap().remove("grouping");
    });
    assert!(e.contains("lanes") && e.contains("grouping"), "{e}");
    // A lane is not collapsed until the layered pipeline can collapse one (#727).
    let lanes = open("lanesByInstitution");
    for extra in [
        json!({}),
        batch(json!("all"), "collapsed"),
        batch(json!({"depth": 0}), "collapsed"),
        batch(json!(["i1"]), "expanded"),
    ] {
        let e = refused(toggle_request(&lanes, "i1", extra.clone()), |_| {});
        assert!(e.contains("#727") && e.contains("lane"), "{extra}: {e}");
    }
}

/// The keys of a batch toggle (the shape of the general `toggle`, #727): `containers` and `to`, without `toggle`.
fn batch(containers: Value, to: &str) -> Value {
    json!({"toggle": null, "containers": containers, "to": to})
}

/// `ids` of the groups of a lens as they are toggled one by one: the deepest first to collapse, the outermost first to expand.
fn in_order(name: &str, ids: &[String], collapse: bool) -> Vec<String> {
    let groups = expected(name)["groups"].clone();
    let level = |id: &str| {
        let (mut n, mut at) = (0usize, id.to_string());
        while let Some(parent) = groups
            .as_array()
            .unwrap()
            .iter()
            .find(|g| g["id"] == json!(at))
            .and_then(|g| g["parent"].as_str())
        {
            n += 1;
            at = parent.to_string();
        }
        n
    };
    let mut out = ids.to_vec();
    out.sort_by_key(|id| {
        let l = level(id);
        (if collapse { usize::MAX - l } else { l }, id.clone())
    });
    out
}

fn strings_of(v: &Value) -> Vec<String> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect()
}

fn top_level(name: &str) -> Vec<String> {
    let mut top: Vec<String> = expected(name)["groups"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|g| g["parent"].is_null())
        .map(|g| g["id"].as_str().unwrap().to_string())
        .collect();
    top.sort();
    top
}

fn one_by_one(before: &Value, ids: &[String]) -> Value {
    let mut at = before.clone();
    for id in ids {
        at = call(toggle_request(&at, id, json!({})));
        assert_eq!(at["ok"], json!(true), "{id}: {at}");
    }
    at
}

fn assert_collapsed_like(answer: &Value, want: &Value, what: &str) {
    let closed: Vec<String> = want["closed"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect();
    let mut got: Vec<String> = answer["collapsedIds"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect();
    got.sort();
    assert_eq!(got, closed, "{what}: collapsedIds");
    for g in &closed {
        // A group inside a collapsed one is collapsed too, and not in the scene.
        let Some(node) = nodes(answer).iter().find(|n| n["id"] == json!(g)) else {
            continue;
        };
        assert_eq!(node["collapsed"], json!(true), "{what}: {g}");
        assert_eq!(
            node["hiddenCount"], want["hiddenCount"][g],
            "{what}: hiddenCount of {g}"
        );
    }
    assert_eq!(
        route_counts(answer),
        oracle_counts(want),
        "{what}: edges between the visible boxes"
    );
}

/// The answer of a toggle request in one piece equals the toggles one by one: the same scene, the same collapsed set.
fn assert_same_as_one_by_one(batch: &Value, before: &Value, ids: &[String], what: &str) {
    let slow = one_by_one(before, ids);
    // The scene carries the layout version: one request is one step, the toggles one by one are several.
    let (mut a, mut b) = (batch["scene"].clone(), slow["scene"].clone());
    a["layoutVersion"] = json!(0);
    b["layoutVersion"] = json!(0);
    assert_eq!(a, b, "{what}: scene");
    assert_eq!(
        batch["collapsedIds"], slow["collapsedIds"],
        "{what}: collapsedIds"
    );
    assert_eq!(batch["revision"], before["revision"], "{what}: revision");
    // One answer, one layout step.
    assert_eq!(
        batch["layoutVersion"].as_u64().unwrap(),
        before["layoutVersion"].as_u64().unwrap() + 1,
        "{what}: layoutVersion"
    );
}

#[test]
fn collapse_all_by_depth_and_a_list_equal_the_toggles_one_by_one() {
    // Criterion 6 (A5), in the shape of the general toggle (#727): `containers: "all" | {depth: n} | [ids]` with `to`.
    for name in ["byInstitution", "byInstitutionAndAward", "threeLevels"] {
        let before = open(name);
        let want = expected(name);
        let every = strings_of(&want["collapseAll"]["closed"]);
        let all = call(toggle_request(
            &before,
            "all",
            batch(json!("all"), "collapsed"),
        ));
        assert_eq!(all["ok"], json!(true), "{name}: {all}");
        assert_collapsed_like(&all, &want["collapseAll"], name);
        assert_same_as_one_by_one(&all, &before, &in_order(name, &every, true), name);
        // What is in the state asked for already is left: the same request again changes nothing.
        let twice = call(toggle_request(
            &all,
            "all",
            batch(json!("all"), "collapsed"),
        ));
        assert_eq!(twice["ok"], json!(true), "{name}: {twice}");
        assert_eq!(twice["layoutVersion"], all["layoutVersion"]);
        assert_eq!(twice["scene"], all["scene"]);
        assert!(twice["moved"].as_array().unwrap().is_empty());
        // The same request gives the same answer.
        assert_eq!(
            all,
            call(toggle_request(
                &before,
                "all",
                batch(json!("all"), "collapsed")
            ))
        );
        // Expand all: nothing is collapsed any more.
        let open_again = call(toggle_request(&all, "all", batch(json!("all"), "expanded")));
        assert_eq!(open_again["ok"], json!(true), "{name}: {open_again}");
        assert!(open_again["collapsedIds"].as_array().unwrap().is_empty());
        assert!(nodes(&open_again)
            .iter()
            .all(|n| n["collapsed"] != json!(true)));
        // By depth: the groups shown at level n are collapsed (the top level is 0).
        for (depth, want_depth) in want["collapseDepth"].as_object().unwrap() {
            let n: usize = depth.parse().unwrap();
            let answer = call(toggle_request(
                &before,
                "depth",
                batch(json!({"depth": n}), "collapsed"),
            ));
            assert_eq!(answer["ok"], json!(true), "{name} depth {n}: {answer}");
            assert_collapsed_like(&answer, want_depth, &format!("{name} depth {n}"));
            let level = in_order(name, &strings_of(&want_depth["closed"]), true);
            assert_same_as_one_by_one(&answer, &before, &level, &format!("{name} depth {n}"));
        }
        // A list.
        if let Some(list) = want.get("collapseList") {
            let ids = strings_of(&list["ids"]);
            let answer = call(toggle_request(
                &before,
                "ids",
                batch(json!(ids.clone()), "collapsed"),
            ));
            let ids = in_order(name, &ids, true);
            assert_eq!(answer["ok"], json!(true), "{name} list: {answer}");
            assert_collapsed_like(&answer, list, &format!("{name} list"));
            assert_same_as_one_by_one(&answer, &before, &ids, &format!("{name} list"));
        }
    }
}

#[test]
fn a_collapse_request_that_names_no_group_or_too_much_is_refused_and_changes_nothing() {
    let before = open("byInstitutionAndAward");
    let cases = [
        (
            batch(json!(["i1", "p1"]), "collapsed"),
            "p1 is not a container",
        ),
        (batch(json!("every"), "collapsed"), "containers must be"),
        (batch(json!({"depth": -1}), "collapsed"), "whole number"),
        (batch(json!([1]), "collapsed"), "list of ids"),
        (batch(json!("all"), "folded"), "needs to"),
        (json!({"toggle": null, "containers": "all"}), "needs to"),
        (
            {
                let mut both = batch(json!("all"), "collapsed");
                both["toggle"] = json!("i1");
                both
            },
            "not both",
        ),
    ];
    for (extra, needle) in cases {
        let e = refused(toggle_request(&before, "x", extra.clone()), |_| {});
        assert!(e.contains(needle), "{extra}: {e}");
    }
    // A group inside a collapsed one is not visible.
    let shut = call(toggle_request(&before, "i1", json!({})));
    let e = refused(
        toggle_request(&shut, "x", batch(json!(["i1/a1"]), "collapsed")),
        |_| {},
    );
    assert!(e.contains("i1/a1") && e.contains("not visible"), "{e}");
    // Nothing named, or only what is in the state asked for: the answer is the view as it was.
    for extra in [
        batch(json!([]), "collapsed"),
        batch(json!(["i1", "i1"]), "expanded"),
        batch(json!({"depth": 9}), "collapsed"),
    ] {
        let same = call(toggle_request(&before, "x", extra.clone()));
        assert_eq!(same["ok"], json!(true), "{extra}: {same}");
        assert_eq!(same["layoutVersion"], before["layoutVersion"], "{extra}");
        assert_eq!(same["scene"], before["scene"], "{extra}");
    }
}

#[test]
fn collapse_all_in_a_session_is_the_same_scene() {
    let mut session = session_with_people();
    let lens = expected("byInstitutionAndAward")["lens"].clone();
    let opened = run(&mut session, json!({"op": "lens", "lens": lens}));
    assert_eq!(opened["ok"], json!(true), "{opened}");
    let all = run(
        &mut session,
        json!({"op": "lens", "containers": "all", "to": "collapsed", "start": {"carry": true},
               "lensVersion": opened["lensVersion"], "layoutVersion": opened["layoutVersion"]}),
    );
    assert_eq!(all["ok"], json!(true), "{all}");
    assert_collapsed_like(
        &all,
        &expected("byInstitutionAndAward")["collapseAll"],
        "session",
    );
    let stateless = call(toggle_request(
        &open("byInstitutionAndAward"),
        "all",
        batch(json!("all"), "collapsed"),
    ));
    assert_eq!(all["scene"], stateless["scene"]);
}

const TOLERANCE: f64 = 1.0;

fn switch_request(from: &Value, to: &str) -> Value {
    json!({"op": "lens", "graph": people(), "lens": expected(to)["lens"].clone(),
        "snapshot": from["snapshot"].clone(), "revision": from["revision"],
        "layoutVersion": from["layoutVersion"],
        "start": {"carry": {"tolerance": TOLERANCE}}})
}

fn sorted_strings(v: &Value) -> Vec<String> {
    let mut out: Vec<String> = v
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s.as_str().unwrap().to_string())
        .collect();
    out.sort();
    out
}

/// What a switch says of the boxes: the oracle's shared, added and removed ids; `kept` and `moved` are exactly the shared boxes
/// split by the tolerance, measured on the two scenes.
fn assert_switch_like_the_oracle(before: &Value, after: &Value, key: &str) {
    let sw = &expected("switch")[key];
    assert_eq!(after["ok"], json!(true), "{key}: {after}");
    assert_resolved_like_the_oracle(after, sw["to"].as_str().unwrap());
    assert_eq!(
        sorted_strings(&after["added"]),
        sorted_strings(&sw["added"]),
        "{key}: added"
    );
    assert_eq!(
        sorted_strings(&after["removed"]),
        sorted_strings(&sw["removed"]),
        "{key}: removed"
    );
    let mut listed = sorted_strings(&after["kept"]);
    listed.extend(ids(after["moved"].as_array().unwrap(), "id"));
    listed.sort();
    assert_eq!(
        listed,
        sorted_strings(&sw["shared"]),
        "{key}: kept and moved are the shared boxes"
    );
    let (b, a) = (bounds(before), bounds(after));
    for id in sorted_strings(&after["kept"]) {
        assert!(
            (a[&id].0 - b[&id].0).abs() <= TOLERANCE && (a[&id].1 - b[&id].1).abs() <= TOLERANCE,
            "{key}: {id} is listed as kept but moved"
        );
    }
    for m in after["moved"].as_array().unwrap() {
        let id = m["id"].as_str().unwrap();
        let (dx, dy) = (a[id].0 - b[id].0, a[id].1 - b[id].1);
        assert!(
            dx.abs() > TOLERANCE || dy.abs() > TOLERANCE,
            "{key}: {id} is listed as moved but did not"
        );
        assert!(
            (m["dx"].as_f64().unwrap() - dx).abs() < 1e-2
                && (m["dy"].as_f64().unwrap() - dy).abs() < 1e-2
        );
    }
}

#[test]
fn switching_the_grouping_or_the_filter_keeps_the_places_it_reports() {
    // Criterion 7: only `grouping` or only `filter` changed, `start: {carry: true}`: every box in both drawings keeps its place
    // within the tolerance or is listed as moved; what is in one only is added or removed (the oracle's sets).
    let mut table = Vec::new();
    for key in expected("switch").as_object().unwrap().keys() {
        let sw = &expected("switch")[key];
        let before = open(sw["from"].as_str().unwrap());
        let after = call(switch_request(&before, sw["to"].as_str().unwrap()));
        assert_switch_like_the_oracle(&before, &after, key);
        assert!(after["declined"].is_null(), "{key}: {}", after["declined"]);
        let (k, m) = (
            after["kept"].as_array().unwrap().len(),
            after["moved"].as_array().unwrap().len(),
        );
        table.push(format!("{key}: kept {k} of {}", k + m));
        // The same request gives the same answer.
        assert_eq!(
            after,
            call(switch_request(&before, sw["to"].as_str().unwrap()))
        );
    }
    eprintln!("{}", table.join("\n"));
    // A filter that only adds members leaves every box where it was (the pins hold them; the added boxes are placed around them).
    let before = open("byInstitution");
    let after = call(switch_request(&before, "byInstitutionAll"));
    assert!(
        after["moved"].as_array().unwrap().is_empty(),
        "{}",
        after["moved"]
    );
    // Without `start.carry` the switch is a new layout: no kept, no moved.
    let mut plain = switch_request(&before, "byInstitutionNoKnows");
    plain.as_object_mut().unwrap().remove("start");
    let plain = call(plain);
    assert_eq!(plain["ok"], json!(true), "{plain}");
    assert!(plain["kept"].is_null() && plain["moved"].is_null());
    assert_resolved_like_the_oracle(&plain, "byInstitutionNoKnows");
    // A different form (containers to lanes) cannot keep places by the local path: the answer says so, or the request is refused
    // when the carry was required.
    let lanes = call(switch_request(&before, "lanesByInstitution"));
    assert_eq!(lanes["ok"], json!(true), "{lanes}");
    assert!(
        lanes["declined"].as_str().unwrap().contains("lanes"),
        "{lanes}"
    );
    assert_resolved_like_the_oracle(&lanes, "lanesByInstitution");
    let mut required = switch_request(&before, "lanesByInstitution");
    required["start"] = json!({"carry": "required"});
    let e = refused(required, |_| {});
    assert!(e.contains("carry") && e.contains("lanes"), "{e}");
}

#[test]
fn a_session_switches_its_lens_view_and_reports_what_it_kept() {
    let mut session = session_with_people();
    let first = run(
        &mut session,
        json!({"op": "lens", "lens": expected("byInstitution")["lens"].clone()}),
    );
    assert_eq!(first["ok"], json!(true), "{first}");
    assert_eq!(first["lensVersion"], json!(1));
    let second = run(
        &mut session,
        json!({"op": "lens", "lens": expected("byInstitutionAll")["lens"].clone(),
               "start": {"carry": {"tolerance": TOLERANCE}}}),
    );
    assert_eq!(second["ok"], json!(true), "{second}");
    assert_eq!(second["lensVersion"], json!(2));
    assert_resolved_like_the_oracle(&second, "byInstitutionAll");
    assert!(
        second["moved"].as_array().unwrap().is_empty(),
        "{}",
        second["moved"]
    );
    assert_eq!(
        second["kept"].as_array().unwrap().len(),
        nodes(&first).len()
    );
    // A lens with a grouping switched, lanes to lanes.
    let lanes = run(
        &mut session,
        json!({"op": "lens", "lens": expected("lanesByInstitution")["lens"].clone(),
               "start": {"carry": true}}),
    );
    assert_eq!(lanes["ok"], json!(true), "{lanes}");
    assert_resolved_like_the_oracle(&lanes, "lanesByInstitution");
    let switched = run(
        &mut session,
        json!({"op": "lens", "lens": expected("lanesByKind")["lens"].clone(),
               "start": {"carry": true}}),
    );
    assert_eq!(switched["ok"], json!(true), "{switched}");
    assert_eq!(switched["lensVersion"], json!(4));
    assert_resolved_like_the_oracle(&switched, "lanesByKind");
    assert!(switched["kept"].is_array() && switched["moved"].is_array());
    // Asking for the lens that is open again changes nothing (and, with carry, says every box was kept).
    let again = run(
        &mut session,
        json!({"op": "lens", "lens": expected("lanesByKind")["lens"].clone(),
               "start": {"carry": true}}),
    );
    assert_eq!(again["lensVersion"], json!(4));
    assert!(again["moved"].as_array().unwrap().is_empty());
}

#[test]
fn a_switch_built_on_an_older_view_is_refused_naming_both_versions() {
    let mut session = session_with_people();
    let lens = |name: &str| expected(name)["lens"].clone();
    let first = run(
        &mut session,
        json!({"op": "lens", "lens": lens("byInstitution")}),
    );
    assert_eq!(first["lensVersion"], json!(1));
    for name in ["byInstitutionAll", "byInstitutionNoKnows"] {
        let next = run(
            &mut session,
            json!({"op": "lens", "lens": lens(name), "start": {"carry": true}}),
        );
        assert_eq!(next["ok"], json!(true), "{next}");
    }
    // The view is at lensVersion 3: a request that saw 2 is refused, nothing applied.
    let stale = run(
        &mut session,
        json!({"op": "lens", "lens": lens("byInstitutionAndAward"), "lensVersion": 2, "start": {"carry": true}}),
    );
    assert_eq!(stale["ok"], json!(false), "{stale}");
    let e = stale["error"].as_str().unwrap();
    assert!(
        e.contains('2') && e.contains('3') && e.contains("lensVersion"),
        "{e}"
    );
    let stale = run(
        &mut session,
        json!({"op": "lens", "lens": lens("byInstitutionAndAward"), "layoutVersion": 999}),
    );
    assert!(
        stale["error"]
            .as_str()
            .unwrap()
            .contains("layoutVersion 999"),
        "{stale}"
    );
    let still = run(
        &mut session,
        json!({"op": "lens", "lens": lens("byInstitutionNoKnows")}),
    );
    assert_eq!(still["lensVersion"], json!(3));
    // A stale source revision is refused also when the lens is the open one.
    let e = run(
        &mut session,
        json!({"op": "lens", "lens": lens("byInstitutionNoKnows"), "revision": 99}),
    );
    assert!(e["error"].as_str().unwrap().contains("99"), "{e}");
}

#[test]
fn the_same_lens_again_keeps_every_box_even_when_carry_is_required() {
    let mut session = session_with_people();
    let lens = expected("byInstitution")["lens"].clone();
    let first = run(&mut session, json!({"op": "lens", "lens": lens}));
    let again = run(
        &mut session,
        json!({"op": "lens", "lens": lens, "start": {"carry": "required"}}),
    );
    assert_eq!(again["ok"], json!(true), "{again}");
    assert_eq!(again["lensVersion"], first["lensVersion"]);
    assert!(again["moved"].as_array().unwrap().is_empty());
    assert!(again["declined"].is_null());
    assert_eq!(again["kept"].as_array().unwrap().len(), nodes(&first).len());
}

#[test]
fn a_group_that_was_collapsed_is_reported_moved_not_kept_when_the_switch_opens_it() {
    let before = open("byInstitution");
    let shut = call(toggle_request(&before, "i1", json!({})));
    assert_eq!(shut["collapsedIds"], json!(["i1"]));
    let after = call(switch_request(&shut, "byInstitutionAll"));
    assert_eq!(after["ok"], json!(true), "{after}");
    assert!(after["collapsedIds"].as_array().unwrap().is_empty());
    assert!(!sorted_strings(&after["kept"]).contains(&"i1".to_string()));
    assert!(ids(after["moved"].as_array().unwrap(), "id").contains("i1"));
    // Its children were not drawn before: they are added, with no pin from the closed box.
    assert!(sorted_strings(&after["added"]).contains(&"p1".to_string()));
}

#[test]
fn a_single_id_inside_a_collapsed_group_is_not_visible_and_a_toggle_is_not_a_switch() {
    let nested = open("byInstitutionAndAward");
    let shut = call(toggle_request(&nested, "i1", json!({})));
    let e = refused(toggle_request(&shut, "i1/a1", json!({})), |_| {});
    assert!(e.contains("Container i1/a1 is not visible"), "{e}");
    // A snapshot toggled and switched in one request is refused.
    let mut both = toggle_request(&nested, "i1", json!({}));
    both["lens"] = expected("byInstitution")["lens"].clone();
    let e = refused(both, |_| {});
    assert!(e.contains("not both"), "{e}");
}

/// ADR 0055 L2 (#726, criterion 5): a regroup says which containers are new and which left, by the oracle's two group trees.
fn assert_containers_reported_like_the_oracle(after: &Value, key: &str) {
    let sw = &expected("switch")[key];
    let c = &after["containers"];
    let form = expected(sw["to"].as_str().unwrap())["lens"]["render"]["as"].clone();
    assert_eq!(c["kind"], form, "{key}: the form of the groups");
    let added: Vec<(String, Value)> = c["added"]
        .as_array()
        .unwrap_or_else(|| panic!("{key}: no containers.added in {after}"))
        .iter()
        .map(|a| (a["id"].as_str().unwrap().to_string(), a["placed"].clone()))
        .collect();
    let mut added_ids: Vec<String> = added.iter().map(|(i, _)| i.clone()).collect();
    added_ids.sort();
    assert_eq!(
        added_ids,
        sorted_strings(&sw["groupsAdded"]),
        "{key}: new containers"
    );
    assert!(
        added.iter().all(|(_, p)| *p == json!("new")),
        "{key}: {added:?}"
    );
    assert_eq!(
        sorted_strings(&c["removed"]),
        sorted_strings(&sw["groupsRemoved"]),
        "{key}: dropped containers"
    );
    // Every leaf both drawings share keeps its place or is listed as moved with a cause.
    for m in after["moved"].as_array().unwrap() {
        assert!(m["cause"].is_string(), "{key}: a move without a cause: {m}");
    }
}

#[test]
fn a_regroup_reports_the_containers_that_are_new_and_those_that_left() {
    for key in [
        "byKind->byInstitution",
        "byInstitution->byKind",
        "byKind->byInstitutionAndAward",
        "byInstitution->byKindThenInstitution",
        "byInstitution->byInstitutionAndAward",
        "byInstitution->byInstitutionAll",
        "lanesByInstitution->lanesByKind",
        "lanesByInstitution->lanesByInstitutionAll",
    ] {
        let sw = &expected("switch")[key];
        let before = open(sw["from"].as_str().unwrap());
        let after = call(switch_request(&before, sw["to"].as_str().unwrap()));
        assert_switch_like_the_oracle(&before, &after, key);
        assert_containers_reported_like_the_oracle(&after, key);
    }
    // Without start.carry the answer has no report, and so no containers key.
    let before = open("byKind");
    let mut plain = switch_request(&before, "byInstitution");
    plain.as_object_mut().unwrap().remove("start");
    assert!(call(plain).get("containers").is_none());
    // In a session, with `start: {carry: true}`.
    let mut session = session_with_people();
    let first = run(
        &mut session,
        json!({"op": "lens", "lens": expected("byKind")["lens"].clone()}),
    );
    assert_eq!(first["ok"], json!(true), "{first}");
    assert!(first.get("containers").is_none());
    let second = run(
        &mut session,
        json!({"op": "lens", "lens": expected("byInstitution")["lens"].clone(), "start": {"carry": true}}),
    );
    assert_eq!(second["ok"], json!(true), "{second}");
    assert_containers_reported_like_the_oracle(&second, "byKind->byInstitution");
    // The same lens again: nothing is new and nothing left.
    let same = run(
        &mut session,
        json!({"op": "lens", "lens": expected("byInstitution")["lens"].clone(), "start": {"carry": true}}),
    );
    assert_eq!(
        same["containers"],
        json!({"kind": "containers", "added": [], "removed": []})
    );
}
