//! Minimal owned-buffer ABI. Host must pass only live allocations from this module.
//! JSON is used for the prototype; no per-node boundary calls.
#[no_mangle]
pub extern "C" fn lw_alloc(len: usize) -> *mut u8 {
    // Every request starts with an allocation: the host's clock is installed before the first one runs.
    install_clock();
    Box::into_raw(vec![0u8; len].into_boxed_slice()) as *mut u8
}
/// # Safety
/// `ptr,len` must describe a live buffer returned by lw_alloc or lw_run, freed once.
#[no_mangle]
pub unsafe extern "C" fn lw_free(ptr: *mut u8, len: usize) {
    drop(Box::from_raw(std::ptr::slice_from_raw_parts_mut(ptr, len)));
}
// Host import: receives one progressive publication as UTF-8 JSON while `lw_run` is still executing. The host copies
// the bytes before it returns; the buffer belongs to this module and is released after the call.
// The import module is named explicitly, so the linker resolves the symbol as a host import instead of reporting it as
// undefined (the CI linker does this for an implicit module).
#[cfg(target_arch = "wasm32")]
#[link(wasm_import_module = "env")]
extern "C" {
    fn lw_publish(ptr: *const u8, len: usize);
    /// The host's clock in ms (`performance.now()`), for phase timings only (`timings: true` on a request).
    fn lw_now() -> f64;
}

/// Installs the host's clock (provisional, phase timings). The layout never reads it; only reported times do.
fn install_clock() {
    #[cfg(target_arch = "wasm32")]
    arqlet_runtime::clock::install(|| {
        // SAFETY: the import takes no arguments and returns a number.
        unsafe { lw_now() }
    });
}

/// Hands one publication to the host. A no-op on native targets, where there is no host to receive it.
fn publish_to_host(message: &str) {
    #[cfg(target_arch = "wasm32")]
    // SAFETY: the buffer is live for the duration of the call, and the host copies it before returning.
    unsafe {
        lw_publish(message.as_ptr(), message.len());
    }
    #[cfg(not(target_arch = "wasm32"))]
    let _ = message;
}

/// # Safety
/// Input must be a valid live allocation of `len` bytes. The caller retains ownership.
/// Returns output pointer (low 32 bits) and length (high 32 bits). For `refineProgressive`, every publication is
/// handed to the host through `lw_publish` before this function returns.
#[no_mangle]
pub unsafe extern "C" fn lw_run(ptr: *const u8, len: usize) -> u64 {
    let bytes = std::slice::from_raw_parts(ptr, len);
    let result = match std::str::from_utf8(bytes) {
        // Provisional (#396): the operations on sources, views and the view cache (`openSource`, `viewCache`, ...) run on this
        // module's store, the one the `lw_source_*`, `lw_view_*` and `lw_cache_*` exports use.
        Ok(s) => VIEWS
            .with(|v| v.dispatch(s))
            .unwrap_or_else(|| arqlet_runtime::dispatch_streaming(s, &mut publish_to_host)),
        Err(_) => "{\"ok\":false,\"error\":\"Invalid UTF-8\"}".into(),
    };
    let out = result.into_bytes().into_boxed_slice();
    let size = out.len() as u64;
    let address = Box::into_raw(out) as *mut u8 as u64;
    (size << 32) | (address & 0xffffffff)
}

/// Provisional (#600, ADR 0046 section 3.3): `lw_run` with bytes beside the request and the answer, outside any session. The input
/// is a frame (`arqlet_runtime::frame`: `u32` length of the JSON, the JSON, zero padding to 8, then the bytes) and so is the answer.
/// `{"op":"import","bytes":true}` reads a graph file from the frame's bytes (`arqlet_runtime::dispatch_with`); another request with
/// bytes is refused (`unexpectedBytes`). A request without bytes is answered as `lw_run` answers it, in a frame.
///
/// # Safety
/// As for `lw_run`: input must be a valid live allocation of `len` bytes, which the caller keeps; the answer is returned as pointer
/// (low 32 bits) and length (high 32 bits) and freed by the caller with `lw_free`.
#[no_mangle]
pub unsafe extern "C" fn lw_run_framed(ptr: *const u8, len: usize) -> u64 {
    let input = std::slice::from_raw_parts(ptr, len);
    let (json, bytes) = match arqlet_runtime::frame::split(input) {
        Ok(parts) => parts,
        Err(reason) => {
            // The reasons are fixed texts without quotes or backslashes.
            let answer = format!("{{\"ok\":false,\"error\":\"badFrame\",\"reason\":\"{reason}\"}}");
            return hand_over(arqlet_runtime::frame::join(&answer, &[]).unwrap_or_default());
        }
    };
    // A request that neither sends nor asks for bytes runs as in `lw_run` (the module's source and view store, published
    // progress), in a frame.
    if bytes.is_empty() && !json.contains("\"bytes\"") {
        let answer = VIEWS
            .with(|v| v.dispatch(json))
            .unwrap_or_else(|| arqlet_runtime::dispatch_streaming(json, &mut publish_to_host));
        return hand_over(framed_answer(&answer, &[]));
    }
    let (answer, out) = arqlet_runtime::dispatch_with(json, bytes);
    hand_over(framed_answer(&answer, out.as_deref().unwrap_or_default()))
}

/// The answer as a frame, or a `tooLarge` refusal when it does not fit one.
fn framed_answer(answer: &str, out: &[u8]) -> Vec<u8> {
    arqlet_runtime::frame::join(answer, out)
        .or_else(|| {
            arqlet_runtime::frame::join(
                "{\"ok\":false,\"error\":\"tooLarge\",\"reason\":\"the answer does not fit a frame (4 GiB minus 1)\"}",
                &[],
            )
        })
        .unwrap_or_default()
}

// Provisional (ADR 0019, step 3): sessions whose snapshot stays in this module. The host opens one, sends requests without
// the snapshot (see `arqlet_runtime::engine_session`), and closes it. WASM runs on one thread, so a thread-local store is
// the whole store; handles are not reused while the module lives.
thread_local! {
    static SESSIONS: std::cell::RefCell<(u32, std::collections::BTreeMap<u32, arqlet_runtime::engine_session::EngineSession>)> =
        const { std::cell::RefCell::new((0, std::collections::BTreeMap::new())) };
}

/// Opens an empty session and returns its handle (never 0).
#[no_mangle]
pub extern "C" fn lw_session_open() -> u32 {
    SESSIONS.with(|s| {
        let mut s = s.borrow_mut();
        s.0 += 1;
        let id = s.0;
        s.1.insert(id, Default::default());
        id
    })
}

/// Closes a session and frees its snapshot. Closing an unknown handle does nothing.
#[no_mangle]
pub extern "C" fn lw_session_close(id: u32) {
    RECORDS.with(|r| {
        let mut r = r.borrow_mut();
        r.exports.retain(|_, (s, _)| *s != id);
        r.loads.retain(|_, (s, _, _)| *s != id);
    });
    SESSIONS.with(|s| {
        s.borrow_mut().1.remove(&id);
    });
}

/// What an unknown handle answers: an error, and `gone` for a request that names a held revision (ADR 0057).
fn unknown_session(request: &str) -> String {
    arqlet_runtime::holds::gone_with_session(request)
        .unwrap_or_else(|| "{\"ok\":false,\"error\":\"Unknown session\"}".into())
}

/// # Safety
/// As for `lw_run`: input must be a valid live allocation of `len` bytes, which the caller keeps; the answer is returned
/// as pointer (low 32 bits) and length (high 32 bits) and freed by the caller with `lw_free`. An unknown handle answers
/// with an error.
#[no_mangle]
pub unsafe extern "C" fn lw_session_run(id: u32, ptr: *const u8, len: usize) -> u64 {
    let bytes = std::slice::from_raw_parts(ptr, len);
    let result = match std::str::from_utf8(bytes) {
        Ok(text) => SESSIONS.with(|s| match s.borrow_mut().1.get_mut(&id) {
            Some(session) => with_heap(text, session.run(text)),
            None => unknown_session(text),
        }),
        Err(_) => "{\"ok\":false,\"error\":\"Invalid UTF-8\"}".into(),
    };
    let out = result.into_bytes().into_boxed_slice();
    let size = out.len() as u64;
    let address = Box::into_raw(out) as *mut u8 as u64;
    (size << 32) | (address & 0xffffffff)
}

/// Provisional (ADR 0046, stage 1): `lw_session_run` with bytes beside the request and the answer. The input is a frame
/// (`arqlet_runtime::frame`: `u32` length of the JSON, the JSON, zero padding to 8, then the bytes) and so is the answer (at most
/// 4 GiB minus 1; a longer one is replaced by a `tooLarge` answer). `{"op":"export","format":"binary"}` answers the snapshot file as
/// the bytes of the frame, `{"op":"load","bytes":true}` reads one from the frame's bytes.
///
/// # Safety
/// As for `lw_session_run`: input must be a valid live allocation of `len` bytes, which the caller keeps; the answer is returned
/// as pointer (low 32 bits) and length (high 32 bits) and freed by the caller with `lw_free`.
#[no_mangle]
pub unsafe extern "C" fn lw_session_run_framed(id: u32, ptr: *const u8, len: usize) -> u64 {
    let input = std::slice::from_raw_parts(ptr, len);
    let (json, bytes) = match arqlet_runtime::frame::split(input) {
        Ok(parts) => parts,
        Err(reason) => {
            // The reasons are fixed texts without quotes or backslashes.
            let answer = format!("{{\"ok\":false,\"error\":\"badFrame\",\"reason\":\"{reason}\"}}");
            return hand_over(arqlet_runtime::frame::join(&answer, &[]).unwrap_or_default());
        }
    };
    let (answer, out) = SESSIONS.with(|s| match s.borrow_mut().1.get_mut(&id) {
        Some(session) => {
            let (answer, out) = session.run_framed(json, bytes);
            (with_heap(json, answer), out)
        }
        None => (unknown_session(json), None),
    });
    let frame = arqlet_runtime::frame::join(&answer, out.as_deref().unwrap_or_default())
        .or_else(|| {
            arqlet_runtime::frame::join(
                "{\"ok\":false,\"error\":\"tooLarge\",\"reason\":\"the answer does not fit a frame (4 GiB minus 1)\"}",
                &[],
            )
        })
        .unwrap_or_default();
    hand_over(frame)
}

// Provisional (#911): the binary record in chunks, in both directions, without a buffer of the whole file in this module's memory.
// An export is opened (`lw_record_export_open`: the answer of `export` with `format: "binary"`, `size` and the handle `export`)
// and read with `lw_record_export_next` (a chunk each call, at most `max` bytes; 0 when the file is written). A load is opened
// with the request (`lw_record_load_open`: a handle), fed (`lw_record_load_feed`) and finished (`lw_record_load_finish`: the
// answer of the `load`). A handle is not reused while the module lives.
#[derive(Default)]
struct Records {
    next: u32,
    exports: std::collections::BTreeMap<u32, (u32, arqlet_runtime::engine_session::RecordWriter)>,
    loads: std::collections::BTreeMap<
        u32,
        (u32, String, arqlet_runtime::engine_session::RecordLoader),
    >,
}

thread_local! {
    static RECORDS: std::cell::RefCell<Records> = std::cell::RefCell::new(Records::default());
}

/// The most streams (exports and loads) one session may hold open; another is refused as `tooManyRecords`.
const MAX_OPEN_RECORDS: usize = 16;
const TOO_MANY_RECORDS: &str = "{\"ok\":false,\"error\":\"tooManyRecords\",\"reason\":\"a session holds at most 16 open record streams: finish or close one first\"}";

impl Records {
    fn open_of(&self, id: u32) -> usize {
        self.exports.values().filter(|(s, _)| *s == id).count()
            + self.loads.values().filter(|(s, _, _)| *s == id).count()
    }
}

const UNKNOWN_RECORD: &str = "{\"ok\":false,\"error\":\"Unknown record\"}";

/// Opens a streamed export on session `id`: the request is JSON (an `export` with `format: "binary"`); the answer is the answer
/// of the framed export with `size` (the length of the file) and `export` (the handle) when there is a file to read.
///
/// # Safety
/// As for `lw_session_run`: input must be a valid live allocation of `len` bytes, which the caller keeps; the answer is returned
/// as pointer (low 32 bits) and length (high 32 bits) and freed by the caller with `lw_free`.
#[no_mangle]
pub unsafe extern "C" fn lw_record_export_open(id: u32, ptr: *const u8, len: usize) -> u64 {
    let bytes = std::slice::from_raw_parts(ptr, len);
    let Ok(text) = std::str::from_utf8(bytes) else {
        return hand_over(b"{\"ok\":false,\"error\":\"Invalid UTF-8\"}".to_vec());
    };
    if RECORDS.with(|r| r.borrow().open_of(id)) >= MAX_OPEN_RECORDS {
        return hand_over(TOO_MANY_RECORDS.as_bytes().to_vec());
    }
    let opened = SESSIONS.with(|s| s.borrow_mut().1.get_mut(&id).map(|s| s.export_stream(text)));
    let Some((answer, writer)) = opened else {
        return hand_over(b"{\"ok\":false,\"error\":\"Unknown session\"}".to_vec());
    };
    let Some(writer) = writer else {
        return hand_over(answer.into_bytes());
    };
    let handle = RECORDS.with(|r| {
        let mut r = r.borrow_mut();
        r.next += 1;
        let handle = r.next;
        r.exports.insert(handle, (id, writer));
        handle
    });
    // The answer is a JSON object: the handle goes in as its last field.
    let mut answer = answer;
    if answer.ends_with('}') {
        answer.pop();
        answer.push_str(&format!(",\"export\":{handle}}}"));
    }
    hand_over(answer.into_bytes())
}

/// The next chunk of an open export, at most `max` bytes (pointer in the low 32 bits, length in the high 32 bits, freed by the
/// caller with `lw_free`); 0 when the file is written (the handle is then closed) or the handle is unknown.
#[no_mangle]
pub extern "C" fn lw_record_export_next(handle: u32, max: u32) -> u64 {
    RECORDS.with(|r| {
        let mut r = r.borrow_mut();
        let chunk = r
            .exports
            .get_mut(&handle)
            .and_then(|(_, w)| w.next_chunk(max as usize));
        match chunk {
            Some(chunk) => hand_over(chunk),
            None => {
                r.exports.remove(&handle);
                0
            }
        }
    })
}

/// Closes an export before its end. Closing an unknown handle does nothing.
#[no_mangle]
pub extern "C" fn lw_record_export_close(handle: u32) {
    RECORDS.with(|r| {
        r.borrow_mut().exports.remove(&handle);
    });
}

/// Opens a streamed load into session `id`: the request is JSON (`{"op": "load", "bytes": true}` with its limits). Gives a handle
/// (never 0), or 0 for an unknown session.
///
/// # Safety
/// As for `lw_session_run`: input must be a valid live allocation of `len` bytes, which the caller keeps.
#[no_mangle]
pub unsafe extern "C" fn lw_record_load_open(id: u32, ptr: *const u8, len: usize) -> u32 {
    let bytes = std::slice::from_raw_parts(ptr, len);
    let text = String::from_utf8_lossy(bytes).into_owned();
    let loader = SESSIONS.with(|s| s.borrow().1.get(&id).map(|s| s.record_loader(&text)));
    let Some(mut loader) = loader else { return 0 };
    RECORDS.with(|r| {
        let mut r = r.borrow_mut();
        if r.open_of(id) >= MAX_OPEN_RECORDS {
            loader.refuse(TOO_MANY_RECORDS.to_string());
        }
        r.next += 1;
        let handle = r.next;
        r.loads.insert(handle, (id, text, loader));
        handle
    })
}

/// The next piece of the file. Gives 0 when it was accepted, else the refusal as the answer text (pointer in the low 32 bits,
/// length in the high 32 bits, freed by the caller with `lw_free`); a refused load is closed.
///
/// # Safety
/// `ptr` must be a valid live allocation of `len` bytes, which the caller keeps.
#[no_mangle]
pub unsafe extern "C" fn lw_record_load_feed(handle: u32, ptr: *const u8, len: usize) -> u64 {
    let piece = std::slice::from_raw_parts(ptr, len);
    RECORDS.with(|r| {
        let mut r = r.borrow_mut();
        let Some((_, _, loader)) = r.loads.get_mut(&handle) else {
            return hand_over(UNKNOWN_RECORD.as_bytes().to_vec());
        };
        match loader.feed(piece) {
            Ok(()) => 0,
            Err(refusal) => {
                r.loads.remove(&handle);
                hand_over(refusal.into_bytes())
            }
        }
    })
}

/// Ends a streamed load: the answer of the `load` (or the refusal), as `lw_session_run` answers; the handle is closed.
#[no_mangle]
pub extern "C" fn lw_record_load_finish(handle: u32) -> u64 {
    let loaded = RECORDS.with(|r| r.borrow_mut().loads.remove(&handle));
    let Some((id, request, loader)) = loaded else {
        return hand_over(UNKNOWN_RECORD.as_bytes().to_vec());
    };
    let answer = match loader.finish() {
        Ok(decoded) => SESSIONS.with(|s| match s.borrow_mut().1.get_mut(&id) {
            Some(session) => with_heap(&request, session.run_loaded(&request, decoded)),
            None => unknown_session(&request),
        }),
        Err(refusal) => refusal,
    };
    hand_over(answer.into_bytes())
}

/// Closes a load before its end. Closing an unknown handle does nothing.
#[no_mangle]
pub extern "C" fn lw_record_load_close(handle: u32) {
    RECORDS.with(|r| {
        r.borrow_mut().loads.remove(&handle);
    });
}

/// Hands a buffer to the host as `(length << 32) | pointer`; the host frees it with `lw_free`.
fn hand_over(bytes: Vec<u8>) -> u64 {
    let out = bytes.into_boxed_slice();
    let size = out.len() as u64;
    let address = Box::into_raw(out) as *mut u8 as u64;
    (size << 32) | (address & 0xffffffff)
}

// Provisional (ADR 0033 step 2, #366): one source and its views in this module. WASM runs on one thread, so a thread-local
// store is the whole store (the same `SharedViewStore` the native engine uses: its locks are never contended here); handles are
// not reused while the module lives. Sources and views have a handle space each, from 1.
thread_local! {
    static VIEWS: arqlet_runtime::shared_views::SharedViewStore = arqlet_runtime::shared_views::SharedViewStore::default();
}

/// Reads the `len` bytes at `ptr` as UTF-8 text, runs `work` on it and hands the answer over as `lw_run` does.
///
/// # Safety
/// `ptr` must be a valid live allocation of `len` bytes, which the caller keeps.
unsafe fn with_text(ptr: *const u8, len: usize, work: impl FnOnce(&str) -> String) -> u64 {
    let bytes = std::slice::from_raw_parts(ptr, len);
    let result = match std::str::from_utf8(bytes) {
        Ok(text) => work(text),
        Err(_) => "{\"ok\":false,\"error\":\"Invalid UTF-8\"}".into(),
    };
    let out = result.into_bytes().into_boxed_slice();
    let size = out.len() as u64;
    let address = Box::into_raw(out) as *mut u8 as u64;
    (size << 32) | (address & 0xffffffff)
}

/// # Safety
/// As for `lw_run`: `ptr` must be a valid live allocation of `len` bytes (`{"graph": {...}}`), which the caller keeps; the
/// answer (`{ok, source, sourceRevision, nodes, edges}`) is returned as pointer (low 32 bits) and length (high 32 bits) and
/// freed by the caller with `lw_free`.
#[no_mangle]
pub unsafe extern "C" fn lw_source_open(ptr: *const u8, len: usize) -> u64 {
    with_text(ptr, len, |text| VIEWS.with(|v| v.open_source(text)))
}

/// Provisional (#905): `lw_source_open` on the source graph of a binary snapshot record. The input is a frame
/// (`arqlet_runtime::frame`: the request's JSON, `{"bytes": true, "id"?, "lenses"?}`, then the record's bytes); the answer is the
/// text of `lw_source_open`'s.
///
/// # Safety
/// As for `lw_source_open`: `ptr` must be a valid live allocation of `len` bytes (a frame), which the caller keeps.
#[no_mangle]
pub unsafe extern "C" fn lw_source_open_framed(ptr: *const u8, len: usize) -> u64 {
    let input = std::slice::from_raw_parts(ptr, len);
    let answer = match arqlet_runtime::frame::split(input) {
        Ok((json, bytes)) => VIEWS.with(|v| v.open_source_record(json, bytes)),
        // The reasons are fixed texts without quotes or backslashes.
        Err(reason) => format!("{{\"ok\":false,\"error\":\"badFrame\",\"reason\":\"{reason}\"}}"),
    };
    hand_over(answer.into_bytes())
}

/// # Safety
/// As for `lw_source_open`; the request is a write (`patch`, `payload`, `change`, `diff`) to source `id`.
#[no_mangle]
pub unsafe extern "C" fn lw_source_run(id: u32, ptr: *const u8, len: usize) -> u64 {
    with_text(ptr, len, |text| {
        VIEWS.with(|v| v.source_run(u64::from(id), text))
    })
}

/// # Safety
/// As for `lw_source_open`; the request is a `query`, answered by source `id` itself without a view (provisional, #366).
#[no_mangle]
pub unsafe extern "C" fn lw_source_read(id: u32, ptr: *const u8, len: usize) -> u64 {
    with_text(ptr, len, |text| {
        VIEWS.with(|v| v.source_read(u64::from(id), text))
    })
}

/// Closes a source and its views. Answers 1 if it was open, else 0.
#[no_mangle]
pub extern "C" fn lw_source_close(id: u32) -> u32 {
    VIEWS.with(|v| u32::from(v.close_source(u64::from(id))))
}

/// # Safety
/// As for `lw_source_open`; the request is `{"limit": n, "options"?: {...}}` for a view of source `source`.
#[no_mangle]
pub unsafe extern "C" fn lw_view_open(source: u32, ptr: *const u8, len: usize) -> u64 {
    with_text(ptr, len, |text| {
        VIEWS.with(|v| v.open_view(u64::from(source), text))
    })
}

/// # Safety
/// As for `lw_source_open`; the request is run on view `id` (an unknown view answers with an error).
#[no_mangle]
pub unsafe extern "C" fn lw_view_run(id: u32, ptr: *const u8, len: usize) -> u64 {
    with_text(ptr, len, |text| {
        VIEWS.with(|v| v.view_run(u64::from(id), text))
    })
}

/// Closes a view. Answers 1 if it was open, else 0.
#[no_mangle]
pub extern "C" fn lw_view_close(id: u32) -> u32 {
    VIEWS.with(|v| u32::from(v.close_view(u64::from(id))))
}

/// Provisional (ADR 0033 step 4, #368): one request on the view cache of source `source` (`descriptor`, `viewKey` or
/// `leaseToken`, optional `request` and `lease`; `now`, a number, is the host's time and is required).
///
/// # Safety
/// As for `lw_source_open`.
#[no_mangle]
pub unsafe extern "C" fn lw_cache_run(source: u32, ptr: *const u8, len: usize) -> u64 {
    with_text(ptr, len, |text| {
        VIEWS.with(|v| v.cache_request_text(u64::from(source), text))
    })
}

/// Provisional (#368): what the view cache did (`hits`, `misses`, `forks`, `catchUps`, `expiredLeases`, ...), as `lw_run` answers.
#[no_mangle]
pub extern "C" fn lw_cache_stats() -> u64 {
    let out = VIEWS
        .with(|v| v.cache_stats())
        .into_bytes()
        .into_boxed_slice();
    let size = out.len() as u64;
    let address = Box::into_raw(out) as *mut u8 as u64;
    (size << 32) | (address & 0xffffffff)
}

/// Provisional (ADR 0019, step 4): the memory of one column of the session's last `columns` request, as pointer (low 32
/// bits) and length in bytes (high 32 bits). `index` is the column's position in that answer's `columns` list. The
/// memory belongs to the session: the host must not free it, reads it as a typed-array view of the module's memory and
/// copies it if it needs the numbers after the next request to this session (any change drops or moves them, and a
/// growth of the module's memory detaches views: take the view again from `memory.buffer`). Answers 0 for an unknown
/// session, a session without columns, or an unknown index.
#[no_mangle]
pub extern "C" fn lw_session_column(id: u32, index: u32) -> u64 {
    SESSIONS.with(|s| {
        let s = s.borrow();
        let Some(columns) = s.1.get(&id).and_then(|session| session.columns()) else {
            return 0;
        };
        let Some((_, column)) = columns.columns().into_iter().nth(index as usize) else {
            return 0;
        };
        let (ptr, _) = column.raw();
        let bytes = column.bytes() as u64;
        (bytes << 32) | (ptr as u64 & 0xffffffff)
    })
}

/// Provisional (ADR 0019, step 4): as `lw_session_column`, for the session's last `overview` request with `columns: true`
/// (column `index` of the `columns` list in that answer's `overview`). Valid until the session's next overview request.
#[no_mangle]
pub extern "C" fn lw_session_overview_column(id: u32, index: u32) -> u64 {
    SESSIONS.with(|s| {
        let s = s.borrow();
        let Some(column) =
            s.1.get(&id)
                .and_then(|session| session.overview_columns())
                .and_then(|columns| columns.column(index as usize))
        else {
            return 0;
        };
        let (ptr, _) = column.raw();
        ((column.bytes() as u64) << 32) | (ptr as u64 & 0xffffffff)
    })
}

/// Provisional (ADR 0023, R7): the heap bytes the module has allocated and not freed, counted by a wrapper around the
/// system allocator (one addition per allocation; it changes no result).
struct Counting;
static LIVE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
/// Provisional (ADR 0024, C3): the highest live heap since the last `memory` or `release` answer (which reports it as
/// `heapPeakBytes` and starts the next interval at the live heap), so a host can read the peak of the requests between.
static PEAK: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

fn grew(by: usize) {
    let now = LIVE.fetch_add(by, std::sync::atomic::Ordering::Relaxed) + by;
    PEAK.fetch_max(now, std::sync::atomic::Ordering::Relaxed);
}

/// Provisional (#615): the bytes to allocate and free again after an allocation grew the linear memory to `memory` bytes.
/// dlmalloc on `wasm32` grows the memory in steps of about 110 KiB, and every `memory.grow` costs more the larger the
/// memory is (and makes V8 collect garbage), which made a 450k-node `load` take 111 s. A reserve of `max(16 MiB, memory / 8)`
/// that is allocated and freed at once makes dlmalloc grow in one large step and keep the room as free top space, so the
/// next allocations do not grow. The reserve never takes the memory above 3 GiB (`RESERVE_CEILING`): it is clamped to the
/// room below it, and 0 (skipped) when that is under 1 MiB, so a request near 4 GiB finds the room it found before.
const RESERVE_FLOOR: usize = 16 << 20;
const RESERVE_CEILING: usize = 3 << 30;
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
fn reserve_after_grow(memory: usize) -> usize {
    let room = RESERVE_CEILING.saturating_sub(memory);
    RESERVE_FLOOR.max(memory / 8).min(room) & !((1 << 20) - 1)
}

/// After an allocation that grew the memory (`pages_before` is `memory_size(0)` before it): allocate and free the reserve
/// through `System` (not `Vec` or `Box`: their failure path aborts; a null result is ignored). The module is
/// single-threaded and `System` is called directly, so the wrapper is not entered again. `LIVE` and `PEAK` are not touched.
#[cfg(target_arch = "wasm32")]
unsafe fn reserve_if_grown(pages_before: usize) {
    use std::alloc::GlobalAlloc;
    let pages = core::arch::wasm32::memory_size(0);
    if pages == pages_before {
        return;
    }
    // 65,536 pages is 4 GiB, which does not fit a 32-bit usize: nothing to reserve there.
    if pages >= 65_536 {
        return;
    }
    let reserve = reserve_after_grow(pages * 65_536);
    if reserve > 0 {
        let layout = std::alloc::Layout::from_size_align_unchecked(reserve, 16);
        let p = std::alloc::System.alloc(layout);
        if !p.is_null() {
            std::alloc::System.dealloc(p, layout);
        }
    }
}

#[cfg(target_arch = "wasm32")]
fn pages_now() -> usize {
    core::arch::wasm32::memory_size(0)
}
#[cfg(not(target_arch = "wasm32"))]
fn pages_now() -> usize {
    0
}
#[cfg(not(target_arch = "wasm32"))]
unsafe fn reserve_if_grown(_pages_before: usize) {}

unsafe impl std::alloc::GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: std::alloc::Layout) -> *mut u8 {
        let before = pages_now();
        let p = std::alloc::System.alloc(layout);
        if !p.is_null() {
            grew(layout.size());
            reserve_if_grown(before);
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, layout: std::alloc::Layout) {
        std::alloc::System.dealloc(p, layout);
        LIVE.fetch_sub(layout.size(), std::sync::atomic::Ordering::Relaxed);
    }
    unsafe fn realloc(&self, p: *mut u8, layout: std::alloc::Layout, size: usize) -> *mut u8 {
        let before = pages_now();
        let q = std::alloc::System.realloc(p, layout, size);
        if !q.is_null() {
            if size >= layout.size() {
                grew(size - layout.size());
            } else {
                LIVE.fetch_sub(layout.size() - size, std::sync::atomic::Ordering::Relaxed);
            }
            reserve_if_grown(before);
        }
        q
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// The answer to a session's `memory` or `release` with what only the module knows: the live heap of the whole module
/// (every session and the answer being written), its highest value since the previous such answer (`heapPeakBytes`), and
/// the size of its linear memory, which WebAssembly never gives back.
fn with_heap(request: &str, answer: String) -> String {
    if !arqlet_runtime::memory::is_memory_answer(request, &answer) {
        return answer;
    }
    let live = LIVE.load(std::sync::atomic::Ordering::Relaxed);
    // The peak since the previous `memory` or `release` answer; the next interval starts at the live heap.
    let peak = PEAK
        .swap(live, std::sync::atomic::Ordering::Relaxed)
        .max(live);
    #[cfg(target_arch = "wasm32")]
    let linear = Some(core::arch::wasm32::memory_size(0) as u64 * 65_536);
    #[cfg(not(target_arch = "wasm32"))]
    let linear = None;
    arqlet_runtime::memory::with_adapter_heap_peak(request, answer, live, Some(peak), linear)
}

#[cfg(test)]
mod reserve_tests {
    use super::{reserve_after_grow, RESERVE_CEILING};
    const MIB: usize = 1 << 20;

    #[test]
    fn reserve_is_16_mib_or_an_eighth_of_the_memory() {
        assert_eq!(reserve_after_grow(MIB), 16 * MIB);
        assert_eq!(reserve_after_grow(128 * MIB), 16 * MIB);
        assert_eq!(reserve_after_grow(800 * MIB), 100 * MIB);
        assert_eq!(reserve_after_grow(1296 * MIB), 162 * MIB);
    }

    #[test]
    fn reserve_never_takes_the_memory_above_the_ceiling() {
        for memory in (0..=4096).step_by(37).map(|m| m * MIB) {
            let r = reserve_after_grow(memory);
            assert!(r == 0 || memory + r <= RESERVE_CEILING, "{memory} + {r}");
        }
        // About 2.8 GiB: clamped to the room below 3 GiB.
        assert_eq!(reserve_after_grow(2900 * MIB), 172 * MIB);
        // The 450k case: a request of about 700 MiB at about 3.1 GiB finds the room it found before (no reserve).
        assert_eq!(reserve_after_grow(3174 * MIB), 0);
        assert_eq!(reserve_after_grow(RESERVE_CEILING), 0);
        assert_eq!(reserve_after_grow(4096 * MIB), 0);
        // Under 1 MiB of room: skipped.
        assert_eq!(reserve_after_grow(RESERVE_CEILING - MIB / 2), 0);
    }
}
