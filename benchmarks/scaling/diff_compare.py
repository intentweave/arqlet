#!/usr/bin/env python3
"""#354: `diff` before and after, same machine: two `graph-diff` binaries (the one of main and the one with the row comparison)
on the #249 graphs (seed 1), with and without a payload, for no change, about 10 changes and 1 % changes. Rows (step `diff`,
step `diff-apply`) go to --out as JSONL with the 1-minute load. Binaries are given with --base and --new (build as in
graph_diff.py); alternating, --reps repetitions.

    python3 benchmarks/scaling/diff_compare.py --base BIN --new BIN --out benchmarks/results/graph-diff-DATE.jsonl
"""
import argparse, json, os, subprocess, sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(Path(__file__).resolve().parent))
from throughput import dataset  # noqa: E402
from series import machine  # noqa: E402


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--base", required=True)
    p.add_argument("--new", required=True)
    p.add_argument("--sizes", type=int, nargs="+", default=[200000, 1000000])
    p.add_argument("--reps", type=int, default=2)
    p.add_argument("--payloads", nargs="+", default=["0", "1"])
    p.add_argument("--changes", nargs="+", default=["empty", "10 changes", "1 %"])
    p.add_argument("--out", required=True)
    a = p.parse_args()
    with open(a.out, "a") as f:
        f.write(json.dumps({"machine": machine(), "base": a.base, "new": a.new, "seed": 1}) + "\n")
    for n in a.sizes:
        path, _, sha = dataset(n, 1)
        for payload in a.payloads:
            for label, fraction in [c for c in (("empty", 0.0), ("10 changes", 10 / n), ("1 %", 0.01)) if c[0] in a.changes]:
                for rep in range(a.reps):
                    for which, binary in (("base", a.base), ("new", a.new)):
                        env = {**os.environ, "PAYLOAD": payload}
                        out = subprocess.run([binary, str(path), str(fraction), "diff"], capture_output=True, text=True, env=env, timeout=1800)
                        for line in out.stdout.splitlines():
                            if not line.startswith("{"):
                                continue
                            r = json.loads(line)
                            if r["step"] in ("diff", "diff-apply", "payload"):
                                r.update({"which": which, "change": label, "payload": payload == "1", "rep": rep, "datasetSha256": sha})
                                with open(a.out, "a") as f:
                                    f.write(json.dumps(r) + "\n")
                        print(n, payload, label, rep, which, flush=True)


main()
