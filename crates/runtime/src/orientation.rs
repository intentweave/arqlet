//! Provisional (#967): `LayoutOptions::node_orientation`, a rotation and a mirror per node. The view turns the declared ports of
//! such a node (side and offset, from the block's own frame to the scene's); the layout swaps the box of a node turned by 90 or
//! 270 and ranks an edge into a trailing-side port as a back edge (`arqlet_layout`). What the view cannot follow is refused by
//! name, so no drawing is silently wrong.
use arqlet_model::{Graph, LayoutOptions, Mode, NodeShape};
use std::collections::BTreeSet;

/// The declared ports of oriented nodes, turned. A no-op without the option.
pub(crate) fn turn_ports(view: &mut Graph, options: &LayoutOptions) {
    if options.node_orientation.is_empty() {
        return;
    }
    for port in &mut view.ports {
        if let Some(o) = options.node_orientation.get(&port.node_id) {
            (port.side, port.offset) = o.turn(port.side, port.offset);
        }
    }
}

/// Refuses, by name, what the orientation cannot follow: an id the graph lacks, a rotation other than 0, 90, 180, 270, a
/// container, a circle, a node with bus taps, and a node with a port bound to a row or with forwards.
pub(crate) fn check(whole: &Graph, options: &LayoutOptions) -> Result<(), String> {
    // Provisional (#1138): the names outside boxes are checked where the orientation is (they follow it).
    crate::names::check(whole, options)?;
    if options.node_orientation.is_empty() {
        return Ok(());
    }
    let parents: BTreeSet<&str> = whole
        .nodes
        .iter()
        .filter_map(|n| n.parent_id.as_deref())
        .collect();
    for (id, o) in &options.node_orientation {
        let Some(node) = whole.nodes.iter().find(|n| &n.id == id) else {
            return Err(format!("Orientation names an unknown node: {id}"));
        };
        if !o.valid() {
            return Err(format!(
                "Orientation of {id}: rotate must be 0, 90, 180 or 270, not {}",
                o.rotate
            ));
        }
        let area_fixed = matches!(
            whole.area_mode(node.parent_id.as_deref()),
            Ok(Mode::Orientation(_) | Mode::Chooser(_))
        );
        let why = if !area_fixed {
            Some("it lies in an area that is not laid out in ranks")
        } else if parents.contains(id.as_str()) {
            Some("it is a container")
        } else if node.shape == NodeShape::Circle {
            Some("it is a circle")
        } else if whole
            .buses
            .iter()
            .any(|b| b.taps.iter().any(|t| &t.node == id))
        {
            Some("it is the end of a bus tap")
        } else if whole
            .ports
            .iter()
            .any(|p| &p.node_id == id && (p.row.is_some() || !p.forwards.is_empty()))
        {
            Some("it has a row port or forwarded ports")
        } else {
            None
        };
        if let Some(why) = why {
            return Err(format!("Orientation of {id} is not supported: {why}"));
        }
    }
    Ok(())
}
