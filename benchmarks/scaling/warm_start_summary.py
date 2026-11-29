#!/usr/bin/env python3
"""Markdown tables from the rows of `warm_start.py` and `warm_start_compress.mjs`: median and range per (size, variant),
the 1-minute load range, and the profile split.

    python3 benchmarks/scaling/warm_start_summary.py benchmarks/results/warm-start-DATE.jsonl [compress.jsonl]
"""
import json, statistics, sys
from collections import defaultdict


def rows(path):
    return [json.loads(l) for l in open(path) if l.strip()]


def fmt(xs, scale=1.0, digits=3):
    xs = [x * scale for x in xs]
    return f"{statistics.median(xs):.{digits}f} ({min(xs):.{digits}f}-{max(xs):.{digits}f})"


def main():
    data = rows(sys.argv[1])
    groups = defaultdict(list)
    sizes = {}
    for r in data:
        if "variant" in r and isinstance(r.get("rep"), int):
            groups[(r["size"], r["variant"])].append(r)
        elif "wholeBytes" in r:
            sizes[r["size"]] = r
    print("| size | variant | reps | seconds median (min-max) | peak resident MB median (min-max) | load1 range |")
    print("|---|---|---|---|---|---|")
    for (size, variant), rs in sorted(groups.items(), key=lambda kv: (kv[0][0], kv[0][1].split("+")[0] != kv[0][1], kv[0][1])):
        loads = [x["load"][0] for x in rs]
        print(f"| {size} | {variant} | {len(rs)} | {fmt([x['seconds'] for x in rs])} | {fmt([x['peakResident'] for x in rs], 1e-6, 0)} | {min(loads)}-{max(loads)} |")
    print()
    for size, r in sorted(sizes.items()):
        print(f"- {size}: graph {r.get('graphBytes')} B, whole snapshot {r['wholeBytes']} B, lean {r['leanBytes']} B")
    print()
    for r in data:
        if r.get("rep") == "profile" and "profile" in r:
            p = r["profile"]
            total = sum(p["categories"].values()) or 1
            split = ", ".join(f"{k} {100 * v / total:.0f}%" for k, v in p["categories"].items())
            print(f"- profile {r['size']} {r['variant']}: {p['samples']} busy samples (1 ms): {split}")
    if len(sys.argv) > 2:
        print()
        comp = rows(sys.argv[2])
        groups = defaultdict(list)
        for r in comp:
            if "codec" in r:
                groups[(r["size"], r["variant"], r["codec"], r.get("level"))].append(r)
        print("| size | snapshot | codec | level | bytes | ratio | compress ms | decompress ms (or JSON.parse ms) | load1 |")
        print("|---|---|---|---|---|---|---|---|---|")
        for (size, variant, codec, level), rs in sorted(groups.items(), key=lambda kv: (kv[0][0], kv[0][1], kv[0][2] != "json-parse", kv[0][2], kv[0][3] or 0)):
            loads = [x["load"][0] for x in rs]
            if codec == "json-parse":
                print(f"| {size} | {variant} | raw | | {rs[0]['rawBytes']} | 1 | | {fmt([x['parseMs'] for x in rs], 1, 0)} | {min(loads)}-{max(loads)} |")
            else:
                print(f"| {size} | {variant} | {codec} | {level} | {rs[0]['bytes']} | {rs[0]['rawBytes'] / rs[0]['bytes']:.1f} | {fmt([x['compressMs'] for x in rs], 1, 0)} | {fmt([x['decompressMs'] for x in rs], 1, 0)} | {min(loads)}-{max(loads)} |")


main()
