#!/usr/bin/env python3
"""Generated bus networks for the bus-drawing speed measurements (#885). Deterministic for a seed.

    python3 benchmarks/bus_network.py OUTDIR [--sizes 10,25,50,100,200] [--members 8] [--taps 1] [--seed 885]

Writes, per size N and per strategy (layered, octilinear, organic), one `import` request `bus-N-STRATEGY.json` for
`layout-command` (`scene: false`, `limit` = node count). Each of the N buses is a node of shape `busLine` with about
`--members` ECUs, each ECU attached with `--taps` edges to its bus (the first sends, ECU to bus; the second receives, bus to
ECU; alternating after that). Two ECUs of the previous bus also sit on the next bus, so the buses form one connected
network. Provisional: a measurement tool, not a corpus dataset."""
import argparse
import json
import random
from pathlib import Path


def network(buses, members=8, taps=1, seed=885, strategy=None, style="bar"):
    if style == "lines":
        return lines(buses, members, seed, strategy)
    rng = random.Random(seed)
    nodes, edges = [], []

    def edge(source, target):
        edges.append({"id": f"e{len(edges) + 1}", "kind": "connects", "source": source, "target": target})

    previous = []
    ecu = 0
    for k in range(buses):
        bus = f"bus-{k}"
        nodes.append({"id": bus, "kind": "bus", "label": f"Bus {k}", "parentId": None, "shape": "busLine"})
        mine = []
        for _ in range(max(2, members + rng.randint(-2, 2))):
            ecu_id = f"ecu-{ecu}"
            nodes.append({"id": ecu_id, "kind": "ecu", "label": f"ECU {ecu}", "parentId": None})
            for t in range(taps):
                if t % 2 == 0:
                    edge(ecu_id, bus)
                else:
                    edge(bus, ecu_id)
            mine.append(ecu_id)
            ecu += 1
        for i in rng.sample(range(len(previous)), min(2, len(previous))):
            edge(previous[i], bus)
        previous = mine
    graph = {"defaultDirection": "auto" if strategy == "octilinear" else "tb", "containerDirections": {}, "nodes": nodes, "edges": edges}
    if strategy:
        graph["defaultStrategy"] = strategy
    return graph


def lines(buses, members, seed, strategy):
    """Metro style: each bus an explicit bus (`buses`), a chain of stations (one edge per stretch); every bus shares
    one or two stations with the previous one (interchanges)."""
    rng = random.Random(seed)
    nodes, edges, explicit = [], [], []
    previous = []
    station = 0
    for k in range(buses):
        stops = []
        if previous:
            stops += rng.sample(previous, min(2, len(previous)))
        while len(stops) < max(3, members + rng.randint(-2, 2)):
            nodes.append({"id": f"st-{station}", "kind": "ecu", "label": f"Station {station}", "parentId": None})
            stops.insert(rng.randint(0, len(stops)), f"st-{station}")
            station += 1
        first = len(edges)
        for a, b in zip(stops, stops[1:]):
            edges.append({"id": f"e{len(edges) + 1}", "kind": f"bus-{k}", "source": a, "target": b})
        explicit.append({"id": f"bus-{k}", "label": f"Bus {k}", "edges": [e["id"] for e in edges[first:]]})
        previous = [x for x in stops if x.startswith("st-")]
    graph = {"defaultDirection": "auto", "containerDirections": {}, "nodes": nodes, "edges": edges, "buses": explicit,
             "defaultRouting": "straight"}
    if strategy:
        graph["defaultStrategy"] = strategy
    return graph


def main():
    p = argparse.ArgumentParser()
    p.add_argument("out", type=Path)
    p.add_argument("--sizes", default="10,25,50,100,200")
    p.add_argument("--members", type=int, default=8)
    p.add_argument("--taps", type=int, default=1)
    p.add_argument("--seed", type=int, default=885)
    p.add_argument("--style", choices=["bar", "lines"], default="bar", help="busLine nodes (bar) or explicit metro lines")
    a = p.parse_args()
    a.out.mkdir(parents=True, exist_ok=True)
    for n in [int(s) for s in a.sizes.split(",")]:
        for strategy in [None, "octilinear", "organic"]:
            g = network(n, a.members, a.taps, a.seed, strategy, a.style)
            name = f"{a.style}-{n}-{strategy or 'layered'}"
            request = {"op": "import", "graph": g, "scene": False, "limit": len(g["nodes"])}
            (a.out / f"{name}.json").write_text(json.dumps(request))


if __name__ == "__main__":
    main()
