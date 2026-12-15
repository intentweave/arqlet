//! Provisional (#830): `nodeRows` for the members of an overview drawn as discs or boxes. A leaf with rows is as large as its rows
//! need (ADR 0011, `ROW_PADDING` 10, `ROW_GAP` 4): a box as in import views, a disc with the box's half diagonal as radius, the
//! rows being the rectangle inscribed in it; the rows are in the answer (`rows`). The expected sizes are written by hand.
use arqlet_runtime::dispatch;
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};

fn graph() -> Value {
    let node = |id: &str, parent: Option<&str>| json!({"id": id, "kind": "fn", "label": id, "parentId": parent});
    let edge =
        |id: &str, s: &str, t: &str| json!({"id": id, "kind": "call", "source": s, "target": t});
    json!({
        "nodes": [node("c", None), node("a", Some("c")), node("b", Some("c")), node("d", Some("c")),
                  node("e", Some("c")), node("o", None)],
        "edges": [edge("e1", "a", "b"), edge("e2", "b", "a"), edge("e3", "b", "d"), edge("e4", "e", "e"),
                  edge("e5", "a", "o")],
    })
}

/// `a`: two text lines, 100 and 80 wide, 20 high: a box of 120 by 64. `b`: one line: 60 by 40.
fn rows() -> Value {
    json!({
        "a": [{"id": "t1", "label": "name", "width": 100, "height": 20}, {"id": "t2", "label": "second line", "width": 80, "height": 20}],
        "b": [{"id": "t3", "label": "x", "width": 40, "height": 20}],
    })
}

fn request(extra: Value) -> Value {
    let mut r = json!({"op": "overview", "graph": graph(), "options": {"communities": 0}});
    for (k, v) in extra.as_object().unwrap() {
        r[k] = v.clone();
    }
    r
}

fn answer(request: &Value) -> Value {
    let response: Value = serde_json::from_str(&dispatch(&request.to_string())).unwrap();
    assert_eq!(response["ok"], true, "{response}");
    response["overview"].clone()
}

fn at(o: &Value, id: &str) -> usize {
    o["ids"]
        .as_array()
        .unwrap()
        .iter()
        .position(|i| i == id)
        .unwrap()
}

fn num(o: &Value, column: &str, i: usize) -> f64 {
    o[column][i].as_f64().unwrap()
}

/// Every pair of siblings apart and every child inside its parent (to the rounding of the answer).
fn assert_separate(o: &Value) {
    assert_eq!(o["stats"]["overlaps"], 0);
    let n = o["ids"].as_array().unwrap().len();
    let dist = |i: usize, j: usize| {
        (num(o, "x", i) - num(o, "x", j)).hypot(num(o, "y", i) - num(o, "y", j))
    };
    for i in 0..n {
        let p = o["parent"][i].as_i64().unwrap();
        if p >= 0 {
            let p = p as usize;
            assert!(
                dist(i, p) + num(o, "r", i) <= num(o, "r", p) + 0.05,
                "{i} leaves its parent"
            );
        }
        for j in 0..i {
            if o["parent"][i] == o["parent"][j] {
                assert!(
                    dist(i, j) >= num(o, "r", i) + num(o, "r", j) - 0.05,
                    "{i} and {j} overlap"
                );
            }
        }
    }
}

// Criterion 1, discs: the radius is the half diagonal of the rows' box, and every row lies in the disc.
#[test]
fn a_disc_with_rows_is_sized_to_them() {
    let o = answer(&request(json!({"nodeRows": rows()})));
    let (a, b, d) = (at(&o, "a"), at(&o, "b"), at(&o, "d"));
    assert!((num(&o, "r", a) - 120f64.hypot(64.) / 2.).abs() < 0.01);
    assert!((num(&o, "r", b) - 60f64.hypot(40.) / 2.).abs() < 0.01);
    assert_eq!(num(&o, "r", d), 4.); // no rows: the leaf radius as before
    assert!(o.get("boxWidth").is_none());
    let rows = &o["rows"];
    assert_eq!(rows["ids"], json!(["t1", "t2", "t3"]));
    assert_eq!(rows["label"], json!(["name", "second line", "x"]));
    // The rectangle of `a`: 120 by 64 about its centre, rows 10 in, 4 apart, as wide as the box less the padding.
    let (cx, cy) = (num(&o, "x", a), num(&o, "y", a));
    for (k, (top, height)) in [(10., 20.), (34., 20.)].into_iter().enumerate() {
        assert_eq!(rows["node"][k], a);
        assert!((num(rows, "x", k) - (cx - 60. + 10.)).abs() < 0.01);
        assert!((num(rows, "y", k) - (cy - 32. + top)).abs() < 0.01);
        assert!((num(rows, "width", k) - 100.).abs() < 0.01);
        assert_eq!(num(rows, "height", k), height);
    }
    assert_eq!(rows["node"][2], b);
    for k in 0..3 {
        let i = rows["node"][k].as_u64().unwrap() as usize;
        for (dx, dy) in [(0., 0.), (1., 0.), (0., 1.), (1., 1.)] {
            let x = num(rows, "x", k) + dx * num(rows, "width", k);
            let y = num(rows, "y", k) + dy * num(rows, "height", k);
            let from_centre = (x - num(&o, "x", i)).hypot(y - num(&o, "y", i));
            assert!(
                from_centre <= num(&o, "r", i) + 0.01,
                "row {k} lies outside its disc"
            );
        }
    }
}

// Criterion 1, boxes: the size of an import view's box, and the rows in it.
#[test]
fn a_box_with_rows_is_sized_to_them() {
    let o = answer(&request(json!({"leafShape": "box", "nodeRows": rows()})));
    let (a, b, d) = (at(&o, "a"), at(&o, "b"), at(&o, "d"));
    assert_eq!(
        (num(&o, "boxWidth", a), num(&o, "boxHeight", a)),
        (120., 64.)
    );
    assert_eq!(
        (num(&o, "boxWidth", b), num(&o, "boxHeight", b)),
        (60., 40.)
    );
    assert_eq!(
        (num(&o, "boxWidth", d), num(&o, "boxHeight", d)),
        (40., 24.)
    );
    let rows = &o["rows"];
    for k in 0..3 {
        let i = rows["node"][k].as_u64().unwrap() as usize;
        let (w, h) = (num(&o, "boxWidth", i), num(&o, "boxHeight", i));
        let (left, top) = (num(&o, "x", i) - w / 2., num(&o, "y", i) - h / 2.);
        assert!(num(rows, "x", k) >= left);
        assert!(num(rows, "x", k) + num(rows, "width", k) <= left + w + 0.01);
        assert!(num(rows, "y", k) >= top);
        assert!(num(rows, "y", k) + num(rows, "height", k) <= top + h + 0.01);
    }
}

// Criterion 2: discs and boxes stay apart, containers hold their members.
#[test]
fn discs_and_boxes_with_rows_do_not_overlap() {
    for extra in [
        json!({"nodeRows": rows()}),
        json!({"leafShape": "box", "nodeRows": rows()}),
    ] {
        assert_separate(&answer(&request(extra)));
    }
}

// Criterion 4: without rows, the answer is as before.
#[test]
fn without_rows_the_answer_is_as_before() {
    for extra in [json!({}), json!({"leafShape": "box"})] {
        let plain = answer(&request(extra.clone()));
        let mut with_null = extra;
        with_null["nodeRows"] = Value::Null;
        assert_eq!(answer(&request(with_null.clone())), plain);
        with_null["nodeRows"] = json!({});
        assert_eq!(answer(&request(with_null)), plain);
        assert!(plain.get("rows").is_none());
    }
}

// Criterion 2: a carried continuation keeps the sizes and the answer valid.
#[test]
fn rows_carry_through_a_session() {
    let mut session = EngineSession::new();
    let first = session.run_value(&request(json!({"nodeRows": rows()})));
    assert_eq!(first["ok"], true, "{first}");
    let ask = request(json!({"nodeRows": rows(), "start": {"carry": true}}));
    let second = session.run_value(&ask);
    assert_eq!(second["ok"], true, "{second}");
    let o = &second["overview"];
    assert_separate(o);
    assert_eq!(o["rows"]["ids"], first["overview"]["rows"]["ids"]);
    assert!((num(o, "r", at(o, "a")) - 120f64.hypot(64.) / 2.).abs() < 0.01);
}

#[test]
fn bad_rows_are_still_refused() {
    for rows in [
        json!({"zz": [{"id": "r", "width": 1, "height": 1}]}),
        json!({"c": [{"id": "r", "width": 1, "height": 1}]}),
        json!({"a": [{"id": "r", "width": 0, "height": 1}]}),
    ] {
        let r: Value =
            serde_json::from_str(&dispatch(&request(json!({"nodeRows": rows})).to_string()))
                .unwrap();
        assert_eq!(r["ok"], false, "{r}");
    }
}
