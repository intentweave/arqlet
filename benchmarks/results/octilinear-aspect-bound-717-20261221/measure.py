import json, subprocess, sys, itertools, math, os
from pathlib import Path
ROOT = Path(sys.argv[1])
BIN = ROOT / "target/fast/layout-command"
sys.path.insert(0, str(ROOT / "benchmarks"))
import bus_network


def run(graph, options=None, limit=None):
    req = {"op": "import", "graph": graph, "limit": limit or len(graph["nodes"]), "scene": True}
    if options:
        req["options"] = options
    out = subprocess.run([str(BIN)], input=json.dumps(req), capture_output=True, text=True, timeout=600).stdout
    r = json.loads(out)
    assert r.get("ok"), str(r)[:300]
    return r


def seg_cross(p, q, r, s):
    def o(a, b, c):
        v = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
        return (v > 1e-9) - (v < -1e-9)
    return o(p, q, r) * o(p, q, s) < 0 and o(r, s, p) * o(r, s, q) < 0


def seg_box(a, b, bx, eps=0.5):
    x0, y0, x1, y1 = bx[0] + eps, bx[1] + eps, bx[0] + bx[2] - eps, bx[1] + bx[3] - eps
    n = 24
    for i in range(n + 1):
        t = i / n
        x, y = a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t
        if x0 < x < x1 and y0 < y < y1:
            return True
    return False


def metrics(r, graph):
    snap = r["snapshot"]
    boxes = {k: (b["x"], b["y"], b["width"], b["height"]) for k, b in snap["boxes"].items()}
    leaf = {k: b for k, b in boxes.items()}
    x0 = min(b[0] for b in leaf.values()); y0 = min(b[1] for b in leaf.values())
    x1 = max(b[0] + b[2] for b in leaf.values()); y1 = max(b[1] + b[3] for b in leaf.values())
    w, h = x1 - x0, y1 - y0
    ids = list(leaf)
    ov = 0
    for i in range(len(ids)):
        a = leaf[ids[i]]
        for j in range(i + 1, len(ids)):
            b = leaf[ids[j]]
            if a[0] < b[0] + b[2] and b[0] < a[0] + a[2] and a[1] < b[1] + b[3] and b[1] < a[1] + a[3]:
                ov += 1
    routes = {rt["id"]: rt for rt in snap.get("routes", [])}
    edges = {e["id"]: e for e in graph["edges"] if e["source"] in boxes and e["target"] in boxes}
    complete = sum(1 for e in edges if e in routes)
    wrong_dir = 0
    segs = []
    bends = 0
    hits = 0
    for eid, rt in routes.items():
        pts = [(p["x"], p["y"]) for p in rt["points"]] if isinstance(rt, dict) else [(p["x"], p["y"]) for p in rt]
        if eid in edges and len(pts) >= 2:
            e = edges[eid]
            sb, tb = boxes[e["source"]], boxes[e["target"]]
            def d(p, b):
                cx, cy = b[0] + b[2] / 2, b[1] + b[3] / 2
                return abs(p[0] - cx) + abs(p[1] - cy)
            if d(pts[0], sb) + d(pts[-1], tb) > d(pts[0], tb) + d(pts[-1], sb) + 1e-6 and e["source"] != e["target"]:
                wrong_dir += 1
        for a, b, c in zip(pts, pts[1:], pts[2:]):
            if abs((b[0] - a[0]) * (c[1] - b[1]) - (b[1] - a[1]) * (c[0] - b[0])) > 1e-6 or ((b[0] - a[0]) * (c[0] - b[0]) + (b[1] - a[1]) * (c[1] - b[1])) < 0:
                bends += 1
        e = edges.get(eid)
        for a, b in zip(pts, pts[1:]):
            segs.append((eid, a, b))
            if e:
                for k, bx in boxes.items():
                    if k in (e["source"], e["target"]):
                        continue
                    if seg_box(a, b, bx):
                        hits += 1
                        break
    cross = 0
    if len(segs) <= 3000:
        for i in range(len(segs)):
            for j in range(i + 1, len(segs)):
                if segs[i][0] != segs[j][0] and seg_cross(segs[i][1], segs[i][2], segs[j][1], segs[j][2]):
                    cross += 1
    else:
        cross = None
    return dict(aspect=round(w / h, 2), area=round(w * h), overlaps=ov, complete=f"{complete}/{len(edges)}", wrongDir=wrong_dir, hits=hits, crossings=cross, bends=bends)


def components(k, style, buses, seed):
    nodes, edges, bl = [], [], []
    extra = {}
    for c in range(k):
        g = bus_network.network(buses, 6, 1, seed + c, None, style)
        pre = f"c{c}-"
        for n in g["nodes"]:
            n = dict(n); n["id"] = pre + n["id"]
            nodes.append(n)
        for e in g["edges"]:
            e = dict(e); e["id"] = pre + e["id"]; e["source"] = pre + e["source"]; e["target"] = pre + e["target"]
            edges.append(e)
        for b in g.get("buses", []):
            b = dict(b); b["id"] = pre + b["id"]; b["edges"] = [pre + x for x in b["edges"]]
            bl.append(b)
        for key, v in g.items():
            if key not in ("nodes", "edges", "buses"):
                extra[key] = v
    out = dict(extra)
    out.update({"nodes": nodes, "edges": edges, "defaultStrategy": "octilinear", "defaultDirection": "auto"})
    if bl:
        out["buses"] = bl
    return out


def stars(n, leaves):
    nodes, edges = [], []
    for c in range(n):
        nodes.append({"id": f"h{c}", "kind": "k", "label": "hub"})
        for l in range(leaves):
            nodes.append({"id": f"n{c}_{l}", "kind": "k", "label": "leaf"})
            edges.append({"id": f"e{c}_{l}", "kind": "line", "source": f"h{c}", "target": f"n{c}_{l}"})
    return {"nodes": nodes, "edges": edges, "defaultDirection": "auto", "defaultStrategy": "octilinear"}


cases = [("stars 12 x 4 leaves", stars(12, 4), 1000)]
for style in ("bar", "lines"):
    for k, buses in ((12, 2), (6, 4)):
        cases.append((f"bus-{style} {k} comps x {buses} buses", components(k, style, buses, 717), None))
for n in ["metro-map", "vehicle-metro", "can-bus"]:
    p = ROOT / "benchmarks/datasets" / f"{n}.json"
    g = json.load(open(p)); g["defaultStrategy"] = "octilinear"; g["defaultDirection"] = "auto"
    cases.append((n + " (octilinear)", g, 100))
for f in sorted((ROOT / "examples/fixtures").glob("*.json")):
    g = json.load(open(f))
    if isinstance(g, dict) and "nodes" in g:
        g["defaultStrategy"] = "octilinear"; g["defaultDirection"] = "auto"
        cases.append((f"fixture {f.name}", g, 100))
names = os.environ.get("DATASETS", "")
for n in filter(None, names.split(",")):
    g = json.load(open(ROOT / "benchmarks/datasets" / f"{n}.json")); g["defaultStrategy"] = "octilinear"; g["defaultDirection"] = "auto"
    cases.append((f"dataset {n} (octilinear)", g, 100))

variants = [("default", None), ("aspect 1.0", {"octilinearAspect": 1.0}), ("aspect 1.33", {"octilinearAspect": 4 / 3}), ("aspect 1.78", {"octilinearAspect": 16 / 9})]
print("| input | variant | aspect | area | overlaps | edges | wrong dir | line-node hits | crossings | bends |")
print("|---|---|---:|---:|---:|---:|---:|---:|---:|---:|")
for name, g, lim in cases:
    for vn, o in variants:
        try:
            m = metrics(run(g, o, lim), g)
        except Exception as ex:
            print(f"| {name} | {vn} | error {str(ex)[:60]} |"); continue
        print(f"| {name} | {vn} | {m['aspect']} | {m['area']} | {m['overlaps']} | {m['complete']} | {m['wrongDir']} | {m['hits']} | {m['crossings']} | {m['bends']} |", flush=True)
