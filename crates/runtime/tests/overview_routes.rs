//! Provisional (#1042): routes for the edges of an overview (`options.edgeRoutes: "detour"`). The expected answers come from a
//! check written apart from the router: every route is measured against every disc of the answer.
use arqlet_runtime::dispatch;
use serde_json::{json, Value};

fn ask(request: &Value) -> Value {
    serde_json::from_str(&dispatch(&request.to_string())).unwrap()
}

/// `groups` groups of `per` leaves, a ring through all of them (cycle), `chords` seeded cross edges, a self-loop, parallel and
/// opposite edges.
fn graph(groups: usize, per: usize, chords: usize) -> (Value, Value) {
    let n = groups * per;
    let id = |i: usize| format!("n{i}");
    let nodes: Vec<Value> = (0..n)
        .map(|i| json!({"id": id(i), "kind": "fn", "label": id(i), "parentId": null}))
        .collect();
    let mut edges: Vec<Value> = Vec::new();
    let mut add = |s: usize, t: usize| {
        let k = edges.len();
        edges
            .push(json!({"id": format!("e{k}"), "kind": "call", "source": id(s), "target": id(t)}));
    };
    for i in 0..n {
        add(i, (i + 1) % n);
    }
    let mut seed = 12345u64;
    for _ in 0..chords {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let s = (seed >> 33) as usize % n;
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let t = (seed >> 33) as usize % n;
        add(s, t);
    }
    add(3, 3);
    add(0, per + 1);
    add(0, per + 1);
    add(per + 1, 0);
    let mut grouped = serde_json::Map::new();
    for i in 0..n {
        grouped.insert(id(i), json!([format!("G{}", i / per)]));
    }
    (
        json!({"nodes": nodes, "edges": edges}),
        Value::Object(grouped),
    )
}

fn request(routes: bool, threads: u64) -> Value {
    let (g, groups) = graph(4, 8, 40);
    let mut v = json!({"op": "overview", "graph": g, "edgeIds": true, "threads": threads,
        "options": {"communities": 0, "groups": groups}});
    if routes {
        v["options"]["edgeRoutes"] = json!("detour");
    }
    v
}

fn nums(v: &Value) -> Vec<f64> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_f64().unwrap())
        .collect()
}

fn route(set: &Value, k: usize) -> Vec<[f64; 2]> {
    let starts = nums(&set["starts"]);
    let points = nums(&set["points"]);
    (starts[k] as usize..starts[k + 1] as usize)
        .map(|p| [points[2 * p], points[2 * p + 1]])
        .collect()
}

fn dist_to_segment(c: [f64; 2], u: [f64; 2], v: [f64; 2]) -> f64 {
    let (dx, dy) = (v[0] - u[0], v[1] - u[1]);
    let len2 = dx * dx + dy * dy;
    let t = if len2 > 0. {
        (((c[0] - u[0]) * dx + (c[1] - u[1]) * dy) / len2).clamp(0., 1.)
    } else {
        0.
    };
    ((c[0] - u[0] - t * dx).hypot(c[1] - u[1] - t * dy)).abs()
}

/// How many (edge, node) pairs have the route through the node's disc, where the node is not an end, nor above or below one.
fn hits(o: &Value, routes_of: impl Fn(usize) -> Vec<[f64; 2]>, ends: &[(usize, usize)]) -> usize {
    let (x, y, r) = (nums(&o["x"]), nums(&o["y"]), nums(&o["r"]));
    let parent: Vec<i64> = o["parent"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p.as_i64().unwrap())
        .collect();
    let line = |i: usize| {
        let mut out = vec![i];
        let mut at = parent[i];
        while at >= 0 {
            out.push(at as usize);
            at = parent[at as usize];
        }
        out
    };
    let mut count = 0;
    for (k, &(a, b)) in ends.iter().enumerate() {
        if a == b {
            continue;
        }
        let (la, lb) = (line(a), line(b));
        let route = routes_of(k);
        for n in 0..x.len() {
            let related = |l: &Vec<usize>| l.contains(&n);
            if related(&la) || related(&lb) || line(n).contains(&a) || line(n).contains(&b) {
                continue;
            }
            if route
                .windows(2)
                .any(|w| dist_to_segment([x[n], y[n]], w[0], w[1]) < r[n])
            {
                count += 1;
            }
        }
    }
    count
}

fn pairs(o: &Value) -> Vec<(usize, usize)> {
    o["edges"]
        .as_array()
        .unwrap()
        .chunks(2)
        .map(|p| {
            (
                p[0].as_u64().unwrap() as usize,
                p[1].as_u64().unwrap() as usize,
            )
        })
        .collect()
}

#[test]
fn routes_avoid_every_disc_and_keep_the_direction() {
    let a = ask(&request(true, 1));
    assert_eq!(a["ok"], true, "{a}");
    let o = &a["overview"];
    let routes = &o["routes"];
    assert_eq!(routes["routing"], "detour");
    assert_eq!(routes["blocked"], 0, "{routes}");
    let ends = pairs(o);
    assert_eq!(nums(&routes["edges"]["starts"]).len(), ends.len() + 1);
    let (x, y) = (nums(&o["x"]), nums(&o["y"]));
    for (k, &(s, t)) in ends.iter().enumerate() {
        let r = route(&routes["edges"], k);
        assert_eq!(r[0], [x[s], y[s]], "edge {k} starts at its source");
        assert_eq!(r[r.len() - 1], [x[t], y[t]], "edge {k} ends at its target");
        if s == t {
            assert!(r.len() >= 3, "a self-loop has a shape");
        }
    }
    // The check is not vacuous: the straight lines of the same answer do hit discs.
    let straight = hits(
        o,
        |k| {
            let (s, t) = ends[k];
            vec![[x[s], y[s]], [x[t], y[t]]]
        },
        &ends,
    );
    assert!(
        straight > 0,
        "the test graph must have straight lines that hit discs"
    );
    let routed = hits(o, |k| route(&routes["edges"], k), &ends);
    assert_eq!(
        routed, 0,
        "straight lines hit {straight} discs, routes {routed}"
    );
}

#[test]
fn parallel_and_opposite_edges_share_a_route_and_a_cycle_is_routed() {
    let a = ask(&request(true, 1));
    let o = &a["overview"];
    let ends = pairs(o);
    let ids: Vec<String> = o["ids"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s.as_str().unwrap().into())
        .collect();
    let at = |name: &str| ids.iter().position(|i| i == name).unwrap();
    let (p, q) = (at("n0"), at("n9"));
    let ks: Vec<usize> = ends
        .iter()
        .enumerate()
        .filter(|(_, e)| **e == (p, q))
        .map(|(k, _)| k)
        .collect();
    let back: Vec<usize> = ends
        .iter()
        .enumerate()
        .filter(|(_, e)| **e == (q, p))
        .map(|(k, _)| k)
        .collect();
    assert!(ks.len() >= 2 && !back.is_empty());
    let forward = route(&o["routes"]["edges"], ks[0]);
    assert_eq!(forward, route(&o["routes"]["edges"], ks[1]));
    let mut reversed = route(&o["routes"]["edges"], back[0]);
    reversed.reverse();
    assert_eq!(forward, reversed);
}

#[test]
fn the_default_answer_is_unchanged_and_threads_do_not_matter() {
    let plain = ask(&request(false, 1));
    assert!(plain["overview"].get("routes").is_none());
    let mut with = ask(&request(true, 1));
    let with4 = ask(&request(true, 4));
    assert_eq!(with, with4);
    with["overview"].as_object_mut().unwrap().remove("routes");
    assert_eq!(
        with, plain,
        "everything but the routes is as without the option"
    );
    let mut none = request(false, 1);
    none["options"]["edgeRoutes"] = json!("none");
    assert_eq!(ask(&none), plain);
}

#[test]
fn references_are_routed_and_a_bad_value_is_refused() {
    let (g, _) = graph(2, 4, 4);
    let groups = json!({"n0": [["A"], ["B"]], "n1": [["A"]], "n2": [["A"]], "n3": [["A"]],
        "n4": [["B"]], "n5": [["B"]], "n6": [["B"]], "n7": [["B"]]});
    let v = json!({"op": "overview", "graph": g, "edgeIds": true,
        "options": {"communities": 0, "groups": groups, "referenceEdges": "attributed", "edgeRoutes": "detour"}});
    let a = ask(&v);
    assert_eq!(a["ok"], true, "{a}");
    let o = &a["overview"];
    let refs = &o["references"];
    let n = refs["reference"].as_array().unwrap().len();
    assert!(n >= 1);
    assert_eq!(nums(&o["routes"]["references"]["starts"]).len(), n + 1);
    assert_eq!(o["routes"]["blocked"], 0);
    let bad = ask(&json!({"op": "overview", "graph": g, "options": {"edgeRoutes": "curvy"}}));
    assert_eq!(bad["ok"], false);
    assert!(
        bad["error"].as_str().unwrap().contains("edgeRoutes"),
        "{bad}"
    );
}

#[test]
fn routes_make_a_positions_only_request_answer_whole() {
    let mut v = request(true, 1);
    v["positionsOnly"] = json!(true);
    let a = ask(&v);
    assert!(a["overview"].get("positionsOnly").is_none());
    assert!(a["overview"].get("routes").is_some());
}

/// The routes are the ones of the router before the obstacle index (#1067): the hashes were taken from it (FNV-1a over the
/// `routes` of the answer, as JSON), on graphs of several shapes (many chords through crowded groups, a wide top level).
#[test]
fn the_routes_are_byte_identical_to_those_before_the_obstacle_index() {
    let fnv = |s: &str| {
        s.bytes().fold(0xcbf29ce484222325u64, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x100000001b3)
        })
    };
    let expected: [u64; 3] = [0x6c5dd35bffc2d0a9, 0x5064693d39530ffe, 0xf0d5202317923376];
    for (k, (groups, per, chords)) in [(4, 8, 40), (6, 10, 150), (40, 3, 200)]
        .into_iter()
        .enumerate()
    {
        let (g, grouped) = graph(groups, per, chords);
        let v = json!({"op": "overview", "graph": g, "edgeIds": true, "threads": 1,
            "options": {"communities": 0, "groups": grouped, "edgeRoutes": "detour"}});
        let a = ask(&v);
        let routes = a["overview"]["routes"].to_string();
        assert_eq!(fnv(&routes), expected[k], "case {k}");
    }
}
