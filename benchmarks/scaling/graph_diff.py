#!/usr/bin/env python3
"""Cost of `diff` (#277) at 100 000, 300 000 and 1 000 000 nodes against reloading the new revision.

One `graph-diff` process (benchmarks/session-memory/src/bin/graph-diff.rs) per size, change share and mode, so the counted
heap is the measurement's own: `diff` imports the #249 graph and runs `diff` (patch only) and `diff` with `apply` on a
revision that changes FRACTION of the nodes; `reload` imports the graph, drops the session and imports the revision into a
new one. Every process has a time limit (retried once); before each the driver waits for the 1-minute load to fall under
`--max-load` (up to `--max-wait` s) and records it either way. Rows go to `--out` (JSONL, appended).

    CARGO_TARGET_DIR=target cargo build --release --offline --manifest-path benchmarks/session-memory/Cargo.toml --features line --bin graph-diff
    python3 benchmarks/scaling/graph_diff.py --sizes 100000 300000 1000000 --out benchmarks/results/graph-diff-DATE.jsonl
"""
import argparse, json, os, subprocess, sys, time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(Path(__file__).resolve().parent))
from throughput import dataset  # noqa: E402
from series import machine  # noqa: E402


def load1():
    return os.getloadavg()[0]


def run(binary, path, fraction, mode, timeout):
    for attempt in (1, 2):
        try:
            out = subprocess.run([str(binary), str(path), str(fraction), mode], capture_output=True, text=True, timeout=timeout)
            if out.returncode == 0:
                return [json.loads(l) for l in out.stdout.splitlines() if l.startswith("{")]
            print(f"  attempt {attempt}: exit {out.returncode}: {out.stderr[-300:]}", file=sys.stderr)
        except subprocess.TimeoutExpired:
            print(f"  attempt {attempt}: timed out after {timeout} s", file=sys.stderr)
    return None


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--sizes", type=int, nargs="+", default=[100000, 300000, 1000000])
    p.add_argument("--fractions", type=float, nargs="+", default=[0.001, 0.1])
    p.add_argument("--reps", type=int, default=1)
    p.add_argument("--binary", default=str(ROOT / "target/release/graph-diff"))
    p.add_argument("--timeout", type=int, default=1800)
    p.add_argument("--max-load", type=float, default=6.0)
    p.add_argument("--max-wait", type=int, default=300)
    p.add_argument("--out", required=True)
    a = p.parse_args()
    with open(a.out, "a") as f:
        f.write(json.dumps({"machine": machine(), "binary": a.binary, "seed": 1}) + "\n")
    for n in a.sizes:
        path, _, sha = dataset(n, 1)
        for fraction in a.fractions:
            for rep in range(a.reps):
                for mode in ("diff", "reload"):
                    waited = 0
                    while load1() > a.max_load and waited < a.max_wait:
                        time.sleep(10)
                        waited += 10
                    print(f"{n} {fraction} {mode} rep {rep} load {load1():.1f}", flush=True)
                    rows = run(a.binary, path, fraction, mode, a.timeout)
                    with open(a.out, "a") as f:
                        for row in rows or [{"nodes": n, "fraction": fraction, "mode": mode, "step": "failed"}]:
                            f.write(json.dumps({**row, "rep": rep, "datasetSha256": sha}) + "\n")


main()
