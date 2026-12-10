//! Provisional (#430): the lens views of a source as one snapshot (`exportLenses`), and a source opened from one
//! (`openSource({lensSet})`). A set is the graph (optionally), the source's lenses and the lean snapshots of its lens views, for a host
//! that has no shared source to name (the split deployment: the backend precomputes, the browser opens a source from the set).
use super::*;

const SET_VERSION: u64 = 1;

impl SharedViewStore {
    /// `exportLenses` on source `id`: `{ok, snapshot: {kind: "lensSet", version, source, lenses, views: [lens view snapshots]},
    /// views: [handles]}`. `full: true` puts the source's whole graph in `source.graph` (a set without it needs a source that is
    /// the same data set). The views are in the order of their handles; a view that cannot be exported (one behind, whose overview
    /// is of an older graph) makes the export fail, naming it.
    pub(super) fn export_lens_set(&self, id: u64, request: &str) -> String {
        let full = match crate::protocol::peek_field(request, "full") {
            None | Some(Value::Null) => false,
            Some(Value::Bool(b)) => b,
            Some(_) => {
                return json!({"ok": false, "error": "full must be true or false"}).to_string()
            }
        };
        let derived = match crate::protocol::peek_field(request, "derived") {
            None => None,
            Some(v) => match crate::overview::DerivedExport::of(&v) {
                Ok(what) => what,
                Err(error) => return json!({"ok": false, "error": error}).to_string(),
            },
        };
        let (src, views) = {
            let mut book = self.book();
            let used = book.tick();
            let Some(entry) = book.sources.get_mut(&id) else {
                return unknown("source");
            };
            entry.used = used;
            let src = Arc::clone(&entry.source);
            let views: Vec<u64> = book
                .views
                .iter()
                .filter(|(_, v)| v.source == id && v.lens)
                .map(|(h, _)| *h)
                .collect();
            (src, views)
        };
        // The graph goes into the text as it serializes, never as a JSON value (a large graph's value is many times its text).
        let (source, graph, lenses) = match src.read() {
            Ok(guard) => (
                guard.snapshot_source(false),
                full.then(|| serde_json::to_string(&*guard.graph_shared()).unwrap_or_default()),
                guard
                    .lenses()
                    .iter()
                    .map(|(n, d)| (n.clone(), d.to_value()))
                    .collect::<std::collections::BTreeMap<_, _>>(),
            ),
            Err(_) => return failed("source"),
        };
        // Provisional (#513, ADR 0034 section 12): the revision's derived data, only when asked for (the set is byte-identical without it).
        let derived = match (derived, src.read()) {
            (Some(what), Ok(guard)) => match guard.derived_export(&what) {
                Ok(done) => Some(done),
                Err(error) => return json!({"ok": false, "error": error}).to_string(),
            },
            _ => None,
        };
        let mut source = source.to_string();
        if let Some(graph) = graph {
            source.pop();
            source.push_str(&format!(",\"graph\":{graph}}}"));
        }
        let mut snapshots = Vec::new();
        for view in &views {
            let done = parse_answer(&self.view_run(*view, r#"{"op":"exportLens"}"#));
            if done["ok"] != json!(true) {
                return json!({"ok": false, "view": view, "error": format!(
                    "Lens view {view} cannot be exported: {}", done["error"].as_str().unwrap_or("refused"))})
                .to_string();
            }
            snapshots.push(done["snapshot"].clone());
        }
        let (derived_text, derived_report) = match derived {
            Some((text, report)) => (
                format!(",\"derived\":{text}"),
                format!(
                    ",\"derivedExport\":{}",
                    json!({"bases": report.bases, "fresh": report.fresh, "pictures": report.pictures,
                        "picturesLeftOut": report.pictures_left_out, "indexLeftOut": report.index_left_out})
                ),
            ),
            None => Default::default(),
        };
        format!(
            "{{\"ok\":true,\"views\":{}{derived_report},\"snapshot\":{{\"kind\":\"lensSet\",\"version\":{SET_VERSION},\"source\":{source},\"lenses\":{},\"views\":{}{derived_text}}}}}",
            json!(views),
            json!(lenses),
            Value::Array(snapshots)
        )
    }

    /// `openSource({lensSet, sharedStaging?})`: a source on the graph of a full set, at the set's revision and with the set's lenses, and
    /// its lens views restored (`views: [{view, ...}]`, in the set's order). Refused (and nothing stays open) when the set has no graph,
    /// when the graph is not the one its digest names, or when a view's snapshot is. `None` when the request has no `lensSet`.
    /// The set is read as text: the graph and the snapshots are handed on as they are, never as a JSON value of the whole set.
    pub(super) fn open_lens_set(&self, request: &str) -> Option<String> {
        #[derive(serde::Deserialize)]
        struct Request<'a> {
            #[serde(borrow, rename = "lensSet")]
            lens_set: Option<&'a serde_json::value::RawValue>,
            #[serde(borrow)]
            graph: Option<&'a serde_json::value::RawValue>,
            #[serde(rename = "sharedStaging")]
            shared_staging: Option<bool>,
        }
        #[derive(serde::Deserialize)]
        struct Set<'a> {
            kind: Option<String>,
            version: Option<u64>,
            #[serde(borrow)]
            source: Option<Named<'a>>,
            #[serde(borrow)]
            lenses: Option<&'a serde_json::value::RawValue>,
            #[serde(borrow, default)]
            views: Vec<&'a serde_json::value::RawValue>,
            #[serde(borrow)]
            derived: Option<&'a serde_json::value::RawValue>,
        }
        #[derive(serde::Deserialize)]
        struct Named<'a> {
            id: Option<String>,
            origin: Option<String>,
            digest: Option<String>,
            revision: Option<u64>,
            #[serde(borrow)]
            graph: Option<&'a serde_json::value::RawValue>,
        }
        let fail = |error: String| json!({"ok": false, "error": error}).to_string();
        let top: Request = match serde_json::from_str(request) {
            Ok(top) => top,
            Err(error) => return Some(fail(error.to_string())),
        };
        let raw = top.lens_set.filter(|r| r.get() != "null")?;
        let set: Set = match serde_json::from_str(raw.get()) {
            Ok(set) => set,
            Err(error) => return Some(fail(format!("`lensSet` is not a lens set: {error}"))),
        };
        if set.kind.as_deref() != Some("lensSet") || set.version != Some(SET_VERSION) {
            return Some(fail(format!(
                "`lensSet` is not a lens set of version {SET_VERSION}"
            )));
        }
        if top.graph.is_some_and(|g| g.get() != "null") {
            return Some(fail(
                "`graph` next to a lens set: the set holds the graph".into(),
            ));
        }
        let Some(named) = set.source else {
            return Some(fail("The lens set names no source".into()));
        };
        let (Some(graph), Some(revision), Some(origin)) = (
            named.graph.filter(|g| g.get().starts_with('{')),
            named.revision,
            named.origin.as_ref(),
        ) else {
            return Some(fail("The lens set has no graph (export it with `full: true`): open the views on a source of the same data set instead".into()));
        };
        let mut open = format!(
            "{{\"graph\":{},\"revision\":{revision},\"origin\":{}",
            graph.get(),
            json!(origin)
        );
        if let Some(lenses) = set.lenses {
            open.push_str(&format!(",\"lenses\":{}", lenses.get()));
        }
        if let Some(id) = &named.id {
            open.push_str(&format!(",\"id\":{}", json!(id)));
        }
        if let Some(staging) = top.shared_staging {
            open.push_str(&format!(",\"sharedStaging\":{staging}"));
        }
        open.push('}');
        let mut answer = parse_answer(&self.open_source(&open));
        drop(open);
        if answer["ok"] != json!(true) {
            return Some(answer.to_string());
        }
        let Some(sid) = answer["source"].as_u64() else {
            return Some(fail("The source was not opened".into()));
        };
        let digest = {
            let src = self.book().sources.get(&sid).map(|e| Arc::clone(&e.source));
            src.and_then(|s| s.read().ok().map(|g| g.digest()))
        };
        if digest != named.digest {
            self.close_source(sid);
            return Some(fail(
                "The graph of the lens set is not the one its digest names (the set is damaged)"
                    .into(),
            ));
        }
        // Provisional (#513, ADR 0034 section 12): the derived data of the set, checked against the engine version and the digest of the graph
        // just opened; applied whole or discarded with the reason, never in part.
        let derived_answer = set.derived.filter(|d| d.get() != "null").map(|raw| {
            let src = self.book().sources.get(&sid).map(|e| Arc::clone(&e.source));
            match src.and_then(|s| s.read().ok().map(|g| g.derived_import(raw.get()))) {
                Some(Ok(report)) => json!({"taken": {"bases": report.bases, "fresh": report.fresh,
                        "pictures": report.pictures}}),
                Some(Err(reason)) => json!({"discarded": {"reason": reason}}),
                None => json!({"discarded": {"reason": "the source is gone"}}),
            }
        });
        let mut opened = Vec::new();
        for (n, snapshot) in set.views.iter().enumerate() {
            let text = format!("{{\"snapshot\":{}}}", snapshot.get());
            let done = parse_answer(&self.open_view(sid, &text));
            if done["ok"] != json!(true) {
                self.close_source(sid);
                return Some(fail(format!(
                    "The lens set's view {n} is refused: {}",
                    done["error"].as_str().unwrap_or("refused")
                )));
            }
            opened.push(done);
        }
        answer["views"] = Value::Array(opened);
        if let Some(derived) = derived_answer {
            answer["derived"] = derived;
        }
        Some(answer.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::{canonical, LensDef};
    use std::sync::Weak;

    fn graph() -> Value {
        let nodes: Vec<Value> = (0..24)
            .map(|i| json!({"id": format!("n{i}"), "kind": "fn", "label": format!("n{i}"), "parentId": null}))
            .collect();
        let edges: Vec<Value> = (0..24)
            .map(|i| json!({"id": format!("e{i}"), "kind": "call", "source": format!("n{i}"), "target": format!("n{}", (i * 5 + 1) % 24)}))
            .collect();
        json!({"nodes": nodes, "edges": edges})
    }

    /// #488: a closed lens view leaves no strong reference to its structures (the view, its overview session with the hierarchy, the
    /// lens definition it was opened with, the source's graph), and a closed source leaves none to the source, its graph or its lenses.
    #[test]
    fn a_closed_lens_view_and_source_leave_no_strong_references() {
        let store = SharedViewStore::with_limit(None);
        let groups: serde_json::Map<String, Value> = (0..24)
            .map(|i| (format!("n{i}"), json!([format!("g{}", i % 4)])))
            .collect();
        let opened = parse_answer(&store.open_source(
            &json!({"graph": graph(), "lenses": {"by4": {"groups": groups}}}).to_string(),
        ));
        assert_eq!(opened["ok"], json!(true), "{opened}");
        let source = opened["source"].as_u64().unwrap();
        let (source_weak, graph_weak, lens_weak): (
            Weak<RwLock<Source>>,
            Weak<arqlet_model::Graph>,
            Weak<LensDef>,
        ) = {
            let book = store.book();
            let source = &book.sources[&source].source;
            let guard = source.read().unwrap();
            (
                Arc::downgrade(source),
                Arc::downgrade(&guard.graph_shared()),
                Arc::downgrade(&guard.lenses()["by4"]),
            )
        };
        let graph_strong_alone = graph_weak.strong_count();

        let mut views: Vec<(u64, Weak<RwLock<View>>)> = Vec::new();
        for _ in 0..2 {
            let view = parse_answer(&store.open_view(
                source,
                &json!({"lens": "by4", "overview": {"options": {"communities": 0}}}).to_string(),
            ));
            assert_eq!(view["ok"], json!(true), "{view}");
            let id = view["view"].as_u64().unwrap();
            let weak = Arc::downgrade(&store.book().views[&id].view);
            views.push((id, weak));
        }
        // The views share the source's graph and its lens definition (no copy), and hold them while open.
        assert!(graph_weak.strong_count() > graph_strong_alone);
        assert_eq!(lens_weak.strong_count(), 3);
        let graph_with_views = graph_weak.strong_count();
        for (id, weak) in &views {
            assert!(weak.upgrade().is_some());
            assert!(store.close_view(*id));
            assert_eq!(weak.strong_count(), 0, "view {id} is still referenced");
        }
        // Closed: what the source alone holds. Since #513 that includes the revision's derived data (the hierarchy index keeps the graph
        // with its groups, which holds the graph), which the source owns and drops with it (checked below).
        assert!(graph_weak.strong_count() >= graph_strong_alone);
        assert!(graph_weak.strong_count() < graph_with_views);
        assert_eq!(lens_weak.strong_count(), 1);
        assert_eq!(source_weak.strong_count(), 1);

        assert!(store.close_source(source));
        assert_eq!(source_weak.strong_count(), 0);
        assert_eq!(graph_weak.strong_count(), 0);
        assert_eq!(lens_weak.strong_count(), 0);
        assert_eq!(store.bytes(), 0);
    }

    /// #488: a lens definition is kept as its canonical text, and reading it back gives the value it was made from.
    #[test]
    fn a_lens_definition_round_trips_through_its_text() {
        let given = json!({"options": {"gap": 1.0, "communities": 0}, "groups": {"b": [["x", {"id": "m", "label": "M"}]], "a": ["y"]}, "depth": 2});
        let kept = LensDef::new(&given);
        assert_eq!(kept.to_value(), canonical(&given));
        assert_eq!(kept.key(), Source::lens_key(&given));
        assert!(kept.heap_bytes() > 0);
    }
}
