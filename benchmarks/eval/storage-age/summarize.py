#!/usr/bin/env python3
"""Markdown tables from the jsonl of run.mjs.   python3 benchmarks/eval/storage-age/summarize.py results.jsonl"""
import json
import sys
from collections import defaultdict

rows = [json.loads(l) for l in open(sys.argv[1]) if l.strip()]
sizes = sorted({r["nodes"] for r in rows})


def pick(n, metric, **kw):
    return [r for r in rows if r["nodes"] == n and r["metric"] == metric and all(r.get(k) == v for k, v in kw.items())]


def f(x, d=2):
    if x is None:
        return "-"
    if isinstance(x, float):
        return f"{x:,.{d}f}"
    return f"{x:,}"


def table(head, body):
    print("| " + " | ".join(head) + " |")
    print("|" + "|".join("---" for _ in head) + "|")
    for b in body:
        print("| " + " | ".join(str(c) for c in b) + " |")
    print()


for n in sizes:
    print(f"### {n:,} nodes\n")
    print("Load (ms; sizes in MB)\n")
    table(["schema", "copy nodes", "copy edges", "indexes", "vacuum analyze", "total", "database MB", "tables MB", "indexes MB"],
          [[r["schema"], f(r["copyNodesMs"], 0), f(r["copyEdgesMs"], 0), f(r["indexMs"], 0), f(r["vacuumMs"], 0), f(r["totalMs"], 0),
            f(r["dbBytes"] / 1048576, 1), f(r["tableBytes"] / 1048576, 1), f(r["indexBytes"] / 1048576, 1)] for r in pick(n, "load")])

    print("1. loadScope (24 seeds, one transaction, median and p90 of the second pass; first pass in brackets; round trips)\n")
    body = []
    for k in (1, 2, 3):
        for s in ("R", "G"):
            for r in pick(n, "scope", schema=s, k=k):
                if r.get("status") != "ok":
                    body.append([k, s, "failed: " + r.get("error", "")[:60]] + [""] * 6)
                    continue
                body.append([k, s, r["trips"], f(r["warm"]["median"]), f(r["warm"]["p90"]), f(r["warm"]["max"]), f"{f(r['first']['median'])} / {f(r['first']['p90'])}",
                             f(r["rows"]["median"], 0), f(r["members"]["median"], 1), f(r["openEnds"]["median"], 1)])
    table(["k", "schema", "trips", "median ms", "p90 ms", "max ms", "first pass median / p90", "rows median", "members", "open ends"], body)
    print("agreement R vs G (seeds with differing counts): " + ", ".join(f"k={r['k']}: {r['differing']}/{r['seeds']}" for r in pick(n, "scope-agreement")) + "\n")

    print("2. loadBlocks (7 sets per size, second pass)\n")
    body = []
    for ids in (10, 100, 1000):
        for s in ("R", "G"):
            for r in pick(n, "blocks", schema=s, ids=ids):
                if r.get("status") != "ok":
                    body.append([ids, s, "failed"] + [""] * 4)
                    continue
                body.append([ids, s, f(r["warm"]["median"]), f(r["warm"]["p90"]), f(r["first"]["median"]), f(r["rows"]["median"], 0)])
    table(["ids", "schema", "median ms", "p90 ms", "first pass median ms", "rows"], body)

    print("3. commit (one transaction; ms = client wall time of the three round trips, including the JSON of the change)\n")
    body = []
    for s in ("R", "G"):
        for r in pick(n, "commit", schema=s):
            body.append([s, r["size"], r["elements"], f(r.get("row", {}).get("change_rows") if s == "R" else r["elements"], 0), "ok" if r["ok"] else r.get("reason"), f(r["ms"]),
                         f(r.get("beginMs")), f(r.get("dataMs")), f(r.get("commitMs")), f((r.get("bytes") or 0) / 1024, 0), f((r.get("walBytes") or 0) / 1024, 0)])
    table(["schema", "size", "elements", "change rows", "result", "total ms", "begin + revision ms", "data ms", "commit ms", "change KB", "WAL KB"], body)
    print("Repeats of the small commits (20 each)\n")
    table(["schema", "size", "ok", "median ms", "p90 ms", "max ms", "data median ms", "WAL KB median", "WAL KB p90"],
          [[r["schema"], r["size"], r["runs"], f(r["total"]["median"]), f(r["total"]["p90"]), f(r["total"]["max"]), f(r["data"]["median"]), f(r["walBytes"]["median"] / 1024, 0), f(r["walBytes"]["p90"] / 1024, 0)]
           for r in pick(n, "commit-repeat")])
    print("Conflict (wrong expected revision, 7 runs) and a failure after the data statement\n")
    body = []
    for r in pick(n, "conflict"):
        body.append([r["schema"], "wrong revision", r["result"], f(r["runs"]["median"]), r["unchanged"]])
    for r in pick(n, "atomicity"):
        body.append([r["schema"], "duplicate request id after the data statement", (r["error"] or "")[:50], f(r["ms"]), r["unchanged"]])
    table(["schema", "case", "result", "ms", "nothing left behind"], body)
    for r in pick(n, "concurrency"):
        print(f"Concurrency (R): long commit {r['first']}; second writer with the same expected revision: {r['second']}; reads during the long commit (ms): {r['readsDuringFirstCommitMs']}\n")

    print("4. storeChangesSince (feed read after the commit) against diff of a part (engine)\n")
    feeds = {(r["schema"], r["size"]): r for r in pick(n, "feed")}
    body = []
    for r in pick(n, "diff"):
        if "status" in r:
            body.append([r["size"], "failed: " + r["error"][:50]] + [""] * 8)
            continue
        fe = feeds.get(("R", r["size"]))
        body.append([r["size"], fe["rows"], f(fe["firstMs"]), f(fe["warm"]["median"]), f(fe["bytes"] / 1024, 0), f(r["diffMs"]["median"]), f(r["diffApplyMs"]["median"]), f(r["patchApplyMs"]["median"]),
                     f(r["reloadWarm"]["median"]), f"{r['partNodes']:,} / {r['partEdges']:,}"])
    table(["change elements", "feed rows", "feed first ms", "feed median ms", "feed KB (JSON)", "diff (derive) ms", "diff (apply) ms", "patch apply ms", "reload of the part ms (R)", "part nodes / edges"], body)
    print("Feed on G (1 and 100): " + ", ".join(f"{r['size']}: {f(r['warm']['median'])} ms ({r['rows']} rows)" for r in pick(n, "feed", schema="G")) + "\n")

    print("5. Edge-property filter (since = 500 and since > 998; median of 7 after one first run)\n")
    ex = pick(n, "filter-expect")[0]
    print(f"Matches: eq {ex['eq']:,}, range {ex['range']:,} of {ex['edges']:,} edges ({ex['selectivityEq']*100:.3f} % and {ex['selectivityRange']*100:.3f} %).\n")
    body = []
    for r in pick(n, "filter"):
        body.append([r["schema"], r["case"], "yes" if r["indexed"] else "no", "yes" if r["usesIndex"] else "no", f(r["count"], 0), f(r["firstMs"]), f(r["median"]), f(r["p90"])])
    for r in pick(n, "arqlet-filter"):
        body.append(["Arqlet query", r["case"], "no (scan)", "no", f(r.get("count"), 0), f(r["firstMs"]), f(r["median"]), f(r["p90"])])
    table(["store", "case", "index built", "plan uses it", "count", "first ms", "median ms", "p90 ms"], body)
    print("Index builds: " + ", ".join(f"{r['schema']} {f(r['buildMs'], 0)} ms" for r in pick(n, "filter-index")))
    al = pick(n, "arqlet-load")
    if al:
        print(f"Arqlet: import of the graph {f(al[0]['importMs'], 0)} ms, payload (since of every edge) {f(al[0]['payloadMs'], 0)} ms.")
    sz = pick(n, "sizes")
    if sz:
        print(f"Driver process: resident {sz[0]['rssMB']} MB at the end, peak {sz[0]['maxRssMB']} MB.")
    print()
