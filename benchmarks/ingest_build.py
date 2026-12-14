#!/usr/bin/env python3
"""#588: peak memory and CPU of `build` (begin, append, seal) against `import` of the same graph, in one `layout-command --sessions`
process each. Standard library only; macOS `/usr/bin/time -l` (maximum resident set size, instructions retired, user and sys time).

    python3 benchmarks/ingest_build.py GRAPH.json [--batch 10000] [--runs 3] [--bin target/release/layout-command] [--out FILE.jsonl]

Both modes sort nodes and edges by id (what a seal does), use `limit` 10000 (the most an import takes; the session is a bounded one, as for any graph of this size) and `layout: "defer"` so that the measure is the construction of the
revision and not a layout, and the answer of `import` and of `seal` (without its `build` field) must be `ok` and the same bytes (checked). The requests are
written to files in a temporary folder first, so the driver's own memory is not in the figure; the process reads them as lines.
"""
import argparse
import hashlib
import json
import os
import re
import subprocess
import tempfile
from pathlib import Path


def lines(requests):
    return "".join(json.dumps(r, separators=(",", ":")) + "\n" for r in [{"session": "open"}] + [{"session": 1, "request": q} for q in requests])


def measure(binary, path):
    with open(path, "rb") as stdin:
        done = subprocess.run(["/usr/bin/time", "-l", binary, "--sessions"], stdin=stdin, capture_output=True, check=True)
    err = done.stderr.decode()
    grab = lambda pattern: float(re.search(pattern, err).group(1))
    answers = done.stdout.decode().strip().split("\n")[1:]
    return {
        "peakRssBytes": int(grab(r"(\d+)\s+maximum resident set size")),
        "instructions": int(grab(r"(\d+)\s+instructions retired")),
        "userS": grab(r"([\d.]+)\s+user"),
        "sysS": grab(r"([\d.]+)\s+sys"),
        "realS": grab(r"([\d.]+)\s+real"),
    }, answers


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("graph")
    ap.add_argument("--batch", type=int, default=10000)
    ap.add_argument("--runs", type=int, default=3)
    ap.add_argument("--bin", default="target/release/layout-command")
    ap.add_argument("--out")
    a = ap.parse_args()
    graph = json.loads(Path(a.graph).read_text(encoding="utf-8"))
    by_id = lambda r: r["id"].encode("utf-8")
    nodes, edges = sorted(graph["nodes"], key=by_id), sorted(graph["edges"], key=by_id)
    options = {"limit": 10000, "layout": "defer", "scene": False}
    tail = []
    imp = [{"op": "import", "graph": {**graph, "nodes": nodes, "edges": edges}, **options}] + tail
    build = [{"op": "build", "action": "begin"}]  # the first build of a session is number 1
    seq = 0
    for rows, key in ((nodes, "nodes"), (edges, "edges")):
        for i in range(0, len(rows), a.batch):
            build.append({"op": "build", "action": "append", "buildId": 1, "seq": seq, key: rows[i:i + a.batch]})
            seq += 1
    build += [{"op": "build", "action": "seal", "buildId": 1, **options}] + tail
    results = []
    with tempfile.TemporaryDirectory() as folder:
        files = {}
        for name, requests in (("import", imp), ("build", build)):
            files[name] = os.path.join(folder, name + ".jsonl")
            Path(files[name]).write_text(lines(requests), encoding="utf-8")
        seen = {}
        for run in range(a.runs):
            for name in (("import", "build") if run % 2 == 0 else ("build", "import")):
                load_before = os.getloadavg()[0]
                m, answers = measure(a.bin, files[name])
                load_after = os.getloadavg()[0]
                last = json.loads(answers[-1])
                assert last.get("ok") is True, answers[-1][:300]
                last.pop("build", None)
                rows = hashlib.sha256(json.dumps(last, sort_keys=True).encode()).hexdigest()[:16]
                seen.setdefault(name, set()).add(rows)
                results.append({"mode": name, "run": run, "graph": os.path.basename(a.graph), "nodes": len(nodes), "edges": len(edges),
                                "batch": a.batch if name == "build" else None, "load1mBefore": load_before, "load1mAfter": load_after,
                                "answerSha": rows, **m})
                print(json.dumps(results[-1]), flush=True)
    assert seen["import"] == seen["build"] and len(seen["import"]) == 1, f"the answers differ: {seen}"
    if a.out:
        Path(a.out).write_text("".join(json.dumps(r) + "\n" for r in results), encoding="utf-8")


if __name__ == "__main__":
    main()
