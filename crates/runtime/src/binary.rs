//! Provisional (ADR 0046, stage 1): the answers of the binary snapshot form. The container and its codec are in
//! `arqlet_model::binary`; the operations (`export` with `format: "binary"`, `load` with `bytes: true`) are in
//! `engine_session`, through `EngineSession::run_framed`.
use arqlet_model::binary::{BinaryError, Claimed};
use serde_json::{json, Value};

/// A refused file as an answer: `{ok: false, error, reason, section?, offset?}`, with `error` one of `badBinary`,
/// `unsupportedFormat`, `engineMismatch` and `tooLarge`.
pub(crate) fn refusal(error: &BinaryError) -> Value {
    let mut answer = json!({"ok": false, "error": error.kind.name(), "reason": error.reason});
    if let Some(section) = &error.section {
        answer["section"] = json!(section);
    }
    if let Some(offset) = error.offset {
        answer["offset"] = json!(offset);
    }
    answer
}

/// What the file's own counts say the session will hold at least, in the portable model of the byte cap (`crate::cap`: 112 bytes
/// a node, 96 an edge, and the strings: as often as the columns name them, as the typed graph holds them, #982). A lower bound:
/// the cap is checked again on what is decoded.
pub(crate) fn claimed_model(claim: &Claimed) -> u64 {
    claim
        .nodes
        .saturating_mul(112)
        .saturating_add(claim.edges.saturating_mul(96))
        .saturating_add(claim.text_bytes())
}

/// Provisional (#600): what a view over a graph file allocates at most, in the same portable model as `claimed_model`: the sort of
/// the ids (8 bytes an entity), what the id table and the query's index take (an index entry of 32 bytes an entity, as the byte
/// cap counts it), and the maps of the table (8 bytes a string: the ranks, the nodes of a text). The strings themselves stay in the
/// file's bytes.
pub(crate) fn claimed_view(claim: &Claimed) -> u64 {
    claim
        .nodes
        .saturating_add(claim.edges)
        .saturating_mul(8 + 32)
        .saturating_add(claim.strings.saturating_mul(8))
}

/// The refusal of a file whose claim a view could not hold under `cap` (the 32-bit default of `import`), `None` when it fits or
/// the file is refused for another reason (the view says which, when it opens the file).
pub(crate) fn view_cap_refusal(
    bytes: &[u8],
    limits: &arqlet_model::binary::DecodeLimits,
    cap: u64,
) -> Option<Value> {
    let claim = arqlet_model::binary::claimed_graph(bytes, limits).ok()?;
    let bound = claimed_view(&claim);
    (bound > cap).then(|| crate::cap::refusal(bound, cap, 0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_view_refuses_a_file_whose_claim_is_over_the_cap_as_import_does() {
        let graph: arqlet_model::Graph = serde_json::from_str(
            r#"{"nodes":[{"id":"a","kind":"k","label":"a"},{"id":"b","kind":"k","label":"b"}],
                "edges":[{"id":"e","kind":"k","source":"a","target":"b"}]}"#,
        )
        .unwrap();
        let bytes = arqlet_model::binary::encode_graph(&graph).unwrap();
        let limits = arqlet_model::binary::DecodeLimits::default();
        let claim = arqlet_model::binary::claimed_graph(&bytes, &limits).unwrap();
        // 3 entities at 40 bytes, and 8 bytes a string.
        let bound = 3 * 40 + claim.strings * 8;
        assert!(claim.strings >= 4);
        assert_eq!(claimed_view(&claim), bound);
        assert_eq!(view_cap_refusal(&bytes, &limits, bound), None);
        assert_eq!(
            view_cap_refusal(&bytes, &limits, bound - 1),
            Some(
                serde_json::json!({"ok": false, "error": "tooLarge", "bytes": bound, "cap": bound - 1, "held": 0})
            )
        );
        // A file that is no graph file is the view's to refuse.
        assert_eq!(view_cap_refusal(&[0u8; 50], &limits, 0), None);
    }
}
