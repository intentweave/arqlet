//! Provisional (#836, ADR 0049 section 5a): the session form of `openOverlay`, an overlay delivered in pieces, and the refresh of an
//! overlay to a newer revision.
//!
//! This is the precomputed layer of the whole model (#650), held by a session so that the host does not send it, or the blocks it
//! has loaded, with every request. It is not the overlay of #708 (`overlayAdd`), which shows hidden aspects of the drawing on screen.
//!
//! - `openOverlay` with `open: true` and an `overlay` holds that overlay (and the request's `blocks`, `expand`); `openOverlay` with no
//!   `overlay` continues on the held one: the blocks of the request are added to the held ones (a block already held is not held
//!   twice), `expand` names the groups to open (absent: the groups that were open; `[]`: none). The answer is the stateless
//!   answer, plus `held: {revision, expand}`. A refusal changes nothing.
//! - `overlayPiece` delivers an overlay in pieces: `{revision, cursor, nodes?, links?, done?, restart?}`. The cursor is the number
//!   of items (nodes and links) the engine has received: the first piece has none (or 0), every answer states the next cursor
//!   (`cursor`, `received`), and a piece that does not carry it is refused (`cursor`, with `expected`) and applies nothing. A
//!   piece of another revision than the delivery began at is `stale`. The piece marked `done` ends the delivery; the whole
//!   overlay is then checked as `openOverlay` checks it, and a refusal drops the delivery. `restart: true` (cursor 0) drops the
//!   delivery on its way and begins another. While a delivery is on its way the held overlay (if any) stays the one that answers.
//! - `refreshOverlay` holds a newer overlay (`overlay`, whole) in place of the held one: the revisions must be integers and the new
//!   one greater (else `stale` naming the held revision; nothing changes). The blocks held are of the older revision and go; the
//!   groups that were open and are still groups stay open (the others are reported as `expandDropped`), and the next answer says
//!   `refreshed: {from, to}`. A delivery in pieces that ends on a held overlay is a refresh the same way.
//!
//! Stale answers: a request for another revision than the held overlay's, and blocks of another revision, are `stale` (with
//! `storeRevision`) and apply nothing, before and after a refresh.
//!
//! The session counts nothing of the overlay in its byte model (a cap does not see it): it is O(nodes) boxes, held once.
use super::*;

/// What a session holds of overlays.
#[derive(Clone, Default)]
pub struct OverlaySession {
    held: Option<Held>,
    delivery: Option<Delivery>,
    /// What the next answer says of a refresh (`refreshed`, `expandDropped`), until an answer is `ok`.
    note: Option<Value>,
}

#[derive(Clone)]
struct Held {
    overlay: Value,
    revision: Value,
    blocks: Vec<Value>,
    expand: Vec<String>,
}

/// A delivery in pieces: the items received so far, in order of arrival.
#[derive(Clone)]
struct Delivery {
    revision: Value,
    nodes: Vec<Value>,
    links: Option<Vec<Value>>,
}

impl Delivery {
    fn cursor(&self) -> usize {
        self.nodes.len() + self.links.as_ref().map_or(0, Vec::len)
    }
}

/// The integer of a revision, if it is one.
fn integer(revision: &Value) -> Option<u64> {
    revision.as_u64()
}

impl OverlaySession {
    /// Answers the request if it is one of the session form; `None` leaves it to the stateless handling.
    pub fn handle(&mut self, v: &Value) -> Option<Value> {
        let overlay_given = v.get("overlay").is_some_and(|o| !o.is_null());
        Some(match v["op"].as_str() {
            Some("openOverlay") if v["open"].as_bool() == Some(true) => self.open(v),
            Some("openOverlay") if !overlay_given => self.go_on(v),
            Some("refreshOverlay") => self.refresh(v),
            Some("overlayPiece") => self.piece(v),
            _ => return None,
        })
    }

    fn open(&mut self, v: &Value) -> Value {
        if !v.get("overlay").is_some_and(|o| !o.is_null()) {
            return refusal("overlay", "open: true needs the overlay".into());
        }
        let (revision, _) = match lens_overlay::describe(&v["overlay"]) {
            Ok(d) => d,
            Err(e) => return e,
        };
        let held = Held {
            overlay: v["overlay"].clone(),
            revision,
            blocks: Vec::new(),
            expand: Vec::new(),
        };
        let before = self.held.replace(held);
        let answer = self.go_on(v);
        // A refusal changes nothing: the overlay that was held stays. (A demand holds the overlay: the blocks come next.)
        if answer["ok"] != true && answer["error"] != "demand" {
            self.held = before;
        } else {
            self.delivery = None;
            self.note = None;
        }
        answer
    }

    /// The held overlay with the request's blocks and open groups, run as the stateless operation.
    fn go_on(&mut self, v: &Value) -> Value {
        let Some(held) = &mut self.held else {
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
        let mut blocks = held.blocks.clone();
        let fresh: Vec<Value> = match v.get("blocks").filter(|b| !b.is_null()) {
            None => Vec::new(),
            Some(b) => match b.as_array() {
                Some(list) => list.clone(),
                None => return refusal("blockMismatch", "blocks are malformed: not a list".into()),
            },
        };
        for b in &fresh {
            if !blocks.contains(b) {
                blocks.push(b.clone());
            }
        }
        let expand: Vec<String> = match v.get("expand").filter(|e| !e.is_null()) {
            None => held.expand.clone(),
            Some(list) => match list
                .as_array()
                .and_then(|l| l.iter().map(|i| i.as_str().map(str::to_string)).collect())
            {
                Some(ids) => ids,
                None => return refusal("expand", "expand must be a list of ids".into()),
            },
        };
        let mut request = v.clone();
        request["overlay"] = held.overlay.clone();
        request["blocks"] = json!(blocks);
        request["expand"] = json!(expand);
        let mut answer = match lens_overlay::run(&request) {
            Ok(a) | Err(a) => a,
        };
        let held = self.held.as_mut().expect("held above");
        if answer["ok"] == true || answer["error"] == "demand" {
            held.blocks = blocks;
            held.expand = expand;
        }
        if answer["ok"] == true {
            answer["held"] = json!({"revision": held.revision, "expand": held.expand});
        }
        if answer["ok"] == true || answer["error"] == "demand" {
            if let Some(Value::Object(note)) = &self.note {
                for (k, n) in note {
                    answer[k.as_str()] = n.clone();
                }
            }
        }
        if answer["ok"] == true {
            self.note = None;
        }
        answer
    }

    fn refresh(&mut self, v: &Value) -> Value {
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
        let before = self.held.clone();
        self.install(v["overlay"].clone(), revision, &has_children);
        let answer = self.go_on(v);
        if answer["ok"] != true && answer["error"] != "demand" {
            self.held = before.clone();
            self.note = None;
            return answer;
        }
        answer
    }

    /// Holds `overlay` in place of the one held: no blocks (they are of the older revision), the open groups that still are groups.
    /// What this replaced is said in the note of the next answers.
    fn install(&mut self, overlay: Value, revision: Value, has_children: &BTreeMap<String, bool>) {
        let old = self.held.take();
        let (from, expand): (Option<Value>, Vec<String>) = match &old {
            Some(h) => (Some(h.revision.clone()), h.expand.clone()),
            None => (None, Vec::new()),
        };
        let (kept, dropped): (Vec<String>, Vec<String>) = expand
            .into_iter()
            .partition(|id| has_children.get(id).copied().unwrap_or(false));
        if let Some(from) = from {
            let mut note = json!({"refreshed": {"from": from, "to": revision}});
            if !dropped.is_empty() {
                note["expandDropped"] = json!(dropped);
            }
            self.note = Some(note);
        }
        self.held = Some(Held {
            overlay,
            revision,
            blocks: Vec::new(),
            expand: kept,
        });
    }

    fn piece(&mut self, v: &Value) -> Value {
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
        if v["restart"].as_bool() == Some(true) {
            if cursor != 0 {
                return refusal("cursor", "a restart begins at cursor 0".into());
            }
            self.delivery = None;
        }
        let mut delivery = match self.delivery.take() {
            Some(d) => d,
            None => {
                if cursor != 0 {
                    return refusal_expected("a delivery begins at cursor 0", 0);
                }
                // The first piece: an overlay that is not newer than the one held is refused before anything is sent on.
                if let Some(held) = &self.held {
                    if let Err(e) = newer(&held.revision, &revision) {
                        return e;
                    }
                }
                Delivery {
                    revision: revision.clone(),
                    nodes: Vec::new(),
                    links: None,
                }
            }
        };
        if delivery.revision != revision {
            let mut e = refusal(
                "stale",
                format!(
                    "the piece is for revision {revision}, the delivery began at {}",
                    delivery.revision
                ),
            );
            e["storeRevision"] = delivery.revision.clone();
            self.delivery = Some(delivery);
            return e;
        }
        if cursor != delivery.cursor() as u64 {
            let expected = delivery.cursor();
            self.delivery = Some(delivery);
            return refusal_expected("the piece does not begin where the delivery is", expected);
        }
        delivery.nodes.extend(nodes);
        if v.get("links").is_some_and(|l| !l.is_null()) {
            delivery.links.get_or_insert_with(Vec::new).extend(links);
        }
        if !done {
            let answer = piece_answer(&delivery, false);
            self.delivery = Some(delivery);
            return answer;
        }
        // The end: the whole overlay is checked as any is, then held (a refresh when one is held).
        let mut overlay = json!({"revision": delivery.revision, "nodes": delivery.nodes});
        if let Some(links) = &delivery.links {
            overlay["links"] = json!(links);
        }
        let (revision, has_children) = match lens_overlay::describe(&overlay) {
            Ok(d) => d,
            Err(e) => return e,
        };
        let mut answer = piece_answer(&delivery, true);
        let from = self.held.as_ref().map(|h| h.revision.clone());
        self.install(overlay, revision.clone(), &has_children);
        if let Some(from) = from {
            answer["refreshed"] = json!({"from": from, "to": revision});
        }
        answer
    }
}

/// `new` is a later revision than `held`: both integers, the new one greater.
fn newer(held: &Value, new: &Value) -> Result<(), Value> {
    let (Some(h), Some(n)) = (integer(held), integer(new)) else {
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
