#!/usr/bin/env python3
"""#352: what `neighbourhood`, `details` and `find` of one element cost in a resident session, against an anchored Cypher
query for the same answer, at 200 000 and 1 000 000 nodes (and what a `sample` profile of each shows with `--profile`).

Graph: `benchmarks/overview/generate.py` (code-index shaped, seed 1), written to `target/reads352/` (git-ignored). The
session: `import` (limit 10 000, abstracting first view, as `throughput.py`), one `payload` that gives every node the
properties `team` (a string, 1 000 values) and `size` (an integer), then the reads, each `--calls` times on other
targets: the median and the minimum are recorded. The anchored query is the answer of `neighbourhood` hops 1 in Cypher.

    cargo build --release --locked -p arqlet-runtime --bin layout-command --features query
    python3 benchmarks/scaling/reads.py --binary target/release/layout-command --sizes 200000 1000000 \
        --out benchmarks/results/reads-352-DATE.jsonl [--profile OPNAME]
"""
import argparse, json, os, random, statistics, subprocess, sys, time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(Path(__file__).resolve().parent))
from series import FIRST_VIEW, machine, generate  # noqa: E402
from throughput import Session, parse_sample  # noqa: E402

WORK = ROOT / "target/reads352"


def graph_of(n, seed=1):
    path = WORK / f"reads-{n}-s{seed}.json"
    WORK.mkdir(parents=True, exist_ok=True)
    if not path.exists():
        tmp = path.with_suffix(".tmp")
        tmp.write_text(json.dumps(generate(n, seed), separators=(",", ":")))
        tmp.rename(path)
    return path, json.loads(path.read_text())


def targets(graph, calls):
    """Deterministic targets: symbols with edges, files, and edges."""
    rng = random.Random(5)
    degree = {}
    for e in graph["edges"]:
        if e.get("target"):
            degree[e["source"]] = degree.get(e["source"], 0) + 1
            degree[e["target"]] = degree.get(e["target"], 0) + 1
    symbols = [n["id"] for n in graph["nodes"] if n["kind"] == "symbol" and 2 <= degree.get(n["id"], 0) <= 12]
    files = [n["id"] for n in graph["nodes"] if n["kind"] == "file"]
    edges = [e["id"] for e in graph["edges"] if e.get("target")]
    return rng.sample(symbols, calls), rng.sample(files, calls), rng.sample(edges, calls)


def requests(graph, calls):
    symbols, files, edges = targets(graph, calls)
    # A word in labels of symbols (`s1`, `s12`, ...): matches many; limit 20 as the default.
    ops = {
        "neighbourhood-1": [{"op": "neighbourhood", "nodeId": s} for s in symbols],
        "neighbourhood-2": [{"op": "neighbourhood", "nodeId": s, "hops": 2} for s in symbols],
        "neighbourhood-out-calls": [{"op": "neighbourhood", "nodeId": s, "direction": "out", "edgeKinds": ["call"]}
                                    for s in symbols],
        "details-symbol": [{"op": "details", "nodeId": s} for s in symbols],
        "details-file": [{"op": "details", "nodeId": f} for f in files],
        "details-edge": [{"op": "details", "edgeId": e} for e in edges],
        "find-label": [{"op": "find", "query": f"s{i}7"} for i in range(calls)],
        "find-id": [{"op": "find", "query": s.rsplit("/", 1)[0]} for s in symbols],
        "find-team": [{"op": "find", "query": f"t{i}7", "key": "team"} for i in range(calls)],
        "find-team-exact": [{"op": "find", "query": f"t{i}", "key": "team", "limit": 5} for i in range(calls)],
        "query-anchored": [{"op": "query", "query": "MATCH (a {id: $id})-[r]-(b) RETURN r.id, b.id", "params": {"id": s}}
                           for s in symbols],
    }
    return ops


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--binary", default=str(ROOT / "target/release/layout-command"))
    p.add_argument("--sizes", type=int, nargs="+", default=[200000])
    p.add_argument("--calls", type=int, default=7)
    p.add_argument("--out", required=True)
    p.add_argument("--profile", help="profile this operation (a key of the table) with sample")
    p.add_argument("--timeout", type=int, default=600)
    p.add_argument("--no-payload", action="store_true")
    p.add_argument("--import-options", default="{}", help="JSON merged over the first view's options, for example {\"communities\": 100}")
    p.add_argument("--reveal", type=int, default=0, help="reveal this many of the targets first (partial reveals, the drill-down)")
    p.add_argument("--ops", nargs="*", help="only these reads")
    p.add_argument("--label", default="", help="a name for the scenario in the rows")
    a = p.parse_args()
    out = open(a.out, "a")

    def write(row):
        out.write(json.dumps(row) + "\n")
        out.flush()

    write({"mode": "machine", **machine(), "binary": a.binary})
    for n in a.sizes:
        path, graph = graph_of(n)
        ops = requests(graph, a.calls)
        s = Session(a.binary)
        _, opened, _ = s.send(json.dumps({"session": "open"}), 60)
        sid = json.loads(opened)["session"]

        def send(request, timeout=a.timeout):
            line = f'{{"session":{sid},"request":{json.dumps(request, separators=(",", ":"))}}}'
            seconds, answer, _ = s.send(line, timeout)
            return seconds, answer

        raw = path.read_text()
        line = f'{{"session":{sid},"request":{{"op":"import","graph":{raw},"limit":10000,"options":{json.dumps({**FIRST_VIEW, **json.loads(a.import_options)})},"scene":false}}}}'
        t0 = time.perf_counter()
        _, answer, _ = s.send(line, a.timeout)
        write({"mode": "setup", "size": n, "step": "import", "seconds": round(time.perf_counter() - t0, 2),
               "ok": json.loads(answer).get("ok")})
        if not a.no_payload:
            nodes = {x["id"]: {"team": f"t{i % 1000}", "size": i % 97} for i, x in enumerate(graph["nodes"])}
            t0 = time.perf_counter()
            seconds, answer = send({"op": "payload", "scene": False, "set": {"nodes": nodes}})
            write({"mode": "setup", "size": n, "step": "payload", "seconds": round(seconds, 2),
                   "ok": json.loads(answer).get("ok")})
        if a.reveal:
            symbols = targets(graph, a.calls)[0][: a.reveal]
            t0 = time.perf_counter()
            for sym in symbols:
                seconds, answer = send({"op": "reveal", "nodeIds": [sym], "scene": False})
            write({"mode": "setup", "size": n, "step": "reveal", "count": len(symbols),
                   "seconds": round(time.perf_counter() - t0, 2), "ok": json.loads(answer).get("ok")})
        # One query first, so that the kept index exists when the reads are timed (the build is its own row).
        seconds, answer = send(ops["query-anchored"][0])
        write({"mode": "setup", "size": n, "step": "first-query", "seconds": round(seconds, 3),
               "ok": json.loads(answer).get("ok")})
        selected = [a.profile] if a.profile else (a.ops or list(ops))
        for name in selected:
            times, digest = [], None
            if a.profile:
                dest = WORK / f"{n}-{name}.sample.txt"
                sampler = subprocess.Popen(["sample", str(s.proc.pid), "8", "1", "-mayDie", "-file", str(dest)],
                                           stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
                time.sleep(0.5)
                end = time.time() + 6
                k = 0
                while time.time() < end:
                    send(ops[name][k % len(ops[name])])
                    k += 1
                sampler.wait()
                write({"mode": "profile", "size": n, "op": name, "calls": k,
                       "profile": parse_sample(dest.read_text(errors="replace"))})
                continue
            for request in ops[name]:
                seconds, answer = send(request)
                value = json.loads(answer)
                if not value.get("ok"):
                    write({"mode": "error", "size": n, "op": name, "answer": answer[:300].decode(errors="replace")})
                    break
                times.append(seconds)
            if times:
                write({"mode": "read", "scenario": a.label, "size": n, "op": name, "calls": len(times),
                       "medianMs": round(statistics.median(times) * 1000, 2),
                       "minMs": round(min(times) * 1000, 2), "maxMs": round(max(times) * 1000, 2),
                       "load": [round(x, 2) for x in os.getloadavg()]})
        s.close()


if __name__ == "__main__":
    main()
