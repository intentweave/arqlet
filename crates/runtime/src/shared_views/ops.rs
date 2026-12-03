//! Provisional (#396): the sources, views and view cache of a `SharedViewStore` as protocol requests (`op`), for the hosts that
//! speak the request protocol: the session process (`layout-command --sessions`) and anything that holds a store. Every
//! answer is, byte for byte, what the store's method answers; the request only names the method and carries its text.
//!
//! | `op` | fields | store method |
//! |---|---|---|
//! | `openSource` | the request of `open_source` (`graph`, `id`?) | `open_source` |
//! | `sourceRun` | `source`, `request` | `source_run` |
//! | `sourceRead` | `source`, `request` (a `query`, answered without a view) | `source_read` |
//! | `closeSource` | `source` | `close_source` → `{ok, closed}` |
//! | `openView` | `source`, `request` (`limit`, `options`, `viewKey`, ...) | `open_view` |
//! | `viewRun` | `view`, `request` | `view_run` |
//! | `closeView` | `view` | `close_view` → `{ok, closed}` |
//! | `viewCache` | `source`, `cache` (the request of `cache_request_text`, with `now`) | `cache_request_text` |
//! | `cacheStats` | | `cache_stats` |
//! | `cacheSweep` | `now` | `cache_sweep` → `{ok, expired}` |
//! | `views` | | `list` |
//!
//! Time is always passed by the host (`now`, in the unit of the leases' `ttlMs`); the store reads no clock. Revisions and stale
//! checks are those of the methods: nothing here looks at them.
use super::SharedViewStore;
use serde::Deserialize;
use serde_json::{json, value::RawValue};

/// The operations of this table.
pub const VIEW_OPS: [&str; 11] = [
    "openSource",
    "sourceRun",
    "sourceRead",
    "closeSource",
    "openView",
    "viewRun",
    "closeView",
    "viewCache",
    "cacheStats",
    "cacheSweep",
    "views",
];

#[derive(Deserialize)]
struct Message<'a> {
    op: String,
    source: Option<u64>,
    view: Option<u64>,
    now: Option<u64>,
    #[serde(borrow)]
    request: Option<&'a RawValue>,
    #[serde(borrow)]
    cache: Option<&'a RawValue>,
}

fn error(text: &str) -> String {
    json!({"ok": false, "error": text}).to_string()
}

/// Whether `input` names one of the operations of the table (cheap: the text is not parsed).
pub fn is_view_op(input: &str) -> bool {
    input.contains("\"op\"")
        && crate::protocol::peek_field(input, "op")
            .and_then(|o| o.as_str().map(|s| VIEW_OPS.contains(&s)))
            .unwrap_or(false)
}

impl SharedViewStore {
    /// Runs one request of the table; `None` when it names another operation.
    pub fn dispatch(&self, input: &str) -> Option<String> {
        if !is_view_op(input) {
            return None;
        }
        let m: Message = match serde_json::from_str(input) {
            Ok(m) => m,
            Err(e) => return Some(error(&e.to_string())),
        };
        let need =
            |what: &str, v: Option<u64>| v.ok_or_else(|| error(&format!("`{what}` is required")));
        let body = |r: Option<&RawValue>, what: &str| {
            r.map(|r| r.get().to_string())
                .ok_or_else(|| error(&format!("`{what}` is required")))
        };
        let run = || -> Result<String, String> {
            Ok(match m.op.as_str() {
                "openSource" => self.open_source(input),
                "sourceRun" => {
                    self.source_run(need("source", m.source)?, &body(m.request, "request")?)
                }
                "sourceRead" => {
                    self.source_read(need("source", m.source)?, &body(m.request, "request")?)
                }
                "closeSource" => {
                    json!({"ok": true, "closed": self.close_source(need("source", m.source)?)})
                        .to_string()
                }
                "openView" => {
                    self.open_view(need("source", m.source)?, &body(m.request, "request")?)
                }
                "viewRun" => self.view_run(need("view", m.view)?, &body(m.request, "request")?),
                "closeView" => {
                    json!({"ok": true, "closed": self.close_view(need("view", m.view)?)})
                        .to_string()
                }
                "viewCache" => {
                    self.cache_request_text(need("source", m.source)?, &body(m.cache, "cache")?)
                }
                "cacheStats" => self.cache_stats(),
                "cacheSweep" => {
                    let now = m.now.ok_or_else(|| {
                        error("`now` (a number) is required: the host passes the time")
                    })?;
                    json!({"ok": true, "expired": self.cache_sweep(now)}).to_string()
                }
                _ => self.list(),
            })
        };
        Some(run().unwrap_or_else(|e| e))
    }
}
