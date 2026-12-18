//! Provisional (#910): the lens state of a binary snapshot record: the lens definitions (`LENS`, JSON) and the places of each lens's
//! overview (`OVWP`, binary columns: ids as indices into the record's string table, positions as raw f64), so that a host writer
//! stores a source with its lens set and its overview positions in one file, and a process that serves the source restores them
//! without laying anything out. The sections are optional (ADR 0046): `export` writes them when the request carries `lenses` and
//! `overviews`, `load` and `openSource({record})` read them. The places are the columns of an `overview` answer (`ids`, `x`, `y`,
//! `r`, `parent`) and come back as `start.nodes` for the next revision. This module only checks and converts; it holds no state
//! and runs no layout.
use arqlet_model::binary::{OverviewPlaces, OverviewSet};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;

/// The columns of one lens's overview in a request, as an `overview` answer has them (`parent`: indices, -1 or null for none).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Columns {
    ids: Vec<String>,
    x: Vec<f64>,
    y: Vec<f64>,
    r: Vec<f64>,
    #[serde(default)]
    parent: Vec<Option<i64>>,
}

/// What a record holds of the lens state: the text of the lens definitions and the places of each overview.
pub(crate) type Texts = (Option<Vec<u8>>, OverviewSet);

/// The lens state a request's `lenses` and `overviews` make (absent fields: none), checked: every lens is one ADR 0034 reads, every
/// overview columns of one length with parents that are indices.
pub(crate) fn from_request(v: &Value) -> Result<arqlet_model::binary::LensSections, String> {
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
    let mut overviews = Vec::new();
    match given("overviews") {
        None => {}
        Some(Value::Object(map)) => {
            for (lens, columns) in map {
                let c =
                    Columns::deserialize(columns).map_err(|e| format!("overviews.{lens}: {e}"))?;
                let parent = c
                    .parent
                    .iter()
                    .map(|p| match p {
                        None => Ok(-1),
                        Some(p) => i32::try_from(*p)
                            .map(|p| p.max(-1))
                            .map_err(|_| format!("overviews.{lens}: parents are indices of ids")),
                    })
                    .collect::<Result<Vec<i32>, String>>()?;
                let places = OverviewPlaces {
                    lens: lens.clone(),
                    ids: c.ids,
                    x: c.x,
                    y: c.y,
                    r: c.r,
                    parent,
                };
                places.check()?;
                overviews.push(places);
            }
        }
        Some(_) => return Err("`overviews` must map a lens name to its overview's places".into()),
    }
    Ok(arqlet_model::binary::LensSections {
        lenses,
        overviews: OverviewSet::from_places(&overviews)?,
        lookup: None,
    })
}

/// What a record holds, as the answers of `load` (`lensState`) and `openSource` (`record`) say it: the names of the lenses and
/// the number of places of each overview.
pub(crate) fn summary(lenses: Option<&[u8]>, overviews: &OverviewSet) -> Value {
    let names: Vec<String> = lenses
        .and_then(|t| {
            serde_json::from_slice::<BTreeMap<String, &serde_json::value::RawValue>>(t).ok()
        })
        .map(|m| m.into_keys().collect())
        .unwrap_or_default();
    let counts: BTreeMap<&str, usize> = overviews.iter().map(|o| (o.lens(), o.len())).collect();
    json!({"lenses": names, "overviews": counts})
}

/// The weight of the places in heap bytes.
pub(crate) fn heap_bytes(overviews: &OverviewSet) -> usize {
    overviews.heap_bytes()
}

/// The places of `lens` as `start` takes them (`{"nodes": {id: {x, y, r, parent?}}}`), the text of what the record holds.
pub(crate) fn start_text(overviews: &OverviewSet, lens: &str) -> Result<String, String> {
    let places = overviews
        .get(lens)
        .ok_or_else(|| format!("The record holds no overview of lens `{lens}`"))?;
    let key = |s: &str| serde_json::to_string(s).map_err(|e| e.to_string());
    let (x, y, r) = (places.x(), places.y(), places.r());
    let mut out = String::with_capacity(places.len() * 64 + 16);
    out.push_str("{\"nodes\":{");
    for i in 0..places.len() {
        if i > 0 {
            out.push(',');
        }
        out.push_str(&key(places.id(i))?);
        out.push_str(&format!(
            ":{{\"x\":{},\"y\":{},\"r\":{}",
            json!(x[i]),
            json!(y[i]),
            json!(r[i])
        ));
        if let Some(p) = places.parent(i) {
            out.push_str(&format!(",\"parent\":{}", key(places.id(p))?));
        }
        out.push('}');
    }
    out.push_str("}}");
    Ok(out)
}
