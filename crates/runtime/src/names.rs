//! Provisional (#1138): `LayoutOptions::node_names`, the name of a block outside its box. The layout places such a node with its
//! footprint (box and name), the ports lie on the box inside it, and the scene gives the box and lists the name as a label of
//! kind `name`. What the footprint cannot follow is refused by name, so no drawing is silently wrong.
use arqlet_model::{Graph, LayoutOptions, NameLayout, NodeShape};
use std::collections::BTreeSet;

/// Refuses, by name: a node the graph lacks, a size that is not a finite number of 0 to 10000 units, a container, a shape other
/// than a rectangle, a node with rows, text or a collapsed size, a node turned by an invalid rotation, and a declared port on the
/// side the name takes (a line from it would run through the name).
pub(crate) fn check(whole: &Graph, options: &LayoutOptions) -> Result<(), String> {
    let Some(names) = NameLayout::of(options) else {
        return Ok(());
    };
    let parents: BTreeSet<&str> = whole
        .nodes
        .iter()
        .filter_map(|n| n.parent_id.as_deref())
        .collect();
    for (id, name) in &options.node_names {
        let Some(node) = whole.nodes.iter().find(|n| &n.id == id) else {
            return Err(format!("Name of an unknown node: {id}"));
        };
        if ![name.width, name.height]
            .iter()
            .all(|v| v.is_finite() && *v > 0. && *v <= 10000.)
        {
            return Err(format!(
                "Name of {id}: width and height must be finite numbers above 0 and up to 10000"
            ));
        }
        if let Some(o) = options.node_orientation.get(id) {
            if !o.valid() {
                return Err(format!(
                    "Orientation of {id}: rotate must be 0, 90, 180 or 270, not {}",
                    o.rotate
                ));
            }
        }
        let why = if parents.contains(id.as_str()) {
            Some("it is a container")
        } else if node.shape != NodeShape::Rect {
            Some("its shape is not a rectangle")
        } else if options.node_rows.get(id).is_some_and(|r| !r.is_empty()) {
            Some("it has rows")
        } else if options.node_text.contains_key(id) {
            Some("it has a text block")
        } else if options.collapsed_sizes.contains_key(id) {
            Some("it has a collapsed size")
        } else {
            None
        };
        if let Some(why) = why {
            return Err(format!("Name of {id} is not supported: {why}"));
        }
        // The ports are declared in the block's own frame; the orientation turns them to the scene's.
        let side = names.side(id).expect("the node has a name");
        for port in whole.ports.iter().filter(|p| &p.node_id == id) {
            let turned = options
                .node_orientation
                .get(id)
                .map_or(port.side, |o| o.turn(port.side, port.offset).0);
            if turned == side {
                return Err(format!(
                    "Name of {id} lies on its {side:?} side, where port {} is declared: a line from the port would run through the name",
                    port.id
                ));
            }
        }
    }
    Ok(())
}
