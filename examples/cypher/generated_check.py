"""The oracle for the generated queries (#500): reads `generated.jsonl`, which the Rust coverage test writes (the graph, the
spec of each query as data, and the rows the engine gave), computes the answer of every spec from the graph alone, and
compares. It never sees the Cypher text and uses nothing of the engine: edge-unique paths by depth-first search, shortest paths
by breadth first search with the first-parent rule, the projections, the order (null last ascending, first descending) and the
cut. Plain Python, no dependency. `oracle.py --check` calls `check()`.
"""
import json
import os
from collections import Counter

HERE = os.path.dirname(os.path.abspath(__file__))
PATH = os.path.join(HERE, "generated.jsonl")


def dumps(x):
    return json.dumps(x, separators=(",", ":"))


def steps_of(g, node, direction, types):
    """The steps out of `node`: (edge index, other end), in the order of the edges; a self-loop is one step."""
    out = []
    for i, e in enumerate(g["edges"]):
        if types and e["type"] not in types:
            continue
        s, t = e["source"], e["target"]
        if direction == "out" and s == node:
            out.append((i, t))
        elif direction == "in" and t == node:
            out.append((i, s))
        elif direction == "both":
            if s == node:
                out.append((i, t))
            elif t == node:
                out.append((i, s))
    return out


def node_ok(g, n, kind, label, bound):
    node = g["nodes"][n]
    if kind == "label":
        return node["label"] == label
    if kind == "bound":
        return node["id"] == bound
    return True


def filter_ok(g, spec, b, edges):
    f = spec["filter"]
    if f == "prop":
        return g["nodes"][b]["w"] >= 1
    if f == "exists":
        return any(e["source"] == b and e["type"] == "K" for e in g["edges"])
    if f == "notexists":
        return not any(e["target"] == b for e in g["edges"])
    if f == "pathlen":
        return len(edges) >= 1
    return True


def paths_from(g, spec, a):
    """Edge-unique paths from `a` of `lo..hi` edges: (end node, edge list)."""
    pat = spec["pat"]
    lo, hi = (1, 1) if pat == "fixed" else (spec["lo"], spec["hi"])
    out = []

    def go(node, used):
        if len(used) >= lo:
            out.append((node, list(used)))
        if hi is None or len(used) < hi:
            for e, other in steps_of(g, node, spec["dir"], spec["types"]):
                if e not in used:
                    used.append(e)
                    go(other, used)
                    used.pop()

    go(a, [])
    return out


def shortest_rows(g, spec, a, b_nodes):
    """shortestPath: one path (the first parent at every node); allShortestPaths: every path of the least length."""
    hi = spec["hi"]
    dist = {a: 0}
    parent = {a: None}
    frontier = [a]
    level = 0
    while frontier and (hi is None or level < hi):
        level += 1
        nxt = []
        for n in frontier:
            for e, other in steps_of(g, n, spec["dir"], spec["types"]):
                if other not in dist:
                    dist[other] = level
                    parent[other] = (e, n)
                    nxt.append(other)
        frontier = nxt
    rows = []
    for b in b_nodes:
        if b == a or b not in dist:
            continue
        if spec["pat"] == "shortest":
            edges, at = [], b
            while parent[at] is not None:
                e, before = parent[at]
                edges.append(e)
                at = before
            rows.append((b, edges[::-1]))
        else:
            found = []

            def walk(node, edges):
                if node == b:
                    found.append(list(edges))
                    return
                for e, other in steps_of(g, node, spec["dir"], spec["types"]):
                    if dist.get(other) == dist[node] + 1 and dist[other] <= dist[b]:
                        edges.append(e)
                        walk(other, edges)
                        edges.pop()

            walk(a, [])
            rows.extend((b, e) for e in found)
    return rows


def match_rows(g, spec):
    """The rows (a, b, edges) of the pattern; b is None for the padding row of an OPTIONAL MATCH."""
    starts = [
        n
        for n in range(len(g["nodes"]))
        if node_ok(g, n, spec["start"], "A", "n1")
    ]
    ends = [
        n for n in range(len(g["nodes"])) if node_ok(g, n, spec["end"], "B", "n3")
    ]
    rows = []
    for a in starts:
        if spec["pat"] in ("shortest", "allshortest"):
            found = [
                (a, b, e)
                for b, e in shortest_rows(g, spec, a, ends)
                if filter_ok(g, spec, b, e)
            ]
        else:
            found = [
                (a, b, e)
                for b, e in paths_from(g, spec, a)
                if node_ok(g, b, spec["end"], "B", "n3") and filter_ok(g, spec, b, e)
            ]
        if not found and spec["clause"] == "optional":
            found = [(a, None, None)]
        rows.extend(found)
    return rows


def project(g, spec, rows):
    """The rows of the query before the cut, and the key that orders them."""
    nid = lambda n: None if n is None else g["nodes"][n]["id"]
    proj, distinct = spec["proj"], spec["distinct"]
    if proj == "ids":
        out = [[nid(b)] for a, b, e in rows]
    elif proj == "pairs":
        out = [[nid(a), nid(b)] for a, b, e in rows]
    elif proj == "edges":
        out = [[f"e{x}"] for a, b, e in rows if e for x in e]
    elif proj == "len":
        out = [[None if e is None else len(e)] for a, b, e in rows]
    elif proj == "count":
        if distinct:
            return [[len({b for a, b, e in rows if b is not None})]]
        return [[len(rows)]]
    else:
        groups = {}
        for a, b, e in rows:
            groups.setdefault(a, []).append(b)
        out = []
        for a in sorted(groups):
            bs = [b for b in groups[a] if b is not None]
            if distinct:
                bs = sorted(set(bs))
            ids = [nid(b) for b in bs]
            if proj == "countby":
                out.append([nid(a), len(ids)])
            else:
                out.append([nid(a), sorted(ids, key=dumps), len(ids)])
        return out
    if distinct:
        seen, uniq = set(), []
        for r in out:
            if dumps(r) not in seen:
                seen.add(dumps(r))
                uniq.append(r)
        out = uniq
    return out


def ordered_rows(spec, out):
    if spec["order"] == "none":
        return out
    key = lambda r: tuple((x is None, dumps(x) if isinstance(x, list) else x) for x in r)
    return sorted(out, key=key, reverse=spec["order"] == "desc")


def expect(g, spec, ordered):
    out = ordered_rows(spec, project(g, spec, match_rows(g, spec)))
    full = out
    start = spec["skip"]
    if spec["limit"] is not None:
        out = out[start : start + spec["limit"]]
    else:
        out = out[start:]
    return out, full


def check():
    if not os.path.exists(PATH):
        return [f"{PATH} is missing"]
    graphs, failures, checked = {}, [], 0
    with open(PATH) as f:
        for line in f:
            if not line.strip():
                continue
            c = json.loads(line)
            if c["kind"] == "graph":
                graphs[c["seed"]] = c
                continue
            g, spec = graphs[c["seed"]], c["spec"]
            want, full = expect(g, spec, c["ordered"])
            got = c["rows"]
            cut = spec["limit"] is not None and spec["order"] == "none"
            if cut:
                counts = Counter(dumps(r) for r in full)
                have = Counter(dumps(r) for r in got)
                ok = len(got) == min(spec["limit"], len(full)) and not (have - counts)
            elif c["ordered"]:
                ok = [dumps(r) for r in got] == [dumps(r) for r in want]
            else:
                ok = sorted(dumps(r) for r in got) == sorted(dumps(r) for r in want)
            checked += 1
            if not ok:
                failures.append(
                    f"{c['id']} (graph {c['seed']}): {c['query']}\n    engine: {got}\n    oracle: {want}"
                )
    if checked < 100:
        failures.append(f"only {checked} generated cases were checked")
    return failures


if __name__ == "__main__":
    bad = check()
    for b in bad:
        print(b)
    print(f"{len(bad)} failures")
    raise SystemExit(1 if bad else 0)
