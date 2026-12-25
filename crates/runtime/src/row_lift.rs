//! #1153, provisional (ADR 0061): a member of a box as an association. `liftRow` draws an edge from a row's port to the node the
//! row names (`Row::target`); `dropRow` takes it away again. The row stays in its box (it is where the edge starts), so no box
//! changes its size.
//!
//! The edge is an edge of the source graph like any other, bound at its source to a port `lift:<edge id>` on the row, so the
//! graph itself says which row an edge was lifted from; no other state is kept. The labels the host gives go into
//! `options.edgeLabels` and `options.edgeEndLabels`. The drawing is continued where it can be (`arqlet_layout::patch_in_place`):
//! no box moves. Where it cannot, the view is laid out whole and the answer says why (`declined`) and what moved (`moved`).
use crate::lens_render::{places, Report};
use crate::toggle_carry::{insert_report, report_of};
use arqlet_model::{Edge, EdgeEndLabels, EdgePorts, Graph, LabelSpec, Port, PortSide, Snapshot};
use serde_json::{json, Map, Value};
use std::collections::BTreeSet;

/// The id of the port a lifted edge starts at.
fn port_id(edge_id: &str) -> String {
    format!("lift:{edge_id}")
}

/// The edge of a `liftRow` request.
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Lifted {
    id: String,
    kind: String,
    #[serde(default)]
    label: Option<LabelSpec>,
    #[serde(default)]
    end_labels: Option<EdgeEndLabels>,
}

pub(crate) fn is_op(op: Option<&str>) -> bool {
    matches!(op, Some("liftRow" | "dropRow"))
}

/// The snapshot after the request, with what it did to the places of the boxes. `snapshot` is not changed.
pub(crate) fn run(snapshot: &Snapshot, v: &Value) -> Result<(Snapshot, Report), String> {
    let op = v["op"].as_str().unwrap_or_default();
    let expected = v["expectedRevision"]
        .as_u64()
        .ok_or("Missing expectedRevision")?;
    let layout = v["expectedLayoutVersion"]
        .as_u64()
        .ok_or("Missing expectedLayoutVersion")?;
    crate::check_current(snapshot, expected, layout)?;
    if snapshot.full_graph.is_some()
        || snapshot.compact_whole.is_some()
        || snapshot.partial.is_some()
        || (snapshot.source_digest.is_some() && snapshot.source_graph.is_none())
    {
        return Err(format!(
            "{op} needs the whole source graph in the snapshot (not a bounded, compact or scope view, nor a source left out)"
        ));
    }
    let node = v["nodeId"].as_str().ok_or("Missing nodeId")?;
    let row_id = v["rowId"].as_str().ok_or("Missing rowId")?;
    let mut source: Graph = snapshot
        .source_graph
        .as_deref()
        .unwrap_or(&snapshot.graph)
        .clone();
    if !source.nodes.iter().any(|n| n.id == node) {
        return Err(format!("Unknown node: {node}"));
    }
    let row = snapshot
        .options
        .node_rows
        .get(node)
        .and_then(|rows| rows.iter().find(|r| r.id == row_id))
        .ok_or_else(|| format!("Unknown row {row_id} of node {node}"))?;
    let lifted = source.edge_ports.iter().find_map(|b| {
        let id = port_id(&b.edge_id);
        (b.source_port.as_deref() == Some(id.as_str())
            && source
                .ports
                .iter()
                .any(|p| p.id == id && p.node_id == node && p.row.as_deref() == Some(row_id)))
        .then(|| b.edge_id.clone())
    });
    let mut options = snapshot.options.clone();
    let drop = op == "dropRow";
    if drop {
        let edge = lifted.ok_or_else(|| format!("Row {row_id} of node {node} is not lifted"))?;
        source.edges.retain(|e| e.id != edge);
        source.edge_ports.retain(|b| b.edge_id != edge);
        source.ports.retain(|p| p.id != port_id(&edge));
        options.edge_labels.remove(&edge);
        options.edge_end_labels.remove(&edge);
    } else {
        let target = row
            .target
            .clone()
            .ok_or_else(|| format!("Row {row_id} of node {node} has no target"))?;
        if !source.nodes.iter().any(|n| n.id == target) {
            return Err(format!(
                "The target of row {row_id} of node {node} is not a node of the graph: {target}"
            ));
        }
        if let Some(edge) = lifted {
            return Err(format!(
                "Row {row_id} of node {node} is lifted already, as edge {edge}"
            ));
        }
        let edge: Lifted =
            serde_json::from_value(v["edge"].clone()).map_err(|e| format!("edge: {e}"))?;
        if edge.id.is_empty() {
            return Err("edge: id must not be empty".into());
        }
        if source.edges.iter().any(|e| e.id == edge.id)
            || snapshot.open_edges.iter().any(|e| e.id == edge.id)
        {
            return Err(format!("An edge with this id exists: {}", edge.id));
        }
        let ends = edge
            .end_labels
            .iter()
            .flat_map(|e| [&e.source, &e.target])
            .flatten();
        if edge
            .label
            .iter()
            .chain(ends)
            .any(|l| ![l.width, l.height].iter().all(|x| x.is_finite() && *x > 0.))
        {
            return Err("edge: a label needs a finite positive width and height".into());
        }
        let (Some(from), Some(to)) = (snapshot.boxes.get(node), snapshot.boxes.get(&target)) else {
            return Err(format!(
                "The view does not show both {node} and {target}: open their containers first"
            ));
        };
        // The side of the box towards the target (their places in the same frame or not, only the side depends on it).
        let side = if target != node && to.x + to.width / 2. < from.x + from.width / 2. {
            PortSide::Left
        } else {
            PortSide::Right
        };
        source.ports.push(Port {
            id: port_id(&edge.id),
            node_id: node.into(),
            side,
            offset: 0.5,
            row: Some(row_id.into()),
            forwards: Vec::new(),
        });
        source.edge_ports.push(EdgePorts {
            edge_id: edge.id.clone(),
            source_port: Some(port_id(&edge.id)),
            ..Default::default()
        });
        if let Some(label) = edge.label {
            options.edge_labels.insert(edge.id.clone(), label);
        }
        if let Some(ends) = edge.end_labels {
            options.edge_end_labels.insert(edge.id.clone(), ends);
        }
        source.edges.push(Edge {
            id: edge.id,
            kind: edge.kind,
            source: node.into(),
            target: Some(target),
            weight: None,
        });
    }
    let was = places(snapshot)?;
    let (after, declined) = lay_out(snapshot, source, options, drop)?;
    let report = report_of(&was, &places(&after)?, 0., declined);
    Ok((after, report))
}

/// The drawing of the changed graph, with why it was not continued (`None`: no box moved).
fn lay_out(
    before: &Snapshot,
    source: Graph,
    options: arqlet_model::LayoutOptions,
    drop: bool,
) -> Result<(Snapshot, Option<String>), String> {
    let mut before = before.clone();
    // As `protocol::handle` does: the layout sees a bus line as a node, the answer gives the view.
    arqlet_layout::expand_bus_lines(&mut before);
    let abstracting = crate::abstracts(&options);
    let view = crate::project_view(&source, &before.collapsed_ids, &options, abstracting)?;
    let graph = view.projected;
    let in_place = if abstracting {
        Err("an abstracting view (groups, communities, levels of detail or lifted edges) is laid out whole".to_string())
    } else if !before.hub_refs.is_empty()
        || !before.straight_edges.is_empty()
        || !before.bus_lines.is_empty()
        || !options.pins.is_empty()
        || !options.focus_places.is_empty()
        || options.bundling != arqlet_model::Bundling::None
    {
        Err("pins, bundles, buses, hubs or straight edges".to_string())
    } else {
        // A drop gives back the drawing a fresh layout of the graph makes (the first answer of an import) when that leaves
        // every box, and every route away from the dropped edge, where it is.
        let fresh = if drop {
            let fresh = arqlet_layout::compute(&graph, None, &BTreeSet::new(), &options)?;
            same_elsewhere(&before, &fresh).then_some(fresh)
        } else {
            None
        };
        match fresh {
            Some(fresh) => Ok(fresh),
            None => {
                let mut with = options.clone();
                with.patch_with_ports = true;
                arqlet_layout::patch_in_place(&graph, &before, &with)
            }
        }
    };
    let (mut after, declined) = match in_place {
        Ok(laid) => (laid, None),
        Err(why) => {
            let dirty = graph.nodes.iter().map(|n| n.id.clone()).collect();
            let laid = arqlet_layout::compute(&graph, Some(&before), &dirty, &options)?;
            (laid, Some(why))
        }
    };
    after.options = options;
    after.collapsed_ids = view.collapsed.into_iter().collect();
    after.revision = before.revision.checked_add(1).ok_or("Revision overflow")?;
    after.base_revision = Some(before.revision);
    after.layout_version = before
        .layout_version
        .checked_add(1)
        .ok_or("Layout version overflow")?;
    after.omitted_unresolved_edges = before.omitted_unresolved_edges;
    after.source_graph = Some(source.into());
    after.inherit_bounds(&before);
    arqlet_layout::apply_bus_lines(&mut after);
    Ok((after, declined))
}

/// Whether `fresh` has every box of `before` in its place and every route `before` shares with it between other boxes than
/// those of the edges that differ.
fn same_elsewhere(before: &Snapshot, fresh: &Snapshot) -> bool {
    let ids =
        |s: &Snapshot| -> BTreeSet<String> { s.routes.iter().map(|r| r.id.clone()).collect() };
    let changed = ids(before)
        .symmetric_difference(&ids(fresh))
        .cloned()
        .collect::<BTreeSet<_>>();
    let touched: BTreeSet<&str> = before
        .graph
        .edges
        .iter()
        .filter(|e| changed.contains(&e.id))
        .flat_map(|e| [Some(e.source.as_str()), e.target.as_deref()])
        .flatten()
        .collect();
    let elsewhere: BTreeSet<&str> = before
        .graph
        .edges
        .iter()
        .filter(|e| {
            !touched.contains(e.source.as_str())
                && e.target.as_deref().is_none_or(|t| !touched.contains(t))
        })
        .map(|e| e.id.as_str())
        .collect();
    before.boxes == fresh.boxes
        && before
            .routes
            .iter()
            .filter(|r| elsewhere.contains(r.id.as_str()))
            .all(|r| {
                fresh
                    .routes
                    .iter()
                    .any(|f| f.id == r.id && f.points == r.points)
            })
}

/// The keys of the report, for a session's answer.
pub(crate) fn report_into(answer: &mut Value, report: Report) {
    if let Some(map) = answer.as_object_mut() {
        insert_report(map, report);
    }
}

/// The answer of `dispatch`: the snapshot and the report.
pub(crate) fn response(v: &Value) -> Value {
    let answer = || -> Result<Value, String> {
        let snapshot: Snapshot =
            serde_json::from_value(v["snapshot"].clone()).map_err(|e| format!("snapshot: {e}"))?;
        let (after, report) = run(&snapshot, v)?;
        let mut out = Map::new();
        out.insert("ok".into(), json!(true));
        out.insert(
            "snapshot".into(),
            serde_json::to_value(&after).map_err(|e| e.to_string())?,
        );
        insert_report(&mut out, report);
        Ok(Value::Object(out))
    };
    answer().unwrap_or_else(|e| json!({"ok": false, "error": e}))
}
