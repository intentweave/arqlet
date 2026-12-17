//! Provisional (#910): the lens state of a binary snapshot record: the lens definitions (`LENS`) and the places of each lens's
//! overview (`OVWP`), so that a host writer stores a source with its lens set and its overview positions in one file, and a process
//! that serves the source restores them without laying anything out. The sections are optional JSON texts (ADR 0046): `export`
//! writes them when the request carries `lenses` and `overviews`, `load` and `openSource({record})` read them. The places are
//! the columns of an `overview` answer (`ids`, `x`, `y`, `r`, `parent`) and come back as `start.nodes` for the next revision.
//! This module only checks and converts; it holds no state and runs no layout.
use serde::Deserialize;
use serde_json::{json, Value};
use std::borrow::Cow;
use std::collections::BTreeMap;

/// The columns of one lens's overview, as an `overview` answer has them.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Places<'a> {
    #[serde(borrow)]
    ids: Vec<Cow<'a, str>>,
    x: Vec<f64>,
    y: Vec<f64>,
    r: Vec<f64>,
    #[serde(default)]
    parent: Vec<Option<i64>>,
}

impl Places<'_> {
    fn check(&self, lens: &str) -> Result<(), String> {
        let n = self.ids.len();
        let parents_fit = self.parent.is_empty()
            || (self.parent.len() == n
                && self
                    .parent
                    .iter()
                    .all(|p| p.is_none_or(|p| p < 0 || (p as usize) < n)));
        if self.x.len() != n || self.y.len() != n || self.r.len() != n || !parents_fit {
            return Err(format!(
                "overviews.{lens}: ids, x, y, r (and parent) must be columns of one length, parents indices of ids"
            ));
        }
        Ok(())
    }
}

/// The two texts a request's `lenses` and `overviews` make (`None` for a field the request does not have), checked: every lens
/// is one ADR 0034 reads, every overview columns of one length.
pub(crate) type Texts = (Option<Vec<u8>>, Option<Vec<u8>>);

pub(crate) fn from_request(v: &Value) -> Result<Texts, String> {
    let given = |name: &str| v.get(name).filter(|x| !x.is_null());
    let lenses = match given("lenses") {
        None => None,
        Some(Value::Object(map)) => {
            for (name, definition) in map {
                if definition.is_null() {
                    return Err(format!(
                        "lenses.{name} is null: a record holds the lenses it has"
                    ));
                }
                crate::overview::check_lens(name, definition)?;
            }
            Some(serde_json::to_vec(map).map_err(|e| e.to_string())?)
        }
        Some(_) => return Err("`lenses` must map a name to a lens".into()),
    };
    let overviews = match given("overviews") {
        None => None,
        Some(Value::Object(map)) => {
            let text = serde_json::to_vec(map).map_err(|e| e.to_string())?;
            check_overviews(&text)?;
            Some(text)
        }
        Some(_) => return Err("`overviews` must map a lens name to its overview's places".into()),
    };
    Ok((lenses, overviews))
}

fn overviews_of(text: &[u8]) -> Result<BTreeMap<Cow<'_, str>, Places<'_>>, String> {
    serde_json::from_slice(text).map_err(|e| format!("overviews: {e}"))
}

/// Checks an `OVWP` text (the request's, or a file's: a file's is not trusted).
pub(crate) fn check_overviews(text: &[u8]) -> Result<(), String> {
    for (lens, places) in overviews_of(text)? {
        places.check(&lens)?;
    }
    Ok(())
}

/// What a record holds, as the answers of `load` (`lensState`) and `openSource` (`record`) say it: the names of the lenses and
/// the number of places of each overview.
pub(crate) fn summary(lenses: Option<&[u8]>, overviews: Option<&[u8]>) -> Value {
    let names: Vec<String> = lenses
        .and_then(|t| {
            serde_json::from_slice::<BTreeMap<String, &serde_json::value::RawValue>>(t).ok()
        })
        .map(|m| m.into_keys().collect())
        .unwrap_or_default();
    let counts: BTreeMap<String, usize> = overviews
        .and_then(|t| overviews_of(t).ok())
        .map(|m| {
            m.into_iter()
                .map(|(lens, places)| (lens.into_owned(), places.ids.len()))
                .collect()
        })
        .unwrap_or_default();
    json!({"lenses": names, "overviews": counts})
}

/// The places of `lens` as `start` takes them (`{"nodes": {id: {x, y, r, parent?}}}`), the text of what the record holds.
pub(crate) fn start_text(overviews: &[u8], lens: &str) -> Result<String, String> {
    let mut all = overviews_of(overviews)?;
    let places = all
        .remove(lens)
        .ok_or_else(|| format!("The record holds no overview of lens `{lens}`"))?;
    let key = |s: &str| serde_json::to_string(s).map_err(|e| e.to_string());
    let mut out = String::with_capacity(places.ids.len() * 64 + 16);
    out.push_str("{\"nodes\":{");
    for (i, id) in places.ids.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str(&key(id)?);
        out.push_str(&format!(
            ":{{\"x\":{},\"y\":{},\"r\":{}",
            json!(places.x[i]),
            json!(places.y[i]),
            json!(places.r[i])
        ));
        if let Some(Some(p)) = places.parent.get(i).filter(|p| p.is_some_and(|p| p >= 0)) {
            out.push_str(&format!(",\"parent\":{}", key(&places.ids[*p as usize])?));
        }
        out.push('}');
    }
    out.push_str("}}");
    Ok(out)
}
