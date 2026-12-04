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
        let (source, lenses) = match src.read() {
            Ok(guard) => (
                guard.snapshot_source(full),
                guard
                    .lenses()
                    .iter()
                    .map(|(n, d)| (n.clone(), (**d).clone()))
                    .collect::<std::collections::BTreeMap<_, _>>(),
            ),
            Err(_) => return failed("source"),
        };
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
        json!({"ok": true, "views": views, "snapshot": {"kind": "lensSet", "version": SET_VERSION,
            "source": source, "lenses": lenses, "views": snapshots}})
        .to_string()
    }

    /// `openSource({lensSet, sharedStaging?})`: a source on the graph of a full set, at the set's revision and with the set's lenses, and
    /// its lens views restored (`views: [{view, ...}]`, in the set's order). Refused (and nothing stays open) when the set has no graph,
    /// when the graph is not the one its digest names, or when a view's snapshot is.
    pub(super) fn open_lens_set(&self, request: &str, set: &Value) -> String {
        let fail = |error: String| json!({"ok": false, "error": error}).to_string();
        if set["kind"] != json!("lensSet") || set["version"] != json!(SET_VERSION) {
            return fail(format!(
                "`lensSet` is not a lens set of version {SET_VERSION}"
            ));
        }
        if crate::protocol::peek_field(request, "graph").is_some_and(|g| !g.is_null()) {
            return fail("`graph` next to a lens set: the set holds the graph".into());
        }
        let named = &set["source"];
        if !named["graph"].is_object() {
            return fail("The lens set has no graph (export it with `full: true`): open the views on a source of the same data set instead".into());
        }
        let mut open = json!({"graph": named["graph"], "revision": named["revision"],
            "origin": named["origin"], "lenses": set["lenses"]});
        if let Some(id) = named.get("id").filter(|i| !i.is_null()) {
            open["id"] = id.clone();
        }
        if let Some(staging) = crate::protocol::peek_field(request, "sharedStaging") {
            open["sharedStaging"] = staging;
        }
        let mut answer = parse_answer(&self.open_source(&open.to_string()));
        if answer["ok"] != json!(true) {
            return answer.to_string();
        }
        let Some(sid) = answer["source"].as_u64() else {
            return fail("The source was not opened".into());
        };
        let digest = {
            let src = self.book().sources.get(&sid).map(|e| Arc::clone(&e.source));
            src.and_then(|s| s.read().ok().map(|g| g.digest()))
        };
        if digest.as_deref() != named["digest"].as_str() {
            self.close_source(sid);
            return fail(
                "The graph of the lens set is not the one its digest names (the set is damaged)"
                    .into(),
            );
        }
        let mut opened = Vec::new();
        let empty = Vec::new();
        for (n, snapshot) in set["views"].as_array().unwrap_or(&empty).iter().enumerate() {
            let done =
                parse_answer(&self.open_view(sid, &json!({"snapshot": snapshot}).to_string()));
            if done["ok"] != json!(true) {
                self.close_source(sid);
                return fail(format!(
                    "The lens set's view {n} is refused: {}",
                    done["error"].as_str().unwrap_or("refused")
                ));
            }
            opened.push(done);
        }
        answer["views"] = Value::Array(opened);
        answer.to_string()
    }
}
