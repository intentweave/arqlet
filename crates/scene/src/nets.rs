//! Provisional (#770): the nets of a scene. A net is the set of edges that leave one source port and are drawn on a shared
//! trunk (`LayoutOptions::trunks`): its drawing is a tree, a trunk from the port to where the first edges part, branches from
//! junction to junction or to an edge's end, and the junction points. The tree is read from the edges' drawn routes, so it
//! is exactly what is drawn; each route stays as it is, and a net adds how the routes share their lines.

use crate::scene::SceneRoute;
use arqlet_model::StableSort;
use arqlet_model::{Bus, Graph, Point};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

const EPS: f64 = 1e-6;

/// One net of a scene (`Scene::nets`): the tree the routes of its edges draw.
#[derive(Clone, Debug, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct SceneNet {
    /// The net's id, as the bus it is (`net:<source>` or `net:<source>:<port>`; an explicit bus keeps its id).
    pub id: String,
    pub source: String,
    /// The explicit source port the edges leave by; omitted when they leave the node's implicit output.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub port: Option<String>,
    /// Provisional (#1018, `trunks: "targetPort"` or `"ports"`): the net is a fan into one target port. `source` then names the
    /// target node all its edges enter, `port` its explicit target port, and `trunk` and the branches run from there outward,
    /// against the edges' direction (the trunk followed by an edge's branches is its route read backward). Omitted when false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub fan_in: bool,
    /// The line every edge of the net shares: from the port to the first junction (a single point when the edges part
    /// at the port itself).
    pub trunk: Vec<Point>,
    /// The rest of the tree, each piece from a junction to the next junction or to the end of an edge.
    pub branches: Vec<SceneBranch>,
    /// The points where the tree divides, as coordinates (a renderer marks them as dots); also in `Scene::junctions`.
    pub junctions: Vec<Point>,
    /// For every edge of the net, its branches in order from the trunk to its end. The trunk followed by these is the
    /// edge's own route.
    pub edges: Vec<SceneNetEdge>,
}

/// One branch of a net: a polyline between two junctions, or from a junction to the end of an edge.
#[derive(Clone, Debug, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct SceneBranch {
    pub points: Vec<Point>,
    /// The edges whose routes run over this branch (several for a branch that divides again).
    pub edges: Vec<String>,
}

/// Which branches of a net belong to one edge (`SceneNet::edges`): indices into `SceneNet::branches`.
#[derive(Clone, Debug, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct SceneNetEdge {
    pub edge: String,
    pub branches: Vec<usize>,
}

/// Provisional (#1137): the edges of `nets` that run away from their target's row and back although a way straight on was free.
/// An edge counts when it runs on ahead (its first segment and its ends lie the same way along the axis of that segment, so
/// it is no feedback edge, which goes round by nature), its way across that axis is longer than the distance across, and
/// one of three ways without that excess (an L either way, or a Z across the middle) passes no leaf node but its two ends.
/// The edge must share a line with another edge of its net, and run away on a line of its own after that. An edge counts once.
pub(crate) fn junction_detours(
    nets: &[SceneNet],
    nodes: &[crate::scene::SceneNode],
    routes: &[SceneRoute],
) -> usize {
    let ends: BTreeMap<&str, (&str, &str)> = routes
        .iter()
        .map(|r| (r.id.as_str(), (r.source.as_str(), r.target.as_str())))
        .collect();
    let mut counted: BTreeSet<&str> = BTreeSet::new();
    for (n, e) in nets
        .iter()
        .flat_map(|n| n.edges.iter().map(move |e| (n, e)))
    {
        let mut path: Vec<&Point> = n.trunk.iter().collect();
        for &b in &e.branches {
            path.extend(n.branches[b].points.iter());
        }
        path.dedup_by(|a, b| (a.x - b.x).abs() < EPS && (a.y - b.y).abs() < EPS);
        let (Some(first), Some(last)) = (path.first(), path.last()) else {
            continue;
        };
        let Some(step) = path
            .windows(2)
            .find(|w| (w[0].x - w[1].x).abs() > EPS || (w[0].y - w[1].y).abs() > EPS)
        else {
            continue;
        };
        let along_x = (step[0].x - step[1].x).abs() > (step[0].y - step[1].y).abs();
        // The point of a coordinate pair (along the flow, across it).
        let at = |a: f64, c: f64| {
            if along_x {
                Point { x: a, y: c }
            } else {
                Point { x: c, y: a }
            }
        };
        let (along, across): (fn(&Point) -> f64, fn(&Point) -> f64) = if along_x {
            (|p| p.x, |p| p.y)
        } else {
            (|p| p.y, |p| p.x)
        };
        let forward = (along(step[1]) - along(step[0])) * (along(last) - along(first)) > 0.;
        let run: f64 = path
            .windows(2)
            .map(|w| (across(w[0]) - across(w[1])).abs())
            .sum();
        if !forward || run <= (across(first) - across(last)).abs() + EPS {
            continue;
        }
        // The net's part in it: the edge shares a line with another edge of its net, and runs away from the target's row on
        // a line of its own after that (a branch that leaves its junction the wrong way).
        let mut lines: Vec<(bool, &[Point])> = Vec::new();
        if n.edges.len() > 1 && n.trunk.len() > 1 {
            lines.push((true, &n.trunk));
        }
        lines.extend(e.branches.iter().map(|&b| {
            let b = &n.branches[b];
            (b.edges.len() > 1, b.points.as_slice())
        }));
        let Some(joined) = lines.iter().position(|l| l.0) else {
            continue;
        };
        let away = lines[joined..].iter().filter(|l| !l.0).any(|(_, line)| {
            line.windows(2).any(|w| {
                let (from, by) = (across(&w[0]), across(&w[1]) - across(&w[0]));
                by.abs() > EPS && by * (across(last) - from) < 0.
            })
        });
        if !away {
            continue;
        }
        let Some(&(from, to)) = ends.get(e.edge.as_str()) else {
            continue;
        };
        let (a0, a1, c0, c1) = (along(first), along(last), across(first), across(last));
        let mid = (a0 + a1) / 2.;
        let free = [
            [at(a0, c0), at(a1, c0), at(a1, c1)],
            [at(a0, c0), at(a0, c1), at(a1, c1)],
            [at(a0, c0), at(mid, c0), at(mid, c1)],
        ]
        .iter()
        .enumerate()
        .any(|(k, way)| {
            let mut way = way.to_vec();
            if k == 2 {
                way.push(at(a1, c1));
            }
            way.windows(2).all(|w| {
                !nodes.iter().any(|node| {
                    let r = &node.bounds;
                    !node.container
                        && node.node.id != from
                        && node.node.id != to
                        && w[0].x.max(w[1].x) > r.x + 1.
                        && w[0].x.min(w[1].x) < r.x + r.width - 1.
                        && w[0].y.max(w[1].y) > r.y + 1.
                        && w[0].y.min(w[1].y) < r.y + r.height - 1.
                })
            })
        });
        if free {
            counted.insert(e.edge.as_str());
        }
    }
    counted.len()
}

type Key = (i64, i64);

fn key(p: &Point) -> Key {
    ((p.x * 1000.).round() as i64, (p.y * 1000.).round() as i64)
}

/// The nets of `buses` drawn in `routes` (before any bridges or rounded corners): those with at least two edges whose routes
/// start at one point and carry no sampled corners. Of a bus whose members partly kept their own routes, the largest group
/// that starts at one point is the net; a bus whose edges were all drawn apart is not a net.
pub(crate) fn nets_of(graph: &Graph, buses: &[Bus], routes: &[SceneRoute]) -> Vec<SceneNet> {
    let ports: BTreeMap<&str, &str> = graph
        .edge_ports
        .iter()
        .filter_map(|p| Some((p.edge_id.as_str(), p.source_port.as_deref()?)))
        .collect();
    let target_ports: BTreeMap<&str, &str> = graph
        .edge_ports
        .iter()
        .filter_map(|p| Some((p.edge_id.as_str(), p.target_port.as_deref()?)))
        .collect();
    let at: BTreeMap<&str, usize> = routes
        .iter()
        .enumerate()
        .map(|(i, r)| (r.id.as_str(), i))
        .collect();
    let mut out = Vec::new();
    for bus in buses.iter().filter(|b| b.taps.is_empty()) {
        let mut found: Vec<usize> = bus
            .edges
            .iter()
            .filter_map(|e| at.get(e.as_str()).copied())
            .filter(|&i| routes[i].points.len() >= 2 && !routes[i].rounded)
            .collect();
        found.sort_unstable();
        // A fan into a target port (#1018) is read from the target outward: its routes reversed.
        let fan_in = bus.id.starts_with("netin:");
        let reversed: Vec<SceneRoute> = if fan_in {
            found
                .iter()
                .map(|&i| {
                    let mut r = routes[i].clone();
                    r.points.reverse();
                    r
                })
                .collect()
        } else {
            Vec::new()
        };
        let read: Vec<&SceneRoute> = if fan_in {
            reversed.iter().collect()
        } else {
            found.iter().map(|&i| &routes[i]).collect()
        };
        // The members that start at one point of one source: the most numerous such group, the first among equals.
        let mut groups: Vec<((&str, Key), Vec<&SceneRoute>)> = Vec::new();
        for &r in &read {
            let anchor = if fan_in {
                r.target.as_str()
            } else {
                r.source.as_str()
            };
            let k = (anchor, key(&r.points[0]));
            match groups.iter_mut().find(|g| g.0 == k) {
                Some(g) => g.1.push(r),
                None => groups.push((k, vec![r])),
            }
        }
        let mut best: Option<&Vec<&SceneRoute>> = None;
        for g in &groups {
            if best.map_or(true, |b| g.1.len() > b.len()) {
                best = Some(&g.1);
            }
        }
        let Some(members) = best.filter(|m| m.len() >= 2) else {
            continue;
        };
        let first = members[0];
        let (anchor, port) = if fan_in {
            (&first.target, target_ports.get(first.id.as_str()))
        } else {
            (&first.source, ports.get(first.id.as_str()))
        };
        if let Some(mut net) = tree(
            bus.id.clone(),
            anchor.clone(),
            port.map(|p| p.to_string()),
            members,
        ) {
            net.fan_in = fan_in;
            out.push(net);
        }
    }
    out
}

/// The tree the routes of one net draw, or `None` when its lines do not form one from the shared start.
fn tree(
    id: String,
    source: String,
    port: Option<String>,
    members: &[&SceneRoute],
) -> Option<SceneNet> {
    // Every vertex of every route, to split the segments they lie on: lines that overlap meet in vertices of both.
    let mut at: BTreeMap<Key, Point> = BTreeMap::new();
    for r in members {
        for p in &r.points {
            at.entry(key(p)).or_insert_with(|| p.clone());
        }
    }
    let refined: Vec<Vec<Key>> = members
        .iter()
        .map(|r| {
            let mut path: Vec<Key> = vec![key(&r.points[0])];
            for w in r.points.windows(2) {
                let (a, b) = (&w[0], &w[1]);
                let (dx, dy) = (b.x - a.x, b.y - a.y);
                let len2 = dx * dx + dy * dy;
                let mut inside: Vec<(f64, Key)> = at
                    .iter()
                    .filter_map(|(k, p)| {
                        let t = ((p.x - a.x) * dx + (p.y - a.y) * dy) / len2.max(EPS);
                        let cross = (p.x - a.x) * dy - (p.y - a.y) * dx;
                        // A vertex strictly inside the segment, on its line (a distance of 1e-3 units).
                        (t > EPS
                            && t < 1. - EPS
                            && cross.abs() / len2.sqrt().max(EPS) < 1e-3
                            && *k != key(a)
                            && *k != key(b))
                        .then_some((t, *k))
                    })
                    .collect();
                inside.stable_sort_by(|x, y| x.0.total_cmp(&y.0));
                path.extend(inside.into_iter().map(|(_, k)| k));
                path.push(key(b));
            }
            path.dedup();
            path
        })
        .collect();
    // The unit steps of the tree, undirected, and the degree of each vertex.
    let mut steps: BTreeSet<(Key, Key)> = BTreeSet::new();
    for path in &refined {
        for w in path.windows(2) {
            steps.insert((w[0].min(w[1]), w[0].max(w[1])));
        }
    }
    let mut degree: BTreeMap<Key, usize> = BTreeMap::new();
    for (a, b) in &steps {
        *degree.entry(*a).or_default() += 1;
        *degree.entry(*b).or_default() += 1;
    }
    let junction = |k: &Key| degree.get(k).copied().unwrap_or(0) >= 3;
    // The routes cut into pieces at the junctions. A piece is its vertices from one cut to the next.
    let pieces: Vec<Vec<Vec<Key>>> = refined
        .iter()
        .map(|path| {
            let mut out = Vec::new();
            let mut piece = vec![path[0]];
            for k in &path[1..] {
                piece.push(*k);
                if junction(k) && *k != *path.last().unwrap() {
                    out.push(std::mem::replace(&mut piece, vec![*k]));
                }
            }
            out.push(piece);
            out
        })
        .collect();
    // The trunk: the first piece, when every route starts with it.
    let first = pieces[0][0].clone();
    let trunk_keys = if pieces.iter().all(|p| p[0] == first) && first.len() >= 2 {
        first
    } else {
        vec![refined[0][0]]
    };
    let skip = usize::from(trunk_keys.len() >= 2);
    let mut branches: Vec<(Vec<Key>, Vec<String>)> = Vec::new();
    let mut edges = Vec::new();
    for (route, route_pieces) in members.iter().zip(&pieces) {
        let mut used = Vec::new();
        for piece in &route_pieces[skip..] {
            let at = match branches.iter().position(|(p, _)| p == piece) {
                Some(i) => i,
                None => {
                    branches.push((piece.clone(), Vec::new()));
                    branches.len() - 1
                }
            };
            branches[at].1.push(route.id.clone());
            used.push(at);
        }
        edges.push(SceneNetEdge {
            edge: route.id.clone(),
            branches: used,
        });
    }
    let points = |keys: &[Key]| -> Vec<Point> {
        let mut out: Vec<Point> = Vec::with_capacity(keys.len());
        for (i, k) in keys.iter().enumerate() {
            // Corners only: a vertex of a straight run was added by the splitting.
            if i > 0 && i + 1 < keys.len() {
                let (a, b, c) = (keys[i - 1], *k, keys[i + 1]);
                let cross = (b.0 - a.0) * (c.1 - b.1) - (b.1 - a.1) * (c.0 - b.0);
                let dot = (b.0 - a.0) * (c.0 - b.0) + (b.1 - a.1) * (c.1 - b.1);
                if cross == 0 && dot > 0 {
                    continue;
                }
            }
            out.push(at[k].clone());
        }
        out
    };
    let mut junctions: Vec<Point> = degree
        .keys()
        .filter(|k| junction(k))
        .map(|k| at[k].clone())
        .collect();
    junctions.stable_sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    Some(SceneNet {
        id,
        source,
        port,
        fan_in: false,
        trunk: points(&trunk_keys),
        branches: branches
            .into_iter()
            .map(|(keys, edges)| SceneBranch {
                points: points(&keys),
                edges,
            })
            .collect(),
        junctions,
        edges,
    })
}
