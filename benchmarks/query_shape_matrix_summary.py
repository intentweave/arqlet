#!/usr/bin/env python3
"""Turns the jsonl of crates/runtime/tests/query_shape_matrix.rs (#411) into the tables of the results file.

    python3 benchmarks/query_shape_matrix_summary.py benchmarks/results/query-shape-matrix-20261203.jsonl > tables.md

Each cell of a table is `code steps` (steps are deterministic; time is only in the jsonl and in the list of the slowest cells).
Codes: sp = shortestPath, asp = allShortestPaths (breadth-first with parents), bfs = breadth-first reach, walk = path walk (edge-unique DFS), id/pidx/range/sw/lbl/scan = the seek of the scan, oidx =
ordered index page, cnt = label counts, topk = top-k heap, one = one hop only. `ERR-hop`, `ERR-steps`, `ERR-rows` = the hop limit,
the work budget or the row limit stopped the query (steps are those counted until then).
"""
import json
import sys
from collections import OrderedDict, defaultdict


def fmt(n):
    if n is None:
        return "-"
    if n >= 10_000_000:
        return f"{n / 1e6:.0f}M"
    if n >= 1_000_000:
        return f"{n / 1e6:.1f}M"
    if n >= 10_000:
        return f"{n / 1e3:.0f}k"
    if n >= 1_000:
        return f"{n / 1e3:.1f}k"
    return str(n)


def code(cell):
    plan = cell.get("plan") or ""
    expand = [l for l in plan.splitlines() if l.strip().startswith("Expand")]
    kinds = []
    for l in plan.splitlines():
        if l.strip().startswith("AllShortestPaths"):
            kinds.append("asp")
        elif l.strip().startswith("ShortestPath"):
            kinds.append("sp")
    for l in expand:
        if "breadth-first reach" in l:
            kinds.append("bfs")
        elif "path walk" in l:
            kinds.append("walk")
        elif "one hop" in l:
            kinds.append("one")
    if kinds:
        return "/".join(dict.fromkeys(kinds))
    for l in plan.splitlines()[1:]:
        for key, name in (
            ("OrderedIndexPage", "oidx"),
            ("LabelCounts", "cnt"),
            ("top-k heap", "topk"),
        ):
            if key in l:
                return name
        if "ScanNodes" in l:
            for key, name in (
                ("id seek", "id"),
                ("property-index seek", "pidx"),
                ("range seek", "range"),
                ("STARTS WITH seek", "sw"),
                ("label index scan", "lbl"),
                ("full scan", "scan"),
            ):
                if key in l:
                    return name
    return "?"


def outcome(cell):
    err = cell.get("error")
    if err:
        if "hop limit" in err:
            tag = "ERR-hop"
        elif "row limit" in err:
            tag = "ERR-rows"
        elif "work budget" in err or "stopped after" in err:
            tag = "ERR-steps"
        else:
            tag = "ERR-" + err.split(":")[1].strip()[:20] if ":" in err else "ERR"
        return f"{code(cell)} {tag} {fmt(cell.get('steps'))}"
    return f"{code(cell)} {fmt(cell.get('steps'))}"


def main(path):
    cells = [json.loads(l) for l in open(path)]
    graphs = list(OrderedDict.fromkeys((c["nodes"], c["graph"]) for c in cells))
    graphs.sort(key=lambda g: (g[0], ["tree", "sparse", "hub", "chain"].index(g[1])))
    head = "| shape | " + " | ".join(f"{g[1]} {fmt(g[0])}" for g in graphs) + " |"
    sep = "|---|" + "---|" * len(graphs)
    by = defaultdict(dict)
    order = OrderedDict()
    for c in cells:
        by[(c["block"], c["shape"])][(c["nodes"], c["graph"])] = c
        order.setdefault((c["block"], c["shape"]), None)

    print("### Outcomes per graph\n")
    print("| graph | cells | fast plan (no walk) | walk | errors (hop / steps / rows) |")
    print("|---|---|---|---|---|")
    for g in graphs:
        mine = [c for c in cells if (c["nodes"], c["graph"]) == g]
        walk = sum(1 for c in mine if "walk" in code(c))
        err = [c.get("error") or "" for c in mine]
        hop = sum("hop limit" in e for e in err)
        rows = sum("row limit" in e for e in err)
        steps = sum(bool(e) and "hop limit" not in e and "row limit" not in e for e in err)
        print(f"| {g[1]} {fmt(g[0])} | {len(mine)} | {len(mine) - walk} | {walk} | {hop} / {steps} / {rows} |")

    print("\n### Block A: traversals\n")
    for direction in ("out", "in", "both"):
        print(f"\n#### Direction {direction}\n")
        print(head)
        print(sep)
        for (block, shape) in order:
            if block == "A" and shape.startswith(direction + " "):
                row = [outcome(by[(block, shape)][g]) if g in by[(block, shape)] else "" for g in graphs]
                print(f"| {shape[len(direction) + 1:]} | " + " | ".join(row) + " |")

    print("\n### Block B: other shapes\n")
    print(head)
    print(sep)
    for (block, shape) in order:
        if block == "B":
            row = [outcome(by[(block, shape)][g]) if g in by[(block, shape)] else "" for g in graphs]
            print(f"| {shape} | " + " | ".join(row) + " |")

    if any(c["block"] == "C" for c in cells):
        print("\n### Block C: shortest paths and path variables (#427)\n")
        print(head)
        print(sep)
        for (block, shape) in order:
            if block == "C":
                row = [outcome(by[(block, shape)][g]) if g in by[(block, shape)] else "" for g in graphs]
                print(f"| {shape} | " + " | ".join(row) + " |")

    print("\n### Slowest cells (time is indicative: shared machine, includes the JSON of the answer)\n")
    print("| ms | graph | shape | steps | rows | outcome |")
    print("|---|---|---|---|---|---|")
    for c in sorted(cells, key=lambda c: -c["ms"])[:20]:
        print(f"| {c['ms']:.0f} | {c['graph']} {fmt(c['nodes'])} | {c['block']}: {c['shape']} | {fmt(c.get('steps'))} | {c.get('rows')} | {'error' if c.get('error') else 'ok'} |")


if __name__ == "__main__":
    main(sys.argv[1])
