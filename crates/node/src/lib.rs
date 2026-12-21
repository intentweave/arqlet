//! Provisional (ADR 0030, ADR 0023 S1): the engine as a native Node.js module (Node-API through napi-rs). The same entry
//! points as the WASM adapter (`crates/wasm`): `dispatch` on JSON text, and sessions whose snapshot stays in the module
//! (open, run, close, the scene's and the overview's columns), with `memory` and `release` answered with the module's
//! live heap. The answers are the same bytes as the WASM engine's and the native binaries' (`tools/platform-parity.mjs
//! --node`).
//!
//! Every call that computes runs as an asynchronous task on libuv's thread pool (`napi_create_async_work`): the request
//! text is copied out of JavaScript on the main thread, the engine runs on a pool thread, and the answer text is handed
//! back on the main thread, so the event loop stays free during a layout. Sessions live in one
//! `arqlet_runtime::shared_sessions::SharedSessionStore` per `NativeEngine`: different sessions run in parallel, a session
//! runs one request at a time (its own lock), and the store's book (map, weights, least-recently-used order) is locked
//! only briefly, never during a computation. The JavaScript loader (`packages/node`) sends a session's next request only
//! after the answer to the previous one, so they also run in order.
//!
//! Reads of a session (`sessionRead`, #553) run on the module's own threads, more than the cores, so that a short read is not
//! queued behind slow ones in libuv's pool of four; the shared store lets them run together.
//!
//! Only this crate touches Node; the engine's crates stay free of it (CLAUDE.md).
#![deny(clippy::all)]

use arqlet_runtime::engine_session::{RecordLoader, RecordWriter};
use arqlet_runtime::shared_sessions::{Missing, SharedSessionStore, Writes};
use arqlet_runtime::shared_views::SharedViewStore;
use napi::bindgen_prelude::{AsyncTask, Buffer};
use napi::threadsafe_function::{ThreadsafeFunction, ThreadsafeFunctionCallMode};
use napi::{Env, Task};
use napi_derive::napi;
use std::sync::Arc;

/// Provisional (#488): gives the allocator's free pages back to the operating system, where the platform has a call for it. Freed
/// memory stays in the process's resident set until the allocator returns it (the live heap, `heapBytes`, is the engine's own
/// count of what is allocated and not freed, and does fall). On glibc this is `malloc_trim(0)`, on macOS
/// `malloc_zone_pressure_relief`; elsewhere (Windows, musl) nothing is done. Only this host layer calls it: the core has no platform
/// call. Answers whether the platform has such a call (not whether anything was returned).
///
/// # Safety
/// Not an `unsafe fn`: the calls inside take no pointer from the caller and may run on any thread.
fn trim_allocator() -> bool {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        extern "C" {
            fn malloc_trim(pad: usize) -> i32;
        }
        // SAFETY: `malloc_trim` is glibc's documented call; it takes no pointer and may be called from any thread.
        unsafe {
            malloc_trim(0);
        }
        true
    }
    #[cfg(target_os = "macos")]
    {
        extern "C" {
            fn malloc_zone_pressure_relief(zone: *mut std::ffi::c_void, goal: usize) -> usize;
        }
        // SAFETY: a null zone means all zones; a goal of 0 means as much as can be returned. Documented in `<malloc/malloc.h>`,
        // callable from any thread.
        unsafe {
            malloc_zone_pressure_relief(std::ptr::null_mut(), 0);
        }
        true
    }
    #[cfg(not(any(all(target_os = "linux", target_env = "gnu"), target_os = "macos")))]
    {
        false
    }
}

/// V8's longest string, in UTF-16 units (2^29 - 24, about 512 MiB). `ARQLET_STRING_LIMIT` lowers it for tests (read once).
fn string_limit() -> usize {
    static LIMIT: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *LIMIT.get_or_init(|| {
        std::env::var("ARQLET_STRING_LIMIT")
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
            .filter(|n| *n > 0)
            .unwrap_or(536_870_888)
            .min(536_870_888)
    })
}

/// Provisional (#614): an answer text that V8 cannot hold as a string is replaced by a refusal that names the bytes calls
/// (`runBytes`, `sessionRunBytes`), instead of the failure napi would raise while making the string. The call has run; a read
/// changed nothing. The count is in UTF-16 units, made only when the byte length is over the limit (UTF-16 units never exceed bytes).
fn fit(answer: String) -> String {
    let limit = string_limit();
    if answer.len() <= limit {
        return answer;
    }
    let length = answer.encode_utf16().count();
    if length <= limit {
        return answer;
    }
    serde_json::json!({
        "ok": false,
        "error": "tooLargeForString",
        "length": length,
        "limit": limit,
        "hint": "the answer is longer than a JavaScript string can be; repeat a read with the bytes call (run.bytes, session.bytes), which answers it in full; a write has taken effect",
    })
    .to_string()
}

/// The engine: `dispatch` and a store of sessions. Provisional.
#[napi]
pub struct NativeEngine {
    store: Arc<SharedSessionStore>,
    /// Provisional (ADR 0033 step 2, #366): the sources and views of the engine, beside the sessions.
    views: Arc<SharedViewStore>,
    /// Provisional (#911): the streamed exports and loads of the binary record that are open.
    records: Arc<Records>,
}

#[napi]
impl NativeEngine {
    /// A new engine with its own sessions. `sessionBytes` limits the sessions' estimated weight together (the least
    /// recently used idle session is dropped beyond it); without it there is no limit.
    #[napi(constructor)]
    pub fn new(session_bytes: Option<f64>) -> Self {
        arqlet_runtime::host::install_clock();
        let limit = session_bytes
            .filter(|b| b.is_finite() && *b >= 0.)
            .map(|b| b as usize);
        NativeEngine {
            store: Arc::new(SharedSessionStore::with_limit(limit)),
            views: Arc::new(SharedViewStore::with_limit(limit)),
            records: Arc::default(),
        }
    }

    /// Runs one request (JSON text) through `dispatch` on the thread pool; resolves with the answer (JSON text).
    #[napi(ts_return_type = "Promise<string>")]
    pub fn run(&self, request: String) -> AsyncTask<RunTask> {
        // Provisional (#396): `openSource`, `viewCache` and the other operations on sources and views run on the engine's store.
        let views = arqlet_runtime::shared_views::ops::is_view_op(&request)
            .then(|| Arc::clone(&self.views));
        AsyncTask::new(RunTask {
            request,
            session: None,
            cancel: None,
            views,
        })
    }

    /// Provisional (#600, ADR 0046 section 3.3): `run` with bytes beside the request and beside the answer, outside any session.
    /// `{"op": "import", "bytes": true}` reads the graph file in `bytes` (read in the pool's thread without a copy; the host must not
    /// modify it until the promise settles) and answers as `run` answers the import of the same graph as JSON; another request with a
    /// buffer is refused (`unexpectedBytes`).
    #[napi(ts_return_type = "Promise<FramedAnswer>")]
    pub fn dispatch_framed(
        &self,
        request: String,
        bytes: Option<Buffer>,
    ) -> AsyncTask<DispatchFramedTask> {
        AsyncTask::new(DispatchFramedTask { request, bytes })
    }

    /// Provisional (#614): `run` with the request as UTF-8 bytes and the answer as bytes, for texts above V8's string limit
    /// (about 512 MiB). The same answer, byte for byte.
    #[napi(ts_return_type = "Promise<Buffer>")]
    pub fn run_bytes(&self, request: Buffer) -> AsyncTask<RunBytesTask> {
        // Whether it is a view operation is decided in the task, off the main thread (the text may be hundreds of MiB).
        AsyncTask::new(RunBytesTask {
            request,
            session: None,
            cancel: None,
            views: Some(Arc::clone(&self.views)),
        })
    }

    /// Provisional (#614): `sessionRun` with the request as UTF-8 bytes and the answer as bytes (see `runBytes`).
    #[napi(ts_return_type = "Promise<Buffer>")]
    pub fn session_run_bytes(
        &self,
        id: u32,
        request: Buffer,
        cancel: Option<&CancelToken>,
    ) -> AsyncTask<RunBytesTask> {
        AsyncTask::new(RunBytesTask {
            request,
            session: Some((Arc::clone(&self.store), u64::from(id))),
            cancel: cancel.map(|t| Arc::clone(&t.flag)),
            views: None,
        })
    }

    /// Opens an empty session and answers its handle (never 0; handles are not reused). Provisional (ADR 0041, decision 5,
    /// addendum): `writes` is `"copy"` (the default: a write builds beside the published revision, readers never wait) or
    /// `"inPlace"` (a write takes the revision out and edits it in place when nobody holds it; a reader that arrives meanwhile waits
    /// for the write; for sessions nobody reads while they are written). It is this session's alone. Any other text is an error.
    /// Provisional (#590): `max_bytes` gives the session a byte cap in the portable model of `arqlet_runtime::cap`: a growing request
    /// that would take it over is answered `{ok: false, error: "tooLarge", bytes, cap, held}` and changes nothing. A whole number of
    /// at least 1 (below 2^53), or none.
    #[napi]
    pub fn open_session(
        &self,
        writes: Option<String>,
        max_bytes: Option<f64>,
    ) -> napi::Result<u32> {
        let writes = match writes.as_deref() {
            None => Writes::Copy,
            Some(text) => Writes::parse(text).ok_or_else(|| {
                napi::Error::from_reason(format!(
                    "Unknown writes option {text:?} (expected \"copy\" or \"inPlace\")"
                ))
            })?,
        };
        let cap = match max_bytes {
            None => None,
            Some(n) if n.fract() == 0.0 && (1.0..9_007_199_254_740_992.0).contains(&n) => {
                Some(n as u64)
            }
            Some(_) => {
                return Err(napi::Error::from_reason(
                    "maxBytes must be a whole number of at least 1 (below 2^53)",
                ))
            }
        };
        // Handles count up from 1; more than 2^32 sessions in one engine would wrap, which a host does not reach.
        Ok(self.store.open_with_cap(writes, cap) as u32)
    }

    /// Provisional (#911): opens `{"op": "export", "format": "binary"}` on session `id` as a stream of chunks, on the thread pool:
    /// resolves with the answer text (with `size`, the length of the file) and a handle for `recordExportNext` (0: no file to read,
    /// the answer says why). The export holds its own copy of the session's snapshot as it was.
    #[napi(ts_return_type = "Promise<RecordOpened>")]
    pub fn record_export_open(&self, id: u32, request: String) -> AsyncTask<RecordOpenTask> {
        AsyncTask::new(RecordOpenTask {
            store: Arc::clone(&self.store),
            records: Arc::clone(&self.records),
            id: u64::from(id),
            request,
        })
    }

    /// Provisional (#911): the next chunk of an open export, of at most `max` bytes (made on the pool's thread); resolves with
    /// `null` when the file is written (the handle is then closed).
    #[napi(ts_return_type = "Promise<Buffer | null>")]
    pub fn record_export_next(&self, handle: u32, max: u32) -> AsyncTask<RecordNextTask> {
        AsyncTask::new(RecordNextTask {
            records: Arc::clone(&self.records),
            handle,
            max: max as usize,
        })
    }

    /// Provisional (#911): closes an export before its end. An unknown handle is ignored.
    #[napi]
    pub fn record_export_close(&self, handle: u32) {
        lock(&self.records.exports).remove(&handle);
    }

    /// Provisional (#911): opens a streamed `{"op": "load", "bytes": true}` into session `id`, on the thread pool (it reads the
    /// session's byte cap): resolves with a handle for `recordImportFeed`, or 0 for an unknown session.
    #[napi(ts_return_type = "Promise<number>")]
    pub fn record_import_open(&self, id: u32, request: String) -> AsyncTask<RecordImportOpenTask> {
        AsyncTask::new(RecordImportOpenTask {
            store: Arc::clone(&self.store),
            records: Arc::clone(&self.records),
            id: u64::from(id),
            request,
        })
    }

    /// Provisional (#911): the next bytes of the file, read on a pool thread (the `Buffer` is read in place; do not modify it until
    /// the promise settles). Resolves with `null` when accepted, else with the refusal as answer text (the handle is then closed).
    #[napi(ts_return_type = "Promise<string | null>")]
    pub fn record_import_feed(&self, handle: u32, bytes: Buffer) -> AsyncTask<RecordFeedTask> {
        AsyncTask::new(RecordFeedTask {
            records: Arc::clone(&self.records),
            handle,
            bytes,
        })
    }

    /// Provisional (#911): ends a streamed load: resolves with the answer of the `load` (or the refusal); the handle is closed.
    #[napi(ts_return_type = "Promise<string>")]
    pub fn record_import_finish(&self, handle: u32) -> AsyncTask<RecordFinishTask> {
        AsyncTask::new(RecordFinishTask {
            store: Arc::clone(&self.store),
            records: Arc::clone(&self.records),
            handle,
        })
    }

    /// Provisional (#911): closes a streamed load before its end. An unknown handle is ignored.
    #[napi]
    pub fn record_import_close(&self, handle: u32) {
        lock(&self.records.loads).remove(&handle);
    }

    /// Closes a session and frees its snapshot; answers whether it was open. A request running on it still answers.
    #[napi]
    pub fn close_session(&self, id: u32) -> bool {
        self.records.drop_session(u64::from(id));
        self.store.close(u64::from(id))
    }

    /// Runs one request (JSON text, without `snapshot`) on session `id` on the thread pool; resolves with the answer.
    ///
    /// With a `CancelToken` (provisional, #353) the call can be cancelled from JavaScript while it runs: a read (`query`,
    /// `neighbourhood`, `details`, `find`) notices the token between its steps and answers
    /// `{"ok": false, "cancelled": true, "error": "cancelled"}`, leaving the session as it was; a token that is cancelled
    /// before the call starts answers so at once. Any other call ignores the token (it runs to its end).
    #[napi(ts_return_type = "Promise<string>")]
    pub fn session_run(
        &self,
        id: u32,
        request: String,
        cancel: Option<&CancelToken>,
    ) -> AsyncTask<RunTask> {
        AsyncTask::new(RunTask {
            request,
            session: Some((Arc::clone(&self.store), u64::from(id))),
            cancel: cancel.map(|t| Arc::clone(&t.flag)),
            views: None,
        })
    }

    /// Provisional (ADR 0046, stage 1): `sessionRun` with bytes beside the request and beside the answer, on the thread pool.
    /// `{"op": "export", "format": "binary"}` resolves with the snapshot file in `bytes`; `{"op": "load", "bytes": true}` reads
    /// the `Buffer` given here (read in the pool's thread without a copy; the host must not modify it until the promise
    /// settles). Another request with a buffer is refused (`unexpectedBytes`). The file is never turned into a string, so it
    /// is not bound by V8's string limit.
    #[napi(ts_return_type = "Promise<FramedAnswer>")]
    pub fn session_run_framed(
        &self,
        id: u32,
        request: String,
        bytes: Option<Buffer>,
    ) -> AsyncTask<FramedTask> {
        AsyncTask::new(FramedTask {
            store: Arc::clone(&self.store),
            id: u64::from(id),
            request,
            bytes,
        })
    }

    /// Provisional (#553): a read (`query`, `neighbourhood`, `details`, `find`, `trace`) of session `id` on the engine's own
    /// read threads instead of libuv's pool; `callback(answer)` is called on the main thread with the answer text.
    ///
    /// libuv's pool has four threads by default and also serves the other calls: four slow reads in flight fill it, and a read
    /// that takes a millisecond then waits for one of them to finish (seconds). The read threads outnumber the cores
    /// (`ARQLET_READ_THREADS`, default `max(16, 4 * cores)`), so the system's scheduler gives a short read its share of the
    /// cores while long reads run. A full-pass read (`query`, `exportRows`, `diffRows`; #788) waits for a slot when
    /// `ARQLET_HEAVY_READS` of them run already (see `heavy_limit`) and one of them has run for less than a quarter of a second; the other reads are not held back. The answers are the bytes of `sessionRun`; the loader (`packages/node`) sends only reads here.
    #[napi]
    pub fn session_read(
        &self,
        id: u32,
        request: String,
        cancel: Option<&CancelToken>,
        callback: ThreadsafeFunction<String, ()>,
    ) -> bool {
        let store = Arc::clone(&self.store);
        let flag = cancel.map(|t| Arc::clone(&t.flag));
        let heavy = is_heavy_read(&request);
        // ADR 0054, S0 (#788 step 1): the read takes its revision here, on the calling thread (an `Arc` clone, no waiting), so that
        // a write sent after it need not wait for it. `false` when a write is editing the session in place: the read is then not
        // pinned and runs when a thread takes it, as before, and the loader orders the next write after it.
        let pinned = store.pin_read(u64::from(id), &request);
        let is_pinned = pinned.is_some();
        read_pool().submit(
            heavy,
            Box::new(move || {
                let answer = arqlet_runtime::host::guarded(|| {
                    let answer = arqlet_runtime::guard::run_cancellable(flag, || match &pinned {
                        Some(pinned) => store.run_at(u64::from(id), pinned, &request),
                        None => store.run(u64::from(id), &request),
                    });
                    with_heap(&request, answer)
                });
                callback.call(Ok(fit(answer)), ThreadsafeFunctionCallMode::NonBlocking);
            }),
        );
        is_pinned
    }

    /// Runs a `columns` request, or an `overview` request with `columns: true` (`overview`), on session `id` and copies
    /// the numbers out under the same hold of the session; resolves with the answer and one buffer per listed column, in
    /// the order of the answer's `columns` list. The buffers are copies: they stay valid after later requests.
    #[napi(ts_return_type = "Promise<ColumnsAnswer>")]
    pub fn session_columns(
        &self,
        id: u32,
        request: String,
        overview: bool,
    ) -> AsyncTask<ColumnsTask> {
        AsyncTask::new(ColumnsTask {
            store: Arc::clone(&self.store),
            id: u64::from(id),
            request,
            overview,
        })
    }

    /// Provisional (#491): how many reads took the exclusive way so far (a measurement; see `SharedSessionStore::exclusive_reads`).
    #[napi]
    pub fn exclusive_reads(&self) -> f64 {
        self.store.exclusive_reads() as f64
    }

    /// Provisional (ADR 0054, S0): how many replaced revisions each session keeps for reads that name them, and the most bytes they
    /// may weigh together beside the published one (`bytes` omitted: no limit). `0` (the default) keeps none.
    #[napi]
    pub fn set_revision_budget(&self, count: u32, bytes: Option<f64>) {
        self.store
            .set_revision_budget(arqlet_runtime::shared_sessions::RevisionBudget {
                count: count as usize,
                bytes: bytes.map_or(usize::MAX, |b| b as usize),
            });
    }

    /// The open sessions: `{"ok": true, "sessions": [ids], "bytes": n, "evicted": n}` (JSON text).
    #[napi]
    pub fn sessions(&self) -> String {
        self.store.list()
    }

    /// Provisional (ADR 0033 step 2, #366): opens a source on a graph (`{"graph": {...}}`, JSON text) on the thread pool;
    /// resolves with `{ok, source, sourceRevision, nodes, edges}`.
    #[napi(ts_return_type = "Promise<string>")]
    pub fn open_source(&self, request: String) -> AsyncTask<ViewTask> {
        AsyncTask::new(ViewTask {
            views: Arc::clone(&self.views),
            call: ViewCall::OpenSource,
            request,
            cancel: None,
        })
    }

    /// Provisional (#905): `openSource` on the source graph of a binary snapshot record: `request` is `{"bytes": true, "id"?, "lenses"?}`
    /// and `bytes` the record (read in the pool's thread without a copy; the host must not modify it until the promise settles).
    #[napi(ts_return_type = "Promise<string>")]
    pub fn open_source_record(&self, request: String, bytes: Buffer) -> AsyncTask<RecordTask> {
        AsyncTask::new(RecordTask {
            views: Arc::clone(&self.views),
            request,
            bytes,
        })
    }

    /// Provisional (#366): a write to source `id` (`patch`, `payload`, `change`, `diff`): publishes the next source revision.
    #[napi(ts_return_type = "Promise<string>")]
    pub fn source_run(&self, id: u32, request: String) -> AsyncTask<ViewTask> {
        AsyncTask::new(ViewTask {
            views: Arc::clone(&self.views),
            call: ViewCall::SourceRun(u64::from(id)),
            request,
            cancel: None,
        })
    }

    /// Provisional (#366): a `query` answered by source `id` itself, without a view.
    #[napi(ts_return_type = "Promise<string>")]
    pub fn source_read(&self, id: u32, request: String) -> AsyncTask<ViewTask> {
        AsyncTask::new(ViewTask {
            views: Arc::clone(&self.views),
            call: ViewCall::SourceRead(u64::from(id)),
            request,
            cancel: None,
        })
    }

    /// Provisional (#366): opens a view on source `source` (`{"limit": n, "options"?: {...}}`).
    #[napi(ts_return_type = "Promise<string>")]
    pub fn open_view(&self, source: u32, request: String) -> AsyncTask<ViewTask> {
        AsyncTask::new(ViewTask {
            views: Arc::clone(&self.views),
            call: ViewCall::OpenView(u64::from(source)),
            request,
            cancel: None,
        })
    }

    /// Provisional (#366): one request on view `id`. Reads of different views, and of one view, run at the same time; a
    /// `CancelToken` stops a read as for `sessionRun`.
    #[napi(ts_return_type = "Promise<string>")]
    pub fn view_run(
        &self,
        id: u32,
        request: String,
        cancel: Option<&CancelToken>,
    ) -> AsyncTask<ViewTask> {
        AsyncTask::new(ViewTask {
            views: Arc::clone(&self.views),
            call: ViewCall::ViewRun(u64::from(id)),
            request,
            cancel: cancel.map(|t| Arc::clone(&t.flag)),
        })
    }

    /// Provisional (ADR 0033 step 4, #368): one request on the view cache of source `source` (`descriptor`, `viewKey` or
    /// `leaseToken`, optional `request` and `lease`, and `now`, the host's time, required; JSON text). Requests run at the same time.
    #[napi(ts_return_type = "Promise<string>")]
    pub fn cache_run(&self, source: u32, request: String) -> AsyncTask<ViewTask> {
        AsyncTask::new(ViewTask {
            views: Arc::clone(&self.views),
            call: ViewCall::CacheRun(u64::from(source)),
            request,
            cancel: None,
        })
    }

    /// Provisional (#368): what the view cache did (`hits`, `misses`, `forks`, `catchUps`, `expiredLeases`, ...; JSON text).
    #[napi]
    pub fn cache_stats(&self) -> String {
        self.views.cache_stats()
    }

    /// Provisional (#366): closes a view; answers whether it was open. The source stays. Its structures are freed at once (the
    /// live heap falls); the allocator may keep the pages (#488: `trim_memory` asks it to give them back).
    #[napi]
    pub fn close_view(&self, id: u32) -> bool {
        self.views.close_view(u64::from(id))
    }

    /// Provisional (#366): closes a source and its views; answers whether it was open.
    #[napi]
    pub fn close_source(&self, id: u32) -> bool {
        self.views.close_source(u64::from(id))
    }

    /// Provisional (#488): gives the allocator's free pages back to the system (see `trim_allocator`); answers whether this
    /// platform has such a call. Never done on its own (it runs on the caller's thread and can take long on a large heap); a host
    /// that closed views, sources or sessions and wants the resident set to follow calls it.
    #[napi]
    pub fn trim_memory(&self) -> bool {
        trim_allocator()
    }

    /// Provisional (#366): the open sources and views: `{"ok": true, "sources": [ids], "views": [{view, source}], "bytes": n,
    /// "evictedViews": n, "evictedSources": n}` (JSON text).
    #[napi]
    pub fn views(&self) -> String {
        self.views.list()
    }
}

type ReadJob = Box<dyn FnOnce() + Send>;

/// Provisional (#553): the threads that run reads of sessions (`session_read`), started when needed up to a limit, each taking
/// the next job of one queue (first come, first served).
struct ReadPool {
    state: std::sync::Mutex<ReadPoolState>,
    wake: std::sync::Condvar,
    limit: usize,
    /// Provisional (#788): how many full-pass reads run at once.
    heavy_limit: usize,
}

#[derive(Default)]
struct ReadPoolState {
    queue: std::collections::VecDeque<ReadJob>,
    threads: usize,
    idle: usize,
    /// Full-pass reads over the cap, in the order sent; they take no thread while they wait.
    heavy_queue: std::collections::VecDeque<ReadJob>,
    /// The full-pass reads that run: an id and when each started.
    heavy_running: Vec<(u64, std::time::Instant)>,
    next_heavy: u64,
    /// Whether a thread watches the waiting full-pass reads.
    watching: bool,
}

/// Provisional (#788): a running full-pass read that has run this long no longer counts against the cap for a waiting one, so that
/// a short read is never held for long behind slow ones (#553), and the cap only governs reads of the hundreds of milliseconds.
const HEAVY_LONG: std::time::Duration = std::time::Duration::from_millis(250);

impl ReadPool {
    /// `heavy` marks a full-pass read (#788): it runs when fewer than `heavy_limit` of them run, or when all that run have run
    /// for `HEAVY_LONG` already (a short read must not wait for long ones: #553); else it waits (first come, first served) and
    /// takes no thread meanwhile. A finishing one hands its place to the next waiting one on its own thread.
    fn submit(&'static self, heavy: bool, job: ReadJob) {
        if !heavy {
            return self.enqueue(job);
        }
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if !state.heavy_queue.is_empty() || !self.heavy_free(&state) {
            state.heavy_queue.push_back(job);
            if !state.watching {
                state.watching = true;
                drop(state);
                self.watch();
            }
            return;
        }
        let job = self.register(&mut state, job);
        drop(state);
        self.enqueue(job);
    }

    fn heavy_free(&self, state: &ReadPoolState) -> bool {
        state.heavy_running.len() < self.heavy_limit
            || state
                .heavy_running
                .iter()
                .all(|(_, t)| t.elapsed() >= HEAVY_LONG)
    }

    /// Counts a full-pass read as running; the job it returns runs it and then the waiting ones that a place is free for.
    fn register(&'static self, state: &mut ReadPoolState, job: ReadJob) -> ReadJob {
        state.next_heavy += 1;
        let mut id = state.next_heavy;
        state.heavy_running.push((id, std::time::Instant::now()));
        Box::new(move || {
            let mut job = job;
            loop {
                job();
                let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
                state.heavy_running.retain(|(i, _)| *i != id);
                if state.heavy_running.len() >= self.heavy_limit {
                    return;
                }
                let Some(next) = state.heavy_queue.pop_front() else {
                    return;
                };
                state.next_heavy += 1;
                id = state.next_heavy;
                state.heavy_running.push((id, std::time::Instant::now()));
                job = next;
            }
        })
    }

    /// Starts a thread that admits waiting full-pass reads once every running one is long, until none waits.
    fn watch(&'static self) {
        let started = std::thread::Builder::new()
            .name("arqlet-read-watch".into())
            .spawn(move || loop {
                std::thread::sleep(HEAVY_LONG / 5);
                let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
                let mut admitted = Vec::new();
                while !state.heavy_queue.is_empty() && self.heavy_free(&state) {
                    let job = state.heavy_queue.pop_front().expect("not empty");
                    admitted.push(self.register(&mut state, job));
                }
                if state.heavy_queue.is_empty() {
                    state.watching = false;
                }
                let done = !state.watching;
                drop(state);
                for job in admitted {
                    self.enqueue(job);
                }
                if done {
                    return;
                }
            });
        if started.is_err() {
            // No watcher: the waiting reads wait for a finishing one (a place frees then).
            self.state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .watching = false;
        }
    }

    fn enqueue(&'static self, job: ReadJob) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.queue.push_back(job);
        // An idle thread takes it; otherwise one more starts, up to the limit.
        if state.idle >= state.queue.len() || state.threads >= self.limit {
            drop(state);
            self.wake.notify_one();
            return;
        }
        state.threads += 1;
        drop(state);
        let started = std::thread::Builder::new()
            .name("arqlet-read".into())
            .spawn(move || self.work());
        if started.is_err() {
            // No thread to be had: an earlier thread takes the job; with none, it runs here.
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            state.threads -= 1;
            if state.threads == 0 {
                if let Some(job) = state.queue.pop_front() {
                    drop(state);
                    job();
                }
            }
        }
    }

    fn work(&'static self) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if let Some(job) = state.queue.pop_front() {
                drop(state);
                job();
                state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            } else {
                state.idle += 1;
                state = self.wake.wait(state).unwrap_or_else(|e| e.into_inner());
                state.idle -= 1;
            }
        }
    }
}

fn read_pool() -> &'static ReadPool {
    static POOL: std::sync::OnceLock<ReadPool> = std::sync::OnceLock::new();
    POOL.get_or_init(|| {
        let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
        let limit = std::env::var("ARQLET_READ_THREADS")
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
            .filter(|n| *n > 0)
            .unwrap_or_else(|| (4 * cores).max(16));
        ReadPool {
            state: Default::default(),
            wake: std::sync::Condvar::new(),
            limit,
            heavy_limit: heavy_limit(cores),
        }
    })
}

/// Provisional (#788): the full-pass reads are `query`, `exportRows` and `diffRows` (they scan the graph or its rows; `neighbourhood`,
/// `details`, `find`, `trace` and a plain `content` stay short). Decided by the operation only: a `query` that is a short walk
/// counts as one too.
fn is_heavy_read(request: &str) -> bool {
    matches!(
        serde_json::from_str::<serde_json::Value>(request)
            .ok()
            .as_ref()
            .and_then(|v| v.get("op"))
            .and_then(|v| v.as_str()),
        Some("query" | "exportRows" | "diffRows")
    )
}

/// Provisional (#788): `ARQLET_HEAVY_READS`, else the performance cores (macOS: `hw.perflevel0.physicalcpu`), else half of the
/// available parallelism; at least 1. More heavy reads than that at once ran slower than one after the other (the efficiency
/// cores and the shared caches; `benchmarks/results/parallel-reads-20261215-idle.md`).
fn heavy_limit(cores: usize) -> usize {
    std::env::var("ARQLET_HEAVY_READS")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .filter(|n| *n > 0)
        .or_else(performance_cores)
        .unwrap_or(cores / 2)
        .max(1)
}

#[cfg(target_os = "macos")]
fn performance_cores() -> Option<usize> {
    let out = std::process::Command::new("sysctl")
        .args(["-n", "hw.perflevel0.physicalcpu"])
        .output()
        .ok()?;
    String::from_utf8(out.stdout).ok()?.trim().parse().ok()
}

#[cfg(not(target_os = "macos"))]
fn performance_cores() -> Option<usize> {
    None
}

/// What a `ViewTask` does.
pub enum ViewCall {
    OpenSource,
    SourceRun(u64),
    SourceRead(u64),
    OpenView(u64),
    ViewRun(u64),
    CacheRun(u64),
}

/// `openSource` on a record, on the thread pool (provisional, #905).
pub struct RecordTask {
    views: Arc<SharedViewStore>,
    request: String,
    bytes: Buffer,
}

impl Task for RecordTask {
    type Output = String;
    type JsValue = String;

    fn compute(&mut self) -> napi::Result<String> {
        Ok(arqlet_runtime::host::guarded(|| {
            self.views.open_source_record(&self.request, &self.bytes)
        }))
    }

    fn resolve(&mut self, _env: Env, output: String) -> napi::Result<String> {
        Ok(fit(output))
    }
}

/// A call on the sources and views of the engine, on the thread pool (provisional, #366).
pub struct ViewTask {
    views: Arc<SharedViewStore>,
    call: ViewCall,
    request: String,
    cancel: Option<arqlet_runtime::guard::CancelFlag>,
}

impl Task for ViewTask {
    type Output = String;
    type JsValue = String;

    fn compute(&mut self) -> napi::Result<String> {
        let request = std::mem::take(&mut self.request);
        Ok(arqlet_runtime::host::guarded(|| {
            arqlet_runtime::guard::run_cancellable(self.cancel.take(), || match self.call {
                ViewCall::OpenSource => self.views.open_source(&request),
                ViewCall::SourceRun(id) => self.views.source_run(id, &request),
                ViewCall::SourceRead(id) => self.views.source_read(id, &request),
                ViewCall::OpenView(source) => self.views.open_view(source, &request),
                ViewCall::ViewRun(id) => self.views.view_run(id, &request),
                ViewCall::CacheRun(source) => self.views.cache_request_text(source, &request),
            })
        }))
    }

    fn resolve(&mut self, _env: Env, output: String) -> napi::Result<String> {
        Ok(fit(output))
    }
}

/// Provisional (#353): the cancel flag of one call, set from JavaScript (`cancel()`, from an `AbortSignal`'s listener) and read by
/// the engine on the pool's thread between the steps of a read (`arqlet_runtime::guard`). One token per call.
#[napi]
pub struct CancelToken {
    flag: arqlet_runtime::guard::CancelFlag,
}

#[napi]
impl CancelToken {
    #[napi(constructor)]
    pub fn new() -> Self {
        CancelToken {
            flag: Arc::default(),
        }
    }

    /// Asks the call that holds this token to stop; harmless when it has finished already.
    #[napi]
    pub fn cancel(&self) {
        self.flag.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

impl Default for CancelToken {
    fn default() -> Self {
        Self::new()
    }
}

/// A request through `dispatch` or a session.
pub struct RunTask {
    request: String,
    session: Option<(Arc<SharedSessionStore>, u64)>,
    cancel: Option<arqlet_runtime::guard::CancelFlag>,
    /// Set for a request of `shared_views::ops` (#396).
    views: Option<Arc<SharedViewStore>>,
}

impl RunTask {
    /// One request's answer: stateless `dispatch`, a view operation, or a session's request.
    fn answer(
        request: &str,
        session: &Option<(Arc<SharedSessionStore>, u64)>,
        views: &Option<Arc<SharedViewStore>>,
        cancel: Option<arqlet_runtime::guard::CancelFlag>,
    ) -> String {
        arqlet_runtime::host::guarded(|| match session {
            // As the WASM engine without a publication callback: a progressive refinement's intermediate results are
            // dropped, its final answer is the same.
            None => match views {
                Some(views) => views.dispatch(request).unwrap_or_default(),
                None => arqlet_runtime::dispatch_streaming(request, &mut |_| {}),
            },
            Some((store, id)) => {
                let answer = arqlet_runtime::host::run_session(store, *id, request, cancel);
                with_heap(request, answer)
            }
        })
    }
}

impl Task for RunTask {
    type Output = String;
    type JsValue = String;

    fn compute(&mut self) -> napi::Result<String> {
        let request = std::mem::take(&mut self.request);
        Ok(RunTask::answer(
            &request,
            &self.session,
            &self.views,
            self.cancel.take(),
        ))
    }

    fn resolve(&mut self, _env: Env, output: String) -> napi::Result<String> {
        Ok(fit(output))
    }
}

/// Provisional (#614): a request through `dispatch` or a session, as UTF-8 bytes in a `Buffer` (read in the pool's thread without a
/// copy; the host must not modify, resize or transfer it until the promise settles, and the loader refuses a `SharedArrayBuffer`) and answered as the bytes of the answer text (moved into a `Buffer`, not copied), so that neither passes through a
/// JavaScript string.
pub struct RunBytesTask {
    request: Buffer,
    session: Option<(Arc<SharedSessionStore>, u64)>,
    cancel: Option<arqlet_runtime::guard::CancelFlag>,
    views: Option<Arc<SharedViewStore>>,
}

impl Task for RunBytesTask {
    type Output = Vec<u8>;
    type JsValue = Buffer;

    fn compute(&mut self) -> napi::Result<Vec<u8>> {
        let answer = match std::str::from_utf8(&self.request) {
            Ok(request) => {
                let views = if self.session.is_none()
                    && arqlet_runtime::shared_views::ops::is_view_op(request)
                {
                    &self.views
                } else {
                    &None
                };
                RunTask::answer(request, &self.session, views, self.cancel.take())
            }
            Err(e) => {
                serde_json::json!({"ok": false, "error": format!("The request is not UTF-8: {e}")})
                    .to_string()
            }
        };
        Ok(answer.into_bytes())
    }

    fn resolve(&mut self, _env: Env, output: Vec<u8>) -> napi::Result<Buffer> {
        Ok(Buffer::from(output))
    }
}

/// The answer to a columnar request: the JSON text and the columns' bytes, in the order the answer lists them.
#[napi(object)]
pub struct ColumnsAnswer {
    pub answer: String,
    pub columns: Vec<Buffer>,
}

/// Provisional (#911): the streamed records of an engine. A handle is not reused while the engine lives.
#[derive(Default)]
struct Records {
    next: std::sync::atomic::AtomicU32,
    exports: std::sync::Mutex<
        std::collections::HashMap<u32, (u64, Arc<std::sync::Mutex<RecordWriter>>)>,
    >,
    loads: std::sync::Mutex<std::collections::HashMap<u32, Arc<std::sync::Mutex<Load>>>>,
}

/// A streamed load: the session and request it ends in, and the reader (taken when the file is finished).
struct Load {
    id: u64,
    request: String,
    loader: Option<RecordLoader>,
}

/// The most streamed exports and loads one session may hold open at once; another is refused as `tooManyRecords`.
const MAX_OPEN_RECORDS: usize = 16;

/// The refusal of a stream that would be one more than a session may hold open.
fn too_many() -> String {
    format!(
        r#"{{"ok":false,"error":"tooManyRecords","reason":"a session holds at most {MAX_OPEN_RECORDS} open record streams: finish or close one first"}}"#
    )
}

impl Records {
    /// How many streams of session `id` are open.
    fn open_of(&self, id: u64) -> usize {
        let exports = lock(&self.exports)
            .values()
            .filter(|(s, _)| *s == id)
            .count();
        let loads = lock(&self.loads)
            .values()
            .filter(|l| lock(l).id == id)
            .count();
        exports + loads
    }

    /// Drops every stream of session `id` (the session is closed).
    fn drop_session(&self, id: u64) {
        lock(&self.exports).retain(|_, (s, _)| *s != id);
        lock(&self.loads).retain(|_, l| lock(l).id != id);
    }

    fn handle(&self) -> u32 {
        self.next.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1
    }
}

/// The lock of a table of handles; a panic never held it across a change, so a poisoned lock is used as it is.
fn lock<T>(mutex: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// The answer to `recordExportOpen`: the answer text and the handle of the export (0: none).
#[napi(object)]
pub struct RecordOpened {
    pub json: String,
    pub handle: u32,
}

pub struct RecordOpenTask {
    store: Arc<SharedSessionStore>,
    records: Arc<Records>,
    id: u64,
    request: String,
}

impl Task for RecordOpenTask {
    type Output = (String, u32);
    type JsValue = RecordOpened;

    fn compute(&mut self) -> napi::Result<Self::Output> {
        let request = std::mem::take(&mut self.request);
        if self.records.open_of(self.id) >= MAX_OPEN_RECORDS {
            return Ok((too_many(), 0));
        }
        let mut writer = None;
        let answer = arqlet_runtime::host::guarded(|| {
            let (answer, made) = self.store.export_stream(self.id, &request);
            writer = made;
            answer
        });
        let Some(writer) = writer else {
            return Ok((answer, 0));
        };
        let handle = self.records.handle();
        lock(&self.records.exports)
            .insert(handle, (self.id, Arc::new(std::sync::Mutex::new(writer))));
        // The answer is a JSON object: it says nothing of the handle, which is beside it.
        Ok((answer, handle))
    }

    fn resolve(&mut self, _env: Env, (json, handle): Self::Output) -> napi::Result<RecordOpened> {
        Ok(RecordOpened {
            json: fit(json),
            handle,
        })
    }
}

pub struct RecordNextTask {
    records: Arc<Records>,
    handle: u32,
    max: usize,
}

impl Task for RecordNextTask {
    type Output = Option<Vec<u8>>;
    type JsValue = Option<Buffer>;

    fn compute(&mut self) -> napi::Result<Self::Output> {
        let writer = lock(&self.records.exports)
            .get(&self.handle)
            .map(|(_, w)| Arc::clone(w));
        let max = self.max;
        let chunk = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            writer.and_then(|w| lock(&w).next_chunk(max))
        }));
        match chunk {
            Ok(Some(chunk)) => Ok(Some(chunk)),
            Ok(None) => {
                lock(&self.records.exports).remove(&self.handle);
                Ok(None)
            }
            Err(_) => {
                lock(&self.records.exports).remove(&self.handle);
                Err(napi::Error::from_reason(
                    "Engine panic while writing a record",
                ))
            }
        }
    }

    fn resolve(&mut self, _env: Env, chunk: Self::Output) -> napi::Result<Option<Buffer>> {
        Ok(chunk.map(Buffer::from))
    }
}

pub struct RecordImportOpenTask {
    store: Arc<SharedSessionStore>,
    records: Arc<Records>,
    id: u64,
    request: String,
}

impl Task for RecordImportOpenTask {
    type Output = u32;
    type JsValue = u32;

    fn compute(&mut self) -> napi::Result<u32> {
        let request = std::mem::take(&mut self.request);
        let Some(mut loader) = self.store.record_loader(self.id, &request) else {
            return Ok(0);
        };
        if self.records.open_of(self.id) >= MAX_OPEN_RECORDS {
            loader.refuse(too_many());
        }
        let handle = self.records.handle();
        lock(&self.records.loads).insert(
            handle,
            Arc::new(std::sync::Mutex::new(Load {
                id: self.id,
                request,
                loader: Some(loader),
            })),
        );
        Ok(handle)
    }

    fn resolve(&mut self, _env: Env, handle: u32) -> napi::Result<u32> {
        Ok(handle)
    }
}

pub struct RecordFeedTask {
    records: Arc<Records>,
    handle: u32,
    bytes: Buffer,
}

impl Task for RecordFeedTask {
    type Output = Option<String>;
    type JsValue = Option<String>;

    fn compute(&mut self) -> napi::Result<Self::Output> {
        let Some(load) = lock(&self.records.loads).get(&self.handle).cloned() else {
            return Ok(Some(r#"{"ok":false,"error":"Unknown record"}"#.to_string()));
        };
        let bytes: &[u8] = &self.bytes;
        let refusal = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            match lock(&load).loader.as_mut() {
                Some(loader) => loader.feed(bytes).err(),
                None => Some(r#"{"ok":false,"error":"Unknown record"}"#.to_string()),
            }
        }))
        .unwrap_or_else(|_| {
            Some(r#"{"ok":false,"error":"Engine panic while reading a record"}"#.to_string())
        });
        if refusal.is_some() {
            lock(&self.records.loads).remove(&self.handle);
        }
        Ok(refusal)
    }

    fn resolve(&mut self, _env: Env, refusal: Option<String>) -> napi::Result<Option<String>> {
        Ok(refusal)
    }
}

pub struct RecordFinishTask {
    store: Arc<SharedSessionStore>,
    records: Arc<Records>,
    handle: u32,
}

impl Task for RecordFinishTask {
    type Output = String;
    type JsValue = String;

    fn compute(&mut self) -> napi::Result<String> {
        let Some(load) = lock(&self.records.loads).remove(&self.handle) else {
            return Ok(r#"{"ok":false,"error":"Unknown record"}"#.to_string());
        };
        let (id, request, loader) = {
            let mut load = lock(&load);
            (
                load.id,
                std::mem::take(&mut load.request),
                load.loader.take(),
            )
        };
        let Some(loader) = loader else {
            return Ok(r#"{"ok":false,"error":"Unknown record"}"#.to_string());
        };
        Ok(arqlet_runtime::host::guarded(|| match loader.finish() {
            Ok(decoded) => with_heap(&request, self.store.run_loaded(id, &request, decoded)),
            Err(refusal) => refusal,
        }))
    }

    fn resolve(&mut self, _env: Env, answer: String) -> napi::Result<String> {
        Ok(fit(answer))
    }
}

/// The answer to a framed request: the JSON text and the bytes beside it (a snapshot file), when there are any.
#[napi(object)]
pub struct FramedAnswer {
    pub json: String,
    pub bytes: Option<Buffer>,
}

pub struct FramedTask {
    store: Arc<SharedSessionStore>,
    id: u64,
    request: String,
    bytes: Option<Buffer>,
}

impl Task for FramedTask {
    type Output = (String, Option<Vec<u8>>);
    type JsValue = FramedAnswer;

    fn compute(&mut self) -> napi::Result<Self::Output> {
        let request = std::mem::take(&mut self.request);
        let bytes: &[u8] = self.bytes.as_deref().unwrap_or_default();
        let mut file = None;
        let answer = arqlet_runtime::host::guarded(|| {
            let (answer, out) = self.store.run_framed(self.id, &request, bytes);
            file = out;
            with_heap(&request, answer)
        });
        Ok((answer, file))
    }

    fn resolve(&mut self, _env: Env, (answer, file): Self::Output) -> napi::Result<FramedAnswer> {
        Ok(FramedAnswer {
            json: fit(answer),
            bytes: file.map(Buffer::from),
        })
    }
}

pub struct DispatchFramedTask {
    request: String,
    bytes: Option<Buffer>,
}

impl Task for DispatchFramedTask {
    type Output = (String, Option<Vec<u8>>);
    type JsValue = FramedAnswer;

    fn compute(&mut self) -> napi::Result<Self::Output> {
        let request = std::mem::take(&mut self.request);
        let bytes: &[u8] = self.bytes.as_deref().unwrap_or_default();
        let mut file = None;
        let answer = arqlet_runtime::host::guarded(|| {
            let (answer, out) = arqlet_runtime::dispatch_with(&request, bytes);
            file = out;
            answer
        });
        Ok((answer, file))
    }

    fn resolve(&mut self, _env: Env, (answer, file): Self::Output) -> napi::Result<FramedAnswer> {
        Ok(FramedAnswer {
            json: fit(answer),
            bytes: file.map(Buffer::from),
        })
    }
}

pub struct ColumnsTask {
    store: Arc<SharedSessionStore>,
    id: u64,
    request: String,
    overview: bool,
}

impl Task for ColumnsTask {
    type Output = (String, Vec<Vec<u8>>);
    type JsValue = ColumnsAnswer;

    fn compute(&mut self) -> napi::Result<Self::Output> {
        let request = std::mem::take(&mut self.request);
        let overview = self.overview;
        let mut copied = Vec::new();
        let answer = arqlet_runtime::host::guarded(|| {
            let outcome = self.store.with_session(self.id, |session| {
                let answer = session.run(&request);
                // The numbers as the WASM adapter exposes them (`lw_session_column`, `lw_session_overview_column`), copied
                // while the session is still held, so no later request can change them in between.
                copied = if overview {
                    session
                        .overview_columns()
                        .map(|c| c.columns().iter().map(|(_, col)| bytes_of(col)).collect())
                        .unwrap_or_default()
                } else {
                    session
                        .columns()
                        .map(|c| c.columns().iter().map(|(_, col)| bytes_of(col)).collect())
                        .unwrap_or_default()
                };
                answer
            });
            match outcome {
                Ok((answer, _)) => answer,
                Err(missing) => Missing::answer(missing),
            }
        });
        Ok((answer, copied))
    }

    fn resolve(
        &mut self,
        _env: Env,
        (answer, columns): Self::Output,
    ) -> napi::Result<ColumnsAnswer> {
        Ok(ColumnsAnswer {
            answer: fit(answer),
            columns: columns.into_iter().map(Buffer::from).collect(),
        })
    }
}

/// A column's numbers as bytes, in the platform's byte order (little-endian on every supported platform, as in WASM).
fn bytes_of(column: &arqlet_runtime::columns::Column<'_>) -> Vec<u8> {
    let (ptr, _) = column.raw();
    let len = column.bytes();
    if len == 0 {
        return Vec::new();
    }
    // SAFETY: `raw` points at the column's `bytes()` initialized bytes, owned by the session, which the caller holds
    // locked for the duration of this copy.
    unsafe { std::slice::from_raw_parts(ptr, len) }.to_vec()
}

/// Provisional (ADR 0023, R7): the heap bytes this module has allocated and not freed, counted by a wrapper around the
/// system allocator (one atomic addition per allocation; it changes no result). Answered as `heapBytes` with `memory` and
/// `release`, as the WASM adapter does; there is no linear memory natively, so `linearMemoryBytes` is absent.
///
/// The count is sharded (#977): one counter per cache line, a thread adds to its own (threads are dealt the shards in turn), and the
/// live heap is the sum of them (exact: a block freed by another thread than the one that allocated it makes one shard negative).
/// One shared counter, with an exchange of its peak on every allocation, made eight reads at once cost 7.6 times the CPU time of the
/// same reads one after the other: the cache lines moved between the cores (benchmarks/results/parallel-reads-977-20261221.md).
struct Counting;
const SHARDS: usize = 64;
#[repr(align(128))]
struct Shard(std::sync::atomic::AtomicIsize);
static LIVE: [Shard; SHARDS] = [const { Shard(std::sync::atomic::AtomicIsize::new(0)) }; SHARDS];
static NEXT_SHARD: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
/// The highest live heap seen since the last `memory` or `release` answer (reported as `heapPeakBytes`, then reset to the live
/// heap). Seen: the sum is taken after each `PEAK_EVERY` bytes a thread allocated, so the peak is exact up to that many bytes
/// per thread, and never below the live heap at the answer.
static PEAK: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
const PEAK_EVERY: usize = 1 << 20;

thread_local! {
    static MINE: std::cell::Cell<usize> = const { std::cell::Cell::new(usize::MAX) };
    static SINCE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn shard() -> &'static std::sync::atomic::AtomicIsize {
    let mut at = MINE.with(|m| m.get());
    if at == usize::MAX {
        at = NEXT_SHARD.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % SHARDS;
        MINE.with(|m| m.set(at));
    }
    &LIVE[at].0
}

fn live() -> usize {
    let sum: isize = LIVE
        .iter()
        .map(|s| s.0.load(std::sync::atomic::Ordering::Relaxed))
        .sum();
    sum.max(0) as usize
}

fn grew(by: usize) {
    use std::sync::atomic::Ordering::Relaxed;
    shard().fetch_add(by as isize, Relaxed);
    let since = SINCE.with(|s| {
        s.set(s.get() + by);
        s.get()
    });
    if since >= PEAK_EVERY {
        SINCE.with(|s| s.set(0));
        PEAK.fetch_max(live(), Relaxed);
    }
}

fn shrank(by: usize) {
    shard().fetch_sub(by as isize, std::sync::atomic::Ordering::Relaxed);
}

unsafe impl std::alloc::GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: std::alloc::Layout) -> *mut u8 {
        let p = std::alloc::System.alloc(layout);
        if !p.is_null() {
            grew(layout.size());
        }
        p
    }
    // Forwarded, so large zeroed allocations keep the system's lazily zeroed pages (the default would write the zeros).
    unsafe fn alloc_zeroed(&self, layout: std::alloc::Layout) -> *mut u8 {
        let p = std::alloc::System.alloc_zeroed(layout);
        if !p.is_null() {
            grew(layout.size());
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, layout: std::alloc::Layout) {
        std::alloc::System.dealloc(p, layout);
        shrank(layout.size());
    }
    unsafe fn realloc(&self, p: *mut u8, layout: std::alloc::Layout, size: usize) -> *mut u8 {
        let q = std::alloc::System.realloc(p, layout, size);
        if !q.is_null() {
            if size >= layout.size() {
                grew(size - layout.size());
            } else {
                shrank(layout.size() - size);
            }
        }
        q
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

fn with_heap(request: &str, answer: String) -> String {
    if !arqlet_runtime::memory::is_memory_answer(request, &answer) {
        return answer;
    }
    let live = live();
    let peak = PEAK
        .swap(live, std::sync::atomic::Ordering::Relaxed)
        .max(live);
    arqlet_runtime::memory::with_adapter_heap_peak(request, answer, live, Some(peak), None)
}
