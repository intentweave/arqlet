//! Provisional (#836, ADR 0049 section 5a): the session form of `openOverlay`, an overlay delivered in pieces, and the refresh of an
//! overlay to a newer revision.
//!
//! This is the precomputed layer of the whole model (#650), held by a session so that the host does not send it, or the blocks it
//! has loaded, with every request. It is not the overlay of #708 (`overlayAdd`), which shows hidden aspects of the drawing on screen.
//!
//! - `openOverlay` with `open: true` and an `overlay` begins to hold that overlay; `openOverlay` with no `overlay` continues on the
//!   held one: the blocks of the request are added to the held ones, `expand` names the groups to open (absent: the groups that were
//!   open; `[]`: none). The answer is the stateless answer, plus `held: {revision, expand}`.
//! - **Staging.** An `open` or a `refreshOverlay` is **staged** until its demand loop completes: while blocks are still demanded,
//!   the overlay that was held stays the one that answers, and nothing of the staged one is visible. The loop is continued by a
//!   request with no `overlay` and a `round` above 0 (what the demand's answer says to send); a request without `round` is answered
//!   from the held overlay, and abandoning the loop leaves the held overlay exactly as it was (the staged one stays until another
//!   open or refresh replaces it, or the loop is finished). The first `ok` answer of the loop makes the staged overlay the held one.
//!   A refused request (stale, block mismatch, bad overlay) changes neither.
//! - `overlayPiece` delivers an overlay in pieces: `{revision, cursor, nodes?, links?, done?, restart?}`. The cursor is the number
//!   of items (nodes and links) the engine has received: the first piece has none (or 0), every answer states the next cursor
//!   (`cursor`, `received`), and a piece that does not carry it is refused (`cursor`, with `expected`) and applies nothing. A
//!   piece of another revision than the delivery began at is `stale`. The piece marked `done` ends the delivery; the whole
//!   overlay is then checked as `openOverlay` checks it, and a refusal drops the delivery. `restart: true` (cursor 0) drops the
//!   delivery on its way and begins another, after the same checks as a first piece (a refused restart changes nothing). While a
//!   delivery is on its way the held overlay (if any) stays the one that answers. An overlay that is not newer than the newest
//!   revision the session has (held, or staged by a refresh) is `stale`: at its first piece and again at `done`. A delivery that
//!   ends installs the overlay at once (it needs no blocks first).
//! - `refreshOverlay` stages a newer overlay (`overlay`, whole): the revisions must be integers and the new one greater than the
//!   held one (else `stale` naming it; nothing changes). It drops a delivery on its way (that one is for an older revision now).
//!   When it completes the held blocks are gone (they are of the older revision), the groups that were open and are still groups
//!   stay open (the others are reported as `expandDropped`), and the answers of the loop say `refreshed: {from, to}`. A delivery
//!   that ends on a held overlay is a refresh the same way (its answer, and the next `ok` answer, say `refreshed`).
//!
//! Stale answers: a request for another revision than the overlay it is answered from, and blocks of another revision, are `stale`
//! (with `storeRevision`) and apply nothing.
//!
//! The session counts the held overlay, the held and staged blocks and a delivery in its byte model (`bytes`): a session with a
//! cap (`maxBytes`) refuses a request that would grow past it with `tooLarge`, as every growing request, and keeps its state. An
//! `import` or a `load` ends all of it (the overlay is a layer over a model; a session that starts another has none).
//!
//! Blocks are held by key (kind, ids, revision and whether they state payload): a block sent again is not held twice, and one with
//! a key that is held is taken to be the one held (a host that sends different content under the same key is not detected).
use super::evict::text_len;
use super::*;

/// What a session holds of overlays.
#[derive(Clone, Default)]
pub struct OverlaySession {
    held: Option<Held>,
    /// The overlay an `open` or a `refreshOverlay` is loading blocks for.
    staged: Option<Held>,
    delivery: Option<Delivery>,
    /// What the next `ok` answer says of a delivery that refreshed the held overlay.
    note: Option<Value>,
}

#[derive(Clone, Default)]
struct Held {
    overlay: Value,
    revision: Value,
    blocks: Vec<Value>,
    keys: BTreeSet<String>,
    expand: Vec<String>,
    /// A staged refresh: what its answers say (`refreshed`, `expandDropped`).
    note: Option<Value>,
    bytes: u64,
}

/// A delivery in pieces: the items received so far, in order of arrival.
#[derive(Clone)]
struct Delivery {
    revision: Value,
    nodes: Vec<Value>,
    links: Option<Vec<Value>>,
    bytes: u64,
}

impl Delivery {
    fn cursor(&self) -> usize {
        self.nodes.len() + self.links.as_ref().map_or(0, Vec::len)
    }
}

/// The key a block is held by.
fn key(b: &Value) -> String {
    format!(
        "{}|{}|{}|{}",
        b["on"],
        b["ids"],
        b["revision"],
        b["payload"].is_object()
    )
}

impl OverlaySession {
    /// What the session holds, in the portable model of the byte cap (the length of the JSON text of each part).
    pub(crate) fn bytes(&self) -> u64 {
        self.held.as_ref().map_or(0, |h| h.bytes)
            + self.staged.as_ref().map_or(0, |h| h.bytes)
            + self.delivery.as_ref().map_or(0, |d| d.bytes)
    }

    /// Ends everything held (an `import` or a `load` starts another model).
    pub(crate) fn clear(&mut self) {
        *self = Self::default();
    }

    /// Answers the request if it is one of the session form; `None` leaves it to the stateless handling. `cap` is the session's
    /// byte cap and what it holds now (`None`: no cap).
    pub fn handle(&mut self, v: &Value, cap: Option<(u64, u64)>) -> Option<Value> {
        let overlay_given = v.get("overlay").is_some_and(|o| !o.is_null());
        let op = v["op"].as_str()?;
        if !matches!(op, "openOverlay" | "refreshOverlay" | "overlayPiece") {
            return None;
        }
        if op == "openOverlay" && !overlay_given && v["open"].as_bool() != Some(true) {
            return Some(self.go_on(v, cap));
        }
        Some(match op {
            "openOverlay" => self.open(v, cap),
            "refreshOverlay" => self.refresh(v, cap),
            _ => self.piece(v, cap),
        })
    }

    fn fits(cap: Option<(u64, u64)>, growth: u64) -> Result<(), Value> {
        match cap {
            Some((cap, held)) if held + growth > cap && growth > 0 => {
                Err(crate::cap::refusal(held + growth, cap, held))
            }
            _ => Ok(()),
        }
    }

    fn open(&mut self, v: &Value, cap: Option<(u64, u64)>) -> Value {
        if !v.get("overlay").is_some_and(|o| !o.is_null()) {
            return refusal("overlay", "open: true needs the overlay".into());
        }
        let (revision, _) = match lens_overlay::describe(&v["overlay"]) {
            Ok(d) => d,
            Err(e) => return e,
        };
        let blocks_len = v.get("blocks").map_or(0, text_len);
        if let Err(e) = Self::fits(cap, text_len(&v["overlay"]) + blocks_len) {
            return e;
        }
        let staged = Held {
            overlay: v["overlay"].clone(),
            revision,
            bytes: text_len(&v["overlay"]),
            ..Held::default()
        };
        self.stage(staged, v)
    }

    /// Runs the request on a new staged state: an `ok` makes it the held one, a demand keeps it staged, a refusal drops it.
    fn stage(&mut self, mut staged: Held, v: &Value) -> Value {
        let (mut answer, accepted) = run_on(&mut staged, v);
        if answer["ok"] == true {
            self.commit(staged, &mut answer);
        } else if accepted {
            self.delivery = None;
            self.staged = Some(staged);
        }
        answer
    }

    fn commit(&mut self, mut state: Held, answer: &mut Value) {
        if let Some(Value::Object(note)) = state.note.take() {
            for (k, n) in note {
                answer[k.as_str()] = n;
            }
        }
        answer["held"] = json!({"revision": state.revision, "expand": state.expand});
        self.held = Some(state);
        self.staged = None;
        self.delivery = None;
        self.note = None;
    }

    /// A request with no overlay: the continuation of a staged loop (a `round` above 0), or the held overlay.
    fn go_on(&mut self, v: &Value, cap: Option<(u64, u64)>) -> Value {
        let continuing = self.staged.is_some() && v["round"].as_u64().unwrap_or(0) > 0;
        let target = if continuing { &self.staged } else { &self.held };
        let Some(target) = target else {
            return match &self.delivery {
                Some(d) => refusal(
                    "overlay",
                    format!(
                        "no overlay is held: one is being delivered (cursor {}); finish it with overlayPiece done",
                        d.cursor()
                    ),
                ),
                None => refusal(
                    "overlay",
                    "no overlay is held (openOverlay with open: true and an overlay, or overlayPiece)".into(),
                ),
            };
        };
        let fresh_bytes: u64 = v
            .get("blocks")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|b| !target.keys.contains(&key(b)))
            .map(text_len)
            .sum();
        if let Err(e) = Self::fits(cap, fresh_bytes) {
            return e;
        }
        if continuing {
            let mut staged = self.staged.take().expect("checked above");
            let (mut answer, _) = run_on(&mut staged, v);
            if answer["ok"] == true {
                self.commit(staged, &mut answer);
            } else {
                self.staged = Some(staged);
            }
            return answer;
        }
        let held = self.held.as_mut().expect("checked above");
        let (mut answer, _) = run_on(held, v);
        if answer["ok"] == true {
            answer["held"] = json!({"revision": held.revision, "expand": held.expand});
            if let Some(Value::Object(note)) = self.note.take() {
                for (k, n) in note {
                    answer[k.as_str()] = n;
                }
            }
        } else if answer["error"] == "demand" {
            if let Some(Value::Object(note)) = &self.note {
                for (k, n) in note {
                    answer[k.as_str()] = n.clone();
                }
            }
        }
        answer
    }

    fn refresh(&mut self, v: &Value, cap: Option<(u64, u64)>) -> Value {
        let Some(held) = &self.held else {
            return refusal("overlay", "no overlay is held to refresh".into());
        };
        if !v.get("overlay").is_some_and(|o| !o.is_null()) {
            return refusal("overlay", "refreshOverlay needs the newer overlay".into());
        }
        let (revision, has_children) = match lens_overlay::describe(&v["overlay"]) {
            Ok(d) => d,
            Err(e) => return e,
        };
        if let Err(e) = newer(&held.revision, &revision) {
            return e;
        }
        if let Err(e) = Self::fits(
            cap,
            text_len(&v["overlay"]) + v.get("blocks").map_or(0, text_len),
        ) {
            return e;
        }
        let (kept, dropped) = carry(&held.expand, &has_children);
        let mut note = json!({"refreshed": {"from": held.revision, "to": revision}});
        if !dropped.is_empty() {
            note["expandDropped"] = json!(dropped);
        }
        let staged = Held {
            overlay: v["overlay"].clone(),
            revision,
            expand: kept,
            note: Some(note),
            bytes: text_len(&v["overlay"]),
            ..Held::default()
        };
        self.stage(staged, v)
    }

    fn piece(&mut self, v: &Value, cap: Option<(u64, u64)>) -> Value {
        let revision = v.get("revision").cloned().unwrap_or(Value::Null);
        if revision.is_null() {
            return refusal(
                "overlay",
                "a piece needs the revision of its overlay".into(),
            );
        }
        let cursor = match v.get("cursor").filter(|c| !c.is_null()) {
            None => 0,
            Some(c) => match c.as_u64() {
                Some(c) => c,
                None => {
                    return refusal(
                        "cursor",
                        "the cursor is the number of items received".into(),
                    )
                }
            },
        };
        let nodes = match list_of(v, "nodes") {
            Ok(l) => l,
            Err(e) => return e,
        };
        let links = match list_of(v, "links") {
            Ok(l) => l,
            Err(e) => return e,
        };
        let done = v["done"].as_bool() == Some(true);
        // The newest revision the session has: a delivery must be newer than it.
        let latest = self
            .staged
            .as_ref()
            .or(self.held.as_ref())
            .map(|h| h.revision.clone());
        let begins = v["restart"].as_bool() == Some(true) || self.delivery.is_none();
        if begins {
            // A first piece, or a restart: every check before anything is dropped.
            if let Some(latest) = &latest {
                if let Err(e) = newer(latest, &revision) {
                    return e;
                }
            }
            if cursor != 0 {
                return if v["restart"].as_bool() == Some(true) {
                    refusal("cursor", "a restart begins at cursor 0".into())
                } else {
                    refusal_expected("a delivery begins at cursor 0", 0)
                };
            }
        }
        let growth = text_len(&json!(nodes)) + text_len(&json!(links));
        if let Err(e) = Self::fits(cap, growth) {
            return e;
        }
        if begins {
            self.delivery = Some(Delivery {
                revision: revision.clone(),
                nodes: Vec::new(),
                links: None,
                bytes: 0,
            });
        }
        let delivery = self.delivery.as_mut().expect("begun above");
        if delivery.revision != revision {
            let mut e = refusal(
                "stale",
                format!(
                    "the piece is for revision {revision}, the delivery began at {}",
                    delivery.revision
                ),
            );
            e["storeRevision"] = delivery.revision.clone();
            return e;
        }
        if cursor != delivery.cursor() as u64 {
            let expected = delivery.cursor();
            return refusal_expected("the piece does not begin where the delivery is", expected);
        }
        delivery.bytes += growth;
        delivery.nodes.extend(nodes);
        if v.get("links").is_some_and(|l| !l.is_null()) {
            delivery.links.get_or_insert_with(Vec::new).extend(links);
        }
        if !done {
            return piece_answer(delivery, false);
        }
        // The end: the delivery is taken out, newer than what the session has now, and the whole overlay is checked as any is.
        let delivery = self.delivery.take().expect("begun above");
        if let Some(latest) = &latest {
            if let Err(e) = newer(latest, &delivery.revision) {
                return e;
            }
        }
        let mut overlay = json!({"revision": delivery.revision, "nodes": delivery.nodes});
        if let Some(links) = &delivery.links {
            overlay["links"] = json!(links);
        }
        let (revision, has_children) = match lens_overlay::describe(&overlay) {
            Ok(d) => d,
            Err(e) => return e,
        };
        let mut answer = piece_answer(&delivery, true);
        let (expand, note) = match &self.held {
            Some(old) => {
                let (kept, dropped) = carry(&old.expand, &has_children);
                let mut note = json!({"refreshed": {"from": old.revision, "to": revision}});
                if !dropped.is_empty() {
                    note["expandDropped"] = json!(dropped);
                }
                (kept, Some(note))
            }
            None => (Vec::new(), None),
        };
        if let Some(Value::Object(n)) = &note {
            answer["refreshed"] = n["refreshed"].clone();
        }
        let bytes = text_len(&overlay);
        self.held = Some(Held {
            overlay,
            revision,
            expand,
            bytes,
            ..Held::default()
        });
        // What was staged is for an older revision than this one (it was checked above).
        self.staged = None;
        self.note = note;
        answer
    }
}

/// Runs the request on `target` as the stateless operation, with its blocks and open groups. The second value is whether the answer
/// is one the state may keep (`ok` or a demand): then the blocks and the open groups of the request are in `target`, otherwise
/// `target` is as it was. The overlay and the held blocks are moved into the request and back, not copied.
fn run_on(target: &mut Held, v: &Value) -> (Value, bool) {
    let fresh: Vec<Value> = match v.get("blocks").filter(|b| !b.is_null()) {
        None => Vec::new(),
        Some(b) => match b.as_array() {
            Some(list) => list.clone(),
            None => {
                return (
                    refusal("blockMismatch", "blocks are malformed: not a list".into()),
                    false,
                )
            }
        },
    };
    let expand: Vec<String> = match v.get("expand").filter(|e| !e.is_null()) {
        None => target.expand.clone(),
        Some(list) => match list
            .as_array()
            .and_then(|l| l.iter().map(|i| i.as_str().map(str::to_string)).collect())
        {
            Some(ids) => ids,
            None => {
                return (
                    refusal("expand", "expand must be a list of ids".into()),
                    false,
                )
            }
        },
    };
    let mut blocks = std::mem::take(&mut target.blocks);
    let old_len = blocks.len();
    let mut new_keys = Vec::new();
    let mut added = 0;
    for b in fresh {
        let k = key(&b);
        if target.keys.contains(&k) || new_keys.contains(&k) {
            continue;
        }
        added += text_len(&b);
        new_keys.push(k);
        blocks.push(b);
    }
    let mut request = serde_json::Map::new();
    for (k, x) in v.as_object().into_iter().flatten() {
        if !matches!(k.as_str(), "overlay" | "blocks" | "expand") {
            request.insert(k.clone(), x.clone());
        }
    }
    request.insert("overlay".into(), std::mem::take(&mut target.overlay));
    request.insert("blocks".into(), Value::Array(blocks));
    request.insert("expand".into(), json!(expand));
    let request = Value::Object(request);
    let mut answer = match lens_overlay::run(&request) {
        Ok(a) | Err(a) => a,
    };
    let Value::Object(mut parts) = request else {
        unreachable!("built as an object")
    };
    target.overlay = parts.remove("overlay").unwrap_or_default();
    let Some(Value::Array(mut blocks)) = parts.remove("blocks") else {
        unreachable!("built as a list")
    };
    let accepted = answer["ok"] == true || answer["error"] == "demand";
    if accepted {
        target.keys.extend(new_keys);
        target.bytes += added;
        target.expand = expand;
    } else {
        blocks.truncate(old_len);
    }
    target.blocks = blocks;
    if answer["ok"] == true {
        answer["held"] = json!({"revision": target.revision, "expand": target.expand});
    } else if answer["error"] == "demand" {
        if let Some(Value::Object(note)) = &target.note {
            for (k, n) in note {
                answer[k.as_str()] = n.clone();
            }
        }
    }
    (answer, accepted)
}

/// The open groups that are still groups in the new overlay, and those that are not.
fn carry(expand: &[String], has_children: &BTreeMap<String, bool>) -> (Vec<String>, Vec<String>) {
    expand
        .iter()
        .cloned()
        .partition(|id| has_children.get(id).copied().unwrap_or(false))
}

/// `new` is a later revision than `held`: both integers, the new one greater.
fn newer(held: &Value, new: &Value) -> Result<(), Value> {
    let (Some(h), Some(n)) = (held.as_u64(), new.as_u64()) else {
        return Err(refusal(
            "refresh",
            format!("a refresh compares revisions as integers: {held} and {new}"),
        ));
    };
    if n <= h {
        let mut e = refusal(
            "stale",
            format!("the overlay is for revision {new}, which is not newer than the held {held}"),
        );
        e["storeRevision"] = held.clone();
        return Err(e);
    }
    Ok(())
}

fn list_of(v: &Value, key: &str) -> Result<Vec<Value>, Value> {
    match v.get(key).filter(|x| !x.is_null()) {
        None => Ok(Vec::new()),
        Some(l) => l
            .as_array()
            .cloned()
            .ok_or_else(|| refusal("overlay", format!("{key} of a piece is a list"))),
    }
}

fn refusal_expected(message: &str, expected: usize) -> Value {
    let mut e = refusal("cursor", message.to_string());
    e["expected"] = json!(expected);
    e
}

fn piece_answer(d: &Delivery, done: bool) -> Value {
    json!({"ok": true, "op": "overlayPiece", "revision": d.revision, "cursor": d.cursor(), "done": done,
        "received": {"nodes": d.nodes.len(), "links": d.links.as_ref().map_or(0, Vec::len)}})
}
