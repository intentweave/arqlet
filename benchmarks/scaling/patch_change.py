#!/usr/bin/env python3
"""Cost of in-place changes (#292) against the rewrite they replace, at up to 1M nodes.

Three edits of the #249 graph (seed 1), each as a patch written two ways in a fresh `layout-command --sessions` process:
`rewrite` (remove the nodes with what they hold and add them again, with the edges at them: what a host had to send before)
and `change` (`changeNodes` / `changeEdges`). The message is the patch with `scene: false`; the time is the line written to
the answer read. Edits: `relabel` (1 % of the nodes, leaf symbols spread evenly), `reparent` (the container whose subtree is
nearest 10 000 nodes goes under another top-level directory), `ends` (1 % of the resolved edges get a new target: a symbol
drawn by a seeded generator from the whole graph). Time limit per message (one retry), the 1-minute load waited for and
recorded. `--verify` (small sizes) compares the source graphs the two ways end with, as sets of nodes and edges.

    cargo build --release -p arqlet-runtime --bin layout-command --locked
    python3 benchmarks/scaling/patch_change.py --sizes 1000000 --reps 3 --out benchmarks/results/patch-change-DATE.jsonl
"""
import argparse, json, os, random, sys, time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from throughput import Session, dataset, wait_for_load  # noqa: E402
from series import FIRST_VIEW, machine  # noqa: E402

ROOT = Path(__file__).resolve().parents[2]


def edits(graph):
    nodes = graph["nodes"]
    node = {n["id"]: n for n in nodes}
    edges = [e for e in graph["edges"] if e.get("target")]
    kids = {}
    for n in nodes:
        kids.setdefault(n.get("parentId"), []).append(n["id"])
    size = {}

    def count(i):
        if i not in size:
            size[i] = 1 + sum(count(c) for c in kids.get(i, []))
        return size[i]

    sys.setrecursionlimit(10000)
    symbols = [n["id"] for n in nodes if n["kind"] == "symbol"]

    def at(ids):
        s = set(ids)
        return [e for e in edges if e["source"] in s or e["target"] in s]

    def rewrite(removed, re_added, touching):
        return {"removeNodes": removed, "nodes": re_added, "edges": at(touching)}

    # relabel 1 % of the nodes
    step = max(1, len(nodes) // max(1, len(nodes) // 100))
    picked = [symbols[i] for i in range(0, len(symbols), max(1, len(symbols) // (len(nodes) // 100)))][: len(nodes) // 100]
    relabeled = [{**node[i], "label": node[i]["label"] + "*"} for i in picked]
    relabel = ({"changeNodes": [{"id": n["id"], "label": n["label"]} for n in relabeled]},
               rewrite(picked, relabeled, picked))
    # reparent a container of about 10 000 nodes
    containers = [n["id"] for n in nodes if n["kind"] in ("directory", "file") and n.get("parentId")]
    want = max(2, len(nodes) // 100)
    top = min(containers, key=lambda c: abs(count(c) - want))
    below = {top}
    stack = [top]
    while stack:
        for c in kids.get(stack.pop(), []):
            below.add(c)
            stack.append(c)
    roots = [r for r in kids[None] if r != top and r not in below]
    ancestor, a = set(), node[top].get("parentId")
    while a:
        ancestor.add(a)
        a = node[a].get("parentId")
    new_parent = next(r for r in roots if r not in ancestor and r != node[top].get("parentId"))
    subtree = [{**node[i], "parentId": new_parent} if i == top else node[i] for i in below]
    # the subtree in the graph's order, as the rewrite writes it
    order = {n["id"]: k for k, n in enumerate(nodes)}
    subtree.sort(key=lambda n: order[n["id"]])
    reparent = ({"changeNodes": [{"id": top, "parentId": new_parent}]}, rewrite([top], subtree, list(below)))
    reparent[0]["_subtree"] = len(below)
    # change the ends of 1 % of the edges
    rng = random.Random(7)
    chosen = rng.sample(range(len(edges)), max(1, len(edges) // 100))
    chosen.sort()
    new = [(edges[i], rng.choice(symbols)) for i in chosen]
    ends = ({"changeEdges": [{"id": e["id"], "target": t} for e, t in new]},
            {"removeEdges": [e["id"] for e, _ in new], "edges": [{**e, "target": t} for e, t in new]})
    return {"relabel": relabel, "reparent": reparent, "ends": ends}


def source_set(s, sid, timeout):
    _, a, _ = s.send(json.dumps({"session": sid, "request": {"op": "export"}}), timeout)
    g = json.loads(a)["snapshot"]["sourceGraph"]
    return sorted(json.dumps(n, sort_keys=True) for n in g["nodes"]), sorted(json.dumps(e, sort_keys=True) for e in g["edges"])


def one(binary, graph_text, patch, timeout, options, limit):
    s = Session(binary)
    try:
        _, opened, _ = s.send(json.dumps({"session": "open"}), 60)
        sid = json.loads(opened)["session"]
        body = json.dumps({"op": "import", "limit": limit, "options": options})[:-1] + ',"graph":' + graph_text + "}"
        t_import, a, _ = s.send(f'{{"session":{sid},"request":{body}}}', timeout)
        if a is None or not json.loads(a).get("ok"):
            return None
        load = [round(x, 2) for x in os.getloadavg()]
        line = json.dumps({"session": sid, "request": {"op": "patch", "patch": patch, "scene": False}})
        seconds, answer, peak = s.send(line, timeout)
        if answer is None:
            return {"status": "timeout", "load": load}
        v = json.loads(answer)
        row = {"seconds": round(seconds, 3), "ok": v.get("ok"), "error": v.get("error"), "load": load,
               "importSeconds": round(t_import, 3), "peakResidentMB": round(peak / 1e6), "messageBytes": len(line),
               "layoutDiagnostics": v.get("layoutDiagnostics")}
        return row, (s, sid)
    except Exception:
        s.close()
        raise


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--sizes", type=int, nargs="+", default=[1000000])
    p.add_argument("--reps", type=int, default=3)
    p.add_argument("--timeout", type=int, default=900)
    p.add_argument("--max-load", type=float, default=6.0)
    p.add_argument("--max-wait", type=int, default=600)
    p.add_argument("--view", choices=["abstract", "plain"], default="abstract",
                   help="abstract: level of detail 1000/3000, limit 10000; plain: incrementalPatch, no level of detail, limit = size")
    p.add_argument("--verify", action="store_true")
    p.add_argument("--binary", type=Path, default=ROOT / "target/release/layout-command")
    p.add_argument("--out", type=Path, required=True)
    a = p.parse_args()
    with open(a.out, "a") as f:
        f.write(json.dumps({"machine": machine(), "binary": str(a.binary), "seed": 1}) + "\n")
    for n in a.sizes:
        options = FIRST_VIEW if a.view == "abstract" else {"incrementalPatch": True}
        limit = 10000 if a.view == "abstract" else n + 10
        path, text, sha = dataset(n, 1)
        graph = json.loads(text)
        plan = edits(graph)
        for name, (change, rewrite) in plan.items():
            subtree = change.pop("_subtree", None)
            counts = {"patchNodesChange": len(change.get("changeNodes", [])), "patchEdgesChange": len(change.get("changeEdges", [])),
                      "rewriteRemoveNodes": len(rewrite.get("removeNodes", [])), "rewriteNodes": len(rewrite.get("nodes", [])),
                      "rewriteEdges": len(rewrite.get("edges", [])), "rewriteRemoveEdges": len(rewrite.get("removeEdges", []))}
            sets = {}
            for rep in range(a.reps):
                for mode, patch in (("rewrite", rewrite), ("change", change)):
                    wait = wait_for_load(a.max_load, a.max_wait)
                    result = None
                    for attempt in (1, 2):
                        result = one(a.binary, text, patch, a.timeout, options, limit)
                        if result and not isinstance(result, dict):
                            break
                        print(f"  attempt {attempt} failed", file=sys.stderr)
                    row = {"view": a.view, "nodes": n, "edit": name, "mode": mode, "rep": rep, "datasetSha256": sha, "subtreeNodes": subtree,
                           **counts, **wait}
                    if result and not isinstance(result, dict):
                        r, (s, sid) = result
                        row.update(r)
                        if a.verify and rep == 0:
                            sets[mode] = source_set(s, sid, a.timeout)
                        s.close()
                    else:
                        row.update(result or {"status": "failed"})
                    print(name, mode, rep, row.get("seconds"), row.get("load"), flush=True)
                    with open(a.out, "a") as f:
                        f.write(json.dumps(row) + "\n")
            if a.verify and len(sets) == 2:
                same = sets["rewrite"] == sets["change"]
                print(f"verify {name}: source graphs equal as sets: {same}")
                with open(a.out, "a") as f:
                    f.write(json.dumps({"nodes": n, "edit": name, "verifySourceSetsEqual": same}) + "\n")


main()
