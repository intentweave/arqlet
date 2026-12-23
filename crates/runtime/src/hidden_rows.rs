//! Provisional (#926, #927): rows (`nodeRows`) and ids that name a node the view does not show.
//!
//! Rows of a node of the graph that the view does not show (level of detail, limit, collapsed, filtered) are accepted and kept
//! in the options: they apply when the node is shown. Rows of an id that is not in the graph at all are refused by name (an
//! import and a `configure`). A refusal says per reason how many ids it refused and names a few of them.
use arqlet_model::{Graph, Snapshot};
use std::collections::{BTreeMap, BTreeSet};

/// How many example ids a refusal names per reason.
const EXAMPLES: usize = 3;

/// Why the view does not show a node.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Reason {
    Unknown,
    LevelOfDetail,
    Limit,
    Collapsed,
    Filtered,
    NotShown,
}

impl Reason {
    fn text(self) -> &'static str {
        match self {
            Reason::Unknown => "unknown (not in the graph)",
            Reason::LevelOfDetail => "hidden by levelOfDetail",
            Reason::Limit => "cut by limit",
            Reason::Collapsed => "collapsed",
            Reason::Filtered => "filtered",
            Reason::NotShown => "not shown",
        }
    }
}

/// The refusal: the first id, then per reason the count and up to `EXAMPLES` ids.
fn refusal(head: &str, refused: &[(Reason, &str)]) -> String {
    let mut by: BTreeMap<Reason, Vec<&str>> = BTreeMap::new();
    for (reason, id) in refused {
        by.entry(*reason).or_default().push(id);
    }
    let parts: Vec<String> = by
        .iter()
        .map(|(reason, ids)| {
            let shown: Vec<&str> = ids.iter().copied().take(EXAMPLES).collect();
            let more = if ids.len() > EXAMPLES { ", ..." } else { "" };
            format!(
                "{}: {} ({}{})",
                reason.text(),
                ids.len(),
                shown.join(", "),
                more
            )
        })
        .collect();
    format!("{head}: {}; per reason, {}", refused[0].1, parts.join("; "))
}

/// An import or a `configure` with rows: every row names a node of the whole graph. Nodes the view does not show are not looked
/// at further (their rows wait); whether a node takes rows as a leaf is judged by the layout, on the graph it shows (a closed
/// container is a leaf there).
fn check_known(known: &dyn Fn(&str) -> bool, rows: &BTreeSet<&str>) -> Result<(), String> {
    let unknown: Vec<(Reason, &str)> = rows
        .iter()
        .filter(|id| !known(id))
        .map(|id| (Reason::Unknown, *id))
        .collect();
    if unknown.is_empty() {
        return Ok(());
    }
    Err(refusal("Rows name an unknown node", &unknown))
}

/// `check_rows` for the rows of options.
pub(crate) fn check_option_rows(
    whole: &Graph,
    options: &arqlet_model::LayoutOptions,
) -> Result<(), String> {
    if options.node_rows.is_empty() && options.folded_compartments.is_empty() {
        return Ok(());
    }
    let ids: BTreeSet<&str> = whole.nodes.iter().map(|n| n.id.as_str()).collect();
    check_option_rows_in(&|id| ids.contains(id), options)
}

/// The ids of the whole graph of a snapshot, flat, chunked or compact.
fn whole_ids(snapshot: &Snapshot) -> BTreeSet<String> {
    if let Some(compact) = snapshot.compact_read() {
        let lists = compact.lists();
        (0..lists.node_count()).map(|i| lists.node_id(i)).collect()
    } else if let Some(full) = &snapshot.full_graph {
        full.nodes().iter().map(|n| n.id.clone()).collect()
    } else {
        snapshot
            .whole_graph()
            .nodes
            .iter()
            .map(|n| n.id.clone())
            .collect()
    }
}

/// `check_option_rows` for the whole graph of a snapshot, in whatever form it is held.
pub(crate) fn check_snapshot_rows(
    snapshot: &Snapshot,
    options: &arqlet_model::LayoutOptions,
) -> Result<(), String> {
    if options.node_rows.is_empty() && options.folded_compartments.is_empty() {
        return Ok(());
    }
    let ids = whole_ids(snapshot);
    check_option_rows_in(&|id| ids.contains(id), options)
}

fn check_option_rows_in(
    known: &dyn Fn(&str) -> bool,
    options: &arqlet_model::LayoutOptions,
) -> Result<(), String> {
    let rows: BTreeSet<&str> = options.node_rows.keys().map(String::as_str).collect();
    check_known(known, &rows)?;
    arqlet_layout::check_folded_compartments(options)?;
    // The rows of a node that is not shown are looked at by the layout when it is; refuse a bad one now, with the call.
    for (node, list) in &options.node_rows {
        let mut seen = BTreeSet::new();
        for row in list {
            if row.id.is_empty() || !seen.insert(row.id.as_str()) {
                return Err(format!(
                    "Row IDs of {node} must be non-empty and unique: {}",
                    row.id
                ));
            }
            if ![row.width, row.height]
                .iter()
                .all(|v| v.is_finite() && *v > 0.)
            {
                return Err(format!(
                    "Row {} of {node} needs a finite positive width and height",
                    row.id
                ));
            }
        }
    }
    Ok(())
}

/// The ids of a request (pins, hints) that the view of `snapshot` does not have: refused with the reason per id. `what` names
/// the kind of id ("Pin", "Order hint", "Layer hint").
pub(crate) fn check_view_ids<'a>(
    snapshot: &Snapshot,
    what: &str,
    ids: impl Iterator<Item = &'a String>,
) -> Result<(), String> {
    let shown: BTreeSet<&str> = snapshot.graph.nodes.iter().map(|n| n.id.as_str()).collect();
    let missing: Vec<&String> = ids.filter(|id| !shown.contains(id.as_str())).collect();
    if missing.is_empty() {
        return Ok(());
    }
    let known = whole_ids(snapshot);
    let flat = snapshot.compact_whole.is_none() && !snapshot.chunked_pending();
    let refused: Vec<(Reason, &str)> = missing
        .iter()
        .map(|id| {
            let reason = if !known.contains(id.as_str()) {
                Reason::Unknown
            } else if flat {
                reason(snapshot, id)
            } else {
                Reason::NotShown
            };
            (reason, id.as_str())
        })
        .collect();
    let head = if refused.iter().all(|(r, _)| *r == Reason::Unknown) {
        format!("{what} names an unknown node")
    } else {
        format!("{what} names a node the view does not show")
    };
    Err(refusal(&head, &refused))
}

fn reason(snapshot: &Snapshot, id: &str) -> Reason {
    let whole = snapshot.whole_graph();
    let nodes: BTreeMap<&str, &arqlet_model::Node> =
        whole.nodes.iter().map(|n| (n.id.as_str(), n)).collect();
    let Some(node) = nodes.get(id) else {
        return Reason::Unknown;
    };
    let hidden = &snapshot.options.hidden;
    let mut at = Some(*node);
    while let Some(n) = at {
        if hidden.nodes.contains(&n.id) || hidden.node_kinds.contains(&n.kind) {
            return Reason::Filtered;
        }
        at = n.parent_id.as_deref().and_then(|p| nodes.get(p).copied());
    }
    let mut at = node.parent_id.as_deref();
    while let Some(p) = at {
        if snapshot.collapsed_ids.iter().any(|c| c == p) {
            return Reason::Collapsed;
        }
        at = nodes.get(p).and_then(|n| n.parent_id.as_deref());
    }
    // A bounded view keeps its selection as the source graph: a node outside it was cut by the limit, one inside it was hidden
    // by something else.
    let selected = snapshot
        .source_graph
        .as_ref()
        .is_some_and(|g| g.nodes.iter().any(|n| n.id == id));
    if snapshot.source_bounded.is_some() && !selected {
        Reason::Limit
    } else if snapshot.options.level_of_detail.is_some() {
        Reason::LevelOfDetail
    } else {
        Reason::NotShown
    }
}
