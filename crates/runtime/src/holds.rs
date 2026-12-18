//! Provisional (ADR 0057, D1 and D4): held revisions. `{"op": "hold"}` keeps the revision the session stands at and answers a key;
//! a read names it with `hold` (`exportRows`, `query`, `content`, ...), `diffRows` takes it as `base: {hold}` or `head: {hold}`,
//! and `{"op": "release", "hold": key}` lets go of it.
//!
//! The key is `h1.<revision>.<content revision>.<sequence>.<epoch>.<serial>`: the triple a row cursor binds, plus the epoch of the
//! table (a new one at every `import` and `load`, and in every process) and the serial of the hold in it (two holds at the same
//! state are two holds: each has its own key, and a release ends only its own), so that a key of another session or of a lost one finds nothing
//! and answers `gone`, never the revision that now has the same number. A hold ends at `release`, at the idle time
//! (`IDLE_MS`; the engine has no clock, so the host says the time in `nowMs`: a hold made before the first `nowMs` has no expiry
//! until then, and starts its idle time at the first one; a `nowMs` that is not a whole number is refused) or with the session.
//!
//! The table is shared (an `Arc`) by the writer and every revision made from it, so that a read on the published revision finds
//! the holds without the writer's lock. The held revisions are sessions of their own (`EngineSession::read_revision`) with an empty
//! table, which is what keeps the table from holding itself alive.
use crate::engine_session::EngineSession;
use serde_json::{json, Value};
use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// How long a hold lasts without a read that names it (milliseconds of the host's clock).
pub const IDLE_MS: u64 = 60_000;
/// How many keys of ended holds are remembered, to say why they ended.
const REMEMBERED: usize = 256;
/// What `EngineSession::publish_key` gives.
pub(crate) type Key = (u64, u64, u64, u64, bool, usize, u64);

static EPOCHS: AtomicU64 = AtomicU64::new(0);

struct Entry {
    session: Arc<EngineSession>,
    key: Key,
    /// `None` until the host's clock is first seen.
    expires_ms: Option<u64>,
    revision: u64,
}

#[derive(Default)]
struct Table {
    /// 0 until the first hold; a new one after `reset`.
    epoch: u64,
    now_ms: u64,
    /// Whether a request has said the time (`nowMs`) yet.
    clock_seen: bool,
    /// The serial of the next hold of this epoch.
    serial: u64,
    entries: BTreeMap<String, Entry>,
    ended: BTreeMap<String, &'static str>,
    ended_order: VecDeque<String>,
}

impl Table {
    fn advance(&mut self, request: &Value) -> Result<(), String> {
        match request.get("nowMs") {
            None | Some(Value::Null) => {}
            Some(v) => {
                let now = v
                    .as_u64()
                    .ok_or("nowMs must be a whole number of milliseconds")?;
                if !self.clock_seen {
                    // Holds made before the first clock start their idle time now, not at the unrelated 0 they were made at.
                    self.clock_seen = true;
                    self.now_ms = now;
                    for e in self.entries.values_mut() {
                        e.expires_ms = Some(now.saturating_add(IDLE_MS));
                    }
                }
                self.now_ms = self.now_ms.max(now);
            }
        }
        let now = self.now_ms;
        let expired: Vec<String> = self
            .entries
            .iter()
            .filter(|(_, e)| e.expires_ms.is_some_and(|x| x <= now))
            .map(|(k, _)| k.clone())
            .collect();
        for key in expired {
            self.entries.remove(&key);
            self.remember(key, "expired");
        }
        Ok(())
    }

    /// When a hold made or read now expires: `None` while no clock was seen.
    fn expiry(&self) -> Option<u64> {
        self.clock_seen.then(|| self.now_ms.saturating_add(IDLE_MS))
    }

    fn remember(&mut self, key: String, reason: &'static str) {
        if self.ended.insert(key.clone(), reason).is_none() {
            self.ended_order.push_back(key);
        }
        while self.ended_order.len() > REMEMBERED {
            if let Some(old) = self.ended_order.pop_front() {
                self.ended.remove(&old);
            }
        }
    }
}

/// The holds of a session and of the revisions made from it.
#[derive(Clone, Default)]
pub(crate) struct Holds(Arc<Mutex<Table>>);

/// The refusal for a key that names nothing: `reason` is what the table remembers (`released`, `expired`), and `restarted` for a key
/// it never knew (another epoch, another process: the session behind it is gone).
pub(crate) fn gone(name: &str, reason: &str) -> Value {
    let mut answer = json!({"ok": false, "error": "gone", "hold": name, "reason": reason});
    if let Some(revision) = name.split('.').nth(1).and_then(|n| n.parse::<u64>().ok()) {
        answer["revision"] = json!(revision);
    }
    answer
}

/// The refusal for a request that cannot be read (a `nowMs` that is no whole number).
fn refusal(message: String) -> Value {
    json!({"ok": false, "error": message})
}

/// Whether `request` names a hold: `hold`, `base: {hold}` or `head: {hold}`.
pub(crate) fn names_hold(request: &Value) -> bool {
    request.get("hold").is_some_and(Value::is_string)
        || ["base", "head"]
            .iter()
            .any(|k| request[*k].get("hold").is_some_and(Value::is_string))
}

/// The key a request names (`hold`, `base: {hold}` or `head: {hold}`), or `None`.
fn named(request: &Value) -> Option<&str> {
    request
        .get("hold")
        .or_else(|| request["head"].get("hold"))
        .or_else(|| request["base"].get("hold"))
        .and_then(Value::as_str)
}

/// What a host answers for a session it does not know (never opened, closed, dropped, or lost with a process that restarted)
/// when the request names a held revision: `gone` with the reason `restarted`, never "Unknown session" (ADR 0057, D1): the hold went
/// with the session. `None` when the request names no hold.
pub fn gone_with_session(request: &str) -> Option<String> {
    if !request.contains("\"hold\"") {
        return None;
    }
    let v: Value = serde_json::from_str(request).ok()?;
    named(&v).map(|name| gone(name, "restarted").to_string())
}

impl Holds {
    fn table(&self) -> MutexGuard<'_, Table> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.table().entries.is_empty()
    }

    /// Every hold ends: the session now holds another graph.
    pub(crate) fn reset(&self) {
        *self.table() = Table::default();
    }

    /// Takes the host's clock from the request and lets the holds past their time expire.
    pub(crate) fn tick(&self, request: &Value) -> Result<(), String> {
        self.table().advance(request)
    }

    /// How many holds there are.
    pub(crate) fn len(&self) -> usize {
        self.table().entries.len()
    }

    /// Adds a hold on `session`, made at `key`; answers the key text and when it expires.
    pub(crate) fn add(
        &self,
        session: Arc<EngineSession>,
        key: Key,
        revision: u64,
    ) -> (String, Option<u64>) {
        let mut t = self.table();
        if t.epoch == 0 {
            t.epoch = EPOCHS.fetch_add(1, Ordering::Relaxed) + 1;
        }
        t.serial += 1;
        let name = format!("h1.{revision}.{}.{}.{}.{}", key.2, key.3, t.epoch, t.serial);
        let expires_ms = t.expiry();
        t.entries.insert(
            name.clone(),
            Entry {
                session,
                key,
                expires_ms,
                revision,
            },
        );
        (name, expires_ms)
    }

    /// The held revision of `name`, which a read that names it renews; the refusal when it is gone.
    pub(crate) fn resolve(&self, name: &str, request: &Value) -> Result<Arc<EngineSession>, Value> {
        let mut t = self.table();
        t.advance(request).map_err(refusal)?;
        let expiry = t.expiry();
        match t.entries.get_mut(name) {
            Some(e) => {
                e.expires_ms = expiry;
                Ok(Arc::clone(&e.session))
            }
            None => {
                let reason = t.ended.get(name).copied().unwrap_or("restarted");
                Err(gone(name, reason))
            }
        }
    }

    /// Ends the hold `name`.
    pub(crate) fn release(&self, name: &str, request: &Value) -> Result<(), Value> {
        let mut t = self.table();
        t.advance(request).map_err(refusal)?;
        if t.entries.remove(name).is_some() {
            t.remember(name.to_string(), "released");
            return Ok(());
        }
        let reason = t.ended.get(name).copied().unwrap_or("restarted");
        Err(gone(name, reason))
    }

    /// Whether a hold was made at this key of the publish (a revision a hold keeps is not kept a second time).
    pub(crate) fn holds_key(&self, key: &Key) -> bool {
        self.table().entries.values().any(|e| e.key == *key)
    }

    /// How many holds there are and what they weigh beside `writer` (what each does not share with it).
    pub(crate) fn load(&self, writer: &EngineSession) -> (usize, u64) {
        let t = self.table();
        let bytes = t
            .entries
            .values()
            .map(|e| e.session.hold_bytes_beside(writer))
            .sum();
        (t.entries.len(), bytes)
    }

    /// `[{hold, revision, bytes, base, flat, dense, hashes, expiresMs}]`, by key (`bytes` is the sum of the four parts).
    pub(crate) fn list(&self, writer: &EngineSession) -> Vec<Value> {
        let t = self.table();
        t.entries
            .iter()
            .map(|(name, e)| {
                let p = e.session.hold_parts_beside(writer);
                json!({"hold": name, "revision": e.revision, "bytes": p.total(),
                    "base": p.base, "flat": p.flat, "dense": p.dense, "hashes": p.hashes, "expiresMs": e.expires_ms})
            })
            .collect()
    }
}
