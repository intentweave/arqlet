#!/usr/bin/env python3
"""The measured imports the count-based estimate (`{op: "estimate", counts}`, #912) is fitted and checked against.

Runs `structure_memory session FILE` (crates/runtime/examples/structure_memory.rs, `STEPS=import`: the import with the first
layout deferred, no scene) once per graph, in its own process, and prints one JSON line per graph: nodes, edges, the JSON
bytes, the request's limit, `residentBytes` (the `memory` answer's `total` after the import: what the session holds),
`meanIdBytes` (mean length of an id), `liveBytes` (the counting allocator's live heap) and `peakBytes` (its highest live heap during the import, the request
text included). Counted bytes do not depend on the machine's load. Standard library only.

    cargo build --profile fast -p arqlet-runtime --example structure_memory
    python3 benchmarks/memory-estimate/import_sweep.py target/fast/examples/structure_memory LIMIT FILE...

LIMIT is the import's `limit` (the benchmark views use 100; the generated large graphs 1000).
"""
import json
import os
import re
import subprocess
import sys


def mean_id_bytes(path):
    """The mean length in bytes of the `id` values of the file (nodes and edges), read by pattern, not parsed."""
    total = count = 0
    with open(path, encoding="utf-8") as f:
        for m in re.finditer(r'"id":\s*"((?:[^"\\]|\\.)*)"', f.read()):
            total += len(m.group(1).encode())
            count += 1
    return round(total / max(count, 1), 2)


def measure(binary, limit, path):
    env = dict(os.environ, LIMIT=str(limit), STEPS="import")
    out = subprocess.run([binary, "session", path], env=env, capture_output=True, text=True, check=True).stdout
    step = [json.loads(l) for l in out.splitlines() if '"measure":"step"' in l][0]
    return {
        "file": os.path.basename(path),
        "nodes": step["memoryNodes"],
        "edges": step["edges"],
        "jsonBytes": step["jsonBytes"],
        "meanIdBytes": mean_id_bytes(path),
        "limit": limit,
        "residentBytes": step["memoryTotalBytes"],
        "liveBytes": step["liveBytes"],
        "peakBytes": step["peakLiveBytes"],
    }


if __name__ == "__main__":
    binary, limit, files = sys.argv[1], sys.argv[2], sys.argv[3:]
    for f in files:
        print(json.dumps(measure(binary, limit, f), sort_keys=True), flush=True)
