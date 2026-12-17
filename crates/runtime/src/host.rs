//! Provisional (#932): what a native host installs around the engine, in one place. The Node adapter (`crates/node`) uses these
//! functions itself, so a Rust host that links the crate in its own addon gets the same refusals and answers without copying
//! adapter code. The core stays synchronous and free of threads and I/O; the host decides which thread runs a call.
//!
//! A host installs, in this order:
//!
//! 1. the clock for phase timings (`timings: true` on a request): [`install_clock`], once per process (WASM hosts install the
//!    browser's `performance.now` instead; the layout never reads the clock);
//! 2. the sessions: a [`SharedSessionStore`] with an optional limit in bytes over all of them
//!    ([`SharedSessionStore::with_limit`], least recently used idle session dropped beyond it), and per session an optional byte cap
//!    ([`SharedSessionStore::open_with_cap`]; a growing request over it is answered `tooLarge` and changes nothing);
//! 3. per call: the cancel flag ([`CancelFlag`], set from another thread; the call answers `cancelled`, see [`guard`](crate::guard))
//!    and the panic guard ([`guarded`]), both done by [`run_session`].
//!
//! ```
//! use arqlet_runtime::host;
//! use arqlet_runtime::shared_sessions::{SharedSessionStore, Writes};
//! host::install_clock();
//! let store = SharedSessionStore::with_limit(None);
//! let id = store.open_with_cap(Writes::Copy, None);
//! let request = r#"{"op": "import", "limit": 10, "timings": true,
//!   "graph": {"nodes": [{"id": "a", "kind": "fn", "label": "A"}], "edges": []}}"#;
//! let answer = host::run_session(&store, id, request, None);
//! assert!(answer.contains(r#""timings""#));
//! ```
use crate::guard::{run_cancellable, CancelFlag};
use crate::shared_sessions::SharedSessionStore;

/// A panic inside the engine becomes an error answer `{"ok": false, "error": "Engine panic: ..."}` instead of unwinding into the
/// host (in a native addon, unwinding across the boundary aborts the process).
pub fn guarded(work: impl FnOnce() -> String) -> String {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)) {
        Ok(answer) => answer,
        Err(payload) => {
            let message = payload
                .downcast_ref::<&str>()
                .map(|s| s.to_string())
                .or_else(|| payload.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "unknown".into());
            serde_json::json!({"ok": false, "error": format!("Engine panic: {message}")})
                .to_string()
        }
    }
}

/// Installs the process clock for phase timings (`timings: true` on a request), measured in ms from the first call; the layout
/// never reads it. Phase timings are collected once per process: with several calls running at once, a request's timings can
/// include another's phases. Later calls change nothing.
#[cfg(not(target_arch = "wasm32"))]
pub fn install_clock() {
    static ORIGIN: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    ORIGIN.get_or_init(std::time::Instant::now);
    crate::clock::install(|| {
        ORIGIN
            .get()
            .map_or(0., |o| o.elapsed().as_secs_f64() * 1000.)
    });
}

/// One request on session `id` of `store`, as the Node adapter runs it: under the panic guard, and with `cancel` (when given) as
/// the call's cancel flag. A flag already set answers `{"ok": false, "error": "cancelled", "cancelled": true}` without running
/// the request; a flag set while a read runs makes the read answer so, and the session stays as it was.
pub fn run_session(
    store: &SharedSessionStore,
    id: u64,
    request: &str,
    cancel: Option<CancelFlag>,
) -> String {
    guarded(|| run_cancellable(cancel, || store.run(id, request)))
}
