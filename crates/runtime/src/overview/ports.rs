//! Provisional (#532, ADR 0034 section 14, the second step): level 3 of the drill-down, `leafShape: "ports"`. Leaves are boxes sized
//! by their rows (`nodeRows`), the graph's declared ports sit on the sides of the boxes, and the edges between two shown leaves attach to
//! them. Nothing is assigned here: ports the layered engine would choose are not drawn (an end without a declared port attaches to its
//! box), several row ports on one row all sit at the middle of the row, and no route or bend exists.
use arqlet_model::StableSort;
use arqlet_model::{
    row_bounds, Graph, Overview, OverviewPorts, OverviewRows, PortSide, Rect, Row, ROW_GAP,
    ROW_PADDING,
};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};

/// The rows of the leaves of a request, by node id, with the node's index in the hierarchy.
pub(super) type NodeRows = BTreeMap<String, (usize, Vec<Row>)>;

/// The `nodeRows` of a request, checked as the layered operations check rows (ADR 0011): a known leaf, rows with unique ids and finite
/// sizes above 0; and the graph's row ports: the node has that row, the port is on the left or right side. Empty without the key.
pub(super) fn read_rows(
    v: &Value,
    h: &arqlet_layout::overview::Hierarchy,
    source: &Graph,
) -> Result<NodeRows, String> {
    let given: BTreeMap<String, Vec<Row>> = match v.get("nodeRows") {
        None | Some(Value::Null) => return Ok(NodeRows::new()),
        Some(rows) => serde_json::from_value(rows.clone()).map_err(|e| {
            format!(
                "Overview nodeRows must map node ids to lists of rows ({{id, width, height}}): {e}"
            )
        })?,
    };
    let at: HashMap<&str, usize> = h
        .ids
        .iter()
        .take(h.real)
        .enumerate()
        .map(|(i, id)| (id.as_str(), i))
        .collect();
    let mut rows = NodeRows::new();
    for (node, list) in given {
        let Some(&i) = at.get(node.as_str()) else {
            return Err(format!("Overview nodeRows names an unknown node: {node}"));
        };
        if !h.children[i].is_empty() {
            return Err(format!(
                "Overview nodeRows: rows belong to a leaf node, and {node} has children"
            ));
        }
        let mut seen = HashSet::new();
        for row in &list {
            if row.id.is_empty() || !seen.insert(row.id.as_str()) {
                return Err(format!(
                    "Overview nodeRows: row ids of {node} must be non-empty and unique: {}",
                    row.id
                ));
            }
            if ![row.width, row.height]
                .iter()
                .all(|x| x.is_finite() && *x > 0.)
            {
                return Err(format!(
                    "Overview nodeRows: row {} of {node} needs a finite positive width and height",
                    row.id
                ));
            }
        }
        rows.insert(node, (i, list));
    }
    // A row port on a leaf that has rows must name one of them, on the left or right side. A row port on a leaf without rows in
    // `nodeRows` (hidden, cut away, or not filled by the host yet) is not checked, and a shown one is drawn as a plain side port.
    for port in &source.ports {
        let Some(row) = &port.row else {
            continue;
        };
        let Some((_, list)) = rows.get(&port.node_id).filter(|(_, l)| !l.is_empty()) else {
            continue;
        };
        if !list.iter().any(|r| &r.id == row) {
            return Err(format!(
                "Overview port {} binds to row {row}, which {} does not have in nodeRows",
                port.id, port.node_id
            ));
        }
        if !matches!(port.side, PortSide::Left | PortSide::Right) {
            return Err(format!(
                "Overview port {} binds to row {row}: a row port sits on the left or right side",
                port.id
            ));
        }
    }
    Ok(rows)
}

/// The size of a leaf box from its rows: the layered engine's rule for a node with rows (ADR 0011).
pub(super) fn box_of(rows: &[Row]) -> (f64, f64) {
    let width = rows.iter().map(|r| r.width).fold(0., f64::max) + 2. * ROW_PADDING;
    let height = rows.iter().map(|r| r.height).sum::<f64>()
        + ROW_GAP * rows.len().saturating_sub(1) as f64
        + 2. * ROW_PADDING;
    (width, height)
}

fn round(x: f64) -> f64 {
    (x * 100.).round() / 100.
}

/// Provisional (#830): puts the rows of the shown leaves in `o.rows`. A leaf's rows lie in its box (the answer's `boxWidth` and
/// `boxHeight`), or, for a disc, in the box its rows need centred on the disc: the rectangle inscribed in it, since the disc's
/// radius is that box's half diagonal. Leaves the answer as it is when no shown leaf has rows.
pub(super) fn attach_rows(o: &mut Overview, rows: &NodeRows) {
    if rows.is_empty() {
        return;
    }
    let at: HashMap<&str, usize> = o
        .ids
        .iter()
        .enumerate()
        .map(|(i, id)| (id.as_str(), i))
        .collect();
    let mut out = OverviewRows::default();
    // In the order of the answer's `ids`, not of the request's map.
    let mut shown: Vec<(usize, &Vec<Row>)> = rows
        .iter()
        .filter(|(_, (_, list))| !list.is_empty())
        .filter_map(|(id, (_, list))| at.get(id.as_str()).map(|&i| (i, list)))
        .collect();
    shown.stable_sort_by_key(|(i, _)| *i);
    for (i, list) in shown {
        let (w, h) = match (&o.box_width, &o.box_height) {
            (Some(w), Some(h)) => (w[i], h[i]),
            _ => {
                let (w, h) = box_of(list);
                (round(w), round(h))
            }
        };
        let frame = Rect {
            x: o.x[i] - w / 2.,
            y: o.y[i] - h / 2.,
            width: w,
            height: h,
        };
        for (row, (id, b)) in list.iter().zip(row_bounds(&frame, list)) {
            out.node.push(i as u32);
            out.ids.push(id);
            out.label.push(row.label.clone());
            out.x.push(round(b.x));
            out.y.push(round(b.y));
            out.width.push(round(b.width));
            out.height.push(round(b.height));
        }
    }
    if !out.ids.is_empty() {
        o.rows = Some(out);
    }
}

/// Puts the declared ports of the shown leaves on `o` and attaches to them the edges between two shown leaves. Edges that differ in
/// their ports stay apart (the answer's edges come merged by pair); an edge with an end lifted to a cluster has no port. Leaves `o`
/// as it is when no shown leaf has a declared port.
pub(super) fn attach(o: &mut Overview, source: &Graph, rows: &NodeRows) {
    let (Some(widths), Some(heights)) = (&o.box_width, &o.box_height) else {
        return;
    };
    let leaf: HashMap<&str, usize> = o
        .ids
        .iter()
        .enumerate()
        .filter(|(i, _)| widths[*i] > 0.)
        .map(|(i, id)| (id.as_str(), i))
        .collect();
    let mut ports = OverviewPorts::default();
    let mut index: HashMap<&str, i32> = HashMap::new();
    for port in &source.ports {
        let Some(&node) = leaf.get(port.node_id.as_str()) else {
            continue;
        };
        // The rounded size of the answer is used, where the layered engine uses the unrounded one: a difference below 0.01.
        let (w, h) = (widths[node], heights[node]);
        let offset = if port.offset.is_finite() {
            port.offset.clamp(0., 1.)
        } else {
            0.5
        };
        let (left, top) = (o.x[node] - w / 2., o.y[node] - h / 2.);
        let row = port.row.as_deref().and_then(|id| {
            let list = rows.get(&port.node_id).map(|(_, l)| l.as_slice())?;
            let box_rect = Rect {
                x: left,
                y: top,
                width: w,
                height: h,
            };
            row_bounds(&box_rect, list)
                .into_iter()
                .find(|(row, _)| row == id)
                .map(|(_, b)| b)
        });
        let (x, y) = match (port.side, row) {
            (PortSide::Left, Some(r)) => (left, r.y + r.height / 2.),
            (PortSide::Right, Some(r)) => (left + w, r.y + r.height / 2.),
            (PortSide::Left, None) => (left, top + h * offset),
            (PortSide::Right, None) => (left + w, top + h * offset),
            (PortSide::Top, _) => (left + w * offset, top),
            (PortSide::Bottom, _) => (left + w * offset, top + h),
        };
        index.insert(port.id.as_str(), ports.ids.len() as i32);
        ports.ids.push(port.id.clone());
        ports.node.push(node as u32);
        ports.side.push(port.side);
        ports.x.push(round(x));
        ports.y.push(round(y));
    }
    if ports.ids.is_empty() {
        return;
    }
    // The edges that name a port, by id; the pairs of shown leaves they run between.
    let bound: HashMap<&str, (Option<i32>, Option<i32>)> = source
        .edge_ports
        .iter()
        .filter_map(|b| {
            let port = |p: &Option<String>| p.as_deref().and_then(|p| index.get(p).copied());
            let ends = (port(&b.source_port), port(&b.target_port));
            (ends != (None, None)).then_some((b.edge_id.as_str(), ends))
        })
        .collect();
    // Per pair of ends, the groups of edges with the same ports, in the order of the first edge of each group.
    let mut groups: HashMap<(&str, &str), Vec<((i32, i32), (u32, &str))>> = HashMap::new();
    if !bound.is_empty() {
        let mut pairs: HashSet<(&str, &str)> = HashSet::new();
        for e in source.edges.iter() {
            if let (true, Some(t)) = (bound.contains_key(e.id.as_str()), e.target.as_deref()) {
                if leaf.contains_key(e.source.as_str()) && leaf.contains_key(t) {
                    pairs.insert((e.source.as_str(), t));
                }
            }
        }
        for e in source.edges.iter() {
            let Some(t) = e.target.as_deref() else {
                continue;
            };
            if !pairs.contains(&(e.source.as_str(), t)) {
                continue;
            }
            let (sp, tp) = bound.get(e.id.as_str()).copied().unwrap_or((None, None));
            // A port of another node than the edge's end is no port of this edge.
            let on = |p: Option<i32>, end: &str| {
                p.filter(|&p| leaf.get(end) == Some(&(ports.node[p as usize] as usize)))
                    .unwrap_or(-1)
            };
            let key = (on(sp, e.source.as_str()), on(tp, t));
            let list = groups.entry((e.source.as_str(), t)).or_default();
            match list.iter_mut().find(|(k, _)| *k == key) {
                Some((_, entry)) => entry.0 = entry.0.saturating_add(e.count() as u32),
                None => list.push((key, (e.count() as u32, e.kind.as_str()))),
            }
        }
    }
    let data = o.edge_kind.is_some();
    let mut table: Vec<String> = Vec::new();
    let mut kinds: Vec<u32> = Vec::new();
    let mut weights: Vec<u32> = Vec::new();
    let mut edges: Vec<u32> = Vec::new();
    let mut kind_at: HashMap<String, u32> = HashMap::new();
    let mut kind_of = |name: &str| -> u32 {
        *kind_at.entry(name.to_string()).or_insert_with(|| {
            table.push(name.to_string());
            table.len() as u32 - 1
        })
    };
    // Provisional (#731): a line that is split by ports is not named (its parts are the graph's edges per port pair); one that is
    // not keeps the edges it stands for.
    let before = o.edge_origins.take();
    let mut origins = arqlet_model::OverviewEdgeOrigins::default();
    for (k, pair) in o.edges.chunks_exact(2).enumerate() {
        let (a, b) = (pair[0], pair[1]);
        let split = if leaf_pair(&leaf, &o.ids, a, b) {
            groups.get(&(o.ids[a as usize].as_str(), o.ids[b as usize].as_str()))
        } else {
            None
        };
        match split {
            Some(split) => {
                for &((sp, tp), (count, kind)) in split {
                    edges.extend([a, b]);
                    ports.edge_source.push(sp);
                    ports.edge_target.push(tp);
                    origins.first.push(0);
                    origins
                        .more
                        .insert(origins.first.len() as u32 - 1, Vec::new());
                    if data {
                        kinds.push(kind_of(kind));
                        weights.push(count);
                    }
                }
            }
            None => {
                edges.extend([a, b]);
                ports.edge_source.push(-1);
                ports.edge_target.push(-1);
                let members = before
                    .as_ref()
                    .map_or_else(|| vec![k as u32], |b| b.members(k));
                origins.first.push(members[0]);
                if members.len() > 1 {
                    origins.more.insert(origins.first.len() as u32 - 1, members);
                }
                if data {
                    let was = o.edge_kind.as_ref().map_or(0, |ks| ks[k]) as usize;
                    let name = o.edge_kinds.as_ref().map_or("", |t| t[was].as_str());
                    kinds.push(kind_of(name));
                    weights.push(o.edge_weight.as_ref().map_or(1, |w| w[k]));
                }
            }
        }
    }
    drop(kind_of);
    o.stats.edges = (edges.len() / 2) as u32;
    o.edges = edges;
    // Without origins (a cut aggregated the lines) nothing is named.
    o.edge_origins = before.is_some().then_some(origins);
    if data {
        o.edge_kinds = Some(table);
        o.edge_kind = Some(kinds);
        o.edge_weight = weights.iter().any(|&w| w > 1).then_some(weights);
    }
    o.ports = Some(ports);
}

/// Whether both ends of an edge are shown leaves.
fn leaf_pair(leaf: &HashMap<&str, usize>, ids: &[String], a: u32, b: u32) -> bool {
    [a, b]
        .iter()
        .all(|&i| leaf.get(ids[i as usize].as_str()) == Some(&(i as usize)))
}
