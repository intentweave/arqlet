//! Provisional (ADR 0024 C2, ADR 0030): the sessions of one process, usable from several threads at once. Sessions run in
//! parallel with each other and one at a time each: the store's map, weights and least-recently-used order sit behind one
//! short lock (look up, account, choose what to drop), and every session behind a lock of its own, under which its request
//! runs. A computation never runs under the store's lock.
//!
//! As `SessionStore` (ADR 0023 R7), the store has a limit in bytes over all sessions: after every request the session
//! that ran it is weighed again (`EngineSession::heap_estimate`), and while the sessions together weigh more than the
//! limit, the least recently used one is dropped and answered as unknown afterwards. Unlike there, a session that is
//! running a request (or about to) is never dropped; with sessions growing at the same time the limit is therefore soft,
//! and a host bounds the overshoot by how many heavy requests it lets run at once (ADR 0024, item 3).
//!
//! The store holds no thread, clock or I/O: the host (the native Node adapter, `crates/node`, or a native server) decides
//! which thread runs a request. Each session's answers are the same as in a serial run, for any number of threads: no
//! session reads another, and the layout does not depend on the thread it runs on. Calls on one session are serialized
//! by its lock but not ordered: a host that needs them in order (every host does) sends the next one after the answer to
//! the previous one, as `@arqlet/node` does.
use crate::engine_session::EngineSession;
use serde_json::json;
use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

/// Provisional (ADR 0041, decision 5, decided: by default readers never wait): the source size from which a write may take the
/// published revision out to edit in place, which keeps readers that arrive meanwhile waiting for the request. `usize::MAX` (the
/// default): never; the writer builds beside the revision, copy on write, at the price of copying what it changes (the snapshot,
/// and the query index on its first edit). A session opts into the take-out when it is opened (`SharedSessionStore::open_with(Writes::InPlace)`), a host for all
/// its sessions with `SharedSessionStore::set_in_place_from`, `0` for any
/// size (for example for write-only sessions): a writer that is the only holder then edits in place, and a reader that holds the
/// revision keeps the writer from taking it, never the other way round.
pub const IN_PLACE_FROM_NODES: usize = usize::MAX;

/// Provisional (ADR 0041, decision 5, addendum): how a session of the store writes, chosen when it is opened
/// (`SharedSessionStore::open_with`) and never changed; one session's choice does not touch another's.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Writes {
    /// The default: a write builds beside the published revision and copies what it changes, so that readers never wait.
    #[default]
    Copy,
    /// Opt-in for a session that nobody reads while it is written: a write takes the published revision out and edits it in place
    /// when it is the only holder (the cost of 0.14.1), and a reader that arrives meanwhile waits until the write publishes. When
    /// something holds the revision, the write falls back to the copy path. The answers are the same either way.
    InPlace,
}

impl Writes {
    /// Reads the option text of a host (`"copy"`, `"inPlace"`).
    pub fn parse(text: &str) -> Option<Writes> {
        match text {
            "copy" => Some(Writes::Copy),
            "inPlace" => Some(Writes::InPlace),
            _ => None,
        }
    }
}

/// Provisional (ADR 0054, S0, decision 5 of section 7a): how many replaced revisions a session keeps for reads that name them
/// (`expectedRevision`, a row cursor), and the most bytes those may weigh together beside the published one (what they do not share
/// with it, `RevisionWeight`). Over either limit the oldest unpinned revision (one no reader holds) is evicted, and the write's answer
/// says so (`evictedRevisions`). The default keeps none: a read that names a revision other than the published one is refused, as ever.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RevisionBudget {
    pub count: usize,
    pub bytes: usize,
}

impl Default for RevisionBudget {
    fn default() -> Self {
        RevisionBudget {
            count: 0,
            bytes: usize::MAX,
        }
    }
}

/// What a read names of the revision it is for: the structure's revision, the content revision, the change log's sequence
/// (`expectedRevision`, `expectedContentRevision`, `expectedSequence`, or what a rows cursor is bound to).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Pin {
    revision: Option<u64>,
    content: Option<u64>,
    sequence: Option<u64>,
}

impl Pin {
    /// The pin of a read request; `None` when it names no revision.
    fn of(request: &str) -> Option<Pin> {
        let v: serde_json::Value = serde_json::from_str(request).ok()?;
        // ADR 0057: a read that names a held revision is answered from it (a cursor made inside a hold stays good while it lasts).
        if crate::holds::names_hold(&v) {
            return None;
        }
        let rows = matches!(v["op"].as_str(), Some("exportRows" | "diffRows"));
        let named = |key: &str| v.get(key).and_then(serde_json::Value::as_u64);
        let mut pin = Pin {
            revision: if rows {
                named("expectedRevision")
            } else {
                None
            },
            content: named("expectedContentRevision"),
            sequence: if rows {
                named("expectedSequence")
            } else {
                None
            },
        };
        if rows {
            // r2 . revision . content . sequence . nodes . edges . n|e . hash|- . id
            if let Some(text) = v.get("cursor").and_then(serde_json::Value::as_str) {
                let parts: Vec<&str> = text.splitn(9, '.').collect();
                if parts.len() == 9 && parts[0] == "r2" {
                    let number = |i: usize| parts[i].parse::<u64>().ok();
                    pin.revision = pin.revision.or(number(1));
                    pin.content = pin.content.or(number(2));
                    pin.sequence = pin.sequence.or(number(3));
                }
            }
        }
        (pin != Pin::default()).then_some(pin)
    }

    fn matches(&self, key: &Key) -> bool {
        self.revision.is_none_or(|n| n == key.0)
            && self.content.is_none_or(|n| n == key.2)
            && self.sequence.is_none_or(|n| n == key.3)
    }
}

/// Provisional (ADR 0054, S0): a revision pinned by `SharedSessionStore::pin_read` until this is dropped. The read answers from
/// this `Arc` and from nothing else.
pub struct PinnedRead {
    session: Arc<Session>,
    /// Taken out only by `drop`, which lets go of it before the session looks at what is still held.
    revision: Option<Arc<Revision>>,
    /// The budget when the revision was pinned: when it ends and the budget is on, the revision no one holds is evicted at once.
    budget: RevisionBudget,
    /// ADR 0057: the held revision the read names (`hold`), taken when it was pinned: a `release` that follows does not take it from
    /// this read.
    held: Option<Arc<EngineSession>>,
}

impl PinnedRead {
    fn revision_arc(&self) -> &Arc<Revision> {
        self.revision.as_ref().expect("held until dropped")
    }

    /// The revision number (the structure's) this read answers at.
    pub fn revision(&self) -> u64 {
        self.revision_arc().key.0
    }
}

impl Drop for PinnedRead {
    fn drop(&mut self) {
        drop(self.revision.take());
        if self.budget.count > 0 {
            self.session.trim(self.budget);
        }
    }
}

/// What `Session::pinned` finds.
enum Pinned {
    Found(Arc<Revision>),
    Gone(Key),
    Unavailable,
}

/// What `EngineSession::publish_key` gives.
type Key = (u64, u64, u64, u64, bool, usize, u64);

/// One revision of a session as readers see it (ADR 0041, step a): immutable once published. A reader clones the `Arc` under
/// the session's short lock and then answers from it with no lock held; the writer never changes it and builds the next one
/// from its own state.
struct Revision {
    /// The snapshot, the content and a query store that shares what the writer's keeps (`EngineSession::read_revision`): only
    /// `run_shared` and `prepare_read_shared` are called on it, and what readers build lands in its own store.
    session: EngineSession,
    /// The writer's weight when it published this revision, and the weight of the store's own structures then: what readers
    /// build later is added to the first (`weight`).
    bytes: usize,
    cache_bytes: usize,
    key: Key,
    /// The weights of this revision's own chunks and parts, kept for weighing it beside later revisions (`weight_beside`).
    memo: crate::memory::WeightMemo,
}

impl Revision {
    /// Provisional (ADR 0054, S0): what this revision holds that `published` does not share with it, by part.
    fn weight_beside(&self, published: &Revision) -> crate::memory::RevisionWeight {
        self.session.weight_beside(&published.session, &self.memo)
    }

    fn weight(&self) -> usize {
        self.bytes + self.session.cache_bytes().saturating_sub(self.cache_bytes)
    }
}

/// What a session's readers find: the published revision, or nothing while the writer works on it in place.
struct Published {
    revision: Option<Arc<Revision>>,
    /// The writer took the revision out because it was the only holder, to edit what it holds in place (the in-place patch
    /// path, `patch/fast.rs`, has `strong_count` conditions): a reader that arrives meanwhile waits for the write (ADR 0041,
    /// decision 5, proposed). Never set while a reader holds the revision: the writer then builds beside it and readers do not
    /// wait for it.
    building: bool,
    /// Revisions published so far (tests and measurements).
    published: u64,
    /// Writes that took the revision out to edit in place.
    taken: u64,
    /// A write panicked: the session is given up, and no later write may publish it again.
    failed: bool,
    /// Provisional (ADR 0054, S0): the replaced revisions kept for reads that name them, the newest first, with what each does not
    /// share with the published one as of the last publish. Only the writer (under its lock) adds or removes entries; a reader
    /// clones an `Arc` under this lock, which is what pins a revision (its count is then above 1).
    held: VecDeque<Held>,
    /// Revisions evicted when a pin ended (no write was there to say so): the next write's answer reports them.
    unreported: Vec<u64>,
    /// ADR 0057: how many revisions the session holds for its host (`hold`) and what they weigh beside the writer, as of the last
    /// request: they count against the budget beside the kept ones.
    hold_load: (usize, u64),
}

/// A replaced revision the session keeps (`Published::held`).
struct Held {
    revision: Arc<Revision>,
    weight: crate::memory::RevisionWeight,
}

/// What a publish says besides the revision: the weight it adds to the writer's, and the revisions it evicted.
#[derive(Default)]
struct Outcome {
    /// The weight of a copy of the view the replaced revision still holds, and of the kept revisions beside the published one.
    bytes: usize,
    reported: Reported,
}

/// What a write says of the kept revisions in its answer: the revisions evicted since the last answer, and, when every revision
/// that could go is pinned and the budget is still exceeded, how many are held and how much they weigh.
#[derive(Default)]
struct Reported {
    evicted: Vec<u64>,
    over: Option<(usize, u64)>,
}

/// A session of the store: the writer's state behind a mutex of its own (one write at a time, as ever), and the revision readers
/// answer from. Lock order: `writer`, then `published`; `published` is held for a clone of an `Arc`, a take or an assignment only.
struct Session {
    /// This session's choice (`Writes::InPlace`: every write may take the revision out).
    in_place: bool,
    writer: Mutex<EngineSession>,
    published: Mutex<Published>,
    changed: Condvar,
}

impl Default for Session {
    fn default() -> Self {
        Session::new(Writes::Copy)
    }
}

impl Session {
    fn new(writes: Writes) -> Self {
        Self::with_cap(writes, None)
    }

    fn with_cap(writes: Writes, max_bytes: Option<u64>) -> Self {
        let empty = EngineSession::default();
        let revision = Arc::new(Revision {
            key: empty.publish_key(),
            session: empty.read_revision(),
            bytes: 0,
            cache_bytes: 0,
            memo: Default::default(),
        });
        Session {
            in_place: writes == Writes::InPlace,
            writer: Mutex::new(empty_writer(max_bytes)),
            published: Mutex::new(Published {
                revision: Some(revision),
                building: false,
                published: 0,
                taken: 0,
                failed: false,
                held: VecDeque::new(),
                unreported: Vec::new(),
                hold_load: (0, 0),
            }),
            changed: Condvar::new(),
        }
    }
}

fn empty_writer(max_bytes: Option<u64>) -> EngineSession {
    let mut session = EngineSession::default();
    session.set_max_bytes(max_bytes);
    session
}

/// The weight (`Revision::bytes`) from which the replaced revision is dropped on a thread of its own (#551).
#[cfg(not(target_arch = "wasm32"))]
const RELEASE_ASIDE_BYTES: usize = 8 << 20;

/// How many replaced revisions may be in flight on release threads at once, process-wide (#579 review). Above it a revision is
/// dropped on the writing thread, as before, so a burst of writes across many sessions keeps at most this many old revisions
/// alive beside the published ones, and spawns at most this many threads.
#[cfg(not(target_arch = "wasm32"))]
const RELEASE_ASIDE_MAX: usize = 2;

/// Replaced revisions currently being dropped on a release thread.
#[cfg(not(target_arch = "wasm32"))]
static RELEASE_IN_FLIGHT: AtomicUsize = AtomicUsize::new(0);

/// Drops the revision a write has replaced. Freeing the graph of a large one (a hundred thousand nodes, each with its strings) is a
/// good part of what the write that replaced it costs, and nothing waits for the result, so on native builds a large one that no
/// reader holds is freed on a thread of its own, after the readers' lock is released (parallelism belongs in the runtime; the
/// answers and every later revision are the same). At most `RELEASE_ASIDE_MAX` are in flight; small ones, one beyond that bound,
/// and `wasm32` (no threads) are dropped here, and so is one when no thread can be made. Only the moment the memory is freed
/// moves: a heap count read right after a write (`memory().heapBytes` in the Node host, `trimMemory`) may still include it.
fn release(old: Option<Arc<Revision>>) {
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(o) = old {
        if o.bytes >= RELEASE_ASIDE_BYTES && Arc::strong_count(&o) == 1 {
            // Take a slot if one is free (a compare-exchange loop; `fetch_update` is renamed on newer toolchains).
            let mut n = RELEASE_IN_FLIGHT.load(Ordering::Acquire);
            let slot = loop {
                if n >= RELEASE_ASIDE_MAX {
                    break false;
                }
                match RELEASE_IN_FLIGHT.compare_exchange_weak(
                    n,
                    n + 1,
                    Ordering::AcqRel,
                    Ordering::Acquire,
                ) {
                    Ok(_) => break true,
                    Err(seen) => n = seen,
                }
            };
            if slot {
                let spawned = std::thread::Builder::new()
                    .name("arqlet-release".into())
                    .spawn(move || {
                        drop(o);
                        RELEASE_IN_FLIGHT.fetch_sub(1, Ordering::AcqRel);
                    });
                // A failed spawn drops the closure, and the revision with it, on this thread; give the slot back.
                if spawned.is_err() {
                    RELEASE_IN_FLIGHT.fetch_sub(1, Ordering::AcqRel);
                }
            }
        }
        return;
    }
    #[cfg(target_arch = "wasm32")]
    drop(old);
}

impl Session {
    fn published(&self) -> MutexGuard<'_, Published> {
        // Held for an `Arc` clone, a take or an assignment: a poisoned lock is taken over.
        self.published
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Like `current`, for a caller that must not wait (the loader's thread): `None` while a write edits in place (or when the session
    /// failed), and the revision is then not pinned.
    fn try_current(&self) -> Option<Arc<Revision>> {
        // (the clone is made under the lock, which is what pins the revision)
        let p = self.published();
        if p.building {
            return None;
        }
        p.revision.clone()
    }

    /// The revision readers answer from. Waits while a write edits in place; `None` when the session failed meanwhile.
    fn current(&self) -> Option<Arc<Revision>> {
        let mut p = self.published();
        while p.building {
            p = self.changed.wait(p).unwrap_or_else(PoisonError::into_inner);
        }
        p.revision.clone()
    }

    /// The writer's start of a request (it holds `writer`): takes over what readers built into the revision and, when the request
    /// is a write and no reader holds the revision, takes it out, so that the session is the only holder of its snapshot, structure
    /// and index and the in-place path applies; readers that arrive until `publish` wait. When something else still holds them (an
    /// older revision a slow reader keeps), the revision is put back at once (publishing is a count) and the writer builds beside it.
    /// Answers whether it took the revision out. `None` when the session failed.
    fn begin(
        &self,
        writer: &mut EngineSession,
        write: bool,
        in_place_from: usize,
        budget: RevisionBudget,
    ) -> Option<bool> {
        let revision = {
            let p = self.published();
            if p.failed {
                return None;
            }
            p.revision.clone()
        };
        let Some(revision) = revision else {
            return Some(false);
        };
        // Outside the lock: it may walk a cache.
        writer.absorb_revision(&revision.session);
        // A capped session (#590) keeps the old revision to put back, so the in-place path would only copy.
        // Kept revisions share the snapshot, so the in-place path would only copy (and the taken revision would not be kept).
        if !write
            || writer.max_bytes().is_some()
            || writer.in_place_nodes() < in_place_from
            || budget.count > 0
        {
            return Some(false);
        }
        let bytes = revision.bytes;
        {
            let mut p = self.published();
            // Ours and the pointer's: no reader holds it.
            let ours = p
                .revision
                .as_ref()
                .is_some_and(|r| Arc::ptr_eq(r, &revision));
            if !ours || Arc::strong_count(&revision) != 2 {
                return Some(false);
            }
            p.revision = None;
            p.building = true;
            p.taken += 1;
        }
        // Its holds on the session's structures go now, outside the lock.
        drop(revision);
        if writer.is_unshared() {
            return Some(true);
        }
        // Held by an older revision after all: back at once, shallow, and not in place.
        self.publish(writer, bytes, budget);
        self.published().taken -= 1;
        Some(false)
    }

    /// Publishes the writer's state as the next revision, replacing the published one (or the empty place `begin` left), and
    /// wakes the readers that wait for it. `bytes` is the writer's weight. Answers the weight of a copy of the view the replaced
    /// revision still holds (readers keep it alive) when the writer has copied since: memory beside the writer's own.
    ///
    /// With a `budget` (ADR 0054, S0) the replaced revision is kept for reads that name it, every kept revision is weighed beside
    /// the new one (what it does not share), and while the count or the weights are over the budget the oldest unpinned one is
    /// evicted. What is kept weighs in the answer; the evicted ones are named in it.
    fn publish(&self, writer: &EngineSession, bytes: usize, budget: RevisionBudget) -> Outcome {
        let session = writer.read_revision();
        let revision = Arc::new(Revision {
            cache_bytes: session.cache_bytes(),
            key: writer.publish_key(),
            session,
            bytes,
            memo: Default::default(),
        });
        let (old, kept) = {
            let mut p = self.published();
            p.published += 1;
            p.building = false;
            let old = p.revision.replace(Arc::clone(&revision));
            self.changed.notify_all();
            // The replaced revision is kept when it differs from the new one (a publish that only built caches has the same key).
            // Not the empty revision a session starts with (it holds no snapshot).
            // With no budget the reader's own `Arc` is all that keeps a replaced revision alive: nothing is kept or counted.
            let keep = budget.count > 0
                && old.as_ref().is_some_and(|o| {
                    o.key != revision.key && o.key.5 != 0 && !writer.holds_key(&o.key)
                });
            if let Some(o) = old.as_ref().filter(|_| keep) {
                p.held.push_front(Held {
                    revision: Arc::clone(o),
                    weight: Default::default(),
                });
            }
            (old, keep)
        };
        let beside = old
            .as_ref()
            .filter(|o| !kept && Arc::strong_count(o) > 1)
            .map_or(0, |o| o.session.copy_bytes_beside(writer));
        // A kept revision is not released here: it goes with its eviction.
        if kept {
            drop(old);
        } else {
            release(old);
        }
        let (held_bytes, reported) = self.keep_within(&revision, budget);
        Outcome {
            bytes: beside.saturating_add(usize::try_from(held_bytes).unwrap_or(usize::MAX)),
            reported,
        }
    }

    /// Weighs the kept revisions beside `published` and evicts the oldest unpinned ones while the budget is exceeded. Answers the
    /// weight of what is kept (in `u64`) and what the answer of the write says of it. With no budget nothing is kept and nothing
    /// is said.
    fn keep_within(&self, published: &Arc<Revision>, budget: RevisionBudget) -> (u64, Reported) {
        if budget.count == 0 {
            return (0, Reported::default());
        }
        // Weighed outside the lock (a walk over the unshared chunks). The list may change meanwhile (a pin that ends evicts), so the
        // weights are matched to their revisions by address.
        let kept: Vec<Arc<Revision>> = self
            .published()
            .held
            .iter()
            .map(|h| Arc::clone(&h.revision))
            .collect();
        let weights: Vec<crate::memory::RevisionWeight> =
            kept.iter().map(|r| r.weight_beside(published)).collect();
        let mut p = self.published();
        for (r, w) in kept.iter().zip(&weights) {
            if let Some(h) = p.held.iter_mut().find(|h| Arc::ptr_eq(&h.revision, r)) {
                h.weight = *w;
            }
        }
        // Our clones must not count as readers when the oldest unpinned one is chosen.
        drop(kept);
        let (total, mut evicted, over) = self.evict_over(p, budget);
        let mut p = self.published();
        let mut said = std::mem::take(&mut p.unreported);
        said.append(&mut evicted);
        (
            total,
            Reported {
                evicted: said,
                over,
            },
        )
    }

    /// Evicts, oldest first, the revisions no reader holds while the count or the weight is over the budget. Answers the weight kept,
    /// the numbers evicted, and `Some((revisions, bytes))` when it is still over (what is left is pinned).
    fn evict_over<'a>(
        &'a self,
        mut p: MutexGuard<'a, Published>,
        budget: RevisionBudget,
    ) -> (u64, Vec<u64>, Option<(usize, u64)>) {
        let mut evicted = Vec::new();
        loop {
            let total: u64 = p.held.iter().map(|h| h.weight.total()).sum();
            // The held revisions (ADR 0057) are never evicted: they take their share of the one budget first.
            let (holds, hold_bytes) = p.hold_load;
            let over = p.held.len() + holds > budget.count
                || total.saturating_add(hold_bytes) > budget.bytes as u64;
            if !over {
                return (total, evicted, None);
            }
            // The oldest first; one a reader holds (its count is above the list's own) is pinned and stays.
            let at = p
                .held
                .iter()
                .rposition(|h| Arc::strong_count(&h.revision) == 1);
            match at {
                Some(at) => {
                    let gone = p.held.remove(at).expect("found");
                    evicted.push(gone.revision.key.0);
                    // Dropped after the lock: freeing a large revision is not for readers to wait for.
                    drop(p);
                    release(Some(gone.revision));
                    p = self.published();
                }
                // Only holds (and readers' pins) are left, and they stay: a hold is promised to its host and never evicted (ADR 0057, D1),
                // so over the budget the new `hold` is refused and the write says what is held.
                None => {
                    return (
                        total,
                        evicted,
                        Some((p.held.len() + holds, total.saturating_add(hold_bytes))),
                    )
                }
            }
        }
    }

    /// A pin ended: with a budget, the revision it held goes when it is over the budget and nobody else holds it. The write that
    /// follows reports it.
    fn trim(&self, budget: RevisionBudget) {
        let p = self.published();
        let (_, evicted, _) = self.evict_over(p, budget);
        if !evicted.is_empty() {
            self.published().unreported.extend(evicted);
        }
    }

    /// Provisional (ADR 0054, S0): the revision a read that names `pin` is for. `Found(revision)`: the published one or a kept one
    /// (the caller's clone pins it); `Gone(published key)`: none that fits is held; `Unavailable`: no revision is published (a write
    /// is editing the session in place, or it failed). The newest match wins.
    fn pinned(&self, pin: &Pin) -> Pinned {
        let p = self.published();
        let Some(current) = p.revision.as_ref() else {
            return Pinned::Unavailable;
        };
        if pin.matches(&current.key) {
            return Pinned::Found(Arc::clone(current));
        }
        match p.held.iter().find(|h| pin.matches(&h.revision.key)) {
            Some(h) => Pinned::Found(Arc::clone(&h.revision)),
            None => Pinned::Gone(current.key),
        }
    }

    /// ADR 0057: the holds as the book counts them, when a read (not a write) found some of them expired: recounted against the
    /// published revision, so that a budget is not charged for a hold that no longer exists until the next write.
    fn refresh_hold_load(&self, via: &EngineSession) {
        let mut p = self.published();
        if p.hold_load.0 == via.hold_count() {
            return;
        }
        let load = p
            .revision
            .as_ref()
            .map_or_else(|| via.hold_load(), |r| r.session.hold_load());
        p.hold_load = load;
    }

    /// ADR 0057: the budget a `hold` is checked against: the store's, and what is kept for reads that name a revision.
    fn hold_limits(&self, budget: RevisionBudget) -> crate::engine_session::HoldLimits {
        let p = self.published();
        crate::engine_session::HoldLimits {
            count: budget.count as u64,
            bytes: budget.bytes as u64,
            kept_count: p.held.len(),
            kept_bytes: p.held.iter().map(|h| h.weight.total()).sum(),
        }
    }

    /// The weight of the kept revisions as of the last publish.
    fn kept_bytes(&self) -> usize {
        let total: u64 = self.published().held.iter().map(|h| h.weight.total()).sum();
        usize::try_from(total).unwrap_or(usize::MAX)
    }

    /// A write that panicked or found its lock poisoned: readers get no revision (the session is answered as failed), and no
    /// later write publishes one.
    fn fail(&self) {
        let mut p = self.published();
        p.building = false;
        p.failed = true;
        p.revision = None;
        self.changed.notify_all();
    }

    /// Whether the published revision is the one made from a session with this key (a write that changed nothing needs no new one).
    fn is_current(&self, key: &Key) -> bool {
        self.published()
            .revision
            .as_ref()
            .is_some_and(|r| r.key == *key)
    }
}

/// One session and what the store knows about it.
struct Kept {
    session: Arc<Session>,
    /// The weight after its last request.
    bytes: usize,
    /// The request number of its last use (larger is more recent).
    used: u64,
    /// Requests that have taken the session and not given it back yet; a session with any is never dropped.
    active: usize,
    /// Counts the exclusive requests that stored a weight: a shared read stores its own weight only if no exclusive request
    /// stored one since the read was admitted (its weight would then be older than the stored one).
    generation: u64,
}

#[derive(Default)]
struct Book {
    open: BTreeMap<u64, Kept>,
    next: u64,
    clock: u64,
    evicted: u64,
}

impl Book {
    fn bytes(&self) -> usize {
        self.open.values().map(|k| k.bytes).sum()
    }
}

/// Why a request found no session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Missing {
    /// Never opened, closed, dropped for the limit, or closed because a request on it panicked (`with_session` removes
    /// such a session at once and passes the panic on to its caller).
    Unknown,
    /// The session's lock was found poisoned (a panic outside `with_session` while it was held); the session was
    /// dropped, since its state may be half changed.
    Failed,
}

impl Missing {
    /// `answer` for the request that found no session: one that names a held revision (ADR 0057) is answered `gone` (`restarted`).
    pub fn answer_for(self, request: &str) -> String {
        crate::holds::gone_with_session(request).unwrap_or_else(|| self.answer())
    }

    /// The answer a host gives for it (the same text as the WASM adapter's and `SessionStore`'s for an unknown session).
    pub fn answer(self) -> String {
        match self {
            Missing::Unknown => json!({"ok": false, "error": "Unknown session"}).to_string(),
            Missing::Failed => {
                json!({"ok": false, "error": "The session failed and was closed"}).to_string()
            }
        }
    }
}

/// The open sessions of a process, shared between threads (`Sync`). Handles start at 1 and are not reused.
pub struct SharedSessionStore {
    book: Mutex<Book>,
    /// The most bytes the sessions may weigh together; `None` for no limit.
    limit: Option<usize>,
    /// Reads (`EngineSession::is_shared_read`) that could not be answered with the session held shared and took the exclusive way
    /// (#408; counted for tests and measurements).
    exclusive_reads: std::sync::atomic::AtomicU64,
    /// `IN_PLACE_FROM_NODES`, as a field so that a test can lower it.
    in_place_from: AtomicUsize,
    /// Provisional (ADR 0054, S0): how many replaced revisions each session keeps, and their weight (`RevisionBudget`).
    kept_count: AtomicUsize,
    kept_bytes: AtomicUsize,
}

impl Default for SharedSessionStore {
    fn default() -> Self {
        Self::with_limit(None)
    }
}

impl SharedSessionStore {
    /// Provisional (ADR 0041, tests and measurements): the source size from which a write may take the published revision out
    /// (`IN_PLACE_FROM_NODES` by default).
    #[doc(hidden)]
    pub fn set_in_place_from(&self, nodes: usize) {
        self.in_place_from.store(nodes, Ordering::Relaxed);
    }

    /// A store with a limit in bytes over all its sessions (`None`: no limit).
    pub fn with_limit(limit: Option<usize>) -> Self {
        SharedSessionStore {
            book: Mutex::default(),
            limit,
            exclusive_reads: Default::default(),
            in_place_from: AtomicUsize::new(IN_PLACE_FROM_NODES),
            kept_count: AtomicUsize::new(0),
            kept_bytes: AtomicUsize::new(usize::MAX),
        }
    }

    /// Provisional (ADR 0054, S0, #788 step 1): pins the published revision of session `id` for the read `request`, to be answered
    /// later by `run_at`, on the caller's thread and without waiting: an `Arc` clone made under the session's lock. A write that
    /// follows does not wait for the read, and the read answers from this revision whatever is published meanwhile. The engine
    /// decides what is a read that may be pinned (`EngineSession::is_shared_read`, the one rule; a host's own idea of a read does
    /// not matter). `None`: not such a read, no such session, or a write is editing the session in place (the request is then to be
    /// run with `run`, after that write).
    pub fn pin_read(&self, id: u64, request: &str) -> Option<PinnedRead> {
        if !EngineSession::is_shared_read(request) {
            return None;
        }
        let session = Arc::clone(&self.book().open.get(&id)?.session);
        let budget = self.revision_budget();
        // A read that names a revision (`expectedRevision`, a rows cursor, `expectedContentRevision`) is pinned to the kept revision it
        // names, as `run_pinned` answers it; when none is held (or none is published) it is not pinned, and `run` refuses it by number.
        let named = if budget.count > 0 {
            Pin::of(request)
        } else {
            None
        };
        let revision = match named {
            Some(pin) => match session.pinned(&pin) {
                Pinned::Found(revision) => revision,
                Pinned::Gone(_) | Pinned::Unavailable => return None,
            },
            None => session.try_current()?,
        };
        // A read that names a hold takes the held revision now, so that a release that follows does not take it from the read. A key
        // that is gone is not pinned: `run` answers `gone` (it is refused before it is queued).
        let held = if request.contains("\"hold\"") {
            let v: serde_json::Value = serde_json::from_str(request).ok()?;
            let held = revision.session.pin_hold(&v);
            // The read may have ended holds that were past their time: the book counts the ones that are left.
            session.refresh_hold_load(&revision.session);
            held.ok()?
        } else {
            None
        };
        Some(PinnedRead {
            session,
            revision: Some(revision),
            budget,
            held,
        })
    }

    /// Provisional (ADR 0057; tests): how many holds the book counts for a session, and their bytes, as of the last write or read.
    #[doc(hidden)]
    pub fn hold_load_counted(&self, id: u64) -> Option<(usize, u64)> {
        let session = Arc::clone(&self.book().open.get(&id)?.session);
        let load = session.published().hold_load;
        Some(load)
    }

    /// Provisional (ADR 0054, S0): answers `request` (the read that was pinned) from the revision `pinned` holds, as the same read
    /// issued serially at that revision, from that `Arc` and nothing else: it never runs against the session again. A read that
    /// needs a structure only the writer can build gets it built by the writer when the session still stands at the pinned revision
    /// (the structure is then made for a revision with the same key, which answers the same), and is refused as `superseded`, with
    /// the revision number, when it does not.
    pub fn run_at(&self, id: u64, pinned: &PinnedRead, request: &str) -> String {
        let revision = pinned.revision_arc();
        let n = revision.key.0;
        let superseded = || {
            json!({"ok": false, "error": "superseded", "revision": n,
                "message": format!("Revision {n} was superseded before this read could build what it needs; ask again")})
            .to_string()
        };
        if !EngineSession::is_shared_read(request) {
            return superseded();
        }
        if let Some(held) = &pinned.held {
            let answer = serde_json::from_str::<serde_json::Value>(request)
                .ok()
                .and_then(|v| held.run_held(&v));
            return answer.unwrap_or_else(superseded);
        }
        let read = &revision.session;
        let mut answer = read.run_shared(request);
        if answer.is_none() && read.prepare_read_shared(request) {
            answer = read.run_shared(request);
        }
        if let Some(answer) = answer {
            return answer;
        }
        // What only the writer can do (a structure to build, a refusal such as an open build) is done by the writer, under its lock
        // and only while the session still stands at this revision (the same key, compared under that lock: nothing publishes
        // between the comparison and the answer). Otherwise the read is refused with the number.
        let key = revision.key;
        match self.exclusive(id, false, |writer| {
            (writer.publish_key() == key).then(|| writer.run(request))
        }) {
            Ok((Some(answer), _)) => answer,
            _ => superseded(),
        }
    }

    /// Provisional (ADR 0054, S0): sets how many replaced revisions each session keeps for reads that name them, and the most they
    /// may weigh together beside the published one. The default keeps none. Applies from the next publish; a lower budget evicts
    /// then.
    pub fn set_revision_budget(&self, budget: RevisionBudget) {
        self.kept_count.store(budget.count, Ordering::Relaxed);
        self.kept_bytes.store(budget.bytes, Ordering::Relaxed);
    }

    fn revision_budget(&self) -> RevisionBudget {
        RevisionBudget {
            count: self.kept_count.load(Ordering::Relaxed),
            bytes: self.kept_bytes.load(Ordering::Relaxed),
        }
    }

    /// Provisional (ADR 0054, S0): the kept revisions of session `id`, the newest first: the revision number, the content revision
    /// and what each holds that the published revision does not, by part (`{chunks, tails, flat, dense, other, total}`). `None` for
    /// an unknown session.
    pub fn kept_revisions(
        &self,
        id: u64,
    ) -> Option<Vec<(u64, u64, crate::memory::RevisionWeight)>> {
        let session = Arc::clone(&self.book().open.get(&id)?.session);
        let p = session.published();
        Some(
            p.held
                .iter()
                .map(|h| (h.revision.key.0, h.revision.key.2, h.weight))
                .collect(),
        )
    }

    // The book is changed only in short steps that leave it consistent, so a panic elsewhere never leaves it half written:
    // a poisoned lock is taken over.
    fn book(&self) -> MutexGuard<'_, Book> {
        self.book.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Opens an empty session and answers its handle (`Writes::Copy`: readers never wait).
    pub fn open(&self) -> u64 {
        self.open_with(Writes::Copy)
    }

    /// Provisional (ADR 0041, decision 5, addendum): opens an empty session that writes as `writes` says. With `Writes::InPlace` a
    /// write takes the published revision out when nobody else holds it, edits it in place and publishes it again; a reader that
    /// arrives meanwhile waits for the write, and one that holds the revision makes the write copy. Only for sessions that nobody
    /// reads while they are written. The answers do not depend on it.
    pub fn open_with(&self, writes: Writes) -> u64 {
        self.open_with_cap(writes, None)
    }

    /// Provisional (#590): `open_with`, with a byte cap for the session in the portable model of `crate::cap` (`None`: none). A
    /// growing request that would take the session over it is refused with `tooLarge` and changes nothing. A capped session
    /// does not take the in-place path (the answers are the same).
    pub fn open_with_cap(&self, writes: Writes, max_bytes: Option<u64>) -> u64 {
        let mut book = self.book();
        book.clock += 1;
        book.next += 1;
        let (id, used) = (book.next, book.clock);
        book.open.insert(
            id,
            Kept {
                session: Arc::new(Session::with_cap(writes, max_bytes)),
                bytes: 0,
                used,
                active: 0,
                generation: 0,
            },
        );
        id
    }

    /// Closes a session; answers whether it was open. A request running on it finishes, and its answer is still given;
    /// later ones are answered as unknown.
    pub fn close(&self, id: u64) -> bool {
        self.book().open.remove(&id).is_some()
    }

    /// The handles of the open sessions, in ascending order.
    pub fn ids(&self) -> Vec<u64> {
        self.book().open.keys().copied().collect()
    }

    /// The sessions' weight together, as last measured.
    pub fn bytes(&self) -> usize {
        self.book().bytes()
    }

    /// Provisional (ADR 0041, tests and measurements): how many revisions session `id` published, and how many writes took the
    /// published revision out because no reader held it (the in-place path); `None` for an unknown session.
    #[doc(hidden)]
    pub fn publish_stats(&self, id: u64) -> Option<(u64, u64)> {
        let session = Arc::clone(&self.book().open.get(&id)?.session);
        let p = session.published();
        Some((p.published, p.taken))
    }

    /// Provisional (ADR 0041, measurements): the time of one publish of session `id` as built (a count on the shared snapshot) and
    /// of the deep copy of the snapshot, content and pending flag the first version of the pointer made per write; `None` for an
    /// unknown session.
    #[doc(hidden)]
    pub fn publish_cost(&self, id: u64) -> Option<(std::time::Duration, std::time::Duration)> {
        let session = Arc::clone(&self.book().open.get(&id)?.session);
        let writer = session
            .writer
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let t = std::time::Instant::now();
        let revision = writer.read_revision();
        let shared = t.elapsed();
        drop(revision);
        let t = std::time::Instant::now();
        let deep = writer.deep_copy_for_measurement();
        let copied = t.elapsed();
        drop(deep);
        Some((shared, copied))
    }

    /// How many reads took the exclusive way so far (#408).
    pub fn exclusive_reads(&self) -> u64 {
        self.exclusive_reads
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    /// How many sessions were dropped for the limit so far.
    pub fn evicted(&self) -> u64 {
        self.book().evicted
    }

    /// `{"ok": true, "sessions": [ids], "bytes": n, "evicted": n}`, as `SessionStore` answers `{"sessions": "list"}`.
    pub fn list(&self) -> String {
        let book = self.book();
        let ids: Vec<u64> = book.open.keys().copied().collect();
        json!({"ok": true, "sessions": ids, "bytes": book.bytes(), "evicted": book.evicted})
            .to_string()
    }

    /// Runs `work` on session `id` under the session's own lock, weighs the session afterwards and drops idle sessions
    /// beyond the limit. Answers what `work` answered and how many sessions were dropped, or why there was no session.
    /// Blocks while another request holds the same session.
    pub fn with_session<R>(
        &self,
        id: u64,
        work: impl FnOnce(&mut EngineSession) -> R,
    ) -> Result<(R, usize), Missing> {
        self.exclusive(id, true, work)
    }

    /// `exclusive_with`, without the evicted revisions.
    fn exclusive<R>(
        &self,
        id: u64,
        write: bool,
        work: impl FnOnce(&mut EngineSession) -> R,
    ) -> Result<(R, usize), Missing> {
        self.exclusive_with(id, write, work)
            .map(|(answer, dropped, _)| (answer, dropped))
    }

    /// `with_session`, with what the request is: `write` says it may change the session (the writer then takes the published
    /// revision out when no reader holds it, so that the in-place path applies). A new revision is published when the session
    /// changed or the request built something into its caches; a request that left both as they were (a refusal that did not take the
    /// revision out, `columns`, `export`, a read) publishes nothing: the pointer stays what it was.
    fn exclusive_with<R>(
        &self,
        id: u64,
        write: bool,
        work: impl FnOnce(&mut EngineSession) -> R,
    ) -> Result<(R, usize, Reported), Missing> {
        let budget = self.revision_budget();
        let session = {
            let mut book = self.book();
            book.clock += 1;
            let clock = book.clock;
            let kept = book.open.get_mut(&id).ok_or(Missing::Unknown)?;
            kept.active += 1;
            kept.used = clock;
            Arc::clone(&kept.session)
        };
        // The writer's lock: one write at a time. A panic anywhere in the request (its work, the weighing, the publishing) is caught
        // here and ends the session, so that it leaves the book at once (it is not listed, its weight no longer counts, and it
        // cannot block eviction as an "active" session) and is then passed on to the caller. Readers are not held by it: they
        // answer from the published revision (ADR 0041, step a), or find the session failed.
        let outcome = match session.writer.lock() {
            Ok(mut guard) => {
                let guard = &mut *guard;
                match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let before = guard.publish_key();
                    // The session's own choice first; the store's size threshold (tests, measurements) is the default's.
                    let from = if session.in_place {
                        0
                    } else {
                        self.in_place_from.load(Ordering::Relaxed)
                    };
                    let took = session.begin(guard, write, from, budget)?;
                    let built = guard.cache_total_bytes();
                    // ADR 0057: a hold is checked against the one budget of kept and held revisions.
                    guard.set_hold_limits(session.hold_limits(budget));
                    let answer = work(guard);
                    session.published().hold_load = guard.hold_load();
                    let mut bytes = guard.heap_estimate();
                    let unchanged = !took
                        && guard.publish_key() == before
                        && guard.cache_total_bytes() == built
                        && session.is_current(&before);
                    let mut reported = Reported::default();
                    if !unchanged {
                        let outcome = session.publish(guard, bytes, budget);
                        bytes += outcome.bytes;
                        reported = outcome.reported;
                    }
                    Some((answer, bytes, reported))
                })) {
                    Ok(Some(done)) => Ok(done),
                    // The session failed while this request waited for the writer's lock: nothing is run or published.
                    Ok(None) => Err(None),
                    Err(payload) => {
                        session.fail();
                        Err(Some(payload))
                    }
                }
            }
            // Poisoned by a panic that escaped elsewhere while the lock was held: the state may be half changed.
            Err(_) => {
                session.fail();
                Err(None)
            }
        };
        let mut book = self.book();
        book.clock += 1;
        let clock = book.clock;
        match outcome {
            Err(payload) => {
                // Only this handle's entry, and only if it is still the same session (handles are never reused).
                if book
                    .open
                    .get(&id)
                    .is_some_and(|k| Arc::ptr_eq(&k.session, &session))
                {
                    book.open.remove(&id);
                }
                drop(book);
                if let Some(payload) = payload {
                    std::panic::resume_unwind(payload);
                }
                Err(Missing::Failed)
            }
            Ok((answer, bytes, reported)) => {
                if let Some(kept) = book.open.get_mut(&id) {
                    kept.active -= 1;
                    kept.bytes = bytes;
                    kept.generation += 1;
                    kept.used = clock;
                }
                let dropped = self.keep_within_limit(&mut book, id);
                Ok((answer, dropped, reported))
            }
        }
    }

    /// Provisional (#353): runs `work` on session `id` held shared: any number of these run at once, and none runs while a
    /// `with_session` request holds the session (it waits for it, and the writer waits for the readers). `work` sees the session
    /// as one revision: nothing changes it while it runs. The session is weighed again afterwards (a read may have made the
    /// kept `ViewData`, which is part of its weight) and idle sessions beyond the limit are dropped if it grew. Blocks only
    /// while a request holds the session exclusively.
    pub fn with_session_shared<R>(
        &self,
        id: u64,
        work: impl FnOnce(&EngineSession) -> R,
    ) -> Result<R, Missing> {
        let (session, generation) = {
            let mut book = self.book();
            book.clock += 1;
            let clock = book.clock;
            let kept = book.open.get_mut(&id).ok_or(Missing::Unknown)?;
            kept.active += 1;
            kept.used = clock;
            (Arc::clone(&kept.session), kept.generation)
        };
        let outcome = match session.current() {
            Some(revision) => std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                (
                    work(&revision.session),
                    revision.weight() + session.kept_bytes(),
                )
            }))
            .map_err(Some),
            None => Err(None),
        };
        let mut book = self.book();
        match outcome {
            Ok((answer, bytes)) => {
                let mut grew = false;
                if let Some(kept) = book.open.get_mut(&id) {
                    kept.active -= 1;
                    // Only when the session still is the one that was read and no exclusive request stored a (newer) weight
                    // since this read was admitted.
                    if Arc::ptr_eq(&kept.session, &session) && kept.generation == generation {
                        grew = bytes > kept.bytes;
                        kept.bytes = bytes;
                    }
                }
                if grew {
                    self.keep_within_limit(&mut book, id);
                }
                Ok(answer)
            }
            Err(payload) => {
                if book
                    .open
                    .get(&id)
                    .is_some_and(|k| Arc::ptr_eq(&k.session, &session))
                {
                    book.open.remove(&id);
                }
                drop(book);
                if let Some(payload) = payload {
                    std::panic::resume_unwind(payload);
                }
                Err(Missing::Failed)
            }
        }
    }

    /// Runs one request given as JSON text on session `id` (`EngineSession::run`) and answers as JSON text. When the
    /// request made other sessions go for the limit, the answer says how many (`evictedSessions`), as `SessionStore`'s.
    ///
    /// A read (`EngineSession::is_shared_read`) first tries `EngineSession::run_shared` with the session held shared, so that
    /// reads run at the same time; the one that finds the query store without a structure it needs (the first after a change)
    /// takes the exclusive way and builds it. The answers are those of the exclusive way, byte for byte.
    pub fn run(&self, id: u64, request: &str) -> String {
        if EngineSession::is_shared_read(request) {
            if let Some(answer) = self.run_pinned(id, request) {
                return answer;
            }
            match self.with_session_shared(id, |session| session.run_shared(request)) {
                Ok(Some(answer)) => return answer,
                Ok(None) => {
                    // #491: a cache that holds nothing yet is built with the session held shared (off to the side, set once,
                    // `prepare_read_shared`), so that no write lock is asked for: a writer waits for every running read and
                    // keeps the new ones out while it waits, which made small reads wait for a slow one.
                    let built = match self
                        .with_session_shared(id, |session| session.prepare_read_shared(request))
                    {
                        Ok(built) => built,
                        Err(missing) => return missing.answer_for(request),
                    };
                    // #408: what is still missing (a cache that holds part of it, or is stale) is built under the write lock,
                    // which is held for those builds only; the read itself (and the serialization of its answer) then runs with
                    // the session held shared, so that other reads go on beside it.
                    let again = if built {
                        self.with_session_shared(id, |session| session.run_shared(request))
                    } else {
                        Ok(None)
                    };
                    match again {
                        Ok(Some(answer)) => return answer,
                        Err(missing) => return missing.answer_for(request),
                        Ok(None) => {}
                    }
                    if let Err(missing) =
                        self.exclusive(id, false, |session| session.prepare_read(request))
                    {
                        return missing.answer_for(request);
                    }
                    match self.with_session_shared(id, |session| session.run_shared(request)) {
                        Ok(Some(answer)) => return answer,
                        Ok(None) => {
                            self.exclusive_reads
                                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        }
                        Err(missing) => return missing.answer_for(request),
                    }
                }
                Err(missing) => return missing.answer_for(request),
            }
        }
        // Only a request that can take the in-place path takes the published revision out (and so keeps readers waiting for it);
        // any other write builds beside the revision and publishes at its end. `batch` is not in the list: its list is per operation, so
        // every `batch write` (about a microsecond, nothing but the open batch changes) would take the revision out and keep readers
        // waiting, and a `commit` that fails re-opens the batch after `change` may have taken the revision (the session is whole, but
        // only because `change` restores it; that is not worth a wait per write). A commit builds beside the revision and publishes once.
        // `peek_op_early`, not `peek_field`: this is a hint, and `peek_field` reads a request's whole graph to the end (#551).
        let write = matches!(
            crate::protocol::peek_op_early(request).as_deref(),
            Some("patch" | "change" | "queryWrite")
        );
        match self.exclusive_with(id, write, |session| session.run(request)) {
            Ok((answer, dropped, reported)) => {
                let answer = match dropped {
                    0 => answer,
                    n => with_field(answer, "evictedSessions", n),
                };
                let answer = with_revisions(answer, &reported);
                // `memory` says how many replaced revisions the session still holds (kept for reads, or pinned), and their weight.
                if crate::protocol::peek_op_early(request).as_deref() == Some("memory") {
                    // #1081 (provisional): the write mode the parts describe. A `copy` session builds beside the published revision
                    // and holds the form that path leaves (the whole graph as chunks, the content's id tables, no patch cache), so
                    // its parts differ from those of a session that edits in place (`layout-command`, or `inPlace` here).
                    let answer = match self.book().open.get(&id).map(|k| k.session.in_place) {
                        Some(in_place) => with_raw(
                            answer,
                            "writes",
                            if in_place { "\"inPlace\"" } else { "\"copy\"" },
                        ),
                        None => answer,
                    };
                    if let Some(held) = self.kept_revisions(id).filter(|h| !h.is_empty()) {
                        let bytes: u64 = held.iter().map(|h| h.2.total()).sum();
                        let answer = with_field(answer, "revisionsHeld", held.len());
                        return with_raw(answer, "revisionsHeldBytes", &bytes.to_string());
                    }
                    return answer;
                }
                answer
            }
            Err(missing) => missing.answer_for(request),
        }
    }

    /// Provisional (ADR 0054, S0): a read that names a revision other than the published one (`expectedRevision`, a rows cursor,
    /// `expectedContentRevision`) is answered from that revision while the session keeps it, as the same read issued serially at that
    /// revision answers, whatever writes follow: no lock of the writer is taken and nothing waits for the read. A revision that is not
    /// kept (evicted, or never held) is refused with its number; it is never answered from a newer one. `None`: the published revision
    /// is the one named (or none is named, or no revision is kept at all), and the read goes the usual way.
    fn run_pinned(&self, id: u64, request: &str) -> Option<String> {
        if self.revision_budget().count == 0 {
            return None;
        }
        let pin = Pin::of(request)?;
        let session = Arc::clone(&self.book().open.get(&id)?.session);
        let refuse = |n: u64, why: String| {
            json!({"ok": false, "error": "stale", "revision": n, "message": why}).to_string()
        };
        match session.pinned(&pin) {
            Pinned::Found(revision) => {
                let read = &revision.session;
                let mut answer = read.run_shared(request);
                if answer.is_none() && read.prepare_read_shared(request) {
                    answer = read.run_shared(request);
                }
                match answer {
                    Some(answer) => Some(answer),
                    // The published revision with a cold structure: the usual way builds it (and checks the pin itself).
                    None if session.is_current(&revision.key) => None,
                    None => Some(refuse(
                        revision.key.0,
                        format!("Revision {} is held, but this read cannot be answered from it", revision.key.0),
                    )),
                }
            }
            // The structure's revision is named and none that fits is kept: the refusal says which. When only the content
            // revision or the sequence do not fit, the session's own refusal names the number it expected.
            Pinned::Gone(current) => pin.revision.filter(|n| *n != current.0).map(|n| {
                json!({"ok": false, "error": "stale", "revision": n, "publishedRevision": current.0,
                    "message": format!("Stale edit revision: revision {n} is not held (evicted, or never held); the session is at {}", current.0)})
                .to_string()
            }),
            // No revision is published (a write edits the session in place): the read neither waits nor is answered from what the
            // write publishes.
            Pinned::Unavailable => {
                let n = pin.revision.or(pin.content).unwrap_or(0);
                Some(refuse(
                    n,
                    format!("Revision {n} is not available: a write is editing the session in place"),
                ))
            }
        }
    }

    /// Provisional (ADR 0046, stage 1): `run` with bytes beside the request and beside the answer (`EngineSession::run_framed`):
    /// `load` with `bytes: true` takes a snapshot file, `export` with `format: "binary"` answers one. Always the exclusive way.
    pub fn run_framed(&self, id: u64, request: &str, bytes: &[u8]) -> (String, Option<Vec<u8>>) {
        match self.exclusive_with(id, !bytes.is_empty(), |session| {
            session.run_framed(request, bytes)
        }) {
            Ok(((answer, out), dropped, reported)) => {
                let answer = match dropped {
                    0 => answer,
                    n => with_field(answer, "evictedSessions", n),
                };
                (with_revisions(answer, &reported), out)
            }
            Err(missing) => (missing.answer(), None),
        }
    }

    /// Provisional (#911): `EngineSession::export_stream` on session `id`: the answer of `export` with `format: "binary"` and the
    /// writer that gives the file in chunks (none when the request was refused). The writer owns its snapshot.
    pub fn export_stream(
        &self,
        id: u64,
        request: &str,
    ) -> (String, Option<crate::engine_session::RecordWriter>) {
        match self.exclusive_with(id, false, |session| session.export_stream(request)) {
            Ok(((answer, writer), dropped, reported)) => {
                let answer = match dropped {
                    0 => answer,
                    n => with_field(answer, "evictedSessions", n),
                };
                (with_revisions(answer, &reported), writer)
            }
            Err(missing) => (missing.answer(), None),
        }
    }

    /// Provisional (#911): `EngineSession::record_loader` for session `id`, which knows the session's byte cap as it is now;
    /// `None` for a session that is not open.
    pub fn record_loader(
        &self,
        id: u64,
        request: &str,
    ) -> Option<crate::engine_session::RecordLoader> {
        self.exclusive_with(id, false, |session| session.record_loader(request))
            .ok()
            .map(|(loader, _, _)| loader)
    }

    /// Provisional (#911): `EngineSession::run_loaded` on session `id`: the `load` of a snapshot that a `RecordLoader` read.
    pub fn run_loaded(
        &self,
        id: u64,
        request: &str,
        decoded: arqlet_model::binary::Decoded,
    ) -> String {
        match self.exclusive_with(id, true, |session| session.run_loaded(request, decoded)) {
            Ok((answer, dropped, reported)) => {
                let answer = match dropped {
                    0 => answer,
                    n => with_field(answer, "evictedSessions", n),
                };
                with_revisions(answer, &reported)
            }
            Err(missing) => missing.answer(),
        }
    }

    /// Drops the least recently used idle sessions other than `current` while the store weighs more than its limit;
    /// answers how many were dropped.
    fn keep_within_limit(&self, book: &mut Book, current: u64) -> usize {
        let Some(limit) = self.limit else { return 0 };
        let mut dropped = 0;
        while book.bytes() > limit {
            let oldest = book
                .open
                .iter()
                // Only idle sessions that hold something: a running one is never dropped (ADR 0024, item 2), and dropping
                // an empty one (just opened, its import still to come) frees nothing.
                .filter(|(id, k)| **id != current && k.active == 0 && k.bytes > 0)
                .min_by_key(|(id, k)| (k.used, **id))
                .map(|(id, _)| *id);
            match oldest {
                Some(id) => {
                    book.open.remove(&id);
                    book.evicted += 1;
                    dropped += 1;
                }
                // Only running, empty or the current session are left: they stay (the limit is soft while they run).
                None => break,
            }
        }
        dropped
    }
}

/// Adds `"name": value` to a JSON object given as text (the answer is otherwise passed through byte for byte).
fn with_field(mut answer: String, name: &str, value: usize) -> String {
    if answer.ends_with('}') && answer.len() > 2 {
        answer.pop();
        answer.push_str(&format!(",\"{name}\":{value}}}"));
    }
    answer
}

/// Adds `"evictedRevisions": [numbers]` (ADR 0054, S0) when revisions kept for reads were evicted, and `"overBudget"` when what is
/// held is pinned and over the budget; otherwise the answer as it is.
fn with_revisions(mut answer: String, reported: &Reported) -> String {
    if !reported.evicted.is_empty() && answer.ends_with('}') && answer.len() > 2 {
        answer.pop();
        answer.push_str(&format!(",\"evictedRevisions\":{:?}}}", reported.evicted));
    }
    // Every revision that could go is pinned and the budget is still exceeded: the host is told what is held.
    if let Some((revisions, bytes)) = reported.over {
        answer = with_raw(
            answer,
            "overBudget",
            &format!("{{\"revisions\":{revisions},\"bytes\":{bytes}}}"),
        );
    }
    answer
}

/// Adds `"name": raw` (text that is already JSON) to a JSON object given as text.
fn with_raw(mut answer: String, name: &str, raw: &str) -> String {
    if answer.ends_with('}') && answer.len() > 2 {
        answer.pop();
        answer.push_str(&format!(",\"{name}\":{raw}}}"));
    }
    answer
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn graph(n: usize) -> String {
        let nodes: Vec<String> = (0..n)
            .map(|i| format!(r#"{{"id":"n{i}","kind":"service","label":"Node {i}"}}"#))
            .collect();
        let edges: Vec<String> = (0..n)
            .map(|i| {
                format!(
                    r#"{{"id":"e{i}","kind":"calls","source":"n{i}","target":"n{}"}}"#,
                    (i * 7 + 3) % n
                )
            })
            .collect();
        format!(
            r#"{{"nodes":[{}],"edges":[{}]}}"#,
            nodes.join(","),
            edges.join(",")
        )
    }

    // A few requests on one session: import, a direction change, the scene, a bookmark of the view.
    fn script(n: usize) -> Vec<String> {
        vec![
            format!(r#"{{"op":"import","graph":{},"limit":200}}"#, graph(n)),
            r#"{"op":"direction","direction":"lr"}"#.into(),
            r#"{"op":"scene"}"#.into(),
            r#"{"op":"intent"}"#.into(),
        ]
    }

    #[test]
    fn answers_like_a_single_session() {
        let store = SharedSessionStore::default();
        let id = store.open();
        let mut alone = EngineSession::new();
        for request in script(12) {
            assert_eq!(store.run(id, &request), alone.run(&request));
        }
        assert!(store.close(id));
        assert_eq!(
            store.run(id, "{\"op\":\"scene\"}"),
            Missing::Unknown.answer()
        );
        assert!(!store.close(id));
    }

    #[test]
    fn sessions_in_parallel_answer_as_in_series() {
        let sizes = [8, 13, 21, 34, 9, 17];
        let serial: Vec<Vec<String>> = sizes
            .iter()
            .map(|&n| {
                let mut s = EngineSession::new();
                script(n).iter().map(|r| s.run(r)).collect()
            })
            .collect();
        let store = SharedSessionStore::default();
        let ids: Vec<u64> = sizes.iter().map(|_| store.open()).collect();
        let parallel: Vec<Vec<String>> = std::thread::scope(|scope| {
            let handles: Vec<_> = sizes
                .iter()
                .zip(&ids)
                .map(|(&n, &id)| {
                    let store = &store;
                    scope.spawn(move || script(n).iter().map(|r| store.run(id, r)).collect())
                })
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        });
        assert_eq!(serial, parallel);
    }

    #[test]
    fn a_running_session_is_never_dropped() {
        let store = SharedSessionStore::with_limit(Some(1));
        let (a, b) = (store.open(), store.open());
        let import = &script(10)[0];
        store.run(a, import);
        // While `a` holds its lock (it is running), `b` grows past the limit: `a` stays.
        let (_, dropped) = store
            .with_session(a, |_| {
                let answer = store.run(b, import);
                assert!(!answer.contains("evictedSessions"), "{answer}");
            })
            .unwrap();
        // `a` finished: now it is the current one, and `b` (idle, least recently used) goes.
        assert_eq!(dropped, 1);
        assert_eq!(store.ids(), vec![a]);
        assert_eq!(store.evicted(), 1);
        assert_eq!(
            store.run(b, "{\"op\":\"scene\"}"),
            Missing::Unknown.answer()
        );
    }

    #[test]
    fn the_least_recently_used_idle_session_goes_first() {
        let import = script(10)[0].clone();
        let probe = SharedSessionStore::default();
        let p = probe.open();
        probe.run(p, &import);
        let one = probe.bytes();
        // Room for two sessions of this size.
        let store = SharedSessionStore::with_limit(Some(2 * one + one / 2));
        let (a, b, c) = (store.open(), store.open(), store.open());
        store.run(a, &import);
        store.run(b, &import);
        store.run(a, "{\"op\":\"intent\"}");
        let answer = store.run(c, &import);
        assert!(answer.contains("\"evictedSessions\":1"), "{answer}");
        assert_eq!(store.ids(), vec![a, c]);
        assert!(store.list().contains("\"evicted\":1"));
    }

    #[test]
    fn a_session_whose_request_panicked_is_closed() {
        let store = SharedSessionStore::with_limit(Some(1));
        let (a, b) = (store.open(), store.open());
        store.run(a, &script(8)[0]);
        assert!(store.bytes() > 0);
        // The panic reaches the caller (the adapter answers it as an error) ...
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            store.with_session(a, |_| panic!("deliberate")).ok();
        }));
        assert!(result.is_err());
        // ... and the session is gone at once: not listed, its weight no longer counted, nothing evicted for it.
        assert_eq!(store.ids(), vec![b]);
        assert_eq!(store.bytes(), 0);
        assert_eq!(store.evicted(), 0);
        assert_eq!(store.with_session(a, |_| ()).unwrap_err(), Missing::Unknown);
        assert!(store.run(b, &script(8)[0]).contains("\"ok\":true"));
        assert_eq!(store.ids(), vec![b]);
    }

    fn assert_sync<T: Sync + Send>() {}

    #[test]
    fn a_session_can_be_held_by_several_readers() {
        assert_sync::<SharedSessionStore>();
        assert_sync::<EngineSession>();
    }

    /// The reads of the mix, over the graph of `graph(n)`: each of these may be answered shared.
    fn reads(n: usize, round: usize) -> Vec<String> {
        let a = (round * 5 + 1) % n;
        let b = (round * 11 + 2) % n;
        let mut v = vec![
            format!(r#"{{"op":"neighbourhood","nodeId":"n{a}","hops":3,"direction":"both"}}"#),
            format!(
                r#"{{"op":"neighbourhood","nodeIds":["n{a}","n{b}"],"hops":2,"direction":"out"}}"#
            ),
            format!(r#"{{"op":"details","nodeId":"n{b}"}}"#),
            format!(r#"{{"op":"details","nodeId":"n{a}"}}"#),
            format!(r#"{{"op":"trace","from":"n{a}","to":"n{b}"}}"#),
            format!(r#"{{"op":"trace","from":"n{b}","to":"n{a}","mode":"all"}}"#),
            format!(r#"{{"op":"find","query":"node {a}"}}"#),
            r#"{"op":"neighbourhood","nodeId":"missing"}"#.into(),
        ];
        if cfg!(feature = "query") {
            v.push(format!(
                r#"{{"op":"query","query":"MATCH (a {{id: 'n{a}'}})-[:calls*1..3]->(b) RETURN count(DISTINCT b) AS c"}}"#
            ));
        }
        v
    }

    /// #408: the first read after a change finds the query store without a structure it needs. `prepare_read` builds it (and
    /// answers nothing), and the read is then answered with the session held shared, by the very text `run` gives: the exclusive
    /// way is not taken.
    #[test]
    fn a_cold_read_builds_under_the_write_lock_and_answers_shared() {
        let n = 60;
        let store = SharedSessionStore::default();
        let id = store.open();
        store.run(id, &script(n)[0]);
        let mut alone = EngineSession::new();
        alone.run(&script(n)[0]);
        let patch = r#"{"op":"patch","scene":false,"patch":{"nodes":[{"id":"extra","kind":"service","label":"Extra"}],"edges":[{"id":"ex","kind":"calls","source":"n1","target":"extra"}]}}"#;
        for ask in reads(n, 3) {
            // A change drops what the store built: the next read finds it cold.
            store.run(id, patch);
            alone.run(patch);
            let cold = store
                .with_session_shared(id, |s| s.run_shared(&ask))
                .unwrap();
            let expected = alone.run(&ask);
            if cold.is_some() {
                // A read that needs no structure of the store (it takes the whole-graph path) was never cold.
                assert_eq!(cold.as_deref(), Some(expected.as_str()), "{ask}");
            }
            store.with_session(id, |s| s.prepare_read(&ask)).unwrap();
            let warm = store
                .with_session_shared(id, |s| s.run_shared(&ask))
                .unwrap();
            assert_eq!(warm.as_deref(), Some(expected.as_str()), "{ask}");
            // And through `run`: same text, no exclusive read.
            store.run(id, patch.replace("extra", "extra2").as_str());
            alone.run(&patch.replace("extra", "extra2"));
            let before = store.exclusive_reads();
            assert_eq!(store.run(id, &ask), alone.run(&ask), "{ask}");
            assert_eq!(store.exclusive_reads(), before, "{ask}");
        }
    }

    /// #553: an import with `layout: "defer"` leaves its first layout pending, and the reads that need no drawing (a `query` over the
    /// source graph, `neighbourhood`, `trace`, `find` and `details` of a node, which `answer` gives from the placeholder) were all
    /// taken the exclusive way, so a short read waited for a slow one. They are answered with the session held shared now, by the
    /// very text a session alone gives (`details` says the layout is pending), and the layout stays pending.
    #[test]
    fn reads_of_a_deferred_first_layout_answer_shared() {
        let n = 60;
        let import = format!(
            r#"{{"op":"import","graph":{},"limit":20,"layout":"defer"}}"#,
            graph(n)
        );
        let store = SharedSessionStore::default();
        let id = store.open();
        store.run(id, &import);
        let mut alone = EngineSession::new();
        alone.run(&import);
        assert!(alone.layout_pending());
        for round in 0..3 {
            for ask in reads(n, round) {
                let expected = alone.run(&ask);
                assert!(alone.layout_pending(), "{ask}");
                // Warm what the read needs, as `run` does; then the shared way answers.
                store.run(id, &ask);
                let shared = store
                    .with_session_shared(id, |s| s.run_shared(&ask))
                    .unwrap();
                assert_eq!(shared.as_deref(), Some(expected.as_str()), "{ask}");
                let before = store.exclusive_reads();
                assert_eq!(store.run(id, &ask), expected, "{ask}");
                assert_eq!(store.exclusive_reads(), before, "{ask}");
            }
        }
        // A read that needs the drawing still makes the layout, the exclusive way.
        let scene = r#"{"op":"scene"}"#;
        assert_eq!(store.run(id, scene), alone.run(scene));
        assert!(!alone.layout_pending());
        assert_eq!(
            store
                .with_session_shared(id, |s| s.layout_pending())
                .unwrap(),
            false
        );
    }

    /// #491: while one read is running (held here until released, however long it would take), a read that finds the query store
    /// cold builds it and answers without waiting for it: no write lock is asked for (a writer waits for the running read and
    /// keeps the new readers out while it waits). Deterministic: the running read waits on a channel, not on a clock; the timeout
    /// only turns a hang into a failure. The answers are those of a session alone, and no read takes the exclusive way.
    #[test]
    fn a_cold_read_beside_a_running_read_does_not_wait_for_it() {
        use std::sync::mpsc::{channel, RecvTimeoutError};
        use std::time::Duration;
        let n = 60;
        let store = SharedSessionStore::default();
        let id = store.open();
        store.run(id, &script(n)[0]);
        let mut alone = EngineSession::new();
        alone.run(&script(n)[0]);
        let patch = |name: &str| {
            format!(
                r#"{{"op":"patch","scene":false,"patch":{{"nodes":[{{"id":"{name}","kind":"service","label":"X"}}],"edges":[{{"id":"e{name}","kind":"calls","source":"n1","target":"{name}"}}]}}}}"#
            )
        };
        for (i, ask) in reads(n, 5).into_iter().enumerate() {
            // A change drops what the store built: the read below finds it cold.
            let change = patch(&format!("x{i}"));
            store.run(id, &change);
            alone.run(&change);
            let expected = alone.run(&ask);
            let before = store.exclusive_reads();
            let (entered_tx, entered_rx) = channel();
            let (release_tx, release_rx) = channel::<()>();
            let (answer_tx, answer_rx) = channel();
            let answered = std::thread::scope(|scope| {
                let store = &store;
                let ask = &ask;
                scope.spawn(move || {
                    store
                        .with_session_shared(id, |_| {
                            entered_tx.send(()).unwrap();
                            let _ = release_rx.recv();
                        })
                        .unwrap();
                });
                entered_rx.recv().unwrap();
                scope.spawn(move || answer_tx.send(store.run(id, ask)).unwrap());
                let answered = answer_rx.recv_timeout(Duration::from_secs(60));
                release_tx.send(()).unwrap();
                answered
            });
            match answered {
                Ok(answer) => assert_eq!(answer, expected, "{ask}"),
                Err(RecvTimeoutError::Timeout) => {
                    panic!("a cold read waited for a running read: {ask}")
                }
                Err(e) => panic!("{e}: {ask}"),
            }
            assert_eq!(store.exclusive_reads(), before, "{ask}");
        }
    }

    /// #491: cold reads started together after a change (as the Node module's read threads start them) take no exclusive way.
    #[test]
    fn cold_reads_started_together_take_no_exclusive_way() {
        let n = 3000usize;
        let store = SharedSessionStore::default();
        let id = store.open();
        let mut s: u64 = 1;
        let mut next = || {
            s = (s * 1103515245 + 12345) % 2147483648;
            (s as usize * n) / 2147483648
        };
        let nodes: Vec<String> = (0..n)
            .map(|i| format!(r#"{{"id":"n{i}","kind":"service","label":"Node {i}"}}"#))
            .collect();
        let edges: Vec<String> = (0..n * 3 / 2)
            .map(|i| {
                let (a, b) = (next(), next());
                format!(r#"{{"id":"e{i}","kind":"calls","source":"n{a}","target":"n{b}"}}"#)
            })
            .collect();
        store.run(
            id,
            &format!(
                r#"{{"op":"import","graph":{{"nodes":[{}],"edges":[{}]}},"limit":300}}"#,
                nodes.join(","),
                edges.join(",")
            ),
        );
        let mut requests: Vec<String> = Vec::new();
        for i in 0..40usize {
            let a = format!("n{}", (i * 37 + 5) % n);
            requests.push(format!(
                r#"{{"op":"neighbourhood","nodeId":"{a}","hops":3}}"#
            ));
            requests.push(format!(r#"{{"op":"details","nodeId":"{a}"}}"#));
            requests.push(format!(r#"{{"op":"find","query":"node {i}"}}"#));
            requests.push(r#"{"op":"neighbourhood","nodeId":"missing"}"#.into());
        }
        requests.truncate(40);
        if cfg!(feature = "query") {
            requests.push(r#"{"op":"query","query":"MATCH (a {id: 'n1'})-[:calls*1..4]->(b) RETURN count(DISTINCT b) AS c"}"#.into());
            requests.push(r#"{"op":"query","query":"MATCH (n) RETURN count(n) AS c"}"#.into());
        }
        let mut worst = 0;
        for round in 0..100 {
            store.run(
                id,
                &format!(
                    r#"{{"op":"patch","scene":false,"patch":{{"nodes":[{{"id":"x{round}","kind":"service","label":"X"}}],"edges":[{{"id":"ex{round}","kind":"calls","source":"n1","target":"x{round}"}}]}}}}"#
                ),
            );
            let before = store.exclusive_reads();
            std::thread::scope(|scope| {
                for r in &requests {
                    let store = &store;
                    scope.spawn(move || store.run(id, r));
                }
            });
            worst = worst.max(store.exclusive_reads() - before);
        }
        assert_eq!(
            worst, 0,
            "reads that found the query store cold took the exclusive way"
        );
    }

    #[test]
    fn reads_held_together_answer_as_one_after_the_other() {
        let n = 400;
        let import = &script(n)[0];
        let mut alone = EngineSession::new();
        alone.run(import);
        let rounds: Vec<Vec<String>> = (0..12).map(|r| reads(n, r)).collect();
        let expected: Vec<Vec<String>> = rounds
            .iter()
            .map(|reqs| reqs.iter().map(|r| alone.run(r)).collect())
            .collect();
        let store = SharedSessionStore::default();
        let id = store.open();
        store.run(id, import);
        for threads in [1usize, 4, 8] {
            let got: Vec<Vec<Vec<String>>> = std::thread::scope(|scope| {
                let handles: Vec<_> = (0..threads)
                    .map(|t| {
                        let (store, rounds) = (&store, &rounds);
                        scope.spawn(move || {
                            // Every thread goes through the rounds from another start, so that the reads overlap differently.
                            let mut out = vec![Vec::new(); rounds.len()];
                            for k in 0..rounds.len() {
                                let at = (k + t * 3) % rounds.len();
                                out[at] = rounds[at].iter().map(|r| store.run(id, r)).collect();
                            }
                            out
                        })
                    })
                    .collect();
                handles.into_iter().map(|h| h.join().unwrap()).collect()
            });
            for answers in got {
                assert_eq!(answers, expected, "{threads} threads");
            }
        }
        // They did go the shared way (all but the first read of each kind that built something).
        let stats = store.with_session_shared(id, |s| s.read_stats()).unwrap();
        assert!(stats.reads_kept > 100, "{stats:?}");
    }

    #[test]
    fn readers_are_in_the_session_at_the_same_time() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let store = SharedSessionStore::default();
        let id = store.open();
        store.run(id, &script(20)[0]);
        let inside = AtomicUsize::new(0);
        let both = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..2)
                .map(|_| {
                    scope.spawn(|| {
                        store
                            .with_session_shared(id, |_| {
                                inside.fetch_add(1, Ordering::SeqCst);
                                let start = std::time::Instant::now();
                                while inside.load(Ordering::SeqCst) < 2 {
                                    if start.elapsed() > std::time::Duration::from_secs(10) {
                                        return false;
                                    }
                                    std::thread::yield_now();
                                }
                                true
                            })
                            .unwrap()
                    })
                })
                .collect();
            handles.into_iter().all(|h| h.join().unwrap())
        });
        assert!(both, "two readers were not in the session together");
    }

    #[test]
    fn a_shared_read_that_makes_the_view_data_is_weighed() {
        let store = SharedSessionStore::default();
        let id = store.open();
        store.run(id, &script(60)[0]);
        let ask = r#"{"op":"neighbourhood","nodeId":"n1","hops":2,"direction":"both"}"#;
        // A read that fails after it built the kept structures (an unknown start) leaves no `ViewData` behind; the next read,
        // shared now, makes it.
        store.run(id, r#"{"op":"neighbourhood","nodeId":"missing"}"#);
        let before = store.bytes();
        let answer = store
            .with_session_shared(id, |s| s.run_shared(ask))
            .unwrap();
        assert!(answer.is_some(), "the read went the exclusive way");
        // The data the read made is part of the revision it was made in (ADR 0041, step a): the book weighs the revision.
        assert!(store.bytes() > before, "the session was not weighed again");
        // The writer weighs what it holds itself (the next write takes over what readers built; the view data is rebuilt).
        let (fresh, _) = store.with_session(id, |s| s.heap_estimate_fresh()).unwrap();
        assert_eq!(store.bytes(), fresh);
    }

    #[test]
    fn a_stale_shared_weight_does_not_overwrite_a_newer_one() {
        let store = SharedSessionStore::default();
        let id = store.open();
        store.run(id, &script(60)[0]);
        let patch = r#"{"op":"patch","scene":false,"patch":{"nodes":[{"id":"extra","kind":"service","label":"Extra"}],"edges":[{"id":"ex","kind":"calls","source":"n1","target":"extra"}]}}"#;
        // A reader is admitted and weighs the session; a writer queues behind it and stores a newer weight. Whichever of the two
        // reaches the book first, the book must end with the writer's weight.
        let store = &store;
        let stale = std::thread::scope(|scope| {
            let (admitted_tx, admitted_rx) = std::sync::mpsc::channel();
            let (go_tx, go_rx) = std::sync::mpsc::channel::<()>();
            let reader = scope.spawn(move || {
                store
                    .with_session_shared(id, |s| {
                        admitted_tx.send(()).unwrap();
                        go_rx.recv().unwrap();
                        s.heap_estimate()
                    })
                    .unwrap()
            });
            admitted_rx.recv().unwrap();
            // The writer waits for the reader's lock; release the reader, then the writer finishes after it.
            let writer = scope.spawn(move || store.run(id, patch));
            go_tx.send(()).unwrap();
            let stale = reader.join().unwrap();
            assert!(writer.join().unwrap().contains("\"ok\":true"));
            stale
        });
        let (fresh, _) = store.with_session(id, |s| s.heap_estimate_fresh()).unwrap();
        assert_eq!(store.bytes(), fresh, "the book holds the writer's weight");
        assert!(stale <= fresh);
    }

    #[test]
    fn a_read_answers_against_one_revision_while_a_write_publishes_the_next() {
        let n = 60;
        let store = SharedSessionStore::default();
        let id = store.open();
        store.run(id, &script(n)[0]);
        let ask = r#"{"op":"neighbourhood","nodeId":"n1","hops":1,"direction":"both"}"#;
        let before = store.run(id, ask);
        let patch = r#"{"op":"patch","scene":false,"patch":{"nodes":[{"id":"extra","kind":"service","label":"Extra"}],"edges":[{"id":"ex","kind":"calls","source":"n1","target":"extra"}]}}"#;
        let mut alone = EngineSession::new();
        alone.run(&script(n)[0]);
        alone.run(patch);
        let after = alone.run(ask);
        assert_ne!(before, after);
        let seen: Vec<String> = std::thread::scope(|scope| {
            let readers: Vec<_> = (0..4)
                .map(|_| scope.spawn(|| (0..200).map(|_| store.run(id, ask)).collect::<Vec<_>>()))
                .collect();
            let written = store.run(id, patch);
            assert!(written.contains("\"ok\":true"), "{written}");
            readers
                .into_iter()
                .flat_map(|h| h.join().unwrap())
                .collect()
        });
        // Every answer is wholly the earlier revision's or wholly the later one's, and the reads after the write see it.
        assert!(seen.iter().all(|a| *a == before || *a == after));
        assert_eq!(store.run(id, ask), after);
    }

    /// #767: the reads that were serial before (`exportRows`, `diffRows`, `content`) beside the others.
    /// Only reads that need no drawing: the others lay out a pending layout first (the first of them says `laidOut`), which
    /// the order of the reads would decide.
    fn parallel_reads(round: usize) -> Vec<String> {
        let mut v = Vec::new();
        #[cfg(feature = "query")]
        v.push(format!(
            r#"{{"op":"query","query":"MATCH (a {{id: 'n{}'}})-[:calls*1..3]->(b) RETURN count(DISTINCT b) AS c"}}"#,
            round * 5 + 1
        ));
        #[cfg(not(feature = "query"))]
        let _ = round;
        v.push(r#"{"op":"exportRows","limit":25}"#.into());
        v.push(r#"{"op":"exportRows","limit":1000}"#.into());
        v.push(r#"{"op":"diffRows","limit":40}"#.into());
        v.push(r#"{"op":"content"}"#.into());
        v.push(r#"{"op":"exportRows","expectedRevision":0}"#.into());
        v
    }

    fn deferred(name: &str) -> String {
        format!(
            r#"{{"op":"patch","scene":false,"layout":"defer","patch":{{"nodes":[{{"id":"{name}","kind":"service","label":"X"}}],"edges":[{{"id":"e{name}","kind":"calls","source":"n1","target":"{name}"}}]}}}}"#
        )
    }

    /// #767: reads against a held revision, many at once, while deferred writes (on chunks, ADR 0053) go on: each answers as the
    /// serial session does at the revision it was pinned to, none takes the exclusive way, and the shared reads leave the chunked
    /// state alone (the exclusive `exportRows` made the flat source graph for the session).
    #[test]
    fn reads_of_rows_and_content_answer_against_their_revision_while_writes_go_on() {
        use std::sync::atomic::AtomicBool;
        crate::engine_session::set_chunk_after_for_tests(0);
        let (store, id, mut alone) = opened(60);
        let warm = r#"{"op":"patch","scene":false,"layout":"now","patch":{"nodes":[{"id":"warm","kind":"service","label":"W","parentId":null}]}}"#;
        let set = r#"{"op":"payload","set":{"nodes":{"n1":{"owner":"Ada"},"n2":{"owner":"Bob"}}}}"#;
        for r in [warm, set] {
            assert!(store.run(id, r).contains("\"ok\":true"));
            alone.run(r);
        }
        let writes: Vec<String> = (0..6).map(|k| deferred(&format!("w{k}"))).collect();
        let asked: Vec<String> = (0..4).flat_map(parallel_reads).collect();
        // The serial answers at every revision: `expected[k]` after k writes.
        let mut expected = vec![asked.iter().map(|r| alone.run(r)).collect::<Vec<_>>()];
        for w in &writes {
            alone.run(w);
            expected.push(asked.iter().map(|r| alone.run(r)).collect::<Vec<_>>());
        }
        assert!(
            expected.windows(2).all(|p| p[0] != p[1]),
            "every write shows"
        );
        // The store, as far as `alone` went before: the first revision again.
        let (store, id, _) = {
            let (s, i, _) = opened(60);
            for r in [warm, set] {
                s.run(i, r);
            }
            (s, i, ())
        };
        let known = |text: &str| expected.iter().flatten().any(|e| e == text);
        let done = AtomicBool::new(false);
        let held_answers = std::thread::scope(|scope| {
            let readers: Vec<_> = (0..6)
                .map(|t| {
                    let (store, asked, known, done) = (&store, &asked, &known, &done);
                    scope.spawn(move || {
                        let mut n = 0;
                        while !done.load(Ordering::Acquire) || n < asked.len() {
                            let r = &asked[(n + t * 7) % asked.len()];
                            let a = store.run(id, r);
                            assert!(known(&a), "{r}: {a}");
                            n += 1;
                        }
                    })
                })
                .collect();
            // The revision held while the writes go on, its query store warm (a cold read builds first: `run` does, `run_shared` does not).
            for r in asked.iter() {
                store.run(id, r);
            }
            let held = store
                .with_session_shared(id, |held| {
                    let first: Vec<_> = asked.iter().map(|r| held.run_shared(r)).collect();
                    for (k, w) in writes.iter().enumerate() {
                        assert!(finishes(|| store.run(id, w)).contains("\"ok\":true"));
                        // A read that starts after the write sees it.
                        for (i, r) in asked.iter().enumerate() {
                            assert_eq!(store.run(id, r), expected[k + 1][i], "{r}");
                        }
                    }
                    let after: Vec<_> = asked.iter().map(|r| held.run_shared(r)).collect();
                    (first, after)
                })
                .unwrap();
            done.store(true, Ordering::Release);
            for r in readers {
                r.join().unwrap();
            }
            held
        });
        // The held revision answered shared, before and after the writes, as the serial session did at revision 0.
        for (i, r) in asked.iter().enumerate() {
            assert_eq!(
                held_answers.0[i].as_deref(),
                Some(expected[0][i].as_str()),
                "{r}"
            );
            assert_eq!(held_answers.1[i], held_answers.0[i], "{r}");
        }
        assert_eq!(store.exclusive_reads(), 0);
        // The reads left the chunks as they were: only a request that needs the drawing makes the flat form.
        let (chunked, _) = store
            .with_session(id, |s| s.chunked_whole().is_some())
            .unwrap();
        assert!(chunked);
        crate::engine_session::set_chunk_after_for_tests(4);
    }

    /// #767: a refusal is explicit on the shared way too: a stale expected revision, and a cursor of an older revision.
    #[test]
    fn a_shared_rows_read_refuses_a_stale_revision_and_cursor() {
        let (store, id, mut alone) = opened(30);
        let first = r#"{"op":"exportRows","limit":5}"#;
        let page: Value = serde_json::from_str(&store.run(id, first)).unwrap();
        let cursor = page["next"].as_str().unwrap().to_string();
        let revision = page["revision"].as_u64().unwrap();
        alone.run(first);
        let w = change("w1");
        store.run(id, &w);
        alone.run(&w);
        let stale = [
            format!(r#"{{"op":"exportRows","limit":5,"cursor":"{cursor}"}}"#),
            format!(r#"{{"op":"exportRows","expectedRevision":{revision}}}"#),
            format!(r#"{{"op":"diffRows","cursor":"{cursor}"}}"#),
        ];
        for r in &stale {
            let a = store.run(id, r);
            assert_eq!(a, alone.run(r));
            assert!(a.contains("\"ok\":false") && a.contains("Stale"), "{a}");
        }
        assert_eq!(store.exclusive_reads(), 0);
    }

    /// #767: while a build is open every read is refused, as the exclusive way refuses it: a shared read must not answer from the
    /// committed revision. After the build is aborted the reads answer again.
    #[test]
    fn an_open_build_refuses_the_shared_reads_too() {
        let (store, id, mut alone) = opened(20);
        let mut reads = vec![
            r#"{"op":"exportRows","limit":5}"#.to_string(),
            r#"{"op":"diffRows"}"#.to_string(),
            r#"{"op":"content"}"#.to_string(),
        ];
        #[cfg(feature = "query")]
        reads.push(r#"{"op":"query","query":"MATCH (n) RETURN count(n) AS c"}"#.to_string());
        for r in &reads {
            assert_eq!(store.run(id, r), alone.run(r));
        }
        let begin = r#"{"op":"build","action":"begin"}"#;
        assert!(store.run(id, begin).contains("\"ok\":true"));
        alone.run(begin);
        for r in &reads {
            let a = store.run(id, r);
            assert!(a.contains("A build is open"), "{r}: {a}");
            assert_eq!(a, alone.run(r), "{r}");
        }
        let abort = r#"{"op":"build","action":"abort","buildId":1}"#;
        store.run(id, abort);
        alone.run(abort);
        for r in &reads {
            let a = store.run(id, r);
            assert!(a.contains("\"ok\":true"), "{r}: {a}");
            assert_eq!(a, alone.run(r));
        }
    }

    // ADR 0041, steps a and b.

    fn change(name: &str) -> String {
        format!(
            r#"{{"op":"change","scene":false,"timings":true,"patch":{{"nodes":[{{"id":"{name}","kind":"service","label":"X"}}],"edges":[{{"id":"e{name}","kind":"calls","source":"n1","target":"{name}"}}]}}}}"#
        )
    }

    const NEIGHBOURS: &str = r#"{"op":"neighbourhood","nodeId":"n1","hops":1,"direction":"both"}"#;

    /// A store with one imported session of `n` nodes, and a lone session that did the same requests.
    fn opened(n: usize) -> (SharedSessionStore, u64, EngineSession) {
        let store = SharedSessionStore::default();
        let id = store.open();
        store.run(id, &script(n)[0]);
        let mut alone = EngineSession::new();
        alone.run(&script(n)[0]);
        (store, id, alone)
    }

    /// `opened`, with the take-out of the revision switched on (the default never takes it, ADR 0041 decision 5).
    fn opened_in_place(n: usize) -> (SharedSessionStore, u64, EngineSession) {
        let opened = opened(n);
        opened.0.set_in_place_from(0);
        opened
    }

    /// Runs `f` on another thread and answers what it gave, or fails when it is not done in a minute (a hang is a failure, the time
    /// is no part of what is tested).
    fn finishes<T: Send>(f: impl FnOnce() -> T + Send) -> T {
        use std::sync::mpsc::channel;
        std::thread::scope(|scope| {
            let (tx, rx) = channel();
            scope.spawn(move || tx.send(f()).unwrap());
            rx.recv_timeout(std::time::Duration::from_secs(60))
                .expect("blocked")
        })
    }

    #[test]
    fn a_reader_keeps_its_revision_while_a_writer_publishes_the_next() {
        use std::sync::mpsc::channel;
        let (store, id, mut alone) = opened(60);
        let before = alone.run(NEIGHBOURS);
        let write = change("w1");
        alone.run(&write);
        let after = alone.run(NEIGHBOURS);
        assert_ne!(before, after);
        // A read first, so that the revision's store is warm and the held read below answers without a build.
        assert_eq!(store.run(id, NEIGHBOURS), before);
        let (in_tx, in_rx) = channel();
        let (go_tx, go_rx) = channel::<()>();
        let store = &store;
        std::thread::scope(|scope| {
            let reader = scope.spawn(move || {
                store
                    .with_session_shared(id, |held| {
                        in_tx.send(()).unwrap();
                        go_rx.recv().unwrap();
                        // The writer has published the next revision by now; this one is what it was.
                        held.run_shared(NEIGHBOURS)
                    })
                    .unwrap()
            });
            in_rx.recv().unwrap();
            let published = store.publish_stats(id).unwrap().0;
            // The write does not wait for the reader that holds the revision, and does not take it out.
            let written = finishes(|| store.run(id, &write));
            assert!(written.contains("\"ok\":true"), "{written}");
            assert_eq!(store.publish_stats(id).unwrap(), (published + 1, 0));
            // A new reader sees the new revision while the old one is still held.
            assert_eq!(store.run(id, NEIGHBOURS), after);
            go_tx.send(()).unwrap();
            assert_eq!(reader.join().unwrap().as_deref(), Some(before.as_str()));
        });
        assert_eq!(store.run(id, NEIGHBOURS), after);
    }

    #[test]
    fn readers_do_not_wait_for_a_writer_that_is_building() {
        use std::sync::mpsc::channel;
        let (store, id, mut alone) = opened(60);
        let before = alone.run(NEIGHBOURS);
        let write = change("w1");
        let (held_tx, held_rx) = channel();
        let (release_reader_tx, release_reader_rx) = channel::<()>();
        let (building_tx, building_rx) = channel();
        let (finish_tx, finish_rx) = channel::<()>();
        let store = &store;
        std::thread::scope(|scope| {
            // A reader holds the revision, so the writer builds beside it instead of taking it out.
            let holder = scope.spawn(move || {
                store
                    .with_session_shared(id, |_| {
                        held_tx.send(()).unwrap();
                        release_reader_rx.recv().unwrap();
                    })
                    .unwrap()
            });
            held_rx.recv().unwrap();
            let writer = scope.spawn(move || {
                store
                    .with_session(id, |session| {
                        // Building: the writer's lock is held and the work is not done.
                        building_tx.send(()).unwrap();
                        finish_rx.recv().unwrap();
                        session.run(&write)
                    })
                    .unwrap()
                    .0
            });
            building_rx.recv().unwrap();
            // Reads of every kind answer meanwhile, from the revision published before: none waits for the writer.
            for ask in reads(60, 2) {
                let answer = finishes(|| store.run(id, &ask));
                assert_eq!(answer, alone.run(&ask), "{ask}");
            }
            assert_eq!(finishes(|| store.run(id, NEIGHBOURS)), before);
            assert_eq!(store.exclusive_reads(), 0);
            finish_tx.send(()).unwrap();
            assert!(writer.join().unwrap().contains("\"ok\":true"));
            release_reader_tx.send(()).unwrap();
            holder.join().unwrap();
        });
        alone.run(&change("w1"));
        assert_eq!(store.run(id, NEIGHBOURS), alone.run(NEIGHBOURS));
    }

    /// #508: the marks of on-demand loading are one `Arc` shared by the writer and every revision it publishes, so publishing does not
    /// copy them however many there are; a write that marks more copies them on write and leaves the published revision as it was.
    #[test]
    fn publishing_does_not_copy_a_large_loaded_set() {
        let mut session = EngineSession::new();
        session.run(&script(60)[0]);
        let ids: Vec<String> = (0..20_000).map(|i| format!("n{i}")).collect();
        let marked = session.run_value(&json!({"op":"payload","loaded":{"rows":{"nodes": ids}}}));
        assert_eq!(marked["ok"], json!(true), "{marked}");
        let marks = |s: &EngineSession| s.content_ref().loaded.clone().expect("tracking");
        let mine = marks(&session);
        let first = session.read_revision();
        let second = session.read_revision();
        assert!(Arc::ptr_eq(&mine, &marks(&first)));
        assert!(Arc::ptr_eq(&marks(&first), &marks(&second)));
        // A write that marks nothing keeps the one allocation.
        session.run(r#"{"op":"payload","set":{"nodes":{"n1":{"k":1}}}}"#);
        assert!(Arc::ptr_eq(&mine, &marks(&session)));
        // A write that marks copies on write: the published revision keeps what it had.
        session.run(r#"{"op":"payload","loaded":{"rows":{"nodes":["extra"]}}}"#);
        assert!(!Arc::ptr_eq(&mine, &marks(&session)));
        assert!(Arc::ptr_eq(&mine, &marks(&first)));
        assert!(marks(&first).heap_bytes() > 20_000 * 48);
        assert!(marks(&session).row_loaded(true, "extra"));
        assert!(!marks(&first).row_loaded(true, "extra"));
        // Through the store, answers are those of a lone session.
        let store = SharedSessionStore::default();
        let id = store.open();
        let mut alone = EngineSession::new();
        for request in [
            script(60)[0].as_str(),
            r#"{"op":"payload","loaded":{"rows":{"nodes":["a"]}}}"#,
            r#"{"op":"content","nodeIds":["a"]}"#,
            r#"{"op":"content","nodeIds":["b"]}"#,
        ] {
            assert_eq!(store.run(id, request), alone.run(request), "{request}");
        }
    }

    /// #508: a structural patch that touches no mark (an added node that no row mark names, no column marking everything) leaves the
    /// marks' `Arc` alone, so a revision that holds it keeps sharing; one that does touch a mark copies on write.
    #[test]
    fn structure_changed_leaves_a_held_revisions_marks_untouched() {
        let mut session = EngineSession::new();
        session.run(&script(60)[0]);
        let ids: Vec<String> = (0..20_000).map(|i| format!("n{i}")).collect();
        session.run_value(&json!({"op":"payload","loaded":{"rows":{"nodes": ids}}}));
        let marks = |s: &EngineSession| s.content_ref().loaded.clone().expect("tracking");
        let held = session.read_revision();
        let before = marks(&session);
        let added = r#"{"op":"patch","scene":false,"patch":{"nodes":[{"id":"extra","kind":"service","label":"Extra"}]}}"#;
        let answer = session.run_value(&serde_json::from_str(added).unwrap());
        assert_eq!(answer["ok"], json!(true), "{answer}");
        assert!(Arc::ptr_eq(&before, &marks(&session)));
        assert!(Arc::ptr_eq(&before, &marks(&held)));
        assert!(marks(&held).row_loaded(true, "n7"));
        assert!(!marks(&held).row_loaded(true, "extra"));
        // A patch that changes a marked node forgets its row: the writer copies, the held revision keeps the row.
        let changed = r#"{"op":"patch","scene":false,"patch":{"changeNodes":[{"id":"n7","kind":"service","label":"Seven"}]}}"#;
        let answer = session.run_value(&serde_json::from_str(changed).unwrap());
        assert_eq!(answer["ok"], json!(true), "{answer}");
        assert!(!Arc::ptr_eq(&before, &marks(&session)));
        assert!(marks(&held).row_loaded(true, "n7"));
        assert!(!marks(&session).row_loaded(true, "n7"));
    }

    /// With the default (ADR 0041 decision 5: readers never wait) a write never takes the revision out: a reader that arrives during
    /// a write, with nobody holding the revision, is not kept waiting. (`set_in_place_from` opts into the take-out.)
    #[test]
    fn by_default_a_reader_arriving_during_a_write_does_not_wait() {
        use std::sync::mpsc::channel;
        let store = SharedSessionStore::default();
        assert_eq!(IN_PLACE_FROM_NODES, usize::MAX);
        let id = store.open();
        store.run(id, &script(60)[0]);
        let mut alone = EngineSession::new();
        alone.run(&script(60)[0]);
        let (building_tx, building_rx) = channel();
        let (finish_tx, finish_rx) = channel::<()>();
        let store = &store;
        std::thread::scope(|scope| {
            let writer = scope.spawn(move || {
                store
                    .with_session(id, |session| {
                        building_tx.send(()).unwrap();
                        finish_rx.recv().unwrap();
                        session.run(&change("w1"))
                    })
                    .unwrap()
            });
            building_rx.recv().unwrap();
            assert_eq!(
                finishes(|| store.run(id, NEIGHBOURS)),
                alone.run(NEIGHBOURS)
            );
            finish_tx.send(()).unwrap();
            assert!(writer.join().unwrap().0.contains("\"ok\":true"));
        });
        assert_eq!(store.publish_stats(id).unwrap().1, 0);
        alone.run(&change("w1"));
        assert_eq!(store.run(id, NEIGHBOURS), alone.run(NEIGHBOURS));
    }

    #[test]
    fn a_refused_write_publishes_nothing() {
        use std::sync::mpsc::channel;
        let (store, id, mut alone) = opened(60);
        let (in_tx, in_rx) = channel();
        let (go_tx, go_rx) = channel::<()>();
        let before = alone.run(NEIGHBOURS);
        let store = &store;
        let bad_payload = r#"{"op":"change","scene":false,"patch":{"nodes":[{"id":"w9","kind":"service","label":"X"}]},"payload":{"set":{"nodes":"nope"}}}"#;
        let stale_sequence = r#"{"op":"change","scene":false,"expectedSequence":99,"patch":{"nodes":[{"id":"w8","kind":"service","label":"X"}]}}"#;
        let stale_revision = r#"{"op":"patch","scene":false,"expectedRevision":12345,"patch":{"nodes":[{"id":"w7","kind":"service","label":"X"}]}}"#;
        let bad_patch = r#"{"op":"change","scene":false,"patch":{"nodes":"nope"}}"#;
        std::thread::scope(|scope| {
            let go_tx = go_tx;
            // A reader holds the revision, so the pointer itself is what a refused write must leave alone.
            let holder = scope.spawn(move || {
                store
                    .with_session_shared(id, |_| {
                        in_tx.send(()).unwrap();
                        go_rx.recv().unwrap();
                    })
                    .unwrap()
            });
            in_rx.recv().unwrap();
            let stats = store.publish_stats(id).unwrap();
            for refused in [bad_payload, stale_sequence, stale_revision, bad_patch] {
                let answer = store.run(id, refused);
                assert_eq!(answer, alone.run(refused), "{refused}");
                assert!(answer.contains("\"ok\":false"), "{answer}");
                // Nothing was taken out, and the pointer holds a revision that answers as before (a refusal that touched the snapshot,
                // or that found an older revision held, may publish an equal revision: a count, not a copy).
                let now = store.publish_stats(id).unwrap();
                assert_eq!(now.1, stats.1, "{refused}");
            }
            go_tx.send(()).unwrap();
            holder.join().unwrap();
        });
        // Without a reader the writer takes the revision out and puts the same state back: the answers are the same too, and the
        // refused patch of the payload that fails is not applied (the node it adds is not there).
        for refused in [bad_payload, stale_sequence, stale_revision, bad_patch] {
            assert_eq!(store.run(id, refused), alone.run(refused), "{refused}");
            assert_eq!(store.run(id, NEIGHBOURS), before);
            assert_eq!(
                store.run(id, r#"{"op":"details","nodeId":"w9"}"#),
                alone.run(r#"{"op":"details","nodeId":"w9"}"#)
            );
        }
        let again = change("w1");
        assert!(store.run(id, &again).contains("\"ok\":true"));
        alone.run(&again);
        assert_eq!(store.run(id, NEIGHBOURS), alone.run(NEIGHBOURS));
    }

    /// ADR 0041, step b: `Content::refusal` says what `apply` says, without changing anything (a `change` leans on it).
    #[test]
    fn a_payload_refusal_is_what_apply_answers() {
        use serde_json::json;
        let mut content = crate::content::Content::default();
        content
            .apply(&json!({"set": {"nodes": {"a": {"k": 1}}}}), None, None)
            .unwrap();
        let payloads = [
            json!({"set": {"nodes": {"b": {"k": 2}}}}),
            json!({"set": {"nodes": "nope"}}),
            json!({"set": {"nodes": {"b": 3}}}),
            json!({"unset": {"nodes": {"a": ["k"]}}}),
            json!({"unset": {"nodes": {"a": [1]}}}),
            json!({"unset": {"nodes": {"zzz": [1]}}}),
            json!({"unset": {"nodes": []}}),
            json!({"dropKeys": ["k"]}),
            json!({"dropKeys": "k"}),
            json!({"dropKeys": [1]}),
            json!({"expectedContentRevision": 0, "clear": true}),
            json!({"expectedContentRevision": 1, "clear": true}),
            json!({"loaded": {"columns": [{"on": "nodes", "key": "k"}]}}),
            json!({"loaded": {"columns": [{"on": "sideways", "key": "k"}]}}),
            json!({"loaded": {"columns": "k"}}),
            json!({"loaded": {"complete": true}}),
        ];
        for payload in payloads {
            let before = content.clone();
            let refusal = content.refusal(&payload);
            assert_eq!(content, before, "{payload}");
            let applied = content.clone().apply(&payload, None, None).map(|_| ());
            assert_eq!(refusal, applied, "{payload}");
        }
    }

    /// Whether `f` made a patch in place on this thread (`crate::patch::in_place_edits`), and what it answered.
    fn in_place<T>(f: impl FnOnce() -> T) -> (bool, T) {
        let before = crate::patch::in_place_edits();
        let out = f();
        (crate::patch::in_place_edits() > before, out)
    }

    #[test]
    fn a_change_with_a_sole_owner_takes_the_in_place_path() {
        use std::sync::mpsc::channel;
        let (store, id, mut alone) = opened_in_place(60);
        // The first write after an import derives the structure the in-place path edits; it is not in place.
        let (placed, answer) = in_place(|| alone.run(&change("w0")));
        assert!(!placed, "{answer}");
        store.run(id, &change("w0"));
        // A lone session: the patch of a change is made in place (no rollback copy holds the graph, #487).
        let (placed, first) = in_place(|| alone.run(&change("w1")));
        assert!(placed, "{first}");
        // In the store, with no reader: the writer is the sole owner and takes the revision out first.
        let (published, taken) = store.publish_stats(id).unwrap();
        let (placed, answer) = in_place(|| store.run(id, &change("w1")));
        assert!(placed, "{answer}");
        assert_eq!(store.publish_stats(id).unwrap(), (published + 1, taken + 1));
        // The same change with a payload (the shape of a `queryWrite` that sets properties).
        let with_payload = r#"{"op":"change","scene":false,"patch":{"nodes":[{"id":"w2","kind":"service","label":"X"}]},"payload":{"set":{"nodes":{"w2":{"k":1}}}}}"#;
        let (placed, answer) = in_place(|| alone.run(with_payload));
        assert!(placed, "{answer}");
        let (placed, answer) = in_place(|| store.run(id, with_payload));
        assert!(placed, "{answer}");
        // With a reader holding the revision, the writer builds beside it: no take, and not in place; the answers are the same.
        let (in_tx, in_rx) = channel();
        let (go_tx, go_rx) = channel::<()>();
        let store = &store;
        std::thread::scope(|scope| {
            let holder = scope.spawn(move || {
                store
                    .with_session_shared(id, |_| {
                        in_tx.send(()).unwrap();
                        go_rx.recv().unwrap();
                    })
                    .unwrap()
            });
            in_rx.recv().unwrap();
            let taken = store.publish_stats(id).unwrap().1;
            let (placed, answer) = in_place(|| store.run(id, &change("w3")));
            alone.run(&change("w3"));
            assert!(answer.contains("\"ok\":true"), "{answer}");
            assert!(!placed, "{answer}");
            assert_eq!(store.publish_stats(id).unwrap().1, taken);
            go_tx.send(()).unwrap();
            holder.join().unwrap();
        });
        assert_eq!(store.run(id, NEIGHBOURS), alone.run(NEIGHBOURS));
    }

    /// Step b, item 3: the in-place patch of a `change` is refused after its edit (the undo puts it back): the session, the change log
    /// and the published revision are as they were, and the next change goes through.
    #[test]
    fn a_change_refused_after_the_in_place_edit_leaves_everything_as_it_was() {
        let (store, id, mut alone) = opened_in_place(60);
        store.run(id, &change("w0"));
        alone.run(&change("w0"));
        let before = store.run(id, NEIGHBOURS);
        crate::patch::refuse_next_in_place_after_edit();
        let refused = store.run(id, &change("w1"));
        assert!(refused.contains("\"ok\":false"), "{refused}");
        assert_eq!(store.run(id, NEIGHBOURS), before);
        let details = store.run(id, r#"{"op":"details","nodeId":"w1"}"#);
        assert!(details.contains("\"ok\":false"), "{details}");
        // The log did not move: the next change is the second one.
        let ok = store.run(id, &change("w1"));
        assert!(
            ok.contains("\"ok\":true") && ok.contains("\"sequence\":2"),
            "{ok}"
        );
        assert_ne!(store.run(id, NEIGHBOURS), before);
    }

    /// A change that asks for a scene keeps the rollback copy (building the scene can fail after the session changed): not in place.
    #[test]
    fn a_change_with_a_scene_keeps_its_rollback_copy() {
        let (store, id, _) = opened_in_place(60);
        store.run(id, &change("w0"));
        let with_scene = change("w1").replace("\"scene\":false,", "");
        let (placed, answer) = in_place(|| store.run(id, &with_scene));
        assert!(answer.contains("\"ok\":true"), "{answer}");
        assert!(!placed);
        let (placed, answer) = in_place(|| store.run(id, &change("w2")));
        assert!(answer.contains("\"ok\":true"), "{answer}");
        assert!(placed);
    }

    /// Item 4: a reader that still holds an older revision keeps the writer from editing in place, but the writer neither waits for it
    /// nor keeps new readers waiting: the revision goes back at once and the write goes beside it.
    #[test]
    fn a_stale_reader_on_an_older_revision_keeps_neither_side_waiting() {
        use std::sync::mpsc::channel;
        let (store, id, mut alone) = opened_in_place(60);
        store.run(id, &change("w0"));
        alone.run(&change("w0"));
        let (in_tx, in_rx) = channel();
        let (go_tx, go_rx) = channel::<()>();
        let store = &store;
        std::thread::scope(|scope| {
            let go_tx = go_tx;
            let holder = scope.spawn(move || {
                store
                    .with_session_shared(id, |_| {
                        in_tx.send(()).unwrap();
                        go_rx.recv().unwrap();
                    })
                    .unwrap()
            });
            in_rx.recv().unwrap();
            // N-1 is held. A change of content only publishes N, which shares the whole snapshot with N-1 ...
            let content =
                r#"{"op":"change","scene":false,"payload":{"set":{"nodes":{"n1":{"k":1}}}}}"#;
            let a = finishes(|| store.run(id, content));
            assert!(a.contains("\"ok\":true"), "{a}");
            alone.run(content);
            let taken = store.publish_stats(id).unwrap().1;
            // ... and N is held by nobody now, but the source is still held by N-1: not in place, and not taken out for good.
            let (placed, a) = in_place(|| finishes(|| store.run(id, &change("w2"))));
            assert!(a.contains("\"ok\":true"), "{a}");
            alone.run(&change("w2"));
            assert!(!placed);
            assert_eq!(store.publish_stats(id).unwrap().1, taken);
            assert_eq!(
                finishes(|| store.run(id, NEIGHBOURS)),
                alone.run(NEIGHBOURS)
            );
            go_tx.send(()).unwrap();
            holder.join().unwrap();
        });
        // The old revision is gone: in place again.
        let (placed, a) = in_place(|| store.run(id, &change("w3")));
        assert!(a.contains("\"ok\":true"), "{a}");
        assert!(placed);
    }

    /// Item 5: a request that changes nothing and builds nothing publishes nothing; a change publishes once.
    #[test]
    fn only_what_changes_the_session_publishes() {
        let (store, id, _) = opened(60);
        store.run(id, &change("w0"));
        store.run(id, NEIGHBOURS);
        let (published, _) = store.publish_stats(id).unwrap();
        for quiet in [
            r#"{"op":"digest"}"#,
            r#"{"op":"export"}"#,
            r#"{"op":"intent"}"#,
            NEIGHBOURS,
        ] {
            store.run(id, quiet);
            assert_eq!(store.publish_stats(id).unwrap().0, published, "{quiet}");
        }
        store.run(id, &change("w1"));
        assert_eq!(store.publish_stats(id).unwrap().0, published + 1);
    }

    /// A revision that a reader still holds is weighed beside the session's own (the book counts the copy), so the byte limit
    /// sees it, and the weight falls again once the reader is gone and the next write is weighed.
    #[test]
    fn a_revision_held_by_a_reader_counts_in_the_book() {
        let (plain, plain_id, _) = opened(60);
        plain.run(plain_id, &change("w0"));
        plain.run(plain_id, &change("w1"));
        let without = plain.bytes();
        let (store, id, _) = opened(60);
        store.run(id, &change("w0"));
        let held = store
            .with_session_shared(id, |_| {
                store.run(id, &change("w1"));
                store.bytes()
            })
            .unwrap();
        assert!(held > without, "held {held} against {without}");
        store.run(id, &change("w2"));
        assert!(store.bytes() < held, "{} against {held}", store.bytes());
    }

    /// #493 with ADR 0041 (a): during a batch the readers answer from the published revision (the batch is not in it), `begin`,
    /// `write` and `abort` publish nothing, and `commit` publishes once. (`batch` stays out of the in-place list: see `run`.)
    #[test]
    fn a_batch_publishes_once_at_its_commit() {
        let (store, id, _) = opened(300);
        let published = || store.publish_stats(id).unwrap().0;
        let revision = || {
            let a: serde_json::Value =
                serde_json::from_str(&store.run(id, r#"{"op":"export","omitSource":true}"#))
                    .unwrap();
            a["snapshot"]["revision"].as_u64().unwrap()
        };
        let node = |name: &str| {
            format!(
                r#"{{"op":"batch","action":"write","patch":{{"nodes":[{{"id":"{name}","kind":"service","label":"X"}}],"edges":[{{"id":"e{name}","kind":"calls","source":"n1","target":"{name}"}}]}}}}"#
            )
        };
        let ok = |answer: String| {
            assert!(answer.contains("\"ok\":true"), "{answer}");
            answer
        };
        let (start, before) = (revision(), published());
        let read_before = store.run(id, NEIGHBOURS);
        // An aborted batch publishes nothing.
        ok(store.run(id, r#"{"op":"batch","action":"begin"}"#));
        ok(store.run(id, &node("b0")));
        assert_eq!(published(), before);
        assert_eq!(store.run(id, NEIGHBOURS), read_before);
        ok(store.run(id, r#"{"op":"batch","action":"abort"}"#));
        assert_eq!((published(), revision()), (before, start));
        // A committed one publishes once, and only at its commit.
        ok(store.run(id, r#"{"op":"batch","action":"begin"}"#));
        for name in ["b1", "b2", "b3"] {
            ok(store.run(id, &node(name)));
        }
        assert_eq!((published(), revision()), (before, start));
        assert_eq!(store.run(id, NEIGHBOURS), read_before);
        ok(store.run(id, r#"{"op":"batch","action":"commit","scene":false}"#));
        assert_eq!(published(), before + 1);
        assert!(revision() > start);
        assert_ne!(store.run(id, NEIGHBOURS), read_before);
        assert_eq!(published(), before + 1);
    }

    /// #509: the book weighs the open batch of a shared session, and drops it at abort and at commit.
    #[test]
    fn the_book_counts_an_open_batch() {
        let (store, id, _) = opened(300);
        let run = |r: &str| {
            let a = store.run(id, r);
            assert!(a.contains("\"ok\":true"), "{a}");
        };
        let write = |name: &str| {
            format!(
                r#"{{"op":"batch","action":"write","payload":{{"nodes":{{"n1":{{"{name}":"{}"}}}}}}}}"#,
                "x".repeat(400)
            )
        };
        run(r#"{"op":"batch","action":"begin"}"#);
        let begun = store.bytes();
        for k in ["a", "b", "c"] {
            run(&write(k));
        }
        let open = store.bytes();
        assert!(open > begun + 1200, "{open} after {begun}");
        run(r#"{"op":"batch","action":"abort"}"#);
        assert_eq!(store.bytes(), begun);
        run(r#"{"op":"batch","action":"begin"}"#);
        run(&write("d"));
        assert!(store.bytes() > begun + 400);
        run(r#"{"op":"batch","action":"commit","scene":false}"#);
        let memory: serde_json::Value =
            serde_json::from_str(&store.run(id, r#"{"op":"memory"}"#)).unwrap();
        assert!(memory["parts"].get("batch").is_none(), "{memory}");
    }

    /// Item 6: a write that panics while it holds the revision out does not leave readers waiting, and nothing publishes the session
    /// again afterwards.
    #[test]
    fn a_panicking_write_does_not_leave_readers_waiting() {
        use std::sync::mpsc::channel;
        let (store, id, _) = opened_in_place(60);
        store.run(id, &change("w0"));
        let (building_tx, building_rx) = channel();
        let (go_tx, go_rx) = channel::<()>();
        let store = &store;
        std::thread::scope(|scope| {
            let writer = scope.spawn(move || {
                store.with_session(id, |_| {
                    building_tx.send(()).unwrap();
                    go_rx.recv().unwrap();
                    panic!("deliberate");
                })
            });
            building_rx.recv().unwrap();
            // The revision is out: this reader waits for the write, which then fails.
            let reader = scope.spawn(move || store.run(id, NEIGHBOURS));
            go_tx.send(()).unwrap();
            assert!(writer.join().is_err());
            let answer = finishes(|| reader.join().unwrap());
            assert!(answer.contains("\"ok\":false"), "{answer}");
        });
        assert_eq!(
            store.with_session(id, |_| ()).unwrap_err(),
            Missing::Unknown
        );
    }

    // The per-session opt-in `Writes::InPlace` (ADR 0041, decision 5, addendum).

    /// A store with one imported session of `n` nodes opened with `writes`, and a lone session that did the same request.
    fn opened_as(store: &SharedSessionStore, n: usize, writes: Writes) -> (u64, EngineSession) {
        let id = store.open_with(writes);
        store.run(id, &script(n)[0]);
        let mut alone = EngineSession::new();
        alone.run(&script(n)[0]);
        (id, alone)
    }

    #[test]
    fn writes_parse_and_default() {
        assert_eq!(Writes::default(), Writes::Copy);
        assert_eq!(Writes::parse("inPlace"), Some(Writes::InPlace));
        assert_eq!(Writes::parse("copy"), Some(Writes::Copy));
        assert_eq!(Writes::parse("in-place"), None);
    }

    /// The answers of a session that writes in place are those of the default session, byte for byte, for every kind of write
    /// that can take the revision out (and for the reads between them).
    #[test]
    fn in_place_writes_answer_byte_for_byte_like_the_default() {
        let store = SharedSessionStore::default();
        let (plain, _) = opened_as(&store, 60, Writes::Copy);
        let (fast, _) = opened_as(&store, 60, Writes::InPlace);
        let patch = |name: &str, layout: &str| {
            format!(
                r#"{{"op":"patch","scene":false,"layout":"{layout}","patch":{{"nodes":[{{"id":"{name}","kind":"service","label":"X","parentId":"n1"}}]}}}}"#
            )
        };
        let relabel = r#"{"op":"patch","scene":false,"layout":"now","patch":{"changeNodes":[{"id":"n3","label":"renamed"}]}}"#;
        let requests = [
            change("w0"),
            change("w1"),
            patch("p0", "now"),
            patch("p1", "defer"),
            relabel.to_string(),
            NEIGHBOURS.to_string(),
            r#"{"op":"layout","scene":false}"#.to_string(),
            change("w2").replace("\"scene\":false,", ""),
            r#"{"op":"details","nodeId":"w2"}"#.to_string(),
            r#"{"op":"scene"}"#.to_string(),
            r#"{"op":"export"}"#.to_string(),
        ];
        for request in &requests {
            let a = store.run(plain, request);
            let b = store.run(fast, request);
            // The `timings` a request asks for are the clock's, not part of the answer.
            let strip = |s: &str| {
                let mut v: serde_json::Value = serde_json::from_str(s).unwrap();
                if let Some(o) = v.as_object_mut() {
                    o.remove("timings");
                }
                v.to_string()
            };
            assert_eq!(strip(&a), strip(&b), "{request}");
        }
        // The in-place session did take the revision out, the default never.
        assert!(store.publish_stats(fast).unwrap().1 > 0);
        assert_eq!(store.publish_stats(plain).unwrap().1, 0);
    }

    /// One session's choice does not change another's: in one store, the write of the opted-in session takes the revision out and the
    /// default session's does not, and while the first is written the second is read without waiting.
    #[test]
    fn the_option_of_one_session_does_not_touch_another() {
        use std::sync::mpsc::channel;
        let store = SharedSessionStore::default();
        let (fast, _) = opened_as(&store, 60, Writes::InPlace);
        let (plain, _) = opened_as(&store, 60, Writes::Copy);
        let later = store.open();
        store.run(later, &script(60)[0]);
        // The first write after an import derives the structure and cannot be taken out (something else still holds it).
        for id in [fast, plain, later] {
            store.run(id, &change("w0"));
        }
        let taken = |id| store.publish_stats(id).unwrap().1;
        let base = taken(fast);
        for id in [fast, plain, later] {
            store.run(id, &change("w00"));
        }
        assert_eq!((taken(fast) - base, taken(plain), taken(later)), (1, 0, 0));
        let base = taken(fast);
        // A write of the opted-in session held open: the others answer at once, whatever it does.
        let (building_tx, building_rx) = channel();
        let (finish_tx, finish_rx) = channel::<()>();
        let store = &store;
        std::thread::scope(|scope| {
            let writer = scope.spawn(move || {
                store.with_session(fast, |_| {
                    building_tx.send(()).unwrap();
                    finish_rx.recv().unwrap();
                })
            });
            building_rx.recv().unwrap();
            let a = finishes(|| store.run(plain, NEIGHBOURS));
            assert!(a.contains("\"ok\":true"), "{a}");
            assert!(finishes(|| store.run(later, &change("w1"))).contains("\"ok\":true"));
            finish_tx.send(()).unwrap();
            writer.join().unwrap().unwrap();
        });
        // `with_session` counts as a write: it took the opted-in session's revision out, and nothing else's.
        assert_eq!((taken(fast) - base, taken(plain), taken(later)), (1, 0, 0));
        // Writes after it still follow each session's own choice.
        for id in [fast, plain, later] {
            store.run(id, &change("w9"));
        }
        assert_eq!((taken(fast) - base, taken(plain), taken(later)), (2, 0, 0));
    }

    /// With the option on, a reader that holds the revision makes the write copy (nothing is taken out), and the revision the reader
    /// holds is as it was; once it is gone the next write is in place again.
    #[test]
    fn a_held_reader_makes_an_opted_in_write_copy_and_keeps_its_revision() {
        let store = SharedSessionStore::default();
        let (id, mut alone) = opened_as(&store, 60, Writes::InPlace);
        store.run(id, &change("w0"));
        alone.run(&change("w0"));
        store.run(id, &change("w00"));
        alone.run(&change("w00"));
        // Builds the read cache into the published revision, so that the holder can read it without building.
        store.run(id, NEIGHBOURS);
        let taken = store.publish_stats(id).unwrap().1;
        let (held_before, held_after, placed, answer) = store
            .with_session_shared(id, |held| {
                let before = held.run_shared(NEIGHBOURS);
                let (placed, answer) = in_place(|| store.run(id, &change("w1")));
                (before, held.run_shared(NEIGHBOURS), placed, answer)
            })
            .unwrap();
        assert!(answer.contains("\"ok\":true"), "{answer}");
        assert!(!placed, "{answer}");
        assert_eq!(store.publish_stats(id).unwrap().1, taken);
        assert!(held_before.is_some());
        assert_eq!(held_before, held_after);
        alone.run(&change("w1"));
        assert_eq!(store.run(id, NEIGHBOURS), alone.run(NEIGHBOURS));
        assert_ne!(Some(store.run(id, NEIGHBOURS)), held_after);
        let (placed, answer) = in_place(|| store.run(id, &change("w2")));
        assert!(answer.contains("\"ok\":true") && placed, "{answer}");
        assert_eq!(store.publish_stats(id).unwrap().1, taken + 1);
    }

    /// With the option on, writes that fail after the take-out (a refusal of the in-place patch after its edit, and refusals
    /// found before it) leave the revision as it was: the session answers as before, and the next write goes through (in place
    /// again). Each such request takes the revision out and publishes the rolled-back content once (a count, not a change).
    #[test]
    fn a_failed_write_after_the_take_out_restores_the_revision() {
        let store = SharedSessionStore::default();
        let (id, mut alone) = opened_as(&store, 60, Writes::InPlace);
        store.run(id, &change("w0"));
        alone.run(&change("w0"));
        let before = store.run(id, NEIGHBOURS);
        let digest = store.run(id, r#"{"op":"digest"}"#);
        let (published, taken) = store.publish_stats(id).unwrap();
        // Failed after the in-place edit.
        crate::patch::refuse_next_in_place_after_edit();
        let refused = store.run(id, &change("w1"));
        assert!(refused.contains("\"ok\":false"), "{refused}");
        // Refused by validation.
        let bad_patch = r#"{"op":"change","scene":false,"patch":{"nodes":"nope"}}"#;
        let stale = r#"{"op":"patch","scene":false,"expectedRevision":12345,"patch":{"nodes":[{"id":"w7","kind":"service","label":"X"}]}}"#;
        for request in [bad_patch, stale] {
            assert_eq!(store.run(id, request), alone.run(request), "{request}");
        }
        assert_eq!(store.run(id, NEIGHBOURS), before);
        assert_eq!(store.run(id, r#"{"op":"digest"}"#), digest);
        let details = store.run(id, r#"{"op":"details","nodeId":"w1"}"#);
        assert!(details.contains("\"ok\":false"), "{details}");
        // Three writes failed (the forced refusal, `bad_patch`, `stale`): each took the revision out and published the rolled-back
        // content once.
        assert_eq!(store.publish_stats(id).unwrap(), (published + 3, taken + 3));
        // The next write works, in place, and gives what a lone session gives.
        let (placed, ok) = in_place(|| store.run(id, &change("w1")));
        assert!(placed, "{ok}");
        assert!(
            ok.contains("\"ok\":true") && ok.contains("\"sequence\":2"),
            "{ok}"
        );
        alone.run(&change("w1"));
        assert_eq!(store.run(id, NEIGHBOURS), alone.run(NEIGHBOURS));
    }

    /// With the option on and the revision taken out, a write that is cancelled through the cancel token (a `queryWrite` stops
    /// between rows) changes nothing: the session answers as before and the next write is in place again.
    #[cfg(feature = "query")]
    #[test]
    fn a_cancelled_write_after_the_take_out_restores_the_revision() {
        use crate::guard::{self, CancelFlag};
        let store = SharedSessionStore::default();
        let (id, mut alone) = opened_as(&store, 60, Writes::InPlace);
        store.run(id, &change("w0"));
        alone.run(&change("w0"));
        let before = store.run(id, NEIGHBOURS);
        let digest = store.run(id, r#"{"op":"digest"}"#);
        let (published, taken) = store.publish_stats(id).unwrap();
        let write = json!({"op": "queryWrite", "apply": true, "scene": false,
            "query": "MATCH (a {id: 'n1'}) CREATE (n:service {id: 'q1', label: 'Q'})-[:calls {id: 'eq1'}]->(a)"})
        .to_string();
        let flag: CancelFlag = Default::default();
        flag.store(true, std::sync::atomic::Ordering::Relaxed);
        let answer = guard::scope(Some(flag), || store.run(id, &write));
        assert!(answer.contains("\"ok\":false"), "{answer}");
        assert!(answer.contains("cancelled"), "{answer}");
        // The revision was taken out and put back as it was.
        assert_eq!(store.publish_stats(id).unwrap(), (published + 1, taken + 1));
        assert_eq!(store.run(id, NEIGHBOURS), before);
        assert_eq!(store.run(id, r#"{"op":"digest"}"#), digest);
        let details = store.run(id, r#"{"op":"details","nodeId":"q1"}"#);
        assert!(details.contains("\"ok\":false"), "{details}");
        // The next write works, in place, and gives what a lone session gives.
        let (placed, ok) = in_place(|| store.run(id, &change("w1")));
        assert!(placed && ok.contains("\"ok\":true"), "{ok}");
        alone.run(&change("w1"));
        assert_eq!(store.run(id, NEIGHBOURS), alone.run(NEIGHBOURS));
    }

    /// With the option on, a request that panics after the take-out closes the session as for the default: readers find it failed,
    /// no revision (least of all a half-edited one) is published, and the panic reaches the caller.
    #[test]
    fn a_panic_after_the_take_out_closes_an_opted_in_session() {
        let store = SharedSessionStore::default();
        let (id, _alone) = opened_as(&store, 60, Writes::InPlace);
        let other = store.open();
        store.run(id, &change("w0"));
        let session = Arc::clone(&store.book().open.get(&id).unwrap().session);
        let (published, taken) = store.publish_stats(id).unwrap();
        let out = std::cell::Cell::new(false);
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            store
                .with_session(id, |_| {
                    // The revision is out (the write took it) when the request dies.
                    out.set(session.published().building);
                    panic!("deliberate")
                })
                .ok();
        }));
        assert!(result.is_err());
        assert!(out.get(), "the revision was not out");
        {
            let p = session.published();
            assert_eq!((p.published, p.taken), (published, taken + 1));
            assert!(p.failed && p.revision.is_none() && !p.building);
        }
        // What a reader that held the handle meets: no revision.
        assert!(session.current().is_none());
        assert_eq!(store.ids(), vec![other]);
        assert_eq!(
            store.with_session(id, |_| ()).unwrap_err(),
            Missing::Unknown
        );
        assert!(store.run(id, NEIGHBOURS).contains("Unknown session"));
        assert!(store.run(other, &script(8)[0]).contains("\"ok\":true"));
    }

    /// Reads during writes of an opted-in session give the revision before a write or the one after it, never a mix, and a reader
    /// never goes back to an older one once it saw a newer one.
    #[test]
    fn reads_during_in_place_writes_see_whole_revisions_only() {
        use std::sync::atomic::AtomicBool;
        let store = SharedSessionStore::default();
        let (id, mut alone) = opened_as(&store, 60, Writes::InPlace);
        store.run(id, &change("w0"));
        alone.run(&change("w0"));
        // The answer after each write, from a lone session.
        let mut expected = vec![alone.run(NEIGHBOURS)];
        let writes: Vec<String> = (1..=12).map(|k| change(&format!("w{k}"))).collect();
        for w in &writes {
            alone.run(w);
            expected.push(alone.run(NEIGHBOURS));
        }
        let done = AtomicBool::new(false);
        let (store, expected, done) = (&store, &expected, &done);
        let seen: Vec<Vec<usize>> = std::thread::scope(|scope| {
            let readers: Vec<_> = (0..3)
                .map(|_| {
                    scope.spawn(move || {
                        let mut seen = Vec::new();
                        while !done.load(Ordering::Relaxed) {
                            let a = store.run(id, NEIGHBOURS);
                            let at = expected
                                .iter()
                                .position(|e| *e == a)
                                .unwrap_or_else(|| panic!("a mixed or wrong answer: {a}"));
                            seen.push(at);
                        }
                        seen
                    })
                })
                .collect();
            finishes(|| {
                for w in &writes {
                    let a = store.run(id, w);
                    assert!(a.contains("\"ok\":true"), "{a}");
                }
            });
            done.store(true, Ordering::Relaxed);
            readers.into_iter().map(|h| h.join().unwrap()).collect()
        });
        for reader in &seen {
            assert!(reader.windows(2).all(|w| w[0] <= w[1]), "{reader:?}");
        }
        assert_eq!(store.run(id, NEIGHBOURS), *expected.last().unwrap());
    }

    #[cfg(feature = "query")]
    #[test]
    fn a_query_write_with_a_sole_owner_takes_the_in_place_path() {
        let (store, id, mut alone) = opened_in_place(60);
        store.run(id, &change("w0"));
        alone.run(&change("w0"));
        let write = |k: usize| {
            json!({"op": "queryWrite", "apply": true, "scene": false,
                "query": format!("MATCH (a {{id: 'n1'}}) CREATE (n:service {{id: 'q{k}', label: 'Q'}})-[:calls {{id: 'eq{k}'}}]->(a)")})
            .to_string()
        };
        let (placed, answer) = in_place(|| store.run(id, &write(1)));
        assert!(answer.contains("\"applied\":true"), "{answer}");
        assert!(placed, "{answer}");
        alone.run(&write(1));
        assert_eq!(store.run(id, NEIGHBOURS), alone.run(NEIGHBOURS));
    }

    // ---- ADR 0054, S0: pinned reads, weight of a kept revision by part, eviction ----------------------------------------------

    /// A session of `n` nodes on chunks (the whole graph held in chunks, 1,024 nodes and 2,048 edges each), its first views done.
    fn chunked_store(
        n: usize,
        keep: usize,
        bytes: usize,
    ) -> (SharedSessionStore, u64, EngineSession) {
        crate::engine_session::set_chunk_after_for_tests(0);
        let (store, id, mut alone) = opened(n);
        store.set_revision_budget(RevisionBudget { count: keep, bytes });
        let warm = r#"{"op":"patch","scene":false,"layout":"now","patch":{"nodes":[{"id":"warm","kind":"service","label":"W","parentId":null}]}}"#;
        assert!(store.run(id, warm).contains("\"ok\":true"));
        alone.run(warm);
        (store, id, alone)
    }

    fn revision_of(store: &SharedSessionStore, id: u64) -> u64 {
        let a: Value =
            serde_json::from_str(&store.run(id, r#"{"op":"exportRows","limit":3}"#)).unwrap();
        a["revision"].as_u64().unwrap()
    }

    /// The reads that name a revision, for the revision `r` and a cursor made at it.
    fn pinned_reads(r: u64, cursor: &str) -> Vec<String> {
        vec![
            format!(r#"{{"op":"exportRows","limit":7,"expectedRevision":{r}}}"#),
            format!(r#"{{"op":"exportRows","limit":50,"cursor":"{cursor}"}}"#),
            format!(r#"{{"op":"diffRows","limit":20,"expectedRevision":{r}}}"#),
        ]
    }

    fn cursor_at(store: &SharedSessionStore, id: u64) -> String {
        let a: Value =
            serde_json::from_str(&store.run(id, r#"{"op":"exportRows","limit":2}"#)).unwrap();
        a["next"].as_str().unwrap().to_string()
    }

    /// S0 (1), acceptance: a read pinned to a revision (`expectedRevision`, a row cursor) answers from it, byte for byte as the same
    /// read issued serially at that revision, whatever writes follow and while other threads read it at the same time.
    #[test]
    fn a_pinned_read_answers_as_serially_at_its_revision_while_writes_go_on() {
        let (store, id, mut alone) = chunked_store(60, 16, usize::MAX);
        let mut pinned: Vec<(u64, Vec<String>, Vec<String>)> = Vec::new();
        let at = |store: &SharedSessionStore,
                  alone: &mut EngineSession,
                  pinned: &mut Vec<(u64, Vec<String>, Vec<String>)>| {
            let (r, c) = (revision_of(store, id), cursor_at(store, id));
            let reads = pinned_reads(r, &c);
            // The serial answers at this revision (`alone` stands at it).
            let serial: Vec<String> = reads.iter().map(|q| alone.run(q)).collect();
            assert!(
                serial.iter().all(|a| a.contains("\"ok\":true")),
                "{serial:?}"
            );
            pinned.push((r, reads, serial));
        };
        at(&store, &mut alone, &mut pinned);
        for k in 0..6 {
            let w = deferred(&format!("w{k}"));
            assert!(store.run(id, &w).contains("\"ok\":true"));
            alone.run(&w);
            at(&store, &mut alone, &mut pinned);
        }
        assert!(
            pinned.windows(2).all(|p| p[0].0 < p[1].0),
            "every write moves the revision"
        );
        // More writes now, while threads read every pinned revision over and over: each answer is the serial one of its revision.
        let done = std::sync::atomic::AtomicBool::new(false);
        let pinned = &pinned;
        let (store_ref, done_ref) = (&store, &done);
        std::thread::scope(|scope| {
            let readers: Vec<_> = (0..4)
                .map(|t| {
                    scope.spawn(move || {
                        let mut rounds = 0;
                        while !done_ref.load(Ordering::Acquire) || rounds < 3 {
                            for (i, (r, reads, serial)) in pinned.iter().enumerate() {
                                if (i + t) % 2 == 0 {
                                    for (q, want) in reads.iter().zip(serial) {
                                        assert_eq!(
                                            &store_ref.run(id, q),
                                            want,
                                            "revision {r}: {q}"
                                        );
                                    }
                                }
                            }
                            rounds += 1;
                        }
                    })
                })
                .collect();
            for k in 6..12 {
                let a = finishes(|| store_ref.run(id, &deferred(&format!("w{k}"))));
                assert!(a.contains("\"ok\":true"), "{a}");
            }
            done_ref.store(true, Ordering::Release);
            for r in readers {
                r.join().unwrap();
            }
        });
        assert_eq!(store.exclusive_reads(), 0);
        // After the writes, every pinned revision answers as it did serially.
        for (r, reads, serial) in pinned.iter() {
            for (q, want) in reads.iter().zip(serial) {
                assert_eq!(&store.run(id, q), want, "revision {r}: {q}");
            }
        }
        crate::engine_session::set_chunk_after_for_tests(4);
    }

    /// S0 (3) and the refusal: over the count the oldest unpinned revision is evicted and the write's answer says which; a read of
    /// an evicted or never-held revision is refused with its number and never answered from a newer one.
    #[test]
    fn over_the_budget_the_oldest_unpinned_revision_is_evicted_and_reported() {
        let (store, id, _alone) = chunked_store(60, 2, usize::MAX);
        let mut revisions = vec![revision_of(&store, id)];
        let mut reported = Vec::new();
        for k in 0..5 {
            let a = store.run(id, &deferred(&format!("w{k}")));
            let v: Value = serde_json::from_str(&a).unwrap();
            assert_eq!(v["ok"], true, "{a}");
            if let Some(gone) = v.get("evictedRevisions") {
                reported.extend(gone.as_array().unwrap().iter().map(|n| n.as_u64().unwrap()));
            }
            revisions.push(revision_of(&store, id));
        }
        let published = *revisions.last().unwrap();
        let kept: Vec<u64> = store
            .kept_revisions(id)
            .unwrap()
            .iter()
            .map(|k| k.0)
            .collect();
        // Two kept (the newest replaced ones), the others evicted in order, oldest first.
        assert_eq!(kept, vec![revisions[4], revisions[3]], "{revisions:?}");
        // Oldest first, and only revisions that are neither kept nor published (the writes before the loop may have evicted too).
        assert!(reported.windows(2).all(|p| p[0] < p[1]), "{reported:?}");
        assert!(
            reported
                .iter()
                .all(|r| !kept.contains(r) && *r != published),
            "{reported:?}"
        );
        assert!(
            revisions[..revisions.len() - 3]
                .iter()
                .all(|r| reported.contains(r)),
            "{reported:?} {revisions:?}"
        );
        for gone in &reported {
            let a: Value = serde_json::from_str(&store.run(
                id,
                &format!(r#"{{"op":"exportRows","expectedRevision":{gone}}}"#),
            ))
            .unwrap();
            assert_eq!(a["ok"], false, "{a}");
            assert_eq!(a["revision"], *gone, "{a}");
            assert_eq!(a["publishedRevision"], published, "{a}");
            assert!(
                a["message"].as_str().unwrap().contains(&gone.to_string()),
                "{a}"
            );
            assert!(a.get("rows").is_none() && a.get("base").is_none(), "{a}");
        }
        // Never held: a number ahead of the published revision.
        let ahead = published + 10;
        let a = store.run(
            id,
            &format!(r#"{{"op":"exportRows","expectedRevision":{ahead}}}"#),
        );
        assert!(
            a.contains("\"ok\":false") && a.contains(&format!("\"revision\":{ahead}")),
            "{a}"
        );
        // A kept one still answers.
        let a = store.run(
            id,
            &format!(r#"{{"op":"exportRows","expectedRevision":{}}}"#, kept[1]),
        );
        assert!(a.contains("\"ok\":true"), "{a}");
        crate::engine_session::set_chunk_after_for_tests(4);
    }

    /// A revision a reader holds is pinned: it is not evicted, the oldest unpinned one goes instead.
    #[test]
    fn a_revision_a_reader_holds_is_not_evicted() {
        let (store, id, _alone) = chunked_store(60, 1, usize::MAX);
        let first = revision_of(&store, id);
        let mut evicted = Vec::new();
        store
            .with_session_shared(id, |_held| {
                for k in 0..3 {
                    let a: Value =
                        serde_json::from_str(&store.run(id, &deferred(&format!("w{k}")))).unwrap();
                    if let Some(gone) = a.get("evictedRevisions") {
                        evicted
                            .extend(gone.as_array().unwrap().iter().map(|n| n.as_u64().unwrap()));
                    }
                }
                // The held revision is the first one; it stays in the list while the reader holds it.
                let kept: Vec<u64> = store
                    .kept_revisions(id)
                    .unwrap()
                    .iter()
                    .map(|k| k.0)
                    .collect();
                assert!(kept.contains(&first), "{kept:?} {evicted:?}");
                assert!(!evicted.contains(&first), "{evicted:?}");
            })
            .unwrap();
        crate::engine_session::set_chunk_after_for_tests(4);
    }

    /// S0 (2): the weight of a kept revision is what it does not share with the published one, by part. A small write leaves one
    /// chunk of each list unshared; a write that changes every node leaves all node chunks; the flat form a reader made of the
    /// held revision counts as its own part.
    #[test]
    fn a_kept_revision_weighs_what_it_does_not_share_by_part() {
        use arqlet_model::chunked::{EDGE_CHUNK, NODE_CHUNK};
        let n = 3 * NODE_CHUNK; // three node chunks, two edge chunks
        let (store, id, _alone) = chunked_store(n, 4, usize::MAX);
        // A small write: the last chunks of both lists are copied, the others shared.
        assert!(store.run(id, &deferred("w0")).contains("\"ok\":true"));
        let small = store.kept_revisions(id).unwrap()[0].2;
        let node_chunk = (NODE_CHUNK * std::mem::size_of::<arqlet_model::Node>()) as u64;
        let edge_chunk = (EDGE_CHUNK * std::mem::size_of::<arqlet_model::Edge>()) as u64;
        assert!(small.chunks >= node_chunk + edge_chunk, "{small:?}");
        assert!(small.chunks < 2 * (node_chunk + edge_chunk), "{small:?}");
        assert_eq!(small.flat, 0, "{small:?}");
        assert_eq!(small.dense, 0, "{small:?}");
        assert!(small.tails > 0, "{small:?}");
        let (whole, _) = store
            .with_session(id, |s| {
                crate::memory::source_graph(s.snapshot_ref().unwrap().full_graph.as_ref().unwrap())
            })
            .unwrap();
        assert!(small.total() < whole as u64 / 2, "{small:?} of {whole}");
        // A large write: every node changes, so no node chunk is shared with what comes after.
        let changes: Vec<String> = (0..n)
            .map(|i| format!(r#"{{"id":"n{i}","label":"Changed {i}"}}"#))
            .collect();
        let big = format!(
            r#"{{"op":"patch","scene":false,"layout":"defer","patch":{{"changeNodes":[{}]}}}}"#,
            changes.join(",")
        );
        let a = store.run(id, &big);
        assert!(a.contains("\"ok\":true"), "{a}");
        let kept = store.kept_revisions(id).unwrap();
        // Newest first: the revision before the large write, then the one before the small write (now beside a published revision
        // that shares fewer chunks with it).
        assert!(kept[0].2.chunks >= 3 * node_chunk, "{:?}", kept[0].2);
        assert!(kept[1].2.chunks >= 3 * node_chunk, "{:?}", kept[1].2);
        assert!(kept[0].2.chunks > small.chunks);
        crate::engine_session::set_chunk_after_for_tests(4);
    }

    /// S0 (2), the flat form of a flat session: the lists are weighed as flat entries beyond what they share with the published one.
    #[test]
    fn a_kept_revision_of_a_flat_session_weighs_its_unshared_entries() {
        // A limit above the size leaves nothing out: the whole graph is the session's flat graph.
        let store = SharedSessionStore::default();
        let id = store.open();
        let imported = store.run(
            id,
            &format!(r#"{{"op":"import","graph":{},"limit":10000}}"#, graph(400)),
        );
        assert!(
            imported.contains("\"ok\":true"),
            "{}",
            &imported[..imported.len().min(300)]
        );
        store.set_revision_budget(RevisionBudget {
            count: 4,
            bytes: usize::MAX,
        });
        let a = store.run(id, &change("w0"));
        assert!(a.contains("\"ok\":true"), "{}", &a[..a.len().min(300)]);
        let a = store.run(id, &change("w1"));
        assert!(a.contains("\"ok\":true"), "{a}");
        let kept = store.kept_revisions(id).unwrap();
        assert_eq!(kept.len(), 2);
        for k in &kept {
            assert_eq!(k.2.chunks, 0, "{:?}", k.2);
            assert!(k.2.flat > 0, "{:?}", k.2);
        }
    }

    /// With no budget (the default) nothing is kept, nothing is added to an answer, and a stale read is refused as ever.
    #[test]
    fn by_default_no_revision_is_kept() {
        let (store, id, mut alone) = opened(30);
        let r = revision_of(&store, id);
        alone.run(r#"{"op":"exportRows","limit":3}"#);
        let w = change("w1");
        let (a, b) = (store.run(id, &w), alone.run(&w));
        assert!(!a.contains("evictedRevisions"), "{a}");
        assert_eq!(a.contains("\"ok\":true"), b.contains("\"ok\":true"));
        assert!(store.kept_revisions(id).unwrap().is_empty());
        let stale = format!(r#"{{"op":"exportRows","expectedRevision":{r}}}"#);
        assert_eq!(store.run(id, &stale), alone.run(&stale));
    }

    /// S0 (1) with a content pin: `expectedContentRevision` names a kept revision of the payload.
    #[test]
    fn a_content_pin_answers_from_the_kept_revision() {
        let (store, id, mut alone) = opened(30);
        store.set_revision_budget(RevisionBudget {
            count: 4,
            bytes: usize::MAX,
        });
        let set =
            |o: &str| format!(r#"{{"op":"payload","set":{{"nodes":{{"n1":{{"owner":"{o}"}}}}}}}}"#);
        for r in [set("Ada"), set("Bob")] {
            store.run(id, &r);
            alone.run(&r);
        }
        let now: Value = serde_json::from_str(&store.run(id, r#"{"op":"content"}"#)).unwrap();
        let at = now["revision"]
            .as_u64()
            .or(now["contentRevision"].as_u64())
            .unwrap_or_else(|| panic!("{now}"));
        let pin = format!(r#"{{"op":"content","expectedContentRevision":{at}}}"#);
        let serial = alone.run(&pin);
        assert!(serial.contains("\"ok\":true"), "{serial}");
        store.run(id, &set("Cy"));
        alone.run(&set("Cy"));
        assert_eq!(store.run(id, &pin), serial);
        assert!(alone.run(&pin).contains("stale"));
    }

    /// S0 (1), measurement (`cargo test --release -p arqlet-runtime --lib -- --ignored --nocapture pinned_readers`): the wall time
    /// of a write alone and with eight threads reading a pinned revision as hard as they can (`diffRows`, `exportRows`). The
    /// readers hold no lock the writer needs, so the difference is what the processor and memory bandwidth cost. The graph size is
    /// `ARQLET_S0_NODES` (default 200,000); the factor the run must not exceed is `ARQLET_S0_FACTOR` (default 3).
    #[test]
    #[ignore = "a measurement, run in release on an idle machine"]
    fn pinned_readers_do_not_slow_a_write() {
        use std::time::Instant;
        let n: usize = std::env::var("ARQLET_S0_NODES")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(200_000);
        let factor: f64 = std::env::var("ARQLET_S0_FACTOR")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(3.0);
        crate::engine_session::set_chunk_after_for_tests(0);
        let (store, id, _alone) = opened(n);
        store.set_revision_budget(RevisionBudget {
            count: 64,
            bytes: usize::MAX,
        });
        let warm = r#"{"op":"patch","scene":false,"layout":"now","patch":{"nodes":[{"id":"warm","kind":"service","label":"W","parentId":null}]}}"#;
        store.run(id, warm);
        let pinned = revision_of(&store, id);
        let heavy = [
            format!(r#"{{"op":"diffRows","limit":1000,"expectedRevision":{pinned}}}"#),
            format!(r#"{{"op":"exportRows","limit":1000,"expectedRevision":{pinned}}}"#),
        ];
        // Reads first, to make every cache a read makes, so that the readers do the same work all along.
        let want: Vec<String> = heavy.iter().map(|q| store.run(id, q)).collect();
        let median = |mut v: Vec<f64>| {
            v.sort_by(|a, b| a.partial_cmp(b).unwrap());
            v[v.len() / 2]
        };
        let round = |from: usize| -> Vec<f64> {
            (from..from + 15)
                .map(|k| {
                    let t = Instant::now();
                    let a = store.run(id, &deferred(&format!("m{k}")));
                    assert!(a.contains("\"ok\":true"), "{a}");
                    t.elapsed().as_secs_f64() * 1e3
                })
                .collect()
        };
        round(1000); // warm-up
        let alone = round(2000);
        let done = std::sync::atomic::AtomicBool::new(false);
        let reads = std::sync::atomic::AtomicUsize::new(0);
        let loaded = std::thread::scope(|scope| {
            let readers: Vec<_> = (0..8)
                .map(|t| {
                    let (store, done, reads, heavy, want) = (&store, &done, &reads, &heavy, &want);
                    scope.spawn(move || {
                        let mut i = t;
                        while !done.load(Ordering::Acquire) {
                            let a = store.run(id, &heavy[i % heavy.len()]);
                            assert_eq!(a, want[i % heavy.len()]);
                            reads.fetch_add(1, Ordering::Relaxed);
                            i += 1;
                        }
                    })
                })
                .collect();
            std::thread::sleep(std::time::Duration::from_millis(300));
            let loaded = round(3000);
            done.store(true, Ordering::Release);
            for r in readers {
                r.join().unwrap();
            }
            loaded
        });
        let (a, l) = (median(alone.clone()), median(loaded.clone()));
        println!(
            "nodes {n}: write alone median {a:.2} ms (min {:.2}, max {:.2}); with 8 pinned heavy readers median {l:.2} ms (min {:.2}, max {:.2}); factor {:.2}; {} pinned reads answered meanwhile; cores {}",
            alone.iter().cloned().fold(f64::MAX, f64::min),
            alone.iter().cloned().fold(0.0, f64::max),
            loaded.iter().cloned().fold(f64::MAX, f64::min),
            loaded.iter().cloned().fold(0.0, f64::max),
            l / a,
            reads.load(Ordering::Relaxed),
            std::thread::available_parallelism().map_or(0, |c| c.get()),
        );
        assert!(l <= a * factor, "factor {} over {factor}", l / a);
        crate::engine_session::set_chunk_after_for_tests(4);
    }

    // ---- review of #874 ----------------------------------------------------------------------------------------------------

    /// Rust decides what a pinned read is: a request `is_shared_read` refuses (`timings`, a write, a scene) is not pinned, so that
    /// the loader makes the next write wait for it.
    #[test]
    fn only_what_the_engine_takes_for_a_shared_read_is_pinned() {
        let (store, id, _alone) = opened(30);
        let timed = r#"{"op":"query","query":"RETURN 1","timings":true}"#;
        assert!(store.pin_read(id, timed).is_none());
        assert!(store.pin_read(id, r#"{"op":"scene"}"#).is_none());
        assert!(store.pin_read(id, &change("x")).is_none());
        assert!(store.pin_read(id, NEIGHBOURS).is_some());
    }

    /// A pinned read answers from the revision it pinned or is refused with its number, whatever is published meanwhile: never
    /// from the newer one, and never by running again against the session.
    #[test]
    fn a_pinned_read_is_answered_at_its_revision_never_from_a_newer_one() {
        let (store, id, mut alone) = opened(60);
        let serial = alone.run(NEIGHBOURS);
        let pinned = store.pin_read(id, NEIGHBOURS).unwrap();
        let w = r#"{"op":"patch","scene":false,"patch":{"nodes":[{"id":"extra","kind":"service","label":"Extra"}],"edges":[{"id":"ex","kind":"calls","source":"n1","target":"extra"}]}}"#;
        assert!(store.run(id, w).contains("\"ok\":true"));
        alone.run(w);
        let newer = alone.run(NEIGHBOURS);
        assert_ne!(serial, newer);
        let a = store.run_at(id, &pinned, NEIGHBOURS);
        assert_ne!(a, newer, "answered from the newer revision");
        assert!(
            a == serial || (a.contains("superseded") && a.contains("\"revision\":")),
            "{a}"
        );
    }

    /// With no budget a revision a reader holds is the reader's alone: nothing is kept in the session's list, so nothing is counted
    /// or evicted for it.
    #[test]
    fn with_no_budget_a_pinned_reader_leaves_nothing_in_the_list() {
        let (store, id, _alone) = opened(30);
        let pinned = store.pin_read(id, NEIGHBOURS).unwrap();
        assert!(store.run(id, &change("w1")).contains("\"ok\":true"));
        assert!(store.run(id, &change("w2")).contains("\"ok\":true"));
        assert!(store.kept_revisions(id).unwrap().is_empty());
        drop(pinned);
    }

    /// With a budget a revision is released when its last pin ends, and the next write's answer reports it; when every kept revision
    /// is pinned and the budget is over, the write's answer says so.
    #[test]
    fn a_pin_that_ends_releases_its_revision_and_all_pinned_over_budget_is_reported() {
        let (store, id, _alone) = chunked_store(60, 1, usize::MAX);
        let rows = r#"{"op":"exportRows","limit":3}"#;
        let first = revision_of(&store, id);
        let pa = store.pin_read(id, rows).unwrap();
        assert!(store.run(id, &deferred("w0")).contains("\"ok\":true"));
        let second = revision_of(&store, id);
        let pb = store.pin_read(id, rows).unwrap();
        let a: Value = serde_json::from_str(&store.run(id, &deferred("w1"))).unwrap();
        // Two kept, both pinned, over the count of one: nothing can go, and the answer says so.
        assert_eq!(a["overBudget"]["revisions"], 2, "{a}");
        assert!(a["overBudget"]["bytes"].as_u64().unwrap() > 0, "{a}");
        assert!(a.get("evictedRevisions").is_none(), "{a}");
        // The first pin ends: its revision goes at once, and the next write says so.
        drop(pa);
        let kept: Vec<u64> = store
            .kept_revisions(id)
            .unwrap()
            .iter()
            .map(|k| k.0)
            .collect();
        assert_eq!(kept, vec![second], "{first} {kept:?}");
        drop(pb);
        let a: Value = serde_json::from_str(&store.run(id, &deferred("w2"))).unwrap();
        let gone: Vec<u64> = a["evictedRevisions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| n.as_u64().unwrap())
            .collect();
        assert!(gone.contains(&first), "{a}");
        crate::engine_session::set_chunk_after_for_tests(4);
    }

    /// While a write edits the session in place (no revision to read), a read that names a revision is refused with its number: it
    /// neither waits nor answers from what the write publishes.
    #[test]
    fn a_named_read_is_refused_by_number_while_no_revision_is_published() {
        let (store, id, _alone) = chunked_store(60, 4, usize::MAX);
        let r = revision_of(&store, id);
        let session = Arc::clone(&store.book().open.get(&id).unwrap().session);
        let saved = {
            let mut p = session.published();
            p.building = true;
            p.revision.take()
        };
        let a = finishes(|| {
            store.run(
                id,
                &format!(r#"{{"op":"exportRows","expectedRevision":{r}}}"#),
            )
        });
        {
            let mut p = session.published();
            p.building = false;
            p.revision = saved;
        }
        assert!(
            a.contains("\"ok\":false") && a.contains(&format!("\"revision\":{r}")),
            "{a}"
        );
        crate::engine_session::set_chunk_after_for_tests(4);
    }

    /// A read that names a kept revision is pinned to it (not to the published one), so that the node path answers it from there.
    #[test]
    fn a_pinned_read_that_names_a_kept_revision_is_answered_from_it() {
        let (store, id, mut alone) = chunked_store(60, 4, usize::MAX);
        let r = revision_of(&store, id);
        let read = format!(r#"{{"op":"exportRows","limit":7,"expectedRevision":{r}}}"#);
        alone.run(r#"{"op":"exportRows","limit":3}"#);
        let serial = alone.run(&read);
        assert!(store.run(id, &deferred("w0")).contains("\"ok\":true"));
        let pinned = store
            .pin_read(id, &read)
            .expect("a kept revision is pinned");
        assert_eq!(pinned.revision(), r);
        assert_eq!(store.run_at(id, &pinned, &read), serial);
        // One that is not kept is not pinned: `run` refuses it by number.
        let gone = format!(r#"{{"op":"exportRows","expectedRevision":{}}}"#, r + 1000);
        assert!(store.pin_read(id, &gone).is_none());
        crate::engine_session::set_chunk_after_for_tests(4);
    }
}
