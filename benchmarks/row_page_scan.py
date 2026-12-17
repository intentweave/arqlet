#!/usr/bin/env python3
"""#813: the time of one `exportRows` page and of `diffRows` on a large source, from the first page to the last.

    python3 benchmarks/row_page_scan.py [--nodes 170000] [--edges 330000] [--limit 1000] [--bin target/release/layout-command] [--out FILE.jsonl]

The graph is synthetic and seeded (`--seed`, default 1): a tree of nodes and edges between pseudo-random pairs. One
`layout-command --sessions` process; `import` with `layout: "defer"`, then every page of `exportRows` in order (the cursor of the
answer), timed from the request line written to the answer line read (wall clock, includes JSON in and out). `diffRows` is timed
against the hashes of the whole export (an empty answer: the scan alone) and against its second half. Standard library only.
"""
import argparse
import json
import os
import platform
import random
import subprocess
import time


def graph(nodes, edges, seed):
    rng = random.Random(seed)
    ns = [{"id": f"n{i:07d}", "kind": "module", "label": f"n{i}", **({"parentId": f"n{i // 8 - 1:07d}"} if i >= 8 else {})} for i in range(nodes)]
    es = [{"id": f"e{i:07d}", "kind": "calls", "source": f"n{rng.randrange(nodes):07d}", "target": f"n{rng.randrange(nodes):07d}"} for i in range(edges)]
    return {"nodes": ns, "edges": es}


class Proc:
    def __init__(self, binary):
        self.p = subprocess.Popen([binary, "--sessions"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, bufsize=1)
        self.send({"session": "open"})

    def send(self, obj):
        self.p.stdin.write(json.dumps(obj, separators=(",", ":")) + "\n")
        self.p.stdin.flush()
        return json.loads(self.p.stdout.readline())

    def ask(self, request):
        t = time.perf_counter()
        a = self.send({"session": 1, "request": request})
        return a, time.perf_counter() - t


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--nodes", type=int, default=170000)
    ap.add_argument("--edges", type=int, default=330000)
    ap.add_argument("--limit", type=int, default=1000)
    ap.add_argument("--seed", type=int, default=1)
    ap.add_argument("--bin", default="target/release/layout-command")
    ap.add_argument("--out")
    a = ap.parse_args()
    proc = Proc(a.bin)
    imp, _ = proc.ask({"op": "import", "graph": graph(a.nodes, a.edges, a.seed), "limit": 10000, "layout": "defer", "scene": False})
    assert imp.get("ok") is True, str(imp)[:300]
    pages, cursor, base = [], None, []
    while True:
        ans, dt = proc.ask({"op": "exportRows", "limit": a.limit, **({"cursor": cursor} if cursor else {})})
        assert ans.get("ok") is True, str(ans)[:300]
        pages.append(dt)
        base += [{"kind": r["kind"], "id": r["id"], "hash": r["hash"]} for r in ans["rows"]]
        cursor = ans["next"]
        if cursor is None:
            break
    diffs = []
    for name, cut in (("whole export", 0), ("second half", len(base) // 2)):
        b = {"hashVersion": ans["hashVersion"], "rows": base[cut:]}
        d, dt = proc.ask({"op": "diffRows", "limit": a.limit, "base": b})
        assert d.get("ok") is True, str(d)[:300]
        diffs.append({"base": name, "baseRows": len(b["rows"]), "answerRows": len(d["rows"]), "seconds": round(dt, 4)})
    proc.p.stdin.close()
    proc.p.wait()
    s = sorted(pages)
    out = {"cpu": subprocess.run(["sysctl", "-n", "machdep.cpu.brand_string"], capture_output=True, text=True).stdout.strip(),
           "platform": platform.platform(), "loadAvg1m": os.getloadavg()[0], "nodes": a.nodes, "edges": a.edges, "limit": a.limit,
           "seed": a.seed, "pages": len(pages),
           "exportSeconds": {"first": round(pages[0], 4), "middle": round(pages[len(pages) // 2], 4), "last": round(pages[-1], 4),
                             "median": round(s[len(s) // 2], 4), "p90": round(s[int(0.9 * len(s))], 4), "total": round(sum(pages), 3)},
           "diff": diffs}
    print(json.dumps(out, indent=1))
    if a.out:
        open(a.out, "w").write(json.dumps(out) + "\n")


if __name__ == "__main__":
    main()
