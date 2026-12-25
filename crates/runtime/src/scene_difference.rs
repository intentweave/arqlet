//! Provisional (ADR 0023, D1): the difference between two scenes, by element id, for a client that only renders (operation
//! `sceneDifference`; its application is `applySceneDifference` of `@arqlet/engine-client`).
//!
//! A version names a scene: `revision`, `layoutVersion` and a digest of the scene's text, since a scene can change while
//! both numbers stay. An answer is either the whole scene (`{to, scene}`) or the difference from the version the client
//! holds (`{from, to, difference}`); a `from` that is not the base's version is refused (`reason: "otherVersion"`).
//! When the difference's text would be at least as long as the scene's, the whole scene is sent in its place and says so
//! (`{from, to, scene, reason: "differenceNotSmaller"}`, #1233): a choice by lengths alone, the same on every platform.
//!
//! The lists in [`KEYS`] are compared element by element: `removed` (keys), `added` and `changed` (whole elements) and, when
//! the new order is not "the old one without the removed, then the added", `order`: `[start, count]` copies a run of the old
//! list (changed elements taking their new value), a number takes that many of `added`. Every other field of the scene is
//! sent whole in `set` when its text differs, and named in `unset` when it is gone. A list whose keys repeat is such a
//! field.
use arqlet_model::Snapshot;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap};

/// The lists compared by element, with the fields that identify an element.
const KEYS: [(&str, &[&str]); 5] = [
    ("nodes", &["id"]),
    ("routes", &["id"]),
    ("ports", &["id"]),
    ("labels", &["kind", "id"]),
    ("crossings", &["edgeId", "containerId", "ordinal"]),
];

/// An element's key and its text.
type Element = (String, String);

/// What is kept of a scene to take the difference from it: texts only, so that comparing is exact.
pub(crate) struct Held {
    version: Value,
    lists: BTreeMap<String, Vec<Element>>,
    rest: BTreeMap<String, String>,
    /// The length of the scene's text.
    scene_bytes: u64,
    /// The size of what is kept, in the portable model of `crate::cap`: the keys, names and texts, and [`ELEMENT`] per
    /// element of a keyed list.
    model_bytes: u64,
}

/// The fixed part of a kept element in the model (its two strings' headers).
const ELEMENT: u64 = 48;

impl Held {
    fn of(scene: &Value) -> Held {
        let mut lists = BTreeMap::new();
        let mut rest = BTreeMap::new();
        // FNV-1a over every name and text, in `u64` (`usize` is 32 bits in WASM).
        let mut digest = 0xcbf2_9ce4_8422_2325u64;
        let mut feed = |text: &str| {
            for &byte in text.as_bytes().iter().chain([0u8].iter()) {
                digest = (digest ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3);
            }
        };
        // The length of the scene's text, from the texts made here anyway (the names are plain words).
        let (mut scene_bytes, mut model_bytes) = (1u64, 0u64);
        for (name, value) in scene.as_object().into_iter().flatten() {
            feed(name);
            // `"name":value` and the comma or the closing brace after it.
            scene_bytes += name.len() as u64 + 4;
            match elements(name, value) {
                Some(list) => {
                    scene_bytes += 1 + u64::from(list.is_empty());
                    for (key, text) in &list {
                        feed(text);
                        scene_bytes += text.len() as u64 + 1;
                        model_bytes += ELEMENT + (key.len() + text.len()) as u64;
                    }
                    lists.insert(name.clone(), list);
                }
                None => {
                    let text = value.to_string();
                    feed(&text);
                    scene_bytes += text.len() as u64;
                    model_bytes += (name.len() + text.len()) as u64;
                    rest.insert(name.clone(), text);
                }
            }
        }
        Held {
            version: json!({"revision": scene["revision"], "layoutVersion": scene["layoutVersion"],
                "digest": format!("{digest:016x}")}),
            lists,
            rest,
            scene_bytes,
            model_bytes,
        }
    }

    pub(crate) fn model_bytes(&self) -> u64 {
        self.model_bytes
    }

    /// The refusal of a request whose `from` is not this scene.
    pub(crate) fn refusal(held: Option<&Held>, from: &Value) -> Option<Value> {
        if held.is_some_and(|h| h.version == *from) {
            return None;
        }
        let mut answer = json!({"ok": false, "reason": "otherVersion", "error":
            "the difference was asked from another version of the scene than the one held here; ask without `from` for the whole scene"});
        if let Some(held) = held {
            answer["held"] = held.version.clone();
        }
        Some(answer)
    }

    pub(crate) fn heap_bytes(&self) -> usize {
        let lists: usize = self
            .lists
            .values()
            .flat_map(|list| list.iter())
            .map(|(k, t)| k.capacity() + t.capacity() + std::mem::size_of::<Element>())
            .sum();
        lists + self.rest.values().map(String::capacity).sum::<usize>()
    }
}

/// The elements of `value` with their keys, when `name` is a keyed list and no key repeats.
fn elements(name: &str, value: &Value) -> Option<Vec<Element>> {
    let fields = KEYS.iter().find(|(n, _)| *n == name)?.1;
    let list = value.as_array()?;
    let mut seen = std::collections::HashSet::new();
    list.iter()
        .map(|item| {
            let key = match fields {
                [one] => item[*one].to_string(),
                many => Value::from(many.iter().map(|f| item[*f].clone()).collect::<Vec<_>>())
                    .to_string(),
            };
            seen.insert(key.clone()).then(|| (key, item.to_string()))
        })
        .collect()
}

/// The difference of one keyed list, or `None` when nothing differs.
fn list_difference(before: &[Element], after: &[Element], items: &[Value]) -> Option<Value> {
    let old: HashMap<&str, (usize, &str)> = before
        .iter()
        .enumerate()
        .map(|(i, (k, t))| (k.as_str(), (i, t.as_str())))
        .collect();
    let new: std::collections::HashSet<&str> = after.iter().map(|(k, _)| k.as_str()).collect();
    let removed: Vec<Value> = before
        .iter()
        .filter(|(k, _)| !new.contains(k.as_str()))
        .map(|(k, _)| serde_json::from_str(k).unwrap_or(Value::Null))
        .collect();
    let (mut added, mut changed) = (Vec::new(), Vec::new());
    // `[start, count]` runs of the old list and counts of added elements.
    let mut order: Vec<(Option<usize>, usize)> = Vec::new();
    for ((key, text), item) in after.iter().zip(items) {
        let at = old.get(key.as_str()).map(|&(i, t)| {
            if t != text {
                changed.push(item.clone());
            }
            i
        });
        if at.is_none() {
            added.push(item.clone());
        }
        match (order.last_mut(), at) {
            (Some((None, count)), None) => *count += 1,
            (Some((Some(start), count)), Some(i)) if *start + *count == i => *count += 1,
            _ => order.push((at, 1)),
        }
    }
    // The order needs no words when the retained elements keep theirs and the added ones follow.
    let retained = before
        .iter()
        .map(|(k, _)| k)
        .filter(|k| new.contains(k.as_str()));
    let plain = retained
        .chain(
            after
                .iter()
                .map(|(k, _)| k)
                .filter(|k| !old.contains_key(k.as_str())),
        )
        .eq(after.iter().map(|(k, _)| k));
    if plain && removed.is_empty() && added.is_empty() && changed.is_empty() {
        return None;
    }
    let mut difference = Map::new();
    for (name, list) in [("removed", removed), ("added", added), ("changed", changed)] {
        if !list.is_empty() {
            difference.insert(name.into(), list.into());
        }
    }
    if !plain {
        let order: Vec<Value> = order
            .into_iter()
            .map(|(start, count)| match start {
                Some(start) => json!([start, count]),
                None => count.into(),
            })
            .collect();
        difference.insert("order".into(), order.into());
    }
    Some(difference.into())
}

fn difference(before: &Held, after: &Held, scene: &Value) -> Value {
    let (mut lists, mut set) = (Map::new(), Map::new());
    for (name, value) in scene.as_object().into_iter().flatten() {
        match (before.lists.get(name), after.lists.get(name)) {
            (Some(old), Some(new)) => {
                let items = value.as_array().map_or(&[][..], Vec::as_slice);
                if let Some(d) = list_difference(old, new, items) {
                    lists.insert(name.clone(), d);
                }
            }
            (None, None) if before.rest.get(name) == after.rest.get(name) => {}
            _ => {
                set.insert(name.clone(), value.clone());
            }
        }
    }
    let unset: Vec<&String> = before
        .lists
        .keys()
        .chain(before.rest.keys())
        .filter(|name| scene.get(name.as_str()).is_none())
        .collect();
    let mut difference = Map::new();
    if !lists.is_empty() {
        difference.insert("lists".into(), lists.into());
    }
    if !set.is_empty() {
        difference.insert("set".into(), set.into());
    }
    if !unset.is_empty() {
        difference.insert("unset".into(), json!(unset));
    }
    difference.into()
}

/// Room for a text: an error once it is used up.
struct Room(u64);

impl std::io::Write for Room {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0 = self
            .0
            .checked_sub(bytes.len() as u64)
            .ok_or(std::io::ErrorKind::WriteZero)?;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Whether the text of `value` is shorter than `bytes`. Nothing is kept of it and it stops as soon as it is not.
fn shorter(value: &Value, bytes: u64) -> bool {
    serde_json::to_writer(Room(bytes.saturating_sub(1)), value).is_ok()
}

/// The answer for `scene`: the difference from `base` when that is the shorter text, else the whole scene; and what to keep of
/// `scene`.
pub(crate) fn answer(base: Option<&Held>, scene: Value) -> (Value, Held) {
    let held = Held::of(&scene);
    let answer = match base {
        Some(base) => {
            let difference = difference(base, &held, &scene);
            if shorter(&difference, held.scene_bytes) {
                json!({"ok": true, "from": base.version, "to": held.version, "difference": difference})
            } else {
                json!({"ok": true, "from": base.version, "to": held.version, "scene": scene,
                    "reason": "differenceNotSmaller"})
            }
        }
        None => json!({"ok": true, "to": held.version, "scene": scene}),
    };
    (answer, held)
}

fn scene_of(snapshot: &Value) -> Result<Value, String> {
    let snapshot: Snapshot = serde_json::from_value(snapshot.clone()).map_err(|e| e.to_string())?;
    let scene = crate::filter::scene_of(&snapshot)?;
    serde_json::to_value(scene).map_err(|e| e.to_string())
}

/// `sceneDifference` without a session: `snapshot` is the later state, `base` (optional) the earlier snapshot, `from`
/// (optional, needs `base`) the version the client holds.
pub(crate) fn response(request: &Value) -> Value {
    let run = || -> Result<Value, String> {
        let base = match request.get("base") {
            Some(base) => Some(Held::of(&scene_of(base)?)),
            None => None,
        };
        if let Some(from) = request.get("from") {
            if let Some(refusal) = Held::refusal(base.as_ref(), from) {
                return Ok(refusal);
            }
        }
        Ok(answer(base.as_ref(), scene_of(&request["snapshot"])?).0)
    };
    run().unwrap_or_else(|error| json!({"ok": false, "error": error}))
}

#[cfg(test)]
mod tests {
    use super::*;

    // The same lists as `scene-difference.test.mjs` applies: a moved, a removed, an added and a changed element.
    #[test]
    fn a_reordered_list_is_described_by_runs_and_a_repeated_key_is_sent_whole() {
        let before = json!({"nodes": [{"id": "a"}, {"id": "b"}, {"id": "c"}], "revision": 1});
        let after =
            json!({"nodes": [{"id": "c"}, {"id": "d"}, {"id": "a", "x": 1}], "revision": 2});
        let (_, held) = answer(None, before);
        let next = Held::of(&after);
        assert_eq!(
            difference(&held, &next, &after),
            json!({"lists": {"nodes": {"removed": ["b"], "added": [{"id": "d"}], "changed": [{"id": "a", "x": 1}],
                "order": [[2, 1], 1, [0, 1]]}}, "set": {"revision": 2}})
        );
        let twice = json!({"nodes": [{"id": "a"}, {"id": "a"}], "revision": 2});
        assert_eq!(
            difference(&next, &Held::of(&twice), &twice),
            json!({"set": {"nodes": twice["nodes"]}})
        );
    }

    #[test]
    fn the_whole_scene_is_sent_when_the_difference_is_not_shorter() {
        let scene =
            json!({"nodes": [{"id": "a"}], "routes": [], "revision": 1, "a": {"b": [1.5, "\n"]}});
        let held = Held::of(&scene);
        assert_eq!(held.scene_bytes, scene.to_string().len() as u64);
        let text = scene.to_string().len() as u64;
        assert!(!shorter(&scene, text));
        assert!(shorter(&scene, text + 1));
        let after = json!({"nodes": [{"id": "b"}], "routes": [], "revision": 2});
        let (got, _) = answer(Some(&held), after.clone());
        assert_eq!(got["reason"], "differenceNotSmaller");
        assert_eq!(got["scene"], after);
        assert_eq!(got["from"], held.version);
    }
}
