#!/usr/bin/env python3
"""Synthetic hierarchical graph for the bounded-first-view series of #310 / #315 (measurement input only).

Containers of ten (every level groups ten items until at most ten remain), `--edges-per-node` random edges between
leaves (uniform endpoints, seed given), written as an `import` request for `layout-command`:

    slow_paths_gen.py N OUT.json [--seed 1] [--edges-per-node 1.3] [--limit 1000]

The graph is written to OUT.json inside a request (`op: import`, `limit`, `scene: false`, `timings: true`). Keep the
files outside the repository.
"""
import argparse
import json
import random


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("n", type=int)
    ap.add_argument("out")
    ap.add_argument("--seed", type=int, default=1)
    ap.add_argument("--edges-per-node", type=float, default=1.3)
    ap.add_argument("--limit", type=int, default=1000)
    ap.add_argument("--lift", action="store_true", help="options liftEdges: true (edges lifted to the visible containers)")
    a = ap.parse_args()
    rnd = random.Random(a.seed)
    nodes = [{"id": f"n{i}", "kind": "symbol", "label": f"n{i}", "parentId": None} for i in range(a.n)]
    items = list(range(a.n))
    level, counter = 0, 0
    while len(items) > 10:
        grouped = []
        for i in range(0, len(items), 10):
            cid = len(nodes)
            nodes.append({"id": f"g{level}-{counter}", "kind": "group", "label": f"g{level}-{counter}", "parentId": None})
            counter += 1
            for m in items[i:i + 10]:
                nodes[m]["parentId"] = nodes[cid]["id"]
            grouped.append(cid)
        items, level = grouped, level + 1
    edges = []
    for k in range(int(a.n * a.edges_per_node)):
        s, t = rnd.randrange(a.n), rnd.randrange(a.n)
        edges.append({"id": f"e{k}", "kind": "calls", "source": f"n{s}", "target": f"n{t}"})
    graph = {
        "containerDirections": {}, "defaultDirection": "lr", "edgePorts": [], "ports": [],
        "nodes": nodes, "edges": edges,
    }
    req = {"op": "import", "graph": graph, "limit": a.limit, "scene": False, "timings": True}
    if a.lift:
        req["options"] = {"liftEdges": True}
    with open(a.out, "w") as f:
        json.dump(req, f)


if __name__ == "__main__":
    main()
