//! Provisional (#220): the taps and bars of a bus view pass no box. Acceptance through `dispatch`: bus meshes (the
//! generator of `benchmarks/experiments/bus-mesh.mjs`: units on buses, a drill-down into the first bus) drawn as bars
//! and as lines. Nothing runs into a box that is neither an end of the line nor holds one, by any depth (a tap that
//! grazes a box by less than half a unit counts, as the metrics count it), every edge is complete in its logical
//! direction, and one and four threads give the same answer.
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

/// The request of `bus-mesh.mjs UNITS BUSES organic STYLE CHILDREN EDGES SEED` (its generator, in the same arithmetic).
fn mesh(
    units: usize,
    nbus: usize,
    children: usize,
    edge_count: usize,
    seed: u64,
    style: &str,
    threads: u32,
) -> String {
    let mut seed = seed as f64;
    let mut rnd = move || {
        seed = (seed * 1103515245. + 12345.) % 2147483648.;
        seed / 2147483648.
    };
    let mut nodes: Vec<Value> = (0..units)
        .map(|i| json!({"id": format!("u{i}"), "kind": "unit", "label": format!("U{i}")}))
        .collect();
    let mut buses: Vec<(String, Vec<String>)> =
        (0..nbus).map(|b| (format!("bus{b}"), Vec::new())).collect();
    for i in 0..units {
        if nbus == 0 {
            break;
        }
        let k = 1 + (rnd() * 3.).floor() as usize;
        for _ in 0..k {
            let b = (rnd() * nbus as f64).floor() as usize;
            if !buses[b].1.contains(&format!("u{i}")) {
                buses[b].1.push(format!("u{i}"));
            }
        }
    }
    let buses: Vec<(String, Vec<String>)> = buses.into_iter().filter(|b| !b.1.is_empty()).collect();
    let mut edges = Vec::new();
    if children > 0 {
        let members: Vec<String> = match buses.first() {
            Some(b) => b.1.iter().take(11).cloned().collect(),
            None => (0..units.min(11)).map(|i| format!("u{i}")).collect(),
        };
        for k in 0..children {
            nodes.push(json!({"id": format!("f{k}"), "kind": "frame", "label": format!("F{k}"), "parentId": members[k % members.len()]}));
        }
        for k in 0..edge_count {
            let f = k % children;
            let to = &members[(f + 1 + (k % (members.len() - 1))) % members.len()];
            edges.push(json!({"id": format!("rx{k}"), "kind": "rx", "source": format!("f{f}"), "target": to}));
        }
    }
    let buses: Vec<Value> = buses
        .iter()
        .map(|(id, members)| {
            let taps: Vec<Value> = members
                .iter()
                .map(|m| json!({"edge": format!("t{id}-{}", &m[1..]), "node": m, "toBus": true, "kind": "on"}))
                .collect();
            json!({"id": id, "kind": "bus", "label": id, "taps": taps})
        })
        .collect();
    json!({"op": "import", "limit": 10000, "options": {"busStyle": style, "threads": threads},
        "graph": {"nodes": nodes, "edges": edges, "buses": buses, "defaultStrategy": "organic", "defaultDirection": "auto"}})
    .to_string()
}

struct Boxes {
    boxes: BTreeMap<String, [f64; 4]>,
    parent: BTreeMap<String, Option<String>>,
}

impl Boxes {
    fn new(snapshot: &Value) -> Boxes {
        let parent: BTreeMap<String, Option<String>> = snapshot["graph"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| {
                (
                    n["id"].as_str().unwrap().to_string(),
                    n["parentId"].as_str().map(String::from),
                )
            })
            .collect();
        let mut boxes = BTreeMap::new();
        for (id, b) in snapshot["boxes"].as_object().unwrap() {
            let (mut x, mut y) = (b["x"].as_f64().unwrap(), b["y"].as_f64().unwrap());
            let mut at = parent.get(id).cloned().flatten();
            while let Some(p) = at {
                x += snapshot["boxes"][&p]["x"].as_f64().unwrap();
                y += snapshot["boxes"][&p]["y"].as_f64().unwrap();
                at = parent.get(&p).cloned().flatten();
            }
            boxes.insert(
                id.clone(),
                [
                    x,
                    y,
                    b["width"].as_f64().unwrap(),
                    b["height"].as_f64().unwrap(),
                ],
            );
        }
        Boxes { boxes, parent }
    }

    /// The box and the boxes around it.
    fn around(&self, id: &str) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        let mut at = Some(id.to_string());
        while let Some(n) = at {
            out.insert(n.clone());
            at = self.parent.get(&n).cloned().flatten();
        }
        out
    }

    /// The boxes a polyline runs into by any depth, outside `skip`.
    fn hit(&self, points: &[(f64, f64)], skip: &BTreeSet<String>) -> Vec<String> {
        self.boxes
            .iter()
            .filter(|(id, _)| !skip.contains(*id))
            .filter(|(_, b)| {
                points.windows(2).any(|w| {
                    let (x0, x1) = (w[0].0.min(w[1].0), w[0].0.max(w[1].0));
                    let (y0, y1) = (w[0].1.min(w[1].1), w[0].1.max(w[1].1));
                    x1 > b[0] + 1e-6
                        && x0 < b[0] + b[2] - 1e-6
                        && y1 > b[1] + 1e-6
                        && y0 < b[1] + b[3] - 1e-6
                })
            })
            .map(|(id, _)| id.clone())
            .collect()
    }

    /// Whether `p` is at the box, at most `slack` beside it (a tap on the line of a node that the bar's middle misses by
    /// a few units starts so, "also seen" in #220 and not changed by it).
    fn at(&self, p: (f64, f64), id: &str, slack: f64) -> bool {
        let b = self.boxes[id];
        p.0 >= b[0] - slack
            && p.0 <= b[0] + b[2] + slack
            && p.1 >= b[1] - slack
            && p.1 <= b[1] + b[3] + slack
    }
}

fn points(v: &Value) -> Vec<(f64, f64)> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|p| (p["x"].as_f64().unwrap(), p["y"].as_f64().unwrap()))
        .collect()
}

fn draw(request: &str) -> Value {
    let answer: Value = serde_json::from_str(&arqlet_runtime::dispatch(request)).unwrap();
    assert_eq!(answer["ok"], true, "{answer}");
    answer["snapshot"].clone()
}

/// The taps and bars of a view drawn as bars that run into a box (the tap's own member and the boxes around it excepted;
/// a bar may run past only the boxes around its bus), and every tap complete: from its member to its bar, in its direction.
fn bar_findings(snapshot: &Value) -> (Vec<String>, Vec<String>) {
    let boxes = Boxes::new(snapshot);
    let (mut taps, mut bars) = (Vec::new(), Vec::new());
    for bus in snapshot["graph"]["buses"].as_array().unwrap() {
        let id = bus["id"].as_str().unwrap();
        let Some(line) = snapshot["busLines"].get(id) else {
            continue;
        };
        let around_bus = boxes.around(id);
        let r = &line["bar"];
        let (x, y, w, h) = (
            r["x"].as_f64().unwrap(),
            r["y"].as_f64().unwrap(),
            r["width"].as_f64().unwrap(),
            r["height"].as_f64().unwrap(),
        );
        for b in boxes.hit(&[(x, y), (x + w, y + h)], &around_bus) {
            bars.push(format!("{id} over {b}"));
        }
        for tap in bus["taps"].as_array().unwrap() {
            let (edge, node) = (tap["edge"].as_str().unwrap(), tap["node"].as_str().unwrap());
            let way = points(&line["taps"][edge]);
            let (at_node, on_bar) = if tap["toBus"].as_bool().unwrap_or(false) {
                (way[0], *way.last().unwrap())
            } else {
                (*way.last().unwrap(), way[0])
            };
            assert!(boxes.at(at_node, node, 4.), "{edge} starts at {node}");
            assert!(
                on_bar.0 >= x - 1e-3
                    && on_bar.0 <= x + w + 1e-3
                    && on_bar.1 >= y - 1e-3
                    && on_bar.1 <= y + h + 1e-3,
                "{edge} ends on the bar"
            );
            let mut skip = boxes.around(node);
            skip.extend(around_bus.iter().cloned());
            if !boxes.hit(&way, &skip).is_empty() {
                taps.push(edge.to_string());
            }
        }
    }
    (taps, bars)
}

/// The lines of a view drawn as lines that run into a box (outside their ends and the boxes around them), and every line
/// complete: from its source's box to its target's.
fn line_findings(snapshot: &Value) -> Vec<String> {
    let boxes = Boxes::new(snapshot);
    let routes: BTreeMap<&str, Vec<(f64, f64)>> = snapshot["routes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| (r["id"].as_str().unwrap(), points(&r["points"])))
        .collect();
    let mut found = Vec::new();
    for bus in snapshot["graph"]["buses"].as_array().unwrap() {
        for edge in bus["edges"].as_array().unwrap_or(&Vec::new()) {
            let edge = edge.as_str().unwrap();
            let e = snapshot["graph"]["edges"]
                .as_array()
                .unwrap()
                .iter()
                .find(|e| e["id"] == edge)
                .unwrap();
            let (source, target) = (e["source"].as_str().unwrap(), e["target"].as_str().unwrap());
            let way = &routes[edge];
            assert!(
                boxes.at(way[0], source, 4.) && boxes.at(*way.last().unwrap(), target, 4.),
                "{edge} from {source} to {target}"
            );
            let mut skip = boxes.around(source);
            skip.extend(boxes.around(target));
            if !boxes.hit(way, &skip).is_empty() {
                found.push(edge.to_string());
            }
        }
    }
    found
}

/// Sub-half-unit grazes: this view's taps run into boxes by less than half a unit on the engine before #220.
#[test]
fn no_tap_grazes_a_box() {
    let s = draw(&mesh(100, 30, 60, 250, 11, "bar", 1));
    let (taps, bars) = bar_findings(&s);
    assert!(
        taps.is_empty(),
        "{} taps through boxes: {taps:?}",
        taps.len()
    );
    assert!(bars.is_empty(), "{bars:?}");
    let s = draw(&mesh(100, 30, 60, 250, 11, "lines", 1));
    let lines = line_findings(&s);
    assert!(
        lines.is_empty(),
        "{} lines through boxes: {lines:?}",
        lines.len()
    );
}

/// The tap search's grid bound: the engine before #220 kept the straight tap through the box where the search window
/// held more than 40,000 grid cells or no way.
#[test]
fn a_tap_search_over_its_grid_bound_still_finds_a_way() {
    let s = draw(&mesh(200, 60, 120, 500, 7, "bar", 1));
    let (taps, _) = bar_findings(&s);
    assert!(
        taps.is_empty(),
        "{} taps through boxes: {taps:?}",
        taps.len()
    );
}

/// Bars over members: a bar that took a lane beside its own line ran over a member of its bus.
#[test]
fn no_bar_runs_over_a_member() {
    let s = draw(&mesh(100, 30, 60, 250, 13, "bar", 1));
    let (taps, bars) = bar_findings(&s);
    assert!(bars.is_empty(), "{bars:?}");
    assert!(taps.is_empty(), "{taps:?}");
    // The members are boxes of the view: a bar over one is a bar over a box.
    let big = draw(&mesh(300, 90, 120, 500, 7, "bar", 1));
    let (_, bars) = bar_findings(&big);
    assert!(bars.is_empty(), "{bars:?}");
}

#[test]
fn threads_one_and_four_draw_the_same_bus_view() {
    for style in ["bar", "lines"] {
        let one = arqlet_runtime::dispatch(&mesh(100, 30, 60, 250, 11, style, 1));
        let four = arqlet_runtime::dispatch(&mesh(100, 30, 60, 250, 11, style, 4));
        let (a, b): (Value, Value) = (
            serde_json::from_str(&one).unwrap(),
            serde_json::from_str(&four).unwrap(),
        );
        let strip = |mut v: Value| {
            v["snapshot"].as_object_mut().unwrap().remove("options");
            v
        };
        assert_eq!(strip(a), strip(b), "{style}");
    }
}
