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
/// a node, 96 an edge, and the strings once). A lower bound: the cap is checked again on what is decoded.
pub(crate) fn claimed_model(claim: &Claimed) -> u64 {
    claim
        .nodes
        .saturating_mul(112)
        .saturating_add(claim.edges.saturating_mul(96))
        .saturating_add(claim.string_bytes)
}
