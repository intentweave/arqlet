//! Provisional (ADR 0033 step 4, #368): the view cache with leases, over the sources and views of the store.
//!
//! A request names a source and a view in one of three ways, and may carry one request for the view (`request`, default
//! `{"op":"descriptor"}`):
//!
//! - `descriptor` (or the first state, `limit` and `options`): the cache looks for a held view with that `viewKey` on the current
//!   source revision, else builds it (the store's `openView`).
//! - `viewKey` alone: the held view with that key. Unknown: `{unknown: "view"}` and the host sends the descriptor. Held on an
//!   older source revision than the source's: it is copied and caught up (the patch from the old revision replayed on the copy,
//!   or the view built again from its descriptor), never answered as current; the answer says `caughtUp` and names the new
//!   `sourceRevision` and `viewKey`.
//! - `leaseToken`: a private view the host got with `lease: {ttlMs}` on an earlier request. Every use extends it by its
//!   time to live; expired or evicted: `{unknown: "lease"}`.
//!
//! Copy on write. A view the cache holds for a key is shared and read-only: reads (`query`, `neighbourhood`, `details`, `find`,
//! `scene`, `memory`, `descriptor`) run on it. Anything else (an edit) runs on a private copy (`View::fork`: the drawing is
//! cloned, not laid out again). The copy is then held under its own key (when it differs and none holds that key; the edits are
//! normalized in the descriptor, so the same state reached by different edits has one key) or dropped. With `lease`, the copy is
//! the host's: it is changed in place by the requests that carry the token and is not shared.
//!
//! Time comes from the host: every call takes `now` (any unit, a number that does not go back; `ttlMs` is in that unit). The
//! store reads no clock. Weight is the store's: views are dropped over its limit, least recently used first, leased ones last.
//! Admission: a view that does not fit beside its source within the limit is answered but not kept (`cache.admitted: false`).
use super::*;

#[derive(Default)]
pub(super) struct Counters {
    hits: u64,
    misses: u64,
    forks: u64,
    catch_ups: u64,
    expired_leases: u64,
    not_admitted: u64,
}

fn append(mut answer: String, name: &str, value: &Value) -> String {
    if answer.ends_with('}') && answer.len() > 2 {
        answer.pop();
        answer.push_str(&format!(",\"{name}\":{value}}}"));
    }
    answer
}

fn unknown_lease() -> String {
    json!({"ok": false, "error": "Unknown lease", "unknown": "lease"}).to_string()
}

impl Book {
    /// Drops the leased views whose lease ended (and that no request is running on); answers how many.
    fn expire(&mut self, now: u64) -> usize {
        let gone: Vec<u64> = self
            .views
            .iter()
            .filter(|(_, v)| v.active == 0 && v.lease.as_ref().is_some_and(|l| l.2 <= now))
            .map(|(id, _)| *id)
            .collect();
        for id in &gone {
            self.views.remove(id);
        }
        self.counters.expired_leases += gone.len() as u64;
        gone.len()
    }
}

impl SharedViewStore {
    /// `cache_request` for a request that carries the time as `now` (required).
    pub fn cache_request_text(&self, source: u64, request: &str) -> String {
        match serde_json::from_str::<Value>(request) {
            Ok(v) => match v["now"].as_u64() {
                Some(now) => self.cache_request(source, request, now),
                None => json!({"ok": false, "error": "`now` (a number) is required: the host passes the time"})
                    .to_string(),
            },
            Err(e) => json!({"ok": false, "error": e.to_string()}).to_string(),
        }
    }

    /// Drops the leases that ended by `now`; answers how many.
    pub fn cache_sweep(&self, now: u64) -> usize {
        self.book().expire(now)
    }

    /// What the cache did: `{ok, shared, leases, hits, misses, forks, catchUps, expiredLeases, notAdmitted, bytes}`.
    pub fn cache_stats(&self) -> String {
        let book = self.book();
        let c = &book.counters;
        json!({"ok": true, "shared": book.views.values().filter(|v| v.shared).count(),
            "leases": book.views.values().filter(|v| v.lease.is_some()).count(),
            "hits": c.hits, "misses": c.misses, "forks": c.forks, "catchUps": c.catch_ups,
            "expiredLeases": c.expired_leases, "notAdmitted": c.not_admitted, "bytes": book.bytes(),
            "evictedViews": book.evicted_views})
        .to_string()
    }

    /// One request on the cache (see the module): finds, builds, copies or catches up the view, runs `request` on it and answers
    /// what the view answers plus `viewKey`, `sourceRevision` and `cache: {hit, shared, forked, admitted}` (and `lease`).
    pub fn cache_request(&self, source: u64, request: &str, now: u64) -> String {
        let v: Value = match serde_json::from_str(request) {
            Ok(v) => v,
            Err(e) => return json!({"ok": false, "error": e.to_string()}).to_string(),
        };
        self.book().expire(now);
        let run = v
            .get("request")
            .filter(|r| !r.is_null())
            .map_or_else(|| r#"{"op":"descriptor"}"#.to_string(), Value::to_string);
        if let Some(token) = v["leaseToken"].as_str() {
            return self.on_lease(token, &run, now, v["lease"]["ttlMs"].as_u64());
        }
        let lease = match v.get("lease").filter(|l| !l.is_null()) {
            None => None,
            Some(l) => match l["ttlMs"].as_u64().filter(|t| *t > 0) {
                Some(ttl) => Some((ttl, l["token"].as_str().map(str::to_string))),
                None => {
                    return json!({"ok": false, "error": "lease needs `ttlMs`, a positive number"})
                        .to_string()
                }
            },
        };
        let (id, hit, caught_up) = match self.resolve(source, &v) {
            Ok(found) => found,
            Err(answer) => return answer,
        };
        let (answer, used, forked) = if View::is_read_only(&run) && lease.is_none() {
            (self.view_run(id, &run), id, false)
        } else {
            // Copy on write: the shared view stays as it is.
            let Some(copy) = self.fork_view(id) else {
                return unknown("view");
            };
            (self.view_run(copy, &run), copy, true)
        };
        let ok = crate::protocol::peek_field(&answer, "ok").and_then(|o| o.as_bool()) == Some(true);
        let (mut shared, mut admitted) = (hit, true);
        let mut leased = None;
        let mut book = self.book();
        // The key as the view answered with it, before a twin takes its place.
        let mut key = book.views.get(&used).map(|e| e.key.clone());
        if hit {
            book.counters.hits += 1;
        } else {
            book.counters.misses += 1;
            // Built (or caught up) for this request: kept when it fits.
            (shared, admitted) = self.keep_shared(&mut book, id);
        }
        if let (Some((ttl, token)), true) = (lease, forked) {
            // A token the host gives must name one view only: a second view under it would let one holder reach the other's.
            if let Some(given) = &token {
                let taken = book.views.iter().any(|(other, e)| {
                    *other != used && e.lease.as_ref().is_some_and(|l| &l.0 == given)
                });
                if taken {
                    book.views.remove(&used);
                    return json!({"ok": false, "error": "lease token is in use", "conflict": "lease"})
                        .to_string();
                }
            }
            // The host's view: private, kept by the token.
            if let Some(entry) = book.views.get_mut(&used) {
                let token = token.unwrap_or_else(|| {
                    format!(
                        "lt-{used:x}-{:016x}",
                        arqlet_model::ids::hash_id(&format!("{}:{used}:{now}", entry.key))
                    )
                });
                let expires = now.saturating_add(ttl);
                entry.lease = Some((token.clone(), ttl, expires));
                leased = Some(json!({"token": token, "ttlMs": ttl, "expiresAt": expires}));
                (shared, admitted) = (false, true);
            }
        } else if forked {
            if ok {
                (shared, admitted) = self.keep_shared(&mut book, used);
            } else {
                book.views.remove(&used);
                (shared, admitted) = (false, true);
            }
        }
        key = key.or_else(|| book.views.get(&id).map(|e| e.key.clone()));
        drop(book);
        let mut answer = answer;
        if crate::protocol::peek_field(&answer, "viewKey").is_none() {
            if let Some(key) = &key {
                answer = append(answer, "viewKey", &json!(key));
            }
        }
        if let Some(done) = caught_up {
            if crate::protocol::peek_field(&answer, "caughtUp").is_none() {
                answer = append(answer, "caughtUp", &done);
            }
        }
        if let Some(lease) = leased {
            answer = append(answer, "lease", &lease);
        }
        append(
            answer,
            "cache",
            &json!({"hit": hit, "shared": shared, "forked": forked, "admitted": admitted}),
        )
    }

    /// A request carrying a lease token: the private view runs it, and the lease is extended from `now`.
    fn on_lease(&self, token: &str, run: &str, now: u64, ttl: Option<u64>) -> String {
        let (id, ttl, expires) = {
            let mut book = self.book();
            let used = book.tick();
            let Some((id, entry)) = book
                .views
                .iter_mut()
                .find(|(_, e)| e.lease.as_ref().is_some_and(|l| l.0 == token))
            else {
                return unknown_lease();
            };
            let (t, ttl_now, before) = entry.lease.clone().expect("lease");
            let ttl = ttl.filter(|t| *t > 0).unwrap_or(ttl_now);
            // Extending never shortens: requests may arrive out of the order of their `now`.
            let expires = before.max(now.saturating_add(ttl));
            entry.lease = Some((t, ttl, expires));
            entry.used = used;
            (*id, ttl, expires)
        };
        let answer = self.view_run(id, run);
        let book = self.book();
        let Some(entry) = book.views.get(&id) else {
            return unknown_lease();
        };
        let mut answer = answer;
        if crate::protocol::peek_field(&answer, "viewKey").is_none() {
            answer = append(answer, "viewKey", &json!(entry.key));
        }
        let answer = append(
            answer,
            "lease",
            &json!({"token": token, "ttlMs": ttl, "expiresAt": expires}),
        );
        append(
            answer,
            "cache",
            &json!({"hit": true, "shared": false, "forked": false, "admitted": true}),
        )
    }

    /// The shared view for the request: `(handle, hit, caughtUp)`, or the answer to give. A view that was built is not shared
    /// yet (`keep_shared` decides, after the request ran).
    fn resolve(&self, source: u64, v: &Value) -> Result<(u64, bool, Option<Value>), String> {
        let src = {
            let mut book = self.book();
            let used = book.tick();
            let Some(entry) = book.sources.get_mut(&source) else {
                return Err(unknown("source"));
            };
            entry.used = used;
            Arc::clone(&entry.source)
        };
        let current = match src.read() {
            Ok(guard) => guard.revision(),
            Err(_) => return Err(failed("source")),
        };
        let has_descriptor = v.get("descriptor").is_some_and(|d| !d.is_null());
        let key_alone = v["viewKey"].as_str().filter(|_| !has_descriptor);
        let held = |book: &Book, key: &str| {
            book.views
                .iter()
                .find(|(_, e)| e.shared && e.source == source && e.key == key)
                .map(|(id, e)| (*id, e.revision))
        };
        if let Some(key) = key_alone {
            let found = held(&self.book(), key);
            let Some((id, revision)) = found else {
                self.book().counters.misses += 1;
                return Err(unknown("view"));
            };
            if revision == current {
                return Ok((id, true, None));
            }
            // Held on an older revision: a copy catches up (the shared entry keeps its key and its old revision).
            let Some(copy) = self.fork_view(id) else {
                return Err(unknown("view"));
            };
            let done = crate::protocol::peek_field(
                &self.view_run(copy, r#"{"op":"descriptor"}"#),
                "caughtUp",
            );
            let mut book = self.book();
            book.counters.catch_ups += 1;
            let id = Self::dedupe(&mut book, copy);
            return Ok((id, false, done));
        }
        if has_descriptor {
            let wanted = crate::views::view_key(&v["descriptor"]);
            let found = held(&self.book(), &wanted);
            if let Some((id, revision)) = found.filter(|(_, r)| *r == current) {
                let _ = revision;
                return Ok((id, true, None));
            }
        }
        let mut open = serde_json::Map::new();
        for field in [
            "descriptor",
            "limit",
            "options",
            "layout",
            "lens",
            "selection",
            "catchUp",
            "layoutOn",
        ] {
            if let Some(value) = v.get(field).filter(|x| !x.is_null()) {
                open.insert(field.into(), value.clone());
            }
        }
        open.insert("scene".into(), json!(false));
        let answer = parse_answer(&self.open_view(source, &Value::Object(open).to_string()));
        if answer["ok"] != json!(true) {
            return Err(answer.to_string());
        }
        let Some(id) = answer["view"].as_u64() else {
            return Err(answer.to_string());
        };
        let mut book = self.book();
        let kept = Self::dedupe(&mut book, id);
        Ok((kept, kept != id, None))
    }

    /// If another shared view of the same source holds the same key at the same revision as `id`, `id` is dropped and that one is
    /// the answer; else `id`.
    fn dedupe(book: &mut Book, id: u64) -> u64 {
        let Some((source, key, revision)) = book
            .views
            .get(&id)
            .map(|e| (e.source, e.key.clone(), e.revision))
        else {
            return id;
        };
        let twin = book
            .views
            .iter()
            .find(|(other, e)| {
                **other != id
                    && e.shared
                    && e.source == source
                    && e.key == key
                    && e.revision == revision
            })
            .map(|(other, _)| *other);
        match twin {
            Some(other) => {
                book.views.remove(&id);
                other
            }
            None => id,
        }
    }

    /// Makes view `id` a shared one when it fits: `(shared, admitted)`. Another view holding its key takes its place (it is
    /// dropped; shared). A view that does not fit beside its source within the store's limit is not admitted (dropped).
    fn keep_shared(&self, book: &mut Book, id: u64) -> (bool, bool) {
        let Some((source, bytes)) = book.views.get(&id).map(|e| (e.source, e.bytes)) else {
            return (false, true);
        };
        if Self::dedupe(book, id) != id {
            return (true, true);
        }
        let beside = book.sources.get(&source).map_or(0, |s| s.bytes);
        if self
            .limit()
            .is_some_and(|limit| beside.saturating_add(bytes) > limit)
        {
            book.views.remove(&id);
            book.counters.not_admitted += 1;
            return (false, false);
        }
        if let Some(entry) = book.views.get_mut(&id) {
            entry.shared = true;
        }
        (true, true)
    }

    /// A private copy of view `id` (not shared, not leased): the drawing cloned, or the view opened again from its descriptor
    /// while its first layout is pending. `None` when the view is gone.
    fn fork_view(&self, id: u64) -> Option<u64> {
        let (view, src, sid) = {
            let mut book = self.book();
            let used = book.tick();
            let entry = book.views.get_mut(&id)?;
            entry.used = used;
            let (sid, view) = (entry.source, Arc::clone(&entry.view));
            let source = book.sources.get(&sid)?;
            (view, Arc::clone(&source.source), sid)
        };
        let copy = {
            let (v, s) = (view.read().ok()?, src.read().ok()?);
            guarded(|| v.fork(&s).map(|c| (c.heap_estimate(&s), c)))?
        };
        let (bytes, copy) = match copy {
            Some(made) => made,
            None => {
                let held = parse_answer(&self.view_run(id, r#"{"op":"descriptor"}"#));
                let descriptor = held
                    .get("descriptor")
                    .filter(|_| held["ok"] == json!(true))?;
                let opened = parse_answer(&self.open_view(
                    sid,
                    &json!({"descriptor": descriptor, "scene": false}).to_string(),
                ));
                let new = opened["view"]
                    .as_u64()
                    .filter(|_| opened["ok"] == json!(true))?;
                self.book().counters.forks += 1;
                return Some(new);
            }
        };
        let mut book = self.book();
        let used = book.tick();
        book.sources.get(&sid)?;
        book.next_view += 1;
        let new = book.next_view;
        book.views.insert(
            new,
            ViewEntry {
                source: sid,
                key: copy.view_key().to_string(),
                revision: copy.source_revision(),
                layout_on: copy.state().layout_on,
                lens: copy.is_lens_view(),
                view: Arc::new(RwLock::new(copy)),
                bytes,
                used,
                active: 0,
                shared: false,
                lease: None,
            },
        );
        book.counters.forks += 1;
        self.keep_within_limit(&mut book, Some(new), Some(sid));
        Some(new)
    }
}
