#!/usr/bin/env python3
"""Deferred layout (#294) at 100 000 to 1 000 000 nodes: ROUNDS revisions applied through `diff` with the layout per patch
or deferred, then one view request.

One `deferred-layout` process (benchmarks/session-memory/src/bin/deferred-layout.rs) per size, rounds, mode and repetition.
Every process has a time limit (retried once); before each the driver waits for the 1-minute load to fall under `--max-load`
(up to `--max-wait` s) and records it either way. Rows go to `--out` (JSONL, appended).

    CARGO_TARGET_DIR=target cargo build --release --offline --manifest-path benchmarks/session-memory/Cargo.toml --features line --bin deferred-layout
    python3 benchmarks/scaling/deferred_layout.py --sizes 1000000 --rounds 10 1 --reps 3 --out benchmarks/results/deferred-layout-DATE.jsonl
"""
import argparse, json, os, subprocess, sys, time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(Path(__file__).resolve().parent))
from throughput import dataset  # noqa: E402
from series import machine  # noqa: E402


def run(binary, path, fraction, rounds, mode, timeout):
    for attempt in (1, 2):
        try:
            out = subprocess.run([str(binary), str(path), str(fraction), str(rounds), mode], capture_output=True, text=True, timeout=timeout)
            if out.returncode == 0:
                return [json.loads(l) for l in out.stdout.splitlines() if l.startswith("{")]
            print(f"  attempt {attempt}: exit {out.returncode}: {out.stderr[-300:]}", file=sys.stderr)
        except subprocess.TimeoutExpired:
            print(f"  attempt {attempt}: timed out after {timeout} s", file=sys.stderr)
    return None


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--sizes", type=int, nargs="+", default=[1000000])
    p.add_argument("--fraction", type=float, default=0.001)
    p.add_argument("--rounds", type=int, nargs="+", default=[10, 1])
    p.add_argument("--reps", type=int, default=3)
    p.add_argument("--binary", default=str(ROOT / "target/release/deferred-layout"))
    p.add_argument("--timeout", type=int, default=1800)
    p.add_argument("--max-load", type=float, default=6.0)
    p.add_argument("--max-wait", type=int, default=300)
    p.add_argument("--out", required=True)
    a = p.parse_args()
    with open(a.out, "a") as f:
        f.write(json.dumps({"machine": machine(), "binary": a.binary, "seed": 1, "fraction": a.fraction}) + "\n")
    for n in a.sizes:
        path, _, sha = dataset(n, 1)
        for rounds in a.rounds:
            for rep in range(a.reps):
                for mode in ("per-patch", "deferred"):
                    waited = 0
                    while os.getloadavg()[0] > a.max_load and waited < a.max_wait:
                        time.sleep(10)
                        waited += 10
                    print(f"{n} rounds {rounds} {mode} rep {rep} load {os.getloadavg()[0]:.1f}", flush=True)
                    rows = run(a.binary, path, a.fraction, rounds, mode, a.timeout)
                    with open(a.out, "a") as f:
                        for row in rows or [{"nodes": n, "rounds": rounds, "mode": mode, "step": "failed"}]:
                            f.write(json.dumps({**row, "nodes": n, "rep": rep, "datasetSha256": sha}) + "\n")


main()
