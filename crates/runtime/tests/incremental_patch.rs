//! `incrementalPatch` (provisional, #257, ADR 0029 B): a patch into a view that does not abstract keeps the places of what it
//! does not touch, places the new nodes inside their containers, and says in `layoutDiagnostics` whether the local path ran.
use arqlet_runtime::dispatch;
use serde_json::{json, Value};
use std::collections::BTreeMap;

const LOCAL: &str = "incrementalPatch: local";
const FULL: &str = "incrementalPatch: full layout";

fn call(request: Value) -> Value {
    serde_json::from_str(&dispatch(&request.to_string())).unwrap()
}

fn ok(response: Value) -> Value {
    assert_eq!(response["ok"], true, "{response}");
    response["snapshot"].clone()
}

fn patch(snapshot: &Value, patch: Value, extra: Value) -> Value {
    let mut r = json!({"op": "patch", "snapshot": snapshot, "patch": patch,
        "expectedRevision": snapshot["revision"], "expectedLayoutVersion": snapshot["layoutVersion"]});
    for (k, v) in extra.as_object().unwrap() {
        r[k] = v.clone();
    }
    call(r)
}

/// Twelve containers of six children each in an organic view: a ring inside each container, and one edge from each
/// container's first child to the next container's second child.
fn view() -> Value {
    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    for c in 0..12 {
        nodes.push(json!({"id": format!("c{c}"), "kind": "group", "label": format!("c{c}")}));
        for f in 0..6 {
            nodes.push(json!({"id": format!("c{c}f{f}"), "kind": "file", "label": format!("f{f}"), "parentId": format!("c{c}")}));
            edges.push(json!({"id": format!("in{c}-{f}"), "kind": "calls", "source": format!("c{c}f{f}"), "target": format!("c{c}f{}", (f + 1) % 6)}));
        }
        edges.push(json!({"id": format!("x{c}"), "kind": "calls", "source": format!("c{c}f0"), "target": format!("c{}f1", (c + 1) % 12)}));
    }
    json!({"nodes": nodes, "edges": edges, "defaultStrategy": "organic"})
}

fn import(options: Value) -> Value {
    ok(call(
        json!({"op": "import", "graph": view(), "limit": 1000, "options": options}),
    ))
}

/// Two new files in `c3` with edges to its files and to another container.
fn small() -> Value {
    json!({"nodes": [
        {"id": "n1", "kind": "file", "label": "n1", "parentId": "c3"},
        {"id": "n2", "kind": "file", "label": "n2", "parentId": "c3"}],
    "edges": [
        {"id": "ne1", "kind": "calls", "source": "n1", "target": "c3f2"},
        {"id": "ne2", "kind": "calls", "source": "c3f4", "target": "n2"},
        {"id": "ne3", "kind": "calls", "source": "n1", "target": "n2"},
        {"id": "ne4", "kind": "calls", "source": "n2", "target": "c7f3"}]})
}

fn diagnostics(s: &Value) -> Vec<String> {
    s["layoutDiagnostics"]
        .as_array()
        .map(|a| a.iter().map(|d| d.as_str().unwrap().to_string()).collect())
        .unwrap_or_default()
}

fn took(s: &Value, what: &str) -> bool {
    diagnostics(s).iter().any(|d| d.starts_with(what))
}

fn rect(s: &Value, id: &str) -> [f64; 4] {
    let b = &s["boxes"][id];
    ["x", "y", "width", "height"]
        .map(|k| b[k].as_f64().unwrap_or_else(|| panic!("{id} has no box")))
}

/// The box of a node in absolute coordinates.
fn absolute(s: &Value, id: &str) -> [f64; 4] {
    let parents: BTreeMap<&str, Option<&str>> = s["graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| (n["id"].as_str().unwrap(), n["parentId"].as_str()))
        .collect();
    let mut r = rect(s, id);
    let mut at = parents[id];
    while let Some(p) = at {
        let q = rect(s, p);
        r[0] += q[0];
        r[1] += q[1];
        at = parents[p];
    }
    r
}

#[test]
fn a_small_patch_keeps_what_it_does_not_touch_and_places_new_nodes_inside_their_container() {
    let before = import(json!({"incrementalPatch": true}));
    let after = ok(patch(&before, small(), json!({})));
    assert!(took(&after, LOCAL), "{:?}", diagnostics(&after));
    // Every node of the earlier drawing keeps its box, bit for bit, except c3 (it grew) and the containers it pushed aside,
    // which keep their size: boxes are relative to the parent, so the content of a pushed container moves with it. The old
    // files of c3 stay where they were.
    for n in before["graph"]["nodes"].as_array().unwrap() {
        let id = n["id"].as_str().unwrap();
        if id == "c3" {
            continue;
        }
        if n["parentId"].is_null() {
            let (b, a) = (rect(&before, id), rect(&after, id));
            assert_eq!(b[2..], a[2..], "{id} changed its size");
        } else {
            assert_eq!(before["boxes"][id], after["boxes"][id], "{id} moved");
        }
    }
    // The new nodes lie inside c3 (relative coordinates inside its box), clear of their siblings.
    let c3 = rect(&after, "c3");
    let siblings: Vec<String> = (0..6)
        .map(|f| format!("c3f{f}"))
        .chain(["n1".to_string(), "n2".to_string()])
        .collect();
    for id in ["n1", "n2"] {
        let r = rect(&after, id);
        assert!(
            r[0] >= 0. && r[1] >= 0. && r[0] + r[2] <= c3[2] + 1e-9 && r[1] + r[3] <= c3[3] + 1e-9,
            "{id} outside c3"
        );
    }
    for (i, a) in siblings.iter().enumerate() {
        for b in &siblings[i + 1..] {
            let (p, q) = (rect(&after, a), rect(&after, b));
            let apart = p[0] + p[2] <= q[0]
                || q[0] + q[2] <= p[0]
                || p[1] + p[3] <= q[1]
                || q[1] + q[3] <= p[1];
            assert!(apart, "{a} and {b} overlap");
        }
    }
    // No two containers overlap after c3 grew.
    let tops: Vec<String> = (0..12).map(|c| format!("c{c}")).collect();
    for (i, a) in tops.iter().enumerate() {
        for b in &tops[i + 1..] {
            let (p, q) = (rect(&after, a), rect(&after, b));
            let apart = p[0] + p[2] <= q[0]
                || q[0] + q[2] <= p[0]
                || p[1] + p[3] <= q[1]
                || q[1] + q[3] <= p[1];
            assert!(apart, "{a} and {b} overlap");
        }
    }
    // Every edge is drawn in its logical direction: the route starts at the source and ends at the target.
    let routes: BTreeMap<&str, &Value> = after["routes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| (r["id"].as_str().unwrap(), r))
        .collect();
    for e in after["graph"]["edges"].as_array().unwrap() {
        let route = routes
            .get(e["id"].as_str().unwrap())
            .unwrap_or_else(|| panic!("no route for {e}"));
        let points = route["points"].as_array().unwrap();
        let near = |p: &Value, id: &str| {
            let r = absolute(&after, id);
            let (x, y) = (p["x"].as_f64().unwrap(), p["y"].as_f64().unwrap());
            x >= r[0] - 2. && x <= r[0] + r[2] + 2. && y >= r[1] - 2. && y <= r[1] + r[3] + 2.
        };
        assert!(
            near(&points[0], e["source"].as_str().unwrap()),
            "{} does not start at its source",
            e["id"]
        );
        assert!(
            near(points.last().unwrap(), e["target"].as_str().unwrap()),
            "{} does not end at its target",
            e["id"]
        );
    }
    assert_eq!(after["revision"], before["revision"].as_u64().unwrap() + 1);
    assert_eq!(after["baseRevision"], before["revision"]);
}

#[test]
fn a_patch_that_brings_much_of_the_view_is_laid_out_in_full() {
    let before = import(json!({"incrementalPatch": true}));
    let nodes: Vec<Value> = (0..30)
        .map(|k| json!({"id": format!("m{k}"), "kind": "file", "label": format!("m{k}"), "parentId": format!("c{}", k % 4)}))
        .collect();
    let edges: Vec<Value> = (0..30)
        .map(|k| json!({"id": format!("me{k}"), "kind": "calls", "source": format!("m{k}"), "target": format!("c{}f0", (k + 5) % 12)}))
        .collect();
    let after = ok(patch(
        &before,
        json!({"nodes": nodes, "edges": edges}),
        json!({}),
    ));
    assert!(took(&after, FULL), "{:?}", diagnostics(&after));
    assert!(!took(&after, LOCAL));
    // A new container with its content is laid out in full too.
    let with_container = json!({"nodes": [
        {"id": "g", "kind": "group", "label": "g"},
        {"id": "g1", "kind": "file", "label": "g1", "parentId": "g"}], "edges": []});
    let after = ok(patch(&before, with_container, json!({})));
    assert!(took(&after, FULL), "{:?}", diagnostics(&after));
}

#[test]
fn without_the_option_a_patch_is_laid_out_as_before() {
    let off = import(json!({}));
    assert!(off["options"].get("incrementalPatch").is_none());
    let after = ok(patch(&off, small(), json!({})));
    assert!(after["options"].get("incrementalPatch").is_none());
    assert!(diagnostics(&after)
        .iter()
        .all(|d| !d.starts_with("incrementalPatch")));
    // The option off written out is the option omitted.
    let explicit = import(json!({"incrementalPatch": false}));
    assert_eq!(off, explicit);
    assert_eq!(after, ok(patch(&explicit, small(), json!({}))));
}

/// The layout of one view runs serially, so the answer cannot depend on `threads`; this only checks that the request's field
/// does not leak into the local path.
#[test]
fn the_threads_of_the_request_do_not_reach_the_local_patch() {
    let before = import(json!({"incrementalPatch": true}));
    let one = ok(patch(&before, small(), json!({"threads": 1})));
    let four = ok(patch(&before, small(), json!({"threads": 4})));
    assert!(took(&one, LOCAL));
    assert_eq!(one, four);
}

#[test]
fn a_stale_revision_is_refused() {
    let before = import(json!({"incrementalPatch": true}));
    let after = ok(patch(&before, small(), json!({})));
    let stale = call(
        json!({"op": "patch", "snapshot": after, "patch": small_second(),
        "expectedRevision": before["revision"], "expectedLayoutVersion": after["layoutVersion"]}),
    );
    assert_eq!(stale["ok"], false);
    assert!(
        stale["error"].as_str().unwrap().contains("Stale"),
        "{stale}"
    );
    let stale = call(
        json!({"op": "patch", "snapshot": after, "patch": small_second(),
        "expectedRevision": after["revision"], "expectedLayoutVersion": before["layoutVersion"]}),
    );
    assert_eq!(stale["ok"], false);
}

fn small_second() -> Value {
    json!({"nodes": [{"id": "z1", "kind": "file", "label": "z1", "parentId": "c5"}], "edges": []})
}

#[test]
fn a_patch_of_edges_only_keeps_every_box() {
    let before = import(json!({"incrementalPatch": true}));
    let after = ok(patch(
        &before,
        json!({"edges": [{"id": "late", "kind": "calls", "source": "c1f2", "target": "c2f3"}]}),
        json!({}),
    ));
    assert!(took(&after, LOCAL), "{:?}", diagnostics(&after));
    // Held to rounding (the places pass through the frame of their area), as for a patch without the option.
    for (id, b) in before["boxes"].as_object().unwrap() {
        for k in ["x", "y", "width", "height"] {
            let (p, q) = (
                after["boxes"][id][k].as_f64().unwrap(),
                b[k].as_f64().unwrap(),
            );
            assert!((p - q).abs() < 1e-6, "{id}.{k}: {q} -> {p}");
        }
    }
}

/// Sibling boxes under one parent that overlap, over the whole view.
fn overlaps(s: &Value) -> Vec<String> {
    let mut by_parent: BTreeMap<String, Vec<(&str, [f64; 4])>> = BTreeMap::new();
    for n in s["graph"]["nodes"].as_array().unwrap() {
        let id = n["id"].as_str().unwrap();
        by_parent
            .entry(n["parentId"].as_str().unwrap_or("").to_string())
            .or_default()
            .push((id, rect(s, id)));
    }
    let mut out = Vec::new();
    for list in by_parent.values() {
        for (i, (a, p)) in list.iter().enumerate() {
            for (b, q) in &list[i + 1..] {
                let apart = p[0] + p[2] <= q[0] + 1e-6
                    || q[0] + q[2] <= p[0] + 1e-6
                    || p[1] + p[3] <= q[1] + 1e-6
                    || q[1] + q[3] <= p[1] + 1e-6;
                if !apart {
                    out.push(format!("{a} {b}"));
                }
            }
        }
    }
    out
}

/// Four groups, each of three subgroups of four files; every file calls the next one and one file of the next subgroup.
fn nested() -> Value {
    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    for g in 0..4 {
        nodes.push(json!({"id": format!("g{g}"), "kind": "group", "label": format!("g{g}")}));
        for s in 0..3 {
            nodes.push(json!({"id": format!("g{g}s{s}"), "kind": "group", "label": format!("s{s}"), "parentId": format!("g{g}")}));
            for f in 0..4 {
                nodes.push(json!({"id": format!("g{g}s{s}f{f}"), "kind": "file", "label": format!("f{f}"), "parentId": format!("g{g}s{s}")}));
                edges.push(json!({"id": format!("i{g}{s}{f}"), "kind": "calls", "source": format!("g{g}s{s}f{f}"), "target": format!("g{g}s{s}f{}", (f + 1) % 4)}));
            }
            edges.push(json!({"id": format!("x{g}{s}"), "kind": "calls", "source": format!("g{g}s{s}f0"), "target": format!("g{g}s{}f1", (s + 1) % 3)}));
        }
        edges.push(json!({"id": format!("y{g}"), "kind": "calls", "source": format!("g{g}s0f2"), "target": format!("g{}s1f3", (g + 1) % 4)}));
    }
    json!({"nodes": nodes, "edges": edges, "defaultStrategy": "organic"})
}

#[test]
fn a_patch_into_a_nested_organic_area_pushes_through_the_chain_of_containers() {
    let before = ok(call(
        json!({"op": "import", "graph": nested(), "limit": 1000, "options": {"incrementalPatch": true}}),
    ));
    assert!(overlaps(&before).is_empty());
    let nodes: Vec<Value> = (0..6)
        .map(|k| json!({"id": format!("new{k}"), "kind": "file", "label": format!("new{k}"), "parentId": "g1s1"}))
        .collect();
    let edges: Vec<Value> = (0..6)
        .map(|k| json!({"id": format!("ne{k}"), "kind": "calls", "source": format!("new{k}"), "target": format!("g1s1f{}", k % 4)}))
        .collect();
    let after = ok(patch(
        &before,
        json!({"nodes": nodes, "edges": edges}),
        json!({}),
    ));
    assert!(took(&after, LOCAL), "{:?}", diagnostics(&after));
    assert_eq!(overlaps(&after), Vec::<String>::new());
    // The chain g1s1, g1 may grow; the other subgroups of g1 and the other groups keep their size, and what lies inside a
    // container that was not placed again keeps its box bit for bit.
    let chain = ["g1s1", "g1"];
    for n in before["graph"]["nodes"].as_array().unwrap() {
        let id = n["id"].as_str().unwrap();
        let parent = n["parentId"].as_str();
        if chain.contains(&id) {
            let (b, a) = (rect(&before, id), rect(&after, id));
            assert!(a[2] >= b[2] - 1e-9 && a[3] >= b[3] - 1e-9, "{id} shrank");
        } else {
            let (b, a) = (rect(&before, id), rect(&after, id));
            assert_eq!(b[2..], a[2..], "{id} changed its size");
            if parent.is_some_and(|p| !chain.contains(&p)) {
                assert_eq!(
                    before["boxes"][id], after["boxes"][id],
                    "{id} moved inside its container"
                );
            }
        }
    }
    // The new files lie inside g1s1, which lies inside g1.
    let (s, g) = (rect(&after, "g1s1"), rect(&after, "g1"));
    for k in 0..6 {
        let r = rect(&after, &format!("new{k}"));
        assert!(
            r[0] + r[2] <= s[2] + 1e-9 && r[1] + r[3] <= s[3] + 1e-9,
            "new{k} outside g1s1"
        );
    }
    assert!(
        s[0] + s[2] <= g[2] + 1e-9 && s[1] + s[3] <= g[3] + 1e-9,
        "g1s1 outside g1"
    );
}

#[test]
fn add_and_other_edits_do_not_take_the_incremental_path_whatever_the_option_says() {
    // A layered view (the root is ranked): `add` with the option in the snapshot lays out as without it.
    let layered = {
        let mut g = view();
        g.as_object_mut().unwrap().remove("defaultStrategy");
        g
    };
    for graph in [layered, view()] {
        let with = ok(call(
            json!({"op": "import", "graph": graph, "limit": 1000, "options": {"incrementalPatch": true}}),
        ));
        let without = ok(call(json!({"op": "import", "graph": graph, "limit": 1000})));
        assert_eq!(with["boxes"], without["boxes"]);
        let one = |s: &Value| {
            ok(call(
                json!({"op": "add", "snapshot": s, "expectedRevision": s["revision"], "sourceId": "c3f2", "label": "x"}),
            ))
        };
        let (a, b) = (one(&with), one(&without));
        assert_eq!(a["boxes"], b["boxes"], "add depends on the option");
        assert_eq!(a["routes"], b["routes"], "add depends on the option");
        assert!(diagnostics(&a)
            .iter()
            .all(|d| !d.starts_with("incrementalPatch")));
    }
}

/// FNV-1a over the bytes of an answer, computed in `u64`.
fn fingerprint(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// The answers of origin/main at the merge (8a0a1c3, the option off) to these requests, recorded with its
/// `layout-command`: a patch with the option off, or omitted, is the patch of main, byte for byte. Main's engine
/// version was 0.10.0 then and is part of every answer; it is put back before the fingerprint is taken, so a release
/// that raises the version does not change what is compared. The organic and bus mesh goldens were recorded again for #1062:
/// two routes of the organic patch and three tap routes of the bus mesh ran back between facing ports, and twelve staircases
/// between ports a stub apart became a Z (the boxes and all other routes are the same).
#[test]
fn without_the_option_the_answer_is_the_one_main_gives() {
    let layered = {
        let mut g = view();
        g.as_object_mut().unwrap().remove("defaultStrategy");
        g
    };
    let (mesh, mesh_options) = super::graph_patch::bus_mesh(20, 5, true, "lines", None);
    let cases: Vec<(&str, Value, Value, Value, u64)> = vec![
        ("organic", view(), json!({}), small(), GOLDEN[0]),
        ("layered", layered, json!({}), small(), GOLDEN[1]),
        (
            "bus mesh",
            mesh,
            mesh_options,
            json!({"edges": []}),
            GOLDEN[2],
        ),
    ];
    for (name, graph, options, change, golden) in cases {
        let before = ok(call(
            json!({"op": "import", "graph": graph, "limit": 1000, "options": options}),
        ));
        let change = if change["edges"] == json!([]) {
            json!({"nodes": [{"id": "z", "kind": "unit", "label": "z"}], "edges": []})
        } else {
            change
        };
        let mut request = json!({"op": "patch", "snapshot": before, "patch": change,
            "expectedRevision": before["revision"], "expectedLayoutVersion": before["layoutVersion"]});
        let original = request.to_string();
        let text = dispatch(&original);
        // The same request with the option written out as off.
        request["snapshot"]["options"]["incrementalPatch"] = json!(false);
        assert_eq!(
            text,
            dispatch(&request.to_string()),
            "{name}: off differs from omitted"
        );
        if golden != 0 {
            assert_eq!(
                fingerprint(&text.replace(arqlet_model::ENGINE_VERSION, "0.10.0")),
                golden,
                "{name}: the answer differs from main's"
            );
        } else {
            eprintln!(
                "GOLDEN {name} {} {original}",
                fingerprint(&text.replace(arqlet_model::ENGINE_VERSION, "0.10.0"))
            );
        }
    }
}

/// A drill-down of two files into one container of an organic bus view whose local result runs routes through nodes (found by
/// trying drill-downs of this generator: 60 units, 12 buses, 60 children, 250 edges, 4 files): the post-check
/// refuses it, the answer is today's patch, and `layoutDiagnostics` says so.
fn drill(
    style: &str,
    units: usize,
    buses: usize,
    children: usize,
    edges: usize,
    take: usize,
    on: bool,
) -> (Value, Value) {
    let (full, options) =
        super::graph_patch::bus_mesh(units, buses, true, style, Some((children, edges)));
    let first = full["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n.get("parentId").is_some())
        .unwrap()["parentId"]
        .clone();
    let added: Vec<Value> = full["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|n| n["parentId"] == first)
        .take(take)
        .cloned()
        .collect();
    let ids: Vec<&Value> = added.iter().map(|n| &n["id"]).collect();
    let touches = |e: &Value| ids.contains(&&e["source"]) || ids.contains(&&e["target"]);
    let mut overview = full.clone();
    overview["nodes"] = json!(full["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|n| !ids.contains(&&n["id"]))
        .cloned()
        .collect::<Vec<_>>());
    overview["edges"] = json!(full["edges"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| !touches(e))
        .cloned()
        .collect::<Vec<_>>());
    let mut options = options;
    if on {
        options["incrementalPatch"] = json!(true);
    }
    let before = ok(call(
        json!({"op": "import", "graph": overview, "limit": 10000, "options": options}),
    ));
    let edges: Vec<Value> = full["edges"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| touches(e))
        .cloned()
        .collect();
    (before, json!({"nodes": added, "edges": edges}))
}

#[test]
fn a_local_result_that_runs_routes_through_nodes_is_refused_and_the_answer_is_todays_patch() {
    let (before, change) = drill("lines", 150, 45, 120, 500, 4, true);
    let after = ok(patch(&before, change.clone(), json!({})));
    let reason = diagnostics(&after)
        .into_iter()
        .find(|d| d.starts_with(FULL))
        .unwrap_or_else(|| panic!("{:?}", diagnostics(&after)));
    assert!(reason.contains("through nodes"), "{reason}");
    assert!(!took(&after, LOCAL));
    let (off, change_off) = drill("lines", 150, 45, 120, 500, 4, false);
    let today = ok(patch(&off, change_off, json!({})));
    assert_eq!(after["boxes"], today["boxes"]);
    assert_eq!(after["routes"], today["routes"]);
    assert_eq!(after["busLines"], today["busLines"]);
    assert_eq!(after["options"]["incrementalPatch"], json!(true));
}

#[test]
fn when_the_engines_own_check_takes_the_complete_layout_the_diagnostics_say_so() {
    let (before, change) = drill("bar", 50, 10, 80, 300, 4, true);
    let after = ok(patch(&before, change, json!({})));
    let all = diagnostics(&after);
    assert!(!all.iter().any(|d| d == LOCAL), "{all:?}");
    assert!(
        all.iter()
            .any(|d| d.starts_with(FULL) && d.contains("complete layout")),
        "{all:?}"
    );
    assert!(
        all.iter().any(|d| d.starts_with("Local result ran")),
        "{all:?}"
    );
}

// Fingerprints of the answers; recorded again for the default of 0.21 (`alignPorts`, `spreadPorts` and `keepPortsOffCorners` are on) and the taps of #220.
const GOLDEN: [u64; 3] = [
    975978111706136646,
    11700697746883089652,
    16900972799730449309,
];
