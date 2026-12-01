#!/usr/bin/env python3
"""#304: feeds the same seeded random session messages to two `layout-command --sessions` binaries (built with
`--features query`), for example the revision before a change of the content's in-memory form and the one after, and fails
at the first answer that differs byte for byte. Answers that report memory are not compared (they differ by design).

    python3 tools/content-differential.py OLD_BIN NEW_BIN [seeds] [steps]

The messages: an import, then payloads (set, unset, dropKeys, clear, refused ones, marks of what is loaded for sessions that
load on demand), patches (added nodes, kind changes, removals), changes, and between them `content`, `details`, `find`, `neighbourhood` (#352),
`query` (equality, IN, ORDER BY pages, budgets), `changesSince` (the change log a replica reads), `export`, and a checkpoint round trip (`content` into `load`).
"""
import json
import random
import subprocess
import sys

KEYS = ["k_int", "k_str", "k_bool", "k_float", "k_mixed", "k_big", "k_nested", "k_sparse", "k_widen", "k_null"]
WORDS = ["alpha", "beta", "gamma", "delta", "", "épsilon", "Alpha", "b"]
NODES = 120


def value(key, r):
    if key == "k_int":
        return r.randrange(12)
    if key == "k_str":
        return r.choice(WORDS)
    if key == "k_bool":
        return r.random() < 0.5
    if key == "k_float":
        return r.choice([0.0, -0.0, 1.5, 2.5, -3.25, 1e300])
    if key == "k_mixed":
        return r.choice([r.randrange(5), r.choice(WORDS), True, 1.5, None, [1, "a"]])
    if key == "k_big":
        return "BIG" if r.random() < 0.25 else r.randrange(7)
    if key == "k_nested":
        return {"a": [r.randrange(3), {"b": r.choice(WORDS)}], "c": None}
    if key == "k_sparse":
        return r.randrange(4)
    if key == "k_widen":
        return 5.0 if r.random() < 0.11 else r.randrange(6)
    return None


def node_id(r):
    x = r.randrange(10**6)
    return f"ghost{x % 3}" if x % 17 == 0 else f"n{x % NODES}"


def edge_id(r):
    x = r.randrange(10**6)
    return "eghost" if x % 11 == 0 else f"e{x % 160}"


def dump(v):
    # An integer beyond i64 is written as it is: Python's json writes it as an integer too.
    return json.dumps(v, separators=(",", ":"), ensure_ascii=False).replace('"BIG"', "18446744073709551615")


def payload(r, ondemand):
    req = {"op": "payload", "scene": False}
    roll = r.randrange(100)
    if roll < 3:
        req["clear"] = True
    if roll > 94:
        req["dropKeys"] = [r.choice(KEYS)]
    if r.randrange(40) == 0:
        req["set"] = {"nodes": {"n1": {"k_int": 1, "label": "x"}}}
    if r.randrange(40) == 0:
        req["unset"] = {"nodes": {"n2": ["k_int", 3]}}
    for part, ident in (("nodes", node_id), ("edges", edge_id)):
        if r.randrange(4) != 0 and part not in req.get("set", {}):
            s = {}
            for _ in range(r.randrange(40)):
                s[ident(r)] = {k: value(k, r) for k in (r.choice(KEYS) for _ in range(r.randrange(4)))}
            req.setdefault("set", {})[part] = s
        if r.randrange(4) == 0 and "unset" not in req:
            req["unset"] = {part: {ident(r): [r.choice(KEYS) for _ in range(r.randrange(3))] for _ in range(r.randrange(20))}}
    if ondemand and r.randrange(2) == 0:
        cols = [{"on": "nodes", "key": r.choice(KEYS), "kinds": [f"kind{r.randrange(3)}"]} for _ in range(r.randrange(3))]
        if r.randrange(3) == 0:
            cols.append({"on": "nodes", "key": r.choice(KEYS)})
        if r.randrange(4) == 0:
            cols.append({"on": "edges", "key": r.choice(KEYS)})
        loaded = {"columns": cols}
        if r.randrange(3) == 0:
            loaded["rows"] = {"nodes": [node_id(r) for _ in range(4)], "edges": [edge_id(r)]}
        req["loaded"] = loaded
    return req


def queries(r):
    i, w = r.randrange(12), r.choice(WORDS)
    skip, limit, kind = r.randrange(20), 1 + r.randrange(12), f"kind{r.randrange(3)}"
    qs = [
        (f"MATCH (n {{k_int: {i}}}) RETURN n.id", {}),
        (f"MATCH (n:{kind} {{k_int: $v}}) RETURN n.id, n.k_str", {"v": i}),
        ("MATCH (n {k_int: $v}) RETURN n.id", {"v": float(i)}),
        ("MATCH (n) WHERE n.k_str = $s RETURN n.id", {"s": w}),
        (f"MATCH (n:{kind}) WHERE n.k_str = $s RETURN count(n)", {"s": w}),
        ("MATCH (n) WHERE n.k_str IN $l RETURN n.id", {"l": [w, "beta"]}),
        (f"MATCH (n) WHERE n.k_int IN [{i}, 3, 5] RETURN n.id", {}),
        ("MATCH (n) WHERE n.k_float = 0.0 RETURN n.id", {}),
        ("MATCH (n) WHERE n.k_mixed = 1 RETURN n.id", {}),
        ("MATCH (n) WHERE n.k_big = 3 RETURN n.id", {}),
        ("MATCH (a)-[:uses]->(b {k_int: 3}) RETURN a.id, b.id", {}),
    ]
    for key in ["k_int", "k_str", "k_bool", "k_float", "k_mixed", "k_big", "k_sparse", "k_widen", "nothing"]:
        for d in ["", " DESC"]:
            qs.append((f"MATCH (n) WHERE n.{key} IS NOT NULL RETURN n.id ORDER BY n.{key}{d} SKIP {skip} LIMIT {limit}", {}))
            qs.append((f"MATCH (n:{kind}) RETURN n.id AS i, n.{key} AS v ORDER BY n.{key}{d} LIMIT {limit}", {}))
            qs.append((f"MATCH (n) RETURN n.id ORDER BY n.{key}{d} SKIP {skip} LIMIT {limit}", {}))
    # Range seeks (#344): comparisons with constants of every type, the constant on the left, a tail, a label, STARTS WITH.
    for key, c in [("k_int", i), ("k_int", 3.5), ("k_float", 0.0), ("k_float", -0.0), ("k_float", 1.5), ("k_str", w),
                   ("k_bool", True), ("k_mixed", 2), ("k_big", 3), ("k_widen", 5), ("nothing", 1)]:
        for op in ["<", "<=", ">", ">="]:
            qs.append((f"MATCH (n) WHERE n.{key} {op} $c RETURN n.id", {"c": c}))
            qs.append((f"MATCH (n:{kind}) WHERE n.{key} {op} $c RETURN count(n)", {"c": c}))
            qs.append((f"MATCH (n) WHERE $c {op} n.{key} RETURN n.id", {"c": c}))
            qs.append((f"MATCH (n) WHERE n.{key} {op} $c AND n.k_str <> 'x' RETURN n.id", {"c": c}))
    for prefix in ["", "a", "al", "b", "é", "zz", w]:
        qs.append(("MATCH (n) WHERE n.k_str STARTS WITH $p RETURN n.id", {"p": prefix}))
        qs.append((f"MATCH (n:{kind}) WHERE n.k_str STARTS WITH $p RETURN count(n)", {"p": prefix}))
    qs.append(("MATCH (n) WHERE n.k_int STARTS WITH 'a' RETURN n.id", {}))
    return qs


def graph():
    r = random.Random(7)
    nodes = [{"id": f"n{i}", "kind": f"kind{i % 3}", "label": f"node {i}"} for i in range(NODES)]
    nodes.append({"id": "pkg", "kind": "package", "label": "pkg"})
    edges = [{"id": f"e{e}", "kind": "uses" if e % 2 == 0 else "calls",
              "source": f"n{r.randrange(NODES)}", "target": f"n{r.randrange(NODES)}"} for e in range(160)]
    return {"nodes": nodes, "edges": edges}


def messages(seed, steps):
    r = random.Random(seed)
    ondemand = seed % 3 == 2
    yield {"session": "open"}
    yield {"session": 1, "request": {"op": "import", "graph": graph(), "limit": 1000,
                                       "options": {"levelOfDetail": {"depth": 0}}, "scene": False}}
    if ondemand:
        yield {"session": 1, "request": {"op": "payload", "scene": False, "loaded": {"columns": [{"on": "nodes", "key": "k_int", "kinds": ["kind0"]}]}}}
    serial = 0
    for step in range(steps):
        yield {"session": 1, "request": payload(r, ondemand)}
        if step % 6 == 5:
            serial += 1
            patch = {"nodes": [{"id": f"p{serial}", "kind": "kind1", "label": "added"}],
                     "changeNodes": [{"id": f"n{r.randrange(NODES)}", "kind": "kind2"}]}
            if serial % 3 == 0:
                patch["removeNodes"] = [f"n{r.randrange(NODES)}"]
            yield {"session": 1, "request": {"op": "patch", "patch": patch, "scene": False}}
        if step % 4 == 0:
            yield {"session": 1, "request": {"op": "content"}}
            yield {"session": 1, "request": {"op": "changesSince", "sequence": max(0, step - 3)}}
            yield {"session": 1, "request": {"op": "details", "nodeId": f"n{r.randrange(NODES)}"}}
            yield {"session": 1, "request": {"op": "details", "edgeId": f"e{r.randrange(160)}"}}
            yield {"session": 1, "request": {"op": "find", "query": "a", "key": r.choice(["k_str", "k_int", "k_mixed"]), "limit": 1000}}
            # #352: the reads from the session's kept structures (neighbourhood, details of nodes and lines, find by label, id
            # and key, with kinds and limits); an old binary answers them over the whole graph, so they must agree.
            hood = {"op": "neighbourhood", "hops": r.randrange(4), "direction": r.choice(["out", "in", "both"])}
            if r.randrange(2):
                hood["nodeId"] = node_id(r)
            else:
                hood["nodeIds"] = [node_id(r), node_id(r)]
            if r.randrange(3) == 0:
                hood["edgeKinds"] = [r.choice(["uses", "calls"])]
            yield {"session": 1, "request": hood}
            yield {"session": 1, "request": {"op": "details", "nodeId": "pkg" if r.randrange(4) == 0 else node_id(r)}}
            yield {"session": 1, "request": {"op": "details", "edgeId": edge_id(r), "limit": r.choice([1, 5, 50])}}
            yield {"session": 1, "request": {"op": "find", "query": r.choice(["node 1", "n1", "PKG", "é", "kind", "2"]),
                                             "limit": r.choice([0, 3, 1000])}}
            yield {"session": 1, "request": {"op": "find", "query": r.choice(WORDS + ["1", "-0", "1.5"]) or "a",
                                             "key": r.choice(KEYS), "nodeKinds": [f"kind{r.randrange(3)}"], "limit": 7}}
            for q, params in queries(r):
                req = {"op": "query", "query": q, "params": params}
                roll = r.randrange(4)
                if roll == 1:
                    req["maxSteps"] = 100 + r.randrange(900)
                elif roll == 2:
                    req["maxRows"] = 5 + r.randrange(40)
                yield {"session": 1, "request": req}
        if step % 15 == 14:
            yield {"session": 1, "request": {"op": "change", "payload": payload(r, ondemand), "scene": False}}
            yield {"session": 1, "request": {"op": "export"}}
    yield {"session": 1, "request": {"op": "changesSince", "sequence": 0}}
    yield {"session": 1, "request": {"op": "content", "marks": True}}


def run(binary, msgs):
    p = subprocess.run([binary, "--sessions"], input="\n".join(msgs) + "\n", capture_output=True, text=True, check=True)
    return p.stdout.splitlines()


def main():
    old, new = sys.argv[1], sys.argv[2]
    seeds = int(sys.argv[3]) if len(sys.argv) > 3 else 6
    steps = int(sys.argv[4]) if len(sys.argv) > 4 else 40
    total = 0
    for seed in range(seeds):
        msgs = [dump(m) for m in messages(seed, steps)]
        a, b = run(old, msgs), run(new, msgs)
        if len(a) != len(b):
            sys.exit(f"seed {seed}: {len(a)} answers against {len(b)}")
        for i, (x, y) in enumerate(zip(a, b)):
            if x != y:
                sys.exit(f"seed {seed}, message {i} differs:\n{msgs[i][:600]}\nold: {x[:600]}\nnew: {y[:600]}")
        total += len(a)
        print(f"seed {seed}: {len(a)} answers identical")
    print(f"{total} answers identical")


if __name__ == "__main__":
    main()
