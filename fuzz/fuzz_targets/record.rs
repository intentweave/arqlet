//! A snapshot record (kind 2): whole, claimed, compact and streamed, with the lens state and the lookup index.
#![no_main]
use arqlet_fuzz::{both, has_grouped_section, LIMITS};
use arqlet_model::binary::{self, Decoded, SnapshotReader, KIND_SNAPSHOT};
use arqlet_model::compact::CompactBuilder;
use libfuzzer_sys::fuzz_target;

fn text(d: &Decoded) -> String {
    let overviews: Vec<_> = d
        .overviews
        .iter()
        .map(|o| (o.lens().to_string(), o.len()))
        .collect();
    format!(
        "{}{:?}{:?}{:?}{:?}",
        serde_json::to_string(&d.snapshot).unwrap_or_default(),
        d.content,
        d.lenses,
        overviews,
        d.lookup
    )
}

fn stream(bytes: &[u8], piece: usize) -> Option<Decoded> {
    let mut reader = SnapshotReader::new(LIMITS);
    for p in bytes.chunks(piece) {
        reader.feed(p).ok()?;
        let _ = (reader.claimed(), reader.size());
    }
    reader.finish().ok()
}

fuzz_target!(|data: &[u8]| {
    both(data, KIND_SNAPSHOT, |bytes| {
        let _ = binary::claimed(bytes, &LIMITS);
        let mut builder = CompactBuilder::new();
        let _ = binary::decode_snapshot_compact(bytes, &LIMITS, &mut builder);
        let whole = binary::decode_snapshot(bytes, &LIMITS).ok();
        let piece = 1 + usize::from(bytes.last().copied().unwrap_or(0)) * 7;
        let streamed = stream(bytes, piece);
        // The two readers agree where both accept, apart from the known difference.
        if let (Some(a), Some(b)) = (&whole, &streamed) {
            if !has_grouped_section(bytes) {
                assert_eq!(text(a), text(b));
            }
        }
    });
});
