//! One request on stdin, its answer on stdout (`dispatch`).
//!
//! With `--sessions` (provisional, ADR 0019 step 3, for a backend): a long-running process that keeps sessions whose
//! snapshot stays here. It reads one JSON message per line and answers each with one line:
//! - `{"session": "open"}` → `{"ok": true, "session": <id>}`;
//! - `{"session": <id>, "request": {…}}` → the session's answer (see `arqlet_runtime::engine_session`);
//! - `{"session": <id>, "close": true}` → `{"ok": true}`;
//! - `{"request": {…}}` → `dispatch`, without a session.
//!
//! With `--framed` (provisional, #600, ADR 0046 section 3.3) the protocol carries bytes beside the JSON, as frames. Each message is
//! `u64 frameLength` (little-endian) and then a frame (`arqlet_runtime::frame`: `u32 jsonLength`, the JSON, zero padding to 8, the
//! bytes); each answer is a frame with the same prefix. Alone (`--framed`) it reads one message (a request, as without the flag) and
//! writes one answer, with `dispatch_with`; with `--sessions` it keeps sessions, each message the object of the line protocol
//! (`SessionStore::handle_framed`). `--max-frame-bytes N` (default 4 GiB minus 1) is checked against the length prefix before a byte
//! of the frame is read. A prefix that cannot be read, a frame over the limit or a short read is answered (`badFrame`, `tooLarge`)
//! and the process ends: the stream cannot resynchronise, so the host restarts it (the sessions are lost). A frame whose inner
//! layout is bad (`frame::split`) is answered as `badFrame` and the process goes on, since its `u64` prefix still delimits the
//! stream. A `--max-frame-bytes` that is not a whole number ends the process at start. The text modes are unchanged.
//!
//! The host serializes the messages, bounds their time and the number of sessions, and restarts the process if it has
//! to (the sessions are lost then). With `--session-bytes N` the process drops the least recently used sessions while the
//! sessions together weigh more than `N` bytes (estimated); a message to a dropped one is answered as an unknown session.
use std::io::{self, BufRead, Read, Write};

fn main() {
    // A clock for phase timings (`timings: true` on a request); the layout never reads it.
    static ORIGIN: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    ORIGIN.get_or_init(std::time::Instant::now);
    arqlet_model::clock::install(|| {
        ORIGIN
            .get()
            .map_or(0., |o| o.elapsed().as_secs_f64() * 1000.)
    });
    if std::env::args().any(|a| a == "--framed") {
        return framed(std::env::args().any(|a| a == "--sessions"));
    }
    if std::env::args().any(|a| a == "--sessions") {
        return sessions();
    }
    let mut input = String::new();
    io::stdin().read_to_string(&mut input).unwrap();
    println!("{}", arqlet_runtime::dispatch(&input));
}

fn sessions() {
    // Provisional (ADR 0023, R7): `--session-bytes N` limits the sessions' weight together; the least recently used ones
    // are dropped beyond it (and answered as unknown afterwards).
    let args: Vec<String> = std::env::args().collect();
    let limit = args
        .iter()
        .position(|a| a == "--session-bytes")
        .and_then(|i| args.get(i + 1))
        .and_then(|n| n.parse::<usize>().ok());
    let mut store = arqlet_runtime::session_store::SessionStore::with_limit(limit);
    let stdout = io::stdout();
    for line in io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        // The line is read as text and the request in it goes on as text (#263): no JSON value of a whole graph.
        let answer = store.handle_line(&line);
        let mut out = stdout.lock();
        if writeln!(out, "{answer}").and_then(|_| out.flush()).is_err() {
            break;
        }
    }
}

/// Reads one frame (`u64` length, then that many bytes) from `input`; `Ok(None)` at a clean end of the stream. The length is checked
/// against `max` before a byte of the frame is read.
fn read_frame(input: &mut impl Read, max: u64) -> Result<Option<Vec<u8>>, String> {
    let mut prefix = [0u8; 8];
    let mut got = 0;
    while got < 8 {
        match input.read(&mut prefix[got..]) {
            Ok(0) if got == 0 => return Ok(None),
            Ok(0) => return Err("the stream ended inside a length prefix".into()),
            Ok(n) => got += n,
            Err(e) => return Err(e.to_string()),
        }
    }
    let length = u64::from_le_bytes(prefix);
    if length > max {
        return Err(format!(
            "tooLarge: the frame is {length} bytes, more than the {max} this process takes"
        ));
    }
    let mut frame = Vec::new();
    let read = input
        .take(length)
        .read_to_end(&mut frame)
        .map_err(|e| e.to_string())?;
    if read as u64 != length {
        return Err("the stream ended inside a frame".into());
    }
    Ok(Some(frame))
}

fn write_frame(out: &mut impl Write, json: &str, bytes: &[u8]) -> io::Result<()> {
    let frame = arqlet_runtime::frame::join(json, bytes).unwrap_or_else(|| {
        arqlet_runtime::frame::join(
            "{\"ok\":false,\"error\":\"tooLarge\",\"reason\":\"the answer does not fit a frame (4 GiB minus 1)\"}",
            &[],
        )
        .unwrap_or_default()
    });
    out.write_all(&(frame.len() as u64).to_le_bytes())?;
    out.write_all(&frame)?;
    out.flush()
}

/// The framed mode: one message (alone) or a stream of them (with `--sessions`).
fn framed(with_sessions: bool) {
    let args: Vec<String> = std::env::args().collect();
    let max = args
        .iter()
        .position(|a| a == "--max-frame-bytes")
        .map(
            |i| match args.get(i + 1).and_then(|n| n.parse::<u64>().ok()) {
                Some(n) => n,
                None => {
                    eprintln!("--max-frame-bytes needs a whole number of bytes");
                    std::process::exit(2);
                }
            },
        )
        .unwrap_or(u64::from(u32::MAX));
    let limit = args
        .iter()
        .position(|a| a == "--session-bytes")
        .and_then(|i| args.get(i + 1))
        .and_then(|n| n.parse::<usize>().ok());
    let mut store = arqlet_runtime::session_store::SessionStore::with_limit(limit);
    let mut stdin = io::stdin().lock();
    let mut out = io::stdout().lock();
    loop {
        let frame = match read_frame(&mut stdin, max) {
            Ok(Some(frame)) => frame,
            Ok(None) => return,
            Err(reason) => {
                let error = if reason.starts_with("tooLarge") {
                    "tooLarge"
                } else {
                    "badFrame"
                };
                let answer =
                    serde_json::json!({"ok": false, "error": error, "reason": reason}).to_string();
                let _ = write_frame(&mut out, &answer, &[]);
                return;
            }
        };
        let (answer, bytes) = match arqlet_runtime::frame::split(&frame) {
            Ok((json, bytes)) if with_sessions => store.handle_framed(json, bytes),
            Ok((json, bytes)) => arqlet_runtime::dispatch_with(json, bytes),
            Err(reason) => (
                serde_json::json!({"ok": false, "error": "badFrame", "reason": reason}).to_string(),
                None,
            ),
        };
        if write_frame(&mut out, &answer, bytes.as_deref().unwrap_or_default()).is_err()
            || !with_sessions
        {
            return;
        }
    }
}
