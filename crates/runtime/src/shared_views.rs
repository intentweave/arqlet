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
use crate::views::{Source, View};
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
    bytes: usize,
    used: u64,
    active: usize,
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
#[derive(Default)]
pub struct SharedViewStore {
    book: Mutex<Book>,
    limit: Option<usize>,
}

fn unknown(what: &str) -> String {
    json!({"ok": false, "error": format!("Unknown {what}"), "unknown": what}).to_string()
}

fn failed(what: &str) -> String {
    json!({"ok": false, "error": format!("The {what} failed and was closed")}).to_string()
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

impl SharedViewStore {
    /// A store with a limit in bytes over all its sources and views (`None`: no limit).
    pub fn with_limit(limit: Option<usize>) -> Self {
        SharedViewStore {
            book: Mutex::default(),
            limit,
        }
    }

    fn book(&self) -> MutexGuard<'_, Book> {
        self.book.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Opens a source on a graph (`{"graph": {...}}`); answers `{ok, source, sourceRevision, nodes, edges}`.
    pub fn open_source(&self, request: &str) -> String {
        let opened = guarded(|| Source::open(request));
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
            let opened = guarded(|| View::open(&guard, &v));
            match opened {
                None => Ok(None),
                Some(Err(error)) => Err(error),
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
            Err(error) => json!({"ok": false, "error": error}).to_string(),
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
                        view: Arc::new(RwLock::new(view)),
                        bytes,
                        used,
                        active: 0,
                    },
                );
                self.keep_within_limit(&mut book, Some(id), Some(source));
                with_field(answer, "view", id)
            }
        }
    }

    /// Closes a view; answers whether it was open. The source stays.
    pub fn close_view(&self, id: u64) -> bool {
        self.book().views.remove(&id).is_some()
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
                let answer = guard.write(request);
                (answer, guard.heap_estimate())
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
            Some((answer, bytes)) => {
                if let Some(entry) = book.sources.get_mut(&id) {
                    entry.active = entry.active.saturating_sub(1);
                    entry.bytes = bytes;
                }
                self.keep_within_limit(&mut book, None, Some(id));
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
        let outcome = (|| -> Option<(String, Option<usize>, Option<usize>)> {
            if View::is_shared_read(request) {
                let (v, s) = (view.read().ok()?, src.read().ok()?);
                if let Some(answer) = guarded(|| v.run_shared(&s, request))? {
                    return Some((answer, None, None));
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
            Some((answer, Some(bytes), source_bytes))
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
            Some((answer, bytes, source_bytes)) => {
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
        let Some(limit) = self.limit else { return };
        while book.bytes() > limit {
            let view = book
                .views
                .iter()
                .filter(|(id, v)| Some(**id) != current_view && v.active == 0 && v.bytes > 0)
                .min_by_key(|(id, v)| (v.used, **id))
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
