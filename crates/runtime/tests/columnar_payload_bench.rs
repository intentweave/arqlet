//! Measurements for the columnar `payload` form (#342). Ignored by default:
//! `CP_SIZES=100000,500000,1000000 CP_RUNS=3 cargo test --release -p arqlet-runtime --test all columnar_payload_bench -- --ignored --nocapture --test-threads=1`
//!
//! A graph of `n` nodes (ten modules, the rest leaves; a few edges each), then one `payload` that sets five properties on every
//! node, as text through `EngineSession::run` (the parse and the apply, as a host's request takes them): once in the object
//! form, once in the columnar form, in fresh sessions. Times are min and median over `CP_RUNS` runs, in ms.
use arqlet_runtime::engine_session::EngineSession;
use std::fmt::Write;
use std::time::Instant;

fn graph_text(n: usize) -> String {
    let mut s = String::from(
        r#"{"op":"import","limit":1000,"scene":false,"options":{"levelOfDetail":{"depth":0}},"graph":{"nodes":["#,
    );
    for k in 0..10 {
        write!(
            s,
            r#"{{"id":"c{k}","kind":"module","label":"module {k}"}},"#
        )
        .unwrap();
    }
    for i in 0..n {
        if i > 0 {
            s.push(',');
        }
        write!(
            s,
            r#"{{"id":"n{i}","kind":"kind{}","label":"node {i}","parentId":"c{}"}}"#,
            i % 10,
            i % 10
        )
        .unwrap();
    }
    s.push_str(r#"],"edges":["#);
    for e in 0..n {
        if e > 0 {
            s.push(',');
        }
        write!(
            s,
            r#"{{"id":"e{e}","kind":"calls","source":"n{e}","target":"n{}"}}"#,
            (e * 7 + 1) % n
        )
        .unwrap();
    }
    s.push_str("]}}");
    s
}

const TIERS: [&str; 8] = [
    "alpha", "beta", "gamma", "delta", "epsilon", "zeta", "eta", "theta",
];

/// The five properties of node `i`: `status` (int, absent on every seventh), `name`, `score` (float), `tier`, `active`.
fn object_form(n: usize) -> String {
    let mut s = String::from(r#"{"op":"payload","scene":false,"set":{"nodes":{"#);
    for i in 0..n {
        if i > 0 {
            s.push(',');
        }
        write!(s, r#""n{i}":{{"#).unwrap();
        if i % 7 != 0 {
            write!(s, r#""status":{},"#, i % 5).unwrap();
        }
        write!(
            s,
            r#""name":"service {i}","score":{}.5,"tier":"{}","active":{}}}"#,
            i % 100,
            TIERS[i % 8],
            i % 3 == 0
        )
        .unwrap();
    }
    s.push_str("}}}");
    s
}

fn columnar_form(n: usize) -> String {
    let mut s = String::from(r#"{"op":"payload","scene":false,"set":{"nodes":{"ids":["#);
    let list = |s: &mut String, f: &dyn Fn(&mut String, usize)| {
        for i in 0..n {
            if i > 0 {
                s.push(',');
            }
            f(s, i);
        }
    };
    list(&mut s, &|s, i| write!(s, r#""n{i}""#).unwrap());
    s.push_str(r#"],"columns":{"status":["#);
    list(&mut s, &|s, i| {
        if i % 7 != 0 {
            write!(s, "{}", i % 5).unwrap()
        } else {
            s.push_str("null")
        }
    });
    s.push_str(r#"],"name":["#);
    list(&mut s, &|s, i| write!(s, r#""service {i}""#).unwrap());
    s.push_str(r#"],"score":["#);
    list(&mut s, &|s, i| write!(s, "{}.5", i % 100).unwrap());
    s.push_str(r#"],"tier":["#);
    list(&mut s, &|s, i| write!(s, r#""{}""#, TIERS[i % 8]).unwrap());
    s.push_str(r#"],"active":["#);
    list(&mut s, &|s, i| write!(s, "{}", i % 3 == 0).unwrap());
    s.push_str("]}}}}");
    s
}

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

#[test]
#[ignore]
fn columnar_payload_bench() {
    let sizes: Vec<usize> = std::env::var("CP_SIZES")
        .unwrap_or_else(|_| "100000".into())
        .split(',')
        .map(|s| s.parse().unwrap())
        .collect();
    let runs: usize = std::env::var("CP_RUNS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(3);
    for n in sizes {
        let graph = graph_text(n);
        let (object, columns) = (object_form(n), columnar_form(n));
        let mut contents = Vec::new();
        for (name, text) in [("object", &object), ("columnar", &columns)] {
            let mut times = Vec::new();
            for _ in 0..runs {
                let mut s = EngineSession::new();
                let imported = s.run(&graph);
                assert!(
                    imported.contains(r#""ok":true"#),
                    "{}",
                    &imported[..200.min(imported.len())]
                );
                let t = Instant::now();
                let answer = s.run(text);
                times.push(ms(t));
                assert!(answer.contains(r#""ok":true"#), "{answer}");
                if times.len() == 1 {
                    contents.push(answer);
                }
            }
            times.sort_by(f64::total_cmp);
            println!(
                "n={n} form={name} bytes={} apply_ms_min={:.0} apply_ms_median={:.0}",
                text.len(),
                times[0],
                times[times.len() / 2]
            );
        }
        assert_eq!(contents[0], contents[1], "the answers differ");
    }
}
