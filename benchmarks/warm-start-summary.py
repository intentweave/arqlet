#!/usr/bin/env python3
"""Summary of benchmarks/warm-start.sh output (#591): p50 and min over the rounds per variant, platform and step.

  python3 benchmarks/warm-start-summary.py benchmarks/results/warm-start-DATE.jsonl
"""
import json
import statistics
import sys
from collections import defaultdict

rows = defaultdict(list)
for line in open(sys.argv[1]):
    line = line.strip()
    if not line.startswith("{"):
        continue
    d = json.loads(line)
    variant = d.get("variant", "structure")
    if d.get("proc"):
        key = (variant, d["platform"], d["step"], "process")
        rows[key].append(d)
        continue
    what = d.get("what") or d.get("step")
    rows[(variant, d["platform"], d["step"], what)].append(d)


def p50(xs):
    xs = [x for x in xs if x is not None]
    return round(statistics.median(xs), 1) if xs else None


def lo(xs):
    xs = [x for x in xs if x is not None]
    return round(min(xs), 1) if xs else None


print("variant platform step what | n | ms p50 (min) | mInstr p50 | peak above start MiB | cpuMs | gInstr(proc) | maxRss MiB | errors")
for key in sorted(rows):
    r = rows[key]
    if key[3] == "process":
        print(*key, "|", len(r), "| | |", "|", "|", p50([x["gInstr"] for x in r]), "|", p50([x["maxRssMiB"] for x in r]), "| footprint", p50([x["footprintMiB"] for x in r]))
        continue
    errs = sorted({x["error"] for x in r if x.get("error")})
    ms = [x.get("ms") for x in r]
    print(*key, "|", len(r), "|", p50(ms), f"({lo(ms)})", "|", p50([x.get("mInstr") for x in r]), "|", p50([x.get("peakAboveStartMiB") for x in r]), "|", p50([x.get("cpuMs") for x in r]), "|", "|", p50([x.get("maxRssMiB") for x in r]), "|", errs or "")
