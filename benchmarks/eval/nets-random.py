import json, random, sys
n, m, seed = int(sys.argv[1]), int(sys.argv[2]), int(sys.argv[3])
r = random.Random(seed)
nodes = [{"id": f"n{i}", "kind": "block", "label": f"n{i}", "parentId": None} for i in range(n)]
edges = []
seen = set()
while len(edges) < m:
    a, b = r.randrange(n), r.randrange(n)
    if a == b or (a, b) in seen:
        continue
    seen.add((a, b))
    edges.append({"id": f"e{len(edges)}", "kind": "signal", "source": f"n{a}", "target": f"n{b}"})
json.dump({"nodes": nodes, "edges": edges, "defaultDirection": "lr"}, open(sys.argv[4], "w"))
