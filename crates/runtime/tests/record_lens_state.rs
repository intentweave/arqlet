//! #910 (provisional): lens definitions and overview places in the binary snapshot record. A host writer exports a record with
//! `lenses` and `overviews`; a session that loads it (`lensState`) and a source opened from it (`openSource` with a record, then
//! `lensPlaces`) get them back without laying anything out; a record without them is the record of before, byte for byte.
use arqlet_runtime::engine_session::EngineSession;
use arqlet_runtime::shared_views::SharedViewStore;
use serde_json::{json, Value};

const N: usize = 60;

fn graph() -> Value {
    let nodes: Vec<Value> = (0..N)
        .map(|i| json!({"id": format!("n{i}"), "kind": "fn", "label": format!("n{i}")}))
        .collect();
    let edges: Vec<Value> = (0..N)
        .flat_map(|i| {
            [1usize, 7].map(|s| {
                json!({"id": format!("e{i}_{s}"), "kind": "call", "source": format!("n{i}"), "target": format!("n{}", (i + s) % N)})
            })
        })
        .collect();
    json!({"nodes": nodes, "edges": edges})
}

fn lenses() -> Value {
    let by = |m: usize| -> Value {
        Value::Object(
            (0..N)
                .map(|i| (format!("n{i}"), json!([format!("g{}", i % m)])))
                .collect(),
        )
    };
    json!({"mod4": {"groups": by(4)}, "mod7": {"groups": by(7)}})
}

fn parse(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or_else(|e| panic!("{e}: {text}"))
}

/// The overview of each lens on a source made from the graph (what the host writer holds), as columns.
fn overviews() -> Value {
    let store = SharedViewStore::default();
    let opened =
        parse(&store.open_source(&json!({"graph": graph(), "lenses": lenses()}).to_string()));
    let source = opened["source"].as_u64().unwrap();
    let mut out = serde_json::Map::new();
    for lens in ["mod4", "mod7"] {
        let view = parse(&store.open_view(source, &json!({"lens": lens}).to_string()));
        let id = view["view"].as_u64().unwrap();
        let answer = parse(&store.view_run(
            id,
            &json!({"op": "overview", "options": {"communities": 0}}).to_string(),
        ));
        assert_eq!(answer["ok"], true, "{answer}");
        let o = &answer["overview"];
        out.insert(
            lens.into(),
            json!({"ids": o["ids"], "x": o["x"], "y": o["y"], "r": o["r"], "parent": o["parent"]}),
        );
    }
    Value::Object(out)
}

/// The number of places of each overview.
fn counts(overviews: &Value) -> Value {
    Value::Object(
        overviews
            .as_object()
            .unwrap()
            .iter()
            .map(|(k, o)| (k.clone(), json!(o["ids"].as_array().unwrap().len())))
            .collect(),
    )
}

/// The `start.nodes` a host would build from the columns itself (the independent expectation).
fn start_of(o: &Value) -> Value {
    let mut map = serde_json::Map::new();
    for (i, id) in o["ids"].as_array().unwrap().iter().enumerate() {
        let mut p = json!({"x": o["x"][i], "y": o["y"][i], "r": o["r"][i]});
        if let Some(q) = o["parent"][i].as_i64().filter(|q| *q >= 0) {
            p["parent"] = o["ids"][q as usize].clone();
        }
        map.insert(id.as_str().unwrap().to_string(), p);
    }
    json!({"nodes": map})
}

/// A writer session on the graph; the record it exports with `extra` fields (None: the refusal).
fn export(extra: Value) -> Result<Vec<u8>, Value> {
    let mut writer = EngineSession::new();
    let r =
        writer.run_value(&json!({"op": "import", "graph": graph(), "limit": 1000, "scene": false}));
    assert_eq!(r["ok"], true, "{r}");
    let mut request = json!({"op": "export", "format": "binary"});
    for (k, v) in extra.as_object().unwrap() {
        request[k] = v.clone();
    }
    let (answer, bytes) = writer.run_framed(&request.to_string(), &[]);
    let answer = parse(&answer);
    match (answer["ok"] == true, bytes) {
        (true, Some(bytes)) => Ok(bytes),
        _ => Err(answer),
    }
}

fn with_state() -> (Vec<u8>, Value) {
    let overviews = overviews();
    (
        export(json!({"lenses": lenses(), "overviews": overviews})).expect("exported"),
        overviews,
    )
}

#[test]
fn a_session_loaded_from_the_record_has_the_lenses_and_the_places() {
    let (bytes, overviews) = with_state();
    let mut session = EngineSession::new();
    let (loaded, _) = session.run_framed(
        &json!({"op": "load", "bytes": true, "scene": false}).to_string(),
        &bytes,
    );
    let loaded = parse(&loaded);
    assert_eq!(loaded["ok"], true, "{loaded}");
    assert_eq!(
        loaded["lensState"],
        json!({"lenses": ["mod4", "mod7"], "overviews": counts(&overviews)})
    );
    let state = session.run_value(&json!({"op": "lensState"}));
    assert_eq!(state["lenses"], lenses());
    for lens in ["mod4", "mod7"] {
        let start = session.run_value(&json!({"op": "lensState", "lens": lens}));
        assert_eq!(start["start"], start_of(&overviews[lens]), "{lens}");
    }
    let missing = session.run_value(&json!({"op": "lensState", "lens": "nope"}));
    assert_eq!(missing["ok"], false, "{missing}");
    // A later import drops the state: nothing stale is answered.
    session.run_value(&json!({"op": "import", "graph": graph(), "limit": 1000, "scene": false}));
    assert_eq!(
        session.run_value(&json!({"op": "lensState"}))["overviews"],
        json!({})
    );
}

#[test]
fn a_source_opened_from_the_record_restores_lenses_and_places_without_a_layout() {
    let (bytes, overviews) = with_state();
    let store = SharedViewStore::default();
    let opened = parse(&store.open_source_record(&json!({"bytes": true}).to_string(), &bytes));
    assert_eq!(opened["ok"], true, "{opened}");
    assert_eq!(
        opened["record"],
        json!({"lenses": ["mod4", "mod7"], "overviews": counts(&overviews)})
    );
    let source = opened["source"].as_u64().unwrap();
    // No view was opened and none laid out: the restore made no overview.
    assert_eq!(parse(&store.list())["views"], json!([]));
    // The lenses are the ones stored: their keys are those of a source that was given the same lenses.
    let given = parse(
        &SharedViewStore::default()
            .open_source(&json!({"graph": graph(), "lenses": lenses()}).to_string()),
    );
    assert_eq!(given["ok"], true);
    let keys = parse(&store.source_run(source, &json!({"op": "lenses", "lenses": {}}).to_string()));
    let from_graph = {
        let other = SharedViewStore::default();
        let a =
            parse(&other.open_source(&json!({"graph": graph(), "lenses": lenses()}).to_string()));
        parse(&other.source_run(
            a["source"].as_u64().unwrap(),
            &json!({"op": "lenses", "lenses": {}}).to_string(),
        ))
    };
    assert_eq!(keys["lenses"], from_graph["lenses"]);
    assert_eq!(keys["lenses"].as_object().unwrap().len(), 2);
    // The places are the stored ones, byte for byte.
    let all = parse(&store.source_run(source, r#"{"op":"lensPlaces"}"#));
    assert_eq!(all["overviews"], counts(&overviews));
    for lens in ["mod4", "mod7"] {
        let answer = store.source_run(
            source,
            &json!({"op": "lensPlaces", "lens": lens}).to_string(),
        );
        let answer = parse(&answer);
        assert_eq!(answer["start"], start_of(&overviews[lens]), "{lens}");
        // The next overview continues from them: every node is continued, none is placed anew.
        let view = parse(&store.open_view(source, &json!({"lens": lens}).to_string()));
        let next = parse(
            &store.view_run(
                view["view"].as_u64().unwrap(),
                &json!({"op": "overview", "options": {"communities": 0}, "start": answer["start"]})
                    .to_string(),
            ),
        );
        assert_eq!(next["ok"], true, "{next}");
        assert_eq!(next["overview"]["continuation"]["anew"], 0, "{next}");
        assert_eq!(next["overview"]["continuation"]["ignored"], json!([]));
        assert!(
            next["overview"]["continuation"]["continued"]
                .as_u64()
                .unwrap()
                >= N as u64
        );
    }
    // A request's own lenses go over the record's, by name.
    let again = parse(&SharedViewStore::default().open_source_record(
        &json!({"bytes": true, "lenses": {"mod4": null}}).to_string(),
        &bytes,
    ));
    assert_eq!(again["ok"], true, "{again}");
}

#[test]
fn a_record_without_the_sections_is_the_record_of_before_and_still_loads() {
    let plain = export(json!({})).expect("exported");
    // Absent fields, null fields: the same bytes.
    assert_eq!(
        plain,
        export(json!({"lenses": null, "overviews": null})).unwrap()
    );
    let (with, _) = with_state();
    assert!(with.len() > plain.len());
    let mut session = EngineSession::new();
    let (loaded, _) = session.run_framed(
        &json!({"op": "load", "bytes": true, "scene": false}).to_string(),
        &plain,
    );
    let loaded = parse(&loaded);
    assert_eq!(loaded["ok"], true, "{loaded}");
    assert!(loaded.get("lensState").is_none());
    assert_eq!(
        session.run_value(&json!({"op": "lensState"}))["lenses"],
        json!({})
    );
    let store = SharedViewStore::default();
    let opened = parse(&store.open_source_record(&json!({"bytes": true}).to_string(), &plain));
    assert_eq!(opened["ok"], true, "{opened}");
    assert!(opened.get("record").is_none());
    let places =
        parse(&store.source_run(opened["source"].as_u64().unwrap(), r#"{"op":"lensPlaces"}"#));
    assert_eq!(places["ok"], false);
    // The record's graph and layout are the same with or without the state.
    let other = |bytes: &[u8]| {
        let mut s = EngineSession::new();
        s.run_framed(&json!({"op": "load", "bytes": true}).to_string(), bytes);
        s.run_value(&json!({"op": "export"}))["snapshot"].to_string()
    };
    assert_eq!(other(&plain), other(&with));
}

#[test]
fn refusals_are_named() {
    let bad = |extra: Value| export(extra).expect_err("refused")["error"].to_string();
    assert!(bad(json!({"lenses": {"x": null}})).contains("is null"));
    assert!(bad(json!({"lenses": [1]})).contains("map a name"));
    assert!(
        bad(json!({"overviews": {"a": {"ids": ["a"], "x": [], "y": [], "r": []}}}))
            .contains("one length")
    );
    assert!(bad(
        json!({"overviews": {"a": {"ids": ["a"], "x": [0], "y": [0], "r": [1], "parent": [3]}}})
    )
    .contains("indices"));
    assert!(
        bad(json!({"overviews": {"a": {"ids": [], "x": [], "y": [], "r": [], "z": []}}}))
            .contains("unknown field")
    );
    // Not with the JSON export.
    let mut writer = EngineSession::new();
    writer.run_value(&json!({"op": "import", "graph": graph(), "limit": 1000, "scene": false}));
    let refused = writer.run_value(&json!({"op": "export", "lenses": lenses()}));
    assert_eq!(refused["ok"], false);
    assert!(refused["error"].as_str().unwrap().contains("format binary"));
}

#[test]
fn the_streamed_record_is_the_buffered_record_and_loads_in_pieces() {
    let overviews = overviews();
    let extra = json!({"lenses": lenses(), "overviews": overviews, "content": true});
    let (buffered, _) = with_state();
    let mut writer = EngineSession::new();
    writer.run_value(&json!({"op": "import", "graph": graph(), "limit": 1000, "scene": false}));
    let mut request = json!({"op": "export", "format": "binary"});
    for (k, v) in extra.as_object().unwrap() {
        request[k] = v.clone();
    }
    let whole = {
        let (_, bytes) = writer.run_framed(&request.to_string(), &[]);
        bytes.expect("the file")
    };
    for size in [1usize, 97, 4096, whole.len()] {
        let (answer, stream) = writer.export_stream(&request.to_string());
        assert_eq!(parse(&answer)["ok"], true, "{answer}");
        let mut stream = stream.expect("a writer");
        assert_eq!(stream.size(), whole.len() as u64);
        let mut out = Vec::new();
        while let Some(chunk) = stream.next_chunk(size) {
            out.extend_from_slice(&chunk);
        }
        assert_eq!(out, whole, "chunk {size}");
    }
    // Without `content` the state is the same bytes as the first record (the file differs by the payload only).
    assert!(whole.len() > buffered.len());
    // A loader fed in pieces restores the same state as the file in one piece.
    let load = json!({"op": "load", "bytes": true, "scene": false});
    for size in [1usize, 333, buffered.len()] {
        let mut s = EngineSession::new();
        let mut loader = s.record_loader(&load.to_string());
        for piece in buffered.chunks(size) {
            loader.feed(piece).unwrap();
        }
        let decoded = loader.finish().unwrap();
        let answer = parse(&s.run_loaded(&load.to_string(), decoded));
        assert_eq!(answer["ok"], true, "{answer}");
        assert_eq!(
            answer["lensState"],
            json!({"lenses": ["mod4", "mod7"], "overviews": counts(&overviews)})
        );
        for lens in ["mod4", "mod7"] {
            let start = s.run_value(&json!({"op": "lensState", "lens": lens}));
            assert_eq!(start["start"], start_of(&overviews[lens]), "{lens}");
        }
    }
}

#[test]
fn a_cyclic_parent_in_a_file_is_a_bad_binary_and_a_writer_refuses_it() {
    let places = json!({"a": {"ids": ["n0", "n1"], "x": [0, 1], "y": [0, 1], "r": [1, 1], "parent": [1, 0]}});
    let refused = export(json!({"overviews": places})).expect_err("refused");
    assert!(
        refused["error"].to_string().contains("ancestor"),
        "{refused}"
    );
    let own = json!({"a": {"ids": ["n0"], "x": [0], "y": [0], "r": [1], "parent": [0]}});
    assert!(export(json!({"overviews": own})).is_err());
}

/// Stale state: a record written for a graph holds places for ids that the graph no longer has (the record of N-1 and a delta,
/// or a source edited since): those ids are ignored, and the overview says so under `continuation.ignored`.
#[test]
fn places_of_ids_the_graph_no_longer_has_are_ignored_and_reported() {
    let mut o = overviews();
    let mod4 = o["mod4"].as_object_mut().unwrap();
    for (k, v) in [
        ("ids", json!("gone")),
        ("x", json!(1.5)),
        ("y", json!(2.5)),
        ("r", json!(3.5)),
    ] {
        mod4[k].as_array_mut().unwrap().push(v);
    }
    mod4["parent"].as_array_mut().unwrap().push(Value::Null);
    let bytes = export(json!({"lenses": lenses(), "overviews": o})).expect("exported");
    let store = SharedViewStore::default();
    let opened = parse(&store.open_source_record(&json!({"bytes": true}).to_string(), &bytes));
    let source = opened["source"].as_u64().unwrap();
    let start = parse(&store.source_run(source, r#"{"op":"lensPlaces","lens":"mod4"}"#));
    assert!(start["start"]["nodes"].get("gone").is_some());
    let view = parse(&store.open_view(source, &json!({"lens": "mod4"}).to_string()));
    let next = parse(
        &store.view_run(
            view["view"].as_u64().unwrap(),
            &json!({"op": "overview", "options": {"communities": 0}, "start": start["start"]})
                .to_string(),
        ),
    );
    assert_eq!(next["ok"], true, "{next}");
    let c = &next["overview"]["continuation"];
    assert_eq!(c["ignored"], json!(["gone"]), "{next}");
    assert_eq!(c["anew"], 0);
}

/// Measurement (#910), run by hand under `/usr/bin/time -l`:
/// `ARQLET_LENS_N=500000 cargo test --profile fast -p arqlet-runtime --test all record_lens_state::measure -- --ignored --nocapture`.
/// N nodes and edges, three lenses with one entry per node, synthetic places (no layout is run: the engine stores and returns them).
#[test]
#[ignore]
fn measure() {
    let n: usize = std::env::var("ARQLET_LENS_N")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(500_000);
    let t = std::time::Instant::now();
    let nodes: Vec<Value> = (0..n)
        .map(|i| json!({"id": format!("n{i}"), "kind": "fn", "label": format!("n{i}")}))
        .collect();
    let edges: Vec<Value> = (0..n)
        .map(|i| json!({"id": format!("e{i}"), "kind": "call", "source": format!("n{i}"), "target": format!("n{}", (i * 7 + 1) % n)}))
        .collect();
    let graph = json!({"nodes": nodes, "edges": edges});
    let lens = |m: usize| -> Value {
        json!({"groups": Value::Object((0..n).map(|i| (format!("n{i}"), json!([format!("g{}", i % m)]))).collect())})
    };
    let lenses = json!({"a": lens(50), "b": lens(500), "c": lens(5000)});
    let places = |k: usize| -> Value {
        json!({"ids": (0..n).map(|i| format!("n{i}")).collect::<Vec<_>>(),
            "x": (0..n).map(|i| (i * k % 9973) as f64 / 7.0 * 1.3).collect::<Vec<_>>(),
            "y": (0..n).map(|i| (i * k % 7919) as f64 / 11.0 * 1.7).collect::<Vec<_>>(),
            "r": vec![2.0; n]})
    };
    let overviews = json!({"a": places(3), "b": places(5), "c": places(7)});
    println!(
        "overviews as JSON text: {} bytes",
        overviews.to_string().len()
    );
    println!("built inputs: {:?}", t.elapsed());
    let mut writer = EngineSession::new();
    let r = writer.run_value(
        &json!({"op": "import", "graph": graph, "limit": 1, "layout": "defer", "scene": false}),
    );
    assert_eq!(r["ok"], true, "{r}");
    let plain = {
        let (a, b) = writer.run_framed(
            r#"{"op":"export","format":"binary","layout":"pending"}"#,
            &[],
        );
        assert!(a.contains("\"ok\":true"), "{}", &a[..a.len().min(300)]);
        b.unwrap()
    };
    let t = std::time::Instant::now();
    let request = json!({"op": "export", "format": "binary", "layout": "pending", "lenses": lenses, "overviews": overviews}).to_string();
    println!("request text: {} bytes", request.len());
    let (a, bytes) = writer.run_framed(&request, &[]);
    assert!(a.contains("\"ok\":true"), "{}", &a[..a.len().min(300)]);
    let bytes = bytes.unwrap();
    println!(
        "export: {:?}; record {} bytes, without state {} bytes",
        t.elapsed(),
        bytes.len(),
        plain.len()
    );
    let only = json!({"op": "export", "format": "binary", "layout": "pending", "lenses": lenses})
        .to_string();
    let (_, lens_only) = writer.run_framed(&only, &[]);
    let lens_added = lens_only.unwrap().len() - plain.len();
    println!(
        "LENS alone adds {lens_added} bytes, so OVWP adds {}",
        bytes.len() - plain.len() - lens_added
    );
    drop((request, only, lenses, overviews, graph));
    let store = SharedViewStore::default();
    let t = std::time::Instant::now();
    let opened = parse(&store.open_source_record(&json!({"bytes": true}).to_string(), &bytes));
    assert_eq!(opened["ok"], true, "{opened}");
    println!(
        "openSource from the record: {:?}; {}",
        t.elapsed(),
        opened["record"]["overviews"]
    );
    let t = std::time::Instant::now();
    let start = store.source_run(
        opened["source"].as_u64().unwrap(),
        r#"{"op":"lensPlaces","lens":"b"}"#,
    );
    println!("lensPlaces b: {:?}; {} bytes", t.elapsed(), start.len());
}
