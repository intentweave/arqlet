#!/usr/bin/env python3
"""Warm start from a stored snapshot (#305, step 1): `load` of an exported snapshot against `import` of the graph.

Graphs: the `throughput.py` datasets (`benchmarks/overview/generate.py`, seed 1, git-ignored under benchmarks/datasets),
first view as in `series.py` (`levelOfDetail {nodes 1000, edges 3000}`, `liftEdges`, limit 10 000).

Per size: one `layout-command --sessions` process imports the graph and exports the snapshot (kept under target/warm-start,
never in the repository: whole with its source graph, and lean: the source graph left out, `sourceDigest` in its place).
Then, per repetition and variant, a fresh process (`/usr/bin/time -l`: the process's true peak resident memory, the memory
a cold worker needs) gets ONE message and answers it:

  import          the graph as `import` (no scene: what the source cache does)
  load-whole      `load` of the snapshot with its source graph (no scene)
  load-lean       `load` of the lean snapshot (no scene)
  load-whole-scene   the same with the scene in the answer

Time is the message's wall time (line written to line read). The 1-minute load is recorded before each row. `--profile`
(one extra repetition per load variant, macOS `sample`) splits the process's time by call-tree category as `throughput.py`
does: `json parse` against everything else.

    cargo build --release -p arqlet-runtime --bin layout-command --locked
    python3 benchmarks/scaling/warm_start.py --sizes 100000 1000000 --reps 3 --out benchmarks/results/warm-start-DATE.jsonl
"""
import argparse, json, os, platform, queue, re, subprocess, sys, threading, time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(Path(__file__).resolve().parent))
from series import FIRST_VIEW, machine  # noqa: E402
from throughput import dataset, parse_sample, wait_for_load  # noqa: E402

BINARY = ROOT / "target/release/layout-command"
WORK = ROOT / "target/warm-start"


class Proc:
    """One `layout-command --sessions` process under `/usr/bin/time -l`, a reader thread for time-limited answers."""

    def __init__(self):
        linux = platform.system() == "Linux"
        self.linux = linux
        self.proc = subprocess.Popen(["/usr/bin/time", "-v" if linux else "-l", str(BINARY), "--sessions"],
                                     stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        self.lines = queue.Queue()
        self.err = b""
        threading.Thread(target=self._read, daemon=True).start()
        threading.Thread(target=self._read_err, daemon=True).start()

    def _read(self):
        for line in self.proc.stdout:
            self.lines.put(line)
        self.lines.put(None)

    def _read_err(self):
        self.err = self.proc.stderr.read()

    def send(self, line, timeout):
        started = time.perf_counter()
        try:
            self.proc.stdin.write(line if isinstance(line, bytes) else line.encode())
            self.proc.stdin.write(b"\n")
            self.proc.stdin.flush()
            answer = self.lines.get(timeout=timeout)
        except (queue.Empty, BrokenPipeError):
            answer = None
        return time.perf_counter() - started, answer

    def finish(self):
        """Closes the process; its peak resident bytes."""
        try:
            self.proc.stdin.close()
            self.proc.wait(timeout=60)
        except Exception:
            self.proc.kill()
            self.proc.wait()
        time.sleep(0.2)
        text = self.err.decode(errors="replace")
        m = re.search(r"Maximum resident set size \(kbytes\): (\d+)" if self.linux else r"(\d+)\s+maximum resident set size", text)
        return (int(m.group(1)) * (1024 if self.linux else 1)) if m else None


def open_session(p, timeout):
    _, answer = p.send('{"session":"open"}', timeout)
    return json.loads(answer)["session"]


def request_line(sid, body_text):
    return b'{"session":' + str(sid).encode() + b',"request":' + body_text + b"}"


def prepare(n, graph_text, timeout):
    """Imports, exports the snapshot (whole and lean) to WORK; the sizes of both."""
    WORK.mkdir(parents=True, exist_ok=True)
    whole, lean = WORK / f"{n}.whole.json", WORK / f"{n}.lean.json"
    p = Proc()
    sid = open_session(p, 60)
    body = json.dumps({"op": "import", "limit": 10000, "options": FIRST_VIEW, "scene": False})[:-1] + ',"graph":' + graph_text + "}"
    seconds, answer = p.send(request_line(sid, body.encode()), timeout)
    assert answer and json.loads(answer)["ok"], "import failed"
    _, answer = p.send(request_line(sid, b'{"op":"export"}'), timeout)
    prefix = b'{"ok":true,"snapshot":'
    assert answer.startswith(prefix), answer[:80]
    snapshot = answer.rstrip(b"\n")[len(prefix):-1]
    whole.write_bytes(snapshot)
    _, digest = p.send(request_line(sid, b'{"op":"digest"}'), timeout)
    digest = json.loads(digest)
    p.finish()
    value = json.loads(snapshot)
    value.pop("sourceGraph", None)
    value["sourceDigest"] = digest.get("digest") or digest.get("sourceDigest")
    lean.write_text(json.dumps(value, separators=(",", ":")))
    return whole, lean, {"wholeBytes": whole.stat().st_size, "leanBytes": lean.stat().st_size, "digest": value["sourceDigest"],
                         "viewNodes": len(value.get("graph", {}).get("nodes", [])), "revision": value.get("revision")}


def measure(name, body, args, load_extra, profile=None):
    p = Proc()
    sid = open_session(p, 60)
    load = [round(x, 2) for x in os.getloadavg()]
    sampler = None
    if profile:
        # `/usr/bin/time` is the process we started; the engine is its child.
        child = subprocess.run(["pgrep", "-P", str(p.proc.pid)], capture_output=True, text=True).stdout.split()
        sampler = subprocess.Popen(["sample", child[0] if child else str(p.proc.pid), str(profile["duration"]), "1", "-mayDie", "-file", str(profile["out"])],
                                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        time.sleep(0.5)
    seconds, answer = p.send(request_line(sid, body), args.timeout)
    if sampler:
        try:
            sampler.wait(timeout=profile["duration"] + 300)
        except subprocess.TimeoutExpired:
            sampler.kill()
            sampler.wait()
    row = {"variant": name, "seconds": round(seconds, 3), "load": load, **load_extra}
    if answer is None:
        row["status"] = "timeout"
    else:
        value = json.loads(answer)
        row.update({"ok": value.get("ok"), "answerBytes": len(answer)})
        if not value.get("ok"):
            row["error"] = str(value.get("error"))[:300]
    row["peakResident"] = p.finish()
    return row


def follow_up(body, name, args):
    """`load-whole`, then a second message in the same process: the cost of `digest` (what the cache's verification asks for)
    and of `export` (what storing a snapshot asks for) on a session that was started from a snapshot."""
    p = Proc()
    sid = open_session(p, 60)
    load = [round(x, 2) for x in os.getloadavg()]
    seconds, answer = p.send(request_line(sid, body), args.timeout)
    rows = []
    for message in (b'{"op":"digest"}', b'{"op":"export"}', b'{"op":"memory"}'):
        started_load = [round(x, 2) for x in os.getloadavg()]
        seconds2, answer2 = p.send(request_line(sid, message), args.timeout)
        rows.append({"variant": f"{name}+{json.loads(message)['op']}", "seconds": round(seconds2, 3), "load": started_load,
                     "answerBytes": len(answer2) if answer2 else None})
    peak = p.finish()
    for r in rows:
        r["peakResident"] = peak
    return rows


def verify(n, graph_text, whole_bytes, args):
    """Byte equality on the native engine: a session that imported the graph and a fresh process that loaded its exported
    snapshot answer `scene`, `export` and a `toggle` of the first collapsed container (with its scene) with the same bytes."""
    answers = {}
    for name in ("imported", "loaded"):
        p = Proc()
        sid = open_session(p, 60)
        if name == "imported":
            body = (json.dumps({"op": "import", "limit": 10000, "options": FIRST_VIEW, "scene": False})[:-1] + ',"graph":' + graph_text + "}").encode()
        else:
            body = b'{"op":"load","scene":false,"snapshot":' + whole_bytes + b"}"
        _, first = p.send(request_line(sid, body), args.timeout)
        collapsed = json.loads(first).get("collapsedIds", [])
        out = {}
        for key, message in (("scene", b'{"op":"scene"}'), ("export", b'{"op":"export"}'),
                             ("toggle", json.dumps({"op": "toggle", "nodeId": collapsed[0]}).encode() if collapsed else b'{"op":"scene"}'),
                             ("exportAfterToggle", b'{"op":"export"}')):
            _, answer = p.send(request_line(sid, message), args.timeout)
            out[key] = answer
        p.finish()
        answers[name] = out
    return {key: {"equal": answers["imported"][key] == answers["loaded"][key], "bytes": len(answers["imported"][key])}
            for key in answers["imported"]}


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--sizes", type=int, nargs="+", default=[100000, 1000000])
    ap.add_argument("--reps", type=int, default=3)
    ap.add_argument("--seed", type=int, default=1)
    ap.add_argument("--timeout", type=int, default=900)
    ap.add_argument("--max-load", type=float, default=4.0)
    ap.add_argument("--max-wait", type=int, default=120)
    ap.add_argument("--profile", action="store_true")
    ap.add_argument("--only-extras", action="store_true", help="skip the repetitions of the variants (with --profile/--extras: only those)")
    ap.add_argument("--reuse", action="store_true", help="use the snapshots already under target/warm-start")
    ap.add_argument("--verify", action="store_true", help="byte equality of a loaded session with the session that exported the snapshot")
    ap.add_argument("--extras", action="store_true", help="digest, export and memory after a load (one more process per repetition)")
    ap.add_argument("--out", required=True)
    args = ap.parse_args()
    out = Path(args.out)
    f = out.open("a")

    def write(row):
        f.write(json.dumps(row) + "\n")
        f.flush()
        print(json.dumps(row)[:300], flush=True)

    write({"machine": machine(), "firstView": FIRST_VIEW, "seed": args.seed, "binary": str(BINARY.relative_to(ROOT))})
    for n in args.sizes:
        _, graph_text, sha = dataset(n, args.seed)
        whole, lean = WORK / f"{n}.whole.json", WORK / f"{n}.lean.json"
        if args.reuse and whole.exists() and lean.exists():
            sizes = {"wholeBytes": whole.stat().st_size, "leanBytes": lean.stat().st_size, "reused": True}
        else:
            whole, lean, sizes = prepare(n, graph_text, args.timeout)
        write({"size": n, "graphSha256": sha, "graphBytes": len(graph_text), **sizes})
        if args.verify:
            write({"size": n, "rep": "verify", "verify": verify(n, graph_text, whole.read_bytes(), args)})
        import_body = (json.dumps({"op": "import", "limit": 10000, "options": FIRST_VIEW, "scene": False})[:-1] + ',"graph":' + graph_text + "}").encode()
        del graph_text
        whole_bytes, lean_bytes = whole.read_bytes(), lean.read_bytes()
        load_body = lambda snap, scene: b'{"op":"load","scene":' + (b"true" if scene else b"false") + b',"snapshot":' + snap + b"}"
        variants = [("import", import_body), ("load-whole", load_body(whole_bytes, False)),
                    ("load-lean", load_body(lean_bytes, False)), ("load-whole-scene", load_body(whole_bytes, True))]
        for rep in range(0 if args.only_extras else args.reps):
            for name, body in variants:
                waited = wait_for_load(args.max_load, args.max_wait)
                write({"size": n, "rep": rep, **measure(name, body, args, waited)})
        if args.extras:
            for rep in range(args.reps):
                for row in follow_up(variants[1][1], "load-whole", args):
                    write({"size": n, "rep": rep, **row})
        if args.profile:
            WORK.mkdir(parents=True, exist_ok=True)
            for name, body in variants[:3]:
                path = WORK / f"{n}-{name}.sample.txt"
                row = measure(name, body, args, {"profiled": True}, {"duration": 20 if n <= 100000 else 120, "out": path})
                if path.exists():
                    row["profile"] = parse_sample(path.read_text(errors="replace"))
                    row["profile"].pop("top", None)
                write({"size": n, "rep": "profile", **row})


if __name__ == "__main__":
    main()
