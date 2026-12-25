//! Portable graph and resumable scene contract for the first prototype.
pub mod binary;
pub mod chunked;
pub mod columns;
pub use columns::GraphColumns;
#[doc(hidden)]
pub mod compact;
#[doc(hidden)]
pub mod compact_delta;
pub mod source;
pub use source::SourceGraph;
pub mod read;
pub use read::{is_foreign_ref, GraphRead, GraphRef, Whole, FOREIGN_REF};
pub mod clock;
pub mod detail;
pub mod grouping;
pub mod ids;
pub mod lookup;
pub mod math;
pub mod outline;
pub mod rowhash;
pub mod stable_sort;
pub use stable_sort::StableSort;

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct Node {
    pub id: String,
    pub kind: String,
    pub label: String,
    pub parent_id: Option<String>,
    /// The outline of the node. `rect` (the default, omitted) uses its size as it is; `square` and `circle` use the larger
    /// of its two sizes on both axes. A `triangle` and a `polygon` (#771, provisional) keep the requested size and are drawn
    /// inside their box; their ports lie on the outline. Collision between nodes still uses the bounding rectangle.
    #[serde(default, skip_serializing_if = "NodeShape::is_default")]
    pub shape: NodeShape,
    /// Provisional (#771): the side of its box the apex of a `triangle` lies on, so the way it points (`right` when left out). Read only for a triangle.
    #[serde(default, skip_serializing_if = "Apex::is_default")]
    pub apex: Apex,
    /// Provisional (#771): the corners of a `polygon`, in unit space (x and y in 0 to 1 over the node's box, y down), at
    /// least three, in order around the outline. Required for a polygon, refused for any other shape.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional, type = "Array<[number, number]>"))]
    pub points: Option<Box<Vec<[f64; 2]>>>,
}

/// Provisional (#771): the side of the box where a `triangle` has its apex (in the middle of that side): the way it points.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "lowercase")]
pub enum Apex {
    #[default]
    Right,
    Left,
    Up,
    Down,
}

impl Apex {
    pub fn is_default(&self) -> bool {
        *self == Apex::Right
    }
}

impl Node {
    /// Provisional (#771): the corners of the node's outline in unit space, when it is neither a box nor a disc: a triangle
    /// (by its apex) or a polygon (its points). `None` for the other shapes.
    pub fn unit_outline(&self) -> Option<Vec<(f64, f64)>> {
        unit_outline(self.shape, self.apex, self.points.as_deref())
    }

    /// Provisional (#771): the refusal of a shape whose geometry does not fit it: a polygon needs at least three finite
    /// points inside the unit square, and only a polygon has points.
    pub fn check_shape(&self) -> Result<(), String> {
        let id = &self.id;
        match (self.shape, self.points.as_deref()) {
            (NodeShape::Polygon, Some(points))
                if points.len() >= 3
                    && points
                        .iter()
                        .flatten()
                        .all(|v| v.is_finite() && (0. ..=1.).contains(v)) =>
            {
                polygon_problem(points).map_or(Ok(()), |why| Err(format!("Node {id}: polygon {why}")))
            }
            (NodeShape::Polygon, _) => Err(format!(
                "Node {id}: shape polygon needs `points`: at least three [x, y] in unit space (0 to 1)"
            )),
            (_, Some(_)) => Err(format!("Node {id}: `points` belong to shape polygon only")),
            _ => Ok(()),
        }
    }
}

/// Provisional (#771): what is wrong with the corners of a polygon whose points are in range: no area (under 1e-6 of the unit
/// square), a corner repeated next to itself, a spike (an edge folded back onto the one before it), or edges that cross or
/// touch each other.
fn polygon_problem(p: &[[f64; 2]]) -> Option<&'static str> {
    let n = p.len();
    let at = |i: usize| p[i % n];
    if (0..n).any(|i| at(i) == at(i + 1)) {
        return Some("repeats a point next to itself");
    }
    let cross = |a: [f64; 2], b: [f64; 2], c: [f64; 2]| {
        (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
    };
    for i in 0..n {
        let (a, b, c) = (at(i), at(i + 1), at(i + 2));
        let dot = (b[0] - a[0]) * (c[0] - b[0]) + (b[1] - a[1]) * (c[1] - b[1]);
        if cross(a, b, c).abs() < 1e-12 && dot < 0. {
            return Some("folds an edge back onto the one before it");
        }
    }
    // Two edges that are not neighbours must not meet, not even at a point.
    let on = |a: [f64; 2], b: [f64; 2], q: [f64; 2]| {
        q[0] >= a[0].min(b[0])
            && q[0] <= a[0].max(b[0])
            && q[1] >= a[1].min(b[1])
            && q[1] <= a[1].max(b[1])
    };
    for i in 0..n {
        for j in i + 2..n {
            if i == 0 && j == n - 1 {
                continue;
            }
            let (a, b, c, d) = (at(i), at(i + 1), at(j), at(j + 1));
            let (d1, d2, d3, d4) = (
                cross(c, d, a),
                cross(c, d, b),
                cross(a, b, c),
                cross(a, b, d),
            );
            let proper = ((d1 > 0.) != (d2 > 0.))
                && ((d3 > 0.) != (d4 > 0.))
                && d1 != 0.
                && d2 != 0.
                && d3 != 0.
                && d4 != 0.;
            let touch = (d1 == 0. && on(c, d, a))
                || (d2 == 0. && on(c, d, b))
                || (d3 == 0. && on(a, b, c))
                || (d4 == 0. && on(a, b, d));
            if proper || touch {
                return Some("crosses or touches itself");
            }
        }
    }
    let area = (0..n)
        .map(|i| at(i)[0] * at(i + 1)[1] - at(i + 1)[0] * at(i)[1])
        .sum::<f64>()
        .abs()
        / 2.;
    if area < 1e-6 {
        return Some("has no area");
    }
    None
}

/// The corners of an outline in unit space for a shape that has them (`Node::unit_outline`).
pub fn unit_outline(
    shape: NodeShape,
    apex: Apex,
    points: Option<&Vec<[f64; 2]>>,
) -> Option<Vec<(f64, f64)>> {
    match shape {
        NodeShape::Triangle => Some(match apex {
            Apex::Right => vec![(0., 0.), (1., 0.5), (0., 1.)],
            Apex::Left => vec![(1., 0.), (0., 0.5), (1., 1.)],
            Apex::Up => vec![(0., 1.), (0.5, 0.), (1., 1.)],
            Apex::Down => vec![(0., 0.), (1., 0.), (0.5, 1.)],
        }),
        NodeShape::Polygon => points.map(|p| p.iter().map(|q| (q[0], q[1])).collect()),
        _ => None,
    }
}

/// A row of a leaf node's content (ADR 0011): a piece of the content with its own size, stacked from the top in the order
/// given. The node's size follows from its rows. A row is layout geometry, not a graph node: it takes no part in the
/// arrangement of the diagram.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct Row {
    pub id: String,
    /// The text the row shows. The engine does not read it; it is carried to the viewer.
    #[serde(default)]
    pub label: String,
    pub width: f64,
    pub height: f64,
    /// Provisional (#1150): the compartment (a named group of rows, such as `attributes`) the row belongs to. A compartment
    /// can be folded (`LayoutOptions::folded_compartments`): its rows give way to one header row. Rows of one compartment
    /// need not be adjacent; the header stands where the first of them stood.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compartment: Option<String>,
    /// Provisional (#1150): set only on the header row of a folded compartment (`LayoutOptions::rows_in_use`), never read
    /// from a request: the ids of the rows it stands for. A port bound to one of them sits on the header.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stands_for: Vec<String>,
    /// Provisional (#1153): the node the row's member refers to (its type, when that is a box of its own): `liftRow` draws an
    /// edge from the row to it. The layout does not read it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub target: Option<String>,
}

/// Provisional (#1150): the id of the header row of a folded compartment.
pub fn compartment_header_id(compartment: &str) -> String {
    format!("compartment:{compartment}")
}

fn is_zero(value: &f64) -> bool {
    *value == 0.
}

/// How row ports that share a row and a side are placed (ADR 0011). `peer` orders them by where their peers lie and spreads
/// them over the row; `middle` puts each at the middle of the row. The default is `peer`.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "lowercase")]
pub enum RowPortOrder {
    #[default]
    Peer,
    Middle,
}

impl RowPortOrder {
    pub fn is_default(&self) -> bool {
        *self == RowPortOrder::Peer
    }
}

/// Provisional (#770): which edges are drawn as one net, a trunk with branches and junction points. `off` draws every edge on
/// its own route (and the explicit and `bus`-style buses as before). `sourcePort` also draws the edges that leave one source
/// port as a net: the edges of one source that name the same explicit source port, and the edges of a source that name none
/// (the node's one implicit output), each group from two edges up. Edges in an explicit bus, self-loops and edges without a
/// target stay out. Omitted when `off`.
///
/// Provisional (#1018, partial edge bundling): `targetPort` draws the edges that enter one target port the same way, from the
/// target outward (the edges that enter a target that name the same explicit target port, and those that name none), and
/// `ports` does both ends. With these two the edges of a net also share their line after the trunk, for as long as their
/// routes run side by side: an edge rides the lane of a neighbour that runs on past its own turn (`bus::draw_buses`, a
/// shared stretch over several ranks), where that adds no crossing, bend or node hit and no line shared with an edge outside
/// the net. `sourcePort` is as before.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum Trunks {
    #[default]
    Off,
    SourcePort,
    TargetPort,
    Ports,
}

impl Trunks {
    pub fn is_default(&self) -> bool {
        *self == Trunks::Off
    }

    /// Whether the edges of one source port form nets (`sourcePort`, `ports`).
    pub fn at_source(&self) -> bool {
        matches!(self, Trunks::SourcePort | Trunks::Ports)
    }

    /// Whether the edges of one target port form nets (`targetPort`, `ports`).
    pub fn at_target(&self) -> bool {
        matches!(self, Trunks::TargetPort | Trunks::Ports)
    }

    /// Whether the edges of a net share their line beyond the trunk while their routes run side by side (#1018).
    pub fn merges(&self) -> bool {
        self.at_target()
    }
}

/// Inner padding of a node around its rows, and the gap between two rows.
pub const ROW_PADDING: f64 = 10.;
pub const ROW_GAP: f64 = 4.;

/// The outline of a leaf node (docs/...: step 1 of the shape support). Containers use the same names later.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "lowercase")]
pub enum NodeShape {
    #[default]
    Rect,
    Square,
    Circle,
    /// Provisional: a physical bus (CAN, LIN, FlexRay, …). Laid out as a rectangle, then drawn as a bar past the nodes its
    /// edges attach, with the edges as taps onto it (`Snapshot::bus_lines`).
    #[serde(rename = "busLine")]
    BusLine,
    /// Provisional (#771): a triangle in the node's box, pointing as `Node::apex` says; ports lie on its outline.
    Triangle,
    /// Provisional (#771): a polygon with the corners `Node::points`, in unit space over the node's box.
    Polygon,
}

impl NodeShape {
    /// Provisional: the stable number of the shape (the `u8` of the column forms, ADR 0046 `NODE.shape` and ADR 0048): Rect 0, Square 1,
    /// Circle 2, BusLine 3, Triangle 4, Polygon 5. New shapes get new numbers; none is reused.
    pub fn number(self) -> u8 {
        match self {
            Self::Rect => 0,
            Self::Square => 1,
            Self::Circle => 2,
            Self::BusLine => 3,
            Self::Triangle => 4,
            Self::Polygon => 5,
        }
    }

    /// Provisional: the shape of a number, `None` for a number no shape has (a reader refuses it; it never maps to `Rect`).
    pub fn from_number(n: u8) -> Option<Self> {
        match n {
            0 => Some(Self::Rect),
            1 => Some(Self::Square),
            2 => Some(Self::Circle),
            3 => Some(Self::BusLine),
            4 => Some(Self::Triangle),
            5 => Some(Self::Polygon),
            _ => None,
        }
    }

    fn is_default(&self) -> bool {
        *self == Self::Rect
    }

    /// The size of a node of this shape from its requested size: square and circle take the larger side on both axes.
    pub fn fit(self, width: f64, height: f64) -> (f64, f64) {
        match self {
            Self::Rect | Self::BusLine | Self::Triangle | Self::Polygon => (width, height),
            Self::Square | Self::Circle => {
                let side = width.max(height);
                (side, side)
            }
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct Edge {
    pub id: String,
    pub kind: String,
    pub source: String,
    pub target: Option<String>,
    /// Provisional: how many edges this edge stands for (a pre-aggregated relation), at least 1; 1 when left out. It
    /// counts where edges are counted: a bundled or aggregated route weighs the sum of its edges, and the overview and
    /// the communities pull by it. Omitted from output when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional, type = "number"))]
    pub weight: Option<u32>,
}

impl Edge {
    /// The number of edges this edge stands for (`weight`, 1 when left out).
    pub fn count(&self) -> usize {
        self.weight.map_or(1, |w| w.max(1) as usize)
    }
}
mod shared_vec;
pub use shared_vec::{KeptBlock, Shareable, SharedVec};

/// A graph as it is read: the legacy strategy values in the direction slots are translated here, so that earlier graphs keep
/// their meaning. Anything else is parsed as it is.
#[derive(Deserialize)]
struct GraphWire {
    #[serde(default, rename = "defaultDirection")]
    default_direction: Option<serde_json::Value>,
    #[serde(default, rename = "containerDirections")]
    container_directions: BTreeMap<String, serde_json::Value>,
    #[serde(default, rename = "defaultStrategy")]
    default_strategy: Option<serde_json::Value>,
    #[serde(default, rename = "containerStrategies")]
    container_strategies: BTreeMap<String, serde_json::Value>,
    #[serde(default, rename = "defaultRouting")]
    default_routing: Option<serde_json::Value>,
    #[serde(default, rename = "containerRouting")]
    container_routing: BTreeMap<String, serde_json::Value>,
    #[serde(default)]
    ports: Vec<Port>,
    #[serde(default, rename = "edgePorts")]
    edge_ports: Vec<EdgePorts>,
    nodes: Vec<Node>,
    edges: Vec<Edge>,
    #[serde(default)]
    buses: Vec<Bus>,
    #[serde(default)]
    memberships: Memberships,
}

/// Reads one direction slot: a direction, or a legacy strategy name, which gives a free direction and that strategy.
fn read_slot(
    value: &serde_json::Value,
) -> Result<(DirectionConstraint, Option<LayoutStrategy>), String> {
    // `hybrid` was the compact choice per area, which a free direction is now.
    if value.as_str() == Some("hybrid") {
        return Ok((DirectionConstraint::Free, None));
    }
    match legacy_strategy(value) {
        Some(strategy) => Ok((DirectionConstraint::Free, Some(strategy))),
        None => Ok((parse_direction(value)?, None)),
    }
}

impl TryFrom<GraphWire> for Graph {
    type Error = String;
    fn try_from(wire: GraphWire) -> Result<Self, Self::Error> {
        let (default_direction, legacy_root) = match &wire.default_direction {
            Some(v) => read_slot(v)?,
            None => (DirectionConstraint::default(), None),
        };
        let default_strategy = match (legacy_root, &wire.default_strategy) {
            (Some(_), Some(_)) => {
                return Err(
                    "the root has a legacy strategy in its direction and a defaultStrategy".into(),
                )
            }
            (Some(s), None) => StrategyConstraint::Fixed(s),
            (None, Some(v)) => parse_strategy(v)?,
            (None, None) => StrategyConstraint::default(),
        };
        let mut container_directions = BTreeMap::new();
        let mut container_strategies = BTreeMap::new();
        for (id, value) in &wire.container_directions {
            let (direction, legacy) = read_slot(value)?;
            container_directions.insert(id.clone(), direction);
            if let Some(strategy) = legacy {
                container_strategies.insert(id.clone(), StrategyConstraint::Fixed(strategy));
            }
        }
        // Earlier graphs had one slot per container: a direction there replaced the inherited strategy. A document without any
        // strategy field keeps that meaning: a container with a direction of its own and no strategy is plain.
        let earlier_document =
            wire.default_strategy.is_none() && wire.container_strategies.is_empty();
        if earlier_document {
            for id in container_directions.keys() {
                let legacy_slot = wire
                    .container_directions
                    .get(id)
                    .and_then(|v| v.as_str())
                    .is_some_and(|t| t == "hybrid" || t == "shortest");
                if legacy_slot {
                    continue;
                }
                container_strategies
                    .entry(id.clone())
                    .or_insert(StrategyConstraint::Fixed(LayoutStrategy::None));
            }
        }
        for (id, value) in &wire.container_strategies {
            if container_strategies.contains_key(id) {
                return Err(format!("container {id} has a legacy strategy in its direction and a containerStrategies entry"));
            }
            container_strategies.insert(id.clone(), parse_strategy(value)?);
        }
        let default_routing = match &wire.default_routing {
            Some(v) => Some(parse_routing(v)?),
            None => None,
        };
        let mut container_routing = BTreeMap::new();
        for (id, value) in &wire.container_routing {
            container_routing.insert(id.clone(), parse_routing(value)?);
        }
        Ok(Graph {
            default_direction,
            container_directions,
            default_strategy,
            container_strategies,
            default_routing,
            container_routing,
            ports: wire.ports,
            edge_ports: wire.edge_ports,
            nodes: wire.nodes.into(),
            edges: wire.edges.into(),
            buses: wire.buses,
            memberships: wire.memberships,
        })
    }
}

/// A graph: the canonical data of a view. Direction and layout strategy are two constraints, each set for the root and for
/// containers and inherited by containers that declare nothing (docs/adr/0003-container-direction-constraints.md).
#[derive(Clone, Debug)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Graph {
    #[cfg_attr(
        feature = "ts",
        ts(
            type = "\"lr\" | \"rl\" | \"tb\" | \"bt\" | \"auto\" | Array<\"lr\" | \"rl\" | \"tb\" | \"bt\">"
        )
    )]
    // Optional in the contract: a graph as it is read may leave these out (defaults), and the type serves input too.
    #[cfg_attr(feature = "ts", ts(rename = "defaultDirection"))]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub default_direction: DirectionConstraint,
    #[cfg_attr(
        feature = "ts",
        ts(
            type = "{ [key in string]: \"lr\" | \"rl\" | \"tb\" | \"bt\" | \"auto\" | Array<\"lr\" | \"rl\" | \"tb\" | \"bt\"> }"
        )
    )]
    #[cfg_attr(feature = "ts", ts(rename = "containerDirections"))]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub container_directions: BTreeMap<String, DirectionConstraint>,
    #[cfg_attr(
        feature = "ts",
        ts(
            type = "\"none\" | \"tree\" | \"radial\" | \"organic\" | \"octilinear\" | \"auto\" | Array<\"none\" | \"tree\" | \"radial\" | \"organic\" | \"octilinear\">"
        )
    )]
    #[cfg_attr(feature = "ts", ts(rename = "defaultStrategy"))]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub default_strategy: StrategyConstraint,
    #[cfg_attr(
        feature = "ts",
        ts(
            type = "{ [key in string]: \"none\" | \"tree\" | \"radial\" | \"organic\" | \"octilinear\" | \"auto\" | Array<\"none\" | \"tree\" | \"radial\" | \"organic\" | \"octilinear\"> }"
        )
    )]
    #[cfg_attr(feature = "ts", ts(rename = "containerStrategies"))]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub container_strategies: BTreeMap<String, StrategyConstraint>,
    /// The edge routing of the root and its containers (docs/adr/0005-routing-constraints.md).
    #[cfg_attr(
        feature = "ts",
        ts(
            type = "\"straight\" | \"orthogonal\" | \"roundedOrthogonal\" | \"polyline\" | \"roundedPolyline\" | \"octilinear\" | \"curve\" | \"bus\" | \"auto\" | Array<\"straight\" | \"orthogonal\" | \"roundedOrthogonal\" | \"polyline\" | \"roundedPolyline\" | \"octilinear\" | \"curve\" | \"bus\">"
        )
    )]
    #[cfg_attr(feature = "ts", ts(rename = "defaultRouting"))]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub default_routing: Option<RoutingConstraint>,
    #[cfg_attr(
        feature = "ts",
        ts(
            type = "{ [key in string]: \"straight\" | \"orthogonal\" | \"roundedOrthogonal\" | \"polyline\" | \"roundedPolyline\" | \"octilinear\" | \"curve\" | \"bus\" | \"auto\" | Array<\"straight\" | \"orthogonal\" | \"roundedOrthogonal\" | \"polyline\" | \"roundedPolyline\" | \"octilinear\" | \"curve\" | \"bus\"> }"
        )
    )]
    #[cfg_attr(feature = "ts", ts(rename = "containerRouting"))]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub container_routing: BTreeMap<String, RoutingConstraint>,
    #[cfg_attr(feature = "ts", ts(as = "Option<Vec<Port>>", optional))]
    pub ports: Vec<Port>,
    #[cfg_attr(feature = "ts", ts(rename = "edgePorts"))]
    #[cfg_attr(feature = "ts", ts(as = "Option<Vec<EdgePorts>>", optional))]
    pub edge_ports: Vec<EdgePorts>,
    #[cfg_attr(feature = "ts", ts(as = "Vec<Node>"))]
    pub nodes: SharedVec<Node>,
    #[cfg_attr(feature = "ts", ts(as = "Vec<Edge>"))]
    pub edges: SharedVec<Edge>,
    /// Provisional: explicit buses (ADR 0005): each groups edges drawn on one shared trunk with branches. Membership is never
    /// inferred. Omitted when empty, so earlier documents and drawings do not change.
    #[cfg_attr(feature = "ts", ts(as = "Option<Vec<Bus>>", optional))]
    pub buses: Vec<Bus>,
    /// Provisional (ADR 0022): memberships across the hierarchy — the groupings a node belongs to besides its container,
    /// by dimension. Never inferred, and never a second containment tree. Omitted when empty, so earlier documents and
    /// drawings do not change.
    #[cfg_attr(feature = "ts", ts(as = "Option<Memberships>", optional))]
    pub memberships: Memberships,
}

impl Graph {
    /// Provisional (#349): this graph without its nodes, ports, edges and edge ports (the lists a selection thins out); every
    /// other field as it is. Written without `..`, so a field added to `Graph` has to be placed here.
    pub fn shell(&self) -> Graph {
        Graph {
            default_direction: self.default_direction.clone(),
            container_directions: self.container_directions.clone(),
            default_strategy: self.default_strategy.clone(),
            container_strategies: self.container_strategies.clone(),
            default_routing: self.default_routing.clone(),
            container_routing: self.container_routing.clone(),
            ports: Vec::new(),
            edge_ports: Vec::new(),
            nodes: SharedVec::default(),
            edges: SharedVec::default(),
            buses: self.buses.clone(),
            memberships: self.memberships.clone(),
        }
    }

    /// Provisional (#260): a copy of the graph with `nodes` in place of its own (which are not copied): a view of the
    /// same edges, ports, buses and memberships with other nodes.
    pub fn clone_with_nodes(&self, nodes: impl Into<SharedVec<Node>>) -> Graph {
        Graph {
            default_direction: self.default_direction.clone(),
            container_directions: self.container_directions.clone(),
            default_strategy: self.default_strategy.clone(),
            container_strategies: self.container_strategies.clone(),
            default_routing: self.default_routing.clone(),
            container_routing: self.container_routing.clone(),
            ports: self.ports.clone(),
            edge_ports: self.edge_ports.clone(),
            nodes: nodes.into(),
            edges: self.edges.clone(),
            buses: self.buses.clone(),
            memberships: self.memberships.clone(),
        }
    }
}

/// The graph as it is written. Each direction slot holds a direction, or the legacy `hybrid` or `shortest` where the graph
/// has that strategy with a free direction. The field order is the one of earlier graphs.
#[derive(Serialize)]
struct GraphOut<'a, N: ?Sized, E: ?Sized> {
    #[serde(rename = "defaultDirection")]
    default_direction: serde_json::Value,
    #[serde(rename = "containerDirections")]
    container_directions: BTreeMap<&'a str, serde_json::Value>,
    #[serde(rename = "defaultStrategy", skip_serializing_if = "Option::is_none")]
    default_strategy: Option<serde_json::Value>,
    #[serde(
        rename = "containerStrategies",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    container_strategies: BTreeMap<&'a str, serde_json::Value>,
    #[serde(rename = "defaultRouting", skip_serializing_if = "Option::is_none")]
    default_routing: Option<serde_json::Value>,
    #[serde(
        rename = "containerRouting",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    container_routing: BTreeMap<&'a str, serde_json::Value>,
    ports: &'a Vec<Port>,
    #[serde(rename = "edgePorts")]
    edge_ports: &'a Vec<EdgePorts>,
    nodes: &'a N,
    edges: &'a E,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    buses: &'a Vec<Bus>,
    #[serde(skip_serializing_if = "Memberships::is_empty")]
    memberships: &'a Memberships,
}

/// One direction slot and the strategy it leaves over: the legacy name where it applies, else the two values apart.
///
/// A strategy equal to the default (`none`) is left out, except when `keep_default` says the document sets strategies
/// somewhere: a container that is plain inside an organic root must keep its explicit `none`, or reading the document again
/// gives it the root's strategy.
fn written_slot(
    direction: &DirectionConstraint,
    strategy: Option<&StrategyConstraint>,
    keep_default: bool,
) -> (serde_json::Value, Option<serde_json::Value>) {
    let legacy = match (direction, strategy) {
        (
            DirectionConstraint::Free,
            Some(StrategyConstraint::Fixed(s @ LayoutStrategy::Shortest)),
        ) => Some(*s),
        _ => None,
    };
    match legacy {
        Some(s) => (serde_json::to_value(s).unwrap_or_default(), None),
        None => (
            serde_json::to_value(direction).unwrap_or_default(),
            strategy
                .filter(|st| keep_default || **st != StrategyConstraint::default())
                .map(|st| serde_json::to_value(st).unwrap_or_default()),
        ),
    }
}

impl Serialize for Graph {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.serialize_with(&self.nodes, &self.edges, serializer)
    }
}

impl Graph {
    /// The document of this graph's fields with the given node and edge lists in place of its own (the source graph writes its
    /// chunked lists without making a `Vec` of them: the bytes are those of `Serialize for Graph`).
    pub(crate) fn serialize_with<S, N, E>(
        &self,
        nodes: &N,
        edges: &E,
        serializer: S,
    ) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
        N: Serialize + ?Sized,
        E: Serialize + ?Sized,
    {
        let (default_direction, rest) =
            written_slot(&self.default_direction, Some(&self.default_strategy), false);
        // Whether the document sets a strategy anywhere. Then every container's entry is written, `none` included.
        let sets_strategy = self.default_strategy != StrategyConstraint::default()
            || self
                .container_strategies
                .values()
                .any(|s| *s != StrategyConstraint::default());
        let mut container_directions = BTreeMap::new();
        let mut container_strategies = BTreeMap::new();
        for (id, direction) in &self.container_directions {
            let (value, rest) =
                written_slot(direction, self.container_strategies.get(id), sets_strategy);
            container_directions.insert(id.as_str(), value);
            if let Some(rest) = rest {
                container_strategies.insert(id.as_str(), rest);
            }
        }
        for (id, strategy) in &self.container_strategies {
            if !self.container_directions.contains_key(id) {
                container_strategies.insert(
                    id.as_str(),
                    serde_json::to_value(strategy).unwrap_or_default(),
                );
            }
        }
        GraphOut {
            default_direction,
            container_directions,
            default_strategy: rest,
            container_strategies,
            default_routing: self
                .default_routing
                .as_ref()
                .map(|r| serde_json::to_value(r).unwrap_or_default()),
            container_routing: self
                .container_routing
                .iter()
                .map(|(id, r)| (id.as_str(), serde_json::to_value(r).unwrap_or_default()))
                .collect(),
            ports: &self.ports,
            edge_ports: &self.edge_ports,
            nodes,
            edges,
            buses: &self.buses,
            memberships: &self.memberships,
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Graph {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let wire = GraphWire::deserialize(deserializer)?;
        Graph::try_from(wire).map_err(serde::de::Error::custom)
    }
}

/// The phase of a move gesture: begin, a position update, finish (keep the pin, or release it), or cancel.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum MovePhase {
    Begin,
    Update,
    Finish,
    Cancel,
}

/// One step of a move gesture. Positions are in the coordinate space of the node's parent (the world origin for a root
/// node). `seq` must be larger than the last step applied in the gesture; the position of a moved node is binding for the
/// layout, which places it at the pin.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MoveStep {
    pub gesture_id: String,
    pub seq: u64,
    pub phase: MovePhase,
    pub node: String,
    #[serde(default)]
    pub position: Option<Point>,
    /// On finish: release the pin (the layout may move the node again) instead of keeping it fixed.
    #[serde(default)]
    pub release: bool,
    /// The other nodes the gesture moves with `node` (a selection moved as a whole), with their positions in their own
    /// parents' frames. The set is fixed by the first step; an update, a finish and a cancel carry the same names.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub others: BTreeMap<String, Point>,
}

/// A move gesture on one leaf node. `seq` is the last step applied; a step must carry a larger one. `previous` is the pin the
/// node had before the gesture, which a cancel restores.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct Gesture {
    pub id: String,
    pub seq: u64,
    pub node: String,
    pub active: bool,
    pub previous: Option<Point>,
    /// The pins the other moved nodes had before the gesture; a cancel restores them. Omitted for a single node.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub previous_others: BTreeMap<String, Option<Point>>,
    /// Set only on the copy of the snapshot that the last step of a gesture (the finish or the cancel) continues from, so
    /// that the layout repairs that step moderately instead of locally. Never present in a published snapshot.
    #[serde(default, skip_serializing_if = "is_false")]
    pub ending: bool,
    /// Provisional: the position the node had when a gesture on a single-pass drawing began; its steps move only the node,
    /// and a cancel puts it back here. Omitted otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<Point>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Rect {
    // Coordinates relative to the parent container.
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Point {
    pub x: f64,
    pub y: f64,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Route {
    pub id: String,
    pub points: Vec<Point>,
    /// Number of edges drawn along this route. One unless the route is a bundle leader.
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub weight: usize,
    /// Leader edge id when this edge is a bundled member; members are not drawn separately.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bundle_of: Option<String>,
}
/// Provisional (ADR 0054, S3): the parts of a compact snapshot (`Snapshot::compact_bytes`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CompactBytes {
    pub base: u64,
    pub delta: u64,
    pub read: u64,
    pub flat: u64,
}

impl Snapshot {
    /// Provisional (#349): the graph a request that reads the graph (not the drawing) sees: the whole import when the view
    /// is a selection of it, else the source graph, else the view's graph.
    pub fn whole_graph(&self) -> &Graph {
        debug_assert!(
            self.compact_whole.is_none(),
            "a compact snapshot has no flat whole graph: its reader must go through compact_whole"
        );
        self.whole_arc().map_or(&self.graph, |a| a.as_ref())
    }

    /// Provisional (ADR 0053, slice 4): the whole graph of an unbounded session is chunked while deferred writes are pending
    /// (`full_graph` is set, `source_bounded` is not): `source_graph`, `structure` and `graph` stay those of the drawing, and the
    /// graph a reader sees is `whole()`. The session makes the flat source graph again before any request that reads the drawing.
    pub fn chunked_pending(&self) -> bool {
        self.full_graph.is_some() && self.source_bounded.is_none()
    }

    /// Provisional (ADR 0054, S3): the whole graph of a compact snapshot as the columns that stand for this revision: the base, or
    /// the base with the delta folded in (made on the first call, kept with the delta). `None` for a snapshot that is not compact.
    pub fn compact_read(&self) -> Option<&compact::CompactWhole> {
        self.compact_read_arc().map(|w| w.as_ref())
    }

    /// `compact_read` as the shared handle (what a reader keeps an index of, by the handle's address).
    pub fn compact_read_arc(&self) -> Option<&std::sync::Arc<compact::CompactWhole>> {
        let base = self.compact_whole.as_ref()?;
        match &self.compact_delta {
            None => Some(base),
            Some(delta) => delta.read_form(base),
        }
    }

    /// Provisional (ADR 0054, S3): what a compact snapshot holds, in bytes of the compact accounting: the base, the delta, and the two
    /// forms readers made of them (the folded read form and the plain graph), when they exist.
    pub fn compact_bytes(&self) -> Option<CompactBytes> {
        let base = self.compact_whole.as_ref()?;
        let mut b = CompactBytes {
            base: base.heap_bytes() as u64,
            delta: 0,
            read: 0,
            flat: 0,
        };
        if let Some(d) = &self.compact_delta {
            let (flat, read) = d.memo_bytes();
            b.delta = d.heap_bytes() as u64;
            b.read = read as u64;
            b.flat += flat as u64;
        }
        Some(b)
    }

    /// Provisional (ADR 0054, S3): the plain whole graph of a compact snapshot (base and delta applied), made on the first call and
    /// kept with the revision. O(N). `None` for a snapshot that is not compact.
    pub fn compact_flat(&self) -> Option<&std::sync::Arc<Graph>> {
        let base = self.compact_whole.as_ref()?;
        self.compact_delta.as_ref().map(|delta| delta.flat(base))
    }

    /// Provisional (ADR 0054, S3): the compact snapshot with a delta (an empty one when it had none), which is where the memos of
    /// base and delta live: the base is shared by every revision and never holds one. `None` for a snapshot that is not compact.
    pub fn with_compact_delta(&self) -> Option<Snapshot> {
        let base = self.compact_whole.as_ref()?;
        let mut copy = self.clone();
        if copy.compact_delta.is_none() {
            copy.compact_delta = Some(std::sync::Arc::new(compact_delta::CompactDelta::new(base)));
        }
        Some(copy)
    }

    /// The node and edge counts of a compact snapshot's whole graph (O(1)).
    pub fn compact_live_counts(&self) -> Option<(usize, usize)> {
        let base = self.compact_whole.as_ref()?;
        Some(match &self.compact_delta {
            None => (base.node_count(), base.edge_count()),
            Some(d) => d.live_counts(),
        })
    }

    /// Provisional (ADR 0054, S3): the snapshot of a compact one with its whole graph as the chunked source a flat session holds
    /// (`full_graph`), and no compact base. What the operations that read or write the plain whole graph run on; the compact
    /// snapshot itself is not changed. A snapshot that is not compact is cloned.
    pub fn inflated(&self) -> Snapshot {
        let mut copy = self.clone();
        if let Some(flat) = self.compact_flat() {
            copy.full_graph = Some(std::sync::Arc::new(SourceGraph::from_arc(flat.clone())));
            copy.compact_whole = None;
            copy.compact_delta = None;
        }
        copy
    }

    /// Provisional (ADR 0054, S3): the compact snapshot that stands for `self`, an inflated one, after an operation ran on it. `held` is
    /// the compact snapshot `self` was inflated from, `inflated` the chunked source it was given. The whole graph the operation left is the one it got (the same chunked source):
    /// then the compact base and delta of `held` stand again; else the next delta is made over the same base (`between`). The error
    /// is what the compact form cannot hold, or `None` when `self` has no whole graph to compact (it stays as it is).
    pub fn deflated(
        mut self,
        held: &Snapshot,
        inflated: &std::sync::Arc<SourceGraph>,
    ) -> Result<Snapshot, (Option<compact::CompactError>, Snapshot)> {
        let (Some(base), Some(prev), Some(before)) = (
            held.compact_whole.as_ref(),
            held.compact_delta.as_ref(),
            held.compact_flat(),
        ) else {
            return Err((None, self));
        };
        let Some(full) = self.full_graph.take() else {
            return Err((None, self));
        };
        let delta = if std::sync::Arc::ptr_eq(&full, inflated) {
            prev.clone()
        } else {
            match compact_delta::CompactDelta::between(base, prev, before, full.flat()) {
                Ok(d) => std::sync::Arc::new(d),
                Err(e) => {
                    self.full_graph = Some(full);
                    return Err((Some(e), self));
                }
            }
        };
        self.compact_whole = Some(base.clone());
        self.compact_delta = Some(delta);
        Ok(self)
    }

    /// The node count of `whole_graph`, without making the flat form of a chunked whole graph (#583).
    pub fn whole_node_count(&self) -> usize {
        match (self.full_graph.as_ref(), self.compact_whole.as_ref()) {
            (Some(full), _) => full.live_nodes(),
            (None, Some(compact)) => compact.node_count(),
            (None, None) => self.whole_graph().nodes.len(),
        }
    }

    /// `whole_graph` as the shared graph, when the snapshot has one (not only the view's). Of a bounded view it is the flat form
    /// of the chunked whole graph (`SourceGraph::flat`: made on the first read of a revision and kept with it).
    pub fn whole_arc(&self) -> Option<&std::sync::Arc<Graph>> {
        debug_assert!(
            self.compact_whole.is_none(),
            "a compact snapshot has no flat whole graph: its reader must go through compact_whole"
        );
        match self.full_graph.as_ref() {
            Some(full) => Some(full.flat()),
            None => self.source_graph.as_ref(),
        }
    }

    /// Provisional (#521, d2): the whole graph as a shared handle, flat or chunked, without making the flat form of a chunked one
    /// (`whole_arc` does). What a reader of nodes and edges by position takes (the query store).
    pub fn whole(&self) -> Option<Whole> {
        debug_assert!(
            self.compact_whole.is_none(),
            "a compact snapshot has no flat whole graph: its reader must go through compact_whole"
        );
        match self.full_graph.as_ref() {
            Some(full) => Some(Whole::Chunked(full.clone())),
            None => self.source_graph.clone().map(Whole::Flat),
        }
    }

    /// `whole_graph` borrowed as either kind, with no flat form made (see `whole`).
    pub fn whole_ref(&self) -> GraphRef<'_> {
        debug_assert!(
            self.compact_whole.is_none(),
            "a compact snapshot has no flat whole graph: its reader must go through compact_whole"
        );
        match (self.full_graph.as_ref(), self.source_graph.as_ref()) {
            (Some(full), _) => GraphRef::Chunked(full),
            (None, Some(source)) => GraphRef::Flat(source),
            (None, None) => GraphRef::Flat(&self.graph),
        }
    }

    /// Provisional (#349): a snapshot derived from `from` (a view edit) keeps what says its view is a selection. The
    /// whole graph follows the source graph when the edit changed that (`follow_source`).
    pub fn inherit_bounds(&mut self, from: &Snapshot) {
        self.source_bounded = from.source_bounded;
        self.view_limit = from.view_limit;
        self.detail = from.detail.clone();
        self.full_graph = from.full_graph.clone();
        // (#447) The edges kept for the scene (`openEnds`) belong to the graph, not to a drawing: an edit of the view keeps them.
        self.open_edges = from.open_edges.clone();
        if let (Some(full), Some(before), Some(after)) = (
            from.full_graph.as_ref(),
            from.source_graph.as_ref(),
            self.source_graph.as_ref(),
        ) {
            if !std::sync::Arc::ptr_eq(before, after) {
                self.full_graph = Some(std::sync::Arc::new(SourceGraph::from_graph(
                    follow_source(before, after, full.flat()),
                )));
            }
        }
    }

    /// Provisional: the weight of every route when an edge of the view has a `weight` (else `None`, and the routes keep
    /// their own): for a route that stands for collapsed content the edges it stands for in its own direction
    /// (`aggregate_weights`, at least 1), else its edge's `weight` plus those of the routes bundled into it. Saturating:
    /// `usize` is 32-bit in WASM.
    pub fn weighted_routes(&self) -> Option<BTreeMap<String, usize>> {
        if !self.graph.edges.iter().any(|e| e.weight.is_some()) {
            return None;
        }
        let count: BTreeMap<&str, usize> = self
            .graph
            .edges
            .iter()
            .map(|e| (e.id.as_str(), e.count()))
            .collect();
        let of = |id: &str| count.get(id).copied().unwrap_or(1);
        let mut weights: BTreeMap<String, usize> = BTreeMap::new();
        for route in &self.routes {
            if route.bundle_of.is_none() {
                let own = match self.options.aggregate_weights.get(&route.id) {
                    Some(w) => w.forward.max(1),
                    None => of(&route.id),
                };
                weights.insert(route.id.clone(), own);
            }
        }
        for route in &self.routes {
            if let Some(leader) = &route.bundle_of {
                if let Some(w) = weights.get_mut(leader) {
                    *w = w.saturating_add(of(&route.id));
                }
            }
        }
        Some(weights)
    }

    /// Provisional (#1040), with `options.bundle_labels`: the bundles of parallel labelled edges that are drawn, as leader id to the
    /// ids of all its members (graph order, at least two). Edges with an entry in `edge_labels`, a route and the same source,
    /// target and kind form a bundle. The leader is the member whose route leads a merged route (`bundle_of` none) when one does,
    /// else the first. A group with a member that an aggregate label stands for (`aggregate_labels`) is left to that label.
    /// Empty when the option is off.
    pub fn label_bundles(&self) -> BTreeMap<String, Vec<String>> {
        if !self.options.bundle_labels {
            return BTreeMap::new();
        }
        let aggregate = self.aggregate_labels();
        let routes: BTreeMap<&str, &Route> =
            self.routes.iter().map(|r| (r.id.as_str(), r)).collect();
        let mut groups: BTreeMap<(&str, &str, &str), Vec<&str>> = BTreeMap::new();
        for e in &self.graph.edges {
            let (Some(target), true, true) = (
                e.target.as_deref(),
                self.options.edge_labels.contains_key(&e.id),
                routes.contains_key(e.id.as_str()),
            ) else {
                continue;
            };
            let members = groups
                .entry((e.source.as_str(), target, e.kind.as_str()))
                .or_default();
            if !members.contains(&e.id.as_str()) {
                members.push(e.id.as_str());
            }
        }
        let mut out = BTreeMap::new();
        for members in groups.into_values().filter(|m| m.len() > 1) {
            if members.iter().any(|m| aggregate.contains_key(*m)) {
                continue;
            }
            let leader = members
                .iter()
                .find(|m| routes[**m].bundle_of.is_none())
                .unwrap_or(&members[0]);
            out.insert(
                leader.to_string(),
                members.iter().map(|m| m.to_string()).collect(),
            );
        }
        out
    }

    /// Provisional (#714): the text of the label of every drawn route that stands for several edges (a bundle leader, a route of a
    /// collapsed container or of a lens, an edge with a `weight`), when `options.edge_labels` has the key `AGGREGATE_LABEL_KEY`
    /// (its size is the box of these labels, its `text` the template, `{n}` the count; empty: `{n} edges`). The count is the
    /// weight of the route and the edges it stands for in the other direction. A bundle whose edges all have a label of their own
    /// with the same text is labelled by it (the route is left out here). Members of other aggregations are not kept: a count
    /// label stands for them.
    pub fn aggregate_labels(&self) -> BTreeMap<String, String> {
        let Some(spec) = self.options.edge_labels.get(AGGREGATE_LABEL_KEY) else {
            return BTreeMap::new();
        };
        let weighted = self.weighted_routes();
        let text_of = |id: &str| self.options.edge_labels.get(id).map(|l| &l.text);
        let mut out = BTreeMap::new();
        for route in self.routes.iter().filter(|r| r.bundle_of.is_none()) {
            let stands = self.options.aggregate_weights.get(&route.id);
            let own = weighted
                .as_ref()
                .and_then(|w| w.get(&route.id).copied())
                .unwrap_or_else(|| stands.map_or(route.weight, |w| w.forward.max(1)));
            let n = own.saturating_add(stands.map_or(0, |w| w.backward));
            if n <= 1 {
                continue;
            }
            let shared = stands.is_none()
                && text_of(&route.id).is_some_and(|t| {
                    self.routes
                        .iter()
                        .filter(|m| m.bundle_of.as_deref() == Some(route.id.as_str()))
                        .all(|m| text_of(&m.id) == Some(t))
                });
            if shared {
                continue;
            }
            let template = if spec.text.is_empty() {
                "{n} edges"
            } else {
                spec.text.as_str()
            };
            out.insert(route.id.clone(), template.replace("{n}", &n.to_string()));
        }
        out
    }
}

/// Provisional (#714): the key of `LayoutOptions::edge_labels` that sizes the count labels of aggregated routes.
pub const AGGREGATE_LABEL_KEY: &str = "aggregate:count";

impl Route {
    pub fn new(id: impl Into<String>, points: Vec<Point>) -> Self {
        Self {
            id: id.into(),
            points,
            weight: 1,
            bundle_of: None,
        }
    }
}
fn one() -> usize {
    1
}
fn is_one(value: &usize) -> bool {
    *value == 1
}
/// Provisional (#448, ADR 0043, step 2): what a session over a scope of a larger graph knows about the part it does not hold.
/// It lives beside the canonical graph, never in it: the members are the graph, the stubs and the boundary edges are not
/// nodes and not edges. A snapshot carries it only when a session exports (`export`), so that a replica restored from it
/// (`load`) knows it is partial. Absent for every ordinary snapshot, so their serialized form is unchanged.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct PartialScope {
    /// The scope as the store was asked for it (canonical form).
    #[cfg_attr(feature = "ts", ts(type = "unknown"))]
    pub scope: serde_json::Value,
    /// The canonical text of the scope (its cache key until the digest of ADR 0032 section 1 exists).
    pub scope_key: String,
    /// The store revision the blocks were read at.
    #[cfg_attr(feature = "ts", ts(type = "unknown"))]
    pub store_revision: serde_json::Value,
    /// The nodes outside the scope whose identity is known (`openScope`'s `stubs`).
    #[cfg_attr(feature = "ts", ts(type = "Array<unknown>"))]
    pub stubs: Vec<serde_json::Value>,
    /// The edges with exactly one member end (`openScope`'s `boundary`): never resolved edges.
    #[cfg_attr(feature = "ts", ts(type = "Array<unknown>"))]
    pub boundary: Vec<serde_json::Value>,
    /// The members whose true parent is a stub (`openScope`'s `reparented`).
    #[cfg_attr(feature = "ts", ts(type = "Array<unknown>"))]
    pub reparented: Vec<serde_json::Value>,
    /// Provisional (#448, step 4): the expansions the session took since it was opened (`expandScope`), in order, each
    /// `{at, hops, direction?, edgeTypes?}` with `at` the resolved ids. Omitted when there are none, so a scope that was never
    /// expanded serializes as before.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "ts", ts(optional, type = "Array<unknown>"))]
    pub expansions: Vec<serde_json::Value>,
    /// Provisional (#448, step 6): the memory budget of the session, `{nodes?, bytes?}` (`openScope` with `open: true` and
    /// `budget`). Omitted when the session has none, so a scope without a budget serializes as before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional, type = "unknown"))]
    pub budget: Option<serde_json::Value>,
    /// Provisional (#448, step 6): the evictions the session took (`evictScope`, or an expansion that made room), in order,
    /// each `{ids, reason}` with `ids` the members that became stubs again and `reason` `"budget"` or `"explicit"`. Omitted
    /// when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "ts", ts(optional, type = "Array<unknown>"))]
    pub evictions: Vec<serde_json::Value>,
    /// Provisional (ADR 0043 step 6d): the automatic first page at hubs (`openScope` with `open: true` and `autoPage`). Omitted
    /// for the default, above 500 new members a page of 250 (a record without the key has the default); `false` when the
    /// session opted out; else the canonical `{above, page}`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional, type = "unknown"))]
    pub auto_page: Option<serde_json::Value>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    #[serde(default)]
    pub labels: Vec<PlacedLabel>,
    #[serde(default)]
    pub routing_issues: Vec<String>,
    /// Why the selected layout pipeline fell back from the requested default.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub layout_diagnostics: Vec<String>,
    /// Provisional (ADR 0056, #398): for every child that `organicMethod` placed on a grid, its cell: the group (unique in the
    /// area), the row and the column in it. The ports of an edge between two children of one group take the sides that face
    /// along the grid. Omitted when no child is, so a snapshot without the field loads and answers as before.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub organic_grids: BTreeMap<String, [u32; 3]>,
    /// The corridors the layout widened for the routes that run through them, one entry per pair of neighbouring siblings.
    /// A later edit that lays out only part of the drawing starts its areas with these widths instead of from nothing.
    /// Omitted when no corridor was widened.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub corridor_gaps: Vec<CorridorGap>,
    /// Provisional (#257, ADR 0035 step 3, `fixedBlocks`): the boxes of the placement before the channels were grown for the
    /// routes (relative to their parents, like `boxes`). `boxes` holds the grown geometry, which a later layout cannot use as
    /// the start of its placement (the growth would be applied twice); a layout with `fixedBlocks` keeps the boxes of the
    /// containers a patch does not touch from here. Written only with that option; omitted when empty.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub placement_boxes: BTreeMap<String, Rect>,
    /// Provisional (`fixedBlocks`): the plans of the placement before the growth (`layered_plans` holds the grown ones, with
    /// the places of the dummies), for the same use as `placement_boxes`. Omitted when empty.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub placement_plans: BTreeMap<String, StoredAreaPlan>,
    /// What an edit that laid out only part of the drawing did. Absent for a complete layout, so default output is unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edit_report: Option<EditReport>,
    /// The orientation a free direction (`auto`) chose for each area, keyed by the container's ID (`<root>` for the view). Only areas
    /// with a free direction appear; omitted when there are none, so a layout with declared directions is unchanged.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub area_orientations: BTreeMap<String, Orientation>,
    /// The strategy the structured optimisation chose for each area whose strategy is not fixed (`auto` or an allowed set), keyed like
    /// `area_orientations`. Only a result of the hierarchical composition carries it; a plain layout treats `auto` as `none` and records
    /// nothing, so the entry never outlives the drawing it describes.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub area_strategies: BTreeMap<String, LayoutStrategy>,
    /// Structured counterpart of the routing diagnostics that name a passed-through node.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub route_conflicts: Vec<RouteConflict>,
    pub schema_version: u32,
    pub engine_version: String,
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub revision: u64,
    #[serde(default)]
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub layout_version: u64,
    #[cfg_attr(feature = "ts", ts(type = "number | null"))]
    pub base_revision: Option<u64>,
    #[serde(default, skip_serializing_if = "LayoutOptions::is_default")]
    pub options: LayoutOptions,
    pub graph: Graph,
    /// The whole graph a view was taken from (shared, not copied: snapshots of one view, and a session's requests, hold the
    /// same graph; it is replaced, never changed in place).
    #[serde(default)]
    pub source_graph: Option<std::sync::Arc<Graph>>,
    /// Provisional (ADR 0019): set when the source graph was left out of this snapshot (`omitSource`); the fingerprint of
    /// that graph (`source_digest`). A request on such a snapshot brings the graph as `source`, and it must match.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_digest: Option<String>,
    #[serde(default)]
    pub collapsed_ids: Vec<String>,
    pub boxes: BTreeMap<String, Rect>,
    pub routes: Vec<Route>,
    pub recomputed_containers: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub optimization: Option<OptimizationReport>,
    pub omitted_unresolved_edges: usize,
    /// Provisional (#447): with `appearance.openEnds` other than `hidden`, the edges of the imported graph that have no target or
    /// a target the graph does not have, kept for the scene (the import leaves them out of the layout as it always does). Omitted
    /// when empty, so snapshots without the option are unchanged. An edit does not add to it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub open_edges: Vec<Edge>,
    /// Provisional (#277): set when the import's selection dropped nodes (a `limit` or a budget below the graph's size): the
    /// number of nodes the imported graph had. The source graph is then only the selection, so a revision of the whole
    /// graph cannot be compared with it (`diff`). Omitted from serialized snapshots when the source graph is whole.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub source_bounded: Option<usize>,
    /// Provisional (#349): the whole imported graph, set only when the import's selection dropped nodes (`source_bounded`).
    /// `source_graph` is then the selection the view is derived from, and this is what every request that reads the graph
    /// (`query`, `neighbourhood`, `trace`, `details`, `find`, `diff`, `patch`, `payload`) sees. Omitted when the view kept
    /// every node, so such snapshots are unchanged. A snapshot of an earlier version that is `source_bounded` has none: its
    /// requests see the selection, as before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(type = "Graph | null"))]
    pub full_graph: Option<std::sync::Arc<SourceGraph>>,
    /// Provisional (#349): the view limit the bounded import selected with (`source_bounded` only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub view_limit: Option<usize>,
    /// Provisional (#827): set only in a snapshot exported with its first layout pending (`export` with `layout: "pending"`): the
    /// view limit of the import. Such a snapshot holds the source graph and the state but no drawing (its `graph` is empty); `load`
    /// makes a session whose first layout is pending, with this limit. Omitted otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub pending_limit: Option<usize>,
    /// Provisional (#448, step 2): the scope this snapshot's session was opened on; set only by `export` of a scoped session and
    /// taken back out by `load`. Omitted when absent, so ordinary snapshots are unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub partial: Option<std::sync::Arc<PartialScope>>,
    /// Provisional (ADR 0019): the source graph as the view structures it (groups, communities, rests), kept with the
    /// snapshot so that the next view of the same source and the same structure options does not compute it again. Never
    /// serialized: a loaded snapshot computes it on first use.
    #[serde(skip)]
    #[cfg_attr(feature = "ts", ts(skip))]
    pub structure: Option<std::sync::Arc<ViewStructure>>,
    /// Provisional (ADR 0038, round 3): what a layout with `separateContainers` and `localToggle` made of every container
    /// (its size, boxes and the pieces of its routes, with a signature of what it was made from), so that a `toggle` lays out
    /// again only the containers whose input changed. Never serialized: a loaded snapshot has none, and the toggle lays the
    /// view out whole.
    #[serde(skip)]
    #[cfg_attr(feature = "ts", ts(skip))]
    pub separate_cache: Option<std::sync::Arc<SeparateCache>>,
    /// Provisional (#605, ADR 0048 stage 2, PR 5; `graphForm: "compact"`): the whole graph of a bounded structure-only session held
    /// as interned columns instead of `full_graph` (which is `None` while this is set; `source_bounded` stays). The session that holds it serves `memory` only and refuses every other request (`graphForm` error): nothing makes `full_graph`
    /// again, and the whole-graph readers (`whole_graph`, `whole_arc`, `whole`, `whole_ref`) assert that this is `None`.
    /// Never serialized.
    #[serde(skip)]
    #[cfg_attr(feature = "ts", ts(skip))]
    pub compact_whole: Option<std::sync::Arc<compact::CompactWhole>>,
    /// Provisional (ADR 0054, S3, #856): the writes since `compact_whole` (the immutable base), by stable key. `None` while there are
    /// none; set only with `compact_whole`. The whole graph of this revision is the base with the delta applied.
    /// Never serialized.
    #[serde(skip)]
    #[cfg_attr(feature = "ts", ts(skip))]
    pub compact_delta: Option<std::sync::Arc<compact_delta::CompactDelta>>,
    #[serde(default)]
    pub geometry_issues: Vec<GeometryIssue>,
    #[serde(default)]
    pub resolved_ports: Vec<ResolvedPort>,
    #[serde(default)]
    pub boundary_crossings: Vec<BoundaryCrossing>,
    /// The edges drawn as straight segments (the others are orthogonal). Empty when every edge is orthogonal.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub straight_edges: Vec<String>,
    /// Provisional: where the layout placed every backbone bus (`Graph::buses`) as a virtual node, by that node's id, relative
    /// to its parent like `boxes`. The bus is drawn on a line through it; a later layout continues from it. Omitted when the
    /// graph has none.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub bus_boxes: BTreeMap<String, Rect>,
    /// Provisional: every bus line of the view (`Bus::taps`), by bus id: its bar and its taps. Omitted when empty.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub bus_lines: BTreeMap<String, BusLine>,
    /// Provisional: the layout state of the bus lines' taps (their routes, ports and border crossings, as the layout left
    /// them), kept apart from the view's, so that an operation can continue the layout of the graph with the bus nodes.
    /// Omitted when empty.
    #[serde(default, skip_serializing_if = "BusTapLayout::is_empty")]
    pub bus_taps: BusTapLayout,
    /// Provisional (`hubRefs`): the edges of the view that were not laid out because one end is a hub, each drawn as a stub
    /// at its other end (`node`) named after the hub. Omitted when empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hub_refs: Vec<HubRef>,
    /// Provisional (#460): what the detail tier (`LevelOfDetail::detail`) did to the first view of the import, with its cost
    /// estimate. Omitted without the option. Edits keep it as it was (it describes the first view).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub detail: Option<detail::DetailReport>,
    /// The move gesture in progress or the last one finished, for sequence checks. Omitted when there was none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gesture: Option<Gesture>,
    /// Provisional (experimental option `layeredConstruction`): the derived layout graph of every layered area, by area
    /// (`"<root>"` for the top level), kept so that a later pass reuses the plans of the areas it does not place again.
    /// Empty (and omitted) without the option.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub layered_plans: BTreeMap<String, StoredAreaPlan>,
    /// Provisional (ADR 0022 M3b): the membership groups this layout holds together inside their owner
    /// (`LayoutOptions::hold_memberships`). Omitted when empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub held_groups: Vec<HeldGroup>,
    /// Provisional (ADR 0022 M3b): which soft groups the layout does not hold and why, and what holding the others costs.
    /// Omitted without `LayoutOptions::hold_memberships`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub holding: Option<HoldingReport>,
    /// Provisional (#708): what the last overlay request did, and the drawing an add continued. Omitted without one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub overlay: Option<std::sync::Arc<OverlayState>>,
}

/// The prefix of the ids of the containers that hold a membership group during the layout (ADR 0022 M3b). No result has one.
pub const HOLDING_PREFIX: &str = "held:";

/// Provisional (ADR 0022 M3b): what `LayoutOptions::hold_memberships` did besides `Snapshot::held_groups`.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct HoldingReport {
    /// The soft groups with at least two shown members that are neither held nor whole without holding.
    pub released: Vec<ReleasedGroup>,
    /// The drawing without holding against this one. Only after a complete layout: an edit has nothing to compare with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub cost: Option<HoldingCost>,
}

/// Provisional (ADR 0022 M3b): a group the layout does not hold.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct ReleasedGroup {
    pub dimension: String,
    pub group: String,
    pub reason: ReleaseReason,
}

/// Provisional (ADR 0022 M3b): why a group is not held.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum ReleaseReason {
    /// Its members are in several containers of the view (M3c).
    AcrossContainers,
    /// A member has a pin or an order hint.
    FixedPlace,
    /// Another held group has some of its members.
    OverlapsHeld,
    /// The layout cannot be made with it (an arrangement refuses the container).
    Refused,
    /// It is not whole even then.
    NotWhole,
    /// It would break a group that is whole.
    BreaksOther,
    /// It would add a hard violation.
    Violation,
    /// It costs more crossings or bends than its budget.
    Budget,
    /// Too many groups were tried before it.
    Trials,
    /// An edit of a part of the drawing released it.
    Edit,
    /// The graph has buses, beside which nothing is held.
    Buses,
}

impl ReleaseReason {
    /// The reason in words, for a report line.
    pub fn text(self) -> &'static str {
        match self {
            Self::AcrossContainers => "across containers",
            Self::FixedPlace => "pinned or ordered",
            Self::OverlapsHeld => "sharing nodes with a held group",
            Self::Refused => "without a possible layout",
            Self::NotWhole => "not whole even then",
            Self::BreaksOther => "breaking another group",
            Self::Violation => "breaking a hard rule",
            Self::Budget => "over the budget",
            Self::Trials => "not tried",
            Self::Edit => "released by an edit",
            Self::Buses => "beside buses",
        }
    }
}

/// Provisional (ADR 0022 M3b): the cost of all held groups together. Edges against the flow are counted, not limited: a
/// group held around a node between its members turns an edge back.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct HoldingCost {
    pub crossings_before: usize,
    pub crossings: usize,
    pub bends_before: usize,
    pub bends: usize,
    pub against_flow_before: usize,
    pub against_flow: usize,
}

/// Provisional (ADR 0022 M3b): a membership group a layout holds together (`Snapshot::held_groups`).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct HeldGroup {
    pub dimension: String,
    pub group: String,
}
/// The format of `StoredAreaPlan`; a plan of another format is not reused.
pub const STORED_PLAN_FORMAT: u32 = 1;
/// Provisional: the derived layout graph of one layered area as stored with a snapshot (see `Snapshot::layered_plans`).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct StoredAreaPlan {
    /// `STORED_PLAN_FORMAT` of the engine that wrote it.
    pub format: u32,
    /// The flow runs along y.
    pub vertical: bool,
    /// The flow runs against the axis.
    pub reversed: bool,
    /// The ranks in flow order, each in its order across the flow: children of the area, long-edge dummies, border nodes.
    pub ranks: Vec<Vec<String>>,
    /// The links between the area's children in flow direction, each with the dummies it passes in order.
    pub chains: Vec<StoredChain>,
    /// The links the cycle break reversed, as source and target of the logical direction.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reversed_links: Vec<StoredLink>,
    /// The place of every dummy in the area's frame.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub dummies: BTreeMap<String, Rect>,
    /// By edge, the border node where the edge crosses this area's border.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub borders: BTreeMap<String, String>,
    /// Provisional (single pass, ADR 0017): by edge, the side node where an edge leaves or enters this area on a side its
    /// parent's flow uses, when the parent's flow runs across this area's.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub sides: BTreeMap<String, String>,
    /// Provisional (`fixedBlocks`, only in `Snapshot::placement_plans`): the places of the ports along their node sides, by
    /// edge and end, which the placement computed and the ports take.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub port_offsets: Vec<StoredPortOffset>,
    /// Provisional (`fixedBlocks`, only in `Snapshot::placement_plans`): where an edge crosses a dummy, by dummy and edge.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lane_offsets: Vec<StoredLaneOffset>,
    /// Provisional (`fixedBlocks`, only in `Snapshot::placement_plans`): the lane of every element.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub lanes: BTreeMap<String, usize>,
}
/// See `StoredAreaPlan::port_offsets`.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct StoredPortOffset {
    pub edge: String,
    pub source: bool,
    pub offset: f64,
}
/// See `StoredAreaPlan::lane_offsets`.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct StoredLaneOffset {
    pub dummy: String,
    pub edge: String,
    pub offset: f64,
}
/// A link of a stored plan with the dummies it passes (see `StoredAreaPlan::chains`).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct StoredChain {
    pub source: String,
    pub target: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dummies: Vec<String>,
}
/// A link of a stored plan (see `StoredAreaPlan::reversed_links`).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct StoredLink {
    pub source: String,
    pub target: String,
}
/// A drawn route that passes through a node it must not cross.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct RouteConflict {
    pub edge_id: String,
    pub node_id: String,
}
/// Provisional (#262): what `validate_resolved` found while checking a graph: the table of its node ids (every id is
/// unique, so the first node of an id is the node), each node's parent and each edge's ends by position (`None`: no target).
/// A graph's index (`GraphIndex::resolved`) is made of it without looking up an id again.
#[derive(Debug, Clone)]
pub struct Resolved {
    pub table: ids::Table,
    /// Provisional (#528): the table of the graph's edge ids by position, which validation built to check them unique, kept for
    /// whoever indexes the same edge list next (`PatchCache::edge_table`). For the list validated; a caller that drops edges
    /// afterwards (`resolved_source`) does not use it.
    pub edge_table: ids::Table,
    pub parent: Vec<Option<usize>>,
    pub ends: Vec<(Option<usize>, Option<usize>)>,
}

pub fn validate(graph: &Graph) -> Result<(), String> {
    validate_with(graph, false).map(|_| ())
}

/// `validate`, also returning the positions it resolved (`Resolved`) for a caller that indexes the same graph next.
pub fn validate_resolved(graph: &Graph) -> Result<Resolved, String> {
    validate_with(graph, true).map(|r| r.expect("collected"))
}

/// The refusal of a node whose parent is a triangle or a polygon (shared with the check of a graph file read in place).
pub(crate) fn triangle_parent_error(id: &str, parent: &str) -> String {
    format!(
        "Node {id}: its parent {parent} has shape triangle or polygon, which cannot hold children; use rect, square or circle for a container"
    )
}

fn validate_with(graph: &Graph, collect: bool) -> Result<Option<Resolved>, String> {
    // Provisional (#262): ids are interned for this pass (`ids::IdIndex`, hashing instead of an ordered map of long, similar
    // strings), and the walks and checks run on positions. The same errors in the same order as with maps.
    if graph.nodes.len() > ids::MAX_IDS || graph.edges.len() > ids::MAX_IDS {
        return Err("Too many nodes or edges".into());
    }
    if graph.nodes.iter().any(|n| n.id.is_empty()) {
        return Err("Empty or duplicate node ID".into());
    }
    for n in graph
        .nodes
        .iter()
        .filter(|n| n.shape == NodeShape::Polygon || n.points.is_some())
    {
        n.check_shape()?;
    }
    // Provisional (#771): a triangle or polygon is a leaf; its children would lie in its box, which is not its outline.
    if graph
        .nodes
        .iter()
        .any(|n| matches!(n.shape, NodeShape::Triangle | NodeShape::Polygon))
    {
        let shaped: BTreeSet<&str> = graph
            .nodes
            .iter()
            .filter(|n| matches!(n.shape, NodeShape::Triangle | NodeShape::Polygon))
            .map(|n| n.id.as_str())
            .collect();
        if let Some(n) = graph
            .nodes
            .iter()
            .find(|n| n.parent_id.as_deref().is_some_and(|p| shaped.contains(p)))
        {
            return Err(triangle_parent_error(
                &n.id,
                n.parent_id.as_deref().unwrap_or_default(),
            ));
        }
    }
    let nodes = ids::IdIndex::unique(graph.nodes.iter().map(|n| n.id.as_str()))
        .map_err(|_| "Empty or duplicate node ID".to_string())?;
    // Every node's walk to the top: it stops at a node whose own walk ended well already, so the whole check is linear. The
    // first node (in order) whose walk fails gives the error, the same as a full walk from each node would.
    let mut good = vec![false; graph.nodes.len()];
    let mut walked = vec![usize::MAX; graph.nodes.len()];
    let mut parents: Vec<Option<usize>> = if collect {
        vec![None; graph.nodes.len()]
    } else {
        Vec::new()
    };
    let mut chain: Vec<usize> = Vec::new();
    for (start, n) in graph.nodes.iter().enumerate() {
        chain.clear();
        chain.push(start);
        walked[start] = start;
        let mut parent = n.parent_id.as_deref();
        while let Some(id) = parent {
            // A parent that is no node is neither good nor walked: the walk fails there.
            let at = nodes
                .get(id)
                .ok_or_else(|| format!("Missing parent: {id}"))?;
            if collect && chain.len() == 1 {
                parents[start] = Some(at);
            }
            if good[at] {
                break;
            }
            if walked[at] == start {
                return Err(format!("Containment cycle: {id}"));
            }
            walked[at] = start;
            chain.push(at);
            parent = graph.nodes[at].parent_id.as_deref();
        }
        for &at in &chain {
            good[at] = true;
        }
    }
    graph.memberships.validate()?;
    // The first edge (in order) that repeats an earlier id fails at its turn, after the checks of the edges before it.
    let (edges, repeated) = match ids::IdIndex::unique(graph.edges.iter().map(|e| e.id.as_str())) {
        Ok(index) => (index, None),
        Err(at) => (ids::IdIndex::default(), Some(at)),
    };
    let mut ends: Vec<(Option<usize>, Option<usize>)> = Vec::new();
    for (k, e) in graph.edges.iter().enumerate() {
        if repeated == Some(k) {
            return Err(format!("Duplicate edge: {}", e.id));
        }
        if e.weight == Some(0) {
            return Err(format!("Edge weight must be at least 1: {}", e.id));
        }
        let Some(source) = nodes.get(e.source.as_str()) else {
            return Err(format!("Missing source: {}", e.id));
        };
        let mut target = None;
        if let Some(t) = &e.target {
            target = nodes.get(t.as_str());
            if target.is_none() {
                return Err(format!("Missing target: {}", e.id));
            }
        }
        if collect {
            ends.push((Some(source), target));
        }
    }
    let mut ports = BTreeMap::new();
    for port in &graph.ports {
        if port.id.is_empty() || ports.insert(port.id.as_str(), port).is_some() {
            return Err("Duplicate or empty port ID".into());
        }
        if !nodes.contains(port.node_id.as_str())
            || !port.offset.is_finite()
            || !(0.0..=1.0).contains(&port.offset)
        {
            return Err(format!("Invalid port: {}", port.id));
        }
    }
    for port in graph.ports.iter().filter(|p| !p.forwards.is_empty()) {
        // The entries name nodes below the port's node, at ports declared there. Containment is acyclic (checked above).
        let owner = nodes.get(port.node_id.as_str()).expect("checked above");
        for f in &port.forwards {
            let Some(mut at) = nodes.get(f.node.as_str()) else {
                return Err(format!(
                    "Port {} forwards to an unknown node: {}",
                    port.id, f.node
                ));
            };
            let mut inside = false;
            while let Some(p) = graph.nodes[at]
                .parent_id
                .as_deref()
                .and_then(|p| nodes.get(p))
            {
                if p == owner {
                    inside = true;
                    break;
                }
                at = p;
            }
            if !inside {
                return Err(format!(
                    "Port {} forwards to a node outside {}: {}",
                    port.id, port.node_id, f.node
                ));
            }
            if ports
                .get(f.port.as_str())
                .is_none_or(|q| q.node_id != f.node)
            {
                return Err(format!(
                    "Port {} forwards to an undeclared port: {} at {}",
                    port.id, f.port, f.node
                ));
            }
        }
    }
    let mut bindings = BTreeSet::new();
    for binding in &graph.edge_ports {
        if !bindings.insert(&binding.edge_id) {
            return Err("Duplicate edge port binding".into());
        }
        // Edge ids are unique here (checked above), so the index finds the edge a search would.
        let edge = &graph.edges[edges
            .get(binding.edge_id.as_str())
            .ok_or("Port binding references unknown edge")?];
        for (id, node) in [
            (binding.source_port.as_ref(), Some(&edge.source)),
            (binding.target_port.as_ref(), edge.target.as_ref()),
        ] {
            if let Some(id) = id {
                let port = ports.get(id.as_str()).ok_or("Unknown endpoint port")?;
                if Some(&port.node_id) != node {
                    return Err("Port belongs to another node".into());
                }
            }
        }
    }
    Ok(collect.then(|| Resolved {
        table: nodes.into_table(),
        edge_table: edges.into_table(),
        parent: parents,
        ends,
    }))
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct Quality {
    pub sibling_overlaps: usize,
    pub projected_crossings: usize,
    #[serde(default)]
    pub routed_crossings: usize,
    #[serde(default)]
    pub edge_node_hits: usize,
    #[serde(default)]
    pub shared_route_pairs: usize,
    pub route_length: f64,
    pub area: f64,
    pub movement: f64,
    /// Sum of endpoint-center distances over all edges. Computed only when an objective needs it.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub end_to_end: f64,
    /// Direction changes over all drawn routes. Computed only when an objective needs it.
    #[serde(default, skip_serializing_if = "is_zero_count")]
    pub bends: usize,
    /// Drawn segments that come within the node margin of a foreign node without entering it.
    /// Computed only when an objective needs it.
    #[serde(default, skip_serializing_if = "is_zero_count")]
    pub near_node_segments: usize,
}
fn is_symmetric(value: &PortPlacement) -> bool {
    *value == PortPlacement::Symmetric
}
/// The engine version a snapshot carries. 0.2: single pass is the default (ADR 0016); a snapshot of another version is
/// rejected explicitly rather than read with another meaning.
pub const ENGINE_VERSION: &str = "0.21.0";

fn is_false(value: &bool) -> bool {
    !*value
}
fn is_true(value: &bool) -> bool {
    *value
}

fn default_true() -> bool {
    true
}

/// The clearance that applies when a request names none (ADR 0005). Provisional: the value follows the track spacing.
pub const DEFAULT_REQUIRED_CLEARANCE: f64 = 6.;

fn default_required_clearance() -> Option<f64> {
    Some(DEFAULT_REQUIRED_CLEARANCE)
}

fn is_default_required_clearance(value: &Option<f64>) -> bool {
    *value == default_required_clearance()
}

fn is_zero_seed(value: &u32) -> bool {
    *value == 0
}
fn is_zero_count(value: &usize) -> bool {
    *value == 0
}
/// Why refinement stopped before it completed. The work budget is deterministic; the time budget and a cancellation
/// depend on the host.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum StopReason {
    WorkBudget,
    TimeBudget,
    Cancelled,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct OptimizationReport {
    pub before: Quality,
    pub after: Quality,
    pub candidates_evaluated: usize,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub interrupted: bool,
    /// A deterministic work budget dropped at least one candidate job or global round.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub work_limited: bool,
    /// Why refinement stopped early. Absent when it completed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop_reason: Option<StopReason>,
    pub strategy: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct GeometryIssue {
    pub kind: String,
    pub node_ids: Vec<String>,
    pub message: String,
}

/// Whether a geometry issue is an authored conflict (ADR 0010): a child that does not fit a container with a fixed axis,
/// or a fixed axis below its children. Such a conflict is reported and kept; it is the authored size that is required,
/// so it does not make a layout ineligible.
pub fn is_authored_conflict(
    issue: &GeometryIssue,
    sizing: &BTreeMap<String, ContainerSizing>,
) -> bool {
    conflict_container(issue)
        .and_then(|id| sizing.get(id))
        .is_some_and(|s| {
            matches!(s.width, Some(AxisSize::Fixed(_)))
                || matches!(s.height, Some(AxisSize::Fixed(_)))
        })
}

/// The container an authored conflict is about: a fixed size below its children, or a child that does not fit it.
fn conflict_container(issue: &GeometryIssue) -> Option<&str> {
    match issue.kind.as_str() {
        "container-fixed-below-content" => issue.node_ids.first().map(String::as_str),
        "container_bounds" => issue.node_ids.get(1).map(String::as_str),
        _ => None,
    }
}

/// Whether the geometry issues make a layout ineligible (ADR 0010). An authored conflict does not, and neither does an
/// issue that involves a node inside a container whose fixed size is in conflict: when the box is too small, its
/// children are pushed out of it, so they overlap their neighbours. Those overlaps are consequences of the authored
/// size. Every other issue makes the layout ineligible. The layout search and the refinement both use this rule.
pub fn is_ineligible_geometry(
    issues: &[GeometryIssue],
    graph: &Graph,
    sizing: &BTreeMap<String, ContainerSizing>,
) -> bool {
    let conflicted: Vec<&str> = issues
        .iter()
        .filter(|issue| is_authored_conflict(issue, sizing))
        .filter_map(conflict_container)
        .collect();
    if conflicted.is_empty() {
        return issues
            .iter()
            .any(|issue| !is_authored_conflict(issue, sizing));
    }
    let parents: BTreeMap<&str, Option<&str>> = graph
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n.parent_id.as_deref()))
        .collect();
    // Whether a node is a conflicted container or one of its descendants. The parent map is built once per call.
    let inside_conflict = |node: &str| {
        let mut cursor = Some(node);
        while let Some(id) = cursor {
            if conflicted.contains(&id) {
                return true;
            }
            cursor = parents.get(id).copied().flatten();
        }
        false
    };
    issues.iter().any(|issue| {
        !is_authored_conflict(issue, sizing) && !issue.node_ids.iter().any(|id| inside_conflict(id))
    })
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "lowercase")]
pub enum PortSide {
    Left,
    Right,
    Top,
    Bottom,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct Port {
    pub id: String,
    pub node_id: String,
    pub side: PortSide,
    pub offset: f64,
    /// Binds the port to a row of its node (ADR 0011). The port then sits on `side` (left or right) at the middle of the
    /// row, and `offset` is not used. Without a row the port is on the node's box, as before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub row: Option<String>,
    /// Provisional (#781): the ports of nodes inside this port's node that it forwards. A collapsed container's port with
    /// forwards stands for exactly these member ports, whatever feed edges exist; without them the view infers the link
    /// from a feed edge (#769). Each entry names a node below the port's node and a port declared at that node.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub forwards: Vec<PortRef>,
}

impl Port {
    /// The port as a derived graph (a view, a selection, a restriction) holds it: without `forwards`, which name nodes of
    /// the source graph that the derived graph may not have. The source graph keeps them (#781).
    pub fn without_forwards(&self) -> Port {
        Port {
            forwards: Vec::new(),
            ..self.clone()
        }
    }
}

/// Provisional (#781): a port of a node, by node and port id.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PortRef {
    pub node: String,
    pub port: String,
}

/// Provisional (#772): where a node's text block (`LayoutOptions::node_text`) starts below the top of its box: room for the
/// title, which the viewer draws in the first 40 units. The block is as far from the other sides, `NODE_TEXT_PAD`.
pub const NODE_TEXT_TOP: f64 = 40.;
pub const NODE_TEXT_PAD: f64 = 8.;

/// Where a node's text block starts below the top of its box: under the title, or under the last row when the node has rows
/// (ADR 0011), which the block must not overlap.
pub fn node_text_top(rows: Option<&Vec<Row>>) -> f64 {
    match rows.filter(|r| !r.is_empty()) {
        Some(rows) => {
            ROW_PADDING
                + rows.iter().map(|r| r.height).sum::<f64>()
                + ROW_GAP * (rows.len() - 1) as f64
                + NODE_TEXT_PAD
        }
        None => NODE_TEXT_TOP,
    }
}

/// Provisional (#1161): where the rows of a container start below the top of its box, under the title the viewer draws in the
/// first 36 units. A container's children start `CONTAINER_ROWS_TOP + container_rows_height(rows)` plus the padding below it.
pub const CONTAINER_ROWS_TOP: f64 = 36.;

/// The height of a container's rows stacked: their heights and the gaps between them (a leaf adds its padding instead).
pub fn container_rows_height(rows: &[Row]) -> f64 {
    match rows.len() {
        0 => 0.,
        n => rows.iter().map(|r| r.height).sum::<f64>() + ROW_GAP * (n - 1) as f64,
    }
}

/// Provisional (#1150): `rows` with each folded compartment replaced by its header row, which is the height of the compartment's
/// first row and as wide as its widest. A row id that the header stands for is `row_id_in` the header's.
pub fn fold_rows(rows: &[Row], folded: &BTreeSet<String>) -> Vec<Row> {
    let mut out: Vec<Row> = Vec::with_capacity(rows.len());
    for row in rows {
        match row.compartment.as_deref().filter(|c| folded.contains(*c)) {
            None => out.push(row.clone()),
            Some(name) => {
                let id = compartment_header_id(name);
                if let Some(header) = out.iter_mut().find(|r| r.id == id) {
                    header.width = header.width.max(row.width);
                    header.stands_for.push(row.id.clone());
                    header.label = format!("{name} ({})", header.stands_for.len());
                } else {
                    out.push(Row {
                        id,
                        label: format!("{name} (1)"),
                        width: row.width,
                        height: row.height,
                        compartment: Some(name.to_string()),
                        stands_for: vec![row.id.clone()],
                        target: None,
                    });
                }
            }
        }
    }
    out
}

/// Provisional (#1150): the id a row port's row has among `rows` as in use: the header's when a folded compartment holds it.
pub fn row_id_in<'a>(rows: &'a [Row], row_id: &'a str) -> &'a str {
    rows.iter()
        .find(|r| r.stands_for.iter().any(|s| s == row_id))
        .map_or(row_id, |r| r.id.as_str())
}

impl LayoutOptions {
    /// Provisional (#1150): the rows as laid out and drawn: `node_rows` with the folded compartments (`folded_compartments`)
    /// replaced by their header rows. Without a fold it is `node_rows` itself, borrowed.
    pub fn rows_in_use(&self) -> std::borrow::Cow<'_, BTreeMap<String, Vec<Row>>> {
        if self.folded_compartments.values().all(BTreeSet::is_empty) {
            return std::borrow::Cow::Borrowed(&self.node_rows);
        }
        let mut rows = self.node_rows.clone();
        for (node, folded) in &self.folded_compartments {
            if let Some(list) = rows.get_mut(node) {
                *list = fold_rows(list, folded);
            }
        }
        std::borrow::Cow::Owned(rows)
    }
}

/// The rectangles of a node's rows, stacked from the top inside the padding, as wide as the node's inner width. The
/// scene and the port placement both use this, so a row port meets the row the viewer draws.
pub fn row_bounds(node: &Rect, rows: &[Row]) -> Vec<(String, Rect)> {
    let mut y = node.y + ROW_PADDING;
    rows.iter()
        .map(|row| {
            let bounds = Rect {
                x: node.x + ROW_PADDING,
                y,
                width: node.width - 2. * ROW_PADDING,
                height: row.height,
            };
            y += row.height + ROW_GAP;
            (row.id.clone(), bounds)
        })
        .collect()
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct EdgePorts {
    pub edge_id: String,
    pub source_port: Option<String>,
    pub target_port: Option<String>,
    /// Provisional (#769, only in a projected view, never in a source graph): the ports of the nodes inside a collapsed
    /// container that this edge's source end stands for, when the view moved the end to the container.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub source_stands_for: Vec<String>,
    /// As `source_stands_for`, for the target end.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub target_stands_for: Vec<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct ResolvedPort {
    pub id: String,
    pub node_id: String,
    pub edge_id: String,
    pub endpoint: String,
    pub side: PortSide,
    pub position: Point,
    pub explicit: bool,
    /// Provisional (#769): the ports of members that a collapsed container's port stands for (the member ports the
    /// lifted edge was bound to). Empty, and then omitted, for an end that the view did not move.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stands_for: Vec<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct BoundaryCrossing {
    pub edge_id: String,
    pub container_id: String,
    pub ordinal: usize,
    pub side: PortSide,
    pub position: Point,
    pub derived: bool,
}

/// A layout orientation: where the ranks run. `Rl` and `Bt` are the mirror images of `Lr` and `Tb`: the same arrangement with
/// the ranks reversed. Edges keep their logical direction in every orientation.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "lowercase")]
pub enum Orientation {
    #[default]
    Lr,
    Rl,
    Tb,
    Bt,
}

impl Orientation {
    /// Ranks run vertically (top to bottom or bottom to top).
    pub fn vertical(self) -> bool {
        matches!(self, Self::Tb | Self::Bt)
    }

    /// Ranks run against the forward axis: the arrangement is the mirror image of the forward one.
    pub fn reversed(self) -> bool {
        matches!(self, Self::Rl | Self::Bt)
    }
}

/// A layout strategy: a rule about how an area is arranged. `none` is the plain arrangement by direction; `hybrid` and
/// `shortest` choose an orientation per area; `tree` places a tree or forest along the area's direction; `radial` places a
/// tree or forest on rings. Compatible with the values `hybrid` and `shortest` of earlier graphs.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "lowercase")]
pub enum LayoutStrategy {
    /// The plain arrangement by direction.
    #[default]
    None,
    /// Per area, the orientation with the smallest sum of endpoint distances across its links.
    Shortest,
    /// The children form a tree or forest, placed along the area's direction.
    Tree,
    /// The children form a tree or forest drawn on rings around a centre; the area's direction must be free.
    Radial,
    /// The children are placed by stress majorization on their graph distances, then separated by their real sizes. The
    /// area's direction must be free: a ranked layout cannot be replaced silently by a stress placement.
    Organic,
    /// An octilinear star: per connected group the node with the most links in the middle, its branches running out in
    /// the eight compass directions, a chain going straight on and a branch bending off by 45 degrees, as the lines of a
    /// metro map leave an interchange. The links need not form a tree (a spanning tree by breadth decides the branches);
    /// the area's direction must be free.
    Octilinear,
}

/// The two ways a free direction chooses an orientation per area: by compactness (the default of a free direction), or by the
/// smallest end-to-end path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Chooser {
    Compact,
    Shortest,
}

/// What a layout uses for an area: an orientation, a chooser that picks one, a tree along an orientation, or a radial
/// tree around a centre.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Orientation(Orientation),
    Chooser(Chooser),
    Tree(Orientation),
    Radial,
    /// The children placed by stress majorization; no orientation applies.
    Organic,
    /// The children placed as an octilinear star (`LayoutStrategy::Octilinear`); no orientation applies.
    Octilinear,
}

impl Mode {
    /// The orientation of the mode, when it has one.
    pub fn orientation(self) -> Option<Orientation> {
        match self {
            Self::Orientation(o) | Self::Tree(o) => Some(o),
            Self::Chooser(_) | Self::Radial | Self::Organic | Self::Octilinear => None,
        }
    }
}

/// A direction constraint, the same type for the root and for every container (docs/adr/0003-container-direction-constraints.md).
/// Written in the graph as `"lr"`, `"rl"`, `"tb"`, `"bt"` (fixed), `"auto"` (free: the layout chooses) or a list such as
/// `["lr", "tb"]` (allowed). A missing root entry is free. A missing container entry inherits the nearest ancestor's.
#[derive(Clone, Debug, PartialEq)]
pub enum DirectionConstraint {
    Fixed(Orientation),
    Free,
    Allowed(Vec<Orientation>),
}

impl Default for DirectionConstraint {
    fn default() -> Self {
        Self::Fixed(Orientation::Lr)
    }
}

/// A layout strategy constraint. Written as a strategy name (fixed), `"auto"` (best wins: the search picks among the
/// eligible strategies by the shared key) or a list of strategy names (allowed). A missing entry inherits as for direction;
/// a missing root entry is `"none"`.
#[derive(Clone, Debug, PartialEq)]
pub enum StrategyConstraint {
    Fixed(LayoutStrategy),
    Auto,
    Allowed(Vec<LayoutStrategy>),
}

impl Default for StrategyConstraint {
    fn default() -> Self {
        Self::Fixed(LayoutStrategy::None)
    }
}

/// The shape of an edge route. The first four are drawn; the others are named so that a graph can ask for them and be refused
/// with the reason, rather than drawn some other way.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum RoutingStyle {
    /// One segment per edge, between its ports.
    Straight,
    /// Axis-parallel segments between ports.
    #[default]
    Orthogonal,
    /// The orthogonal route, with its corners drawn as arcs. The route keeps its axis-parallel points; the scene marks it
    /// and a renderer rounds the corners.
    RoundedOrthogonal,
    /// The orthogonal route pulled taut: bends the route does not need are dropped, so segments run at any angle and
    /// still stay clear of the other nodes. The scene carries the pulled route; the layout keeps the orthogonal one.
    Polyline,
    /// The polyline, with its corners drawn as arcs (see `RoundedOrthogonal`). The scene keeps a larger distance to
    /// the nodes, so the arcs do not cut into them.
    RoundedPolyline,
    /// The orthogonal route with its corners cut at 45° (a diagonal of at most `realize::CHAMFER` per corner, shorter
    /// where a segment is short, none where it would touch a node). The layout keeps the orthogonal route; the scene
    /// carries the cut one.
    Octilinear,
    /// A smooth curve: the route pulled taut as `Polyline`, then a centripetal Catmull-Rom curve through its points,
    /// sampled by the scene; a piece that would come too near a node stays the polyline's straight segment. The layout
    /// keeps the orthogonal route.
    Curve,
    Bus,
}

impl RoutingStyle {
    /// Whether the layout draws this style.
    pub fn supported(self) -> bool {
        matches!(
            self,
            Self::Straight
                | Self::Orthogonal
                | Self::RoundedOrthogonal
                | Self::Polyline
                | Self::RoundedPolyline
                | Self::Octilinear
                | Self::Curve
                | Self::Bus
        )
    }

    /// The contract name of the style.
    pub fn name(self) -> &'static str {
        match self {
            Self::Straight => "straight",
            Self::Orthogonal => "orthogonal",
            Self::RoundedOrthogonal => "roundedOrthogonal",
            Self::Polyline => "polyline",
            Self::RoundedPolyline => "roundedPolyline",
            Self::Octilinear => "octilinear",
            Self::Curve => "curve",
            Self::Bus => "bus",
        }
    }
}

/// A routing constraint, with the same three forms as direction: a fixed style, `"auto"` (the layout chooses among the drawn
/// styles), or a list of allowed styles (the layout chooses among the drawn members; their order is not a preference).
/// An explicit value is kept as written, including `orthogonal`.
#[derive(Clone, Debug, PartialEq)]
pub enum RoutingConstraint {
    Fixed(RoutingStyle),
    Auto,
    Allowed(Vec<RoutingStyle>),
}

impl RoutingStyle {
    /// Whether the layout routes the style orthogonally: the orthogonal styles, and the polyline styles, which the scene
    /// pulls taut from the orthogonal route.
    pub fn laid_out_orthogonally(&self) -> bool {
        matches!(
            self,
            Self::Orthogonal | Self::RoundedOrthogonal | Self::Polyline | Self::RoundedPolyline
        )
    }
}

impl RoutingConstraint {
    /// Whether the constraint admits `style`: a fixed style admits only itself, auto every style, a list its members.
    pub fn admits(&self, style: RoutingStyle) -> bool {
        match self {
            Self::Fixed(s) => *s == style,
            Self::Auto => true,
            Self::Allowed(list) => list.contains(&style),
        }
    }

    /// Whether the non-straight edges of the area are drawn in `style`. A fixed style is drawn as asked. A list is drawn in
    /// its plainest non-straight member (orthogonal, rounded orthogonal, polyline, rounded polyline); its order is no preference. `auto`
    /// keeps the orthogonal baseline.
    pub fn picks(&self, style: RoutingStyle) -> bool {
        match self {
            Self::Fixed(fixed) => *fixed == style,
            Self::Auto => false,
            Self::Allowed(list) => {
                list.iter().filter(|s| **s != RoutingStyle::Straight).min() == Some(&style)
            }
        }
    }

    /// Whether every edge of the area is drawn on its orthogonal route: a fixed `orthogonal`, `roundedOrthogonal` or `bus`,
    /// or a list of only these. Rounded corners are drawn by the scene on the same route, and the fans of `bus` are drawn on
    /// the orthogonal routes (ADR 0005, amendment C), so a layout that only builds orthogonal routes (single pass) can take
    /// them. `auto` and lists with other styles may draw some edges otherwise.
    pub fn orthogonal_only(&self) -> bool {
        let orthogonal = |s: &RoutingStyle| {
            matches!(
                s,
                RoutingStyle::Orthogonal | RoutingStyle::RoundedOrthogonal | RoutingStyle::Bus
            )
        };
        match self {
            Self::Fixed(style) => orthogonal(style),
            Self::Auto => false,
            Self::Allowed(list) => !list.is_empty() && list.iter().all(orthogonal),
        }
    }

    /// Whether the non-straight edges of the area are drawn with rounded corners (see `picks`).
    pub fn rounds(&self) -> bool {
        self.picks(RoutingStyle::RoundedOrthogonal) || self.picks(RoutingStyle::RoundedPolyline)
    }
    /// Whether the routes under this constraint are drawn octilinear (corners cut at 45°).
    pub fn chamfers(&self) -> bool {
        self.picks(RoutingStyle::Octilinear)
    }
    /// Whether the routes under this constraint are drawn as curves.
    pub fn curves(&self) -> bool {
        self.picks(RoutingStyle::Curve)
    }
}

impl Serialize for RoutingConstraint {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Fixed(style) => style.serialize(serializer),
            Self::Auto => serializer.serialize_str("auto"),
            Self::Allowed(list) => list.serialize(serializer),
        }
    }
}

impl<'de> Deserialize<'de> for RoutingConstraint {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = serde_json::Value::deserialize(deserializer)?;
        parse_routing(&value).map_err(serde::de::Error::custom)
    }
}

/// Parses a routing constraint from its contract value: a style name, `"auto"`, or a list of style names.
pub fn parse_routing(value: &serde_json::Value) -> Result<RoutingConstraint, String> {
    let style = |v: &serde_json::Value| -> Result<RoutingStyle, String> {
        serde_json::from_value(v.clone()).map_err(|_| format!("unknown routing style {v}"))
    };
    match value {
        serde_json::Value::String(text) if text == "auto" => Ok(RoutingConstraint::Auto),
        serde_json::Value::String(_) => style(value).map(RoutingConstraint::Fixed),
        serde_json::Value::Array(items) => {
            let list: Vec<RoutingStyle> = items.iter().map(style).collect::<Result<_, _>>()?;
            if list.is_empty() {
                return Err("an allowed routing list is empty".into());
            }
            for (i, d) in list.iter().enumerate() {
                if list[..i].contains(d) {
                    return Err(format!("routing style {} is listed twice", d.name()));
                }
            }
            Ok(if list.len() == 1 {
                RoutingConstraint::Fixed(list[0])
            } else {
                RoutingConstraint::Allowed(list)
            })
        }
        other => Err(format!(
            "a routing constraint must be a name or a list, not {other}"
        )),
    }
}

fn orientation_from_name(name: &str) -> Option<Orientation> {
    serde_json::from_value(serde_json::Value::String(name.into())).ok()
}

pub fn strategy_from_name(name: &str) -> Option<LayoutStrategy> {
    serde_json::from_value(serde_json::Value::String(name.into())).ok()
}

/// The shortest end-to-end path is an optimization criterion, not a layout strategy. It stays readable in the legacy
/// direction slot until it has its own parameter; the strategy fields refuse it.
const CRITERION_NAMES: &[&str] = &["shortest"];

/// Parses a direction constraint from its contract value (a name, `"auto"`, or a list of orientations).
pub fn parse_direction(value: &serde_json::Value) -> Result<DirectionConstraint, String> {
    match value {
        serde_json::Value::String(text) if text == "auto" => Ok(DirectionConstraint::Free),
        serde_json::Value::String(text) => orientation_from_name(text)
            .map(DirectionConstraint::Fixed)
            .ok_or_else(|| format!("unknown direction \"{text}\"")),
        serde_json::Value::Array(items) => {
            let list: Vec<Orientation> = items
                .iter()
                .map(|v| {
                    v.as_str()
                        .and_then(orientation_from_name)
                        .ok_or_else(|| format!("unknown direction {v} in a list"))
                })
                .collect::<Result<_, _>>()?;
            if list.is_empty() {
                return Err("an allowed direction list is empty".into());
            }
            for (i, d) in list.iter().enumerate() {
                if list[..i].contains(d) {
                    return Err(format!("direction {d:?} is listed twice"));
                }
            }
            Ok(if list.len() == 1 {
                DirectionConstraint::Fixed(list[0])
            } else {
                DirectionConstraint::Allowed(list)
            })
        }
        other => Err(format!("a direction must be a name or a list, not {other}")),
    }
}

/// Parses a layout strategy constraint from its contract value (a name, `"auto"`, or a list of strategy names).
pub fn parse_strategy(value: &serde_json::Value) -> Result<StrategyConstraint, String> {
    match value {
        serde_json::Value::String(text) if text == "auto" => Ok(StrategyConstraint::Auto),
        serde_json::Value::String(text) if CRITERION_NAMES.contains(&text.as_str()) => Err(format!(
            "\"{text}\" is an optimization criterion, not a layout strategy; it is not a strategy value"
        )),
        serde_json::Value::String(text) => strategy_from_name(text)
            .map(StrategyConstraint::Fixed)
            .ok_or_else(|| format!("unknown layout strategy \"{text}\"")),
        serde_json::Value::Array(items) => {
            let list: Vec<LayoutStrategy> = items
                .iter()
                .map(|v| {
                    v.as_str()
                        .filter(|t| !CRITERION_NAMES.contains(t))
                        .and_then(strategy_from_name)
                        .ok_or_else(|| format!("unknown layout strategy {v} in a list"))
                })
                .collect::<Result<_, _>>()?;
            if list.is_empty() {
                return Err("an allowed strategy list is empty".into());
            }
            for (i, d) in list.iter().enumerate() {
                if list[..i].contains(d) {
                    return Err(format!("strategy {d:?} is listed twice"));
                }
            }
            Ok(if list.len() == 1 {
                StrategyConstraint::Fixed(list[0])
            } else {
                StrategyConstraint::Allowed(list)
            })
        }
        other => Err(format!(
            "a layout strategy must be a name or a list, not {other}"
        )),
    }
}

/// Values of a direction field as earlier graphs wrote them: `hybrid` or `shortest` in the direction slot. Such a value is
/// read as the strategy (fixed) with a free direction, which is what it always meant, and written back the same way.
pub fn legacy_strategy(value: &serde_json::Value) -> Option<LayoutStrategy> {
    match value {
        serde_json::Value::String(text) if text == "shortest" => strategy_from_name(text),
        _ => None,
    }
}

impl Serialize for DirectionConstraint {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Fixed(o) => o.serialize(serializer),
            Self::Free => serializer.serialize_str("auto"),
            Self::Allowed(list) => list.serialize(serializer),
        }
    }
}

impl<'de> Deserialize<'de> for DirectionConstraint {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = serde_json::Value::deserialize(deserializer)?;
        parse_direction(&value).map_err(serde::de::Error::custom)
    }
}

impl Serialize for StrategyConstraint {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Fixed(s) => s.serialize(serializer),
            Self::Auto => serializer.serialize_str("auto"),
            Self::Allowed(list) => list.serialize(serializer),
        }
    }
}

impl<'de> Deserialize<'de> for StrategyConstraint {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = serde_json::Value::deserialize(deserializer)?;
        parse_strategy(&value).map_err(serde::de::Error::custom)
    }
}

impl DirectionConstraint {
    /// The orientation a layout uses without a search: the fixed one, `lr` for free, the first listed for an allowed set.
    pub fn default_choice(&self) -> Orientation {
        match self {
            Self::Fixed(o) => *o,
            Self::Free => Orientation::Lr,
            Self::Allowed(list) => list.first().copied().unwrap_or_default(),
        }
    }

    /// The orientations a search may choose among: `lr` and `tb` for free, the listed ones for an allowed set.
    pub fn candidates(&self) -> Vec<Orientation> {
        match self {
            Self::Fixed(_) => Vec::new(),
            Self::Free => vec![Orientation::Lr, Orientation::Tb],
            Self::Allowed(list) => list.clone(),
        }
    }

    /// The constraint in words, for reports.
    pub fn describe(&self) -> String {
        let name = |o: &Orientation| format!("{o:?}").to_lowercase();
        match self {
            Self::Fixed(o) => format!("fixed {}", name(o)),
            Self::Free => "free".into(),
            Self::Allowed(list) => format!(
                "allowed {}",
                list.iter().map(name).collect::<Vec<_>>().join(", ")
            ),
        }
    }
}

impl StrategyConstraint {
    /// The strategy a layout uses without a search: the fixed one, `none` for auto, the first listed for an allowed set.
    pub fn default_choice(&self) -> LayoutStrategy {
        match self {
            Self::Fixed(s) => *s,
            Self::Auto => LayoutStrategy::None,
            Self::Allowed(list) => list.first().copied().unwrap_or_default(),
        }
    }

    /// The strategies a search may choose among.
    pub fn candidates(&self) -> Vec<LayoutStrategy> {
        match self {
            Self::Fixed(_) => Vec::new(),
            Self::Auto => vec![
                LayoutStrategy::None,
                LayoutStrategy::Tree,
                LayoutStrategy::Radial,
                LayoutStrategy::Organic,
            ],
            Self::Allowed(list) => list.clone(),
        }
    }

    /// The constraint in words, for reports.
    pub fn describe(&self) -> String {
        let name = |s: &LayoutStrategy| format!("{s:?}").to_lowercase();
        match self {
            Self::Fixed(s) => format!("fixed {}", name(s)),
            Self::Auto => "auto".into(),
            Self::Allowed(list) => format!(
                "allowed {}",
                list.iter().map(name).collect::<Vec<_>>().join(", ")
            ),
        }
    }
}

impl Graph {
    /// Trims every list of the graph to its length (after reading it from text, where lists grow by doubling).
    pub fn shrink_to_fit(&mut self) {
        self.nodes.shrink_to_fit_if_unshared();
        self.edges.shrink_to_fit_if_unshared();
        self.ports.shrink_to_fit();
        self.edge_ports.shrink_to_fit();
        self.buses.shrink_to_fit();
    }

    /// Whether every area draws its edges on their orthogonal routes, plain or with rounded corners
    /// (`RoutingConstraint::orthogonal_only`); no routing declared is orthogonal.
    /// Whether every routing constraint lays its edges out orthogonally: orthogonal styles, and with `polyline` also the
    /// polyline styles (the layout routes them orthogonally, the scene pulls them taut).
    pub fn routing_laid_out_orthogonally(&self, polyline: bool) -> bool {
        let fits = |c: &RoutingConstraint| {
            c.orthogonal_only()
                || (polyline
                    && match c {
                        RoutingConstraint::Fixed(s) => s.laid_out_orthogonally(),
                        RoutingConstraint::Auto => false,
                        RoutingConstraint::Allowed(list) => {
                            !list.is_empty() && list.iter().all(RoutingStyle::laid_out_orthogonally)
                        }
                    })
        };
        self.default_routing.as_ref().is_none_or(fits) && self.container_routing.values().all(fits)
    }

    pub fn routing_orthogonal_only(&self) -> bool {
        self.default_routing
            .as_ref()
            .is_none_or(RoutingConstraint::orthogonal_only)
            && self
                .container_routing
                .values()
                .all(RoutingConstraint::orthogonal_only)
    }

    /// The nearest declared entry of a container map, starting at `parent` and walking up, else the root's value.
    fn nearest<'a, T: Clone>(
        &'a self,
        parent: Option<&str>,
        entries: &'a BTreeMap<String, T>,
        root: &T,
    ) -> T {
        // Nothing declared: the walk cannot find anything, so skip the parent lookups.
        if entries.is_empty() {
            return root.clone();
        }
        let mut current = parent;
        // The parents by id (the first node of an id), read in one pass the first time the walk has to step up, instead of a
        // scan of the nodes at every step (#806).
        let mut parents: Option<std::collections::HashMap<&str, Option<&str>>> = None;
        while let Some(id) = current {
            if let Some(value) = entries.get(id) {
                return value.clone();
            }
            let parents = parents.get_or_insert_with(|| {
                let mut map = std::collections::HashMap::with_capacity(self.nodes.len());
                for n in self.nodes.iter() {
                    map.entry(n.id.as_str()).or_insert(n.parent_id.as_deref());
                }
                map
            });
            current = parents.get(id).copied().flatten();
        }
        root.clone()
    }

    /// The direction constraint in force for the interior of `parent` (`None` for the root).
    pub fn container_constraint(&self, parent: Option<&str>) -> DirectionConstraint {
        self.nearest(parent, &self.container_directions, &self.default_direction)
    }

    /// The strategy constraint in force for the interior of `parent` (`None` for the root).
    pub fn strategy_constraint(&self, parent: Option<&str>) -> StrategyConstraint {
        self.nearest(parent, &self.container_strategies, &self.default_strategy)
    }

    /// The routing constraint authored for the area `parent` (`None` for the root): the nearest declaration on the way up,
    /// the root included. `None` when nothing is declared, so the layout's fallback applies.
    pub fn routing_constraint(&self, parent: Option<&str>) -> Option<RoutingConstraint> {
        if self.container_routing.is_empty() {
            return self.default_routing.clone();
        }
        let mut current = parent;
        while let Some(id) = current {
            if let Some(value) = self.container_routing.get(id) {
                return Some(value.clone());
            }
            current = self
                .nodes
                .iter()
                .find(|n| n.id == id)
                .and_then(|n| n.parent_id.as_deref());
        }
        self.default_routing.clone()
    }

    /// The containers strictly above `id`, nearest first.
    fn strict_ancestors(&self, id: &str) -> Vec<&str> {
        let mut chain = Vec::new();
        let mut current = self
            .nodes
            .iter()
            .find(|n| n.id == id)
            .and_then(|n| n.parent_id.as_deref());
        while let Some(parent) = current {
            chain.push(parent);
            current = self
                .nodes
                .iter()
                .find(|n| n.id == parent)
                .and_then(|n| n.parent_id.as_deref());
        }
        chain
    }

    /// The area an edge is drawn in: the deepest container that holds both endpoints (`None` for the root). An edge from a
    /// container to its own child is drawn in the container's parent.
    /// The buses the layout draws (ADR 0005, amendment C): the explicit ones (`buses`), and in every area whose routing
    /// picks `bus` the fans of its edges: the edges with one source form a bus (`fan:source:<id>`), then the edges left
    /// with one target (`fan:target:<id>`), each from two edges up. An edge in an explicit bus, a self-loop and an edge
    /// without a target stay out. Choosing `bus` for an area is the explicit request; `auto` and lists never pick it. The
    /// graph is not changed.
    pub fn effective_buses(&self) -> std::borrow::Cow<'_, [Bus]> {
        self.effective_buses_with(Trunks::Off)
    }

    /// `effective_buses`, and with `Trunks::SourcePort` (#770) also the nets of one source port: in every area drawn
    /// orthogonally (the default, or a requirement that picks only orthogonal styles), the edges of one source that name the
    /// same explicit source port form a bus `net:<source>:<port>`, and those that name none one `net:<source>`, each from
    /// two edges up. They come after the explicit buses and before the fans of the `bus` style. `Trunks::Off` is
    /// `effective_buses`.
    pub fn effective_buses_with(&self, trunks: Trunks) -> std::borrow::Cow<'_, [Bus]> {
        let picks_bus =
            |c: &Option<RoutingConstraint>| c.as_ref().is_some_and(|c| c.picks(RoutingStyle::Bus));
        let nets = trunks != Trunks::Off;
        if !nets
            && !picks_bus(&self.default_routing)
            && !self
                .container_routing
                .values()
                .any(|c| c.picks(RoutingStyle::Bus))
        {
            return std::borrow::Cow::Borrowed(&self.buses);
        }
        let explicit: BTreeSet<&str> = self
            .buses
            .iter()
            .flat_map(|b| b.edges.iter().map(String::as_str))
            .collect();
        let mut areas: BTreeMap<Option<String>, (bool, bool)> = BTreeMap::new();
        let mut candidates: Vec<(&str, &str, &str)> = Vec::new();
        let mut net_candidates: Vec<(&str, &str, &str)> = Vec::new();
        for edge in &self.edges {
            let Some(target) = edge.target.as_deref() else {
                continue;
            };
            if target == edge.source || explicit.contains(edge.id.as_str()) {
                continue;
            }
            let area = self.edge_area(&edge.source, target);
            let (bus, net) = *areas.entry(area.clone()).or_insert_with(|| {
                let constraint = self.routing_constraint(area.as_deref());
                let net = nets
                    && constraint
                        .as_ref()
                        .map_or(true, RoutingConstraint::orthogonal_only);
                (picks_bus(&constraint), net)
            });
            if bus {
                candidates.push((edge.id.as_str(), edge.source.as_str(), target));
            } else if net {
                net_candidates.push((edge.id.as_str(), edge.source.as_str(), target));
            }
        }
        let mut out = self.buses.clone();
        let mut taken: BTreeSet<&str> = BTreeSet::new();
        if !net_candidates.is_empty() {
            let end_port = |source: bool| -> BTreeMap<&str, &str> {
                self.edge_ports
                    .iter()
                    .filter_map(|p| {
                        let port = if source {
                            &p.source_port
                        } else {
                            &p.target_port
                        };
                        Some((p.edge_id.as_str(), port.as_deref()?))
                    })
                    .collect()
            };
            // The nets of the target ports (#1018) come after those of the source ports; an edge may be in one of each.
            for at_source in [true, false] {
                if !(if at_source {
                    trunks.at_source()
                } else {
                    trunks.at_target()
                }) {
                    continue;
                }
                let port_of = end_port(at_source);
                let mut by_port: BTreeMap<(&str, Option<&str>), Vec<&str>> = BTreeMap::new();
                let source_of: BTreeMap<&str, &str> =
                    net_candidates.iter().map(|&(id, s, _)| (id, s)).collect();
                let source_port = end_port(true);
                for &(id, source, target) in &net_candidates {
                    by_port
                        .entry((
                            if at_source { source } else { target },
                            port_of.get(id).copied(),
                        ))
                        .or_default()
                        .push(id);
                }
                for ((end, port), edges) in by_port {
                    if edges.len() < 2 {
                        continue;
                    }
                    // Parallel edges are one net already at their source: not a second one at their target.
                    if !at_source
                        && trunks.at_source()
                        && edges.iter().all(|e| {
                            source_of[e] == source_of[edges[0]]
                                && source_port.get(e) == source_port.get(edges[0])
                        })
                    {
                        continue;
                    }
                    taken.extend(edges.iter().copied());
                    out.push(Bus {
                        id: match (at_source, port) {
                            (true, Some(port)) => format!("net:{end}:{port}"),
                            (true, None) => format!("net:{end}"),
                            (false, Some(port)) => format!("netin:{end}:{port}"),
                            (false, None) => format!("netin:{end}"),
                        },
                        edges: edges.into_iter().map(str::to_string).collect(),
                        ..Bus::default()
                    });
                }
            }
        }
        for by_target in [false, true] {
            let mut fans: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
            for &(id, source, target) in &candidates {
                if !taken.contains(id) {
                    fans.entry(if by_target { target } else { source })
                        .or_default()
                        .push(id);
                }
            }
            for (end, edges) in fans {
                if edges.len() < 2 {
                    continue;
                }
                taken.extend(edges.iter().copied());
                out.push(Bus {
                    id: format!("fan:{}:{end}", if by_target { "target" } else { "source" }),
                    edges: edges.into_iter().map(str::to_string).collect(),
                    ..Bus::default()
                });
            }
        }
        std::borrow::Cow::Owned(out)
    }

    /// Provisional (#145): a bus given with `taps` is one shared medium for drawing, trace and neighbourhood, whatever its
    /// input `edges` hold, so they are dropped (inside the engine, taps beside edges mean a bus already drawn as lines or
    /// a trunk). Returns the ids of the buses whose edges were dropped. Called on a host's graph at the import.
    pub fn taps_as_media(&mut self) -> Vec<String> {
        let mut changed = Vec::new();
        for bus in self
            .buses
            .iter_mut()
            .filter(|b| !b.taps.is_empty() && !b.edges.is_empty())
        {
            bus.edges.clear();
            changed.push(bus.id.clone());
        }
        changed
    }

    pub fn edge_area(&self, source: &str, target: &str) -> Option<String> {
        let target_chain = self.strict_ancestors(target);
        self.strict_ancestors(source)
            .into_iter()
            .find(|area| target_chain.contains(area))
            .map(str::to_string)
    }

    /// The layout mode of the area whose children are `parent`'s children, from its two constraints. The strategy `auto`
    /// has no search here, so it takes `none`; the composition's search chooses among the candidates. A strategy that
    /// cannot take its direction is refused with the reason: `radial` needs a free direction, and `hybrid` and `shortest`
    /// choose the orientation themselves, so they need a free or allowed direction.
    pub fn area_mode(&self, parent: Option<&str>) -> Result<Mode, String> {
        let area = parent.unwrap_or("the root");
        let direction = self.container_constraint(parent);
        let strategy = self.strategy_constraint(parent).default_choice();
        let check = |who: &str| -> Result<(), String> {
            match &direction {
                DirectionConstraint::Free => Ok(()),
                other => Err(format!("{who} cannot take the {} direction of {area}: set the direction to auto or an allowed set", other.describe())),
            }
        };
        match strategy {
            LayoutStrategy::None => Ok(match direction {
                // A free direction chooses per area by compactness.
                DirectionConstraint::Free => Mode::Chooser(Chooser::Compact),
                other => Mode::Orientation(other.default_choice()),
            }),
            LayoutStrategy::Tree => Ok(Mode::Tree(direction.default_choice())),
            // A stress placement is not a ranked layout, so a direction does not apply to it. The strategy an area is given
            // wins: an organic area ignores the direction it has or inherits (the direction stays in the document and applies
            // again when the strategy changes). A strategy that is only inherited yields to a direction the container
            // declares itself, so a container with its own direction stays layered in an organic parent.
            LayoutStrategy::Organic => {
                let inherited_organic =
                    parent.is_some_and(|id| !self.container_strategies.contains_key(id));
                let own_direction =
                    parent.is_some_and(|id| self.container_directions.contains_key(id));
                if inherited_organic && own_direction && direction != DirectionConstraint::Free {
                    Ok(Mode::Orientation(direction.default_choice()))
                } else {
                    Ok(Mode::Organic)
                }
            }
            LayoutStrategy::Radial => {
                if let DirectionConstraint::Fixed(_) = direction {
                    return Err(format!(
                        "radial cannot take the fixed direction of {area}: set the direction to auto, or use the tree strategy"
                    ));
                }
                if let DirectionConstraint::Allowed(_) = direction {
                    return Err(format!(
                        "radial cannot take the allowed directions of {area}: set the direction to auto, or use the tree strategy"
                    ));
                }
                Ok(Mode::Radial)
            }
            LayoutStrategy::Octilinear => {
                // As radial: a star has no direction, so a fixed or listed one would be dropped silently.
                if !matches!(direction, DirectionConstraint::Free) {
                    return Err(format!(
                        "octilinear cannot take the fixed or allowed direction of {area}: set the direction to auto"
                    ));
                }
                Ok(Mode::Octilinear)
            }
            LayoutStrategy::Shortest => {
                check("shortest")?;
                Ok(Mode::Chooser(Chooser::Shortest))
            }
        }
    }
}

/// Refuses `initialCollapse`, renamed to `levelOfDetail` in engine 0.4.
fn renamed_to_level_of_detail<'de, D: serde::Deserializer<'de>>(_: D) -> Result<(), D::Error> {
    Err(serde::de::Error::custom(
        "initialCollapse was renamed to levelOfDetail in engine 0.4",
    ))
}

/// The key of the top level in `LayoutOptions::isolated_grid_areas` (no node id starts with the marker).
pub const ISOLATED_GRID_ROOT: &str = "\u{1}root";

impl LayoutOptions {
    /// Whether the unconnected children of the area of `parent` (`None`: the top level) are spread as a grid
    /// (`isolatedGrid`, or `isolatedGridFrom` for this area).
    /// Whether edges are lifted to their outermost differing containers (`lift_edges`): as set, else in views that start
    /// abstract (`levelOfDetail`, `communities`).
    pub fn lifts_edges(&self) -> bool {
        if let Some(mode) = self.crossing_edges {
            return mode == CrossingEdges::Lifted;
        }
        match self.lift_edges {
            Some(LiftEdges::On) => true,
            Some(LiftEdges::Off) => false,
            // `auto` not resolved yet (the runtime resolves it against the graph when a view is imported): the default rule.
            Some(LiftEdges::Auto) | None => self.level_of_detail.is_some() || self.communities > 0,
        }
    }

    /// The effective `isolated_grid_from`: as set (`0`: none), else 50 in views that start abstract, unless `isolatedGrid`
    /// already grids every area.
    pub fn isolated_grid_threshold(&self) -> Option<usize> {
        match self.isolated_grid_from {
            Some(0) => None,
            Some(from) => Some(from),
            None if !self.isolated_grid
                && (self.level_of_detail.is_some() || self.communities > 0) =>
            {
                Some(50)
            }
            None => None,
        }
    }

    pub fn isolated_grid_in(&self, parent: Option<&str>) -> bool {
        self.isolated_grid
            || (!self.isolated_grid_areas.is_empty()
                && self
                    .isolated_grid_areas
                    .contains(parent.unwrap_or(ISOLATED_GRID_ROOT)))
    }
}

/// Provisional (ADR 0019): the fingerprint of a graph, FNV-1a (64 bits) over its JSON as this crate writes it. Two graphs
/// with the same JSON have the same fingerprint; it checks that a host hands back the graph a snapshot was made from.
pub fn source_digest(graph: &Graph) -> String {
    struct Fnv(u64);
    impl std::io::Write for Fnv {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            for b in bytes {
                self.0 ^= u64::from(*b);
                self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
            }
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut hash = Fnv(0xcbf2_9ce4_8422_2325);
    serde_json::to_writer(&mut hash, graph).expect("a graph serializes");
    format!("{:016x}", hash.0)
}

/// Provisional (ADR 0019, interned ids): a graph's nodes and edges by dense index, for work that walks a large graph many
/// times (a view's projection at every toggle). Built once per graph (`of`); valid only for the graph it was built from.
#[derive(Debug, Clone, Default)]
pub struct GraphIndex {
    /// Node id → index into `Graph::nodes` (the first node of an id).
    pub node: NodeLookup,
    /// Each node's parent by index (`None` at the top level or for a parent the graph does not have).
    pub parent: Vec<Option<usize>>,
    /// Whether a node is a container (some node names it as its parent).
    pub container: Vec<bool>,
    /// Each edge's source and target by index (`None` for an unresolved target or an end the graph does not have).
    pub ends: Vec<(Option<usize>, Option<usize>)>,
}

/// Provisional (#263, #262): node id to index. Built from a graph held by an `Arc` (`GraphIndex::of_shared`), it keeps no copy
/// of the ids: an interned table (`ids::Table`, 8 bytes a node) that reads the ids from the graph's own node list. Built
/// from a borrowed graph (`GraphIndex::of`), it keeps the ids. The same answers either way: the first node of an id; `values`
/// gives the indices in the order of the ids.
#[derive(Debug, Clone)]
pub enum NodeLookup {
    Owned(BTreeMap<String, usize>),
    Shared {
        graph: std::sync::Arc<Graph>,
        /// The first node of each id, found by hash (`ids::Table`).
        table: ids::Table,
    },
}

impl Default for NodeLookup {
    fn default() -> Self {
        NodeLookup::Owned(BTreeMap::new())
    }
}

impl NodeLookup {
    pub fn get(&self, id: &str) -> Option<usize> {
        match self {
            NodeLookup::Owned(map) => map.get(id).copied(),
            NodeLookup::Shared { graph, table } => table.get(id, |p| graph.nodes[p].id.as_str()),
        }
    }

    pub fn contains_key(&self, id: &str) -> bool {
        self.get(id).is_some()
    }

    pub fn len(&self) -> usize {
        match self {
            NodeLookup::Owned(map) => map.len(),
            // One entry for each node: the ids of a validated graph are unique.
            NodeLookup::Shared { graph, .. } => graph.nodes.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        match self {
            NodeLookup::Owned(map) => map.is_empty(),
            NodeLookup::Shared { graph, .. } => graph.nodes.is_empty(),
        }
    }

    /// The node indices in the order of their ids (a sort for a shared lookup: for tests and tools, not for a hot path).
    pub fn values(&self) -> std::vec::IntoIter<usize> {
        match self {
            NodeLookup::Owned(map) => map.values().copied().collect::<Vec<_>>().into_iter(),
            NodeLookup::Shared { graph, table } => table
                .positions_by_id(graph.nodes.len(), |p| graph.nodes[p].id.as_str())
                .into_iter(),
        }
    }
}

impl GraphIndex {
    pub fn of(graph: &Graph) -> Self {
        let mut node = BTreeMap::new();
        for (i, n) in graph.nodes.iter().enumerate() {
            node.entry(n.id.clone()).or_insert(i);
        }
        let table = ids::IdIndex::first(graph.nodes.iter().map(|n| n.id.as_str()));
        Self::with_lookup(graph, &|id| table.get(id), NodeLookup::Owned(node))
    }

    /// `of` for a graph held by an `Arc`: the index keeps the graph, not a copy of its ids (see `NodeLookup`). The graph
    /// must stay the one the index describes (it is never changed in place).
    pub fn of_shared(graph: std::sync::Arc<Graph>) -> Self {
        let (table, _) = ids::Table::first(graph.nodes.len(), |p| graph.nodes[p].id.as_str());
        Self::shared_with(graph, table)
    }

    /// The index of a graph `validate_resolved` accepted, made of what it found: no id is looked up again. The graph's
    /// edges are those of the validated one, or those without the ones that have no target (`resolved_source`).
    pub fn resolved(graph: std::sync::Arc<Graph>, found: Resolved) -> Self {
        let Resolved {
            table,
            parent,
            ends,
            ..
        } = found;
        let ends: Vec<_> = if ends.len() == graph.edges.len() {
            ends
        } else {
            // Edges without a target were dropped from the graph after validation: the same ones from the ends.
            ends.into_iter().filter(|e| e.1.is_some()).collect()
        };
        debug_assert_eq!(ends.len(), graph.edges.len());
        let mut container = vec![false; graph.nodes.len()];
        for p in parent.iter().flatten() {
            container[*p] = true;
        }
        GraphIndex {
            node: NodeLookup::Shared { graph, table },
            parent,
            container,
            ends,
        }
    }

    /// Provisional (#550): the index of `graph`, which has the entries of the graph `old` describes at the same positions and
    /// possibly more behind them, made from `old`: the parent of a node and the ends of an edge are taken over where `keep_node` and
    /// `keep_edge` say that the entry at that position is the one `old` described and `old` resolved them; the others are looked
    /// up. The ids are hashed again (the table is of `graph`). The same index `of_shared` makes, whatever the closures say, as long
    /// as they only hold for entries that did not change and positions did not move. `None` when `old` has more entries.
    pub fn extended(
        old: &GraphIndex,
        graph: std::sync::Arc<Graph>,
        keep_node: &dyn Fn(usize) -> bool,
        keep_edge: &dyn Fn(usize) -> bool,
    ) -> Option<Self> {
        if old.parent.len() > graph.nodes.len() || old.ends.len() > graph.edges.len() {
            return None;
        }
        let (table, _) = ids::Table::first(graph.nodes.len(), |p| graph.nodes[p].id.as_str());
        let find = |id: &str| table.get(id, |p| graph.nodes[p].id.as_str());
        let parent: Vec<Option<usize>> = graph
            .nodes
            .iter()
            .enumerate()
            .map(|(i, n)| match old.parent.get(i) {
                Some(&Some(p)) if keep_node(i) => Some(p),
                _ => n.parent_id.as_deref().and_then(find),
            })
            .collect();
        let mut container = vec![false; graph.nodes.len()];
        for p in parent.iter().flatten() {
            container[*p] = true;
        }
        let ends = graph
            .edges
            .iter()
            .enumerate()
            .map(|(i, e)| match old.ends.get(i) {
                Some(&(Some(a), Some(b))) if keep_edge(i) => (Some(a), Some(b)),
                _ => (find(e.source.as_str()), e.target.as_deref().and_then(find)),
            })
            .collect();
        Some(GraphIndex {
            node: NodeLookup::Shared { graph, table },
            parent,
            container,
            ends,
        })
    }

    /// `of_shared` with the table of the graph's ids, when the caller has built it already (the first node of an id).
    pub fn shared_with(graph: std::sync::Arc<Graph>, table: ids::Table) -> Self {
        let index = Self::with_lookup(
            &graph,
            &|id| table.get(id, |p| graph.nodes[p].id.as_str()),
            NodeLookup::default(),
        );
        GraphIndex {
            node: NodeLookup::Shared {
                graph: graph.clone(),
                table,
            },
            ..index
        }
    }

    /// The same index with its ids dropped for the graph, which must be the one it was built from.
    pub fn into_shared(self, graph: std::sync::Arc<Graph>) -> Self {
        let GraphIndex {
            node,
            parent,
            container,
            ends,
        } = self;
        let node = match node {
            NodeLookup::Owned(_) => {
                let (table, _) =
                    ids::Table::first(graph.nodes.len(), |p| graph.nodes[p].id.as_str());
                NodeLookup::Shared { graph, table }
            }
            shared => shared,
        };
        GraphIndex {
            node,
            parent,
            container,
            ends,
        }
    }

    fn with_lookup(graph: &Graph, find: &dyn Fn(&str) -> Option<usize>, node: NodeLookup) -> Self {
        // Parents and ends are resolved through the interned table (#262): one hash per id instead of a search by
        // comparing long ids. The first node of an id, as `node` has it.
        let parent: Vec<Option<usize>> = graph
            .nodes
            .iter()
            .map(|n| n.parent_id.as_deref().and_then(find))
            .collect();
        let mut container = vec![false; graph.nodes.len()];
        for p in parent.iter().flatten() {
            container[*p] = true;
        }
        let ends = graph
            .edges
            .iter()
            .map(|e| (find(e.source.as_str()), e.target.as_deref().and_then(find)))
            .collect();
        GraphIndex {
            node,
            parent,
            container,
            ends,
        }
    }
}

/// Provisional (ADR 0019): a structured view of a source graph (`Snapshot::structure`): valid for `source` (the same
/// shared graph, compared by identity) and the structure options in `key`.
#[derive(Debug)]
pub struct ViewStructure {
    /// The source graph. Provisional (ADR 0053, slice 2): a `Whole`, always `Whole::Flat` on the unbounded path for now; a reader
    /// that needs the lists as slices takes `source.flat()`.
    pub source: Whole,
    pub key: String,
    pub view: std::sync::Arc<Graph>,
    /// Whether `view` passed validation (a projection of it succeeded); later projections need not validate it again.
    pub validated: bool,
    /// Whether `source` passed `validate` (an import or a patch checked it): a patch then validates only what it adds
    /// and removes (#260). `validated` says nothing of it: the view's containers can differ from the source's.
    pub source_validated: bool,
    /// `view` by index, for its projections.
    pub index: std::sync::Arc<GraphIndex>,
    /// The containers `view` shows in part (`LayoutOptions::partial`), which `key` leaves out: `view` is `base`'s view with
    /// their rests made. Empty when `view` is the structure itself (and always with a compacting filter, whose key keeps
    /// `partial`).
    pub partial: BTreeMap<String, Vec<String>>,
    /// With `partial` not empty: the structure without it (same source and key), kept across reveals so that a change of
    /// `partial` derives a view from it and does not structure the source graph again.
    pub base: Option<std::sync::Arc<ViewStructure>>,
    /// Provisional (#249): what a patch that edits the structure in place keeps beside it (`PatchCache`), made by the first such
    /// patch and carried over the ones that follow. `None` when not made; never for another source than `source`.
    pub cache: Option<std::sync::Arc<PatchCache>>,
}

/// Provisional (#249): the state of a structure that a small patch updates where it is, so that it costs what it changes: the
/// edge ids by position, the number of children of every node as the source has them (communities not counted: the test
/// whether a container is divided), the edges at every node by weight, and for every community the nodes below it and the best
/// connected of them (what its label is made of). Derived from the source and the view; made in one pass over them.
#[derive(Debug, Clone, Default)]
pub struct PatchCache {
    pub edge_table: Option<ids::Table>,
    /// The children of each source node, and of the top level (`root_children`).
    pub children: Vec<u32>,
    pub root_children: u32,
    /// The edges at each source node by weight (a self-loop once).
    pub degree: Vec<u64>,
    /// For each community (by its position among the view's communities): the source nodes below it, and the best connected of
    /// them (the first of the best).
    pub below: Vec<usize>,
    pub best: Vec<Option<usize>>,
    /// The projection the last patch that kept this cache laid out: the base of the next one's, which adds what the new edges
    /// change to it instead of walking every edge of the source.
    pub projection: Option<Projection>,
}

impl PatchCache {
    /// Whether the counts (children, degrees, communities) are made. A cache that only carries the projection of a patch applied
    /// beside the published revision (`projection` set, the rest empty) is not: a patch in place makes them first.
    pub fn counts_made(&self) -> bool {
        !self.children.is_empty()
    }
}

/// Provisional (#249): a projection of a view as the layout took it (`View::projected`, its aggregate weights), with what it
/// was made under.
#[derive(Debug, Clone)]
pub struct Projection {
    pub projected: Graph,
    pub weights: BTreeMap<String, AggregateWeight>,
    pub collapsed: std::sync::Arc<std::collections::BTreeSet<String>>,
    /// Whether the edges were lifted.
    pub lifted: bool,
    /// The revision of the snapshot it was laid out for, and the numbers of nodes and edges of its source graph: a patch that
    /// continues it must start from exactly these (a cache that was carried over another change is not a base).
    pub revision: u64,
    pub layout_version: u64,
    pub source_nodes: usize,
    pub source_edges: usize,
    /// Where the snapshot's list of collapsed ids was (its buffer and length) when the projection was made from it: a patch that
    /// finds the same list at the same revision and layout version has the same collapsed set, and shares this one instead of
    /// reading and comparing every id.
    pub ids_at: usize,
    pub ids_len: usize,
}

/// The `liftEdges` setting (provisional): `true` and `false` set it, `"auto"` lets the import decide from the graph (the number
/// of edges between non-siblings against `LayoutOptions::lift_edges_from`; the runtime stores the answer as `true` or `false`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LiftEdges {
    Auto,
    On,
    Off,
}

impl Serialize for LiftEdges {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            LiftEdges::Auto => s.serialize_str("auto"),
            LiftEdges::On => s.serialize_bool(true),
            LiftEdges::Off => s.serialize_bool(false),
        }
    }
}

impl<'de> Deserialize<'de> for LiftEdges {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Raw {
            Flag(bool),
            Word(String),
        }
        match Raw::deserialize(d)? {
            Raw::Flag(true) => Ok(LiftEdges::On),
            Raw::Flag(false) => Ok(LiftEdges::Off),
            Raw::Word(w) if w == "auto" => Ok(LiftEdges::Auto),
            Raw::Word(w) => Err(serde::de::Error::custom(format!(
                "liftEdges is true, false or \"auto\", not \"{w}\""
            ))),
        }
    }
}

/// The default of `LayoutOptions::lift_edges_from`, set by the measurement of ADR 0037.
pub const DEFAULT_LIFT_EDGES_FROM: usize = 1000;

/// The level of detail (provisional): which containers a view shows collapsed at first, by depth and by kind; opening
/// them is up to the user (`toggle`, `reveal`, or a click in the cluster overview). The same value for the layered view
/// (`LayoutOptions::level_of_detail`) and the cluster overview (`OverviewConfig::level_of_detail`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct LevelOfDetail {
    /// Containers at this depth or deeper (the top level is 0).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depth: Option<usize>,
    /// Containers of these kinds.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kinds: Vec<String>,
    /// Provisional (layered view only): the most nodes the first view shows (leaves and collapsed containers; an open
    /// container is a frame and does not count). The containers start collapsed and are opened level by level, the
    /// outermost first, while the view stays within `nodes` and `edges`; those `depth` and `kinds` name stay collapsed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nodes: Option<usize>,
    /// Provisional (layered view only): the most edges the first view draws, counted as the view draws them (one edge for
    /// each pair of ends a collapsed container joins, none inside one). See `nodes`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edges: Option<usize>,
    /// Provisional (#460, layered view only): make `edges` bind a flat level. Where the lifted routes of the top level alone
    /// exceed `edges` (nothing can open then), the level is divided into communities, as `nodes` does for a container with
    /// more children than it allows, with the smallest division that brings the first view within `edges` (or the one with
    /// the fewest routes when none does). Only with `edges` set and no `communities` of its own; the snapshot's options keep
    /// the threshold found. Every edge stays drawn in an aggregate with its count. Omitted when off (the default).
    #[serde(default, skip_serializing_if = "is_false")]
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<bool>"))]
    pub edges_bind_communities: bool,
    /// Provisional (#460 step 2, layered view only): the detail tier. `auto`: before the layout the engine estimates its cost
    /// from the boxes and routes of the view (`detail::estimate_us`) and coarsens until the estimate is within
    /// `detailTargetMs`: communities first (the search of `edgesBindCommunities`, measured by the estimate), then hub
    /// references where aggregation cannot help. Every edge stays counted. `full`: nothing is coarsened beyond the other
    /// options; the estimate is reported. Either way `Snapshot::detail` says what happened. `None` (the default, omitted):
    /// no tier, no report. With `auto`, `edgesBindCommunities` is not used and unset `nodes` and `edges` budgets are the
    /// ones the target allows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub detail: Option<detail::DetailTier>,
    /// Provisional (#460 step 2): the target of the tier `auto`, in milliseconds of the reference host (default 250, the
    /// interactive tier). `None` (the default, omitted): 250.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional, type = "number"))]
    pub detail_target_ms: Option<u64>,
    /// Provisional (#460): what the tier `auto` chose, written by the engine into the snapshot's options (see
    /// `detail::DetailChosen`). The options' `communities` and `hubRefs` hold the values; this says they are the tier's, so an
    /// import with these options decides again with the current `detailTargetMs`. Leave it unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub detail_chosen: Option<detail::DetailChosen>,
    /// Provisional (#481, step 3 of #460), off by default (omitted): the second gate. After the ordering the layout counts the
    /// crossings X and the boxes B and estimates `2.8 us * X + 0.37 ms * B` (`detail::second_estimate_us`), before the plan and the
    /// channel growth. Over the target (`detailTargetMs`) it warns (`warn`: the view is laid out as it is, `Snapshot::detail.second`
    /// and a layout diagnostic say so) or, with the tier `auto`, simplifies (`simplify`: the view is prepared again once with a
    /// tighter target). Needs `detail`; a first layout only. Depends only on counts, never on wall time. The constants are not
    /// calibrated (an idle-machine calibration for native and WASM is open).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub detail_second_gate: Option<detail::SecondGate>,
    /// Runtime only (never serialized): set by the runtime around the layout of a first import that may be prepared again
    /// (`simplify`), so that the second gate stops only there. A recompute with no earlier drawing (a toggle that falls back, a
    /// deferred layout, a sub-layout of a container) leaves it unset and the gate only warns.
    #[serde(skip)]
    #[cfg_attr(feature = "ts", ts(skip))]
    pub second_gate_stop: bool,
}

impl LevelOfDetail {
    /// Whether it bounds the first view by a budget (`nodes` or `edges`).
    pub fn budgeted(&self) -> bool {
        self.nodes.is_some() || self.edges.is_some()
    }
}

/// What a view hides (provisional, view state set by the `filter` operation): nodes of these kinds, these nodes (each with
/// everything below it) and edges of these kinds. The layout keeps their room, so what stays keeps its place; the scene
/// leaves them out, and an edge that stands for collapsed content counts only the edges still shown.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", default)]
pub struct Hidden {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<Vec<String>>"))]
    pub node_kinds: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<Vec<String>>"))]
    pub nodes: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<Vec<String>>"))]
    pub edge_kinds: Vec<String>,
    /// Lay the view out again without what is hidden, so that the rest closes up (positions change); off: the hidden keep
    /// their room and nothing else moves. Omitted when off.
    #[serde(skip_serializing_if = "is_false")]
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<bool>"))]
    pub compact: bool,
    /// Provisional (#709): a node that had an edge and lost its last visible one through what is hidden (an edge kind, or the
    /// node at the other end) goes with it. Nodes that never had an edge stay; one pass, not repeated. Omitted when off.
    #[serde(skip_serializing_if = "is_false")]
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<bool>"))]
    pub drop_orphans: bool,
    /// Provisional (#708, `closeGaps`): hidden nodes (each with everything below it) whose room was closed again; the view
    /// leaves them out of its layout like a compacting filter does, while the rest of what is hidden keeps its room. Written by
    /// the engine only (`filter` refuses the key). Omitted when empty.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<Vec<String>>"))]
    pub closed: Vec<String>,
}

impl Hidden {
    pub fn is_empty(&self) -> bool {
        self.node_kinds.is_empty()
            && self.nodes.is_empty()
            && self.edge_kinds.is_empty()
            && self.closed.is_empty()
    }

    /// Provisional (#708): the same hiding, whatever the order and repetition of the lists.
    pub fn same_as(&self, other: &Hidden) -> bool {
        fn set(v: &[String]) -> std::collections::BTreeSet<&str> {
            v.iter().map(String::as_str).collect()
        }
        set(&self.node_kinds) == set(&other.node_kinds)
            && set(&self.nodes) == set(&other.nodes)
            && set(&self.edge_kinds) == set(&other.edge_kinds)
            && set(&self.closed) == set(&other.closed)
            && self.compact == other.compact
            && self.drop_orphans == other.drop_orphans
    }

    /// Whether the view leaves something hidden out of its layout (`compact` with something hidden, or gaps that were closed).
    pub fn compacts(&self) -> bool {
        (self.compact && !self.is_empty()) || !self.closed.is_empty()
    }

    /// What the view removes from its layout: everything hidden when it compacts, else only the nodes whose gap was closed.
    pub fn removal(&self) -> std::borrow::Cow<'_, Hidden> {
        if self.compact && !self.is_empty() {
            std::borrow::Cow::Borrowed(self)
        } else {
            std::borrow::Cow::Owned(Hidden {
                nodes: self.closed.clone(),
                ..Hidden::default()
            })
        }
    }
}

/// Provisional (#708): what an overlay request (`overlayAdd`, `closeGaps`) did, kept on the snapshot it made so that the answer
/// lists it. Ids are sorted.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", default)]
pub struct OverlayReport {
    /// `"add"` or `"closeGaps"`.
    pub op: String,
    /// The nodes and edges the add put on screen (ids).
    pub added_nodes: Vec<String>,
    pub added_edges: Vec<String>,
    /// The nodes whose room was closed (`closeGaps`).
    pub closed: Vec<String>,
    /// Boxes that were on screen (drawn by the scene) before and are still: `boxes` of them, `kept` at the same place and size,
    /// `moved` not. The same in both operations; the boxes of what stays hidden are not counted.
    pub boxes: usize,
    pub kept: usize,
    pub moved: usize,
}

/// Provisional (#708): the state of an overlay on a snapshot. `base` is the drawing the add continued, so that hiding what the
/// add showed gives it back exactly; it is used only while the snapshot has the revision and layout version the add made.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct OverlayState {
    pub report: OverlayReport,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional, type = "unknown"))]
    pub base: Option<Box<Snapshot>>,
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub revision: u64,
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub layout_version: u64,
}

/// Provisional: the children that `communities` leaves out of Louvain, so that one hub does not pull a whole container
/// into one community: those with at least `min_links` links in their container (by edge weight, as Louvain counts them)
/// those among the share `top` of a container's linked children with the most links (by weight; `0.01`: the top 1 %, at
/// least one; ties by the children's order), and those named in `nodes`. A hub stays a direct child of its container.
/// Ids the graph lacks are ignored.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct CommunityHubs {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional, type = "number"))]
    pub min_links: Option<u32>,
    /// Provisional: a relative threshold, a share in (0, 1] of a container's linked children.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional, type = "number"))]
    pub top: Option<f64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<Vec<String>>"))]
    pub nodes: Vec<String>,
}

impl CommunityHubs {
    pub fn is_empty(&self) -> bool {
        self.min_links.is_none() && self.top.is_none() && self.nodes.is_empty()
    }
}

/// Provisional (#237, ADR 0018 addendum of 2026-11-28): the algorithm that finds communities (`communities`, the
/// overview's clusters). Louvain (the default) may leave a community whose parts no link joins; Leiden (Traag, Waltman
/// and van Eck 2019) refines every community into well-connected parts, so every community is connected (where a
/// refinement merges nothing, the last level is the moving partition split into connected parts: connected, not
/// necessarily well connected).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum CommunityAlgorithm {
    #[default]
    Louvain,
    Leiden,
}

impl CommunityAlgorithm {
    pub fn is_louvain(&self) -> bool {
        *self == Self::Louvain
    }
}

/// Experimental (`LayoutOptions::pack_components`): how the components of a container are packed.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct PackComponents {
    /// The width over the height the packed components aim at (default 1: square).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub aspect: Option<f64>,
}

/// The edges one aggregated edge stands for, by direction (see `LayoutOptions::aggregate_weights`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct AggregateWeight {
    pub forward: usize,
    pub backward: usize,
    /// Provisional (#882): of the `forward` edges, how many there are of each edge kind (the counts add up to `forward`).
    /// Empty when the edge stands for one edge only (nothing was merged into it). Sorted by kind.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub kinds: BTreeMap<String, usize>,
    /// Provisional (#882): the same for the `backward` edges (the counts add up to `backward`). Empty when there are none.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub back_kinds: BTreeMap<String, usize>,
}

impl AggregateWeight {
    /// Merges one more edge of `count` (its `Edge::count`) and `kind` into the aggregate of an edge of kind `first_kind`
    /// (the one that represents it): in the representative's own direction when `forward`, else the other. Saturating, as
    /// `usize` is 32-bit in WASM.
    pub fn merge(&mut self, first_kind: &str, forward: bool, kind: &str, count: usize) {
        if self.kinds.is_empty() {
            self.kinds.insert(first_kind.to_string(), self.forward);
        }
        if forward {
            self.forward = self.forward.saturating_add(count);
            let n = self.kinds.entry(kind.to_string()).or_insert(0);
            *n = n.saturating_add(count);
        } else {
            self.backward = self.backward.saturating_add(count);
            let n = self.back_kinds.entry(kind.to_string()).or_insert(0);
            *n = n.saturating_add(count);
        }
    }
}

/// View configuration. Part of the portable snapshot, so backend and browser compute identically.
/// The default value reproduces the prototype's behavior and is omitted from serialized snapshots.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", default)]
pub struct LayoutOptions {
    /// Identity of the config set that produced these options (`<presetId>@<version>`). Absent for custom
    /// options. Every option change that does not come from a config set clears it (see runtime).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config_id: Option<String>,
    pub appearance: AppearanceConfig,
    pub edge_labels: BTreeMap<String, LabelSpec>,
    /// Provisional (#1040): one label per bundle of parallel edges instead of one per edge. A bundle is the edges that have an entry
    /// in `edge_labels`, are drawn, and share source, target and kind (`A -> B` and `B -> A` are two bundles: the logical direction
    /// is kept). The first of them (the leader of a merged route, else the earlier edge) gives text and size; the label's
    /// `PlacedLabel::edges` names every member. Off by default (omitted), so every drawing is unchanged.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub bundle_labels: bool,
    /// Provisional (#528): the host says it will write (edit in place) to this session. Import then keeps the table of the
    /// edge ids that validation built (13 to 19 bytes per edge held from import on), so that the first write does not hash
    /// every edge id again; without it import drops the table and the first write builds it. It changes no answer: only what
    /// is held and when it is made. Off by default (omitted), so every serialized snapshot is unchanged.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub expect_writes: bool,
    /// Provisional (#1003, call graphs): a route that runs against the flow of the area both ends lie in (the target's box
    /// before the source's along the flow axis, which is what a back edge of a cycle or a recursion looks like), and a
    /// self-loop, carries `back: true` in the scene, so a renderer can mark it (a call graph draws recursion dashed). It only
    /// reads the finished drawing: no box and no route moves. Off by default (omitted), so every drawing is unchanged.
    #[serde(default, skip_serializing_if = "is_false")]
    pub mark_back_edges: bool,
    pub port_labels: BTreeMap<String, LabelSpec>,
    /// Provisional (#1151): labels at the two ends of an edge (a role name, a multiplicity), keyed by edge id, each measured by
    /// the host as `edge_labels` are. The engine places each beside its end of the route (the first point for the source, the last
    /// for the target), off nodes, ports, routes and other labels; the scene lists it in `labels` with kind `end` and the id
    /// `<edge id>#source` or `<edge id>#target`. An end label that finds no free place is named in `labelsOmitted` and in a routing
    /// issue, never drawn over something. An edge the drawing lacks, or a bundled route, gets none. Omitted when empty, so
    /// default output does not change.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub edge_end_labels: BTreeMap<String, EdgeEndLabels>,
    /// Ordering strategies to evaluate, by mode number 1..=4 (see layout::CANDIDATES).
    pub candidates: Vec<usize>,
    /// Whether the routing-only candidate is evaluated.
    pub routing_candidate: bool,
    pub objectives: Vec<Objective>,
    pub bundling: Bundling,
    pub hybrid_by: HybridCriterion,
    /// Measured leaf sizes reported by the visualization. Absent nodes use the default size.
    pub node_sizes: BTreeMap<String, NodeSize>,
    /// The revision of the latest geometry measurement applied to each element (see `Measurement`). A measurement with
    /// an older revision is refused. Omitted when empty, so default output does not change.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub geometry_revisions: BTreeMap<String, u64>,
    /// Where the user put labels: the top-left corner in scene coordinates, keyed by the label's id (an edge or a port). A
    /// label is placed there while the place is free and reported as a routing issue otherwise. Omitted when empty.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub label_positions: BTreeMap<String, Point>,
    /// Rows of leaf nodes (ADR 0011). A node with rows takes its size from them instead of from `node_sizes`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub node_rows: BTreeMap<String, Vec<Row>>,
    /// Provisional (#1150): the compartments of a node's rows (`Row::compartment`) that are folded, keyed by node id. A folded
    /// compartment shows one header row (`compartment:NAME`, labelled `NAME (n)`) in place of its rows; a row port bound to one
    /// of them sits on the header. Omitted when empty, so a request without it gives the same output as before.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub folded_compartments: BTreeMap<String, BTreeSet<String>>,
    /// Provisional (#772): text blocks of leaf nodes (parameters of a block), keyed by node id: the host's text of one or more
    /// lines with the size it measured. The box of the node grows to hold the block under its title (`NODE_TEXT_TOP`), and
    /// the scene lists the block as a label of kind `node` with its place inside the box. A node the graph lacks, a container
    /// and a circle get none (a routing issue says so for the last two). Omitted when empty.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub node_text: BTreeMap<String, LabelSpec>,
    /// Provisional (#967): a rotation and a mirror per node (a block of a block diagram). The sides of the node's declared
    /// ports are given in the block's own frame and turned by it in the view; the box of a block turned by 90 or 270 swaps
    /// width and height (`orientationBackEdges` adds the ranking rule). A node the graph lacks, a rotation other than
    /// 0, 90, 180 or 270, and a view that cannot follow (circles, buses, forwarded ports, rotated rows) are refused by name.
    /// Omitted when empty, so default output does not change.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub node_orientation: BTreeMap<String, NodeOrientation>,
    /// Provisional (#1138): the name of a block outside its box, per leaf node: the host's text with the size it measured
    /// (`NodeName`). The layout reserves the room next to the box (below it, or on the side the node's orientation gives), so
    /// that spacing and routes keep the name free like the box; the box and its declared ports keep their size and offsets. The
    /// scene lists the name as a label of kind `name` and gives the box's own bounds. Refused by name for a node the graph lacks,
    /// a container, a shape other than a rectangle, a node with rows, text or a collapsed size, and a declared port on the
    /// side the name takes. Omitted when empty, so default output does not change.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub node_names: BTreeMap<String, NodeName>,
    /// Provisional (#967, off): with `nodeOrientation`, an edge into a declared port on the trailing side of the flow (or out of
    /// one on the leading side) is ranked as a back edge. Without it only the port sides and the box turn. Omitted when off.
    #[serde(default, skip_serializing_if = "is_false")]
    pub orientation_back_edges: bool,
    /// Provisional (#1161, off): a channel between two ranks is at least as wide as the widest label of the edges that run from one
    /// rank to the next (the label's extent along the flow and the routing clearance on both sides), so that a transition text
    /// wider than a short edge is placed in the channel and not omitted. Omitted when off, so default output does not change.
    #[serde(default, skip_serializing_if = "is_false")]
    pub label_room: bool,
    /// Extra room, in layout units, for an edge that leaves a node and returns to it. Zero keeps the standard loop.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub self_loop_clearance: f64,
    /// How row ports on one row and side are placed (ADR 0011). The default `peer` is omitted from the output.
    #[serde(default, skip_serializing_if = "RowPortOrder::is_default")]
    pub row_port_order: RowPortOrder,
    /// Provisional (#770): draws the edges of one source port as a net, a trunk with branches and junction points (see
    /// `Trunks`; the scene's `nets`). The default `off` is omitted from the output.
    #[serde(default, skip_serializing_if = "Trunks::is_default")]
    pub trunks: Trunks,
    /// Minimum distance between neighbouring ports on one node side. Zero keeps the prototype sizing.
    /// When set, leaf sizes grow until every side has room for its ports.
    pub min_port_spacing: f64,
    /// Placement grid for leaf sizes and positions. Zero means free placement.
    pub placement_grid: f64,
    /// Where automatic ports sit along their side (see `PortPlacement`).
    #[serde(default, skip_serializing_if = "is_symmetric")]
    pub port_placement: PortPlacement,
    /// Experimental flat-region candidate (A4b); see `LayoutConfig::flat_region`.
    #[serde(default, skip_serializing_if = "is_false")]
    pub flat_region: bool,
    /// Experimental (P1): the channel router's later rounds also re-route edges whose routes cross another route or
    /// hug a node margin, and refinement adds a candidate that uses this wider selection. Off, nothing changes.
    #[serde(default, skip_serializing_if = "is_false")]
    pub extended_conflict_selection: bool,
    /// Minimum distance between routes and nodes they do not attach to. Zero keeps the prototype.
    pub routing_clearance: f64,
    /// Experimental: routes never enter the clearance band of a foreign node (channel engine). Edges that cannot be
    /// routed that way fall back to a direct line, which the routing issues report when it passes through a node.
    /// Omitted when off.
    #[serde(default, skip_serializing_if = "is_false")]
    pub strict_clearance: bool,
    /// Places each weakly connected component of a container's children as its own block along the cross axis of every
    /// level, ordering components separately. The portfolio also tries the unpacked layout, and the published key
    /// decides between them. Omitted when off, so the default output does not change.
    #[serde(default, skip_serializing_if = "is_false")]
    pub component_packing: bool,
    /// Provisional (#1021, #1022): in single pass, the side nodes of a container of another axis keep, when they move into their
    /// leaf's rank, the order the plan gave them by the places of their peers outside (not the order of the edge ids), so a
    /// fan-in at a node inside the container does not cross at that node; one more placement runs from the final plans. On by
    /// default since 0.20 (a snapshot without the field means on); written as `false` when turned off.
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub border_order_by_peers: bool,
    /// Provisional (#1022): after the routes of single pass are built, two routes that share an end node and cross are tried
    /// with the track coordinates of up to three pairs of their parallel segments exchanged; the exchange is kept when the
    /// pair's routes and their partners have fewer crossings and no more line-node hits, shared lines, near-node segments,
    /// near-parallel runs or bends. On by default since 0.21 (a snapshot without the field means on); written as `false`
    /// when turned off.
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub uncross_tracks: bool,
    /// Provisional (#1136): a node whose ports are declared with a side and an offset (`ports` of the graph, bound by
    /// `edgePorts`) has them in a fixed order, so the crossing reduction orders the neighbouring layer by the positions of
    /// those ports along the node's side (the sweep takes the declared offset as the place of the neighbour's end at the
    /// node), not by the place of the node. Omitted when off, so the default output does not change.
    #[serde(default, skip_serializing_if = "is_false")]
    pub order_by_fixed_ports: bool,
    /// Provisional (#1072): after the routes of single pass are built, a route that takes a short step (a jog) between the
    /// stub of its port and its track gets the port moved to the track instead, so the last segment runs straight into the
    /// port and the route has two bends less. The port keeps its side, its order among the ports of the side and a gap to its
    /// neighbours of at least the smaller of its old gap and 10 units; the moved segment must stay clear of other routes and
    /// nodes. On by default since 0.21 (a snapshot without the field means on); written as `false` when turned off.
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub align_ports: bool,
    /// Provisional (#1072): after the routes of single pass are built, two ports on one side of a node whose routes cross
    /// each other (the order of the ports is against the directions the routes arrive from) exchange their places, with the
    /// first segment of each route, when that leaves fewer crossings and no more line-node hits, shared lines, near-node
    /// segments, near-parallel runs or bends. Runs before `alignPorts`. Omitted when off, so the default output does not change.
    #[serde(default, skip_serializing_if = "is_false")]
    pub order_ports_by_approach: bool,
    /// Provisional (#1072): after the routes of single pass are built, ports on one side of a node that are closer than
    /// 10 units are moved apart (each with the first segment of its route), when the side has room, the order of the ports
    /// stays and the moved route has no more crossings, line-node hits, shared lines, near-node segments, near-parallel runs
    /// or bends. Runs after `orderPortsByApproach` and before `alignPorts`. On by default since 0.21 (a snapshot without the
    /// field means on); written as `false` when turned off.
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub spread_ports: bool,
    /// Provisional (#1072): after the routes of single pass are built, a track (an inner segment of an orthogonal route)
    /// that runs side by side with a track of another route closer than 8 units over at least 40 units is moved away from
    /// it, to 8 units, when that leaves no more crossings, line-node hits, shared lines or near-node segments, fewer
    /// near-parallel runs (measured with a track distance of 8) and no more bends; the stubs at the ports keep at least
    /// 12 units or their length. Runs after `alignPorts`. Omitted when off, so the default output does not change.
    #[serde(default, skip_serializing_if = "is_false")]
    pub separate_tracks: bool,
    /// Provisional (#1099): in single pass, the side nodes of a container of another axis than its parent (every group of a
    /// horizontal drawing that runs vertical inside) take the first rank of the container, the last one for leaving edges, as
    /// border nodes do with `sharedBorderRanks`, instead of the rank of their leaf, and are not moved beside their leaf; the
    /// ports along the frame stand together there, in the order of the inner legs and, among equal legs, of the peers outside
    /// (`borderOrderByPeers`). The inner leg of an edge becomes a long edge, which costs bends. The layout is made with and
    /// without the option and the one with the better published key is kept, the plain one when the first rank has more
    /// crossings. Omitted when off, so the default output does not change.
    #[serde(default, skip_serializing_if = "is_false")]
    pub side_nodes_by_peers: bool,
    /// Provisional (#1099): the order of the frame ports of a container across its parent's flow and of the children inside it
    /// are found together. The children of one rank that have an edge across the frame take, among the places they occupy, the
    /// order of the places of the ends of those edges outside (or of the fixed frame ports they are bound to, on any side), when
    /// that lowers the crossings among the links of the area plus the crossings of the routes in front of the frame. The ports
    /// along the frame follow the children as before. Omitted when off, so the default output does not change.
    #[serde(default, skip_serializing_if = "is_false")]
    pub order_frame_ports: bool,
    /// Provisional (#1099): a route that crosses a container's frame and steps sideways within a short distance of it (a jog at
    /// the frame, `frameJogs` of the metrics) gets the port at its inner end moved to the track beyond the step, so it crosses
    /// the frame straight, when the port keeps its place in the order of its side, the gaps to its neighbours and its distance to
    /// the corners, and the moved segment stays clear of every other route and leaf. After routing, as `alignPorts`, which
    /// removes steps of a few units. Omitted when off, so the default output does not change.
    #[serde(default, skip_serializing_if = "is_false")]
    pub align_frame_ports: bool,
    /// Provisional (#1115): the lanes of a pool as parallel stripes across its flow. The containers named in `containers` or of
    /// a kind in `kinds` are lanes; the parent of a lane is its pool (the root for a lane at the top level). In the view a
    /// lane is no container: its children are children of the pool, ranked together with those of its sister lanes in one rank
    /// grid, and the lane is a band across the flow (a membership dimension `swimlanes`, drawn as the scene's `membershipLanes`
    /// with the pool as `area`). The lanes of a pool stand in the data's order, or in `order[pool]` (the root is `<root>`);
    /// a lane it does not name follows the ones it names. The source graph keeps the lanes as containers. Not together with a
    /// `groupingPriority` other than `parent`. Omitted when off, so the default output does not change.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub swimlanes: Option<Swimlanes>,
    /// Provisional (#1094): after the routes of single pass are built (and the port and track passes above have run), ports
    /// closer than 22 units (the corner radius 12 plus a port gap of 10) to a corner of their node side move away from it, on a
    /// side that has room for all its ports away from the corners; each with the first segment of its route (a straight route
    /// between two such ports moves with both ends and stays straight), when that adds no crossing point, line-node hit, shared
    /// line, near-node segment, near-parallel run or bend. On by default since 0.21 (a snapshot without the field means on);
    /// written as `false` when turned off.
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub keep_ports_off_corners: bool,
    /// Experimental: the weakly connected components of a container's children (a lone child is one) keep their own
    /// arrangement and are packed as boxes in rows towards an aspect ratio (`aspect`, width over height, default 1),
    /// largest first, instead of all sharing the ranks of one long drawing. Orders the components in blocks as
    /// `component_packing` does. Not for circle containers, containers with a pinned child, or flattened areas. Omitted
    /// when off, so the default output does not change.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub pack_components: Option<PackComponents>,
    /// Provisional marker (#726): the snapshot is a lens drawn as a scene by the strategy it names (`organic` or `pack`,
    /// `render.as: "scene"`), not as a layered pipeline. Set by the lens operation only. Omitted when unset, so the default
    /// output does not change.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub lens_scene: Option<String>,
    /// In a container across its parent's flow, the border nodes of edges that cross it share the first or last rank with
    /// the side nodes of edges that enter or leave on its sides, when that rank holds only side nodes, instead of opening a
    /// rank of their own (which left a rank of one long-edge dummy before the first child). On by default since 0.6.0;
    /// written as `false` when turned off.
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub shared_border_ranks: bool,
    /// An edge between two containers of adjacent ranks that is the upper one's only edge toward the next rank and the lower
    /// one's only edge from the previous rank (a stack of containers, such as the subnets of a zone) forms a block of the
    /// placement across the flow with priority, at its ports as the containers' own plans place them: the two containers
    /// stand so that the edge runs straight, before the median alignment and with crossing segments giving way, as for
    /// segments between dummies. On by default since 0.6.0; written as `false` when turned off.
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub align_stacked: bool,
    /// Experimental: the children of a layered area that have no edge to another child (a file of unrelated functions)
    /// are spread over the ranks as a grid instead of all standing in the first rank, one long column. They fill the
    /// ranks the connected children use, and more when there are many of them, so the grid comes out about square.
    /// Omitted when off, so the default output does not change.
    #[serde(default, skip_serializing_if = "is_false")]
    pub isolated_grid: bool,
    /// Provisional: `isolatedGrid` only in the areas with at least this many children that have no edge to another child
    /// of the area (a container opened with hundreds of unlinked members would stand as one long column). `None` (the
    /// default, omitted): 50 in views that start abstract (`levelOfDetail` or `communities` set, and `isolatedGrid` off),
    /// else as `isolatedGrid` says. `0`: no such grid (`isolated_grid_threshold`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub isolated_grid_from: Option<usize>,
    /// Provisional (hub references): an edge of a node with at least this many edges in the view is not laid out or routed;
    /// it is drawn as a short stub at its other end, named after the hub (`Snapshot::hub_refs`), as a wiring diagram refers
    /// to another sheet. `None` (the default, omitted): every edge is routed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional, type = "number"))]
    pub hub_refs: Option<usize>,
    /// Provisional (single pass, request 27): edges that share a track in a channel instead of one track each. `target`:
    /// the edges of a channel into the same node run on one track there, drawn over each other like a bus into the node
    /// (as ELK's merged edges). `None` (the default, omitted): one track per edge.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub shared_tracks: Option<SharedTracks>,
    /// Provisional (ADR 0022 §2): the structures the view shows, ranked. A criterion is the parent hierarchy (`parent`) or
    /// a membership dimension; the first criterion that assigns a node owns it in the view (its container), and every
    /// later one holds it softly (drawn as hulls). A dimension that is not listed is neither drawn nor read. Empty (the
    /// default, omitted) means `[parent]`: today's view, byte-identical. See `grouping::owners`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub grouping_priority: Vec<GroupingCriterion>,
    /// Removed (ADR 0022, M1): `membershipViews` was replaced by `groupingPriority`. The options never serialize it, and a
    /// snapshot or a request that still carries it is refused with that message instead of having it ignored silently.
    #[doc(hidden)]
    #[serde(
        default,
        rename = "membershipViews",
        deserialize_with = "refuse_membership_views",
        skip_serializing
    )]
    #[cfg_attr(feature = "ts", ts(skip))]
    pub removed_membership_views: (),
    /// Provisional (ADR 0022 §3): the shape of a membership hull. `rectangle` (the default, omitted) draws the padded
    /// bounding box of the group's boxes, which looks like a container and may overlap one; `polygon` draws the padded
    /// convex hull. A criterion of `groupingPriority` may override it (M1).
    #[serde(default, skip_serializing_if = "HullShape::is_default")]
    pub membership_hull: HullShape,
    /// Provisional (ADR 0022 M3b): hold the soft membership groups whose shown members have one container in the view
    /// together there, each where the cost in crossings and bends stays in a budget that halves with the rank. The held
    /// group is drawn as its hull; its members keep their container. Off by default (omitted).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hold_memberships: bool,
    /// Provisional, computed by the layout with `hubRefs`: the room the references' stubs and names take between two ranks
    /// (added to the layer spacing), kept with the snapshot so that every later operation spaces alike. 0 (omitted): none.
    #[serde(default, skip_serializing_if = "is_zero")]
    #[cfg_attr(feature = "ts", ts(as = "Option<f64>", optional))]
    pub hub_ref_room: f64,
    /// The areas `isolatedGridFrom` gives the grid (`ISOLATED_GRID_ROOT` for the top level), computed by the layout at its
    /// start. Never written or read.
    #[serde(skip)]
    #[cfg_attr(feature = "ts", ts(skip))]
    pub isolated_grid_areas: BTreeSet<String>,
    /// Provisional: the roots of the bus networks (`busLine` nodes), found on the source graph and shown by the visible
    /// node that holds each, so that every view of the graph grows its bus trees from the same roots whatever is
    /// collapsed. Set by the runtime for a view; never written or read.
    #[serde(skip)]
    #[cfg_attr(feature = "ts", ts(skip))]
    pub bus_roots: Vec<String>,
    /// Provisional: how the view draws a bus kept as a node of shape `busLine`: `bar` (the default) a bar in a rank of its
    /// own with one tap per edge; `trunk` no rank and no bar, one shared line from the bus's head (its member nearest the
    /// root of the bus tree) to every other member, drawn as an explicit bus (ADR 0005). Omitted when `bar`.
    #[serde(default, skip_serializing_if = "BusStyle::is_bar")]
    pub bus_style: BusStyle,
    /// ADR 0020, S1-0 and S1-0b: a graph whose areas all flow right to left (`rl`) or bottom to top (`bt`) is laid out
    /// with the positive flow, where single pass runs, and mirrored area by area (a container keeps its header at its
    /// top); logical edge direction is kept. Not for graphs with pins, label places, explicit ports or buses. On by default
    /// since engine 0.5 (S1-4, accepted by measurement); written as `false` when turned off.
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub single_pass_reversed: bool,
    /// ADR 0020, S1-1b: a straight edge that would pass through a node it does not end at is drawn around it instead: its
    /// orthogonal route pulled taut around every node it does not end at or lie in, so it stays one segment where nothing
    /// is in the way and bends at the blockers' corners elsewhere. On by default since 0.5.0 (S1-4); written as
    /// `false` when turned off.
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub straight_detours: bool,
    /// ADR 0020, S1-2: an edge that leaves a region of another strategy (organic, tree, radial) in a layered parent is
    /// routed by the parent to a port on the region's border, on the side its flow uses, and drawn inside the region from
    /// that port to its node by the region's routing. Not for graphs with buses or explicit edge ports. On by default since
    /// engine 0.5 (S1-4); written as `false` when turned off.
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub region_ports: bool,
    /// Experimental (ADR 0020, S1-3): a container with a fixed flow inside an organic or radial area gets border nodes in
    /// its own flow, as in a parent of the same axis: its edges to the outside run inside it along its ranks to its border
    /// and leave it there, and the area draws them straight from that point. Omitted when off, so the default output does
    /// not change.
    #[serde(default, skip_serializing_if = "is_false")]
    pub region_child_ports: bool,
    /// Single pass: every channel between two ranks is as wide as its tracks need (at least the margin on both sides and a
    /// track), narrower than the layer gap where it carries few tracks; the order and the places across the flow are chosen
    /// on the layer gap as before. Only in areas with a fixed flow along their parent's axis below fixed flows. On by
    /// default since engine 0.5 (no change in crossings or bends on any measured dataset, less area); written as `false`
    /// when turned off.
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub channels_by_demand: bool,
    /// With `straightDetours`, the geometric repair of an organic area that cannot clear every straight line within a
    /// bounded budget clears the lines between children of organic areas first and those into its containers within a
    /// bounded budget of their own; their detours draw what remains around the nodes in its way. A repair that finishes
    /// within the bounded budget is as without the option. On by default since 0.5.0; written as `false` when
    /// turned off.
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub nested_edges_by_detour: bool,
    /// Internal (`regionChildPorts`): by container and edge (`"{container}\u{1}{edge}"`), whether the edge's border node
    /// stands at the end of the container's flow (its last rank) rather than at its start: the side that faces the edge's
    /// other end in the area's abstract placement. Derived for each layout, never written or read.
    #[serde(skip)]
    #[cfg_attr(feature = "ts", ts(skip))]
    pub region_child_sides: BTreeMap<String, bool>,
    /// Internal (`settle` with `organicForces`): the share of a damped step a force-directed continuation takes, below 1 in
    /// later calls of one settling so that it converges. Set for each call, never written or read.
    #[serde(skip)]
    #[cfg_attr(feature = "ts", ts(skip))]
    pub settle_cooling: Option<f64>,
    /// Internal (`settle` with `organicForces`): the step is a preview, which the settling repairs once it converges; its
    /// straight edges stay straight instead of taking detours that change from frame to frame. Never written or read.
    #[serde(skip)]
    #[cfg_attr(feature = "ts", ts(skip))]
    pub settle_preview: bool,
    /// Experimental: free directions (`auto`) are laid out with their orientations fixed — every free area left to right,
    /// and every free area top to bottom — so that single pass constructs the edges between areas (ADR 0017) instead of
    /// delegating them, and the drawing with the best published key wins. The snapshot keeps the free directions and the
    /// chosen orientations. Omitted when off, so the default output does not change.
    #[serde(default, skip_serializing_if = "is_false")]
    pub directions_first: bool,
    /// How edges are drawn: orthogonal routes (the default, omitted) or straight segments between the port positions.
    /// Straight routing never bends: an edge that would cross a foreign node is reported as a routing issue.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edge_routing: Option<EdgeRouting>,
    /// Force-directed behaviour of organic areas: a layout that continues an earlier one does not hold the nodes where they
    /// are but relaxes the stress for a few steps from their positions. A node that is pinned (or is being dragged) is held,
    /// the others follow it like on springs, and a node that is let go settles. Omitted when off, so the default output does
    /// not change.
    #[serde(default, skip_serializing_if = "is_false")]
    pub force_directed: bool,
    /// Iteration budget of the organic (stress) placement. Omitted when unset; the default is 300.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub organic_iterations: Option<usize>,
    /// Provisional (#156): the gap between two boxes of an organic area, in layout units. Omitted when unset; the default
    /// is 24. A route between two boxes needs the router's clearance on both sides and a stub at its port, so a gap wider
    /// than the default leaves a route room to leave a node that faces a neighbour.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub organic_gap: Option<f64>,
    /// Provisional (#203): the repair of the default router, when the grid of the whole view is over its bound, searches a
    /// sparse grid of the whole view first, with a cost per bend: a line only in a gap between box edges that offers a way
    /// no neighbouring gap offers, which still holds a way whenever the rectangles leave one wider than a rounding error.
    /// Without it such a route is searched only on grids around it, and one without a way there keeps its shape through the
    /// boxes. Views within the bound are drawn as without the option. Omitted when off.
    #[serde(default, skip_serializing_if = "is_false")]
    pub sparse_repair_grid: bool,
    /// Provisional (#257, ADR 0029 B): a `patch` into a view that does not abstract keeps the places of what the patch does
    /// not touch, places the new nodes inside their containers, lets grown containers push their neighbours, and routes
    /// only the new edges and the routes whose obstacles moved; a large patch, or a local result that runs routes through
    /// nodes or overlaps boxes where a cheap check says an import would not, is laid out as an import (the patched
    /// snapshot's `layoutDiagnostics` says which path ran). Omitted when off; a patch is then laid out as before.
    #[serde(default, skip_serializing_if = "is_false")]
    pub incremental_patch: bool,
    /// Provisional (#257, ADR 0035): a layout that continues an earlier drawing (a `patch`, which starts every area from the
    /// order of the earlier plans) also runs the hierarchical order of all areas, from that order; a run
    /// (that one, or a reversed or shuffled start) takes over only when it draws 2 % fewer crossings, so the order of areas the change does not
    /// touch stays what it was (the shuffles draw a new order everywhere when one wins by a hair). Only where all areas of
    /// the earlier drawing flow along one axis. An import is not affected. Omitted when off.
    #[serde(default, skip_serializing_if = "is_false")]
    pub stable_order: bool,
    /// Provisional (#257, ADR 0035 step 3): with `stableOrder`, a layout that continues an earlier drawing with every node
    /// placed again (a `patch`) keeps the containers whose content and border contract the patch does not change as fixed
    /// blocks: their inner boxes are taken over from the earlier drawing, and only the changed containers, the chain to
    /// the root and the root are placed again. Without `stableOrder` it does nothing. Omitted when off.
    #[serde(default, skip_serializing_if = "is_false")]
    pub fixed_blocks: bool,
    /// Provisional (ADR 0038, spike): lay out every container on its own. An edge that crosses a container border is split at
    /// the border (one port per edge); each container is laid out from its own children with its border ports as fixed
    /// boundary nodes, bottom-up, independent containers of one level in parallel; the level above places the container as a
    /// block with its ports. Falls back to the whole layout, with a diagnostic, for what it does not support (mixed axes, buses,
    /// pins, ports, strategies other than layered, edges at containers). Omitted when off.
    #[serde(default, skip_serializing_if = "is_false")]
    pub separate_containers: bool,
    /// Provisional (ADR 0037): `toggle` in a view that lifts its edges (`levelOfDetail`, `communities`) continues the earlier
    /// drawing instead of laying the view out again: the opened container is laid out on its own, the areas above it
    /// grow and push their neighbours, and only the routes at the container and those a push stretches are routed again.
    /// Falls back to the full layout when it cannot, or when the result is worse than the gate allows (diagnostic
    /// `Local toggle:`). Omitted when off.
    #[serde(default, skip_serializing_if = "is_false")]
    pub local_toggle: bool,
    /// Provisional (ADR 0038, round 4): with `separateContainers`, `localToggle` and `crossingEdges` `bundled` or `auto`, a toggle
    /// carries a container whose edges and ports are those of the earlier layout and only a child changed its size or its ports
    /// (the containers above the toggled one): the boxes right of and below the child move on by its growth (a closed child
    /// lets them close up when nothing overlaps), the routes follow by the same map of the plane, the ends at the child are moved
    /// to its new ports; the container is laid out again when that leaves a route through a box or an end not at its port. The
    /// drawing is then not the one a layout of the new view draws (its quality is gated, not its bytes). Omitted when off.
    #[serde(default, skip_serializing_if = "is_false")]
    pub carry_toggle: bool,
    /// Provisional (ADR 0037, gate G4): with `localToggle`, a toggle is also declined when its result has more route pairs that
    /// share a line segment than the drawing before (the carried and the new routes are not given tracks together, so a new
    /// route can run over a carried one). Without it nothing is checked for. Omitted when off.
    #[serde(default, skip_serializing_if = "is_false")]
    pub local_toggle_strict: bool,
    /// Provisional (ADR 0037): with `localToggle`, a toggle whose new routes find no way around the boxes of their area
    /// (a route that runs through a box; shared lines the tracks cannot separate still decline) widens the channels around
    /// those routes inside the area instead of being declined: the boxes beyond a cut move on by whole tracks, the areas above grow like for an opened container,
    /// and the toggle is tried again (at most three times). Omitted when off.
    #[serde(default, skip_serializing_if = "is_false")]
    pub local_toggle_widen: bool,
    /// Provisional (ADR 0037, #440; **on by default** since 2026-12-06, owner decision): a rule decides per toggle, before the
    /// attempt, whether `localToggle` (with `localToggleWiden`) is tried: when the estimated full layout of the new view
    /// (`detail::local_toggle_rule`) lies between 200 ms and 2.2 s, in a view that lifts its edges and has at least
    /// `liftEdgesFrom` of them. Where the rule says no, the toggle is the full layout, byte for byte. With `localToggle`
    /// set it does nothing (that always tries); not with `separateContainers`. `false` opts out (serialized); the default
    /// `true` is omitted, so a snapshot or request without the field gets it. It acts on `toggle` and `reveal` only: an import
    /// is the same with either value.
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub local_toggle_auto: bool,
    /// Provisional (ADR 0040, #431): a `patch` (and `change`, `diff` with `apply`) in a view that lifts its edges continues the
    /// earlier drawing: a patch that changes no geometry (labels and kinds of nodes) keeps the drawing as it is, and one that
    /// adds or removes nodes or edges lays out only the areas it touches, lets the areas above grow and push, carries the
    /// other routes along and builds the routes at the change (the machinery of `localToggle`, gates G1 to G5 of ADR 0037).
    /// It declines to the layout of today, with a diagnostic `Local patch declined: ...`, when it cannot. Separate from
    /// `incrementalPatch`, which it does not read. Omitted when off.
    #[serde(default, skip_serializing_if = "is_false")]
    pub local_patch: bool,
    /// Internal, never serialized: set by the runtime for the one layout of an incremental patch (the `patch` operation under
    /// `incrementalPatch`), so that the layout continues the earlier drawing as ADR 0029 B describes. Other operations leave
    /// it off, whatever `incrementalPatch` says.
    #[serde(skip)]
    #[cfg_attr(feature = "ts", ts(skip))]
    pub continue_patch: bool,
    /// Internal, never serialized: set by the runtime for the one layout of a `toggle` under `localToggle`, so that the layout
    /// continues the earlier drawing (ADR 0037). Other operations leave it off, whatever `localToggle` says.
    #[serde(skip)]
    #[cfg_attr(feature = "ts", ts(skip))]
    pub continue_toggle: bool,
    /// Internal, never serialized: set by the runtime, together with `continue_toggle`, for the one layout of a patch under
    /// `localPatch` (ADR 0040). It makes the local layout judge itself as a patch: the shared-line gate G4 is checked again over the
    /// touched areas after the last nudge, and the share of routes the repair may draw is measured against the touched areas. A toggle never sets it.
    #[serde(skip)]
    #[cfg_attr(feature = "ts", ts(skip))]
    pub continue_local_patch: bool,
    /// Provisional (#1153): an internal flag of `liftRow` and `dropRow`, never set by a request or serialized: the in-place
    /// patch may continue a drawing whose graph declares ports (the lifted edge starts at a row's port).
    #[serde(skip)]
    #[cfg_attr(feature = "ts", ts(skip))]
    pub patch_with_ports: bool,
    /// Experimental (ADR 0016, amendment *Pins in single pass*, steps P1 and P2): under single pass, and in the
    /// hierarchical pipeline it falls back to, a pinned node (leaf or container) of an area that flows left to right or top
    /// to bottom is a constraint of the arrangement: the pin chooses its rank and its order there and holds its place
    /// across the flow, and along the flow it stands in its rank's band (the difference is reported in the layout
    /// diagnostics). Without it, and when any pin of the view is another one (in an area of another strategy or of a
    /// reversed flow), the pins are handled as before and take the view off that pipeline. Omitted when off.
    #[serde(default, skip_serializing_if = "is_false")]
    pub pins_in_single_pass: bool,
    /// Experimental minimum-displacement overlap constraints for organic placement and repair. Off by default.
    #[serde(default, skip_serializing_if = "is_false")]
    pub vpsc_overlap_removal: bool,
    /// Experimental conflict-directed organic repair, with the exhaustive search as a fallback. Off by default.
    #[serde(default, skip_serializing_if = "is_false")]
    pub directed_repair: bool,
    /// A fresh organic placement continues after the stress with forces in the manner of d3-force (springs one node spacing
    /// long between where the edges end, many-body repulsion, box collision, a push off the straight edges, and a pull
    /// toward the centroid), which closes the gaps the stress leaves and leaves the repair little to resolve. Taken per area
    /// only where the straight edges cross no more often and pass through no more boxes; a drawing that keeps a geometry
    /// issue is laid out again without the forces. A node's loops take a corner where no neighbour lies. On by default
    /// since 0.6.0; written as `false` when turned off.
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub organic_forces: bool,
    /// Provisional (#722): the repair of organic areas, which moves boxes until no box overlaps another and no straight edge
    /// passes through a box. Off: the placement stands as it is drawn, the conflicts that remain are reported as geometry
    /// issues and not resolved (a straight line over a node is drawn as it is, with `edgeRouting: "straight"` and
    /// `straightDetours: false`). With `scalableStress` the placement separates the boxes (no overlap on the five dense inputs measured, not guaranteed); views that mix organic and layered areas are not covered by the measurement. On by default; written as
    /// `false` when turned off.
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub organic_repair: bool,
    /// Provisional (#723): a layout that continues an earlier drawing (a patch, a filter that compacts, a configure) keeps the
    /// boxes of the children of an organic area that the earlier drawing had where they were, and places the others (the new
    /// nodes) next to the earlier boxes of their neighbours; the placement runs no stress and does not seed again from the
    /// pivots. Only the repair, which resolves overlaps and straight lines through boxes, may move a kept box. A fresh import is
    /// unchanged. Omitted when off.
    #[serde(default, skip_serializing_if = "is_false")]
    pub organic_warm_start: bool,
    /// Provisional (#722): what a fresh layout does when the repair of its organic areas used its whole scan budget with the
    /// stress it was given. `scalableStress`: the layout is made again with the scalable stress (which places the boxes
    /// apart and the straight lines clear of them, at 2 to 10 times the area on the dense inputs), and the answer says so in
    /// its layout diagnostics and keeps `scalableStress` in its options. Only for a view whose areas are all organic (the
    /// scalable stress also stops the whole-drawing re-routing of layered areas); otherwise, or where the area is over the
    /// scalable bound, the answer is the one without the option and its layout diagnostics say why there was no fallback.
    /// With the option the first attempt's repair has 100,000 scans instead of 200,000 (not for a force-directed layout).
    /// `none` (the default, omitted): the drawing stays with the conflicts it has.
    #[serde(default, skip_serializing_if = "OrganicFallback::is_none")]
    pub organic_fallback: OrganicFallback,
    /// Provisional (#884): a work budget for a layout, in deterministic units (never wall time, so the answer is the same on
    /// every platform and thread count): the repair's scans, the router's steps and the octilinear refinement's units, each
    /// phase against the same number. A layout that reaches it in a phase is refused (`layoutWorkBudget: reached in
    /// repair|placement|routing: N of M ...`, answered with `code: "workBudget"`), never answered with a partial drawing, so
    /// that the host can lay the view out with a cheaper strategy. One budget per layout: a failed single-pass attempt and the
    /// layout after it, the areas, and with `separateContainers` the containers count together. A budget the layout stays
    /// within gives the answer of no budget. Not the `workBudget` of refine, estimate and overview requests. Omitted when not
    /// set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout_work_budget: Option<u64>,
    /// Provisional spike (ADR 0056, `benchmarks/results/organic-spike-0056-20261217.md`): how a fresh organic area is
    /// placed. `reserved`: the default stress, then sweeps that push boxes off the straight edges they block (a batch push
    /// along the blocker's normal) before the separation, and a repair of 20,000 scans. `constructive`: no simulation; a
    /// pivot-MDS picture, communities by label propagation, community boxes packed, members on grid cells, and a repair
    /// of 1,500 scans. `auto` (provisional, ADR 0056): per fresh organic area, `constructive` when the area has at least 100
    /// children and at least 1.5 links per child, else the default stress path, unchanged (and the default repair budget);
    /// the layout diagnostics say which ran. A continuation, a pinned area and a warm start use the default path. `none`
    /// (default, omitted).
    #[serde(default, skip_serializing_if = "OrganicMethod::is_none")]
    pub organic_method: OrganicMethod,
    /// The loops of a node take the corner of the node where no other box lies in their way (then the corner whose sides
    /// carry the fewest other edges, as before); the loops take no part in the placement, and a blocked corner made the
    /// router take them around the neighbour, with bends. On by default since 0.6.0; written as `false` when turned off.
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub loop_space: bool,
    /// Experimental bounded repulsion from projected edge chords at the end of organic stress. Off by default.
    #[serde(default, skip_serializing_if = "is_false")]
    pub node_edge_repulsion: bool,
    /// Experimental sparse stress for organic placement: exact targets for graph neighbours and pivots instead of the full
    /// distance matrix, so an area may hold more children than the dense bound. Off by default.
    #[serde(default, skip_serializing_if = "is_false")]
    pub sparse_stress: bool,
    /// Experimental scalable organic placement: pivot initialization, sparse stress whose pivot terms are weighted by the pivot
    /// regions (Ortmann, Klimenta and Brandes, GD 2016), then rounds that alternate a stress step with a separation of
    /// overlapping boxes. An area may hold up to `SCALABLE_MAX_NODES` children. Off by default; takes precedence over
    /// `sparseStress`.
    #[serde(default, skip_serializing_if = "is_false")]
    pub scalable_stress: bool,
    /// Experimental size-aware stress targets for organic placement: a pair's target length adds the half-extents of both
    /// children, so large nodes are kept apart by the stress itself. Off by default.
    #[serde(default, skip_serializing_if = "is_false")]
    pub size_aware_stress: bool,
    /// Provisional: after the octilinear star placement (strategy `octilinear`), a local search on its lattice moves nodes
    /// and branches so that the links outside the spanning tree are octilinear too and the lines run straighter and
    /// shorter, as a hand-drawn metro map (`tree::octilinear_arrange`). Its cost is bounded by a deterministic work
    /// budget per group; groups above 400 nodes are left as placed. Only the `octilinear` strategy reads it. Off by
    /// default and omitted when off.
    #[serde(default, skip_serializing_if = "is_false")]
    pub octilinear_refine: bool,
    /// Provisional: the width to height the `octilinear` strategy keeps when an area holds several connected groups: the
    /// groups are packed in rows (shelves), and the row is chosen so that the drawing's width to height (boxes included) is
    /// the nearest to this value that the groups allow (a group wider than the row sets it). Each group's drawing is only
    /// translated. 0 (the default, omitted) is the built-in aim of 3:2 counted in lattice cells (drawings unchanged);
    /// other values are limited to 0.1 to 100.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub octilinear_aspect: f64,
    /// Provisional (#1100): in an `octilinear` area whose stations are groups (an area with a container among its children) the
    /// lattice is not one square cell the size of the largest group: each column is as wide as its widest box and each row as
    /// high as its highest, with the gap between neighbours, so the groups lie near each other and the extent follows their
    /// sizes (`tree::octilinear_arrange_capped`). An area of nodes only keeps the square lattice, whose diagonals are at 45
    /// degrees. Only the `octilinear` strategy reads it. Off by default and omitted when off.
    #[serde(default, skip_serializing_if = "is_false")]
    pub octilinear_compact: bool,
    /// Provisional (#1100): a link of an `octilinear` area that no routing style is set for (`defaultRouting`, `containerRouting`,
    /// `edgeRouting`) is drawn as a straight segment between its ports with no slanted segment: a segment that is neither
    /// horizontal, vertical nor at 45 degrees becomes a 45 degree and an axis-parallel part (one bend), also between nodes of
    /// different groups of the area, and a segment through a node is led round it on the 45 degree grid. Without the option such
    /// a link goes through the orthogonal router. Only the `octilinear` strategy reads it. Off by default and omitted when off.
    #[serde(default, skip_serializing_if = "is_false")]
    pub octilinear_links: bool,
    /// Use the hierarchical layered pipeline where the graph's area modes support it. Set false to use the previous
    /// layered layout for comparison. The pipeline does not change explicit tree, radial or organic area strategies.
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub layered_construction: bool,
    /// Provisional opt-in complete abstract routing after placement, instead of the
    /// legacy constructor/probe loop. Requires a uniformly positive-flow layered
    /// hierarchy, default orthogonal routing, no bundling, pins or fixed sizes.
    /// Unsupported requests fail explicitly. Refinement keeps its incumbent and
    /// existing candidate portfolio; this option is not output-equivalent.
    /// On by default since engine 0.2, with `single_pass` and `single_pass_auto` (ADR 0016); written as `false` when a layout
    /// fell back to the other pipeline.
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub abstract_routing: bool,
    /// Provisional opt-in (requires `abstract_routing`): construct once and do not correct afterwards. Abstract
    /// completion keeps plan, growth and construction, but draws edges the constructor delegates with their simple
    /// port-to-port seed route instead of searching or repairing them, and counts them in the layout diagnostics.
    /// The hierarchical order is chosen after the backward-edge border correction, and the placement keeps the border
    /// ranks it chose. Refinement plans no candidates. On by default since engine 0.2 (ADR 0016), accepted by its quality gate;
    /// written as `false` when a layout fell back to the other pipeline.
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub single_pass: bool,
    /// Use single pass where it works, and the other pipeline, with a diagnostic, where it fails: on by default since engine
    /// 0.2 (ADR 0016; omitted when on, written as `false` when off). An import or a `configure` with this option on turns on
    /// `abstract_routing` and `single_pass`. A layout that fails with them turns them off, so these two options say which
    /// pipeline made the drawing, and later edits and the refinement stay on it until the next import or `configure`, which
    /// keeps an edit from changing pipeline twice.
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub single_pass_auto: bool,
    /// Provisional, for measurement: the seed of the shuffled starts of the hierarchical order (runs from the fourth on).
    /// 0 (the default, omitted) keeps the order that was used before the option existed. Quality gates average over seeds
    /// (ADR 0016); a drawing made with one seed is as valid as with any other.
    #[serde(default, skip_serializing_if = "is_zero_seed")]
    pub order_seed: u32,
    /// Experimental (plan section 4a, global layering, iteration 1): the most visible nodes the first view of an import lays
    /// out. Containers are collapsed to stay within it, the outermost first, and expanded level by level while it holds.
    /// 0 (the default, omitted) lays out every node.
    #[serde(default, skip_serializing_if = "is_zero_count")]
    pub visible_node_budget: usize,
    /// Provisional: containers with more children than this (the root included) are divided into communities of their
    /// children, found from the edges between them (the cluster overview's Louvain), shown as containers of kind
    /// `community`, collapsed at first and opened with `toggle`. They exist only in the view: the source graph is
    /// unchanged. 0 (the default, omitted) adds none.
    #[serde(default, skip_serializing_if = "is_zero_count")]
    pub communities: usize,
    /// Provisional: groups given by the data or its domain, by node id: the path of groups the node belongs to inside its
    /// container (`["Billing", "Invoices"]`). They become containers of kind `group` in the view only, nested along the path,
    /// before `communities` divides what is still large. Ids the graph does not have are ignored (a mapping may cover more
    /// than the imported view). Omitted when empty.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub groups: BTreeMap<String, Vec<String>>,
    /// Provisional: the level of detail, which containers an import shows collapsed: those at `depth` or deeper (0: every
    /// one; the top level is depth 0) and those of the `kinds` listed. Unset (the default, omitted): none, except the
    /// containers that `communities` and `groups` add, which start collapsed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level_of_detail: Option<LevelOfDetail>,
    /// Provisional: an edge between nodes in different containers is drawn between the outermost containers its ends
    /// differ in, and those of one pair of containers as one route with their weights (as between collapsed containers);
    /// edges between siblings stay as they are. A view of many open groups with dense traffic between them draws one route
    /// per pair of groups instead of one per edge. `None` (the default, omitted): on in views that start abstract (with
    /// `levelOfDetail` or `communities`, where member edges between opened containers otherwise make the drawing grow to a
    /// million units), off elsewhere; `true` or `false` sets it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional, type = "boolean | \"auto\""))]
    pub lift_edges: Option<LiftEdges>,
    /// Internal, never serialized (ADR 0038, round 4): set by `separateContainers` for the layout of one container, whose far
    /// ends stand in as nodes outside it: a border node then takes the lane of its inside neighbour only (the lane of the
    /// stand-in outside means nothing).
    #[serde(skip)]
    #[cfg_attr(feature = "ts", ts(skip))]
    pub inside_borders: bool,
    /// Internal, never serialized (ADR 0038, round 5): set by `separateContainers` for the layout of one container: groups of
    /// nodes (the ranks of the container's area in the global plan, children, dummies and border nodes; the far ends
    /// outside) whose order across the flow the ordering and the hierarchical sweep keep, whatever else stands between them.
    #[serde(skip)]
    #[cfg_attr(feature = "ts", ts(skip))]
    pub given_order: Vec<Vec<String>>,
    /// Provisional (ADR 0038, round 3): how the edges between nodes of different containers are drawn. `lifted`: as `liftEdges`
    /// (one aggregated edge per pair of the outermost differing containers, the individual edges invisible); `individual`: every
    /// edge routed on its own at every level; `bundled`: one trunk per pair of containers at the level where the ends part,
    /// and inside each container every edge from a shared border port of its bundle to its own node (the whole edge is
    /// inner piece, trunk, inner piece, in logical direction); `auto`: `bundled` for a pair of containers with at least
    /// `bundleFrom` edges, `individual` below (a number of the graph and the view state, never of the zoom). `bundled` and
    /// `auto` act in `separateContainers` layouts (elsewhere they draw every edge on its own). When set, it replaces `liftEdges`
    /// and the default of views that start abstract. Unset (the default, omitted): as before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub crossing_edges: Option<CrossingEdges>,
    /// Provisional (ADR 0038, round 3): the number of edges from which `crossingEdges: auto` bundles the edges of a pair of
    /// containers (unset: `DEFAULT_BUNDLE_FROM`). Omitted when unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub bundle_from: Option<usize>,
    /// Provisional: the threshold of `liftEdges: "auto"`: the number of edges between nodes that are not siblings (not the
    /// same parent) in the source graph from which the import lifts them. `None`: `DEFAULT_LIFT_EDGES_FROM`. Omitted when unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional, type = "number"))]
    pub lift_edges_from: Option<usize>,
    /// Provisional (view state, set by `filter`): what the view hides, keeping the place of the rest. Omitted when empty.
    #[serde(default, skip_serializing_if = "Hidden::is_empty")]
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<Hidden>"))]
    pub hidden: Hidden,
    /// Provisional: the children `communities` leaves out of Louvain (hubs). Omitted when empty.
    #[serde(default, skip_serializing_if = "CommunityHubs::is_empty")]
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<CommunityHubs>"))]
    pub community_hubs: CommunityHubs,
    /// Provisional (#237): the algorithm `communities` finds them with: `louvain` (the default, omitted) or `leiden`,
    /// whose communities are always connected.
    #[serde(default, skip_serializing_if = "CommunityAlgorithm::is_louvain")]
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<CommunityAlgorithm>"))]
    pub community_algorithm: CommunityAlgorithm,
    /// Provisional (#237): the resolution γ of the modularity `communities` optimises, a number > 0: larger gives smaller
    /// communities. Unset (the default, omitted): 1. Another value is refused when the view is structured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub community_resolution: Option<f64>,
    /// Provisional (#469): the most links (pairs of members) a cluster `communities` makes may hold; a cluster with more is
    /// divided again into nested communities, recursively, until each holds at most this many or no division helps (a
    /// cluster too dense to open within an `edges` budget). Set by the engine from `levelOfDetail.edges` when the search of
    /// `edgesBindCommunities` or `detail: auto` chooses the division, and kept in the snapshot's options so that the
    /// structure is derived again the same. Written only where the search derives the division (no `communities` of your own); a division you chose with `communities` stays flat unless you set this yourself. It is part of the stored choice like `communities`: a re-import with the snapshot's options does not search again and keeps it, even with another `edges`; clear `communities` and `communityLinks` to derive both again. A link is one pair of distinct members (parallel edges and both directions count once, self-loops not at all), as the `edges` budget counts routes. Unset (the default, omitted): clusters are not divided again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional, type = "number"))]
    pub community_links: Option<usize>,
    /// The name before engine 0.4 (`initialCollapse`), refused with a message that names the new one.
    #[serde(
        default,
        rename = "initialCollapse",
        skip_serializing,
        deserialize_with = "renamed_to_level_of_detail"
    )]
    #[cfg_attr(feature = "ts", ts(skip))]
    pub renamed_initial_collapse: (),
    /// Provisional (view state, set by `reveal`): containers shown in part. The children listed for a container are shown;
    /// the others are gathered in a collapsed container `rest:<id>` of kind `rest` ("+N more"), which a `toggle` dissolves.
    /// Omitted when empty.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub partial: BTreeMap<String, Vec<String>>,
    /// Provisional (view state, set by `toggle` of a lane, #727): the groups of the first criterion drawn as lanes
    /// (`groupingPriority` `as: lanes`) that are collapsed, sorted. A collapsed lane is one aggregated box of the view in its
    /// band. Under `swimlanes` (#1115) the ids of the lane containers that are collapsed. Omitted when empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub collapsed_lanes: Vec<String>,
    /// Experimental (plan section 4a, global layering, iteration 2; needs `layered_construction`): in a layered area with a
    /// fixed flow, an expanded child container of the same flow axis takes part with its children in the area's ranks, as
    /// a contiguous block, instead of being laid out on its own. Off by default; omitted when off.
    #[serde(default, skip_serializing_if = "is_false")]
    pub global_layering: bool,
    /// Find a shared order for hierarchical areas and route through their planned sections. Enabled with the default
    /// layered pipeline; set false to compare against the earlier per-area ordering.
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub hierarchical_ordering: bool,
    /// Experimental (needs `hierarchical_ordering`): the ranks of every layered area minimise the summed spans of its links,
    /// weighted by their edges (network simplex), instead of the longest paths. Off by default; omitted when off.
    #[serde(default, skip_serializing_if = "is_false")]
    pub simplex_ranks: bool,
    /// Experimental (derived by the runtime, not set by a user): the size a collapsed container takes, estimated from its
    /// content (inside out), so that expanding it moves the outer picture little. Omitted when empty.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub collapsed_sizes: BTreeMap<String, NodeSize>,
    /// Provisional (derived by the runtime with `communities`, not set by a user): what an edge that stands for collapsed
    /// content represents, by edge id: the edges between its two visible ends in its own direction (`forward`) and in the
    /// other (`backward`). The route takes `forward` as its weight; the scene reports `backward` as `backWeight`, so a
    /// renderer can draw both directions on one route. Omitted when empty.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub aggregate_weights: BTreeMap<String, AggregateWeight>,
    /// Optional limit on the drawing's larger extent, in units. Not a constraint the search enforces: when the result
    /// spans more, a routing issue reports it (the search is not extent-aware, so this proves nothing about feasibility).
    /// Omitted when unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_extent: Option<f64>,
    /// Experimental. Re-routes every ordering candidate before the key compares it, so an ordering's layout competes with
    /// its own routing. Off by default; on the benchmark corpus the effect is mixed (see
    /// `benchmarks/results/portfolio-coordinator-20261023.md`), so it is not a recommended setting.
    #[serde(default, skip_serializing_if = "is_false")]
    pub routed_candidates: bool,
    /// Authored container sizes by container ID (ADR 0010). An axis without a value follows its content. Omitted when
    /// empty, so default documents do not change.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub container_sizing: BTreeMap<String, ContainerSizing>,
    /// Experimental. The number of archive entries after the incumbent that each get one routing pass after the first
    /// stage, in archive order, whether or not they were published. Off (0) by default; the default portfolio is unchanged.
    #[serde(default, skip_serializing_if = "is_zero_count")]
    pub archive_refinement: usize,
    /// Spacing between parallel routes. The prototype uses 6.
    pub track_spacing: f64,
    /// Provisional: the least gap between two neighbours of a rank (across the flow), before label room is added. `None` (the
    /// default, omitted) keeps 24.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_spacing: Option<f64>,
    /// Provisional: the least gap between two ranks (along the flow), before label room is added and channels widen for their
    /// tracks. `None` (the default, omitted) keeps 64.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer_spacing: Option<f64>,
    /// Provisional (single pass): explicit ports on any side. An edge end whose port lies across the flow or on the side
    /// against it is constructed through a short lead around its node instead of being left to the fallback router. Off by
    /// default (omitted), so default drawings do not change.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub port_sides: bool,
    /// Provisional: the constructed layered routes search their lanes across the flow only near their ends (as far across as
    /// the edge reaches along the flow, at least 16 tracks), and over the whole width only when they find no way there. A
    /// search over the whole width costs time quadratic in the number of boxes across the drawing. Off by default (omitted),
    /// so default drawings do not change.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub route_search_window: bool,
    /// Provisional (single pass): areas without a fixed flow (organic, tree, radial) and straight routing are allowed in a
    /// single-pass layout. Those areas keep their own placement and their edges go to the router that completes single pass;
    /// a layered child that grows moves its siblings apart. Off by default (omitted): such graphs use the pipeline before
    /// single pass, as before.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub single_pass_mixed: bool,
    /// Polyline routing (`polyline`, `roundedPolyline`) in single pass: the layout routes such edges orthogonally, as it
    /// always did, and the scene pulls them taut; before, a graph with polyline routing fell back to the pipeline before
    /// single pass. On by default since 0.7.0; written as `false` when turned off (then such graphs fall back as before).
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub single_pass_polyline: bool,
    /// The clearance routes keep from nodes, their own nodes included beyond the stub at their port. It is a hard
    /// constraint (ADR 0005): the default is `DEFAULT_REQUIRED_CLEARANCE`, so it always applies. An explicit `null` is
    /// the opt-out: proximity is then a weighted quality term with the fixed `HUG_MARGIN` (docs/adr/0002-quality-model.md).
    #[serde(
        default = "default_required_clearance",
        skip_serializing_if = "is_default_required_clearance"
    )]
    pub required_clearance: Option<f64>,
    /// Experimental: during clearance widening, re-place affected areas and reuse routes whose geometry is unchanged.
    /// Candidate selection and geometry validation still use the common rules; off by default.
    #[serde(default, skip_serializing_if = "is_false")]
    pub incremental_clearance_widening: bool,
    /// Adds corridor centres as candidate tracks for routes.
    pub routing_corridors: bool,
    /// Spreads parallel route segments to the track spacing after routing.
    pub routing_track_separation: bool,
    /// Orthogonal routing engine.
    pub routing_engine: RoutingEngine,
    /// Lets nodes slide inside their layer towards the centre of their links (free positioning).
    pub free_placement: bool,
    /// Evaluations for the routing-aware placement search during refinement. Zero disables it.
    pub placement_search: usize,
    /// Node positions fixed by the curator, keyed by leaf node id: the top-left corner relative to the direct
    /// parent (the world origin for root nodes). Stored, validated and honoured by placement; the editor offers them
    /// as controls. Omitted when empty, so default output does not change.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub pins: BTreeMap<String, Point>,
    /// Provisional (#843): a host-given set of top-level node ids drawn close together as one group; every other node is
    /// marked `faded` in the scene. The runtime lays the set out alone and keeps its places in `focus_places` (so they stay as the
    /// set grows; `pins` stay the host's). Omitted when empty, so default output does not change.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub focus_set: Vec<String>,
    /// Provisional (#919): on an import, the host's order of the nodes, best first. The view keeps the first `limit` ids of the
    /// list that are nodes of the graph (a repeated id counts once; an id that is no node is refused); the nodes the list does
    /// not name follow in the engine's order when the list is shorter than the limit. A request input only: never written to a
    /// snapshot. Empty (the default): the engine's order.
    #[serde(default, skip_serializing)]
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<Vec<String>>"))]
    pub import_order: Vec<String>,
    /// Provisional (#843), derived from `focus_set` by the runtime and kept apart from `pins`: the places of the set's members.
    /// The layout reads them as pins where the host has not pinned the member (a host pin wins); clearing or shrinking the set
    /// removes them, and `pins` stay as the host wrote them. Omitted when empty.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub focus_places: BTreeMap<String, Point>,
    /// Provisional (#855, ADR 0016 amendment): with a `focus_set`, the set is held by the single-pass arrangement
    /// (`pins_in_single_pass` for the set's places) instead of the earlier pin pipeline, so the view stays on single pass and
    /// a graph with bus lines is not refused. Omitted when off, so default output does not change.
    #[serde(default, skip_serializing_if = "is_false")]
    pub focus_block: bool,
    /// Provisional: orders the user chose by a drag in a layered area, keyed by node id. The node stands in its rank right
    /// after the named sibling, or first. A hint whose sibling is in another rank has no effect. Omitted when empty.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub order_hints: BTreeMap<String, OrderHint>,
    /// Provisional (#773): leaves that stand in the first or the last layer of their container, keyed by node id, in
    /// layered containers (the strategy is not `layered` elsewhere: the hint is ignored and named in the layout
    /// diagnostics). `first` and `last` follow the flow, in every direction. Several nodes with a hint share a layer; a
    /// link between two nodes with the same hint puts the later one in the next layer. A link against the hints is
    /// turned for the layout and keeps its direction in the output. Omitted when empty.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub layer_hints: BTreeMap<String, LayerHint>,
}

/// Provisional (ADR 0022): the membership dimensions of a graph. A node has one container (`Node::parent_id`); a
/// membership says that it also belongs to a zone, a team or a layer, and several of those at once. Memberships are
/// authored domain data, like `Graph::buses`: the engine never derives them, and they never change the containment tree.
/// How a dimension is shown is a view option (`LayoutOptions::grouping_priority`), not data. Omitted when empty, so a
/// graph without memberships serializes exactly as before.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Memberships {
    /// The dimensions in the order they are declared, which is the order everything derived uses.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dimensions: Vec<MembershipDimension>,
}

impl Memberships {
    pub fn is_empty(&self) -> bool {
        self.dimensions.is_empty()
    }

    /// The dimension with this id, if it is declared.
    pub fn dimension(&self, id: &str) -> Option<&MembershipDimension> {
        self.dimensions.iter().find(|d| d.id == id)
    }

    /// The refusals of ADR 0022 §5 that concern the data itself: a dimension id declared twice, a group id declared
    /// twice within its dimension, a `parent` that names no group of the same dimension, and a cycle of `parent` links.
    /// Member ids the graph does not have are not refused (they are ignored and counted).
    pub fn validate(&self) -> Result<(), String> {
        let mut dimensions = BTreeSet::new();
        for d in &self.dimensions {
            if d.id == grouping::PARENT {
                return Err(
                    "A membership dimension may not be called `parent`: the name is the parent hierarchy's".into(),
                );
            }
            if d.id.is_empty() || !dimensions.insert(d.id.as_str()) {
                return Err(format!("Empty or duplicate membership dimension: {}", d.id));
            }
            let mut parent: BTreeMap<&str, Option<&str>> = BTreeMap::new();
            for g in &d.groups {
                if g.id.is_empty() || parent.insert(g.id.as_str(), g.parent.as_deref()).is_some() {
                    return Err(format!(
                        "Empty or duplicate membership group: {}/{}",
                        d.id, g.id
                    ));
                }
            }
            for g in &d.groups {
                if let Some(p) = g.parent.as_deref() {
                    if !parent.contains_key(p) {
                        return Err(format!(
                            "Membership group {}/{} names the parent {p}, which {} does not declare",
                            d.id, g.id, d.id
                        ));
                    }
                }
                // Bounded by the number of groups: a longer walk is a cycle.
                let mut at = g.parent.as_deref();
                let mut walked = 0usize;
                while let Some(p) = at {
                    walked += 1;
                    if walked > d.groups.len() {
                        return Err(format!(
                            "Membership groups of {} form a parent cycle at {}",
                            d.id, g.id
                        ));
                    }
                    at = parent.get(p).copied().flatten();
                }
            }
        }
        Ok(())
    }
}

/// Provisional (ADR 0022): one dimension of memberships (`zone`, `team`, `layer`, …) with its groups in the order they
/// are declared. That order is the lane order, the legend order and the iteration order of everything derived from it.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MembershipDimension {
    pub id: String,
    /// What the dimension is called in the drawing. The engine does not read it; it is carried to the viewer.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<MembershipGroup>,
}

/// Provisional (ADR 0022): one group of a dimension. `members` are node ids; an id the graph does not have is ignored
/// and counted, not an error, because a host mapping may cover more than the imported view.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MembershipGroup {
    pub id: String,
    /// What the group is called in the drawing; its id where this is empty.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
    /// Nests this group inside another group of the same dimension, so membership here implies membership there: a group
    /// covers its own members and those of every group below it, and a parent does not list them again. An overlay
    /// therefore draws a sub-zone inside its zone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub parent: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub members: Vec<String>,
}

/// Provisional (ADR 0022 §3): the outline of a membership hull. Both are comparison geometry, no trigonometry.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum HullShape {
    /// The padded bounding box of the group's boxes: a box that looks like a container and may overlap one.
    #[default]
    Rectangle,
    /// The padded convex hull of the group's boxes: tighter around scattered members, with diagonal edges.
    Polygon,
}

impl HullShape {
    pub fn is_default(&self) -> bool {
        *self == HullShape::Rectangle
    }
}

/// Refuses the removed option `membershipViews` (ADR 0022, M1) with the way to say the same with `groupingPriority`.
fn refuse_membership_views<'de, D: serde::Deserializer<'de>>(_: D) -> Result<(), D::Error> {
    Err(serde::de::Error::custom(
        "membershipViews was removed (ADR 0022, M1): use groupingPriority, e.g. \
         [{\"by\": \"parent\"}, {\"by\": \"<dimension>\"}] to draw a dimension as hulls",
    ))
}

/// Provisional (ADR 0022 §2): one criterion of `LayoutOptions::grouping_priority`.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GroupingCriterion {
    /// `parent` (containment from `parentId`) or the id of a declared membership dimension.
    pub by: String,
    /// The value priority of a dimension: when a node is in several of its groups that are not one path, the first of
    /// these that holds it owns it. Unlisted groups follow in their declared order. Not allowed on `parent`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<Vec<String>>"))]
    pub values: Vec<String>,
    /// How the criterion's groups are rendered where it owns nodes. `lanes` of the first criterion are bands across the flow of the top level (M4a); elsewhere it is accepted and reported as not yet applied
    /// (ADR 0022, M4); its groups are drawn as containers until then.
    #[serde(
        default,
        rename = "as",
        skip_serializing_if = "GroupingRendering::is_default"
    )]
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<GroupingRendering>"))]
    pub render: GroupingRendering,
    /// The shape of this criterion's hulls where it holds nodes softly; `LayoutOptions::membership_hull` without it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub hull: Option<HullShape>,
    /// The groups of a dimension this criterion considers; empty (the default) considers them all. Considered groups take
    /// part in everything the criterion does — they own nodes as containers, are held softly in the layout (M3) and are
    /// drawn — and a member of a nested group belongs to the deepest considered group on its path. A group not considered
    /// takes part in none of it, so the nodes it would own fall to the next criterion. Not allowed on `parent`. Lets a
    /// view work with one document among hundreds (ADR 0022 §2).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<Vec<String>>"))]
    pub consider: Vec<String>,
}

/// Provisional (ADR 0022 §3): how an owning criterion's groups are drawn.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum GroupingRendering {
    /// Nested boxes.
    #[default]
    Containers,
    /// Bands (ADR 0022, M4).
    Lanes,
}

impl GroupingRendering {
    pub fn is_default(&self) -> bool {
        *self == GroupingRendering::Containers
    }
}

/// An explicit bus (`Graph::buses`): edges drawn with one shared trunk. The edges that share an end (all one source,
/// or all one target) leave (enter) that node by one port and share the way to where they branch off.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct Bus {
    pub id: String,
    /// The member edges of a bus drawn on shared routes. Optional in input (`[]`); a bus with `taps` is a shared medium
    /// whatever its input `edges` hold: they are dropped at the import (`Graph::taps_as_media`, #145), and the view fills
    /// them with the lines it draws.
    #[serde(default)]
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<Vec<String>>"))]
    pub edges: Vec<String>,
    /// What the bus is called in the drawing ("CAN 500 kbit/s"). Placed like an edge label when the options give its size
    /// under `edge_labels["bus:<id>"]`; omitted when none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub label: Option<String>,
    /// Provisional: a bus line, the view of a node of shape `busLine` (ADR 0019 view model): the source graph keeps the bus
    /// as a node with its edges; the view leaves the node and those edges out and keeps them here, one tap per edge, drawn
    /// as a bar past the nodes they attach (`Snapshot::bus_lines`). Omitted when empty (a bus of shared edges).
    ///
    /// Also an input (buses as data): a bus given with `taps` and no node of its own is drawn the same way, and `trace`,
    /// `neighbourhood` and `filter` treat it as a shared medium as they do a `busLine` node (`id` names the bus; the taps'
    /// `edge` ids must not collide with the graph's edges).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<Vec<BusTap>>"))]
    pub taps: Vec<BusTap>,
    /// Provisional: with `taps`, the bus node's kind and parent in the source graph. Omitted when unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub parent_id: Option<String>,
}

/// Provisional: one edge of a bus line (`Bus::taps`): the edge, the node at its other end, whether the edge runs from that
/// node to the bus (`toBus`) or from the bus to it, and the edge's kind.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct BusTap {
    pub edge: String,
    pub node: String,
    pub to_bus: bool,
    pub kind: String,
    /// All the edges between the node and the bus (#883), each with its direction and kind, when there are several
    /// (a member that sends and receives, or sends twice): the tap is drawn once, for the first edge. Empty for a tap of one
    /// edge, so that every other answer stays as it was.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub edges: Vec<BusTapEdge>,
}

impl BusTap {
    /// The tap's edges with their direction: `edges`, or the one edge of a tap without a list.
    pub fn edge_list(&self) -> Vec<BusTapEdge> {
        if self.edges.is_empty() {
            vec![BusTapEdge {
                id: self.edge.clone(),
                to_bus: self.to_bus,
                kind: self.kind.clone(),
            }]
        } else {
            self.edges.clone()
        }
    }

    /// Takes the edges of `other` (a tap of the same node and bus) after its own, each edge id once; the tap's own `edge`,
    /// `to_bus` and `kind` stay the first edge's. The list stays empty when the result is one edge.
    pub fn absorb(&mut self, other: &BusTap) {
        let mut list = self.edge_list();
        for e in other.edge_list() {
            if !list.iter().any(|k| k.id == e.id) {
                list.push(e);
            }
        }
        self.edges = if list.len() > 1 { list } else { Vec::new() };
    }
}

/// Provisional (#883): one edge of a tap that carries several (`BusTap::edges`).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct BusTapEdge {
    pub id: String,
    pub to_bus: bool,
    pub kind: String,
}

/// Provisional: where a bus line is drawn (`Snapshot::bus_lines`), in absolute coordinates as the routes are: its bar, and
/// the points of every tap by edge id, in the edge's own direction.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct BusLine {
    pub bar: Rect,
    pub taps: BTreeMap<String, Vec<Point>>,
}

/// Provisional: the layout state of the taps of the bus lines (`Snapshot::bus_taps`).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct BusTapLayout {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub routes: Vec<Route>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub resolved_ports: Vec<ResolvedPort>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub boundary_crossings: Vec<BoundaryCrossing>,
    /// The root of every bus network of the layout (one per network), kept so that the next layout of the same networks
    /// (a toggle, an edit) grows its trees from the same roots.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub roots: Vec<String>,
    /// The edges of the taps that carry several (`BusTap::edges`) while the snapshot is the layout's: the layout sees one edge
    /// per tap, so the lists wait here, by bus and the tap's first edge, until the view is given back (#883).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub tap_edges: BTreeMap<String, Vec<BusTapEdge>>,
}

impl BusTapLayout {
    pub fn is_empty(&self) -> bool {
        self.routes.is_empty()
            && self.resolved_ports.is_empty()
            && self.boundary_crossings.is_empty()
            && self.roots.is_empty()
            && self.tap_edges.is_empty()
    }
}

/// Provisional: an edge drawn as a reference to a hub (`Snapshot::hub_refs`): the edge, its kind, the node it is drawn at,
/// the hub, and whether it runs from the node to the hub (`outgoing`) or from the hub to the node.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct HubRef {
    pub edge: String,
    pub kind: String,
    pub node: String,
    pub hub: String,
    pub outgoing: bool,
}

/// Provisional (#773): the layer of a container a node stands in (`LayoutOptions::layer_hints`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum LayerHint {
    First,
    Last,
}

/// Where a node stands in its rank, chosen by the user (`LayoutOptions::order_hints`).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct OrderHint {
    /// The sibling it follows; none puts it first.
    pub after: Option<String>,
}
impl Default for LayoutOptions {
    fn default() -> Self {
        Self {
            config_id: None,
            appearance: AppearanceConfig::default(),
            edge_labels: BTreeMap::new(),
            bundle_labels: false,
            expect_writes: false,
            mark_back_edges: false,
            port_labels: BTreeMap::new(),
            edge_end_labels: BTreeMap::new(),
            candidates: vec![1, 2, 3, 4],
            routing_candidate: true,
            objectives: DEFAULT_OBJECTIVES.to_vec(),
            bundling: Bundling::None,
            hybrid_by: HybridCriterion::Compact,
            node_sizes: BTreeMap::new(),
            geometry_revisions: BTreeMap::new(),
            label_positions: BTreeMap::new(),
            node_rows: BTreeMap::new(),
            folded_compartments: BTreeMap::new(),
            node_text: BTreeMap::new(),
            node_orientation: BTreeMap::new(),
            node_names: BTreeMap::new(),
            orientation_back_edges: false,
            label_room: false,
            min_port_spacing: 0.,
            self_loop_clearance: 0.,
            row_port_order: RowPortOrder::Peer,
            trunks: Trunks::Off,
            placement_grid: 0.,
            port_placement: PortPlacement::Symmetric,
            flat_region: false,
            routing_clearance: 0.,
            strict_clearance: false,
            component_packing: false,
            border_order_by_peers: true,
            uncross_tracks: true,
            order_by_fixed_ports: false,
            align_ports: true,
            order_ports_by_approach: false,
            spread_ports: true,
            separate_tracks: false,
            side_nodes_by_peers: false,
            order_frame_ports: false,
            align_frame_ports: false,
            swimlanes: None,
            keep_ports_off_corners: true,
            pack_components: None,
            lens_scene: None,
            shared_border_ranks: true,
            align_stacked: true,
            isolated_grid: false,
            isolated_grid_from: None,
            hub_refs: None,
            shared_tracks: None,
            grouping_priority: Vec::new(),
            removed_membership_views: (),
            membership_hull: HullShape::Rectangle,
            hold_memberships: false,
            hub_ref_room: 0.,
            isolated_grid_areas: BTreeSet::new(),
            bus_roots: Vec::new(),
            bus_style: BusStyle::Bar,
            single_pass_reversed: true,
            straight_detours: true,
            region_ports: true,
            region_child_ports: false,
            channels_by_demand: true,
            nested_edges_by_detour: true,
            region_child_sides: BTreeMap::new(),
            settle_cooling: None,
            settle_preview: false,
            directions_first: false,
            force_directed: false,
            edge_routing: None,
            organic_iterations: None,
            organic_gap: None,
            sparse_repair_grid: false,
            incremental_patch: false,
            stable_order: false,
            fixed_blocks: false,
            separate_containers: false,
            inside_borders: false,
            given_order: Vec::new(),
            local_toggle: false,
            carry_toggle: false,
            local_toggle_strict: false,
            local_toggle_widen: false,
            local_toggle_auto: true,
            local_patch: false,
            continue_patch: false,
            continue_toggle: false,
            continue_local_patch: false,
            patch_with_ports: false,
            pins_in_single_pass: false,
            vpsc_overlap_removal: false,
            directed_repair: false,
            organic_forces: true,
            organic_repair: true,
            organic_warm_start: false,
            organic_fallback: OrganicFallback::None,
            layout_work_budget: None,
            organic_method: OrganicMethod::None,
            loop_space: true,
            node_edge_repulsion: false,
            sparse_stress: false,
            scalable_stress: false,
            size_aware_stress: false,
            octilinear_refine: false,
            octilinear_aspect: 0.,
            octilinear_compact: false,
            octilinear_links: false,
            layered_construction: true,
            abstract_routing: true,
            single_pass: true,
            single_pass_auto: true,
            order_seed: 0,
            visible_node_budget: 0,
            communities: 0,
            groups: BTreeMap::new(),
            level_of_detail: None,
            lift_edges: None,
            crossing_edges: None,
            bundle_from: None,
            lift_edges_from: None,
            hidden: Hidden::default(),
            community_hubs: CommunityHubs::default(),
            community_algorithm: CommunityAlgorithm::Louvain,
            community_resolution: None,
            community_links: None,
            renamed_initial_collapse: (),
            partial: BTreeMap::new(),
            collapsed_lanes: Vec::new(),
            global_layering: false,
            hierarchical_ordering: true,
            simplex_ranks: false,
            collapsed_sizes: BTreeMap::new(),
            aggregate_weights: BTreeMap::new(),
            max_extent: None,
            routed_candidates: false,
            container_sizing: BTreeMap::new(),
            archive_refinement: 0,
            track_spacing: 6.,
            node_spacing: None,
            layer_spacing: None,
            port_sides: false,
            route_search_window: false,
            single_pass_mixed: false,
            single_pass_polyline: true,
            required_clearance: default_required_clearance(),
            incremental_clearance_widening: false,
            routing_corridors: false,
            routing_track_separation: false,
            routing_engine: RoutingEngine::Legacy,
            extended_conflict_selection: false,
            free_placement: false,
            placement_search: 0,
            pins: BTreeMap::new(),
            focus_set: Vec::new(),
            import_order: Vec::new(),
            focus_places: BTreeMap::new(),
            focus_block: false,
            order_hints: BTreeMap::new(),
            layer_hints: BTreeMap::new(),
        }
    }
}
impl LayoutOptions {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// Provisional (#237): an explicit `communityResolution` of 1 is the default and is not stored, so that the snapshot
    /// is the same as without it (the overview treats it the same way).
    pub fn normalize_communities(&mut self) {
        if self.community_resolution == Some(1.) {
            self.community_resolution = None;
        }
    }

    /// Provisional (#727): the collapsed lanes that are groups of the first criterion's dimension, sorted and without repeats; a
    /// group of no dimension, or a first criterion that draws no lanes, leaves no state.
    pub fn normalize_lanes(&mut self, memberships: &Memberships) {
        // Provisional (#1115): under `swimlanes` the lanes are containers of the graph; the view drops what is none.
        if self.swimlanes_on() {
            self.collapsed_lanes.stable_sort();
            self.collapsed_lanes.dedup();
            return;
        }
        let dimension = self
            .grouping_priority
            .first()
            .filter(|c| c.render == GroupingRendering::Lanes && c.by != grouping::PARENT)
            .and_then(|c| memberships.dimension(&c.by));
        self.collapsed_lanes
            .retain(|l| dimension.is_some_and(|d| d.groups.iter().any(|g| g.id == *l)));
        self.collapsed_lanes.stable_sort();
        self.collapsed_lanes.dedup();
    }

    /// Provisional (#237): `communityResolution` must be a finite number > 0, whether communities are found or not.
    pub fn validate_communities(&self) -> Result<(), String> {
        match self.community_resolution {
            Some(x) if !(x.is_finite() && x > 0.) => {
                Err("communityResolution must be a number > 0".into())
            }
            _ => Ok(()),
        }
    }

    /// Provisional (#1115): whether the view makes lanes of containers (`swimlanes` names at least one container or kind).
    pub fn swimlanes_on(&self) -> bool {
        self.swimlanes
            .as_ref()
            .is_some_and(|s| !s.containers.is_empty() || !s.kinds.is_empty())
    }

    /// Drops container entries that follow their content, so that they are stored only when they differ from content.
    pub fn normalize_container_sizing(&mut self) {
        self.container_sizing
            .retain(|_, sizing| !sizing.is_content());
    }

    /// The refusals of ADR 0022 §5 that concern the options alone: a criterion listed twice, `values` on `parent`, more
    /// than two criteria as lanes, and `groups` together with a non-default `groupingPriority` (both would build the
    /// view's grouping tree). What needs the graph — an unknown dimension or value — is `grouping::validate`.
    pub fn validate_grouping(&self) -> Result<(), String> {
        let mut seen = BTreeSet::new();
        for c in &self.grouping_priority {
            if c.by.is_empty() || !seen.insert(c.by.as_str()) {
                return Err(format!("groupingPriority lists {:?} twice or empty", c.by));
            }
            if c.by == grouping::PARENT && !c.values.is_empty() {
                return Err("groupingPriority: values belong to a dimension, not to parent".into());
            }
            if c.by == grouping::PARENT && !c.consider.is_empty() {
                return Err(
                    "groupingPriority: consider belongs to a dimension, not to parent".into(),
                );
            }
        }
        let lanes = self
            .grouping_priority
            .iter()
            .filter(|c| c.render == GroupingRendering::Lanes)
            .count();
        if lanes > 2 {
            return Err(format!(
                "groupingPriority has {lanes} criteria as lanes; two at most (across and along the flow)"
            ));
        }
        if self.swimlanes_on() && !grouping::is_default(&self.grouping_priority) {
            return Err(
                "swimlanes and a groupingPriority other than parent cannot be used together".into(),
            );
        }
        if !self.groups.is_empty() && !grouping::is_default(&self.grouping_priority) {
            return Err(
                "groups and a groupingPriority other than parent cannot be used together".into(),
            );
        }
        Ok(())
    }

    /// Checks every authored container size (ADR 0010). Invalid values are rejected before any layout runs.
    pub fn validate_container_sizing(&self) -> Result<(), String> {
        for (id, sizing) in &self.container_sizing {
            sizing
                .validate()
                .map_err(|e| format!("container {id}: {e}"))?;
        }
        Ok(())
    }
    /// Named presets. The switch point between presets is set by measurements, not in advance.
    /// `best` currently equals `balanced`: no further strategy exists beyond the four orderings.
    pub fn preset(name: &str) -> Option<Self> {
        match name {
            "fast" => Some(Self {
                candidates: vec![1],
                ..Self::default()
            }),
            "balanced" | "best" => Some(Self::default()),
            _ => None,
        }
    }
}
/// The mode the layout uses for an area. `layout::compute` checks every area before placing it, so an area that cannot
/// take its constraints is refused there; this reads the mode of a graph that has been checked.
pub fn direction_for(graph: &Graph, parent: Option<&str>) -> Mode {
    graph
        .area_mode(parent)
        .unwrap_or(Mode::Orientation(Orientation::Lr))
}

/// Quality objectives in priority order. Earlier objectives dominate later ones.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum Objective {
    SiblingOverlaps,
    EdgeNodeHits,
    SharedRoutePairs,
    RoutedCrossings,
    ProjectedCrossings,
    /// Weighted tail: route length, movement and area, compared with a small tolerance.
    Cost,
    /// Sum of endpoint-center distances; a second-order criterion for compact paths.
    EndToEnd,
    /// Segments that run along or near a foreign node's border, within the node margin.
    NearNodeSegments,
    /// Direction changes over all drawn routes: each bend slows the eye along a line.
    Bends,
}

/// Default priority: node geometry, then no line through a node, no overlapping lines, no lines hugging
/// node borders, fewer crossings, shortest lines last.
pub const DEFAULT_OBJECTIVES: [Objective; 8] = [
    Objective::SiblingOverlaps,
    Objective::EdgeNodeHits,
    Objective::SharedRoutePairs,
    Objective::RoutedCrossings,
    Objective::NearNodeSegments,
    Objective::ProjectedCrossings,
    Objective::Bends,
    Objective::Cost,
];

/// How the edges of a drawing are drawn. Orthogonal routing is the default; straight segments are an option of their own,
/// usable with any arrangement.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "lowercase")]
pub enum EdgeRouting {
    #[default]
    Orthogonal,
    Straight,
}

/// Provisional (#1115): which containers are lanes (`LayoutOptions::swimlanes`).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", default)]
pub struct Swimlanes {
    /// The ids of the containers that are lanes.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<Vec<String>>"))]
    pub containers: Vec<String>,
    /// The kinds of the containers that are lanes.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<Vec<String>>"))]
    pub kinds: Vec<String>,
    /// By pool (`<root>` for the top level), the lanes in the order they stand across the flow.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    #[cfg_attr(
        feature = "ts",
        ts(optional, as = "Option<BTreeMap<String, Vec<String>>>")
    )]
    pub order: BTreeMap<String, Vec<String>>,
}

/// Provisional: which edges share a track in a channel (`LayoutOptions::shared_tracks`).
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum SharedTracks {
    /// The edges into the same node.
    Target,
}

/// Provisional (#722): the fallback of a fresh organic layout whose repair used its whole budget
/// (`LayoutOptions::organic_fallback`).
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum OrganicFallback {
    #[default]
    None,
    ScalableStress,
}

/// Provisional spike (ADR 0056): the placement method of fresh organic areas (`LayoutOptions::organic_method`).
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum OrganicMethod {
    #[default]
    None,
    Reserved,
    Constructive,
    /// Per organic area: `constructive` for a dense area (see `organic::auto_dense`), the default stress otherwise.
    Auto,
}

impl OrganicMethod {
    pub fn is_none(&self) -> bool {
        *self == OrganicMethod::None
    }
}

impl OrganicFallback {
    pub fn is_none(&self) -> bool {
        *self == OrganicFallback::None
    }
}

/// Provisional: how a bus kept as a node of shape `busLine` is drawn (`LayoutOptions::bus_style`).
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum BusStyle {
    #[default]
    Bar,
    Trunk,
    /// As `Trunk`, but never a bar: a bus with no member above it in its bus tree takes the member on the most buses (the
    /// earliest in the graph on a tie) as its head.
    Lines,
}

impl BusStyle {
    pub fn is_bar(&self) -> bool {
        *self == BusStyle::Bar
    }
}

/// Provisional (ADR 0038, round 3): the results of the containers of a `separateContainers` layout, by container id
/// (`Snapshot::separate_cache`). The pieces of routes and ports are named by what they are (the edge, or the bundle and the
/// child inside the container), so that they stay valid when the view's edges are numbered again.
#[derive(Clone, Debug, Default)]
pub struct SeparateCache {
    pub containers: BTreeMap<String, CachedContainer>,
}

/// One container of a `SeparateCache`.
#[derive(Clone, Debug, Default)]
pub struct CachedContainer {
    /// A hash of everything the container's layout was made from (its children, their results, its edges and ports).
    pub signature: u64,
    pub size: (f64, f64),
    pub boxes: BTreeMap<String, Rect>,
    pub routes: BTreeMap<String, Vec<Point>>,
    pub ports: BTreeMap<String, (PortSide, f64)>,
    pub notes: Vec<String>,
    /// A hash of what the layout is made of apart from the sizes of the children and the places of their ports (round 4): equal
    /// when only those changed, so that the container can be carried (pushed) instead of laid out again. 0: unknown.
    pub structure: u64,
    /// The ports of the children the layout used: id, node, side and place along the side (a fraction).
    pub child_ports: Vec<(String, String, PortSide, f64)>,
    /// The geometry issues of the container's own children (their boxes in its frame): the layout's geometry check is the union of
    /// these over the containers (round 4).
    pub geometry: Vec<GeometryIssue>,
}

/// Provisional (ADR 0038, round 3): how edges across containers are drawn (`LayoutOptions::crossing_edges`).
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum CrossingEdges {
    Lifted,
    Bundled,
    Individual,
    Auto,
}

/// Provisional: the pair size from which `crossingEdges: auto` bundles (`LayoutOptions::bundle_from` overrides it).
pub const DEFAULT_BUNDLE_FROM: usize = 4;

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum Bundling {
    #[default]
    None,
    /// Edges with the same source and the same target share one drawn route.
    Complete,
}

/// Where automatic ports sit along their node side. `Symmetric` spaces them evenly, in the order of their peers.
/// `Optimized` moves each port to its peer's position along the side (so the route can run straight) and keeps the
/// minimum port spacing; a side without room for that falls back to symmetric. `Angular` orders the ports of a side by
/// the direction of their peers (slope from the node centre), so the port order around a node follows the drawn
/// direction of its neighbours; with a drawing that realises a rotation system, that is the rotation.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum PortPlacement {
    #[default]
    Symmetric,
    Optimized,
    Angular,
}

/// Orthogonal routing engine. `Legacy` is the candidate-track search; `Channel` is the grid router with
/// negotiated congestion (see routing::channel).
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum RoutingEngine {
    #[default]
    Legacy,
    Channel,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum HybridCriterion {
    #[default]
    Compact,
    EndToEnd,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct NodeSize {
    pub width: f64,
    pub height: f64,
}

/// The outline a consumer reports for an element it has drawn, in layout units. It is the same description the engine uses
/// for a node's shape: a `rect` with its width and height, or a `circle` with its diameter. The consumer owns colours,
/// borders, icons and content; the engine reads only this geometry.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Contour {
    Rect { width: f64, height: f64 },
    Circle { diameter: f64 },
}

impl Contour {
    /// The box the outline needs: a circle's diameter on both axes.
    pub fn size(&self) -> NodeSize {
        match *self {
            Self::Rect { width, height } => NodeSize { width, height },
            Self::Circle { diameter } => NodeSize {
                width: diameter,
                height: diameter,
            },
        }
    }

    /// Whether every extent is finite and positive.
    pub fn is_valid(&self) -> bool {
        let size = self.size();
        [size.width, size.height]
            .iter()
            .all(|v| v.is_finite() && *v > 0.)
    }

    /// Whether the outline is the kind of outline a node of `shape` has: a circle for a circle, a rectangle for a
    /// rectangle or a square.
    pub fn fits(&self, shape: NodeShape) -> bool {
        matches!(
            (self, shape),
            (Self::Circle { .. }, NodeShape::Circle)
                | (
                    Self::Rect { .. },
                    NodeShape::Rect | NodeShape::Square | NodeShape::Triangle | NodeShape::Polygon
                )
        )
    }
}

/// A geometry observation for one element: the realized outline and the revision of the measurement. The revision rises with
/// every new measurement of that element, so that an old one is recognised when it arrives late.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct Measurement {
    pub contour: Contour,
    pub geometry_revision: u64,
}

/// What the user decided about a view, as one value: the part of a snapshot that an undo or a redo restores. It holds the
/// decisions (pins, sizes, shapes, collapsed containers, direction, strategy and routing requirements), never the geometry
/// the layout derived from them. The engine reads it from a snapshot and restores it in one recomputation (`intent`,
/// `restore`); a host keeps a stack of such values and treats them as opaque. Provisional.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct Intent {
    pub pins: BTreeMap<String, Point>,
    pub container_sizing: BTreeMap<String, ContainerSizing>,
    pub node_sizes: BTreeMap<String, NodeSize>,
    pub collapsed_ids: Vec<String>,
    /// The shape of every node that is not the default rectangle.
    pub shapes: BTreeMap<String, NodeShape>,
    #[cfg_attr(
        feature = "ts",
        ts(
            type = "\"lr\" | \"rl\" | \"tb\" | \"bt\" | \"auto\" | Array<\"lr\" | \"rl\" | \"tb\" | \"bt\">"
        )
    )]
    pub default_direction: DirectionConstraint,
    #[cfg_attr(
        feature = "ts",
        ts(
            type = "{ [key in string]: \"lr\" | \"rl\" | \"tb\" | \"bt\" | \"auto\" | Array<\"lr\" | \"rl\" | \"tb\" | \"bt\"> }"
        )
    )]
    pub container_directions: BTreeMap<String, DirectionConstraint>,
    #[cfg_attr(
        feature = "ts",
        ts(
            type = "\"none\" | \"tree\" | \"radial\" | \"organic\" | \"octilinear\" | \"auto\" | Array<\"none\" | \"tree\" | \"radial\" | \"organic\" | \"octilinear\">"
        )
    )]
    pub default_strategy: StrategyConstraint,
    #[cfg_attr(
        feature = "ts",
        ts(
            type = "{ [key in string]: \"none\" | \"tree\" | \"radial\" | \"organic\" | \"octilinear\" | \"auto\" | Array<\"none\" | \"tree\" | \"radial\" | \"organic\" | \"octilinear\"> }"
        )
    )]
    pub container_strategies: BTreeMap<String, StrategyConstraint>,
    #[cfg_attr(
        feature = "ts",
        ts(
            type = "\"straight\" | \"orthogonal\" | \"roundedOrthogonal\" | \"polyline\" | \"roundedPolyline\" | \"octilinear\" | \"curve\" | \"bus\" | \"auto\" | Array<\"straight\" | \"orthogonal\" | \"roundedOrthogonal\" | \"polyline\" | \"roundedPolyline\" | \"octilinear\" | \"curve\" | \"bus\">"
        )
    )]
    pub default_routing: Option<RoutingConstraint>,
    #[cfg_attr(
        feature = "ts",
        ts(
            type = "{ [key in string]: \"straight\" | \"orthogonal\" | \"roundedOrthogonal\" | \"polyline\" | \"roundedPolyline\" | \"octilinear\" | \"curve\" | \"bus\" | \"auto\" | Array<\"straight\" | \"orthogonal\" | \"roundedOrthogonal\" | \"polyline\" | \"roundedPolyline\" | \"octilinear\" | \"curve\" | \"bus\"> }"
        )
    )]
    pub container_routing: BTreeMap<String, RoutingConstraint>,
    /// The ports the graph declares and the edge ends bound to them, which includes those a user placed by hand.
    pub ports: Vec<Port>,
    pub edge_ports: Vec<EdgePorts>,
    /// Where the user put labels.
    pub label_positions: BTreeMap<String, Point>,
    /// The orders the user chose by a drag.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub order_hints: BTreeMap<String, OrderHint>,
    /// Provisional: the containers shown in part (`LayoutOptions::partial`, set by `reveal`), so that a step back undoes a
    /// reveal or a page of `+N more`. Omitted when empty.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    #[cfg_attr(
        feature = "ts",
        ts(optional, as = "Option<BTreeMap<String, Vec<String>>>")
    )]
    pub partial: BTreeMap<String, Vec<String>>,
    /// Provisional: what the view hides (`LayoutOptions::hidden`, set by `filter`), so that a step back undoes a filter.
    /// Omitted when nothing is hidden.
    #[serde(default, skip_serializing_if = "Hidden::is_empty")]
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<Hidden>"))]
    pub hidden: Hidden,
}

/// The authored size of one axis of a container (ADR 0010). Absent means content: the extent follows the children,
/// padding and header.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum AxisSize {
    /// At least this many layout units. The container grows with its children and never shrinks below it.
    Min(f64),
    /// Exactly this many layout units. Content that does not fit is a geometry conflict, never a silent resize.
    Fixed(f64),
}

impl AxisSize {
    fn value(self) -> f64 {
        match self {
            Self::Min(value) | Self::Fixed(value) => value,
        }
    }
}

/// The authored size of one container, per axis (ADR 0010). Each axis is content, a minimum or a fixed size.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct ContainerSizing {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<AxisSize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<AxisSize>,
}

impl ContainerSizing {
    /// Whether both axes follow their content. Such an entry is equal to having none, so it is not stored.
    pub fn is_content(&self) -> bool {
        self.width.is_none() && self.height.is_none()
    }

    /// Every value that is set must be a positive, finite number of layout units.
    pub fn validate(&self) -> Result<(), String> {
        for axis in [self.width, self.height].into_iter().flatten() {
            let value = axis.value();
            if !(value.is_finite() && value > 0.) {
                return Err(format!(
                    "a container size must be a positive finite number, got {value}"
                ));
            }
        }
        Ok(())
    }
}

/// The extent of a container for content of `content` units (ADR 0010), and whether a fixed axis is smaller than its
/// content. A fixed axis keeps its value in both cases, so the conflict is reported and the container does not change.
pub fn container_extent(sizing: Option<&ContainerSizing>, content: NodeSize) -> (NodeSize, bool) {
    let resolve = |axis: Option<AxisSize>, content: f64| match axis {
        None => (content, false),
        Some(AxisSize::Min(min)) => (content.max(min), false),
        Some(AxisSize::Fixed(fixed)) => (fixed, content > fixed + 1e-9),
    };
    let (width, width_conflict) = resolve(sizing.and_then(|s| s.width), content.width);
    let (height, height_conflict) = resolve(sizing.and_then(|s| s.height), content.height);
    (
        NodeSize { width, height },
        width_conflict || height_conflict,
    )
}

/// Provisional (#967): the orientation of a block. The mirror (left to right, before the rotation) is applied first, then the
/// rotation clockwise by `rotate` degrees.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NodeOrientation {
    /// 0, 90, 180 or 270 degrees clockwise.
    #[serde(default, skip_serializing_if = "is_zero_u16")]
    pub rotate: u16,
    #[serde(default, skip_serializing_if = "is_false")]
    pub mirror: bool,
}

fn is_zero_u16(value: &u16) -> bool {
    *value == 0
}

impl NodeOrientation {
    /// Whether the rotation is one of 0, 90, 180, 270.
    pub fn valid(&self) -> bool {
        self.rotate % 90 == 0 && self.rotate < 360
    }

    /// The side and offset (fraction along the side, from the top or the left) in the scene of a port at `side` and `offset`
    /// of the block's own frame: mirrored (x to 1 - x), then turned clockwise.
    pub fn turn(&self, side: PortSide, offset: f64) -> (PortSide, f64) {
        let (mut x, mut y) = match side {
            PortSide::Left => (0., offset),
            PortSide::Right => (1., offset),
            PortSide::Top => (offset, 0.),
            PortSide::Bottom => (offset, 1.),
        };
        if self.mirror {
            x = 1. - x;
        }
        for _ in 0..(self.rotate / 90) {
            (x, y) = (1. - y, x);
        }
        let mut turned = side;
        if self.mirror {
            turned = match turned {
                PortSide::Left => PortSide::Right,
                PortSide::Right => PortSide::Left,
                other => other,
            };
        }
        for _ in 0..(self.rotate / 90) {
            turned = match turned {
                PortSide::Top => PortSide::Right,
                PortSide::Right => PortSide::Bottom,
                PortSide::Bottom => PortSide::Left,
                PortSide::Left => PortSide::Top,
            };
        }
        match turned {
            PortSide::Left | PortSide::Right => (turned, y),
            PortSide::Top | PortSide::Bottom => (turned, x),
        }
    }

    /// Whether the box swaps width and height.
    pub fn swaps(&self) -> bool {
        self.rotate == 90 || self.rotate == 270
    }
}

/// Provisional (#1138): where a node's name (`LayoutOptions::node_names`) lies in relation to its box.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "lowercase")]
pub enum NamePlacement {
    /// Below the box in the scene.
    #[default]
    Below,
    /// Below the box in the block's own frame: on the side `nodeOrientation` turns the bottom to (mirror, then clockwise
    /// rotation); the same as `below` for a block that is not turned.
    Orientation,
}

impl NamePlacement {
    pub fn is_default(&self) -> bool {
        *self == NamePlacement::Below
    }
}

/// Provisional (#1138): the name of a block outside its box: the text (lines separated by `\n`), the size the host measured for
/// all of it, and where it lies. The engine reads no font.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NodeName {
    pub text: String,
    pub width: f64,
    pub height: f64,
    #[serde(default, skip_serializing_if = "NamePlacement::is_default")]
    pub placement: NamePlacement,
}

/// Provisional (#1138): the room between a box and its name, in layout units.
pub const NAME_GAP: f64 = 4.;

/// Provisional (#1138): the box of a node with an outside name and the rectangle of its name, in the frame of the node's
/// footprint (`NameLayout::frame`).
#[derive(Clone, Debug, PartialEq)]
pub struct NameFrame {
    pub node: Rect,
    pub label: Rect,
    pub side: PortSide,
}

/// Provisional (#1138): what turns a footprint (the rectangle the layout places for a node with an outside name: the box and its
/// name) into the box and the name. Pure of the options it reads (`nodeNames`, `nodeSizes`, `nodeOrientation`), so the layout,
/// the ports and the scene agree without a record of their own.
#[derive(Clone, Debug)]
pub struct NameLayout {
    names: BTreeMap<String, NodeName>,
    sizes: BTreeMap<String, NodeSize>,
    orientation: BTreeMap<String, NodeOrientation>,
}

/// The size of a leaf box without a name, as the layout takes it: the measured size, else the default, turned with a block
/// turned by 90 or 270.
const DEFAULT_LEAF: (f64, f64) = (180., 54.);

impl NameLayout {
    /// `None` when the options give no names.
    pub fn of(options: &LayoutOptions) -> Option<Self> {
        (!options.node_names.is_empty()).then(|| Self {
            names: options.node_names.clone(),
            sizes: options.node_sizes.clone(),
            orientation: options.node_orientation.clone(),
        })
    }

    pub fn has(&self, id: &str) -> bool {
        self.names.contains_key(id)
    }

    /// The side of the box the name of `id` lies on.
    pub fn side(&self, id: &str) -> Option<PortSide> {
        let name = self.names.get(id)?;
        Some(match name.placement {
            NamePlacement::Below => PortSide::Bottom,
            NamePlacement::Orientation => self
                .orientation
                .get(id)
                .map_or(PortSide::Bottom, |o| o.turn(PortSide::Bottom, 0.5).0),
        })
    }

    /// The box's own size (without the name) of a leaf the layout did not size otherwise.
    fn base(&self, id: &str) -> (f64, f64) {
        match self.sizes.get(id) {
            Some(size) => (size.width, size.height),
            None => {
                let (w, h) = DEFAULT_LEAF;
                if self.orientation.get(id).is_some_and(|o| o.swaps()) {
                    (h, w)
                } else {
                    (w, h)
                }
            }
        }
    }

    /// The size of the footprint of `id` for a box of `(width, height)`: the box and its name with `NAME_GAP` between.
    pub fn grow(&self, id: &str, (width, height): (f64, f64)) -> Option<(f64, f64)> {
        let name = self.names.get(id)?;
        Some(match self.side(id)? {
            PortSide::Top | PortSide::Bottom => {
                (width.max(name.width), height + NAME_GAP + name.height)
            }
            PortSide::Left | PortSide::Right => {
                (width + NAME_GAP + name.width, height.max(name.height))
            }
        })
    }

    /// The box and the name inside the footprint `footprint` of `id`: the box on the side away from the name (centred across
    /// it), the name against the footprint's edge on its side (centred along it).
    pub fn frame(&self, id: &str, footprint: &Rect) -> Option<NameFrame> {
        let name = self.names.get(id)?;
        let side = self.side(id)?;
        let (base_w, base_h) = self.base(id);
        let f = footprint;
        let rect = |x, y, width, height| Rect {
            x,
            y,
            width,
            height,
        };
        let (node, label) = match side {
            PortSide::Top | PortSide::Bottom => {
                let h = f.height - NAME_GAP - name.height;
                let w = if f.width > name.width + 1e-9 {
                    f.width
                } else {
                    base_w.min(f.width)
                };
                let below = side == PortSide::Bottom;
                (
                    rect(
                        f.x + (f.width - w) / 2.,
                        if below { f.y } else { f.y + f.height - h },
                        w,
                        h,
                    ),
                    rect(
                        f.x + (f.width - name.width) / 2.,
                        if below {
                            f.y + f.height - name.height
                        } else {
                            f.y
                        },
                        name.width,
                        name.height,
                    ),
                )
            }
            PortSide::Left | PortSide::Right => {
                let w = f.width - NAME_GAP - name.width;
                let h = if f.height > name.height + 1e-9 {
                    f.height
                } else {
                    base_h.min(f.height)
                };
                let right = side == PortSide::Right;
                (
                    rect(
                        if right { f.x } else { f.x + f.width - w },
                        f.y + (f.height - h) / 2.,
                        w,
                        h,
                    ),
                    rect(
                        if right {
                            f.x + f.width - name.width
                        } else {
                            f.x
                        },
                        f.y + (f.height - name.height) / 2.,
                        name.width,
                        name.height,
                    ),
                )
            }
        };
        Some(NameFrame { node, label, side })
    }
}

/// Provisional (#1151): the labels at the two ends of one edge (`LayoutOptions::edge_end_labels`).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(deny_unknown_fields)]
pub struct EdgeEndLabels {
    /// At the first point of the route (the edge's source).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub source: Option<LabelSpec>,
    /// At the last point of the route (the edge's target).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub target: Option<LabelSpec>,
}
/// Measured text rectangle. Hosts may supply exact font measurements.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct LabelSpec {
    /// The text; lines are separated by `\n`. The engine reads no font: `width` and `height` are the measured box of all lines.
    pub text: String,
    pub width: f64,
    pub height: f64,
    /// Provisional (#772): an edge label that asks for an anchor, the point of its route the label belongs to
    /// (`PlacedLabel::anchor`). Omitted when false, so a label without it serializes as before.
    #[serde(default, skip_serializing_if = "is_false")]
    pub anchor: bool,
}
/// The work of an edit that laid out and routed only part of the drawing (see `Snapshot::edit_report`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct EditReport {
    /// Routes that were carried over from the earlier drawing, and routes that were made again.
    pub routes_kept: usize,
    pub routes_rerouted: usize,
    /// Routes that run through a node after the edit, and before it.
    pub routes_through_nodes: usize,
    pub routes_through_nodes_before: usize,
    /// The local result had more routes through nodes than the drawing before, and the complete layout was taken instead.
    #[serde(default, skip_serializing_if = "is_false")]
    pub complete_fallback: bool,
    /// A step of a drag: the result is a preview and may still have routes through nodes; the step that ends the gesture
    /// decides (and falls back to the complete layout if it must).
    #[serde(default, skip_serializing_if = "is_false")]
    pub preview: bool,
    /// After a drag in an organic area: the damped steps run to let the other nodes settle (`settle`), the largest distance
    /// any node moved in the last step, and whether that was below the threshold. Absent otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settle: Option<Settle>,
}

/// The outcome of the settling steps after a drag (see `EditReport::settle`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct Settle {
    pub steps: usize,
    pub residual: f64,
    pub converged: bool,
    /// The calls of one settling so far (0 for the first): each takes a smaller step than the one before, so that the
    /// settling converges. Counted on from the report of the snapshot a call continues. Omitted when 0.
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub round: u32,
}

fn is_zero_u32(v: &u32) -> bool {
    *v == 0
}

/// What a streamed publication of a refinement job is: a preview (a step of an edit that is not final), the best layout found so
/// far, or the final result of the job.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "lowercase")]
pub enum PublicationKind {
    Preview,
    Best,
    Final,
}

/// The input a job read: the graph revision, the layout version it started from, and the canonical options.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct PublicationInput {
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub graph_revision: u64,
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub base_layout_version: u64,
    pub options_key: String,
}

/// The measured quality of a publication's snapshot (tiers of the shadow model; see `scene::quality`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct PublicationScore {
    pub quality_version: u32,
    pub hard_violations: Option<usize>,
    #[cfg_attr(feature = "ts", ts(type = "number | null"))]
    pub shadow_total: Option<i64>,
}

/// One entry of the bounded archive of measured candidates at a publication (metadata only; the snapshot is not kept).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct ArchiveSummary {
    pub index: usize,
    pub strategy: String,
    #[cfg_attr(feature = "ts", ts(type = "Array<number>"))]
    pub key: Vec<i64>,
    pub geometry_fingerprint: String,
}

/// The typed envelope of a streamed publication. A publication belongs to one job and one input: a host shows it only while the
/// job is the one it waits for and the input is still current, takes the newest, and drops the rest as stale. The archive (the
/// search state) is kept apart from the snapshot that is shown.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct PublicationEnvelope {
    pub job_id: String,
    /// Position in the job's publications, starting at 1.
    pub sequence: usize,
    pub kind: PublicationKind,
    pub strategy: String,
    #[cfg_attr(feature = "ts", ts(type = "Array<number>"))]
    pub key: Vec<i64>,
    pub candidates_evaluated: usize,
    pub input: PublicationInput,
    pub snapshot: Snapshot,
    pub publication_version: u32,
    pub score: PublicationScore,
    pub archive: Vec<ArchiveSummary>,
}

/// The extra width of the corridor between two neighbouring siblings (see `Snapshot::corridor_gaps`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct CorridorGap {
    pub before: String,
    pub after: String,
    pub extra: f64,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct PlacedLabel {
    pub id: String,
    /// `edge`, `port`, `bus`, (#1151) `end`: a label at one end of an edge (`LayoutOptions::edge_end_labels`; its id is `<edge id>#source` or `#target`), (#712, in an overview) `group` or `leaf`, or (#772) `node`: the text block of a node (`LayoutOptions::node_text`), inside the node's box, or (#1138) `name`: the name of a node outside its box (`LayoutOptions::node_names`).
    pub kind: String,
    pub text: String,
    pub bounds: Rect,
    /// Provisional (#772): for an edge label that asked for it (`LabelSpec::anchor`), the point of the route nearest to the
    /// label's box. Omitted otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub anchor: Option<Point>,
    /// Provisional (#1040), for the label of a bundle (`LayoutOptions::bundle_labels`): the ids of the edges it stands for (at
    /// least two, in the order of the graph); its `id` is the first of them. Omitted for every other label.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<Vec<String>>"))]
    pub edges: Vec<String>,
}

/// Renderer settings never change graph topology or explicit port contracts.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct AppearanceConfig {
    pub show_ports: bool,
    /// Provisional (#772): the scene lists every port the graph declares, also those no edge is bound to (their
    /// `ResolvedPort::edge_id` and `endpoint` are empty), at their side and offset, so that a block diagram shows its unused
    /// ports. Off by default (omitted): the scene lists the ports of the edges only.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub declared_ports: bool,
    /// Provisional: bridges (line hops) where two routes cross: the route drawn later passes over the other in a small
    /// half circle; drawn by every renderer from the scene's points. Off by default (omitted).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub bridges: bool,
    /// Provisional (#447, ADR 0032 addendum A1): which open ends the scene draws. `hidden` (the default, omitted) is the scene
    /// of any graph: edges with an end the graph does not know are not drawn.
    #[serde(default, skip_serializing_if = "OpenEnds::is_hidden")]
    pub open_ends: OpenEnds,
    /// Provisional (#968): a preview inside every collapsed container of the scene (`Scene::previews`): the container's contents as
    /// `peek` lays them out, fitted into its box. The number is how many direct children a preview shows (1 to 500, as `peek`'s
    /// `limit`). A drawing option only; omitted (off) by default, so every scene without it is unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub container_preview: Option<usize>,
}

/// Provisional (#447): the levels of `appearance.openEnds`. A drawing option only: the layout of the nodes that are loaded is never
/// read from it. At a level other than `hidden` an import keeps the edges to an id the graph lacks beside the graph
/// (`Snapshot::open_edges`), not in it.
#[derive(Clone, Copy, Debug, Default, Serialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum OpenEnds {
    /// Exactly the scene without the option.
    #[default]
    Hidden,
    /// Edges to an id the graph does not have, and edges without a target, as a short segment from a port of the known end
    /// (`Scene::open_ends`), with a count and the missing ids.
    Unresolved,
    /// Additionally the ends that exist in the store but are not loaded (the stubs of a scope session) as greyed nodes at their
    /// place in the hierarchy, listed in `Scene::stubs`, with their edges drawn as ordinary edges.
    All,
}

impl<'de> Deserialize<'de> for OpenEnds {
    /// The levels by name; the boolean of the first form (`true`, `false`, `null`) and any other value say what is expected.
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match serde_json::Value::deserialize(d)?.as_str() {
            Some("hidden") => Ok(Self::Hidden),
            Some("unresolved") => Ok(Self::Unresolved),
            Some("all") => Ok(Self::All),
            _ => Err(serde::de::Error::custom(
                "openEnds is a level: \"hidden\", \"unresolved\" or \"all\" (the boolean form of an earlier version is refused)",
            )),
        }
    }
}

impl OpenEnds {
    pub fn is_hidden(&self) -> bool {
        *self == OpenEnds::Hidden
    }
}
impl Default for AppearanceConfig {
    fn default() -> Self {
        Self {
            show_ports: true,
            declared_ports: false,
            bridges: false,
            open_ends: OpenEnds::Hidden,
            container_preview: None,
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConfigSet {
    pub schema_version: u32,
    pub id: String,
    pub layout: LayoutConfig,
    pub routing: RoutingConfig,
    /// Display preference. Absent means the config set leaves the current display unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub appearance: Option<AppearanceConfig>,
    /// Provisional (ADR 0018): how the cluster overview shows the data's clusters. Absent: no rules.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overview: Option<OverviewConfig>,
}

/// Provisional (ADR 0018, addendum): how a container of the cluster overview is shown.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum Representation {
    /// One node; its edges aggregated.
    Collapsed,
    /// Its children as discs, by force layout.
    Organic,
    /// Its children as boxes, by the box pipeline (layered, tree, radial).
    Structured,
}

/// Provisional (ADR 0018, addendum): the rules of the data for the cluster overview, the second step of the order
/// user, rules, zoom.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OverviewConfig {
    /// The representation by node kind.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    #[cfg_attr(
        feature = "ts",
        ts(optional, as = "Option<BTreeMap<String, Representation>>")
    )]
    pub rules: BTreeMap<String, Representation>,
    /// Whether the zoom decides what neither the user nor a rule decided. Absent: yes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub auto: Option<bool>,
    /// What is collapsed at first, after the user's decisions and the rules, before the zoom (the same value as
    /// `LayoutOptions::level_of_detail`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub level_of_detail: Option<LevelOfDetail>,
}

/// Provisional (ADR 0018, addendum; ADR 0015): the user's decisions in the cluster overview as one value, by node id.
/// The first step of the order user, rules, zoom; it always holds.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OverviewIntent {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    #[cfg_attr(
        feature = "ts",
        ts(optional, as = "Option<BTreeMap<String, Representation>>")
    )]
    pub decisions: BTreeMap<String, Representation>,
}
/// Provisional (#731): a line of the overview that stands for more than one edge: `edge` is its index (entry `k` of `edges`),
/// `edgeIds` the ids of the edges it stands for (in the graph's order) and `kinds` their kinds, each once, in order of first
/// use; `count` is `edgeIds.len()`, the number of edges (`edgeWeight` of the line adds up what those edges stand for, so it differs when an edge itself has a weight).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OverviewMergedEdge {
    pub edge: u32,
    pub edge_ids: Vec<String>,
    pub kinds: Vec<String>,
    /// Provisional (#882): how many of the edges there are of each kind, sorted by kind; the counts add up to `count`.
    pub kind_counts: BTreeMap<String, u32>,
    pub count: u32,
}

/// The edges of the graph (indices into its resolved edges) that each line of an overview stands for: the first of each line,
/// and for a line that merged edges all of them. Made by the stages that merge lines, read once at the end.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OverviewEdgeOrigins {
    pub first: Vec<u32>,
    pub more: BTreeMap<u32, Vec<u32>>,
}

impl OverviewEdgeOrigins {
    /// The edges the line `k` stands for.
    pub fn members(&self, k: usize) -> Vec<u32> {
        self.more
            .get(&(k as u32))
            .cloned()
            .unwrap_or_else(|| vec![self.first[k]])
    }
}

/// Provisional (ADR 0018): the answer of the `overview` operation, `{ok, overview}`. Arrays are indexed by node: the
/// graph's nodes in input order, then the clusters the overview added (communities, satellite groups).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Overview {
    /// 1.
    pub schema_version: u32,
    /// The values of the order user, rules, zoom, as the engine checked them.
    pub representation: OverviewRepresentation,
    pub ids: Vec<String>,
    /// Each node's label from the data; an added cluster is named after its most connected member (`≈ <name>` for a
    /// community, `<name> +<n>` for a hub with its satellites).
    pub labels: Vec<String>,
    /// The parent's index, or -1 at the top level.
    #[cfg_attr(feature = "ts", ts(type = "number[]"))]
    pub parent: Vec<i64>,
    pub x: Vec<f64>,
    pub y: Vec<f64>,
    /// Disc radii: leaves share the leaf radius, a container holds its children.
    pub r: Vec<f64>,
    /// The radius of the disc around everything, centred on the origin.
    pub root_radius: f64,
    /// Node kinds in order of first use (`community` for added clusters), and each node's kind as an index into them.
    pub kinds: Vec<String>,
    #[cfg_attr(feature = "ts", ts(type = "number[]"))]
    pub kind: Vec<u32>,
    /// Resolved edges as index pairs, source first, in input order (flat).
    #[cfg_attr(feature = "ts", ts(type = "number[]"))]
    pub edges: Vec<u32>,
    /// Per container, the links between its children: child, child, number of edges (flat triples).
    pub links: Vec<f64>,
    /// Provisional: every node of shape `busLine` as a line instead of a disc (a viewer draws the line and its taps, not
    /// the node's disc). Omitted when there is none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<Vec<OverviewBusLine>>"))]
    pub bus_lines: Vec<OverviewBusLine>,
    pub stats: OverviewStats,
    /// Provisional (#532, ADR 0034 section 14), for a request with `leafShape: "box"`: the width of each node's box, indexed as
    /// `ids`; 0 for a container (a disc). A leaf's `r` is the half diagonal of its box.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub box_width: Option<Vec<f64>>,
    /// Provisional (#532): the height of each node's box, as `boxWidth`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub box_height: Option<Vec<f64>>,
    /// Provisional (#532, ADR 0034 section 14, second step), for a request with `leafShape: "ports"` when a shown leaf has a
    /// declared port: the ports on the boxes and the port each edge attaches to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub ports: Option<OverviewPorts>,
    /// Provisional (#830), for a request with `nodeRows`: the rows of the shown leaves, in their boxes (a disc: in the rectangle
    /// inscribed in it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub rows: Option<OverviewRows>,
    /// Provisional, for a request with `edgeData`: the edge kinds in order of first use.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub edge_kinds: Option<Vec<String>>,
    /// Provisional, for a request with `edgeData`: each edge's kind as an index into `edgeKinds`; entry `k` belongs to
    /// the edge `edges[2k]` to `edges[2k + 1]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional, type = "number[]"))]
    pub edge_kind: Option<Vec<u32>>,
    /// Provisional, for a request with `edgeData`: how many edges each edge stands for (`Edge::weight`), indexed as
    /// `edgeKind`. Omitted when every edge counts 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional, type = "number[]"))]
    pub edge_weight: Option<Vec<u32>>,
    /// Provisional (#241), for a request with `edgeIds`: each edge's id, indexed as `edges` (entry `k` belongs to the edge
    /// `edges[2k]` to `edges[2k + 1]`), so that a host without the graph can name an edge the engine's other answers
    /// (`overviewTrace`) give by id. In a columnar answer it stays in the JSON beside `ids`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub edge_ids: Option<Vec<String>>,
    /// Provisional (#731), for an answer whose lines stand for several edges (`leafShape: "box"`, a `nodeBudget` cut): the
    /// lines that do, each with the ids and kinds of the edges it stands for. Omitted when no line merges edges, so an answer
    /// without parallel edges is as before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub merged_edges: Option<Vec<OverviewMergedEdge>>,
    /// Which of the graph's edges each line stands for while the answer is made (not serialized).
    #[serde(skip)]
    #[cfg_attr(feature = "ts", ts(skip))]
    pub edge_origins: Option<OverviewEdgeOrigins>,
    /// Provisional (#236), for a request with `containerStats`: how well each container holds its edges, and the
    /// modularity at each depth.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub container_stats: Option<OverviewContainerStats>,
    /// Provisional, for a request with `start.nodes`: what became of the earlier places.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub continuation: Option<OverviewContinuation>,
    /// Provisional (#211), for a request with `workBudget`: the work the overview used and what the budget left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub work: Option<OverviewWork>,
    /// Provisional (#235), for a request with `start.fill` or `start.fillTop`: what became of those containers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub fill: Option<OverviewFill>,
    /// Provisional (#239), for a request with `start.carry`: how far the graph's nodes moved from their entries.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub movement: Option<OverviewMovement>,
    /// Provisional (ADR 0034), for a request with `focus`: whether the focus node stands where it stood (the anchor held).
    /// It does not when its new group or container had nothing carried to hold it: it is placed fresh, and
    /// `focus_displacement` says how far it moved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub focus_held: Option<bool>,
    /// Provisional (ADR 0034): how far the focus node moved from its earlier place, when it was not held.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub focus_displacement: Option<f64>,
    /// Provisional (#355), for a request with `shownBy`: per node (indexed as `ids`) the index of the overview node that
    /// shows it under the representation of the request: the outermost ancestor decided `collapsed` (by `intent.decisions`
    /// of its id, else by the rule of its kind), else the node itself (a cluster or group shows its members when it is
    /// collapsed). Applied, in the order of the viewer: `intent.decisions`, then the rules by kind (`collapsed` and `organic` decide, `structured` does not), then the config set's `levelOfDetail` (`depth` and `kinds`). Not applied: the zoom (`auto`) and the budgets `nodes` and `edges` (layered view only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional, type = "number[]"))]
    pub shown_by: Option<Vec<u32>>,
    /// Provisional (ADR 0034, #376), only when `groups` lists a node in several groups: the references. Entry `k` says
    /// that the overview node `reference[k]` (kind `reference`, in the group it is a reference in, labelled like the
    /// node) refers to the node `of[k]`, whose primary place it is the other place of. Both index `ids`. A reference
    /// has no edges; a host maps a click on it to `of[k]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub references: Option<OverviewReferences>,
    /// Provisional (#355), for a request with `ignoredSamples`: how many ids each list of ignored ids had before it was
    /// cut to its samples.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub ignored_counts: Option<OverviewIgnoredCounts>,
    /// Provisional (#296, ADR 0034 section 17), for a request with `options.colorBy`: each node's group in a second partition
    /// (labels only; the places come from the clustering, and the viewer chooses colours).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub colors: Option<OverviewColors>,
    /// Provisional (#296, ADR 0034 section 17), for a request with `options.colorBy`, or with `options.purity: true` and a `naming`
    /// rule that is a partition (`parent`, `property:<key>`): how pure each cluster is in that partition.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub purity: Option<OverviewPurity>,
    /// Provisional (#490), for a request with `nodeBudget`: what the budget left out. The arrays above hold only what is shown;
    /// a collapsed container is one disc, and `expand` (by its id) opens it in a later request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub cut: Option<OverviewCut>,
    /// Provisional (#490), in a session's answer to a request with `nodeBudget`, `expand` or `refines`: the layout version of
    /// the session after this answer. A later request that names it in `refines` is applied only if no other overview was
    /// accepted since (else it is refused as stale).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub version: Option<OverviewVersion>,
    /// Provisional (#555), when the request names no `nodeBudget` and the answer holds at least `OVERVIEW_HINT_NODES` nodes: a hint
    /// that a budget would give a first picture much sooner (the time of an overview grows with its node count). The answer itself is
    /// the same as without the hint; no default changes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub hint: Option<OverviewHint>,
    /// Provisional (#714), for a request with `options.edgeLabels`: a box per labelled edge that is drawn (edge id, text, absolute
    /// bounds; kind `edge`), in the order of the edges; then (#712, `labels`) one per group and leaf (node id, kinds `group` and
    /// `leaf`), by priority. Omitted without either option.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub placed_labels: Option<Vec<PlacedLabel>>,
    /// Provisional (#714): the ids of the labelled edges that are drawn and found no free place, ascending. Omitted when none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub labels_omitted: Option<Vec<String>>,
    /// Provisional (#712), for a request with `labels: {place: true, drop: true}`: the nodes whose label found no room, lowest
    /// priority first. Omitted when none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub labels_dropped: Option<Vec<OverviewLabelDropped>>,
    /// Provisional (ADR 0050, step 1, #657), when the request's lens has a `subgraph`: what its evaluation selected. The overview
    /// holds the members and the edges among them only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub subgraph: Option<OverviewSubgraph>,
    /// Provisional (#1042, ADR 0034 section 15), for a request with `options.edgeRoutes: "detour"`: a route for each drawn edge
    /// (and each reference), as polylines that keep clear of the discs and boxes of other nodes. Omitted without the option.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub routes: Option<OverviewRoutes>,
}

/// Provisional (#1042): the routes of an overview (`Overview::routes`).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OverviewRoutes {
    /// The routing used: `detour` (the shortest path of straight pieces that keeps `margin` clear of every disc and box that is
    /// not an end of the edge, nor holds one; a self-loop is a small loop inside its own disc).
    pub routing: String,
    /// The clearance kept from the discs, in the units of `x` and `y`.
    pub margin: f64,
    /// One route per entry of `edges`, in its order, each running from its source's centre to its target's centre (logical direction).
    pub edges: RouteSet,
    /// One route per entry of `references`, from the reference's centre to the centre of the node it refers to. Present with `references`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub references: Option<RouteSet>,
    /// How many routes still touch a disc or box that is not theirs: an end that lies inside another disc (overlapping siblings)
    /// cannot be avoided, nor can a detour that did not settle. Counts edge and reference routes; 0 when every route is clear.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub blocked: u32,
}

/// Provisional (#1042): polylines as columns. Route `k` is the points `starts[k]` to `starts[k + 1]` (exclusive) of `points`,
/// which holds `x, y` pairs (so `starts` has one more entry than there are routes, and counts points).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RouteSet {
    #[cfg_attr(feature = "ts", ts(type = "number[]"))]
    pub starts: Vec<u32>,
    pub points: Vec<f64>,
}

/// Provisional (ADR 0050, step 1, #657): the report of a lens's `subgraph` (`Overview::subgraph`).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OverviewSubgraph {
    /// The hash of the expression in its canonical form: what the continuation token of a paged evaluation names.
    pub q: String,
    /// The members of the subgraph, and the edges among them, as the overview holds them (before any grouping).
    pub members: u32,
    pub edges: u32,
    /// The `limit` of the rule, when it has one, apart from anything unloaded: a rule that cut leaves the members exact for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub bound: Option<OverviewSubgraphBound>,
}

/// Provisional (ADR 0050 section 5): `{limit, reached, left}` of a rule's `limit`.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OverviewSubgraphBound {
    pub limit: u32,
    /// Whether the expansion took `limit` members.
    pub reached: bool,
    /// The candidates of the level that the limit cut, which are not members.
    pub left: u32,
}

/// Overviews with at least this many nodes (and no `nodeBudget`) carry an `OverviewHint` (#555, provisional).
pub const OVERVIEW_HINT_NODES: usize = 20_000;
/// The `nodeBudget` an `OverviewHint` suggests for a first picture (#555, provisional; the first step of the progressive pictures).
pub const OVERVIEW_HINT_BUDGET: u32 = 2_000;

/// Provisional (#555): what an overview without a node budget tells its host (`Overview::hint`).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OverviewHint {
    /// The nodes this answer holds (the length of `ids`): the size the whole layout was computed for.
    pub nodes: u32,
    /// A `nodeBudget` for a first picture of this graph; the pictures after it continue by `expand` or `refines` (`overviewProgressively`).
    pub suggested_node_budget: u32,
}

/// Provisional (#490): the layout version of a session's overview: `epoch` names the session's life (a new session, a new graph or a
/// restore starts another, so a version of an earlier one is never taken for this one) and `n` counts its accepted overviews. Both are
/// deterministic (a counter of sessions, never a clock or a random value).
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OverviewVersion {
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub epoch: u64,
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub n: u64,
}

/// Provisional (#490): what the node budget of an overview request left out (`Overview::cut`).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OverviewCut {
    /// The budget of the request: at most this many nodes are shown, unless `expand` asked for more.
    pub budget: u32,
    /// The nodes the whole hierarchy has (the graph's, its groups and the clusters the overview added).
    pub total: u32,
    /// The nodes the answer holds (the length of `ids`).
    pub shown: u32,
    /// The containers shown as one disc, as indices into `ids`, with how many nodes lie below each (`hidden`, same order).
    /// Open one by naming its id in `expand`.
    #[cfg_attr(feature = "ts", ts(type = "number[]"))]
    pub collapsed: Vec<u32>,
    #[cfg_attr(feature = "ts", ts(type = "number[]"))]
    pub hidden: Vec<u32>,
    /// Edges left out because both ends lie inside the same collapsed container. Edges with one end inside are drawn to the
    /// collapsed container (several of them as one edge with its weight in `edgeWeight`, with `edgeData`).
    pub edges_inside: u32,
    /// The index in `ids` of the container that holds the roots the budget left out (id `cut:rest`), when there were more
    /// roots than the budget. Open it with `expand: ["cut:rest"]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional, type = "number"))]
    pub rest: Option<u32>,
    /// Bus lines the cut answer does not draw (they are left out of a cut answer). Omitted when 0.
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    #[cfg_attr(feature = "ts", ts(optional, type = "number"))]
    pub bus_lines_left_out: u32,
    /// Ids in `expand` that name no container of the hierarchy (a leaf, or a node a later clustering does not have).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<Vec<String>>"))]
    pub expand_ignored: Vec<String>,
}

/// Provisional (#296, ADR 0034 section 17): the values of a second partition (`Overview::colors`).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OverviewColors {
    /// The request's `colorBy` (`kind`, `depth:<k>` or `dimension:<id>`). An empty kind is no value; a node that several groups of
    /// a dimension list takes the first declared group.
    pub source: String,
    /// The values in byte order of their text: the table `color` indexes. In a `nodeBudget` answer only the values the shown nodes
    /// use (compare with the uncut answer by text, not by index).
    pub values: Vec<String>,
    /// Per node (indexed as `ids`), the index into `values`, or -1 for none. A cluster has the most common value of its members.
    #[cfg_attr(feature = "ts", ts(type = "number[]"))]
    pub color: Vec<i64>,
}

/// Provisional (#296, ADR 0034 section 17): the share of the most common value among each cluster's members (`Overview::purity`).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OverviewPurity {
    /// `colorBy`'s text, else `naming:` and the naming rule (`naming:parent`, `naming:property:<key>`).
    pub source: String,
    /// Per node (indexed as `ids`): for a cluster the share in [0, 1] (rounded to hundredths, members without a value count in the
    /// total only), -1 for every other node.
    pub share: Vec<f64>,
}

/// Provisional (#532, ADR 0034 section 14, second step): the declared ports of the shown leaves of an overview drawn with
/// `leafShape: "ports"`, and the port each edge attaches to. Ports are listed in the order of the graph's `ports`; a
/// port sits on its box (a row port at the middle of its row on the left or right side, another by `offset` along its side).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OverviewPorts {
    /// The port ids.
    pub ids: Vec<String>,
    /// The index in the overview's `ids` of the node each port is on.
    #[cfg_attr(feature = "ts", ts(type = "number[]"))]
    pub node: Vec<u32>,
    /// The side of the box each port is on.
    pub side: Vec<PortSide>,
    /// The absolute place of each port.
    pub x: Vec<f64>,
    pub y: Vec<f64>,
    /// Per edge (indexed as `Overview::edges`): the index in `ids` of the port the source end attaches to, -1 for none (no declared
    /// port, or an edge with an end lifted to a cluster).
    #[cfg_attr(feature = "ts", ts(type = "number[]"))]
    pub edge_source: Vec<i32>,
    /// As `edgeSource`, for the target end.
    #[cfg_attr(feature = "ts", ts(type = "number[]"))]
    pub edge_target: Vec<i32>,
}

/// Provisional (#830): the rows of the shown leaves of an overview whose request has `nodeRows`, as columns: leaf by leaf in the
/// order of `ids`, each leaf's rows in the order given. A leaf is as large as its rows need (ADR 0011: the box, or the disc that
/// circumscribes that box), so no row lies outside it.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OverviewRows {
    /// The index in the overview's `ids` of the leaf each row is in.
    #[cfg_attr(feature = "ts", ts(type = "number[]"))]
    pub node: Vec<u32>,
    /// The row ids and their texts (`Row::label`).
    pub ids: Vec<String>,
    pub label: Vec<String>,
    /// The absolute place and size of each row.
    pub x: Vec<f64>,
    pub y: Vec<f64>,
    pub width: Vec<f64>,
    pub height: Vec<f64>,
}

/// Provisional (ADR 0034, #376): the references of a multiple membership (`Overview::references`), as columns.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OverviewReferences {
    /// The index in `ids` of each reference.
    #[cfg_attr(feature = "ts", ts(type = "number[]"))]
    pub reference: Vec<u32>,
    /// The index in `ids` of the node each reference refers to (its primary place).
    #[cfg_attr(feature = "ts", ts(type = "number[]"))]
    pub of: Vec<u32>,
}

/// Provisional (#355): the totals behind the samples of `ignoredSamples`, per reason. A reason without a list in the
/// answer counts 0.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OverviewIgnoredCounts {
    /// Entries of `start.nodes` that name no node (`continuation.ignored`).
    pub start: u32,
    /// Ids in `start.fill` that name no container (`fill.ignored`).
    pub fill: u32,
    /// Ids in `radii` of clusters the hierarchy does not have (`work.radiiIgnored`).
    pub radii: u32,
}

/// Provisional (#239): how far the nodes of the graph moved from their entries in `start.nodes`, for a host that
/// chooses between animating a change and drawing it anew. Measured are the graph's own nodes that have an entry and
/// are in the overview (not the groups of `groups`, whose ids change with the partition, nor added clusters), between
/// the entry's centre and the answered centre, in the frame both share.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OverviewMovement {
    /// How many nodes were measured.
    pub nodes: u32,
    /// The median and the largest distance (0 without nodes), rounded to hundredths.
    pub median: f64,
    pub max: f64,
    /// `median` and `max` divided by the answer's `rootRadius`, rounded to ten-thousandths.
    pub median_share: f64,
    pub max_share: f64,
}

/// Provisional (#236, ADR 0018 addendum of 2026-11-28): per container (parallel arrays, the root first, then every node
/// with children in index order) how well it holds its edges, and the modularity of the partition at each depth.
///
/// Edges are the resolved edges of the overview (`edges`; unresolved ones are left out), undirected, each counting its
/// weight (`Edge::weight`, 1 when left out); parallel edges count each. A container's block is the container node and
/// everything below it. The partition at depth `d` has the blocks of the nodes at depth `d` (0: top level) and every
/// node above as a block of its own. With `m = weight`, `in(B)` the weight of the edges with both ends in `B` (a
/// self-loop once) and `deg(B)` the weight of the edge ends in `B` (a self-loop twice):
/// `inner = in(B)`, `touching = deg(B) - in(B)`, `share = inner / touching` (0 when `touching` is 0),
/// `modularity = in(B)/m - (deg(B)/(2m))^2`; `depthModularity[d]` sums the terms of all blocks at depth `d` (leaves
/// and the nodes above included, so the containers' terms alone need not add up to it). An edge between a container
/// and a node below it lies inside the container's block. With `m = 0` every share and modularity is 0.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OverviewContainerStats {
    /// The sum of the weights of all resolved edges (`m`).
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub weight: u64,
    /// The containers as node indices, -1 for the root (as `parent`).
    #[cfg_attr(feature = "ts", ts(type = "number[]"))]
    pub container: Vec<i64>,
    /// Each container's depth: -1 for the root, 0 for a top-level node; the index into `depthModularity`.
    #[cfg_attr(feature = "ts", ts(type = "number[]"))]
    pub depth: Vec<i64>,
    /// The weight of the edges with both ends in the container.
    #[cfg_attr(feature = "ts", ts(type = "number[]"))]
    pub inner: Vec<f64>,
    /// The weight of the edges with at least one end in the container.
    #[cfg_attr(feature = "ts", ts(type = "number[]"))]
    pub touching: Vec<f64>,
    /// `inner / touching`, 0 when no edge touches the container.
    #[cfg_attr(feature = "ts", ts(type = "number[]"))]
    pub share: Vec<f64>,
    /// The container's term of the modularity at its depth (0 for the root).
    #[cfg_attr(feature = "ts", ts(type = "number[]"))]
    pub modularity: Vec<f64>,
    /// The modularity of the partition at each depth, from 0 to the deepest container's.
    #[cfg_attr(feature = "ts", ts(type = "number[]"))]
    pub depth_modularity: Vec<f64>,
}

/// Provisional (#211, ADR 0018 addendum of 2026-11-27): the work of an overview with a work budget (`workBudget`).
/// Units are deterministic counts of the iterative phases (clustering, arranging the containers), the same on every
/// target and for any number of threads. Containers are node indices, -1 for the top level (as `parent`).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OverviewWork {
    /// The budget of the request.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub budget: u64,
    /// The units of the work the answer holds; never more than `budget`. When `limited`, the rest went into the piece
    /// that did not fit, which was discarded.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub used: u64,
    /// The share of `used` that went into clustering (communities).
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub clustering: u64,
    /// Whether the budget left anything out (the lists below say what).
    pub limited: bool,
    /// Containers that were not divided into communities although they would have been.
    #[cfg_attr(feature = "ts", ts(type = "number[]"))]
    pub unclustered: Vec<i64>,
    /// Containers whose children were packed in rows instead of arranged (an unchanged container of a continuation keeps
    /// its arrangement either way and is not listed).
    #[cfg_attr(feature = "ts", ts(type = "number[]"))]
    pub packed: Vec<i64>,
    /// A `start` by node index that did not fit the hierarchy left by `unclustered` (it was made for the complete
    /// clustering): the overview was laid out without it. Omitted when false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<bool>"))]
    pub start_ignored: bool,
    /// Ids in `radii` of added clusters the hierarchy left by `unclustered` does not have, left out. Omitted when empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<Vec<String>>"))]
    pub radii_ignored: Vec<String>,
}

/// Provisional (#211): what an overview does when its work budget runs out (`overBudget`).
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum OverBudget {
    /// Answer what is ready, the rest packed or kept, with `work.limited`.
    #[default]
    Answer,
    /// Refuse the request (`Overview work budget exhausted: …`); a session keeps its state.
    Refuse,
}

/// Provisional: what became of the places given by node id (`OverviewStart::nodes`).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OverviewContinuation {
    /// Nodes of the graph that continued from their entry. Clusters the overview added are not counted.
    pub continued: u32,
    /// Nodes of the graph placed anew: without an entry, in a container without one, or in another container than the
    /// one the entry lay in.
    pub anew: u32,
    /// Ids of entries that name no node of the overview (removed nodes), in id order. Ids of clusters the overview
    /// added (`community:…`) that are gone are not listed.
    pub ignored: Vec<String>,
    /// Provisional (#239), for a request with `start.carry`: how many of `anew` started from an earlier place all the
    /// same (their entry, or for a group without one the centre of what it holds). Omitted without `carry`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub carried: Option<u32>,
}

/// Provisional: a bus of the overview drawn as a line (`Overview::bus_lines`): the bus node's index, the line from
/// (`x1`, `y1`) to (`x2`, `y2`), horizontal or vertical (whichever its members spread more along), and per member (`taps`,
/// node indices) the point of the line its tap meets (`feet`, x and y alternating): straight across from the member, or
/// the line's end for a member beyond it.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OverviewBusLine {
    pub node: u32,
    pub x1: f64,
    pub y1: f64,
    pub x2: f64,
    pub y2: f64,
    pub taps: Vec<u32>,
    pub feet: Vec<f64>,
}

/// Provisional: a change of the source graph of a view (`patch`): nodes and edges to add, nodes (each with what it holds
/// and its edges) and edges to remove, and (#292) nodes and edges to change in place. The order is: changes
/// (`changeNodes`, `changeEdges`), removals, additions.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct GraphPatch {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<Vec<Node>>"))]
    pub nodes: Vec<Node>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<Vec<Edge>>"))]
    pub edges: Vec<Edge>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<Vec<String>>"))]
    pub remove_nodes: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<Vec<String>>"))]
    pub remove_edges: Vec<String>,
    /// Provisional (#292): nodes changed in place, by id: only the fields given change, the node keeps its id, its place in
    /// the node list, its subtree, its edges, its ports and the view state that names it (pins, collapsed containers).
    /// Applied before the removals and the additions, in the order of the list. Omitted when empty.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<Vec<NodeChange>>"))]
    pub change_nodes: Vec<NodeChange>,
    /// Provisional (#292): edges changed in place, by id: only the fields given change; an edge whose ends change keeps its
    /// id and its place in the edge list. Applied with `changeNodes`, before the removals and the additions. Omitted when
    /// empty.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<Vec<EdgeChange>>"))]
    pub change_edges: Vec<EdgeChange>,
    /// Provisional (ADR 0022 §5b): dimensions and groups to add or replace, as `nodes` and `edges` add: a dimension of the
    /// same id takes the groups given (a group of the same id replaced, a new one appended) and a label if one is given; a
    /// new dimension is appended. Applied after `removeMemberships`. Member ids the graph does not have are kept and
    /// counted, as anywhere.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub memberships: Option<Memberships>,
    /// Provisional (ADR 0022 §5b): whole dimensions, or groups within one (with the groups nested in them), to remove;
    /// applied first. Unknown ones are refused.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<Vec<MembershipRemoval>>"))]
    pub remove_memberships: Vec<MembershipRemoval>,
    /// Provisional (#277, `diff`): sets the number of edges left out for want of a target to this value after the patch,
    /// instead of adding one for each edge of `edges` without a target. A revision brought in by `diff` carries it so that a
    /// replica following the change log holds the same count.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub omitted_unresolved_edges: Option<usize>,
}

/// A field that is present is not `null`: `null` is refused (a node's `label`, `kind` and `shape` and an edge's `kind` and
/// ends cannot be unset; `parentId` and an edge's `weight` can be `null`, see `NodeChange` and `EdgeChange`).
fn present<'de, T: Deserialize<'de>, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(deserializer).map(Some)
}

/// `Some(None)` for a `null`, `Some(Some(_))` for a value (an absent field is `None` by `default`).
fn null_or_present<'de, T: Deserialize<'de>, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Option<T>>, D::Error> {
    Option::<T>::deserialize(deserializer).map(Some)
}

/// Provisional (#292): a change of a node in place (`GraphPatch::change_nodes`). Only the fields given change. A given
/// `null` is refused for `kind`, `label` and `shape` (a label is cleared with `""`); `parentId: null` moves the node to the
/// top (no parent) and `parentId: "x"` under `x`, with its whole subtree; an absent `parentId` leaves the parent alone.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NodeChange {
    pub id: String,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<String>"))]
    pub kind: Option<String>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<String>"))]
    pub label: Option<String>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<NodeShape>"))]
    pub shape: Option<NodeShape>,
    #[serde(
        default,
        deserialize_with = "null_or_present",
        skip_serializing_if = "Option::is_none"
    )]
    #[cfg_attr(feature = "ts", ts(optional, type = "string | null"))]
    pub parent_id: Option<Option<String>>,
}

/// Provisional (#292): a change of an edge in place (`GraphPatch::change_edges`). Only the fields given change; none can be
/// `null` except `weight`: an edge always has a source and a target, `kind` is a string, and `weight: null` clears the weight
/// (the edge stands for one edge again, as an edge without a weight does).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EdgeChange {
    pub id: String,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<String>"))]
    pub kind: Option<String>,
    #[serde(
        default,
        deserialize_with = "null_or_present",
        skip_serializing_if = "Option::is_none"
    )]
    #[cfg_attr(feature = "ts", ts(optional, type = "number | null"))]
    pub weight: Option<Option<u32>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<String>"))]
    pub source: Option<String>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<String>"))]
    pub target: Option<String>,
}

/// Provisional (ADR 0022 §5b): a dimension to remove, or with `group` one group of it (and the groups nested in it).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MembershipRemoval {
    pub dimension: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub group: Option<String>,
}

impl GraphPatch {
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
            && self.edges.is_empty()
            && self.remove_nodes.is_empty()
            && self.remove_edges.is_empty()
            && self.change_nodes.is_empty()
            && self.change_edges.is_empty()
            && self.memberships.is_none()
            && self.remove_memberships.is_empty()
            && self.omitted_unresolved_edges.is_none()
    }

    /// Whether the patch only sets the count of edges left out (no node, edge or membership changes).
    pub fn omitted_only(&self) -> bool {
        self.omitted_unresolved_edges.is_some()
            && self.nodes.is_empty()
            && self.edges.is_empty()
            && self.remove_nodes.is_empty()
            && self.remove_edges.is_empty()
            && self.change_nodes.is_empty()
            && self.change_edges.is_empty()
            && self.memberships.is_none()
            && self.remove_memberships.is_empty()
    }

    /// Whether the patch changes the memberships only (no node or edge), so that no geometry depends on it.
    pub fn memberships_only(&self) -> bool {
        self.nodes.is_empty()
            && self.edges.is_empty()
            && self.remove_nodes.is_empty()
            && self.remove_edges.is_empty()
            && self.change_nodes.is_empty()
            && self.change_edges.is_empty()
            && self.omitted_unresolved_edges.is_none()
            && (self.memberships.is_some() || !self.remove_memberships.is_empty())
    }
}

/// Provisional: what of some source-graph nodes and edges the current view shows (`trace`, `neighbourhood`): the visible
/// boxes that hold the nodes, and the routes that carry the edges.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct VisibleParts {
    pub nodes: Vec<String>,
    pub routes: Vec<String>,
}

/// Provisional: the answer of `trace` (besides `ok`): the nodes and edges on the paths between two nodes of the source
/// graph, and what of them the view shows. `reversed`: no path from `from` to `to`, the paths are those back; `length`
/// is null without a path. `nodes` and `edges` are listed along the path (#407): by hops from `from` (ties in the graph's
/// order), also when `reversed` (the way back, listed from `from` to `to` as well, so its edges are listed against their
/// direction); before, they came in the graph's order.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TraceAnswer {
    pub found: bool,
    pub reversed: bool,
    #[cfg_attr(feature = "ts", ts(type = "number | null"))]
    pub length: Option<usize>,
    pub nodes: Vec<String>,
    pub edges: Vec<String>,
    pub visible: VisibleParts,
    /// Hops of every visible node from the path through the drawn edges (for fading); unreachable nodes are left out.
    pub distance: BTreeMap<String, usize>,
    /// Provisional (#353): with `overBudget: "answer"`, whether the work budget (`maxSteps`) cut the search short (`true`: no path
    /// was found within the budget, so the trace is empty; the same for a given budget). Omitted otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub truncated: Option<bool>,
}

/// Provisional (view details): the answer of `details` (besides `ok`) for a node or an edge: what the engine knows about it
/// and the host cannot see in the scene (the groups above it, what a collapsed box holds, the edges a drawn line stands
/// for). Domain attributes stay with the host, which looks them up by id. Read only.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DetailsAnswer {
    /// The node asked for (`nodeId`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub node: Option<NodeDetails>,
    /// The edge of the source graph asked for (`edgeId` naming one).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub edge: Option<EdgeDetails>,
    /// The drawn line asked for (`edgeId` naming a route), or the one that carries the edge asked for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub route: Option<LineDetails>,
    /// Provisional (ADR 0023, R1): the revision of the session's content the properties were read at; omitted without
    /// content.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub content_revision: Option<u64>,
    /// Provisional (#353): with `overBudget: "answer"`, whether the work budget (`maxSteps`) cut the answer short (`true`: it is what
    /// the budget allowed, the same for a given budget). Omitted otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub truncated: Option<bool>,
}

/// Provisional (ADR 0022 §7): one group of a node under one criterion of the grouping priority (`NodeDetails::groupings`).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NodeGrouping {
    /// The criterion: `parent` or a dimension id.
    pub by: String,
    /// The group: a container id for `parent`, a group id for a dimension.
    pub group: String,
    /// Whether this group owns the node in the view (its container), rather than holding it softly.
    pub owner: bool,
}

/// Provisional: a node of the source graph in the current view (`details`).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NodeDetails {
    pub id: String,
    pub kind: String,
    pub label: String,
    /// The containers above it, outermost first.
    pub parents: Vec<String>,
    /// The visible box that shows it: itself, the collapsed container it is in, or null when the view hides it (a filter,
    /// outside the view).
    #[cfg_attr(feature = "ts", ts(type = "string | null"))]
    pub shown_as: Option<String>,
    /// That box's bounds in the scene's (absolute) coordinates, or null.
    #[cfg_attr(
        feature = "ts",
        ts(type = "{ x: number, y: number, width: number, height: number } | null")
    )]
    pub bounds: Option<Rect>,
    pub collapsed: bool,
    /// Its direct children and all nodes inside it, in the source graph.
    pub children: usize,
    pub descendants: usize,
    /// Edges of the source graph that end and start at the node itself (a self-loop counts in both).
    pub incoming: usize,
    pub outgoing: usize,
    /// Provisional (ADR 0023, R1): the node's properties from the session's content; omitted when it has none.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    #[cfg_attr(feature = "ts", ts(optional, type = "Record<string, unknown>"))]
    pub properties: BTreeMap<String, serde_json::Value>,
    /// Provisional (ADR 0022 §7): the node's groups per criterion of a non-default `groupingPriority`, in the order of
    /// the ranks: the one that owns it (`owner`) and those that hold it softly. Kept apart from `parents`, which is the
    /// containment of the source. Omitted when empty — always under the default priority — so a typed host built before
    /// it keeps deserializing the answer.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<Vec<NodeGrouping>>"))]
    pub groupings: Vec<NodeGrouping>,
    /// Provisional (#464, ADR 0034 section 15): on a lens view, the reference (`ref:<group>:<node>`) the read was asked about;
    /// `id` and the rest answer for its node. Omitted otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub place: Option<String>,
}

/// Provisional: an edge of the source graph (`details`).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EdgeDetails {
    pub id: String,
    pub kind: String,
    pub source: String,
    #[cfg_attr(feature = "ts", ts(type = "string | null"))]
    pub target: Option<String>,
    /// The drawn line that carries it, or null when the view does not show it (an end hidden, both ends in one box).
    #[cfg_attr(feature = "ts", ts(type = "string | null"))]
    pub route: Option<String>,
    /// Provisional (ADR 0023, R1): the edge's properties from the session's content; omitted when it has none.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    #[cfg_attr(feature = "ts", ts(optional, type = "Record<string, unknown>"))]
    pub properties: BTreeMap<String, serde_json::Value>,
}

/// Provisional: a drawn line (`details`): its visible ends, its shape, and the edges of the source graph it stands for in
/// its own direction (`edges`) and in the other (`opposite`), at most `limit` ids each (the counts are complete).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LineDetails {
    pub id: String,
    pub kind: String,
    pub source: String,
    pub target: String,
    pub length: f64,
    pub bends: usize,
    /// Edges drawn along it (one unless it leads a bundle).
    pub weight: usize,
    /// The line it is bundled into, or null.
    #[cfg_attr(feature = "ts", ts(type = "string | null"))]
    pub bundle_of: Option<String>,
    /// The lines bundled into it.
    pub bundled: Vec<String>,
    pub edges: Vec<String>,
    pub edge_count: usize,
    pub opposite: Vec<String>,
    pub opposite_count: usize,
}

/// Provisional (search): the answer of `find` (besides `ok`): the nodes of the source graph whose label or id contains the
/// query (ignoring case), best first: an exact match, then a prefix, then a word start, then anywhere; equal ones by label
/// and id. At most `limit` matches; `total` counts them all.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FindAnswer {
    pub matches: Vec<FindMatch>,
    pub total: usize,
    /// Provisional (#353): with `overBudget: "answer"`, whether the work budget (`maxSteps`) cut the answer short (`true`: it is what
    /// the budget allowed, the same for a given budget). Omitted otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub truncated: Option<bool>,

    /// Provisional (ADR 0023, R1): with `key`, the revision of the session's content that was searched.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub content_revision: Option<u64>,
}

/// Provisional: a node `find` found, with the containers above it (outermost first) and the visible box that shows it
/// (itself, the collapsed container it is in, or null when the view hides it), so that a host can `reveal` it.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FindMatch {
    pub id: String,
    pub label: String,
    pub kind: String,
    pub parents: Vec<String>,
    #[cfg_attr(feature = "ts", ts(type = "string | null"))]
    pub shown_as: Option<String>,
    /// Provisional (ADR 0023, R1): with `key`, the value of that property that matched.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional, type = "unknown"))]
    pub value: Option<serde_json::Value>,
    /// Provisional (#464, ADR 0034 section 15): on a lens view, a match at a reference (`ref:<group>:<node>`) is a match of its node
    /// (`id`, `label`, `kind`); `place` names the reference. Omitted otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub place: Option<String>,
}

/// Provisional: the answer of `neighbourhood` (besides `ok`): the nodes within some hops of nodes, the edges they were
/// reached by, each node's hops, and what of them the view shows (as for `trace`).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NeighbourhoodAnswer {
    pub nodes: Vec<String>,
    pub edges: Vec<String>,
    pub hops: BTreeMap<String, usize>,
    pub visible: VisibleParts,
    pub distance: BTreeMap<String, usize>,
    /// Provisional (#353): with `overBudget: "answer"`, whether the work budget (`maxSteps`) cut the answer short (`true`: it is what
    /// the budget allowed, the same for a given budget). Omitted otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub truncated: Option<bool>,
}

/// Provisional (sessions): the part of an overview that changes while the clusters stay the same, answered for a request
/// with `positionsOnly` laid out on the clusters of the session's last overview, with the same `edgeData` and
/// `containerStats`. The host keeps ids, labels, parents, kinds, edges (with their data), links and the containers'
/// stats from that answer.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OverviewPositions {
    pub schema_version: u32,
    /// Always true: tells this answer from a whole `Overview`.
    pub positions_only: bool,
    pub representation: OverviewRepresentation,
    pub x: Vec<f64>,
    pub y: Vec<f64>,
    pub r: Vec<f64>,
    pub root_radius: f64,
    /// The bus lines move with the nodes (`Overview::bus_lines`). Omitted when there is none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<Vec<OverviewBusLine>>"))]
    pub bus_lines: Vec<OverviewBusLine>,
    pub stats: OverviewStats,
    /// For a request with `start.nodes` (`Overview::continuation`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub continuation: Option<OverviewContinuation>,
    /// For a request with `workBudget` (`Overview::work`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub work: Option<OverviewWork>,
    /// For a request with `start.fill` (`Overview::fill`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub fill: Option<OverviewFill>,
    /// For a request with `start.carry` (`Overview::movement`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub movement: Option<OverviewMovement>,
    /// Provisional (ADR 0034), for a request with `focus`: whether the focus node stands where it stood (the anchor held).
    /// It does not when its new group or container had nothing carried to hold it: it is placed fresh, and
    /// `focus_displacement` says how far it moved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub focus_held: Option<bool>,
    /// Provisional (ADR 0034): how far the focus node moved from its earlier place, when it was not held.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub focus_displacement: Option<f64>,
    /// For a request with `ignoredSamples` (`Overview::ignored_counts`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub ignored_counts: Option<OverviewIgnoredCounts>,
}

impl OverviewPositions {
    /// The moving part of a whole overview.
    pub fn of(overview: Overview) -> Self {
        Self {
            schema_version: overview.schema_version,
            positions_only: true,
            representation: overview.representation,
            x: overview.x,
            y: overview.y,
            r: overview.r,
            root_radius: overview.root_radius,
            bus_lines: overview.bus_lines,
            stats: overview.stats,
            continuation: overview.continuation,
            work: overview.work,
            fill: overview.fill,
            movement: overview.movement,
            focus_held: overview.focus_held,
            focus_displacement: overview.focus_displacement,
            ignored_counts: overview.ignored_counts,
        }
    }
}

/// Provisional: the paths between two nodes of a graph (`overviewTrace`), without a view: the overview's viewer maps them
/// to its discs. `reversed`: no path from `from` to `to`, the paths are those back; `length` is null without a path.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GraphTrace {
    pub found: bool,
    pub reversed: bool,
    #[cfg_attr(feature = "ts", ts(type = "number | null"))]
    pub length: Option<usize>,
    pub nodes: Vec<String>,
    pub edges: Vec<String>,
}

/// Provisional: the nodes within some hops of nodes of a graph (`overviewNeighbourhood`), without a view.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GraphNeighbourhood {
    pub nodes: Vec<String>,
    pub edges: Vec<String>,
    pub hops: BTreeMap<String, usize>,
}

/// Provisional: the counts of an overview.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OverviewStats {
    pub nodes: u32,
    pub containers: u32,
    pub communities: u32,
    pub levels: u32,
    pub edges: u32,
    pub unresolved_edges: u32,
    pub overlaps: u32,
    /// Provisional (#464, ADR 0034 section 15): how many of `nodes` are references (`references.reference`); `nodes - references` is
    /// the number of distinct nodes (and groups). Present only with `referenceEdges: "attributed"` and references.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub references: Option<u32>,
}

/// Provisional (ADR 0018, addendum): the representation values of an overview request, as the engine checked them.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OverviewRepresentation {
    /// The user's decisions by node id.
    pub decisions: BTreeMap<String, Representation>,
    /// The rules by node kind.
    pub rules: BTreeMap<String, Representation>,
    /// Whether the zoom decides what neither a decision nor a rule does.
    pub auto: bool,
    /// Rule kinds the graph does not have (reported, not refused: a config set serves many graphs).
    pub unknown_kinds: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub level_of_detail: Option<LevelOfDetail>,
}

/// Provisional (ADR 0018): a request of the `overview` operation. In a session `graph` may be left out after the
/// first request, and `start` without positions continues from the last overview.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OverviewRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub graph: Option<Graph>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub options: Option<OverviewLayoutOptions>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub intent: Option<OverviewIntent>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub config_set: Option<ConfigSet>,
    /// Radii by node id, for clusters a host shows structured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub radii: Option<BTreeMap<String, f64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub start: Option<OverviewStart>,
    /// Provisional (sessions): answer only what moves (`OverviewPositions`) when the clusters are those of the session's
    /// last overview and `edgeData`, `edgeIds` and `containerStats` are as they were there; otherwise the whole overview.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub positions_only: Option<bool>,
    /// Provisional: answer each edge's kind and weight too (`Overview::edge_kinds`, `edge_kind`, `edge_weight`), for a
    /// host that does not have the graph.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub edge_data: Option<bool>,
    /// Provisional (#241): answer each edge's id too (`Overview::edge_ids`), for a host that does not have the graph.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub edge_ids: Option<bool>,
    /// Provisional (#236): answer per container its inner and touching edges, their share and its modularity term, and
    /// the modularity at each depth (`Overview::container_stats`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub container_stats: Option<bool>,
    /// Provisional (#211): a deterministic work budget in units (`Overview::work`); the answer reports the work. Without
    /// it the overview runs to the end, as before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional, type = "number"))]
    pub work_budget: Option<u64>,
    /// Provisional (#211): answer what is ready (`answer`, the default) or refuse when the work budget runs out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub over_budget: Option<OverBudget>,
    /// Provisional (#355): answer for every node the overview node that shows it (`Overview::shown_by`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub shown_by: Option<bool>,
    /// Provisional (#355): report what a request left out compactly: each list of ignored ids (`continuation.ignored`,
    /// `fill.ignored`, `work.radiiIgnored`) keeps its first this many ids, and `Overview::ignored_counts` has the totals.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional, type = "number"))]
    pub ignored_samples: Option<u32>,
    /// Provisional (ADR 0034, #356): named lenses over the same nodes (see `LensDefinition`). A session keeps the last ones
    /// given; giving them again replaces them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub lenses: Option<BTreeMap<String, LensDefinition>>,
    /// Provisional (ADR 0034): the lens to apply (its groups, options, config set and intent). The request's own `options`
    /// merge with the lens's; a key both give is refused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub lens: Option<String>,
    /// Provisional (ADR 0034, step 2): a node that keeps its earlier place when the hierarchy changes (the whole overview
    /// is shifted rigidly after the layout); continues from the last overview by id as `start: {carry: true}` does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub focus: Option<String>,
    /// Provisional (#490): a node budget. The overview shows at most this many nodes (largest containers opened first, level by
    /// level); what lies below a collapsed container is left out, and `Overview::cut` says what. Without it the whole
    /// hierarchy is laid out, as before. Not combined with `workBudget`, `start.fill`, `containerStats`, `edgeIds`, `shownBy` and `busRows`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional, type = "number"))]
    pub node_budget: Option<u64>,
    /// Provisional (#490): containers (by id) to open whatever the budget says, with their ancestors; the drill-down into
    /// what `Overview::cut` lists as collapsed. `cut:rest` opens the roots a budget gathered. Needs `nodeBudget`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub expand: Option<Vec<String>>,
    /// Provisional (#490), sessions only: the layout version (`Overview::version`) this request refines. The session refuses the
    /// request as stale (`stale: true`) when another overview was accepted since.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub refines: Option<OverviewVersion>,
    /// Provisional (#532, ADR 0034 section 14): `"box"` draws the leaves as boxes without ports or rows (`Overview::box_width`
    /// and `box_height`; the leaf's `r` is the half diagonal), merges parallel edges of one direction into one with a count, and turns
    /// `edgeData` on unless the request says otherwise. `"disc"` (the default, omitted) is as before. Not combined with `edgeIds` and
    /// the option `nodeRadius`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub leaf_shape: Option<OverviewLeafShape>,
    /// Provisional (#532, second step): the rows of leaves by node id (as `LayoutOptions::node_rows`)
    /// (#830: with any `leafShape`; a disc leaf has the radius of its rows' box's half diagonal): a leaf with rows is as large as
    /// its rows need, one without is as before (a default box with `"ports"`). The answer's `rows` has them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub node_rows: Option<BTreeMap<String, Vec<Row>>>,
    /// Provisional (#712): place a label rectangle for each group and leaf (`Overview::placed_labels`, kinds `group` and `leaf`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub labels: Option<OverviewLabels>,
    /// Worker threads (native only); the answer is the same for any number.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional, type = "number"))]
    pub threads: Option<u32>,
}

/// Provisional (#712): the `labels` of an overview request. A label is the node's label from the data (`Overview::labels`) as one
/// or more lines; its rectangle is the size of its text plus a padding, or the size the host measured. A group's rectangle lies
/// inside the group's disc; a leaf's inside its box (when it fits) or beside its shape. No two rectangles of the answer overlap
/// (also not those of `options.edgeLabels`). Priority, highest first: the shallower node, then the larger shape, then the earlier
/// in `ids`.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OverviewLabels {
    /// Whether to place the labels (false: as without `labels`).
    pub place: bool,
    /// The font the engine sizes unmeasured text for: `{size}` (default 12). A line is taken as 7 units per character, 15 per line
    /// and 4 padding on each side at size 12, in proportion for other sizes (as for `fields.text`, #725).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub font: Option<OverviewLabelFont>,
    /// The size the host measured, by node id: used instead of the engine's estimate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub measure: Option<BTreeMap<String, OverviewLabelSize>>,
    /// Allow dropping labels that find no room (`Overview::labels_dropped`). Without it, a label that finds no room refuses the
    /// request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub drop: Option<bool>,
}

/// Provisional (#712): `OverviewLabels::font`.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OverviewLabelFont {
    pub size: f64,
}

/// Provisional (#712): a measured label size.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OverviewLabelSize {
    pub width: f64,
    pub height: f64,
}

/// Provisional (#712): a label of `Overview::labels_dropped`.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OverviewLabelDropped {
    /// The node's id.
    pub id: String,
    /// Why: `no room` (no place inside or beside the shape is free of the labels placed before it).
    pub reason: String,
}

/// Provisional (#532, ADR 0034 section 14): how the leaves of an overview are drawn.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum OverviewLeafShape {
    /// A disc of the leaf radius (the default; omitted).
    Disc,
    /// A box of `boxWidth` by `boxHeight` (40 by 24), without ports or rows.
    Box,
    /// Provisional (second step): a box sized by its rows (`nodeRows`), with the graph's declared ports on its sides and the edges
    /// attached to them (`Overview::ports`).
    Ports,
}

/// Provisional (ADR 0034, #356): a lens, a named and reusable definition of how to show the same model: a grouping
/// (`groups`), the representation that hides what a lens does not show (`config_set` rules and `intent` decisions, the
/// overview's existing mechanism) and layout `options`. It holds no per-user state (focus, positions, what is open);
/// that belongs to the view. The whole graph stays the model: a lens only groups and hides.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LensDefinition {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub groups: Option<BTreeMap<String, GroupPaths>>,
    /// Provisional (#908, #909): the grouping as parent rows instead of `groups`: `[nodeId, parentId]` per node and the rows of
    /// the containers that exist in this lens only. Gives the answers of the `groups` of the same hierarchy; not with `groups`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub parents: Option<LensParents>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub options: Option<OverviewLayoutOptions>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub config_set: Option<ConfigSet>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub intent: Option<OverviewIntent>,
    /// Groups deeper than this many levels fold into their ancestor: a path is cut to its first `depth` steps (0: none).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional, type = "number"))]
    pub depth: Option<u32>,
    /// Provisional (ADR 0050, step 1, #657): the subgraph the lens shows, a seed set and an expansion rule. Evaluated first; the
    /// grouping and the rendering then see the members and the edges among them only. Read by the engine from the request's JSON
    /// (`Overview::subgraph` reports it); `community` and `search` seeds and set operations are later steps and refused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "ts",
        ts(
            optional,
            type = "{ seeds: { subtree: string, depth?: number } | { query: string, params?: { [key in string]: unknown }, column?: string }, expand?: { hops?: number, direction?: \"out\" | \"in\" | \"both\", edgeTypes?: Array<string>, nodeKinds?: Array<string>, order?: { by: \"degree\" | { edgeProperty: \"weight\" }, dir: \"asc\" | \"desc\" }, limit?: number } }"
        )
    )]
    pub subgraph: Option<serde_json::Value>,
}

/// Provisional (#908): a lens hierarchy as rows. `nodes` holds `[nodeId, parentId]` (a `null` parent: the node is at the top);
/// `containers` holds `[containerId, parentId, label]`, host containers that are nodes of this lens only (their ids must not be
/// ids of nodes of the graph; a `null` parent is a top container). A parent is a container.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LensParents {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub nodes: Vec<(String, Option<String>)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub containers: Vec<(String, Option<String>, String)>,
}

/// Provisional (#909): the entry of `setLenses` that changes the parent rows of a registered lens, the rest of the lens staying
/// as it is: `{parentsDelta: {...}}` (alone in the entry). Removals first, then the rows given (a row of an id that is there
/// replaces it). The result must be a lens as a whole, else nothing changes.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LensParentsDelta {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub nodes: Vec<(String, Option<String>)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub remove_nodes: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub containers: Vec<(String, Option<String>, String)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub remove_containers: Vec<String>,
}

/// Provisional (ADR 0034, #376): where a node is in the overview option `groups`: one path of steps (as before), or, for
/// multiple membership, a list of paths. The first path is the node's primary place (its box, which its edges attach
/// to); every other path gets a reference (a small disc of kind `reference`) in the path's last group. A list of
/// paths needs a lens or request that gives it; a list of steps stays a single path.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(untagged)]
pub enum GroupPaths {
    // `Several` first: serde reads a list of one or two names as a `GroupIdentity` (a struct accepts a sequence), so a
    // list of short paths would otherwise be read as one path of identified steps.
    Several(Vec<Vec<GroupStep>>),
    One(Vec<GroupStep>),
}

impl From<Vec<GroupStep>> for GroupPaths {
    fn from(path: Vec<GroupStep>) -> Self {
        GroupPaths::One(path)
    }
}

/// Provisional (#355): one step of a node's path in the overview option `groups`: a name (the group's id is then derived
/// from the path, `group:<container>:<names joined by />`), or a group with an id of its own, which is the id of the
/// overview node (two groups with the same label do not collide; the id maps the group back to the host's entity).
/// An own id must not be the id of a node of the graph, and the same id must have the same container, parent group and
/// label everywhere it is used.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(untagged)]
pub enum GroupStep {
    Name(String),
    Identified(GroupIdentity),
}

/// Provisional (#355): a group with an id of its own (`GroupStep::Identified`); other keys are refused.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(deny_unknown_fields)]
pub struct GroupIdentity {
    pub id: String,
    /// The group's label; the id when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub label: Option<String>,
}

/// Provisional (#530, ADR 0034 section 13): the overview option `containment`. A boolean (`true` is the shorthand of `{}`:
/// nothing is divided) or the object `{split: N}`.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(untagged)]
pub enum OverviewContainment {
    Mode(bool),
    Split(OverviewContainmentSplit),
}

/// Provisional (#530): the object form of `containment`; other keys are refused.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(deny_unknown_fields)]
pub struct OverviewContainmentSplit {
    /// A container with more children than this (at least 1) is divided into communities; absent, none is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub split: Option<u32>,
}

/// Provisional (#464, ADR 0034 section 15): which place of a node with references an edge is drawn at.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum OverviewReferenceEdges {
    /// Every edge of a node is drawn at its primary place (the default; omitted).
    None,
    /// An edge is drawn between the places of its ends whose deepest common group is deepest; ties to list order.
    Attributed,
}

/// Provisional (#1042): how the edges of an overview are routed.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum OverviewEdgeRoutes {
    /// No routes: the host draws a line between the centres (the default; omitted).
    None,
    /// The answer carries `routes`: the shortest path around the discs and boxes in the way.
    Detour,
}

/// Provisional: the layout options of an overview (defaults in brackets).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OverviewLayoutOptions {
    /// The radius of a leaf (4).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub node_radius: Option<f64>,
    /// The gap between discs (2).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub gap: Option<f64>,
    /// The padding inside a container (6).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub padding: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub charge: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub gravity: Option<f64>,
    /// Children above which a container is divided into communities (120; 0: never).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional, type = "number"))]
    pub communities: Option<u32>,
    /// The share of a hub's links a satellite must have to be gathered with it (0: never; at most 1).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub satellites: Option<f64>,
    /// Chains of single children share one disc (false).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub chains: Option<bool>,
    /// Provisional: the members of every bus line (node shape `busLine`) in a row on its line, after the forces (false).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub bus_rows: Option<bool>,
    /// Force steps per container (1..=10000).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional, type = "number"))]
    pub ticks: Option<u32>,
    /// Groups the data gives: node id → path of groups, outermost first. A step is a name, or (provisional) `{id, label?}`
    /// for a group with an id of its own (see `GroupStep`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub groups: Option<BTreeMap<String, GroupPaths>>,
    /// Provisional (#355): show a chain of groups that each hold nothing but the next one as one group, labelled with the
    /// names joined by `/` (`a/b/c`) and with the id of the innermost (false).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub compress_groups: Option<bool>,
    /// Children left out of Louvain (hubs), as `LayoutOptions::community_hubs`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub hubs: Option<CommunityHubs>,
    /// Provisional (#296, ADR 0034 addendum): how a community is named. Unset: after its most connected member. `hubs-excluded`:
    /// after its most connected member that is not a hub (`hubs`, else the 5 % most linked children of their container);
    /// `parent`: after the most common container of its members in the source graph, with its share; `property:<key>`: after
    /// the most common value of `kind`, `label` or `parentId`, with its share.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub naming: Option<String>,
    /// Provisional (#237): the algorithm that finds the communities (`louvain`), as `LayoutOptions::community_algorithm`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub community_algorithm: Option<CommunityAlgorithm>,
    /// Provisional (#237): the resolution of modularity (1; > 0), as `LayoutOptions::community_resolution`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub community_resolution: Option<f64>,
    /// Provisional (#906): the engine orders the graph's nodes and edges by id before it makes the overview, so the same graph
    /// and start give the same overview whatever the history of the source (patched, or opened anew). Off (omitted) keeps the
    /// graph's list order, which a patch changes.
    #[serde(default, skip_serializing_if = "is_false")]
    #[cfg_attr(feature = "ts", ts(optional = nullable))]
    pub canonical_order: bool,
    /// Provisional (#530, ADR 0034 section 13): the hierarchy follows the containment (`parentId`). `true` or `{}` divides
    /// no container into communities; `{split: N}` divides a container with more than N children; a graph without any
    /// containment is divided as `communities` says. Absent (omitted) is the default: `{split: 120}` (the request's `communities`, when it gives one); `false` is the communities of the old default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub containment: Option<OverviewContainment>,
    /// Provisional (#532, ADR 0034 section 14): the width of a leaf's box (40) with the request's `leafShape: "box"`; > 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub box_width: Option<f64>,
    /// Provisional (#532): the height of a leaf's box (24), as `boxWidth`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub box_height: Option<f64>,
    /// Provisional (#464, ADR 0034 section 15): `"attributed"` draws an edge at the references with the deepest common group,
    /// once; needs a list of paths in `groups`. `"none"` (the default, omitted) draws every edge at the primary place.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub reference_edges: Option<OverviewReferenceEdges>,
    /// Provisional (#1042): `"detour"` adds `routes` to the answer (a route per edge and reference around the discs and boxes in the
    /// way). `"none"` (the default, omitted) leaves it out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub edge_routes: Option<OverviewEdgeRoutes>,
}

/// Provisional: where an overview continues from. Positions of a previous overview, either `x`, `y`, `r` by node index
/// (the same clusters) or `nodes` by node id (also a changed graph), or neither in a session (its last overview);
/// `settle` lets the changed containers settle again.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OverviewStart {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub x: Option<Vec<f64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub y: Option<Vec<f64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub r: Option<Vec<f64>>,
    /// Provisional: the places of an earlier overview by node id, added clusters included, for the overview of a graph
    /// that may have changed: those clusters continue with their ids. Not with `x`, `y` or `r`. A later request without
    /// a session continues the answer by id again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub nodes: Option<BTreeMap<String, OverviewPlace>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub settle: Option<bool>,
    /// Provisional: nodes the user moved, by id, to their new centres: each one's container settles around it. Needs
    /// earlier places (`x`, `y`, `r`, `nodes`, or a session's), and with `nodes` an earlier place of that node.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub moved: Option<BTreeMap<String, Point>>,
    /// Provisional (#235): containers, by id, whose interior is arranged anew inside their earlier disc, as a layout
    /// without `start` would arrange it; everything else keeps its place (`Overview::fill` reports what became of
    /// them). Needs earlier places, as `moved` does. Not recursive: name nested containers too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub fill: Option<Vec<String>>,
    /// Provisional (#235): arrange the top level anew as well (its children keep their discs and what they hold).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub fill_top: Option<bool>,
    /// Provisional (#239): with `nodes`, nodes whose container changed (a switch between two partitions given as
    /// `groups`) start from their earlier places instead of being placed anew: a new group from the centre of its
    /// members' earlier places, the members at theirs, then the forces gather them (`continuation.carried`, and
    /// `Overview::movement` says how far the nodes moved). In a session without positions it continues by id from the
    /// last overview, also after the groups or the graph changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub carry: Option<bool>,
}

/// Provisional (#235): what became of the containers a request named in `start.fill` (and `start.fillTop`). Containers
/// are node indices, -1 for the top level, in index order (the top level first). Every named container is in exactly
/// one of `filled`, `unfit` and `overBudget`.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OverviewFill {
    /// Arranged anew inside their disc, which kept its radius; their children may come closer to its border than the
    /// padding (the top level takes the radius its arrangement needs).
    #[cfg_attr(feature = "ts", ts(type = "number[]"))]
    pub filled: Vec<i64>,
    /// Their new arrangement reaches beyond their disc even without their padding: arranged as without `fill`
    /// (unchanged, they keep their places).
    #[cfg_attr(feature = "ts", ts(type = "number[]"))]
    pub unfit: Vec<i64>,
    /// The radius each of `unfit` needs, in the same order. Given in `radii` together with `fill`, the disc grows to it
    /// and its neighbours make room.
    pub needed: Vec<f64>,
    /// Named containers the work budget left out: they keep their places (or are packed, and in `work.packed`, when
    /// they changed too). Ask again with these; each round fills at least the first in the order whose fill alone fits
    /// the budget, and a round that fills nothing would give the same answer again, so stop then or raise the budget.
    #[cfg_attr(feature = "ts", ts(type = "number[]"))]
    pub over_budget: Vec<i64>,
    /// Ids in `fill` that name no container of the overview (no node, or one without children), in the order given.
    /// Omitted when empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<Vec<String>>"))]
    pub ignored: Vec<String>,
}

/// Provisional: the disc of a node in an earlier overview (its `x`, `y` and `r`), and what held it.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OverviewPlace {
    pub x: f64,
    pub y: f64,
    pub r: f64,
    /// The id of its parent in that overview (`ids[parent[i]]`), a node of the graph or an added cluster; left out at
    /// the top level. Where given, it says what held the node instead of the discs, which cannot tell it for a cluster
    /// the host set smaller than its content (`radii`). A parent that names nothing counts as left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub parent: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LayoutConfig {
    pub algorithm: String,
    pub candidates: Vec<usize>,
    pub hybrid_by: HybridCriterion,
    #[serde(default)]
    pub min_port_spacing: f64,
    #[serde(default)]
    pub placement_grid: f64,
    #[serde(default)]
    pub free_placement: bool,
    #[serde(default)]
    pub placement_search: usize,
    #[serde(default)]
    pub port_placement: PortPlacement,
    /// Experimental flat-region candidate (A4b): nodes placed on the drawing grid of their planar skeleton. Only for
    /// flat, biconnected views; off by default and omitted when off.
    #[serde(default, skip_serializing_if = "is_false")]
    pub flat_region: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RoutingConfig {
    pub style: String,
    pub bundling: Bundling,
    pub routing_candidate: bool,
    #[serde(default)]
    pub clearance: f64,
    #[serde(default = "default_track_spacing")]
    pub track_spacing: f64,
    #[serde(default)]
    pub corridors: bool,
    #[serde(default)]
    pub track_separation: bool,
    #[serde(default)]
    pub engine: RoutingEngine,
}
fn default_track_spacing() -> f64 {
    6.
}
impl ConfigSet {
    pub fn from_options(id: String, options: &LayoutOptions) -> Self {
        Self {
            schema_version: 1,
            id,
            layout: LayoutConfig {
                algorithm: "hierarchical".into(),
                candidates: options.candidates.clone(),
                hybrid_by: options.hybrid_by,
                min_port_spacing: options.min_port_spacing,
                placement_grid: options.placement_grid,
                free_placement: options.free_placement,
                placement_search: options.placement_search,
                port_placement: options.port_placement,
                flat_region: options.flat_region,
            },
            routing: RoutingConfig {
                style: "orthogonal".into(),
                bundling: options.bundling,
                routing_candidate: options.routing_candidate,
                clearance: options.routing_clearance,
                track_spacing: options.track_spacing,
                corridors: options.routing_corridors,
                track_separation: options.routing_track_separation,
                engine: options.routing_engine,
            },
            appearance: Some(options.appearance.clone()),
            overview: None,
        }
    }
    pub fn apply(&self, options: &mut LayoutOptions) -> Result<(), String> {
        let config_id = self.id.clone();
        self.apply_values(options)?;
        options.config_id = Some(config_id);
        Ok(())
    }
    fn apply_values(&self, options: &mut LayoutOptions) -> Result<(), String> {
        if self.schema_version != 1 {
            return Err("Unsupported config set version".into());
        }
        if self.id.trim().is_empty() {
            return Err("Config set id must not be empty".into());
        }
        if self.layout.algorithm != "hierarchical" {
            return Err("Unsupported layout algorithm".into());
        }
        if self.routing.style != "orthogonal" {
            return Err("Unsupported routing style".into());
        }
        let unique: BTreeSet<_> = self.layout.candidates.iter().collect();
        if unique.len() != self.layout.candidates.len()
            || self.layout.candidates.iter().any(|m| !(1..=4).contains(m))
        {
            return Err("Candidate modes must be unique and within 1..=4".into());
        }
        options.candidates = self.layout.candidates.clone();
        options.hybrid_by = self.layout.hybrid_by;
        for value in [self.layout.min_port_spacing, self.layout.placement_grid] {
            if !value.is_finite() || !(0.0..=1000.0).contains(&value) {
                return Err("Spacing and grid must be finite values between 0 and 1000".into());
            }
        }
        options.free_placement = self.layout.free_placement;
        if self.layout.placement_search > 1000 {
            return Err("Placement search budget must be at most 1000".into());
        }
        options.placement_search = self.layout.placement_search;
        options.port_placement = self.layout.port_placement;
        options.flat_region = self.layout.flat_region;
        options.min_port_spacing = self.layout.min_port_spacing;
        options.placement_grid = self.layout.placement_grid;
        if !self.routing.clearance.is_finite()
            || !(0.0..=1000.0).contains(&self.routing.clearance)
            || !self.routing.track_spacing.is_finite()
            || !(0.0..=1000.0).contains(&self.routing.track_spacing)
        {
            return Err(
                "Clearance and track spacing must be finite values between 0 and 1000".into(),
            );
        }
        options.routing_clearance = self.routing.clearance;
        options.track_spacing = self.routing.track_spacing;
        options.routing_corridors = self.routing.corridors;
        options.routing_track_separation = self.routing.track_separation;
        options.routing_engine = self.routing.engine;
        options.bundling = self.routing.bundling;
        options.routing_candidate = self.routing.routing_candidate;
        if let Some(appearance) = &self.appearance {
            options.appearance = appearance.clone();
        }
        Ok(())
    }
}

#[cfg(test)]
mod container_direction_tests {
    use super::*;

    fn graph(json: &str) -> Result<Graph, serde_json::Error> {
        serde_json::from_str(json)
    }

    fn chain(extra: &str) -> Graph {
        graph(&format!(
            r#"{{{extra},
                "nodes":[{{"id":"outer","kind":"container","label":"o","parentId":null}},
                         {{"id":"mid","kind":"container","label":"m","parentId":"outer"}},
                         {{"id":"leaf","kind":"symbol","label":"l","parentId":"mid"}}],
                "edges":[]}}"#
        ))
        .unwrap()
    }

    /// Direction and strategy forms parse from their contract spellings and serialize back to them.
    #[test]
    fn the_forms_round_trip_through_the_contract_format() {
        let g = chain(
            r#""defaultDirection":"rl","containerDirections":{"outer":"tb","mid":["lr","bt"]},"defaultStrategy":"auto","containerStrategies":{"outer":"tree","mid":["tree","radial"]}"#,
        );
        assert_eq!(
            g.default_direction,
            DirectionConstraint::Fixed(Orientation::Rl)
        );
        assert_eq!(
            g.container_directions["mid"],
            DirectionConstraint::Allowed(vec![Orientation::Lr, Orientation::Bt])
        );
        assert_eq!(g.default_strategy, StrategyConstraint::Auto);
        assert_eq!(
            g.container_strategies["outer"],
            StrategyConstraint::Fixed(LayoutStrategy::Tree)
        );
        assert_eq!(
            serde_json::to_string(&g.container_strategies).unwrap(),
            r#"{"mid":["tree","radial"],"outer":"tree"}"#
        );
    }

    /// Legacy values in the direction slot keep their meaning: a strategy name there is a free direction with that strategy.
    #[test]
    fn legacy_strategy_names_in_the_direction_slot_are_read_as_strategies() {
        let g = chain(
            r#""defaultDirection":"hybrid","containerDirections":{"outer":"shortest","mid":"tb"}"#,
        );
        assert_eq!(g.default_direction, DirectionConstraint::Free);
        assert_eq!(g.default_strategy, StrategyConstraint::default());
        assert_eq!(g.container_directions["outer"], DirectionConstraint::Free);
        assert_eq!(
            g.container_strategies["outer"],
            StrategyConstraint::Fixed(LayoutStrategy::Shortest)
        );
        assert_eq!(
            g.container_directions["mid"],
            DirectionConstraint::Fixed(Orientation::Tb)
        );
    }

    /// Unknown values, empty lists and duplicates are refused, not replaced.
    #[test]
    fn malformed_constraints_are_refused() {
        for bad in [
            r#"{"defaultDirection":"sideways","nodes":[],"edges":[]}"#,
            r#"{"containerDirections":{"a":[]},"nodes":[],"edges":[]}"#,
            r#"{"containerDirections":{"a":["tb","tb"]},"nodes":[],"edges":[]}"#,
            r#"{"defaultStrategy":"sideways","nodes":[],"edges":[]}"#,
            r#"{"containerStrategies":{"a":["tree","tree"]},"nodes":[],"edges":[]}"#,
            r#"{"containerDirections":{"a":"tb"},"containerStrategies":{"a":"tree"},"nodes":[],"edges":[]}"#,
        ] {
            assert!(graph(bad).is_err() || bad.contains("\"a\":\"tb\""), "{bad}");
        }
    }

    /// Each axis inherits separately; the nearest declared entry on each axis wins.
    #[test]
    fn each_axis_inherits_separately() {
        let g =
            chain(r#""containerDirections":{"outer":"tb"},"containerStrategies":{"mid":"tree"}"#);
        assert_eq!(
            g.container_constraint(Some("leaf")),
            DirectionConstraint::Fixed(Orientation::Tb)
        );
        assert_eq!(
            g.strategy_constraint(Some("leaf")),
            StrategyConstraint::Fixed(LayoutStrategy::Tree)
        );
        assert_eq!(
            g.strategy_constraint(Some("outer")),
            StrategyConstraint::default()
        );
    }

    /// The mode follows both axes: a tree takes the direction, radial needs a free direction, and a chooser needs a free
    /// or allowed direction.
    #[test]
    fn the_mode_combines_direction_and_strategy_and_refuses_incompatible_pairs() {
        let tree =
            chain(r#""containerDirections":{"outer":"tb"},"containerStrategies":{"mid":"tree"}"#);
        assert_eq!(tree.area_mode(Some("mid")), Ok(Mode::Tree(Orientation::Tb)));
        let radial_fixed =
            chain(r#""containerDirections":{"outer":"tb"},"containerStrategies":{"mid":"radial"}"#);
        assert!(radial_fixed
            .area_mode(Some("mid"))
            .unwrap_err()
            .contains("fixed direction"));
        let radial_free = chain(
            r#""containerDirections":{"outer":"auto"},"containerStrategies":{"mid":"radial"}"#,
        );
        assert_eq!(radial_free.area_mode(Some("mid")), Ok(Mode::Radial));
        let chooser = chain(r#""defaultDirection":"auto""#);
        assert_eq!(
            chooser.area_mode(Some("mid")),
            Ok(Mode::Chooser(Chooser::Compact))
        );
        let chooser_fixed =
            chain(r#""containerDirections":{"mid":"lr"},"containerStrategies":{"mid":"radial"}"#);
        assert!(chooser_fixed.area_mode(Some("mid")).is_err());
        let plain = chain(r#""containerDirections":{"outer":"tb"}"#);
        assert_eq!(
            plain.area_mode(Some("mid")),
            Ok(Mode::Orientation(Orientation::Tb))
        );
    }

    /// Auto strategy has no search in the default layout (`none`); it offers every strategy as a candidate to the search.
    #[test]
    fn auto_strategy_is_the_default_layout_with_every_candidate_for_the_search() {
        assert_eq!(
            StrategyConstraint::Auto.default_choice(),
            LayoutStrategy::None
        );
        assert_eq!(StrategyConstraint::Auto.candidates().len(), 4);
        assert_eq!(DirectionConstraint::Free.default_choice(), Orientation::Lr);
        assert_eq!(
            DirectionConstraint::Free.candidates(),
            vec![Orientation::Lr, Orientation::Tb]
        );
        assert!(DirectionConstraint::Fixed(Orientation::Tb)
            .candidates()
            .is_empty());
    }

    /// The reversed orientations mirror the forward ones on their own axis.
    /// #967: `NodeOrientation::turn` on all four sides and offsets for the eight orientations, against the point turned in the
    /// unit square (mirror x to 1 - x, then a quarter turn clockwise maps (x, y) to (1 - y, x)).
    #[test]
    fn orientation_turns_every_side_and_offset_like_a_point_in_the_unit_square() {
        let at = |side: PortSide, o: f64| match side {
            PortSide::Left => (0., o),
            PortSide::Right => (1., o),
            PortSide::Top => (o, 0.),
            PortSide::Bottom => (o, 1.),
        };
        let sides = [
            PortSide::Left,
            PortSide::Right,
            PortSide::Top,
            PortSide::Bottom,
        ];
        for rotate in [0u16, 90, 180, 270] {
            for mirror in [false, true] {
                let orientation = NodeOrientation { rotate, mirror };
                for side in sides {
                    for offset in [0., 0.25, 0.5, 1.] {
                        let (mut x, mut y) = at(side, offset);
                        if mirror {
                            x = 1. - x;
                        }
                        for _ in 0..rotate / 90 {
                            (x, y) = (1. - y, x);
                        }
                        let (turned, o) = orientation.turn(side, offset);
                        // The turned port is on the side it names, at the point the square turned it to.
                        let (tx, ty) = at(turned, o);
                        assert!(
                            (tx - x).abs() < 1e-12 && (ty - y).abs() < 1e-12,
                            "{orientation:?} {side:?} {offset}: {turned:?} {o}"
                        );
                    }
                }
            }
        }
        // Mirror leaves top and bottom ports on their side and flips their offset; two turns of 180 are the identity.
        let m = NodeOrientation {
            rotate: 0,
            mirror: true,
        };
        assert_eq!(m.turn(PortSide::Top, 0.25), (PortSide::Top, 0.75));
        assert_eq!(m.turn(PortSide::Bottom, 0.25), (PortSide::Bottom, 0.75));
        assert_eq!(m.turn(PortSide::Left, 0.25), (PortSide::Right, 0.25));
    }

    #[test]
    fn reversed_orientations_are_the_mirror_of_the_forward_ones() {
        assert!(Orientation::Rl.reversed() && !Orientation::Rl.vertical());
        assert!(Orientation::Bt.reversed() && Orientation::Bt.vertical());
        assert!(!Orientation::Lr.reversed() && !Orientation::Tb.reversed());
    }
}

#[cfg(test)]
mod routing_constraint_tests {
    use super::*;

    fn graph(json: &str) -> Graph {
        serde_json::from_str(json).unwrap()
    }

    const NESTED: &str = r#"{"nodes":[
        {"id":"root","kind":"group","label":"R","parentId":null},
        {"id":"box","kind":"group","label":"B","parentId":"root"},
        {"id":"a","kind":"node","label":"A","parentId":"box"},
        {"id":"b","kind":"node","label":"B","parentId":"box"},
        {"id":"c","kind":"node","label":"C","parentId":"root"}],
        "edges":[{"id":"ab","kind":"flow","source":"a","target":"b"},{"id":"ac","kind":"flow","source":"a","target":"c"}],
        "defaultRouting":"straight",
        "containerRouting":{"box":"orthogonal"}}"#;

    /// An edge is drawn in the deepest container that holds both endpoints; an edge from a container to its own child is
    /// drawn in the container's parent.
    #[test]
    fn an_edge_is_drawn_in_the_deepest_common_container() {
        let g = graph(NESTED);
        assert_eq!(g.edge_area("a", "b").as_deref(), Some("box"));
        assert_eq!(g.edge_area("a", "c").as_deref(), Some("root"));
        assert_eq!(g.edge_area("box", "a").as_deref(), Some("root"));
    }

    /// An explicit root `orthogonal` is a declaration: it is written, and it stays declared after a round trip.
    #[test]
    fn an_explicit_default_style_survives_a_round_trip() {
        let g = graph(
            r#"{"nodes":[{"id":"a","kind":"node","label":"A","parentId":null}],"edges":[],"defaultRouting":"orthogonal"}"#,
        );
        assert_eq!(
            g.default_routing,
            Some(RoutingConstraint::Fixed(RoutingStyle::Orthogonal))
        );
        let text = serde_json::to_string(&g).unwrap();
        assert!(text.contains("\"defaultRouting\":\"orthogonal\""), "{text}");
        let back: Graph = serde_json::from_str(&text).unwrap();
        assert_eq!(back.default_routing, g.default_routing);
    }

    /// A document that declares nothing writes nothing; a missing root entry stays missing.
    #[test]
    fn omission_remains_omission() {
        let plain =
            graph(r#"{"nodes":[{"id":"a","kind":"node","label":"A","parentId":null}],"edges":[]}"#);
        assert_eq!(plain.default_routing, None);
        let text = serde_json::to_string(&plain).unwrap();
        assert!(!text.contains("Routing"), "{text}");
    }

    /// A container inherits the nearest authored routing; a container's own entry overrides; nothing authored is `None`.
    #[test]
    fn containers_inherit_the_nearest_authored_routing() {
        let g = graph(NESTED);
        assert_eq!(
            g.routing_constraint(Some("box")),
            Some(RoutingConstraint::Fixed(RoutingStyle::Orthogonal))
        );
        assert_eq!(
            g.routing_constraint(Some("other")),
            Some(RoutingConstraint::Fixed(RoutingStyle::Straight))
        );
        assert_eq!(
            g.routing_constraint(None),
            Some(RoutingConstraint::Fixed(RoutingStyle::Straight))
        );
        let bare = graph(
            r#"{"nodes":[{"id":"g","kind":"group","label":"G","parentId":null},{"id":"a","kind":"node","label":"A","parentId":"g"}],"edges":[]}"#,
        );
        assert_eq!(bare.routing_constraint(Some("g")), None);
    }

    /// Malformed values are refused by the parser: unknown names, empty and repeated lists.
    #[test]
    fn malformed_routing_values_are_refused() {
        assert!(parse_routing(&serde_json::json!("zigzag")).is_err());
        assert!(parse_routing(&serde_json::json!([])).is_err());
        assert!(parse_routing(&serde_json::json!(["straight", "straight"])).is_err());
    }

    /// Admission: a fixed style admits only itself, auto admits all, a list its members.
    #[test]
    fn admission_follows_the_form() {
        assert!(RoutingConstraint::Fixed(RoutingStyle::Orthogonal).admits(RoutingStyle::Orthogonal));
        assert!(!RoutingConstraint::Fixed(RoutingStyle::Orthogonal).admits(RoutingStyle::Straight));
        assert!(RoutingConstraint::Auto.admits(RoutingStyle::Straight));
        assert!(
            RoutingConstraint::Allowed(vec![RoutingStyle::Straight, RoutingStyle::Orthogonal])
                .admits(RoutingStyle::Straight)
        );
    }
}

#[cfg(test)]
mod container_sizing_tests {
    use super::*;

    fn content(width: f64, height: f64) -> NodeSize {
        NodeSize { width, height }
    }

    #[test]
    fn default_options_do_not_store_container_sizing() {
        let value = serde_json::to_value(LayoutOptions::default()).unwrap();
        assert!(value.get("containerSizing").is_none(), "{value}");
    }

    #[test]
    fn vpsc_overlap_removal_is_opt_in_and_round_trips() {
        let defaults = serde_json::to_value(LayoutOptions::default()).unwrap();
        assert!(defaults.get("vpscOverlapRemoval").is_none(), "{defaults}");

        let options: LayoutOptions =
            serde_json::from_value(serde_json::json!({"vpscOverlapRemoval": true})).unwrap();
        assert!(options.vpsc_overlap_removal);
        assert_eq!(
            serde_json::to_value(options).unwrap()["vpscOverlapRemoval"],
            true
        );
    }

    #[test]
    fn order_seed_is_omitted_at_zero_and_round_trips() {
        let defaults = serde_json::to_value(LayoutOptions::default()).unwrap();
        assert!(defaults.get("orderSeed").is_none(), "{defaults}");
        let options: LayoutOptions =
            serde_json::from_value(serde_json::json!({"orderSeed": 3})).unwrap();
        assert_eq!(options.order_seed, 3);
        assert_eq!(serde_json::to_value(options).unwrap()["orderSeed"], 3);
    }

    #[test]
    fn size_aware_stress_is_opt_in_and_round_trips() {
        let defaults = serde_json::to_value(LayoutOptions::default()).unwrap();
        assert!(defaults.get("sizeAwareStress").is_none(), "{defaults}");
        let options: LayoutOptions =
            serde_json::from_value(serde_json::json!({"sizeAwareStress": true})).unwrap();
        assert!(options.size_aware_stress);
        assert_eq!(
            serde_json::to_value(options).unwrap()["sizeAwareStress"],
            true
        );
    }

    #[test]
    fn octilinear_compact_and_links_are_opt_in_and_round_trip() {
        let defaults = serde_json::to_value(LayoutOptions::default()).unwrap();
        assert!(defaults.get("octilinearCompact").is_none(), "{defaults}");
        assert!(defaults.get("octilinearLinks").is_none(), "{defaults}");
        let options: LayoutOptions = serde_json::from_value(
            serde_json::json!({"octilinearCompact": true, "octilinearLinks": true}),
        )
        .unwrap();
        assert!(options.octilinear_compact && options.octilinear_links);
        let written = serde_json::to_value(options).unwrap();
        assert_eq!(written["octilinearCompact"], true);
        assert_eq!(written["octilinearLinks"], true);
    }

    #[test]
    fn octilinear_refine_is_opt_in_and_round_trips() {
        let defaults = serde_json::to_value(LayoutOptions::default()).unwrap();
        assert!(defaults.get("octilinearRefine").is_none(), "{defaults}");
        let options: LayoutOptions =
            serde_json::from_value(serde_json::json!({"octilinearRefine": true})).unwrap();
        assert!(options.octilinear_refine);
        assert_eq!(
            serde_json::to_value(options).unwrap()["octilinearRefine"],
            true
        );
    }

    #[test]
    fn octilinear_aspect_is_opt_in_and_round_trips() {
        let defaults = serde_json::to_value(LayoutOptions::default()).unwrap();
        assert!(defaults.get("octilinearAspect").is_none(), "{defaults}");
        let options: LayoutOptions =
            serde_json::from_value(serde_json::json!({"octilinearAspect": 2.0})).unwrap();
        assert_eq!(options.octilinear_aspect, 2.);
        assert_eq!(
            serde_json::to_value(options).unwrap()["octilinearAspect"],
            2.
        );
    }

    #[test]
    fn scalable_stress_is_opt_in_and_round_trips() {
        let defaults = serde_json::to_value(LayoutOptions::default()).unwrap();
        assert!(defaults.get("scalableStress").is_none(), "{defaults}");
        let options: LayoutOptions =
            serde_json::from_value(serde_json::json!({"scalableStress": true})).unwrap();
        assert!(options.scalable_stress);
        assert_eq!(
            serde_json::to_value(options).unwrap()["scalableStress"],
            true
        );
    }

    #[test]
    fn sparse_stress_is_opt_in_and_round_trips() {
        let defaults = serde_json::to_value(LayoutOptions::default()).unwrap();
        assert!(defaults.get("sparseStress").is_none(), "{defaults}");

        let options: LayoutOptions =
            serde_json::from_value(serde_json::json!({"sparseStress": true})).unwrap();
        assert!(options.sparse_stress);
        assert_eq!(serde_json::to_value(options).unwrap()["sparseStress"], true);
    }

    #[test]
    fn a_stored_minimum_round_trips_per_axis() {
        let json = r#"{"width":{"min":240},"height":{"fixed":300}}"#;
        let sizing: ContainerSizing = serde_json::from_str(json).unwrap();
        assert_eq!(sizing.width, Some(AxisSize::Min(240.)));
        assert_eq!(sizing.height, Some(AxisSize::Fixed(300.)));
        assert_eq!(
            serde_json::to_value(&sizing).unwrap(),
            serde_json::json!({"width": {"min": 240.}, "height": {"fixed": 300.}})
        );
    }

    #[test]
    fn an_absent_axis_follows_its_content() {
        let sizing = ContainerSizing {
            width: Some(AxisSize::Min(240.)),
            height: None,
        };
        let (extent, conflict) = container_extent(Some(&sizing), content(100., 80.));
        assert_eq!((extent.width, extent.height, conflict), (240., 80., false));
    }

    #[test]
    fn a_minimum_grows_but_never_shrinks_the_container() {
        let min = ContainerSizing {
            width: Some(AxisSize::Min(150.)),
            height: Some(AxisSize::Min(50.)),
        };
        let (grown, conflict) = container_extent(Some(&min), content(100., 80.));
        assert_eq!((grown.width, grown.height, conflict), (150., 80., false));
    }

    #[test]
    fn a_fixed_extent_is_kept_and_a_small_one_is_a_conflict() {
        let fixed = ContainerSizing {
            width: Some(AxisSize::Fixed(150.)),
            height: Some(AxisSize::Fixed(50.)),
        };
        let (extent, conflict) = container_extent(Some(&fixed), content(100., 80.));
        assert_eq!((extent.width, extent.height), (150., 50.));
        assert!(conflict, "the height is below the content");
        let (fits, no_conflict) = container_extent(Some(&fixed), content(100., 40.));
        assert_eq!((fits.width, fits.height, no_conflict), (150., 50., false));
    }

    #[test]
    fn invalid_sizes_are_rejected_and_content_entries_are_dropped() {
        for bad in [0., -1., f64::INFINITY, f64::NAN] {
            let sizing = ContainerSizing {
                width: Some(AxisSize::Min(bad)),
                height: None,
            };
            assert!(sizing.validate().is_err(), "{bad} must be rejected");
        }
        let mut options = LayoutOptions::default();
        options
            .container_sizing
            .insert("content".into(), ContainerSizing::default());
        options.container_sizing.insert(
            "fixed".into(),
            ContainerSizing {
                width: Some(AxisSize::Fixed(10.)),
                height: None,
            },
        );
        options.normalize_container_sizing();
        assert_eq!(
            options.container_sizing.keys().collect::<Vec<_>>(),
            vec!["fixed"]
        );
        assert!(options.validate_container_sizing().is_ok());
    }
}

#[cfg(test)]
mod eligibility_tests {
    use super::*;

    fn issue(kind: &str, node_ids: &[&str]) -> GeometryIssue {
        GeometryIssue {
            kind: kind.into(),
            node_ids: node_ids.iter().map(|id| id.to_string()).collect(),
            message: String::new(),
        }
    }

    #[test]
    fn overlaps_inside_a_conflicted_fixed_container_are_authored_and_others_are_not() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let graph: Graph = serde_json::from_str(
            &std::fs::read_to_string(root.join("examples/fixtures/structure/nested.json")).unwrap(),
        )
        .unwrap();
        // `inner` holds `a` and `b`; `m` is its sibling in `outer`.
        let sizing = BTreeMap::from([(
            "inner".to_string(),
            ContainerSizing {
                width: Some(AxisSize::Fixed(20.)),
                height: None,
            },
        )]);
        let conflict = issue("container-fixed-below-content", &["inner"]);
        // A child of the small box is pushed out of it and overlaps its neighbour: a consequence of the fixed size.
        assert!(!is_ineligible_geometry(
            &[conflict.clone(), issue("node_overlap", &["m", "a"])],
            &graph,
            &sizing,
        ));
        // Two nodes outside the conflicted container are not.
        assert!(is_ineligible_geometry(
            &[conflict, issue("node_overlap", &["x", "y"])],
            &graph,
            &sizing,
        ));
        // Without any authored conflict, every issue makes the layout ineligible.
        assert!(is_ineligible_geometry(
            &[issue("node_overlap", &["m", "a"])],
            &graph,
            &BTreeMap::new(),
        ));
    }
}

#[cfg(test)]
mod validate_tests {
    use super::*;

    /// The containment check as first written: a full walk to the top from every node.
    fn reference(graph: &Graph) -> Result<(), String> {
        let nodes: BTreeMap<&str, &Node> = graph.nodes.iter().map(|n| (n.id.as_str(), n)).collect();
        for n in &graph.nodes {
            let mut seen = BTreeSet::from([n.id.as_str()]);
            let mut parent = n.parent_id.as_deref();
            while let Some(id) = parent {
                if !seen.insert(id) {
                    return Err(format!("Containment cycle: {id}"));
                }
                parent = nodes
                    .get(id)
                    .ok_or_else(|| format!("Missing parent: {id}"))?
                    .parent_id
                    .as_deref();
            }
        }
        Ok(())
    }

    /// What `validate_resolved` finds makes the index `GraphIndex::of` builds, with and without the edges that have no target
    /// (dropped after validation, as `resolved_source` does), and the table answers as the map does.
    #[test]
    fn resolved_positions_make_the_same_index_as_building_it() {
        let value = serde_json::json!({
            "nodes": [
                {"id": "a", "kind": "k", "label": "a", "parentId": null},
                {"id": "b", "kind": "k", "label": "b", "parentId": "a"},
                {"id": "c", "kind": "k", "label": "c", "parentId": "b"},
                {"id": "d", "kind": "k", "label": "d", "parentId": null}
            ],
            "edges": [
                {"id": "e1", "kind": "k", "source": "c", "target": "d"},
                {"id": "e2", "kind": "k", "source": "a", "target": null},
                {"id": "e3", "kind": "k", "source": "d", "target": "d"},
                {"id": "e4", "kind": "k", "source": "b", "target": "a"}
            ]
        });
        let whole: Graph = serde_json::from_value(value.clone()).unwrap();
        let mut resolved_only = whole.clone();
        resolved_only.edges.retain(|e| e.target.is_some());
        for graph in [whole, resolved_only] {
            let found = {
                // Validated with the unresolved edge, as an import does, then the graph without it.
                let mut with: Graph = serde_json::from_value(value.clone()).unwrap();
                with.nodes = graph.nodes.clone();
                let found = validate_resolved(&with).unwrap();
                // (#528) The table of the edge ids that validation built is the list's, by position.
                for (at, e) in with.edges.iter().enumerate() {
                    assert_eq!(
                        found.edge_table.get(&e.id, |p| with.edges[p].id.as_str()),
                        Some(at)
                    );
                }
                assert_eq!(
                    found.edge_table.get("e9", |p| with.edges[p].id.as_str()),
                    None
                );
                found
            };
            let graph = std::sync::Arc::new(graph);
            let made = GraphIndex::resolved(graph.clone(), found);
            let built = GraphIndex::of(&graph);
            assert_eq!(made.parent, built.parent);
            assert_eq!(made.container, built.container);
            assert_eq!(made.ends, built.ends);
            for n in &graph.nodes {
                assert_eq!(made.node.get(&n.id), built.node.get(&n.id));
            }
            assert_eq!(made.node.get("zzz"), None);
            assert_eq!(
                made.node.values().collect::<Vec<_>>(),
                built.node.values().collect::<Vec<_>>()
            );
        }
    }

    fn graph(parents: &[(&str, Option<&str>)]) -> Graph {
        let nodes: Vec<serde_json::Value> = parents
            .iter()
            .map(|(id, p)| serde_json::json!({"id": id, "kind": "k", "label": id, "parentId": p}))
            .collect();
        serde_json::from_value(serde_json::json!({"nodes": nodes, "edges": []})).unwrap()
    }

    #[test]
    fn the_linear_containment_check_gives_the_errors_of_the_full_walk() {
        let cases: Vec<Vec<(&str, Option<&str>)>> = vec![
            vec![("a", None), ("b", Some("a")), ("c", Some("b"))],
            vec![("a", Some("b")), ("b", Some("a"))],
            vec![
                ("x", None),
                ("c", Some("b")),
                ("a", Some("c")),
                ("b", Some("a")),
            ],
            vec![("a", None), ("b", Some("a")), ("c", Some("missing"))],
            vec![
                ("a", None),
                ("d", Some("c")),
                ("c", Some("b")),
                ("b", Some("a")),
                ("e", Some("e")),
            ],
            vec![
                ("a", Some("b")),
                ("b", Some("c")),
                ("c", Some("d")),
                ("d", Some("b")),
            ],
            vec![
                ("r", None),
                ("s", Some("r")),
                ("t", Some("s")),
                ("u", Some("t")),
                ("v", Some("nope")),
            ],
        ];
        for parents in cases {
            let g = graph(&parents);
            assert_eq!(validate(&g), reference(&g), "{parents:?}");
        }
    }
}

/// The ordered-map `validate` of 0.11 as an oracle (#262) against the one on interned ids, on seeded random graphs that
/// break every rule: the same result and the same message.
#[cfg(test)]
mod validate_oracle_tests {
    use super::*;

    fn old_validate(graph: &Graph) -> Result<(), String> {
        let mut nodes = BTreeMap::new();
        for n in &graph.nodes {
            if n.id.is_empty() || nodes.insert(n.id.as_str(), n).is_some() {
                return Err("Empty or duplicate node ID".into());
            }
        }
        // Every node's walk to the top: it stops at a node whose own walk ended well already, so the whole check is linear. The
        // first node (in order) whose walk fails gives the error, the same as a full walk from each node would.
        let mut good: BTreeSet<&str> = BTreeSet::new();
        for n in &graph.nodes {
            let mut seen = BTreeSet::from([n.id.as_str()]);
            let mut parent = n.parent_id.as_deref();
            while let Some(id) = parent {
                if good.contains(id) {
                    break;
                }
                if !seen.insert(id) {
                    return Err(format!("Containment cycle: {id}"));
                }
                parent = nodes
                    .get(id)
                    .ok_or_else(|| format!("Missing parent: {id}"))?
                    .parent_id
                    .as_deref();
            }
            good.extend(seen);
        }
        graph.memberships.validate()?;
        let mut edges = BTreeSet::new();
        for e in &graph.edges {
            if !edges.insert(&e.id) {
                return Err(format!("Duplicate edge: {}", e.id));
            }
            if e.weight == Some(0) {
                return Err(format!("Edge weight must be at least 1: {}", e.id));
            }
            if !nodes.contains_key(e.source.as_str()) {
                return Err(format!("Missing source: {}", e.id));
            }
            if let Some(t) = &e.target {
                if !nodes.contains_key(t.as_str()) {
                    return Err(format!("Missing target: {}", e.id));
                }
            }
        }
        let mut ports = BTreeMap::new();
        for port in &graph.ports {
            if port.id.is_empty() || ports.insert(port.id.as_str(), port).is_some() {
                return Err("Duplicate or empty port ID".into());
            }
            if !nodes.contains_key(port.node_id.as_str())
                || !port.offset.is_finite()
                || !(0.0..=1.0).contains(&port.offset)
            {
                return Err(format!("Invalid port: {}", port.id));
            }
        }
        let mut bindings = BTreeSet::new();
        // Edge ids are unique here (checked above), so a map finds the edge a search would.
        let by_id: BTreeMap<&str, &Edge> = if graph.edge_ports.is_empty() {
            BTreeMap::new()
        } else {
            graph.edges.iter().map(|e| (e.id.as_str(), e)).collect()
        };
        for binding in &graph.edge_ports {
            if !bindings.insert(&binding.edge_id) {
                return Err("Duplicate edge port binding".into());
            }
            let edge = *by_id
                .get(binding.edge_id.as_str())
                .ok_or("Port binding references unknown edge")?;
            for (id, node) in [
                (binding.source_port.as_ref(), Some(&edge.source)),
                (binding.target_port.as_ref(), edge.target.as_ref()),
            ] {
                if let Some(id) = id {
                    let port = ports.get(id.as_str()).ok_or("Unknown endpoint port")?;
                    if Some(&port.node_id) != node {
                        return Err("Port belongs to another node".into());
                    }
                }
            }
        }
        Ok(())
    }

    struct Lcg(u64);
    impl Lcg {
        fn next(&mut self, n: usize) -> usize {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((self.0 >> 33) as usize) % n
        }
    }

    fn random_graph(rng: &mut Lcg) -> Graph {
        let n = 1 + rng.next(12);
        // Ids from a small pool, so that repeats, missing ends and cycles are frequent; an empty id sometimes.
        let id = |rng: &mut Lcg, pool: usize| -> String {
            if rng.next(60) == 0 {
                String::new()
            } else {
                format!("n{}", rng.next(pool))
            }
        };
        let nodes: Vec<serde_json::Value> = (0..n)
            .map(|i| {
                let own = if rng.next(25) == 0 {
                    id(rng, n + 2)
                } else {
                    format!("n{i}")
                };
                let parent = match rng.next(4) {
                    0 => Some(id(rng, n + 3)),
                    1 => Some(format!("n{}", rng.next(n))),
                    _ => None,
                };
                serde_json::json!({"id": own, "kind": "k", "label": "l", "parentId": parent})
            })
            .collect();
        let m = rng.next(10);
        let edges: Vec<serde_json::Value> = (0..m)
            .map(|k| {
                let eid = if rng.next(12) == 0 { format!("e{}", rng.next(m)) } else { format!("e{k}") };
                let weight = if rng.next(15) == 0 { Some(0) } else { None };
                let source = id(rng, n + 2);
                let target = if rng.next(5) == 0 { None } else { Some(id(rng, n + 2)) };
                serde_json::json!({"id": eid, "kind": "e", "source": source, "target": target, "weight": weight})
            })
            .collect();
        let p = rng.next(4);
        let ports: Vec<serde_json::Value> = (0..p)
            .map(|k| {
                let pid = if rng.next(10) == 0 { format!("p{}", rng.next(p)) } else { format!("p{k}") };
                let offset = [0.5, 0.0, 1.0, 1.5, -0.1][rng.next(5)];
                serde_json::json!({"id": pid, "nodeId": id(rng, n + 2), "side": "left", "offset": offset})
            })
            .collect();
        let b = rng.next(4);
        let bindings: Vec<serde_json::Value> = (0..b)
            .map(|_| {
                let port =
                    |rng: &mut Lcg| (rng.next(2) == 0).then(|| format!("p{}", rng.next(p + 1)));
                serde_json::json!({
                    "edgeId": format!("e{}", rng.next(m + 1)),
                    "sourcePort": port(rng),
                    "targetPort": port(rng)
                })
            })
            .collect();
        serde_json::from_value(serde_json::json!({
            "nodes": nodes, "edges": edges, "ports": ports, "edgePorts": bindings
        }))
        .unwrap()
    }

    #[test]
    fn validate_on_interned_ids_gives_the_results_of_the_ordered_maps() {
        let mut rng = Lcg(262);
        let (mut ok, mut messages) = (0, std::collections::BTreeSet::new());
        for _ in 0..20_000 {
            let g = random_graph(&mut rng);
            let (new, old) = (validate(&g), old_validate(&g));
            assert_eq!(new, old, "{}", serde_json::to_string(&g).unwrap());
            match new {
                Ok(()) => ok += 1,
                Err(e) => {
                    messages.insert(e.split(':').next().unwrap().to_string());
                }
            }
        }
        // Every kind of refusal came up, and some graphs are valid.
        assert!(ok > 0 && messages.len() >= 10, "{ok} valid, {messages:?}");
    }
}

/// Provisional (#349): the whole graph after a view edit changed the selection's graph from `before` to `after` (a shape, a
/// port, a direction, a local node): the same changes, by id, in the order an unbounded session's graph would have (a changed
/// entry stays where it was, a removed one goes, a new one comes last), and `after`'s other fields. The sets it builds are
/// the selection's, not the whole graph's; the lists are copied once (the whole graph is shared with the snapshot it came from).
pub fn follow_source(before: &Graph, after: &Graph, full: &Graph) -> Graph {
    use std::collections::HashMap;
    let mut out = after.shell();
    // Nodes.
    let was: HashMap<&str, &Node> = before.nodes.iter().map(|n| (n.id.as_str(), n)).collect();
    let now: HashMap<&str, &Node> = after.nodes.iter().map(|n| (n.id.as_str(), n)).collect();
    out.nodes = Vec::with_capacity(full.nodes.len()).into();
    for n in &full.nodes {
        match (was.get(n.id.as_str()), now.get(n.id.as_str())) {
            (Some(_), None) => {}
            (Some(b), Some(a)) if a != b => out.nodes.push((*a).clone()),
            _ => out.nodes.push(n.clone()),
        }
    }
    out.nodes.extend(
        after
            .nodes
            .iter()
            .filter(|n| !was.contains_key(n.id.as_str()))
            .cloned(),
    );
    // Ports, by id: a port the selection dropped goes, one it changed stays in place, a new one comes last.
    let was_ports: HashMap<&str, &Port> = before.ports.iter().map(|p| (p.id.as_str(), p)).collect();
    let now_ports: HashMap<&str, &Port> = after.ports.iter().map(|p| (p.id.as_str(), p)).collect();
    out.ports = Vec::with_capacity(full.ports.len());
    for p in &full.ports {
        match (was_ports.get(p.id.as_str()), now_ports.get(p.id.as_str())) {
            (Some(_), None) => {}
            (Some(b), Some(a)) if a != b => out.ports.push((*a).clone()),
            _ => out.ports.push(p.clone()),
        }
    }
    out.ports.extend(
        after
            .ports
            .iter()
            .filter(|p| !was_ports.contains_key(p.id.as_str()))
            .cloned(),
    );
    // Edges.
    let was_edges: HashMap<&str, &Edge> = before.edges.iter().map(|e| (e.id.as_str(), e)).collect();
    let now_edges: HashMap<&str, &Edge> = after.edges.iter().map(|e| (e.id.as_str(), e)).collect();
    let mut edges: Vec<Edge> = Vec::with_capacity(full.edges.len());
    for e in full.edges.iter() {
        match (was_edges.get(e.id.as_str()), now_edges.get(e.id.as_str())) {
            (Some(_), None) => {}
            (Some(b), Some(a)) if a != b => edges.push((*a).clone()),
            _ => edges.push(e.clone()),
        }
    }
    edges.extend(
        after
            .edges
            .iter()
            .filter(|e| !was_edges.contains_key(e.id.as_str()))
            .cloned(),
    );
    out.edges = edges.into();
    // Edge ports, by edge id.
    let was_bind: HashMap<&str, &EdgePorts> = before
        .edge_ports
        .iter()
        .map(|b| (b.edge_id.as_str(), b))
        .collect();
    let now_bind: HashMap<&str, &EdgePorts> = after
        .edge_ports
        .iter()
        .map(|b| (b.edge_id.as_str(), b))
        .collect();
    out.edge_ports = Vec::with_capacity(full.edge_ports.len());
    for b in &full.edge_ports {
        match (
            was_bind.get(b.edge_id.as_str()),
            now_bind.get(b.edge_id.as_str()),
        ) {
            (Some(_), None) => {}
            (Some(x), Some(a)) if a != x => out.edge_ports.push((*a).clone()),
            _ => out.edge_ports.push(b.clone()),
        }
    }
    out.edge_ports.extend(
        after
            .edge_ports
            .iter()
            .filter(|b| !was_bind.contains_key(b.edge_id.as_str()))
            .cloned(),
    );
    out
}
