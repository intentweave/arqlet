"""Loopback-only prototype server. No dependencies; native jobs are bounded."""
import argparse
import json
from http.server import ThreadingHTTPServer, SimpleHTTPRequestHandler
from pathlib import Path
from urllib.parse import unquote, urlsplit
import queue
import os
import secrets
import shutil
import subprocess
import threading
import time

ROOT = Path(__file__).resolve().parent
# The native engine: `ARQLET_LAYOUT_COMMAND` if set, else the optimised build `build.sh` makes (`target/fast`), else a
# debug build (several times slower on large graphs).
BINARY = Path(os.environ["ARQLET_LAYOUT_COMMAND"]) if os.environ.get("ARQLET_LAYOUT_COMMAND") else next(
    (path for path in (ROOT.parent.parent / "target" / profile / "layout-command" for profile in ("fast", "debug"))
     if path.exists()),
    ROOT.parent.parent / "target/fast/layout-command")
# Workspace packages are served read-only at this prefix; nothing else outside apps/playground is exposed.
PACKAGES_PREFIX = "/packages/"
PACKAGES_ROOT = (ROOT.parent.parent / "packages").resolve()
SLOTS = threading.BoundedSemaphore(2)
# Local examples (`--local-examples DIR`): data a developer keeps outside the repository and must not publish. Served
# read-only at this prefix straight from DIR; nothing is copied into the repository folder.
LOCAL_PREFIX = "/local/"
LOCAL = {"root": None, "index": []}


def local_index(root):
    """Every <name>.json in root as an example (an Arqlet graph, or an ELK graph with `children`); a <name>.meta.json
    beside it may give `title`, `description` and `overview: true` (offered on the overview page too)."""
    index = []
    for path in sorted(root.glob("*.json")):
        if path.name.endswith(".meta.json") or path.name == "index.json":
            continue
        meta_path = path.with_name(path.stem + ".meta.json")
        meta = json.loads(meta_path.read_text()) if meta_path.exists() else {}
        graph = json.loads(path.read_text())
        index.append({"name": "local-" + path.stem, "url": LOCAL_PREFIX + path.name,
                      "title": meta.get("title", path.stem) + " (local)",
                      "nodes": len(graph.get("nodes") or graph.get("children") or []),
                      "description": meta.get("description", "A local example (not in the repository)."),
                      "source": "local examples folder", "overview": bool(meta.get("overview")) and "nodes" in graph})
    return index
# Every operation handled by the Rust dispatcher; the backend adds no graph semantics.
OPERATIONS = {"import", "add", "toggle", "reveal", "filter", "overlayAdd", "closeGaps", "patch", "trace", "neighbourhood", "details", "find", "digest", "openScope", "openOverlay", "refreshOverlay", "overlayPiece", "expandScope", "refreshScope", "evictScope", "referenceBlocks", "compactBookmark", "readBookmark", "peek", "query", "queryWrite", "batch", "payload", "diff", "change", "changesSince", "build", "exportRows", "diffRows", "rowsToChange", "lookup", "join", "payloadColumns", "openIndex", "closeIndex", "exportIndex", "index", "layout", "layoutMode", "content", "memory", "fold", "release", "hold", "holdBudget", "direction", "refine", "structuredRefine", "configure", "optionDefaults", "measure", "liftRow", "dropRow", "shape", "scene", "sceneDifference", "move", "strategy", "routing", "metrics", "routeConflicts", "componentRefine", "containerRefine", "elkLayout", "cypherGraph", "overview", "overviewTrace", "overviewNeighbourhood", "refineProgressive", "intent", "restore", "port", "settle", "pin", "referenceCreate", "referenceRefresh", "referenceReroute", "referenceValidate", "referenceCanonical", "referenceSvg", "referenceFromSvg", "referenceReproduce", "referenceRepair", "communities", "lens"}
MAX_BODY = 64_000_000
# Operations a session runs on its own view (besides OPERATIONS): start it from a snapshot, hand its snapshot out.
# Provisional (#590): `sessionLimit` sets the byte cap of a session (`{"session": "open", "maxBytes": n}` does it on open).
SESSION_OPERATIONS = {"load", "export", "sessionLimit"}
MAX_SESSIONS = 32
# Provisional (#396): the operations on sources, views and the view cache (`POST /api/views`). The browser sees random keys for
# sources and views; the backend passes the time of leases (`now`, ms), the browser never does.
VIEW_OPERATIONS = {"openSource", "sourceRun", "sourceRead", "closeSource", "openView", "viewRun", "closeView", "viewCache", "cacheStats", "views"}
MAX_SOURCES = 16
MAX_VIEWS = 256
# The longest lease a client may ask for (ms), and how often the backend sweeps ended leases without a request (s).
MAX_LEASE_MS = 3_600_000
SWEEP_INTERVAL = 30
# Provisional (ADR 0023, R7): the most bytes the sessions may weigh together (estimated by the engine); beyond it the
# process drops the least recently used ones, which are then answered as unknown. ARQLET_SESSION_BYTES overrides it.
SESSION_BYTES = int(os.environ.get("ARQLET_SESSION_BYTES", str(2 << 30)))
SESSION_TIMEOUT = 15
# Provisional (#600, ADR 0046 section 3.3): a frame carries JSON beside bytes: `u32 jsonLength` (little-endian), the JSON, zero padding
# to a multiple of 8, then the bytes. The backend does not interpret the bytes: it passes them to the native process and back.
FRAME_TYPE = "application/vnd.arqlet.frame"


def frame_join(text, data=b""):
    raw = text.encode()
    end = 4 + len(raw)
    at = -(-end // 8) * 8
    return len(raw).to_bytes(4, "little") + raw + b"\0" * (at - end) + data


def frame_split(frame):
    """(JSON text, bytes) of a frame; ValueError when the buffer is not one."""
    if len(frame) < 4:
        raise ValueError("short frame")
    end = 4 + int.from_bytes(frame[:4], "little")
    if end > len(frame):
        raise ValueError("short frame")
    at = -(-end // 8) * 8
    if any(frame[end:min(at, len(frame))]):
        raise ValueError("frame padding")
    return frame[4:end].decode(), (frame[at:] if at <= len(frame) else b"")


def read_exactly(stream, n):
    data = b""
    while len(data) < n:
        chunk = stream.read(n - len(data))
        if not chunk:
            return None
        data += chunk
    return data
# Provisional (#837): the store sidecar, a Node process of the end-to-end example (needs Node 24 for `node:sqlite`).
SIDECAR = ROOT.parent.parent / "examples" / "e2e-store" / "sidecar.mjs"
NODE = os.environ.get("ARQLET_NODE", "node")
STORE_TIMEOUT = 15


class SessionHost:
    """Provisional (ADR 0019, step 3): sessions whose snapshot stays in one long-running native process
    (`layout-command --sessions`). Messages go to it one at a time; the browser sees random keys, never the process's
    numbers. A message that takes longer than SESSION_TIMEOUT restarts the process: every session is lost then, and
    the next message to one is answered as an unknown session."""

    def __init__(self):
        self.lock = threading.Lock()
        self.process = None
        self.answers = None
        self.keys = {}
        self.source_keys = {}
        self.view_keys = {}

    def _start(self):
        # Every message is a frame (`layout-command --framed --sessions`): JSON-only messages carry no bytes and answer as the text
        # protocol does, so the JSON paths of the page are unchanged.
        self.process = subprocess.Popen([str(BINARY), "--framed", "--sessions", "--session-bytes", str(SESSION_BYTES)],
                                        stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                        stderr=subprocess.DEVNULL)
        self.answers = queue.Queue()
        stdout, answers = self.process.stdout, self.answers

        def read_frames():
            while True:
                prefix = read_exactly(stdout, 8)
                if prefix is None:
                    return
                frame = read_exactly(stdout, int.from_bytes(prefix, "little"))
                if frame is None:
                    return
                answers.put(frame)
        threading.Thread(target=read_frames, daemon=True).start()
        self.keys = {}
        self.source_keys = {}
        self.view_keys = {}

    def _stop(self):
        if self.process:
            self.process.kill()
            self.process.wait()
        self.process = None
        self.keys = {}
        self.source_keys = {}
        self.view_keys = {}

    def _ask_framed(self, message, data=b""):
        """The process's answer to a message with bytes beside it: (answer, bytes)."""
        if self.process is None or self.process.poll() is not None:
            self._start()
        frame = frame_join(json.dumps(message), data)
        self.process.stdin.write(len(frame).to_bytes(8, "little") + frame)
        self.process.stdin.flush()
        try:
            text, out = frame_split(self.answers.get(timeout=SESSION_TIMEOUT))
            return json.loads(text), out
        except queue.Empty:
            self._stop()
            raise TimeoutError

    def _ask(self, message):
        return self._ask_framed(message)[0]

    def handle_views(self, body):
        """Provisional (#396): one request on sources, views or the view cache: (status, body). Handles are mapped to keys;
        the lease time is the backend's clock."""
        op = body.get("op")
        if not isinstance(op, str) or op not in VIEW_OPERATIONS:
            return 400, {"ok": False, "error": "Unsupported operation"}
        message = {k: v for k, v in body.items() if k not in ("source", "view", "now")}
        refused = self._refuse(op, body)
        if refused:
            return 400, {"ok": False, "error": refused}
        with self.lock:
            try:
                self._sweep()
                for field, keys in (("source", self.source_keys), ("view", self.view_keys)):
                    if field in body:
                        native = keys.get(body[field]) if isinstance(body[field], str) else None
                        if native is None:
                            return 404, {"ok": False, "error": "Unknown " + field, "unknown": field}
                        message[field] = native
                if op in ("openSource", "openView"):
                    # Keys of what the process dropped for its byte limit do not count.
                    self._reconcile()
                if op == "openSource" and len(self.source_keys) >= MAX_SOURCES:
                    return 503, {"ok": False, "error": "Too many sources; close one"}
                if op == "openView" and len(self.view_keys) >= MAX_VIEWS:
                    return 503, {"ok": False, "error": "Too many views; close one"}
                if op == "viewCache" and isinstance(message.get("cache"), dict):
                    message["cache"] = {**message["cache"], "now": int(time.monotonic() * 1000)}
                answer = self._ask({"request": message})
                if op == "openSource" and answer.get("ok"):
                    key = secrets.token_hex(16)
                    self.source_keys[key] = answer["source"]
                    answer["source"] = key
                elif op == "openView" and answer.get("ok") and "view" in answer:
                    key = secrets.token_hex(16)
                    self.view_keys[key] = answer["view"]
                    answer["view"] = key
                    answer["source"] = body["source"]
                elif op == "closeSource" and "source" in body:
                    self.source_keys.pop(body["source"], None)
                    self._reconcile()
                elif op == "closeView":
                    self.view_keys.pop(body["view"], None)
                elif op == "views":
                    self._reconcile()
                    return 200, {"ok": True, "sources": len(self.source_keys), "views": len(self.view_keys), "bytes": answer.get("bytes")}
                if answer.get("unknown") in ("source", "view"):
                    # Dropped by the process (limit): forget the key.
                    field = answer["unknown"]
                    (self.source_keys if field == "source" else self.view_keys).pop(body.get(field), None)
                    return 404, answer
                return (200 if answer.get("ok") else 400), answer
            except TimeoutError:
                return 504, {"ok": False, "error": "Time budget exceeded; the backend's sessions were restarted"}
            except (OSError, ValueError):
                self._stop()
                return 500, {"ok": False, "error": "Native binary missing or invalid result; rebuild demo"}

    @staticmethod
    def _refuse(op, body):
        """Why a request on sources, views or the cache is not passed on (None: it is). The engine refuses what a source or
        a view does not take; this is the backend's own allowlist, the one of /api/session."""
        def inner(request, allowed):
            if not isinstance(request, dict) or not isinstance(request.get("op"), str) or request.get("op") not in allowed:
                return "Unsupported operation"
        if op == "sourceRun":
            return inner(body.get("request"), {"patch", "payload", "change", "diff"})
        if op == "sourceRead":
            return inner(body.get("request"), {"query", "neighbourhood", "details", "find"})
        if op == "viewRun":
            return inner(body.get("request"), OPERATIONS | SESSION_OPERATIONS)
        if op == "openView" and not isinstance(body.get("request"), dict):
            return "`request` is required"
        if op == "viewCache":
            cache = body.get("cache")
            if not isinstance(cache, dict):
                return "`cache` is required"
            if cache.get("request") is not None:
                refused = inner(cache["request"], OPERATIONS | SESSION_OPERATIONS)
                if refused:
                    return refused
            lease = cache.get("lease")
            if lease is not None:
                ttl = lease.get("ttlMs") if isinstance(lease, dict) else None
                if not isinstance(ttl, int) or isinstance(ttl, bool) or not 0 < ttl <= MAX_LEASE_MS:
                    return f"lease.ttlMs must be a number from 1 to {MAX_LEASE_MS}"
            token = cache.get("leaseToken")
            if token is not None and not isinstance(token, str):
                return "leaseToken must be text"
        return None

    def _reconcile(self):
        """Forgets the keys of sources and views the process no longer holds (dropped for its byte limit, or leases that ended)."""
        if self.process is None or self.process.poll() is not None:
            self.source_keys, self.view_keys = {}, {}
            return
        listing = self._ask({"request": {"op": "views"}})
        sources = set(listing.get("sources", []))
        views = {v["view"] for v in listing.get("views", [])}
        self.source_keys = {k: n for k, n in self.source_keys.items() if n in sources}
        self.view_keys = {k: n for k, n in self.view_keys.items() if n in views}

    def _sweep(self):
        """Ends the leases that ran out by the backend's clock (no request needed), then reconciles. Holds the lock."""
        if self.process is None or self.process.poll() is not None:
            return
        self._ask({"request": {"op": "cacheSweep", "now": int(time.monotonic() * 1000)}})
        self._reconcile()

    def sweep(self):
        with self.lock:
            try:
                self._sweep()
            except (TimeoutError, OSError, ValueError):
                self._stop()

    def handle(self, body):
        """Answers one session message: (status, body)."""
        status, answer, _ = self.handle_with(body)
        return status, answer

    def handle_with(self, body, data=b""):
        """Answers one session message with bytes beside it: (status, body, bytes). The bytes go to the engine with the request
        (`{"op": "load", "bytes": true}`, `{"op": "import", "bytes": true}`) and its file comes back (`{"op": "export", "format":
        "binary"}`); a message that is not a request takes none."""
        session = body.get("session")
        with self.lock:
            try:
                if session == "open":
                    if data:
                        return 400, {"ok": False, "error": "unexpectedBytes", "reason": "only a request takes a buffer"}, b""
                    if len(self.keys) >= MAX_SESSIONS:
                        return 503, {"ok": False, "error": "Too many sessions; close one"}, b""
                    message = {"session": "open"}
                    if body.get("maxBytes") is not None:
                        cap = body["maxBytes"]
                        if isinstance(cap, bool) or not isinstance(cap, int) or cap < 1:
                            return 400, {"ok": False, "error": "maxBytes must be a whole number of at least 1"}, b""
                        message["maxBytes"] = cap
                    opened = self._ask(message)
                    key = secrets.token_hex(16)
                    self.keys[key] = opened["session"]
                    return 200, {"ok": True, "session": key}, b""
                native = self.keys.get(session) if isinstance(session, str) else None
                if native is None:
                    return 404, held_gone(body.get("request")) or {"ok": False, "error": "Unknown session"}, b""
                if data and (body.get("close") is True or not isinstance(body.get("request"), dict)):
                    return 400, {"ok": False, "error": "unexpectedBytes", "reason": "only a request takes a buffer"}, b""
                if body.get("close") is True:
                    self._ask({"session": native, "close": True})
                    del self.keys[session]
                    return 200, {"ok": True}, b""
                request = body.get("request")
                if not isinstance(request, dict) or not isinstance(request.get("op"), str) or request.get("op") not in OPERATIONS | SESSION_OPERATIONS:
                    return 400, {"ok": False, "error": "Unsupported operation"}, b""
                answer, out = self._ask_framed({"session": native, "request": request}, data)
                if answer.get("error") == "Unknown session":
                    # The process dropped it for the byte limit: forget the key too.
                    del self.keys[session]
                    return 404, held_gone(request) or answer, b""
                if answer.get("evictedSessions"):
                    live = set(self._ask({"sessions": "list"}).get("sessions", []))
                    for key in [k for k, n in self.keys.items() if n not in live]:
                        del self.keys[key]
                return (200 if answer.get("ok") else 400), answer, out
            except TimeoutError:
                return 504, {"ok": False, "error": "Time budget exceeded; the backend's sessions were restarted"}, b""
            except (OSError, ValueError):
                self._stop()
                return 500, {"ok": False, "error": "Native binary missing or invalid result; rebuild demo"}, b""


def held_gone(request):
    """ADR 0057: a request that names a held revision (`hold`, `base`/`head` with `hold`) of a session that is not there (lost with
    a restart of the sessions process, dropped, closed) is answered `gone`, never "Unknown session"."""
    if not isinstance(request, dict):
        return None
    for holder in (request, request.get("head"), request.get("base")):
        name = holder.get("hold") if isinstance(holder, dict) else None
        if isinstance(name, str):
            gone = {"ok": False, "error": "gone", "hold": name, "reason": "restarted"}
            parts = name.split(".")
            if len(parts) > 1 and parts[1].isdigit():
                gone["revision"] = int(parts[1])
            return gone
    return None


SESSIONS = SessionHost()


class StoreSidecar:
    """Provisional (#837, ADR 0042): the reference storage adapter of `examples/e2e-store` as a Node process (`sidecar.mjs`), opt-in
    (`--store GRAPH.json` or `ARQLET_STORE_GRAPH`). The page asks it for the blocks a scope session demands, so that in the split and
    the backend-only mode they come from SQL. Only `info` and `blocks` are forwarded; one message at a time, a message that takes
    longer than STORE_TIMEOUT restarts the process. Without a graph the sidecar does not exist and `/api/store` is 404."""
    OPERATIONS = {"info", "blocks"}

    def __init__(self):
        self.lock = threading.Lock()
        self.graph = None
        self.process = None
        self.answers = None

    def enable(self, graph):
        self.graph = Path(graph).resolve()

    @property
    def enabled(self):
        return self.graph is not None

    def available(self):
        return self.enabled and SIDECAR.exists() and shutil.which(NODE) is not None

    def stop(self):
        if self.process:
            self.process.kill()
            self.process.wait()
        self.process = None

    def ask(self, message):
        with self.lock:
            if self.process is None or self.process.poll() is not None:
                self.process = subprocess.Popen([shutil.which(NODE), str(SIDECAR), str(self.graph)], stdin=subprocess.PIPE,
                                                stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
                self.answers = queue.Queue()
                stdout, answers = self.process.stdout, self.answers
                threading.Thread(target=lambda: [answers.put(line) for line in stdout], daemon=True).start()
            self.process.stdin.write(json.dumps(message) + "\n")
            self.process.stdin.flush()
            try:
                return json.loads(self.answers.get(timeout=STORE_TIMEOUT))
            except queue.Empty:
                self.stop()
                raise TimeoutError

    def handle(self, body):
        if not self.available():
            return 404, {"ok": False, "error": "No store"}
        if not isinstance(body.get("op"), str) or body.get("op") not in self.OPERATIONS:
            return 400, {"ok": False, "error": "Unsupported store operation"}
        try:
            answer = self.ask(body)
        except TimeoutError:
            return 504, {"ok": False, "error": "Store time budget exceeded"}
        except (OSError, ValueError):
            self.stop()
            return 500, {"ok": False, "error": "Store failed"}
        # A refusal of the adapter (`stale`) is an answer, as for the engine's operations; the page decides what to do.
        return (200 if answer.get("ok") else 400), answer


STORE = StoreSidecar()

class Handler(SimpleHTTPRequestHandler):
    def __init__(self, *args, **kwargs):
        super().__init__(*args, directory=str(ROOT), **kwargs)

    def translate_path(self, path):
        route = unquote(urlsplit(path).path)
        if route.startswith(PACKAGES_PREFIX):
            target = (PACKAGES_ROOT / route[len(PACKAGES_PREFIX):]).resolve()
            if PACKAGES_ROOT in target.parents and target.is_file():
                return str(target)
            return str(PACKAGES_ROOT / ".not-found")  # no such file: the base class answers 404
        if route.startswith(LOCAL_PREFIX):
            root = LOCAL["root"]
            name = route[len(LOCAL_PREFIX):]
            if root is not None and "/" not in name and name.endswith(".json") and not name.endswith(".meta.json"):
                target = (root / name).resolve()
                if target.parent == root and target.is_file():
                    return str(target)
            return str(ROOT / ".not-found")
        return super().translate_path(path)

    def do_GET(self):
        if unquote(urlsplit(self.path).path) == LOCAL_PREFIX + "index.json":
            return self.reply(200, LOCAL["index"])
        return super().do_GET()

    def end_headers(self):
        self.send_header("Cache-Control", "no-store")
        super().end_headers()

    def reply(self, status, body):
        raw = json.dumps(body).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(raw)))
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        try:
            self.wfile.write(raw)
        except (BrokenPipeError, ConnectionResetError):
            pass

    def foreign(self):
        """The refusal of a request that does not come from this page (host and origin), or None."""
        host = f"127.0.0.1:{self.server.server_port}"
        if self.headers.get("Host") not in (host, f"localhost:{self.server.server_port}"):
            return 403, {"ok": False, "error": "Invalid host"}
        origin = self.headers.get("Origin")
        if origin and origin not in (f"http://{host}", f"http://localhost:{self.server.server_port}"):
            return 403, {"ok": False, "error": "Cross-origin request rejected"}
        return None

    def reply_frame(self, status, answer, data=b""):
        """An answer as a frame (the JSON text of `answer`, then the bytes beside it)."""
        raw = frame_join(json.dumps(answer), data)
        self.send_response(status)
        self.send_header("Content-Type", FRAME_TYPE)
        self.send_header("Content-Length", str(len(raw)))
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        try:
            self.wfile.write(raw)
        except (BrokenPipeError, ConnectionResetError):
            pass

    def post_frame(self):
        """Provisional (#600, ADR 0046 section 3.3): `POST /api/session-frame` is `/api/session` and `POST /api/frame` is `/api/op`
        with bytes beside the JSON: the body is a frame (`application/vnd.arqlet.frame`), and so is the answer. The backend does not
        interpret the bytes. The same allowlist, body limit, host and origin checks, slots and time limits as the JSON endpoints; the
        JSON endpoints are unchanged."""
        refused = self.foreign()
        if refused:
            return self.reply(*refused)
        if self.headers.get_content_type() not in (FRAME_TYPE, "application/octet-stream"):
            return self.reply(415, {"ok": False, "error": "A frame is required"})
        try:
            length = int(self.headers.get("Content-Length", "0"))
            if not 0 < length <= MAX_BODY:
                return self.reply(413, {"ok": False, "error": "Request too large or empty"})
            self.connection.settimeout(10)
            text, data = frame_split(self.rfile.read(length))
            request = json.loads(text)
        except (ValueError, TimeoutError, UnicodeDecodeError):
            return self.reply(400, {"ok": False, "error": "Invalid request"})
        if not isinstance(request, dict):
            return self.reply(400, {"ok": False, "error": "Invalid request"})
        if self.path == "/api/session-frame":
            status, answer, out = SESSIONS.handle_with(request, data)
            return self.reply_frame(status, answer, out)
        if not isinstance(request.get("op"), str) or request.get("op") not in OPERATIONS:
            return self.reply_frame(400, {"ok": False, "error": "Unsupported operation"})
        if not SLOTS.acquire(blocking=False):
            return self.reply_frame(503, {"ok": False, "error": "Backend busy; retry later"})
        try:
            frame = frame_join(json.dumps(request), data)
            result = subprocess.run([str(BINARY), "--framed", "--max-frame-bytes", str(MAX_BODY * 2)],
                                    input=len(frame).to_bytes(8, "little") + frame, capture_output=True, timeout=15)
            if result.returncode or len(result.stdout) < 8:
                return self.reply_frame(500, {"ok": False, "error": "Native computation failed"})
            size = int.from_bytes(result.stdout[:8], "little")
            answer, out = frame_split(result.stdout[8:8 + size])
            response = json.loads(answer)
            self.reply_frame(200 if response.get("ok") else 400, response, out)
        except subprocess.TimeoutExpired:
            self.reply_frame(504, {"ok": False, "error": "Refinement time budget exceeded"})
        except (OSError, ValueError):
            self.reply_frame(500, {"ok": False, "error": "Native binary missing or invalid result; rebuild demo"})
        finally:
            SLOTS.release()

    def do_POST(self):
        if self.path in ("/api/frame", "/api/session-frame"):
            return self.post_frame()
        if self.path not in ("/api/op", "/api/session", "/api/views", "/api/store"):
            return self.reply(404, {"ok": False, "error": "Unknown endpoint"})
        refused = self.foreign()
        if refused:
            return self.reply(*refused)
        if self.headers.get_content_type() != "application/json":
            return self.reply(415, {"ok": False, "error": "JSON required"})
        try:
            length = int(self.headers.get("Content-Length", "0"))
            if not 0 < length <= MAX_BODY:
                return self.reply(413, {"ok": False, "error": "Request too large or empty"})
            self.connection.settimeout(10)
            request = json.loads(self.rfile.read(length))
            if self.path == "/api/views":
                if not isinstance(request, dict):
                    return self.reply(400, {"ok": False, "error": "Invalid request"})
                return self.reply(*SESSIONS.handle_views(request))
            if self.path == "/api/store":
                if not isinstance(request, dict):
                    return self.reply(400, {"ok": False, "error": "Invalid request"})
                return self.reply(*STORE.handle(request))
            if self.path == "/api/session":
                if not isinstance(request, dict):
                    return self.reply(400, {"ok": False, "error": "Invalid request"})
                return self.reply(*SESSIONS.handle(request))
            if not isinstance(request, dict) or not isinstance(request.get("op"), str) or request.get("op") not in OPERATIONS:
                return self.reply(400, {"ok": False, "error": "Unsupported operation"})
        except (ValueError, TimeoutError):
            return self.reply(400, {"ok": False, "error": "Invalid request"})
        if not SLOTS.acquire(blocking=False):
            return self.reply(503, {"ok": False, "error": "Backend busy; retry later"})
        try:
            result = subprocess.run([str(BINARY)], input=json.dumps(request), text=True, capture_output=True, timeout=15)
            if result.returncode:
                return self.reply(500, {"ok": False, "error": "Native computation failed"})
            response = json.loads(result.stdout)
            self.reply(200 if response.get("ok") else 400, response)
        except subprocess.TimeoutExpired:
            self.reply(504, {"ok": False, "error": "Refinement time budget exceeded"})
        except (OSError, ValueError):
            self.reply(500, {"ok": False, "error": "Native binary missing or invalid result; rebuild demo"})
        finally:
            SLOTS.release()

if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--port", type=int, default=8765)
    parser.add_argument("--local-examples", type=Path, default=None,
                        help="folder of local examples (outside the repository), served at /local/")
    parser.add_argument("--store", type=Path, default=Path(os.environ["ARQLET_STORE_GRAPH"]) if os.environ.get("ARQLET_STORE_GRAPH") else None,
                        help="graph file served by the store sidecar (examples/e2e-store, needs Node 24): scope sessions then read their blocks from it")
    args = parser.parse_args()
    if args.store is not None:
        STORE.enable(args.store)
        print(f"Store sidecar: {args.store}" + ("" if STORE.available() else " (Node or sidecar.mjs missing: /api/store answers 404)"), flush=True)
    if args.local_examples is not None:
        LOCAL["root"] = args.local_examples.resolve()
        LOCAL["index"] = local_index(LOCAL["root"])
        print(f"Local examples: {len(LOCAL['index'])} from {LOCAL['root']}", flush=True)
    print(f"Arqlet: http://127.0.0.1:{args.port}", flush=True)
    def sweeper():
        while True:
            time.sleep(SWEEP_INTERVAL)
            SESSIONS.sweep()
    threading.Thread(target=sweeper, daemon=True).start()
    ThreadingHTTPServer(("127.0.0.1", args.port), Handler).serve_forever()
