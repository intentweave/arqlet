//! Provisional (ADR 0019 step 3, ADR 0023 R7): the sessions of a long-running backend process (`layout-command
//! --sessions`), with a limit in bytes over all of them. After every message the session that ran it is weighed again
//! (`EngineSession::heap_estimate`); while the sessions together weigh more than the limit, the least recently used one
//! other than the one that just ran is dropped, and a later message to it is answered as an unknown session, as after a
//! restart of the process. The store is synchronous and holds no thread, clock or I/O: the host reads the lines and
//! bounds the time of a message.
use crate::engine_session::EngineSession;
use serde_json::{json, Value};
use std::collections::BTreeMap;

struct Kept {
    session: EngineSession,
    /// The weight after its last message.
    bytes: usize,
    /// The message number of its last use (larger is more recent).
    used: u64,
}

/// The request of a message: a value (`handle`) or its text as it came (`handle_line`; `None` when the message has none or
/// it is `null`).
enum Body<'a> {
    Value(&'a Value),
    Text(Option<&'a str>),
}

/// What a session answered, as a value or as text.
enum Answer {
    Value(Value),
    Text(String),
}

impl Answer {
    fn into_text(self) -> String {
        match self {
            Answer::Value(v) => v.to_string(),
            Answer::Text(t) => t,
        }
    }

    fn into_value(self) -> Value {
        match self {
            Answer::Value(v) => v,
            Answer::Text(t) => serde_json::from_str(&t).unwrap_or(Value::Null),
        }
    }
}

/// The text of a request as the engine reads it. As the value route wrote it (`Value::to_string`) for an `estimate`,
/// whose answer depends on the length of its request, and for no request at all (`null`); as it came otherwise.
fn text_of(text: Option<&str>) -> std::borrow::Cow<'_, str> {
    match text {
        None => "null".into(),
        Some(t) if crate::estimate::is_estimate(t) => serde_json::from_str::<Value>(t)
            .map(|v| v.to_string())
            .map_or(t.into(), Into::into),
        Some(t) => t.into(),
    }
}

/// The open sessions of a backend process.
#[derive(Default)]
pub struct SessionStore {
    open: BTreeMap<u64, Kept>,
    next: u64,
    clock: u64,
    /// The most bytes the sessions may weigh together; `None` for no limit.
    limit: Option<usize>,
    /// How many sessions were dropped for the limit so far.
    evicted: u64,
    /// Provisional (#396): the sources, views and view cache of the process (`shared_views::ops`), beside the sessions.
    views: crate::shared_views::SharedViewStore,
}

impl SessionStore {
    /// A store with a limit in bytes over all its sessions (`None`: no limit).
    pub fn with_limit(limit: Option<usize>) -> Self {
        SessionStore {
            limit,
            views: crate::shared_views::SharedViewStore::with_limit(limit),
            ..Default::default()
        }
    }

    /// The sessions' weight together, as last measured.
    pub fn bytes(&self) -> usize {
        self.open.values().map(|k| k.bytes).sum()
    }

    /// One budget for the process (#396): `limit` covers the sessions and the view store together. A request on the view store
    /// runs with what the sessions leave of it (`limit` minus their weight, never below 0), and a session request that finds
    /// sessions and views over the limit drops sessions (least recently used first), as before. The view store evicts its own
    /// views by the same rule when it next grows. Sessions' bytes are measured after their request, views' on their own.
    pub fn budget_bytes(&self) -> usize {
        self.bytes() + self.views.bytes()
    }

    /// The process's sources, views and view cache (provisional, #396).
    pub fn views(&self) -> &crate::shared_views::SharedViewStore {
        &self.views
    }

    pub fn len(&self) -> usize {
        self.open.len()
    }

    pub fn is_empty(&self) -> bool {
        self.open.is_empty()
    }

    /// Answers one message of the line protocol (see `layout-command`): `{"session": "open"}`, `{"session": id, "request":
    /// …}`, `{"session": id, "close": true}`, `{"request": …}` without a session, `{"sessions": "list"}`.
    pub fn handle(&mut self, message: &Value) -> String {
        self.handle_parts(
            &message["session"],
            &message["sessions"],
            &message["close"],
            &message["maxBytes"],
            Body::Value(&message["request"]),
        )
    }

    /// `handle` for a line of text (provisional, #263): the message is read without a JSON value of the whole line, so the
    /// request in it (an import carries a whole graph, which as a value takes 10 times its text) goes to its session as
    /// text and is read straight into its types there. The same answers as `handle` on the line's value; a line this
    /// reading refuses (not an object, a field twice) is read the general way, with the errors it has always given.
    pub fn handle_line(&mut self, line: &str) -> String {
        /// The fields of a message; the request stays text.
        #[derive(serde::Deserialize)]
        struct Message<'a> {
            #[serde(default)]
            session: Value,
            #[serde(default)]
            sessions: Value,
            #[serde(default)]
            close: Value,
            #[serde(default, rename = "maxBytes")]
            max_bytes: Value,
            #[serde(default, borrow)]
            request: Option<&'a serde_json::value::RawValue>,
        }
        // Only an object: serde reads a struct from an array too, field by field, and `["open"]` would open a session.
        let typed = if crate::protocol::is_object_text(line) {
            serde_json::from_str::<Message>(line).ok()
        } else {
            None
        };
        match typed {
            Some(message) => self.handle_parts(
                &message.session,
                &message.sessions,
                &message.close,
                &message.max_bytes,
                Body::Text(message.request.map(|r| r.get())),
            ),
            None => match serde_json::from_str::<Value>(line) {
                Err(e) => json!({"ok": false, "error": e.to_string()}).to_string(),
                Ok(message) => self.handle(&message),
            },
        }
    }

    /// Provisional (#600, ADR 0046 section 3.3): `handle_line` for a framed message (`layout-command --framed --sessions`): the message
    /// is the JSON of the frame, with the bytes of the frame beside it, and the answer is the JSON text and the bytes beside it (a
    /// snapshot or graph file). `{"session": id, "request": {…}}` runs `EngineSession::run_framed` (a request that takes no buffer is
    /// refused when it has one); `{"request": {…}}` without a session runs `dispatch_with`; a message that opens, closes or lists
    /// takes no buffer. Another message is answered as `handle_line` answers it, and the limit of the store is kept as it is for a
    /// line.
    pub fn handle_framed(&mut self, message: &str, bytes: &[u8]) -> (String, Option<Vec<u8>>) {
        /// The fields of a message that decide the route; the request stays text, as `handle_line` reads it.
        #[derive(serde::Deserialize)]
        struct Message<'a> {
            #[serde(default)]
            session: Value,
            #[serde(default)]
            close: Value,
            #[serde(default, borrow)]
            request: Option<&'a serde_json::value::RawValue>,
        }
        let unexpected = || {
            (
                json!({"ok": false, "error": "unexpectedBytes",
                    "reason": "only a request (in a session or without one) takes a buffer"})
                .to_string(),
                None,
            )
        };
        let typed = if crate::protocol::is_object_text(message) {
            serde_json::from_str::<Message>(message).ok()
        } else {
            None
        };
        let request = typed
            .as_ref()
            .and_then(|m| m.request)
            .map(|r| r.get())
            .filter(|r| *r != "null");
        // A request that uses no buffer in either direction is the line protocol's, byte for byte: the text of the request goes on
        // as it came, and is read once. The words `bytes` and `binary` are what the framed operations carry.
        let framed_request =
            request.is_some_and(|r| r.contains("\"bytes\"") || r.contains("\"binary\""));
        let (Some(m), Some(request)) = (typed, request) else {
            return if bytes.is_empty() {
                (self.handle_line(message), None)
            } else {
                unexpected()
            };
        };
        match &m.session {
            Value::Number(n) if m.close.as_bool() != Some(true) => {
                if bytes.is_empty() && !framed_request {
                    return (self.handle_line(message), None);
                }
                self.clock += 1;
                let Some(id) = n.as_u64() else {
                    return (
                        json!({"ok": false, "error": "Invalid session"}).to_string(),
                        None,
                    );
                };
                let Some(kept) = self.open.get_mut(&id) else {
                    return (
                        crate::holds::gone_with_session(request).unwrap_or_else(|| {
                            json!({"ok": false, "error": "Unknown session"}).to_string()
                        }),
                        None,
                    );
                };
                let (answer, out) = kept.session.run_framed(request, bytes);
                kept.bytes = kept.session.heap_estimate();
                kept.used = self.clock;
                let dropped = self.keep_within_limit(id);
                if dropped == 0 {
                    return (answer, out);
                }
                let mut answer: Value = serde_json::from_str(&answer).unwrap_or(Value::Null);
                answer["evictedSessions"] = json!(dropped);
                (answer.to_string(), out)
            }
            Value::Null if !bytes.is_empty() => {
                self.clock += 1;
                crate::dispatch_with(request, bytes)
            }
            _ if bytes.is_empty() => (self.handle_line(message), None),
            _ => unexpected(),
        }
    }

    fn handle_parts(
        &mut self,
        session: &Value,
        sessions: &Value,
        close: &Value,
        max_bytes: &Value,
        request: Body<'_>,
    ) -> String {
        self.clock += 1;
        // The ids of the open sessions (a host that keeps its own keys learns which ones the limit dropped).
        if sessions.as_str() == Some("list") {
            let ids: Vec<u64> = self.open.keys().copied().collect();
            return json!({"ok": true, "sessions": ids, "bytes": self.bytes(), "evicted": self.evicted})
                .to_string();
        }
        match session {
            Value::String(s) if s == "open" => {
                self.next += 1;
                let mut session = EngineSession::new();
                // Provisional (#590): `{"session": "open", "maxBytes": n}` gives the session a byte cap (see `crate::cap`).
                if !max_bytes.is_null() {
                    match max_bytes.as_u64().filter(|n| *n >= 1) {
                        Some(n) => {
                            session.set_max_bytes(Some(n));
                        }
                        None => {
                            self.next -= 1;
                            return json!({"ok": false, "error": "maxBytes must be a whole number of at least 1"})
                                .to_string();
                        }
                    }
                }
                self.open.insert(
                    self.next,
                    Kept {
                        session,
                        bytes: 0,
                        used: self.clock,
                    },
                );
                json!({"ok": true, "session": self.next}).to_string()
            }
            Value::Number(n) => match (n.as_u64(), close.as_bool()) {
                (Some(id), Some(true)) => {
                    self.open.remove(&id);
                    json!({"ok": true}).to_string()
                }
                (Some(id), _) => {
                    let Some(kept) = self.open.get_mut(&id) else {
                        let text = match &request {
                            Body::Text(text) => text_of(*text).into_owned(),
                            Body::Value(v) => v.to_string(),
                        };
                        return crate::holds::gone_with_session(&text).unwrap_or_else(|| {
                            json!({"ok": false, "error": "Unknown session"}).to_string()
                        });
                    };
                    let answer = match request {
                        Body::Value(v) => Answer::Value(kept.session.run_value(v)),
                        Body::Text(text) => Answer::Text(kept.session.run(&text_of(text))),
                    };
                    kept.bytes = kept.session.heap_estimate();
                    kept.used = self.clock;
                    let dropped = self.keep_within_limit(id);
                    if dropped == 0 {
                        return answer.into_text();
                    }
                    // Says that other sessions were dropped for the limit (they answer as unknown from now on).
                    let mut answer = answer.into_value();
                    answer["evictedSessions"] = json!(dropped);
                    answer.to_string()
                }
                _ => json!({"ok": false, "error": "Invalid session"}).to_string(),
            },
            Value::Null => {
                // Provisional (#396): a request on sources, views or the view cache goes to the process's view store.
                let text = match request {
                    Body::Value(v) => v.to_string().into(),
                    Body::Text(text) => text_of(text),
                };
                self.views
                    .set_limit(self.limit.map(|l| l.saturating_sub(self.bytes())));
                self.views
                    .dispatch(&text)
                    .unwrap_or_else(|| crate::dispatch(&text))
            }
            _ => json!({"ok": false, "error": "Invalid session"}).to_string(),
        }
    }

    /// Drops the least recently used sessions other than `current` while the store weighs more than its limit; answers how
    /// many were dropped.
    fn keep_within_limit(&mut self, current: u64) -> usize {
        let Some(limit) = self.limit else { return 0 };
        let mut dropped = 0;
        while self.budget_bytes() > limit {
            let oldest = self
                .open
                .iter()
                // Only sessions that hold something: dropping an empty one (just opened, its import still to come) frees
                // nothing and takes it from the client that opened it.
                .filter(|(id, k)| **id != current && k.bytes > 0)
                .min_by_key(|(id, k)| (k.used, **id))
                .map(|(id, _)| *id);
            match oldest {
                Some(id) => {
                    self.open.remove(&id);
                    self.evicted += 1;
                    dropped += 1;
                }
                // Only the current session (and empty ones) are left: it stays, however heavy (the host's time limit
                // and its own `release` are what bound it).
                None => break,
            }
        }
        dropped
    }

    /// How many sessions were dropped for the limit so far.
    pub fn evicted(&self) -> u64 {
        self.evicted
    }
}
