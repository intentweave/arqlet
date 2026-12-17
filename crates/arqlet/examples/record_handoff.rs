//! Provisional (#931): the binary record between the crate and `@arqlet/node`, one side of `packages/node/record-handoff.test.mjs`.
//!
//! ```text
//! record_handoff write GRAPH.json RECORD   # imports the graph, writes the binary record; prints the answer of `export`
//! record_handoff read RECORD               # loads the binary record; prints the answer of `export`
//! ```
//!
//! The answer is the JSON text of `{"op": "export"}` on the session, so that the test compares what the two engines hold.
use arqlet::Session;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mut session = Session::new();
    match args.get(1).map(String::as_str) {
        Some("write") => {
            let graph = std::fs::read_to_string(&args[2]).expect("the graph file");
            let answer = session.run(&format!(
                r#"{{"op":"import","graph":{graph},"limit":50,"scene":false}}"#
            ));
            assert!(answer.contains(r#""ok":true"#), "{answer}");
            let (answer, record) = session.run_framed(r#"{"op":"export","format":"binary"}"#, &[]);
            assert!(answer.contains(r#""ok":true"#), "{answer}");
            std::fs::write(&args[3], record.expect("the record")).expect("write the record");
        }
        Some("read") => {
            let record = std::fs::read(&args[2]).expect("the record file");
            let (answer, _) =
                session.run_framed(r#"{"op":"load","bytes":true,"scene":false}"#, &record);
            assert!(answer.contains(r#""ok":true"#), "{answer}");
        }
        _ => {
            eprintln!("usage: record_handoff write GRAPH.json RECORD | read RECORD");
            std::process::exit(2);
        }
    }
    println!("{}", session.run(r#"{"op":"export"}"#));
}
