//! Provisional (#1218): the session half of `lens` with `retain: true` (`scope::lens_retain` plans it).
//!
//! The lens is drawn first, exactly as without `retain`; only a lens that is drawn makes its blocks resident, so a demand, a
//! refusal and a stale request change nothing. The members join as by `expandScope` (the patch path: the session's revision
//! advances, its drawing is patched, the change log is cleared), and a refusal there (the scope's budget, `maxBytes`) puts the
//! lens view back.
use super::*;
use crate::scope::lens_demand::{self, Lensed};
use crate::scope::lens_retain::{plan, Plan};

impl EngineSession {
    pub(super) fn lens_op_retaining(
        &mut self,
        v: &Value,
        unnamed: Option<&crate::lens_render::LensView>,
    ) -> Result<Value, String> {
        match v.get("retain") {
            None | Some(Value::Null | Value::Bool(false)) => return self.lens_op_one(v, unnamed),
            Some(Value::Bool(true)) => {}
            Some(_) => return Err("retain must be true or false".into()),
        }
        let Some(partial) = self.partial.clone() else {
            return Err("retain needs a scope session (openScope with open: true)".into());
        };
        if crate::lens_render::collapse_of(v)?.is_some() {
            return Err("A toggle reads no blocks: it takes no retain".into());
        }
        if partial.scope["kind"] == "expression" {
            return Err(
                "retain is not built for an expression scope (expandScope does not grow one yet)"
                    .into(),
            );
        }
        let def = crate::lens_render::lens_of(v, None)?;
        let before = self.lens_view.clone();
        let mut answer = self.lens_op_one(v, unnamed)?;
        if answer["ok"] != true || !lens_demand::reads_blocks(&partial, &def) {
            return Ok(answer);
        }
        let merged = self.keep_lens_blocks(&partial, v, &def, unnamed, before.as_ref());
        let retained = match merged {
            Ok(Ok(retained)) => retained,
            Ok(Err(refusal)) => {
                self.lens_view = before;
                return Ok(refusal);
            }
            Err(error) => {
                self.lens_view = before;
                return Err(error);
            }
        };
        let Some(retained) = retained else {
            return Ok(answer);
        };
        // The view is of the revision the session stands at now, and covers what the next request without blocks would.
        let revision = self.current()?.revision;
        let mut again = v.clone();
        if let Some(map) = again.as_object_mut() {
            map.remove("blocks");
        }
        let coverage = match self.partial.as_deref() {
            Some(p) => {
                match lens_demand::prepare(p, self.current()?.whole_graph(), &again, &def)? {
                    Lensed::Ready { coverage, .. } => Some(coverage),
                    Lensed::Stopped(_) => None,
                }
            }
            None => None,
        };
        if let Some(view) = self.lens_view.as_mut() {
            view.source_revision = revision;
            if let Some(coverage) = coverage {
                answer["completeness"] = coverage.clone();
                view.coverage = Some(coverage);
            }
        }
        answer["revision"] = json!(revision);
        answer["retained"] = retained;
        Ok(answer)
    }

    /// Makes the blocks of a drawn lens resident. `Ok(Ok(None))`: there is nothing to keep. `Ok(Err(_))`: a refusal or a demand,
    /// the session's graph and scope unchanged.
    #[allow(clippy::type_complexity)]
    fn keep_lens_blocks(
        &mut self,
        partial: &arqlet_model::PartialScope,
        v: &Value,
        def: &Value,
        unnamed: Option<&crate::lens_render::LensView>,
        before: Option<&crate::lens_render::LensView>,
    ) -> Result<Result<Option<Value>, Value>, String> {
        let current = self.current()?;
        let graph = current.source_graph.as_deref().unwrap_or(&current.graph);
        let expanded = match plan(partial, graph, v, def) {
            Ok(Plan::Nothing) => return Ok(Ok(None)),
            Ok(Plan::Record(next)) => {
                self.partial = Some(std::sync::Arc::from(next));
                // The scope record changed: a published revision and a replica see another one.
                self.log.clear();
                let current = self.current()?;
                return Ok(Ok(Some(json!({"nodes": 0, "edges": 0,
                    "revision": current.revision, "layoutVersion": current.layout_version}))));
            }
            Ok(Plan::Members(expanded)) => *expanded,
            Err(refusal) => return Ok(Err(refusal)),
        };
        let (nodes, edges) = (expanded.nodes.len(), expanded.edges.len());
        let Some(cap) = self.max_bytes else {
            self.merge_lens_members(expanded)?;
            return self.retained(nodes, edges).map(|r| Ok(Some(r)));
        };
        let held = self.lens_model(unnamed, before);
        // As `expandScope` under a cap: built, measured (with the lens views, which keep their members) and undone when over.
        let merged = self.capped(
            cap,
            "expandScope",
            None,
            None,
            true,
            |s| {
                s.merge_lens_members(expanded)?;
                let bytes = s.lens_model(unnamed, s.lens_view.as_ref());
                if bytes > cap && bytes > held {
                    let mut refusal = crate::cap::refusal(bytes, cap, held);
                    refusal["message"] = json!("Making the lens's blocks resident would take the session over its byte cap (maxBytes); nothing was changed");
                    s.refused = Some(refusal);
                }
                Ok::<_, String>(None)
            },
            |refusal| Ok(Some(refusal)),
        )?;
        match merged {
            Some(refusal) => Ok(Err(refusal)),
            None => self.retained(nodes, edges).map(|r| Ok(Some(r))),
        }
    }

    fn retained(&self, nodes: usize, edges: usize) -> Result<Value, String> {
        let current = self.current()?;
        Ok(json!({"nodes": nodes, "edges": edges,
            "revision": current.revision, "layoutVersion": current.layout_version}))
    }

    /// The session with its lens views, `view` being the one of this request, in the portable model of `maxBytes`.
    fn lens_model(
        &self,
        unnamed: Option<&crate::lens_render::LensView>,
        view: Option<&crate::lens_render::LensView>,
    ) -> u64 {
        let views = self.lens_views.values().chain(unnamed).chain(view);
        self.model_total()
            + self
                .snapshot
                .as_ref()
                .map_or(0, |s| crate::lens_share::model(s, views))
    }

    /// The merge of `expandScope` (without a scene), and what a request that changes the members drops.
    fn merge_lens_members(
        &mut self,
        expanded: crate::scope::expand::Expanded,
    ) -> Result<(), String> {
        let answer =
            self.merge_scope_change(&json!({"op": "expandScope", "scene": false}), expanded)?;
        if answer["ok"] == false {
            return Err(answer["message"]
                .as_str()
                .unwrap_or("The blocks could not be merged")
                .into());
        }
        self.lookups.drop_own();
        self.overview.drop_results();
        self.query_cache.clear();
        self.weight_rest.set(None);
        Ok(())
    }
}
