//! #905 (provisional): a source opened from a binary snapshot record (`open_source_record`), so that a host that has the record never
//! sends the graph. Acceptance through the store's protocol (`openSource`, `openView`, `viewRun`): the answers equal those of a
//! source opened from the graph, with lenses; a record that has no whole source graph is refused by name; the memory is reported.
use arqlet_runtime::engine_session::EngineSession;
use arqlet_runtime::shared_views::SharedViewStore;
use serde_json::{json, Value};

fn graph() -> Value {
    let mut nodes = vec![json!({"id": "root", "kind": "k", "label": "root"})];
    let mut edges = vec![];
    for i in 0..40 {
        nodes.push(json!({"id": format!("n{i}"), "kind": "k", "label": format!("N{i}"), "parentId": "root"}));
        edges.push(json!({"id": format!("e{i}"), "kind": "calls", "source": format!("n{i}"), "target": format!("n{}", (i * 7 + 1) % 40)}));
    }
    edges.push(json!({"id": "loop", "kind": "calls", "source": "n3", "target": "n3"}));
    json!({"nodes": nodes, "edges": edges})
}

fn lenses() -> Value {
    let groups: serde_json::Map<String, Value> = (0..40)
        .map(|i| (format!("n{i}"), json!([format!("g{}", i % 4)])))
        .collect();
    json!({"by": {"groups": groups}, "flat": {"options": {"communities": 0}}})
}

/// The binary record of an import of `graph()` (`extra`: more export fields).
fn record(extra: Value) -> Vec<u8> {
    let mut a = EngineSession::new();
    let r = a.run_value(&json!({"op": "import", "graph": graph(), "limit": 1000, "scene": false}));
    assert_eq!(r["ok"], true, "{r}");
    let mut request = json!({"op": "export", "format": "binary"});
    for (k, v) in extra.as_object().unwrap() {
        request[k] = v.clone();
    }
    let (answer, bytes) = a.run_framed(&request.to_string(), &[]);
    assert!(answer.contains("\"ok\":true"), "{answer}");
    bytes.unwrap()
}

fn parse(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or_else(|e| panic!("{e}: {text}"))
}

/// Opens a source (from the graph, or the record) with the lenses; answers the store and the source's id.
fn open(from: Option<&[u8]>) -> (SharedViewStore, u64) {
    let store = SharedViewStore::default();
    let answer = match from {
        None => store.open_source(&json!({"graph": graph(), "lenses": lenses()}).to_string()),
        Some(bytes) => store.open_source_record(
            &json!({"bytes": true, "lenses": lenses()}).to_string(),
            bytes,
        ),
    };
    let answer = parse(&answer);
    assert_eq!(answer["ok"], true, "{answer}");
    let source = answer["source"].as_u64().unwrap();
    (store, source)
}

/// The answers of a series of requests on views of the source: lens views' overviews, a plain view, a read.
fn answers(store: &SharedViewStore, source: u64) -> Vec<String> {
    let mut out = vec![];
    for (lens, options) in [
        ("by", json!({})),
        ("by", json!({"communities": 0})),
        ("flat", json!({})),
    ] {
        let view = parse(&store.open_view(source, &json!({"lens": lens}).to_string()));
        assert_eq!(view["ok"], true, "{view}");
        let id = view["view"].as_u64().unwrap();
        out.push(view.to_string());
        out.push(store.view_run(
            id,
            &json!({"op": "overview", "options": options}).to_string(),
        ));
    }
    let view = parse(&store.open_view(source, &json!({"limit": 30}).to_string()));
    assert_eq!(view["ok"], true, "{view}");
    out.push(view.to_string());
    out.push(store.source_read(
        source,
        &json!({"op": "query", "query": "MATCH (n) RETURN count(n) AS c"}).to_string(),
    ));
    out
}

#[test]
fn lens_views_on_a_source_from_a_record_equal_those_on_a_source_from_the_graph() {
    let bytes = record(json!({}));
    let (from_graph, a) = open(None);
    let (from_record, b) = open(Some(&bytes));
    let expected = answers(&from_graph, a);
    for answer in &expected[..6] {
        assert!(answer.contains("\"ok\":true"), "{answer}");
    }
    assert_eq!(answers(&from_record, b), expected);
}

#[test]
fn a_record_without_a_whole_source_graph_is_refused_by_name() {
    let store = SharedViewStore::default();
    let request = json!({"bytes": true}).to_string();
    // Lean: the digest of the source, not the source.
    let lean = parse(&store.open_source_record(&request, &record(json!({"omitSource": true}))));
    assert_eq!(lean["ok"], false, "{lean}");
    assert!(
        lean["error"].as_str().unwrap().contains("sourceDigest"),
        "{lean}"
    );
    // Not a record.
    let bad = parse(&store.open_source_record(&request, b"not a record"));
    assert_eq!(bad["ok"], false, "{bad}");
    // A graph beside the record, or a lens set: one source of the graph only.
    let both = parse(&store.open_source_record(
        &json!({"bytes": true, "graph": graph()}).to_string(),
        &record(json!({})),
    ));
    assert!(
        both["error"].as_str().unwrap().contains("not both"),
        "{both}"
    );
    let set = parse(&store.open_source_record(
        &json!({"bytes": true, "lensSet": {}}).to_string(),
        &record(json!({})),
    ));
    assert!(set["error"].as_str().unwrap().contains("not both"), "{set}");
    // Nothing was opened.
    let list = parse(&store.list());
    assert_eq!(list["sources"], json!([]), "{list}");
}

#[test]
fn the_memory_of_the_source_is_reported_and_equals_that_of_the_graph() {
    let bytes = record(json!({}));
    let (from_graph, a) = open(None);
    let (from_record, b) = open(Some(&bytes));
    let (graph_bytes, _) = from_graph.weights(a, None);
    let (record_bytes, _) = from_record.weights(b, None);
    assert!(record_bytes.unwrap() > 0);
    assert_eq!(record_bytes, graph_bytes);
    assert_eq!(from_record.bytes(), from_graph.bytes());
}

/// The refusal text of `open_source_record` on a store without a limit, for the record `bytes`.
fn refusal_of(bytes: &[u8]) -> String {
    let answer = parse(
        &SharedViewStore::default().open_source_record(&json!({"bytes": true}).to_string(), bytes),
    );
    assert_eq!(answer["ok"], false, "{answer}");
    answer["error"].as_str().unwrap().to_string()
}

#[test]
fn a_lens_or_an_id_named_lens_set_is_not_a_lens_set() {
    let bytes = record(json!({}));
    let store = SharedViewStore::default();
    let request =
        json!({"bytes": true, "id": "lensSet", "lenses": {"lensSet": {"groups": {"n1": ["g"]}}}});
    let answer = parse(&store.open_source_record(&request.to_string(), &bytes));
    assert_eq!(answer["ok"], true, "{answer}");
    let source = answer["source"].as_u64().unwrap();
    let view = parse(&store.open_view(source, &json!({"lens": "lensSet"}).to_string()));
    assert_eq!(view["ok"], true, "{view}");
}

#[test]
fn partial_records_and_other_engines_are_refused_by_name_and_a_compact_one_opens() {
    // Compact: a compact session writes its whole graph into the record, which loads as a flat one: it opens a source like any other.
    let mut compact = EngineSession::new();
    let r = compact.run_value(&json!({"op": "import", "graph": graph(), "limit": 1000, "scene": false, "graphForm": "compact"}));
    assert_eq!(r["ok"], true, "{r}");
    let request = json!({"op": "export", "format": "binary"}).to_string();
    let (answer, bytes) = compact.run_framed(&request, &[]);
    assert!(answer.contains("\"ok\":true"), "{answer}");
    let none = json!({"bytes": true}).to_string();
    let opened = parse(&SharedViewStore::default().open_source_record(&none, &bytes.unwrap()));
    assert_eq!(opened["ok"], true, "{opened}");
    // Partial: a scope of the graph.
    let (mut partial, _) =
        crate::scope_default::open(&crate::scope_default::graph(3, 4), json!({}));
    let (answer, bytes) = partial.run_framed(&request, &[]);
    match bytes {
        None => assert!(answer.contains("\"ok\":false"), "{answer}"),
        Some(bytes) => assert!(refusal_of(&bytes).contains("compact or partial")),
    }
    // Another engine's file.
    let mut bad = record(json!({}));
    let e = crate::binary_snapshot::table(&bad).entry("STRS");
    let offset = crate::binary_snapshot::u64_at(&bad, e + 8) as usize;
    let count = crate::binary_snapshot::u64_at(&bad, e + 24) as usize;
    bad[offset + 4 * (count + 1)] = b'9';
    crate::binary_snapshot::reseal_section(&mut bad, "STRS");
    assert!(refusal_of(&bad).contains("engineMismatch"));
}

#[test]
fn a_record_that_cannot_fit_the_store_limit_is_refused_before_it_is_decoded() {
    let bytes = record(json!({}));
    let store = SharedViewStore::with_limit(Some(bytes.len() / 2));
    let request = json!({"bytes": true}).to_string();
    let answer = parse(&store.open_source_record(&request, &bytes));
    assert_eq!(answer["ok"], false, "{answer}");
    assert!(
        answer["error"].as_str().unwrap().contains("tooLarge"),
        "{answer}"
    );
    assert_eq!(parse(&store.list())["sources"], json!([]));
    // A limit that holds the record opens it.
    let roomy = SharedViewStore::with_limit(Some(bytes.len() * 100));
    assert_eq!(
        parse(&roomy.open_source_record(&request, &bytes))["ok"],
        true
    );
}

// Measurement of the transient peak (#905), by hand: `ARQLET_905_DIR=<dir> <test binary> --ignored --exact <name>` under `/usr/bin/time -l`,
// each in a process of its own: `peak_write` makes `graph.json` and `record.bin` of 100,000 nodes, `peak_from_record` and
// `peak_from_graph` open a source from one of them. The peak resident set of each process is the figure.
fn peak_dir() -> std::path::PathBuf {
    std::path::PathBuf::from(std::env::var("ARQLET_905_DIR").expect("ARQLET_905_DIR"))
}

#[test]
#[ignore]
fn peak_write() {
    let mut nodes = vec![json!({"id": "root", "kind": "k", "label": "root"})];
    let mut edges = vec![];
    for i in 0..100_000u64 {
        let parent = if i < 100 {
            "root".to_string()
        } else {
            format!("n{}", i % 100)
        };
        nodes.push(json!({"id": format!("n{i}"), "kind": "k", "label": format!("N{i}"), "parentId": parent}));
        edges.push(json!({"id": format!("e{i}"), "kind": "calls", "source": format!("n{i}"), "target": format!("n{}", (i * 7 + 1) % 100_000)}));
    }
    let graph = json!({"nodes": nodes, "edges": edges});
    let mut a = EngineSession::new();
    let r = a.run_value(
        &json!({"op": "import", "graph": graph, "limit": 1000, "scene": false, "layout": "defer"}),
    );
    assert_eq!(
        r["ok"],
        true,
        "{}",
        r.to_string().chars().take(300).collect::<String>()
    );
    let (_, bytes) = a.run_framed(
        &json!({"op": "export", "format": "binary", "layout": "pending"}).to_string(),
        &[],
    );
    std::fs::write(peak_dir().join("record.bin"), bytes.unwrap()).unwrap();
    std::fs::write(peak_dir().join("graph.json"), graph.to_string()).unwrap();
}

#[test]
#[ignore]
fn peak_from_record() {
    let bytes = std::fs::read(peak_dir().join("record.bin")).unwrap();
    let a = parse(
        &SharedViewStore::default().open_source_record(&json!({"bytes": true}).to_string(), &bytes),
    );
    assert_eq!(a["ok"], true, "{a}");
}

#[test]
#[ignore]
fn peak_from_graph() {
    let text = std::fs::read_to_string(peak_dir().join("graph.json")).unwrap();
    let request = format!("{{\"graph\":{text}}}");
    let a = parse(&SharedViewStore::default().open_source(&request));
    assert_eq!(a["ok"], true, "{a}");
}
