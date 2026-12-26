//! The decoded size of a binary file is bounded (#982): the string table holds a string once, the typed and compact forms copy it
//! per field, so the readers sum what the columns name before they copy anything.
use arqlet_model::binary::{
    self, DecodeLimits, GraphView, Page, PageBody, PageOp, PageRow, SnapshotReader,
};
use arqlet_model::compact::CompactBuilder;
use arqlet_model::{Graph, Node, Snapshot, SourceGraph, ENGINE_VERSION};
use std::sync::Arc;

const NODES: usize = 200;
const LABEL: usize = 10_000;

fn graph(nodes: usize, label: &str) -> Graph {
    let mut g: Graph = serde_json::from_str(r#"{"nodes":[],"edges":[]}"#).unwrap();
    g.nodes = (0..nodes)
        .map(|i| Node {
            id: format!("n{i:05}"),
            kind: "k".into(),
            label: label.into(),
            parent_id: None,
            shape: Default::default(),
            apex: Default::default(),
            points: None,
        })
        .collect::<Vec<_>>()
        .into();
    g
}

/// What the columns of `graph(NODES, label)` name, counted from the graph and not from the file.
fn named(g: &Graph) -> u64 {
    g.nodes
        .iter()
        .map(|n| (n.id.len() + n.kind.len() + n.label.len()) as u64)
        .sum()
}

fn snapshot(graph: Graph) -> Snapshot {
    let mut s: Snapshot = serde_json::from_value(serde_json::json!({
        "schemaVersion": 1, "engineVersion": ENGINE_VERSION, "revision": 1,
        "graph": {"nodes": [], "edges": []}, "boxes": {}, "routes": [], "recomputedContainers": [],
        "omittedUnresolvedEdges": 0
    }))
    .unwrap();
    s.graph = graph;
    s
}

/// A record whose first layout is pending: the whole graph is in the `FULL` group, which the compact read takes.
fn pending(graph: Graph) -> Snapshot {
    let mut s = snapshot(self::graph(0, ""));
    s.full_graph = Some(Arc::new(SourceGraph::from_graph(graph)));
    s.pending_limit = Some(10);
    s
}

fn page(g: &Graph) -> Page {
    Page {
        diff: false,
        revision: 1,
        content_revision: 1,
        next: None,
        rows: g
            .nodes
            .iter()
            .map(|n| PageRow {
                op: PageOp::Row,
                rank: 0,
                id: n.id.clone(),
                hash: [0; 16],
                from: None,
                body: PageBody::Node(n.clone()),
                properties: None,
            })
            .collect(),
    }
}

fn limits(max_string_bytes: u64) -> DecodeLimits {
    DecodeLimits {
        max_string_bytes,
        ..DecodeLimits::default()
    }
}

fn streamed(bytes: &[u8], limits: DecodeLimits) -> Result<(), binary::BinaryError> {
    let mut reader = SnapshotReader::new(limits);
    for piece in bytes.chunks(4096) {
        reader.feed(piece)?;
    }
    reader.finish().map(|_| ())
}

type Read = fn(&[u8], &DecodeLimits) -> Result<(), binary::BinaryError>;

const GRAPH_READERS: [(&str, Read); 2] = [
    ("graph", |b, l| binary::decode_graph(b, l).map(|_| ())),
    ("compact graph", |b, l| {
        binary::decode_graph_compact(b, l, &mut CompactBuilder::new()).map(|_| ())
    }),
];
const SNAPSHOT_READERS: [(&str, Read); 2] = [
    ("snapshot", |b, l| binary::decode_snapshot(b, l).map(|_| ())),
    ("streamed snapshot", |b, l| streamed(b, *l)),
];
const PENDING_READERS: [(&str, Read); 3] = [
    SNAPSHOT_READERS[0],
    SNAPSHOT_READERS[1],
    ("compact snapshot", |b, l| {
        binary::decode_snapshot_compact(b, l, &mut CompactBuilder::new()).map(|d| {
            assert!(d.is_some(), "the compact read takes a pending record");
        })
    }),
];
const CHECKPOINT: (&str, Read) = ("checkpoint", |b, l| {
    binary::decode_checkpoint(b, l).map(|_| ())
});
const PAGE: (&str, Read) = ("page", |b, l| binary::decode_page(b, l).map(|_| ()));

/// One file per reader of the given graph, with what its columns name.
fn files(g: &Graph) -> Vec<(&'static str, Read, Vec<u8>, u64)> {
    let sum = named(g);
    let mut files = Vec::new();
    let graph_file = binary::encode_graph(g).unwrap();
    for (name, read) in GRAPH_READERS {
        files.push((name, read, graph_file.clone(), sum));
    }
    let record = binary::encode_snapshot(&snapshot(g.clone()), None).unwrap();
    for (name, read) in SNAPSHOT_READERS {
        files.push((name, read, record.clone(), sum));
    }
    let record = binary::encode_snapshot(&pending(g.clone()), None).unwrap();
    for (name, read) in PENDING_READERS {
        files.push((name, read, record.clone(), sum));
    }
    let checkpoint =
        binary::encode_checkpoint(g, g.nodes.iter(), g.edges.iter(), None, None).unwrap();
    files.push((CHECKPOINT.0, CHECKPOINT.1, checkpoint, sum));
    // A page names each id twice: in `ROWS` and in the node's body.
    let ids: u64 = g.nodes.iter().map(|n| n.id.len() as u64).sum();
    let rows = binary::encode_page(&page(g), false).unwrap();
    files.push((PAGE.0, PAGE.1, rows, sum + ids));
    files
}

#[test]
fn a_reader_refuses_what_the_columns_name_above_the_limit_and_reads_it_at_the_limit() {
    let g = graph(NODES, &"x".repeat(LABEL));
    for (name, read, bytes, sum) in files(&g) {
        assert!((bytes.len() as u64) < sum / 20, "{name} amplifies");
        read(&bytes, &limits(sum)).unwrap_or_else(|e| panic!("{name} at the limit: {e}"));
        let refused = read(&bytes, &limits(sum - 1)).expect_err(name);
        assert_eq!(refused.kind.name(), "tooLarge", "{name}: {refused}");
    }
}

/// The sum is over all the graphs of a record.
#[test]
fn the_groups_of_a_record_are_summed() {
    let g = graph(NODES, &"x".repeat(LABEL));
    let mut s = snapshot(g.clone());
    s.source_graph = Some(Arc::new(g.clone()));
    let bytes = binary::encode_snapshot(&s, None).unwrap();
    let sum = 2 * named(&g);
    for (name, read) in SNAPSHOT_READERS {
        read(&bytes, &limits(sum)).unwrap_or_else(|e| panic!("{name} at the limit: {e}"));
        let refused = read(&bytes, &limits(sum - 1)).expect_err(name);
        assert_eq!(refused.kind.name(), "tooLarge", "{name}");
    }
}

#[test]
fn the_claim_for_a_cap_holds_what_the_columns_name() {
    let g = graph(NODES, &"x".repeat(LABEL));
    let l = DecodeLimits::default();
    let graph_file = binary::encode_graph(&g).unwrap();
    let record = binary::encode_snapshot(&snapshot(g.clone()), None).unwrap();
    let checkpoint =
        binary::encode_checkpoint(&g, g.nodes.iter(), g.edges.iter(), None, None).unwrap();
    for claim in [
        binary::claimed_graph(&graph_file, &l).unwrap(),
        binary::claimed(&record, &l).unwrap(),
        binary::claimed_checkpoint(&checkpoint, &l).unwrap(),
    ] {
        assert_eq!(claim.text_bytes(), named(&g));
    }
    // The reader knows it once the sections are there.
    let mut reader = SnapshotReader::new(l);
    reader.feed(&record).unwrap();
    assert_eq!(
        reader.claimed(),
        Some(binary::claimed(&record, &l).unwrap())
    );
    let rows = binary::encode_page(&page(&g), false).unwrap();
    let ids: u64 = g.nodes.iter().map(|n| n.id.len() as u64).sum();
    assert_eq!(
        binary::page_string_bytes(&rows, &l).unwrap(),
        named(&g) + ids
    );
}

#[test]
fn the_readers_that_copy_no_string_per_field_take_no_limit() {
    let g = graph(NODES, &"x".repeat(LABEL));
    let file = binary::encode_graph(&g).unwrap();
    let view = GraphView::open(&file, &limits(0)).unwrap();
    assert_eq!(view.node_count(), NODES);
}

/// A small file whose columns name more than 4 GiB: every node's label is made the one label of 1 MiB. Nothing of that size is
/// written or allocated: the label column of `NODE` is patched.
fn patched(mut bytes: Vec<u8>) -> Vec<u8> {
    let u64_at =
        |b: &[u8], at: usize| u64::from_le_bytes(b[at..at + 8].try_into().unwrap()) as usize;
    let count = u32::from_le_bytes(bytes[28..32].try_into().unwrap()) as usize;
    let mut patched = 0;
    for i in 0..count {
        let e = 64 + 40 * i;
        let (offset, rows) = (u64_at(&bytes, e + 8), u64_at(&bytes, e + 24));
        if &bytes[e..e + 4] != b"NODE" || rows == 0 {
            continue;
        }
        let labels = offset + 2 * (rows * 4).div_ceil(8) * 8;
        let big = bytes[labels..labels + 4].to_vec();
        for row in 1..rows {
            bytes[labels + 4 * row..labels + 4 * row + 4].copy_from_slice(&big);
        }
        patched += 1;
    }
    assert!(patched > 0);
    bytes
}

#[test]
fn without_a_limit_of_the_host_more_than_4_gib_of_strings_is_refused() {
    let mut g = graph(4_200, "");
    let mut nodes: Vec<Node> = g.nodes.iter().cloned().collect();
    nodes[0].label = "x".repeat(1 << 20);
    g.nodes = nodes.into();
    // The page's writer takes the bodies as they are, so it is made with the same graph.
    let unchecked = DecodeLimits {
        verify_crc: false,
        ..DecodeLimits::default()
    };
    for (name, read, bytes, _) in files(&g) {
        assert!(bytes.len() < 3 << 20, "{name}: {} bytes", bytes.len());
        let bytes = patched(bytes);
        let refused = read(&bytes, &unchecked).expect_err(name);
        assert_eq!(refused.kind.name(), "tooLarge", "{name}: {refused}");
    }
}
