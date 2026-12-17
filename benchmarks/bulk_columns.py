#!/usr/bin/env python3
"""#913: peak memory and time of a full reload by column batches against `import` of the JSON of the whole graph, one process per run
(`crates/runtime/examples/bulk_columns.rs`). Standard library only; macOS `/usr/bin/time -l` (maximum resident set size, instructions
retired, user and sys time).

    cargo build --profile fast -p arqlet-runtime --example bulk_columns --locked
    python3 benchmarks/bulk_columns.py [--nodes 200000 500000] [--runs 3] [--batch 50000] [--out FILE.jsonl]

The modes are run in turns (import, json-rows, json-columns, frame, rust) so that a changing load falls on all of them; each line of the
output has the figures of one run and the hash of the seal's answer (the same in every mode: checked).
"""
import argparse
import json
import os
import re
import subprocess


def run(binary, mode, nodes, batch):
    done = subprocess.run(["/usr/bin/time", "-l", binary, mode, str(nodes), str(batch)], capture_output=True, check=True)
    err = done.stderr.decode()
    grab = lambda pattern: float(re.search(pattern, err).group(1))
    line = json.loads(done.stdout.decode().strip().split("\n")[-1])
    line.update({
        "peakRssBytes": int(grab(r"(\d+)\s+maximum resident set size")),
        "instructions": int(grab(r"(\d+)\s+instructions retired")),
        "userS": grab(r"([\d.]+)\s+user"),
        "sysS": grab(r"([\d.]+)\s+sys"),
        "load1": os.getloadavg()[0],
    })
    return line


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--nodes", type=int, nargs="+", default=[200000, 500000])
    ap.add_argument("--runs", type=int, default=3)
    ap.add_argument("--batch", type=int, default=50000)
    ap.add_argument("--bin", default="target/fast/examples/bulk_columns")
    ap.add_argument("--out")
    a = ap.parse_args()
    modes = ["import", "json-rows", "json-columns", "frame", "rust"]
    out = open(a.out, "w") if a.out else None
    for nodes in a.nodes:
        hashes = set()
        for r in range(a.runs):
            for mode in (modes if r % 2 == 0 else modes[::-1]):
                line = run(a.bin, mode, nodes, a.batch)
                hashes.add(line["answerHash"])
                text = json.dumps(line, separators=(",", ":"))
                print(text, flush=True)
                if out:
                    out.write(text + "\n")
        if len(hashes) != 1:
            raise SystemExit(f"{nodes} nodes: the modes sealed to different answers: {hashes}")
    print("all modes sealed to the same answer for every size")


if __name__ == "__main__":
    main()
