//! The layout of the members that stay after a removal no longer reads or copies the whole previous drawing (#599, provisional):
//! the previous snapshot is borrowed when no bus is given as taps (`bus_line::has_tap_buses`), and the layered construction makes
//! the port demand of the nodes of the new graph only (`port_demand_of`). The default layout fingerprints cannot cover the second
//! (`minPortSpacing` is 0 by default, so `compute_mode_selected` returns before it), so these tests run it with
//! `minPortSpacing: 24` and `layeredConstruction: true`, with and without a bus given as taps, with the previous drawing present,
//! and pin the answers to FNV-1a hashes of the whole answer recorded from the parent commit `b444ac4d` (the code that cloned the
//! previous drawing and made the port demand of all its nodes). To re-record: run them on the parent's `crates/layout` and copy the
//! hashes the failure message prints. The exported snapshot carries the engine version; it is hashed with the version the hashes
//! were recorded with (`RECORDED_ENGINE_VERSION`), so a release does not change them.
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};

const NODES: usize = 40;
/// The members that stay (`grp` holds `n5`).
const KEEP: [&str; 4] = ["n0", "n1", "n5", "grp"];

/// The engine version of the recorded export hashes.
const RECORDED_ENGINE_VERSION: &str = "0.15.0";

/// The exported snapshot with its engine version set to `RECORDED_ENGINE_VERSION`.
fn at_recorded_version(mut exported: Value) -> Value {
    fn walk(v: &mut Value) {
        match v {
            Value::Object(m) => {
                if let Some(e) = m.get_mut("engineVersion") {
                    *e = json!(RECORDED_ENGINE_VERSION);
                }
                m.values_mut().for_each(walk);
            }
            Value::Array(a) => a.iter_mut().for_each(walk),
            _ => {}
        }
    }
    walk(&mut exported);
    exported
}

fn fnv(value: &Value) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in value.to_string().bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// A layered graph with a container, a cycle, a self-loop and parallel edges; with a bus (`can`, shape `busLine`, imported as taps
/// on its members) if `bus`.
fn graph(bus: bool) -> Value {
    let mut nodes = vec![json!({"id": "grp", "kind": "k", "label": "grp"})];
    for i in 0..NODES {
        let mut n = json!({"id": format!("n{i}"), "kind": "k", "label": format!("n{i}")});
        if (5..10).contains(&i) {
            n["parentId"] = json!("grp");
        }
        nodes.push(n);
    }
    let mut edges = Vec::new();
    let mut add = |id: String, s: &str, t: &str| {
        edges.push(json!({"id": id, "kind": "calls", "source": s, "target": t}));
    };
    for i in 0..NODES - 1 {
        add(format!("c{i}"), &format!("n{i}"), &format!("n{}", i + 1));
    }
    for i in 0..NODES - 3 {
        add(format!("s{i}"), &format!("n{i}"), &format!("n{}", i + 3));
    }
    add("back".into(), "n10", "n0");
    add("loop".into(), "n2", "n2");
    add("par".into(), "n0", "n1");
    if bus {
        nodes.push(json!({"id": "can", "kind": "bus", "label": "CAN", "shape": "busLine"}));
        for (k, m) in ["n0", "n1", "n5", "n20", "n21", "n22"].iter().enumerate() {
            add(format!("b{k}"), m, "can");
        }
        add("bout".into(), "can", "n30");
    }
    json!({"defaultDirection": "tb", "nodes": nodes, "edges": edges})
}

fn options(on: bool) -> Value {
    if on {
        json!({"minPortSpacing": 24, "layeredConstruction": true})
    } else {
        json!({})
    }
}

/// Every node but those that stay (the bus stays, with the taps of the members that stay).
fn removed() -> Vec<String> {
    let mut ids: Vec<String> = (0..NODES).map(|i| format!("n{i}")).collect();
    ids.retain(|id| !KEEP.contains(&id.as_str()));
    ids
}

/// An import, then one `patch` removing most nodes: the answer and the exported snapshot, hashed.
fn by_patch(bus: bool, on: bool) -> (u64, u64) {
    let mut s = EngineSession::new();
    let r = s.run_value(
        &json!({"op": "import", "graph": graph(bus), "limit": 1000, "scene": false,
        "options": options(on)}),
    );
    assert_eq!(r["ok"], true, "{r}");
    let r =
        s.run_value(&json!({"op": "patch", "patch": {"removeNodes": removed()}, "scene": true}));
    assert_eq!(r["ok"], true, "{r}");
    let exported = s.run_value(&json!({"op": "export"}));
    assert!(exported.get("error").is_none(), "{exported}");
    (fnv(&r), fnv(&at_recorded_version(exported)))
}

/// A scope session over the whole graph (no bus), then `evictScope` of all but `KEEP`.
fn by_eviction(on: bool) -> (u64, u64) {
    let g = graph(false);
    let mut s = EngineSession::default();
    let mut blocks: Vec<Value> = Vec::new();
    let open = json!({"op": "openScope", "open": true, "revision": 7, "options": options(on),
        "scope": {"kind": "neighbourhood", "anchors": ["n0"], "hops": 16}});
    for round in 0..40 {
        let mut r = open.clone();
        r["blocks"] = json!(blocks);
        r["round"] = json!(round);
        let a = s.run_value(&r);
        if a["error"] != "demand" {
            assert_eq!(a["ok"], true, "{a}");
            break;
        }
        let loaded = serde_json::from_str::<Value>(&arqlet_runtime::dispatch(
            &json!({"op": "referenceBlocks", "graph": g, "revision": 7, "demands": a["demand"]["blocks"]}).to_string(),
        ))
        .unwrap();
        blocks.extend(loaded["blocks"].as_array().unwrap().clone());
    }
    let r = s.run_value(&json!({"op": "evictScope", "keep": KEEP}));
    assert_eq!(r["ok"], true, "{r}");
    let exported = s.run_value(&json!({"op": "export"}));
    assert!(exported.get("error").is_none(), "{exported}");
    (fnv(&r), fnv(&at_recorded_version(exported)))
}

/// (case, answer hash, export hash) recorded from `b444ac4d`.
const EXPECTED: &[(&str, u64, u64)] = &[
    (
        "patch plain spacing",
        0xf151f886ef40612f,
        0x497368b5c59b0e39,
    ),
    ("patch bus spacing", 0x68de0e2a2c1ed062, 0x37b46cda396147de),
    (
        "patch plain default",
        0xcb09e639e16cfc0b,
        0x1112fcdc69430bc7,
    ),
    ("patch bus default", 0xffbfefded9b84dd6, 0xbaf0f346f25bf6bd),
    // The two eviction hashes are of the drawing with the port and track passes (on by default since 0.21).
    ("evict spacing", 0x2a86dfec7729599b, 0x865eb4b57804aa54),
    ("evict default", 0x2a86dfec7729599b, 0x9e0b0ea07a4ffd72),
];

#[test]
fn removals_answer_as_with_the_whole_previous_drawing() {
    let got = [
        ("patch plain spacing", by_patch(false, true)),
        ("patch bus spacing", by_patch(true, true)),
        ("patch plain default", by_patch(false, false)),
        ("patch bus default", by_patch(true, false)),
        ("evict spacing", by_eviction(true)),
        ("evict default", by_eviction(false)),
    ];
    let mut bad = Vec::new();
    for ((name, (a, e)), (n, ea, ee)) in got.iter().zip(EXPECTED) {
        assert_eq!(name, n);
        if (a, e) != (ea, ee) {
            bad.push(format!("(\"{name}\", {a:#x}, {e:#x}),"));
        }
    }
    assert!(
        bad.is_empty(),
        "recorded hashes differ; got:\n{}",
        bad.join("\n")
    );
    // The options change the drawing, so the spacing cases test something the defaults do not.
    assert_ne!(got[0].1, got[2].1);
    assert_ne!(got[4].1, got[5].1);
}
