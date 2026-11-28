#!/usr/bin/env python3
"""Byte identity of session answers between two `layout-command` builds for patches (#260): the same sequence of patches
(small, edges only, removals of nodes and edges, a new file with many symbols, a removed directory, refused ones) mixed
with toggle, reveal and filter in one session on a generated graph, under several first views; every answer line must be
equal. Exit status 1 on the first difference.

    python3 benchmarks/scaling/patch_identity.py BEFORE_BINARY AFTER_BINARY [--nodes 20000]
"""
import argparse, json, subprocess, sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from series import generate  # noqa: E402

VIEWS = {
    "budget": {"levelOfDetail": {"nodes": 1000, "edges": 3000}, "liftEdges": True},
    "depth": {"levelOfDetail": {"depth": 1}},
    "communities": {"communities": 40, "levelOfDetail": {"depth": 0}},
    "hubs": {"communities": 40, "communityHubs": {"top": 0.05}, "levelOfDetail": {"depth": 0}},
    "budget-communities": {"levelOfDetail": {"nodes": 300, "edges": 1000}},
    "leiden": {"communities": 40, "communityAlgorithm": "leiden", "levelOfDetail": {"depth": 0}},
    "import-with-partial": {"levelOfDetail": {"depth": 0}, "partial": "PARTIAL"},
    "plain": {},
    "incremental-patch": {"incrementalPatch": True},
    "incremental-patch-budget": {"levelOfDetail": {"nodes": 1000, "edges": 3000}, "incrementalPatch": True},
}


def session(binary, messages):
    lines = [json.dumps({"session": "open"})] + ['{"session":1,"request":' + m + "}" for m in messages]
    proc = subprocess.run([binary, "--sessions"], input="\n".join(lines) + "\n", capture_output=True, text=True,
                          timeout=1800)
    return proc.stdout.splitlines()[1:]


def symbols_into(file, tag, count, per):
    nodes = [{"id": f"{file}/{tag}{k}", "kind": "symbol", "label": f"{tag}{k}", "parentId": file} for k in range(count)]
    edges = [{"id": f"{tag}-{file}-{k}-{j}", "kind": "call", "source": f"{file}/{tag}{k}",
              "target": f"{file}/{tag}{(k + 1 + j) % count}"} for k in range(count) for j in range(per)]
    return nodes, edges


def main():
    p = argparse.ArgumentParser()
    p.add_argument("before")
    p.add_argument("after")
    p.add_argument("--nodes", type=int, default=20000)
    a = p.parse_args()
    graph = generate(a.nodes, 1)
    parent = {n["id"]: n.get("parentId") for n in graph["nodes"]}
    kids = {}
    for n in graph["nodes"]:
        kids.setdefault(n.get("parentId"), []).append(n["id"])
    files = [n["id"] for n in graph["nodes"] if n.get("kind") == "file" and len(kids.get(n["id"], [])) >= 3]
    symbols = [n["id"] for n in graph["nodes"] if n.get("kind") == "symbol"]
    dirs = [c for c in kids if c and c in parent and parent[c] is None and len(kids[c]) > 2]
    containers = [c for c in kids if c and len(kids[c]) > 3]
    # A file whose symbols link among themselves: the clique below changes its communities.
    big = files[0]
    f = [files[i * max(1, len(files) // 6) % len(files)] for i in range(6)]
    pick = symbols[:: max(1, len(symbols) // 9)][:9]
    n1, e1 = symbols_into(f[0], "pa", 5, 2)
    n2, e2 = symbols_into(big, "pb", 70, 4)
    n3, e3 = symbols_into("NEWFILE", "pc", 400, 3)
    newfile = {"id": "NEWFILE", "kind": "file", "label": "NEWFILE", "parentId": parent[f[1]]}
    n4, e4 = symbols_into(f[2], "pd", 9, 2)
    first_edges = [e["id"] for e in graph["edges"][:3]]
    steps = [
        {"op": "patch", "patch": {"nodes": n1, "edges": e1[:8]}},
        {"op": "patch", "patch": {"edges": [
            {"id": "x1", "kind": "call", "source": pick[0], "target": pick[5]},
            {"id": "x2", "kind": "call", "source": pick[1], "target": pick[6], "weight": 3},
            {"id": "x3", "kind": "call", "source": pick[2], "target": None}]}},
        {"op": "patch", "patch": {"removeEdges": ["x1"] + first_edges[:1]}},
        {"op": "patch", "patch": {"removeNodes": pick[3:5]}},
        {"op": "patch", "patch": {"nodes": n2, "edges": e2}},
        {"op": "patch", "patch": {"nodes": [newfile] + n3, "edges": e3}},
        {"op": "toggle", "nodeId": containers[len(containers) // 2]},
        {"op": "patch", "patch": {"nodes": n4, "edges": e4}},
        {"op": "reveal", "nodeIds": [pick[6]]},
        {"op": "patch", "patch": {"removeNodes": ["NEWFILE"]}},
        {"op": "filter", "hide": {"nodeKinds": ["symbol"], "compact": True}},
        {"op": "patch", "patch": {"nodes": symbols_into(f[3], "pe", 4, 1)[0]}},
        {"op": "filter", "hide": {}},
        {"op": "patch", "patch": {"removeNodes": ["nope"]}},
        {"op": "patch", "patch": {"removeEdges": ["nope"]}},
        {"op": "patch", "patch": {"edges": [{"id": graph["edges"][5]["id"], "kind": "call", "source": pick[0], "target": None}]}},
        {"op": "patch", "patch": {"nodes": [{"id": "cyc1", "kind": "symbol", "label": "a", "parentId": "cyc2"},
                                            {"id": "cyc2", "kind": "symbol", "label": "b", "parentId": "cyc1"}]}},
        {"op": "patch", "patch": {"nodes": [{"id": "orph", "kind": "symbol", "label": "a", "parentId": "missing"}]}},
        {"op": "patch", "patch": {"nodes": [{"id": pick[7], "kind": "symbol", "label": "x", "parentId": f[4]}]}},
        {"op": "patch", "patch": {"nodes": symbols_into(f[4], "pf", 3, 1)[0], "removeNodes": [pick[7]]}},
    ]
    if dirs:
        steps.append({"op": "patch", "patch": {"removeNodes": [dirs[len(dirs) // 2]]}})
    steps.append({"op": "patch", "patch": {"nodes": symbols_into(f[5], "pg", 6, 2)[0]}})
    bad = 0
    for name, view in VIEWS.items():
        view = json.loads(json.dumps(view).replace('"PARTIAL"', json.dumps({parent[pick[2]]: [pick[2]]})))
        first = json.dumps({"op": "import", "limit": 10000, "options": view, "graph": graph})
        lines = [first] + [json.dumps(s) for s in steps]
        before, after = session(a.before, lines), session(a.after, lines)
        same = before == after
        oks = [bool(json.loads(l).get("ok")) for l in after]
        errors = [json.loads(l).get("error") for l in after if not json.loads(l).get("ok")]
        print(f"{name}: {len(after)} answers ({sum(oks)} ok, {len(errors)} refused), {'identical' if same else 'DIFFERENT'}", flush=True)
        if not oks[0] or sum(oks) < len(lines) - 8:
            print(f"    too few answers ok: {errors}")
            bad = 1
        if not same:
            bad = 1
            for i, (x, y) in enumerate(zip(before, after)):
                if x != y:
                    print(f"  first difference at message {i}: {steps[i - 1] if i else 'import'}"[:200])
                    break
    sys.exit(bad)


main()
