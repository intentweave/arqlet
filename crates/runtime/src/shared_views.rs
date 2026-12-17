//! Provisional (ADR 0033 step 2, #366): the sources and views of one process, usable from several threads at once.
//!
//! The store keeps sources (`views::Source`) and views (`views::View`) by handle (two numbering spaces, from 1, never reused).
//! A view names its source. Locks, always taken in this order: the store's book (short, never during a computation), then the
//! view's, then the source's.
//!
//! - A **read** of a view (`query`, `neighbourhood`, `details`, `find`) takes the view and the source shared: any number
//!   run at once, on one view and on different views of one source. A read that needs to build something (the view is
//!   stale, or its cache lacks a structure) takes the view exclusively and the source shared; what it built that the source
//!   lacks (row maps, property indexes) is handed to the source afterwards (a short exclusive hold), so the next view shares it.
//! - An **edit** of a view (toggle, direction, ...) takes the view exclusively and the source shared: edits of different views
//!   run at once, and none holds the source's write lock.
//! - A **write** to the source (`patch`, `payload`, `change`, `diff` with `apply`) takes the source exclusively, waits for the
//!   running reads and edits, and publishes the next revision. The views are not touched: each catches up on its next request.
//!
//! Weight and eviction. The store has a limit in bytes over all sources and views (a source once, with its graph, content and
//! read structures; a view only its own drawing and what its cache holds alone). While the total is over the limit the least
//! recently used idle view is dropped (it answers "Unknown view" afterwards; the client opens it again from its state); only when
//! no idle view is left, the least recently used idle source that no view holds. A source that views hold is never dropped for
//! the limit (the limit is then soft), and closing a source closes its views.
//!
//! The store holds no thread, clock or I/O: the host decides which thread runs a request.
mod cache;
mod lenses;
pub mod ops;

use crate::views::{LayoutOn, Source, View};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock};

struct SourceEntry {
    source: Arc<RwLock<Source>>,
    bytes: usize,
    used: u64,
    active: usize,
}

struct ViewEntry {
    source: u64,
    view: Arc<RwLock<View>>,
    /// The view's `viewKey` and source revision as last seen (updated by each request that changes the view), so that a request
    /// carrying a `viewKey` alone finds it without taking the view's lock.
    key: String,
    revision: u64,
    bytes: usize,
    used: u64,
    active: usize,
    /// Provisional (#366): when the view lays out after a write; `Write` views are caught up by the write.
    layout_on: LayoutOn,
    /// Provisional (#430): a lens view (its drawing is a lens's overview).
    lens: bool,
    /// Provisional (#368): held by the view cache for any client with this key (read-only; an edit goes to a copy).
    shared: bool,
    /// Provisional (#368): the lease that keeps this private view: `(token, ttl, expires)`, in the host's time unit.
    lease: Option<(String, u64, u64)>,
}

#[derive(Default)]
struct Book {
    sources: BTreeMap<u64, SourceEntry>,
    views: BTreeMap<u64, ViewEntry>,
    next_source: u64,
    next_view: u64,
    clock: u64,
    evicted_views: u64,
    evicted_sources: u64,
    counters: cache::Counters,
}

impl Book {
    fn bytes(&self) -> usize {
        self.sources.values().map(|s| s.bytes).sum::<usize>()
            + self.views.values().map(|v| v.bytes).sum::<usize>()
    }

    fn tick(&mut self) -> u64 {
        self.clock += 1;
        self.clock
    }
}

/// The sources and views of a process, shared between threads (`Sync`). Provisional.
pub struct SharedViewStore {
    book: Mutex<Book>,
    /// `usize::MAX`: no limit. Atomic so that a host sharing one budget with other stores can move it (`set_limit`).
    limit: std::sync::atomic::AtomicUsize,
}

fn unknown(what: &str) -> String {
    json!({"ok": false, "error": format!("Unknown {what}"), "unknown": what}).to_string()
}

fn parse_answer(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or_else(|e| json!({"ok": false, "error": e.to_string()}))
}

fn failed(what: &str) -> String {
    json!({"ok": false, "error": format!("The {what} failed and was closed")}).to_string()
}

fn with_raw(mut answer: String, name: &str, json: &str) -> String {
    if answer.ends_with('}') && answer.len() > 2 {
        answer.pop();
        answer.push_str(&format!(",\"{name}\":{json}}}"));
    }
    answer
}

fn with_field(mut answer: String, name: &str, value: u64) -> String {
    if answer.ends_with('}') && answer.len() > 2 {
        answer.pop();
        answer.push_str(&format!(",\"{name}\":{value}}}"));
    }
    answer
}

/// Runs `work`, turning a panic into `None` (the entry is then given up by the caller).
fn guarded<R>(work: impl FnOnce() -> R) -> Option<R> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).ok()
}

impl Default for SharedViewStore {
    fn default() -> Self {
        Self::with_limit(None)
    }
}

impl SharedViewStore {
    /// A store with a limit in bytes over all its sources and views (`None`: no limit).
    pub fn with_limit(limit: Option<usize>) -> Self {
        SharedViewStore {
            book: Mutex::default(),
            limit: std::sync::atomic::AtomicUsize::new(limit.unwrap_or(usize::MAX)),
        }
    }

    fn limit(&self) -> Option<usize> {
        Some(self.limit.load(std::sync::atomic::Ordering::Relaxed)).filter(|l| *l != usize::MAX)
    }

    /// Moves the limit in bytes (`None`: no limit). Takes effect at the next request that grows the store.
    pub fn set_limit(&self, limit: Option<usize>) {
        self.limit.store(
            limit.unwrap_or(usize::MAX),
            std::sync::atomic::Ordering::Relaxed,
        );
    }

    fn book(&self) -> MutexGuard<'_, Book> {
        self.book.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Opens a source on a graph (`{"graph": {...}}`); answers `{ok, source, sourceRevision, nodes, edges}`.
    pub fn open_source(&self, request: &str) -> String {
        if request.contains("\"lensSet\"") {
            if let Some(answer) = self.open_lens_set(request) {
                return answer;
            }
        }
        self.open_source_with(request, None)
    }

    /// Provisional (#905): opens a source on the source graph of a binary snapshot record (`bytes`) instead of a graph in the
    /// request (`{"id"?, "lenses"?}`), so that a host that has the record never sends the graph. Answers as `open_source` does; a
    /// lean, compact or partial record is refused by name.
    pub fn open_source_record(&self, request: &str, bytes: &[u8]) -> String {
        // The field, not the text: a lens or an id may be named "lensSet".
        let set = serde_json::from_str::<Value>(request)
            .ok()
            .is_some_and(|v| v.get("lensSet").is_some_and(|s| !s.is_null()));
        if set {
            return json!({"ok": false, "error": "openSource takes a record (`bytes`) or a `lensSet`, not both"}).to_string();
        }
        self.open_source_with(request, Some(bytes))
    }

    fn open_source_with(&self, request: &str, record: Option<&[u8]>) -> String {
        let opened = guarded(|| match record {
            Some(bytes) => Source::open_record(request, bytes, self.limit().map(|l| l as u64)),
            None => Source::open(request),
        });
        let (source, answer) = match opened {
            None => return failed("source"),
            Some(Err(error)) => return json!({"ok": false, "error": error}).to_string(),
            Some(Ok(done)) => done,
        };
        let bytes = source.heap_estimate();
        let mut book = self.book();
        let used = book.tick();
        book.next_source += 1;
        let id = book.next_source;
        book.sources.insert(
            id,
            SourceEntry {
                source: Arc::new(RwLock::new(source)),
                bytes,
                used,
                active: 0,
            },
        );
        let mut answer = answer;
        answer["source"] = json!(id);
        self.keep_within_limit(&mut book, None, Some(id));
        answer.to_string()
    }

    /// Opens a view on source `source` (`{"limit": n, "options"?: {...}}`); answers as an `import` does, plus `view` and
    /// `sourceRevision`.
    pub fn open_view(&self, source: u64, request: &str) -> String {
        // Provisional (#356): `carryFrom: <view>` opens a lens view that continues from the places of another lens view of the same
        // source, as a session continues across a switch (`start: {carry: true}`): the new view's `overview` request gets that
        // view's places as its `start.nodes`, so a `focus` in it keeps its node's place.
        if crate::protocol::peek_field(request, "carryFrom").is_some_and(|c| !c.is_null()) {
            return match self.carried_request(source, request) {
                Ok(carried) => self.open_view(source, &carried),
                Err(answer) => answer,
            };
        }
        // Provisional (#367): `{viewKey}` without a descriptor is a request for a view the store may hold.
        if crate::protocol::peek_field(request, "viewKey").is_some() {
            if let Ok(v) = serde_json::from_str::<Value>(request) {
                if v.get("descriptor").is_none_or(Value::is_null) {
                    if let Some(field) = [
                        "limit",
                        "options",
                        "layout",
                        "lens",
                        "selection",
                        "catchUp",
                        "layoutOn",
                    ]
                    .into_iter()
                    .find(|f| v.get(*f).is_some_and(|x| !x.is_null()))
                    {
                        return json!({"ok": false, "error": format!("`{field}` next to a viewKey alone: the key names the view, send one or the other")}).to_string();
                    }
                    return self.open_by_key(source, &v);
                }
            }
        }
        let (src, used) = {
            let mut book = self.book();
            let used = book.tick();
            let Some(entry) = book.sources.get_mut(&source) else {
                return unknown("source");
            };
            entry.active += 1;
            entry.used = used;
            (Arc::clone(&entry.source), used)
        };
        let outcome = (|| -> Result<Option<(View, String, usize)>, String> {
            let v: Value = serde_json::from_str(request).map_err(|e| e.to_string())?;
            let guard = src.read().map_err(|_| "poisoned".to_string())?;
            let opened = guarded(|| View::open_from(&guard, &v));
            match opened {
                None => Ok(None),
                Some(Err(answer)) => Err(answer.to_string()),
                Some(Ok((view, answer))) => {
                    let bytes = view.heap_estimate(&guard);
                    Ok(Some((view, answer.to_string(), bytes)))
                }
            }
        })();
        let mut book = self.book();
        if let Some(entry) = book.sources.get_mut(&source) {
            entry.active = entry.active.saturating_sub(1);
        }
        match outcome {
            // An error is the answer to give (text): a plain message, or an answer such as a stale descriptor's.
            Err(error) => match serde_json::from_str::<Value>(&error) {
                Ok(answer) if answer.get("ok").is_some() => answer.to_string(),
                _ => json!({"ok": false, "error": error}).to_string(),
            },
            Ok(None) => {
                book.sources.remove(&source);
                book.views.retain(|_, v| v.source != source);
                failed("source")
            }
            Ok(Some((view, answer, bytes))) => {
                // The source may have been closed while the view was made.
                if !book.sources.contains_key(&source) {
                    return unknown("source");
                }
                book.next_view += 1;
                let id = book.next_view;
                book.views.insert(
                    id,
                    ViewEntry {
                        source,
                        key: view.view_key().to_string(),
                        revision: view.source_revision(),
                        layout_on: view.state().layout_on,
                        lens: view.is_lens_view(),
                        view: Arc::new(RwLock::new(view)),
                        bytes,
                        used,
                        active: 0,
                        shared: false,
                        lease: None,
                    },
                );
                self.keep_within_limit(&mut book, Some(id), Some(source));
                with_field(answer, "view", id)
            }
        }
    }

    /// `openView({viewKey})`: the open view of this source whose descriptor has that `viewKey` (the lowest handle when several
    /// have it: the views are kept in handle order, never in hash order). The client gets a view of its own, drawn again from the
    /// held descriptor (an edit through it changes no other view), answered like the opening from a descriptor, plus `view`,
    /// `viewKey` and `cached: true`. No such view: `{unknown: "view"}`, the host sends its descriptor. A view on an older source revision than
    /// the source is `stale` (its descriptor names a revision the source has left); the answer names the current one.
    fn open_by_key(&self, source: u64, v: &Value) -> String {
        let Some(key) = v["viewKey"].as_str() else {
            return json!({"ok": false, "error": "viewKey must be a string"}).to_string();
        };
        let (src, found) = {
            let mut book = self.book();
            let used = book.tick();
            let Some(entry) = book.sources.get_mut(&source) else {
                return unknown("source");
            };
            entry.used = used;
            let src = Arc::clone(&entry.source);
            let found = book
                .views
                .iter()
                .find(|(_, e)| e.source == source && e.key == key)
                .map(|(id, e)| (*id, e.revision));
            (src, found)
        };
        let Some((id, revision)) = found else {
            return unknown("view");
        };
        let current = match src.read() {
            Ok(guard) => guard.revision(),
            Err(_) => return failed("source"),
        };
        if revision != current {
            return json!({"ok": false, "stale": true, "sourceRevision": current, "viewRevision": revision,
                "error": format!("Stale viewKey: the view is for source revision {revision}, the source is at {current}")})
            .to_string();
        }
        // The held view stays its holder's: the client gets a view of its own, drawn again from the held descriptor (same bytes,
        // same key), so that an edit of either never reaches the other.
        let held = parse_answer(&self.view_run(id, r#"{"op":"descriptor"}"#));
        let Some(descriptor) = held.get("descriptor").filter(|_| held["ok"] == json!(true)) else {
            return held.to_string();
        };
        let mut request = json!({"descriptor": descriptor, "viewKey": key});
        if v["scene"].as_bool() == Some(false) {
            request["scene"] = json!(false);
        }
        let mut answer = parse_answer(&self.open_view(source, &request.to_string()));
        if answer["ok"] == json!(true) {
            answer["cached"] = json!(true);
        }
        answer.to_string()
    }

    /// Closes a view; answers whether it was open. The source stays.
    ///
    /// Provisional (#554): when the last lens view of a source closes, what the overview derived for it (the hierarchy index and the
    /// results of the layout phase, #513) is dropped too: nothing else uses it, and it was most of what stayed. A lens view opened
    /// later derives it again (a cold first overview).
    pub fn close_view(&self, id: u64) -> bool {
        let release = {
            let mut book = self.book();
            let Some(entry) = book.views.remove(&id) else {
                return false;
            };
            let last = entry.lens
                && !book
                    .views
                    .values()
                    .any(|v| v.lens && v.source == entry.source);
            last.then(|| {
                book.sources
                    .get(&entry.source)
                    .map(|s| (entry.source, s.source.clone()))
            })
            .flatten()
        };
        // Outside the book's lock: the source's lock is taken after it is let go, as everywhere else.
        if let Some((id, source)) = release {
            let bytes = {
                let guard = source.read().unwrap_or_else(PoisonError::into_inner);
                guard.release_derived();
                guard.heap_estimate()
            };
            if let Some(entry) = self.book().sources.get_mut(&id) {
                entry.bytes = bytes;
            }
        }
        true
    }

    /// Closes a source and the views on it; answers whether it was open.
    pub fn close_source(&self, id: u64) -> bool {
        let mut book = self.book();
        let was = book.sources.remove(&id).is_some();
        book.views.retain(|_, v| v.source != id);
        was
    }

    /// The handles of the open sources and views, and their weight: `{ok, sources: [ids], views: [{view, source}], bytes,
    /// evictedViews, evictedSources}`.
    pub fn list(&self) -> String {
        let book = self.book();
        let sources: Vec<u64> = book.sources.keys().copied().collect();
        let views: Vec<Value> = book
            .views
            .iter()
            .map(|(id, v)| json!({"view": id, "source": v.source}))
            .collect();
        json!({"ok": true, "sources": sources, "views": views, "bytes": book.bytes(),
            "evictedViews": book.evicted_views, "evictedSources": book.evicted_sources})
        .to_string()
    }

    /// The weight of everything held, as last measured.
    pub fn bytes(&self) -> usize {
        self.book().bytes()
    }

    /// The weight of one source, and of one view, as last measured.
    pub fn weights(&self, source: u64, view: Option<u64>) -> (Option<usize>, Option<usize>) {
        let book = self.book();
        (
            book.sources.get(&source).map(|s| s.bytes),
            view.and_then(|v| book.views.get(&v)).map(|v| v.bytes),
        )
    }

    /// A write to source `id` (`Source::write`): publishes the next revision. Answers what the source answers.
    pub fn source_run(&self, id: u64, request: &str) -> String {
        if request.contains("\"exportLenses\"")
            && crate::protocol::peek_field(request, "op")
                .as_ref()
                .and_then(Value::as_str)
                == Some("exportLenses")
        {
            return self.export_lens_set(id, request);
        }
        // Provisional (#910): the places of the record the source was opened from; a read, no revision, no write lock.
        if request.contains("\"lensPlaces\"")
            && crate::protocol::peek_field(request, "op")
                .as_ref()
                .and_then(Value::as_str)
                == Some("lensPlaces")
        {
            let src = {
                let mut book = self.book();
                let used = book.tick();
                let Some(entry) = book.sources.get_mut(&id) else {
                    return unknown("source");
                };
                entry.used = used;
                Arc::clone(&entry.source)
            };
            return match src.read() {
                Ok(guard) => guard.lens_places(request),
                Err(_) => failed("source"),
            };
        }
        let src = {
            let mut book = self.book();
            let used = book.tick();
            let Some(entry) = book.sources.get_mut(&id) else {
                return unknown("source");
            };
            entry.active += 1;
            entry.used = used;
            Arc::clone(&entry.source)
        };
        let outcome = match src.write() {
            Ok(mut guard) => guarded(|| {
                let before = guard.revision();
                let answer = guard.write(request);
                let published = guard.revision() != before;
                (answer, guard.heap_estimate(), published)
            }),
            Err(_) => None,
        };
        let mut book = self.book();
        match outcome {
            None => {
                book.sources.remove(&id);
                book.views.retain(|_, v| v.source != id);
                failed("source")
            }
            Some((answer, bytes, published)) => {
                if let Some(entry) = book.sources.get_mut(&id) {
                    entry.active = entry.active.saturating_sub(1);
                    entry.bytes = bytes;
                }
                self.keep_within_limit(&mut book, None, Some(id));
                std::mem::drop(book);
                if published {
                    self.lay_out_eager(id, answer)
                } else {
                    answer
                }
            }
        }
    }

    /// Provisional (#366): the views of source `id` opened with `layoutOn: "write"` catch up now, in the order of their handles,
    /// after a write that published a revision. The answer of the write names them (`laidOut`, and `layoutFailed` with the
    /// error for one that could not catch up); a write that publishes nothing, or no such view, leaves it as it is.
    fn lay_out_eager(&self, id: u64, answer: String) -> String {
        let eager: Vec<u64> = {
            let book = self.book();
            book.views
                .iter()
                .filter(|(_, v)| v.source == id && v.layout_on == LayoutOn::Write)
                .map(|(view, _)| *view)
                .collect()
        };
        if eager.is_empty() {
            return answer;
        }
        let mut laid = Vec::new();
        let mut failed = Vec::new();
        for view in eager {
            let done = parse_answer(&self.view_run(view, r#"{"op":"memory"}"#));
            if done["ok"] == json!(true) {
                laid.push(json!(view));
            } else if done["unknown"].is_null() {
                failed.push(json!({"view": view, "error": done["error"]}));
            }
        }
        let mut answer = with_raw(answer, "laidOut", &Value::Array(laid).to_string());
        if !failed.is_empty() {
            answer = with_raw(answer, "layoutFailed", &Value::Array(failed).to_string());
        }
        answer
    }

    /// The read of `Source::read` on a source held by `src`: shared while its query store has what the read needs, with the
    /// builds first under the write lock otherwise (#408). Answers the text and the source's weight when it was measured.
    fn read_source(src: &Arc<RwLock<Source>>, request: &str) -> (String, Option<usize>) {
        if let Some(answer) = src.read().ok().and_then(|s| s.read_shared(request)) {
            return (answer, None);
        }
        let weight = src.write().ok().map(|mut s| {
            s.prepare_read(request);
            s.heap_estimate()
        });
        if let Some(answer) = src.read().ok().and_then(|s| s.read_shared(request)) {
            return (answer, weight);
        }
        match src.write() {
            Ok(mut s) => {
                let answer = s.read(request);
                (answer, Some(s.heap_estimate()))
            }
            Err(_) => (failed("source"), None),
        }
    }

    /// `request` of `open_view` with `carryFrom` replaced by the places of that view (see `open_view`).
    fn carried_request(&self, source: u64, request: &str) -> Result<String, String> {
        let refuse = |text: &str| json!({"ok": false, "error": text}).to_string();
        let mut v: Value = serde_json::from_str(request).map_err(|e| refuse(&e.to_string()))?;
        let from = v
            .as_object_mut()
            .and_then(|m| m.remove("carryFrom"))
            .and_then(|c| c.as_u64())
            .ok_or_else(|| refuse("carryFrom must be the id of a lens view"))?;
        if v.get("lens").is_none_or(Value::is_null) {
            return Err(refuse("carryFrom opens a lens view: it needs a lens"));
        }
        if v["overview"].get("start").is_some_and(|s| !s.is_null()) {
            return Err(refuse(
                "carryFrom and start in the overview both say where the view starts: give one",
            ));
        }
        let view = {
            let book = self.book();
            match book.views.get(&from) {
                Some(entry) if entry.source == source => Arc::clone(&entry.view),
                Some(_) => return Err(refuse("carryFrom names a view of another source")),
                None => return Err(unknown("view")),
            }
        };
        let places = view
            .read()
            .map_err(|_| failed("view"))?
            .lens_places()
            .map_err(|e| refuse(&e))?;
        if !v["overview"].is_object() {
            v["overview"] = json!({});
        }
        v["overview"]["start"] = json!({"carry": true, "nodes": places});
        Ok(v.to_string())
    }

    /// Provisional (#366): a `query` on source `id` itself, without a view (`Source::read`). Any number run at once while the
    /// source's query store has what they need; the first one after a write builds it exclusively.
    pub fn source_read(&self, id: u64, request: &str) -> String {
        let src = {
            let mut book = self.book();
            let used = book.tick();
            let Some(entry) = book.sources.get_mut(&id) else {
                return unknown("source");
            };
            entry.active += 1;
            entry.used = used;
            Arc::clone(&entry.source)
        };
        let outcome = guarded(|| Self::read_source(&src, request));
        let mut book = self.book();
        match outcome {
            None => {
                book.sources.remove(&id);
                book.views.retain(|_, v| v.source != id);
                failed("source")
            }
            Some((answer, bytes)) => {
                if let Some(entry) = book.sources.get_mut(&id) {
                    entry.active = entry.active.saturating_sub(1);
                    if let Some(bytes) = bytes {
                        entry.bytes = bytes;
                    }
                }
                if bytes.is_some() {
                    self.keep_within_limit(&mut book, None, Some(id));
                }
                answer
            }
        }
    }

    /// One request on view `id` (`View::run`, reads first through `View::run_shared`). A view on an older source revision catches
    /// up first. Answers as JSON text, with `sourceRevision`.
    pub fn view_run(&self, id: u64, request: &str) -> String {
        let (view, src, sid) = {
            let mut book = self.book();
            let used = book.tick();
            let Some(entry) = book.views.get_mut(&id) else {
                return unknown("view");
            };
            let sid = entry.source;
            entry.active += 1;
            entry.used = used;
            let view = Arc::clone(&entry.view);
            let Some(source) = book.sources.get_mut(&sid) else {
                // The source went (closed or dropped): the view is of no use.
                book.views.remove(&id);
                return unknown("view");
            };
            source.active += 1;
            source.used = used;
            (view, Arc::clone(&source.source), sid)
        };
        // Lock order: view, then source.
        let outcome =
            (|| -> Option<(String, Option<usize>, Option<usize>, Option<(String, u64)>)> {
                // Provisional (#366): under `layoutOn: "draw"` a `query` to a view that is behind is answered by the source (it needs
                // no drawing), and says so; the view stays as it is.
                // Provisional (#376): a lens view has no layered drawing to answer a `query` from; the query reads the whole graph, so
                // the source answers it, at the source's revision, and says so (and says when the view is behind).
                let lens_query = {
                    let (v, s) = (view.read().ok()?, src.read().ok()?);
                    (v.is_lens_view() && Source::is_query(request))
                        .then(|| v.is_stale(&s).then(|| v.source_revision()))
                };
                if let Some(behind) = lens_query {
                    let (answer, weight) = Self::read_source(&src, request);
                    let mut answer = with_raw(answer, "answeredBy", "\"source\"");
                    if let Some(view_revision) = behind {
                        answer = with_raw(answer, "behind", "true");
                        answer = with_field(answer, "viewRevision", view_revision);
                    }
                    return Some((answer, None, weight, None));
                }
                let behind = {
                    let (v, s) = (view.read().ok()?, src.read().ok()?);
                    v.answers_from_source(&s, request)
                        .then(|| v.source_revision())
                };
                if let Some(view_revision) = behind {
                    let (answer, weight) = Self::read_source(&src, request);
                    let answer = with_raw(answer, "behind", "true");
                    let answer = with_field(answer, "viewRevision", view_revision);
                    let answer = with_raw(answer, "answeredBy", "\"source\"");
                    return Some((answer, None, weight, None));
                }
                if View::is_shared_read(request) {
                    let (v, s) = (view.read().ok()?, src.read().ok()?);
                    if let Some(answer) = guarded(|| v.run_shared(&s, request))? {
                        return Some((answer, None, None, None));
                    }
                }
                let mut v = view.write().ok()?;
                let (answer, mut bytes, adopt) = {
                    let s = src.read().ok()?;
                    let answer = guarded(|| v.run(&s, request))?;
                    (answer, v.heap_estimate(&s), v.wants_adopt())
                };
                // What the view built and the source took is now the source's weight (counted once, with the source), and no
                // longer the view's: both are weighed again.
                let mut source_bytes = None;
                if adopt {
                    if let Ok(mut s) = src.write() {
                        s.adopt(v.cache());
                        bytes = v.heap_estimate(&s);
                        source_bytes = Some(s.heap_estimate());
                    }
                    v.adopted();
                }
                let seen = (v.view_key().to_string(), v.source_revision());
                Some((answer, Some(bytes), source_bytes, Some(seen)))
            })();
        let mut book = self.book();
        let used = book.tick();
        if let Some(source) = book.sources.get_mut(&sid) {
            source.active = source.active.saturating_sub(1);
        }
        match outcome {
            None => {
                book.views.remove(&id);
                failed("view")
            }
            Some((answer, bytes, source_bytes, seen)) => {
                if let (Some(entry), Some(source_bytes)) =
                    (book.sources.get_mut(&sid), source_bytes)
                {
                    entry.bytes = source_bytes;
                }
                if let Some(entry) = book.views.get_mut(&id) {
                    entry.active = entry.active.saturating_sub(1);
                    entry.used = used;
                    if let Some(bytes) = bytes {
                        entry.bytes = bytes;
                    }
                    if let Some((key, revision)) = seen {
                        entry.key = key;
                        entry.revision = revision;
                    }
                }
                if bytes.is_some() {
                    self.keep_within_limit(&mut book, Some(id), Some(sid));
                }
                answer
            }
        }
    }

    /// Drops idle views, least recently used first (not `current`), then idle sources without views, while the total weight is
    /// over the limit.
    fn keep_within_limit(
        &self,
        book: &mut Book,
        current_view: Option<u64>,
        current_source: Option<u64>,
    ) {
        let limit = self.limit.load(std::sync::atomic::Ordering::Relaxed);
        if limit == usize::MAX {
            return;
        }
        while book.bytes() > limit {
            let view = book
                .views
                .iter()
                .filter(|(id, v)| Some(**id) != current_view && v.active == 0 && v.bytes > 0)
                // Leased views go last (a client keeps changing them), then least recently used.
                .min_by_key(|(id, v)| (v.lease.is_some(), v.used, **id))
                .map(|(id, _)| *id);
            if let Some(id) = view {
                book.views.remove(&id);
                book.evicted_views += 1;
                continue;
            }
            let source = book
                .sources
                .iter()
                .filter(|(id, s)| {
                    Some(**id) != current_source
                        && s.active == 0
                        && s.bytes > 0
                        && !book.views.values().any(|v| v.source == **id)
                })
                .min_by_key(|(id, s)| (s.used, **id))
                .map(|(id, _)| *id);
            match source {
                Some(id) => {
                    book.sources.remove(&id);
                    book.evicted_sources += 1;
                }
                None => break,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn the_store_is_send_and_sync() {
        assert_send_sync::<SharedViewStore>();
    }
}
