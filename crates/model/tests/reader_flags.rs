//! The streaming reader and the whole-file reader answer the same for a section outside a graph that is flagged as of the source
//! or whole graph (#982). No writer of this crate makes such a file.
use arqlet_model::binary::{self, crc32c, DecodeLimits, Decoded, SnapshotReader};
use arqlet_model::{LayoutOptions, Snapshot, ENGINE_VERSION};

fn record() -> Vec<u8> {
    let snapshot: Snapshot = serde_json::from_value(serde_json::json!({
        "schemaVersion": 1, "engineVersion": ENGINE_VERSION, "revision": 1,
        "graph": {"nodes": [{"id": "a", "kind": "k", "label": "a"}], "edges": []},
        "boxes": {}, "routes": [], "recomputedContainers": [], "omittedUnresolvedEdges": 0
    }))
    .unwrap();
    assert!(snapshot.options == LayoutOptions::default());
    let lenses = binary::LensSections {
        lenses: Some(br#"{"l":{}}"#.to_vec()),
        ..Default::default()
    };
    let mut writer =
        binary::RecordWriter::with_lens(snapshot, Some(b"{}".to_vec()), lenses).unwrap();
    let mut bytes = Vec::new();
    while let Some(chunk) = writer.next_chunk(1 << 16) {
        bytes.extend_from_slice(&chunk);
    }
    bytes
}

/// The record with `group` set in the flags of the section `tag`, sealed again.
fn flagged(mut bytes: Vec<u8>, tag: &[u8; 4], group: u8) -> Vec<u8> {
    let count = u32::from_le_bytes(bytes[28..32].try_into().unwrap()) as usize;
    let e = (0..count)
        .map(|i| 64 + 40 * i)
        .find(|e| &bytes[*e..*e + 4] == tag)
        .expect("the record has the section");
    bytes[e + 4] |= group;
    let table = crc32c(&bytes[64..64 + 40 * count]);
    bytes[40..44].copy_from_slice(&table.to_le_bytes());
    bytes[44..48].fill(0);
    let header = crc32c(&bytes[..64]);
    bytes[44..48].copy_from_slice(&header.to_le_bytes());
    let trailer = bytes.len() - 24;
    bytes[trailer + 16..trailer + 20].copy_from_slice(&table.to_le_bytes());
    bytes
}

fn text(d: Decoded) -> String {
    format!(
        "{}{:?}{:?}",
        serde_json::to_string(&d.snapshot).unwrap(),
        d.content,
        d.lenses
    )
}

#[test]
fn a_section_flagged_with_a_group_reads_the_same_in_both_readers() {
    let record = record();
    let limits = DecodeLimits::default();
    for tag in [b"META", b"STRS", b"LAYR", b"PAYL", b"LENS"] {
        for group in [2u8, 4] {
            let bytes = flagged(record.clone(), tag, group);
            let whole = binary::decode_snapshot(&bytes, &limits).map(text);
            for piece in [7, 1 << 20] {
                let mut reader = SnapshotReader::new(limits);
                let streamed = bytes
                    .chunks(piece)
                    .try_for_each(|p| reader.feed(p))
                    .and_then(|()| reader.finish())
                    .map(text);
                let name = String::from_utf8_lossy(tag);
                assert_eq!(streamed, whole, "{name} flagged {group}, pieces of {piece}");
            }
        }
    }
}
