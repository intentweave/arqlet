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
                    .map(|(n, d)| (n.clone(), (**d).clone()))
                    .collect::<std::collections::BTreeMap<_, _>>(),
            ),
            Err(_) => return failed("source"),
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
        format!(
            "{{\"ok\":true,\"views\":{},\"snapshot\":{{\"kind\":\"lensSet\",\"version\":{SET_VERSION},\"source\":{source},\"lenses\":{},\"views\":{}}}}}",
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
        Some(answer.to_string())
    }
}
