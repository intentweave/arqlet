//! Provisional (#605, ADR 0048 stage 2, PR 5): the form in which a session holds its whole graph, `graphForm: "flat" | "compact"`.
//!
//! `flat` (the default, never written into any answer) is what the engine has always held. `compact` holds the whole graph of a
//! bounded, structure-only session (`import` with a `limit` below the graph's size and `layout: "defer"`) as the interned columns of
//! `arqlet_model::compact::CompactWhole`, with no `Vec<Node>` or `Vec<Edge>`. It is chosen at the `import` that opens the session
//! (or `openScope`, which imports its members) and is held until the next `import` or `load`.
//!
//! The boundary, the conservative reading of ADR 0048 section 6 and ADR 0053 (the compact base is immutable, writes belong to the
//! delta of PR 6):
//! - A session that holds the compact base serves `memory`, `import`, `load` and `sessionLimit`. Every other operation is refused with
//!   `{"ok": false, "error": "graphForm", "op": ..., "graphForm": "compact"}`: the session is not converted and not changed, since a
//!   silent conversion would hold the flat copy again and drop the saving without a word. The host imports again with `flat`.
//! - A request for `compact` that the session cannot honour leaves it flat: an import that keeps every node (the view is the whole
//!   graph: scope sessions, small graphs), an import that lays out at once (`layout: "now"`, the default), a graph the compact form
//!   does not carry (more than 256 kinds, a node with polygon points or an apex) or one that is too large. `memory` says so
//!   (`graphFormRequested`, `graphFormReason`).
//! - The chunked flat source of ADR 0053 is the flat form's own concern and is not touched: a compact session never holds it.
use arqlet_model::compact::{CompactError, CompactWhole};
use arqlet_model::Snapshot;
use serde_json::{json, Value};

/// The form of the whole graph a session holds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GraphForm {
    #[default]
    Flat,
    Compact,
}

impl GraphForm {
    pub fn name(self) -> &'static str {
        match self {
            GraphForm::Flat => "flat",
            GraphForm::Compact => "compact",
        }
    }

    /// The `graphForm` of a request: `None` when it is absent (`null` is refused, in a session and in a stateless request alike), a refusal text for any other value than the two names.
    pub fn of_request(v: &Value) -> Result<Option<GraphForm>, String> {
        match v.get("graphForm") {
            None => Ok(None),
            Some(Value::String(s)) if s == "flat" => Ok(Some(GraphForm::Flat)),
            Some(Value::String(s)) if s == "compact" => Ok(Some(GraphForm::Compact)),
            Some(_) => Err("graphForm must be \"flat\" or \"compact\"".into()),
        }
    }

    /// The form of a session whose import names none: `flat`, except in a test run with the environment switch
    /// `ARQLET_GRAPH_FORM=compact` (cargo feature `graph-form-env`, off by default: the core reads no environment otherwise).
    pub fn run_default() -> GraphForm {
        #[cfg(feature = "graph-form-env")]
        if std::env::var("ARQLET_GRAPH_FORM").is_ok_and(|f| f == "compact") {
            return GraphForm::Compact;
        }
        GraphForm::Flat
    }
}

/// The operations a session that holds the compact base answers; the others are refused (`refusal`).
/// `v` is the request when the caller has parsed it: a request that needs more than the op's name decides on it (`query` with `view`).
pub(crate) fn served_on_compact(op: Option<&str>, v: Option<&Value>) -> bool {
    match op {
        Some("memory" | "import" | "load" | "sessionLimit") => true,
        // Provisional (PR 6): read in place over the columns. `view: true` maps the answer onto the view with the flat whole graph.
        Some("query") => v.is_none_or(|v| v.get("view").and_then(Value::as_bool) != Some(true)),
        // Provisional (PR 6 slice 2): read through the structures kept over the columns, with owned nodes and edges (`ReadGraph`).
        // A request that would need the whole graph as `&Node` is refused by the read itself with the same answer (`trace::compact_serves`).
        Some("find" | "neighbourhood" | "details") => true,
        // Provisional (ADR 0054, S3): writes through a delta over the base, the reads of the rows and the snapshot, and the fold.
        Some(op) => {
            written_on_compact(op) || matches!(op, "fold" | "hold" | "release" | "holdBudget")
        }
        None => false,
    }
}

/// Provisional (ADR 0054, S3): the operations a compact session runs on the plain whole graph made from base and delta
/// (`EngineSession::run_on_compact`): `patch` also writes the result back as the next delta.
pub(crate) fn written_on_compact(op: &str) -> bool {
    matches!(op, "patch" | "exportRows" | "diffRows" | "export")
}

/// Provisional (ADR 0054, S3): the refusal of a write the compact form cannot hold (it would need more than 256 kinds, or a shape
/// the columns do not carry): nothing is applied.
pub(crate) fn write_refusal(why: CompactError) -> Value {
    let what = match why {
        CompactError::TooManyKinds => "more than 256 kinds among the live elements",
        CompactError::TooLarge => "more elements, keys or text than the compact form holds",
        CompactError::ShapeGeometry => "a node with an apex or polygon points",
    };
    json!({"ok": false, "error": "graphForm", "op": "patch", "graphForm": "compact",
        "message": format!("the compact form cannot hold this write ({what}); nothing was applied (a fold frees the keys of removed elements and the kinds only they had; else import with graphForm \"flat\")")})
}

/// The refusal of `op` on a session that holds the compact base.
pub(crate) fn refusal(op: Option<&str>) -> Value {
    let name = op.unwrap_or("(none)");
    json!({"ok": false, "error": "graphForm", "op": name, "graphForm": "compact",
        "message": format!("{name} is not supported on a session with graphForm \"compact\" yet (the compact base serves memory, query, find, neighbourhood, details, patch, exportRows, diffRows, export, fold, hold and release; import again with graphForm \"flat\")")})
}

/// Moves the whole graph of a deferred, bounded snapshot into the compact base (`full_graph` is dropped, `source_bounded` stays).
/// The reason it stays flat is the error.
pub(crate) fn compact_snapshot(snapshot: &mut Snapshot) -> Result<(), &'static str> {
    let Some(full) = snapshot.full_graph.as_ref() else {
        return Err("unbounded");
    };
    let base = CompactWhole::from_source(full).map_err(|e| match e {
        CompactError::TooManyKinds => "tooManyKinds",
        CompactError::TooLarge => "tooLarge",
        CompactError::ShapeGeometry => "shapeGeometry",
    })?;
    snapshot.compact_whole = Some(std::sync::Arc::new(base));
    snapshot.full_graph = None;
    Ok(())
}
