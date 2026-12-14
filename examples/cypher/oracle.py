#!/usr/bin/env python3
"""Independent oracle for the Cypher fixtures (ADR 0021, stage M0).

Every expected result in `cases.jsonl` is computed here, in plain Python straight from the graph files, with no Cypher
engine involved. The queries are the claim; the Python functions are the independent reading of what they must return.

    python3 examples/cypher/oracle.py --write     # regenerate cases.jsonl and writes.jsonl
    python3 examples/cypher/oracle.py --check     # fail if cases.jsonl or the graph hashes differ, or a generated query
                                                  # (generated.jsonl, #500) is answered differently by the engine
    python3 examples/cypher/oracle.py --summary   # counts per graph and status

Data model (ADR 0021, M0): a node's properties are the virtual ones (`id`, `kind`, `label`, `parentId`) plus the payload
table's; an edge's are `id`, `kind`, `weight` (when present) plus the payload table's. The `kind` of a node is its single
label, the `kind` of an edge its relationship type. Edges without a target, or with a target the graph does not have,
are excluded before any query runs.
"""
import argparse
import collections
import copy
import hashlib
import json
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
OUT = os.path.join(HERE, "cases.jsonl")
SUMS = os.path.join(HERE, "graphs", "SHA256SUMS")
WRITES = os.path.join(HERE, "writes.jsonl")


class Graph:
    def __init__(self, name, payload=None):
        raw = json.load(open(os.path.join(HERE, "graphs", f"{name}.json")))
        extra = json.load(open(os.path.join(HERE, "payloads", f"{payload}.json"))) if payload else {"nodes": {}, "edges": {}}
        self.nodes = {}
        for n in raw["nodes"]:
            props = {"id": n["id"], "kind": n["kind"], "label": n["label"], "parentId": n.get("parentId")}
            for k, v in extra["nodes"].get(n["id"], {}).items():
                assert k not in props, f"payload key {k} collides with a virtual property"
                props[k] = v
            self.nodes[n["id"]] = props
        self.edges = []
        for e in raw["edges"]:
            if e.get("target") is None or e["target"] not in self.nodes:
                continue
            props = {"id": e["id"], "kind": e["kind"]}
            if e.get("weight") is not None:
                props["weight"] = e["weight"]
            for k, v in extra["edges"].get(e["id"], {}).items():
                assert k not in props, f"payload key {k} collides with a virtual property"
                props[k] = v
            self.edges.append({"id": e["id"], "kind": e["kind"], "source": e["source"], "target": e["target"], "props": props})

    def of_kind(self, *kinds):
        return [e for e in self.edges if e["kind"] in kinds]

    def nodes_of(self, kind):
        return [p for p in self.nodes.values() if p["kind"] == kind]


def count(n):
    return [[n]]


def undirected_matches(edges):
    """`(a)-[r]-(b)`: a self-loop matches once, any other edge twice (once per direction)."""
    return sum(1 if e["source"] == e["target"] else 2 for e in edges)


def two_hops(edges):
    """Pairs of distinct edges e1, e2 with e1.target == e2.source (relationship uniqueness within one pattern)."""
    return [(a, b) for a in edges for b in edges if a["id"] != b["id"] and a["target"] == b["source"]]


def top_by(counter, n):
    return [[k, v] for k, v in sorted(counter.items(), key=lambda kv: (-kv[1], kv[0]))[:n]]



# ---- the semantics of the Cypher 25 / GQL constructs (cases `c25-*`) -----------------------------------------------------
# Rows are dicts from variable to value. Each operator is written from the GQL and Cypher 25 descriptions, not from
# Arqlet's lowering: `FOR` is UNWIND, `FILTER` a WHERE on the working table, `LET` an added column, `NEXT` the end of one
# linear query and the start of the next with only the returned columns in scope. Truth values are True, False and None
# (unknown); a filter keeps a row only on True.


def tv_not(a):
    return None if a is None else not a


def tv_and(a, b):
    if a is False or b is False:
        return False
    return None if a is None or b is None else True


def tv_or(a, b):
    if a is True or b is True:
        return True
    return None if a is None or b is None else False


def _num(x):
    return isinstance(x, (int, float)) and not isinstance(x, bool)


def ceq(a, b):
    """Equality of two property values as Cypher has it for MERGE: a boolean is never equal to a number (Python's True == 1),
    and values of different types are never equal."""
    if isinstance(a, bool) != isinstance(b, bool):
        return False
    return a == b


def compare(op, a, b):
    """`=`, `<>`, `<`, `<=`, `>`, `>=` with null and the types of Cypher: null gives unknown; values of different types
    are unequal and, for an order, unknown."""
    if a is None or b is None:
        return None
    same = (_num(a) and _num(b)) or (isinstance(a, str) and isinstance(b, str)) or (isinstance(a, bool) and isinstance(b, bool))
    if op == "=":
        return a == b if same else False
    if op == "<>":
        return a != b if same else True
    if not same or isinstance(a, bool):
        return None
    return {"<": a < b, "<=": a <= b, ">": a > b, ">=": a >= b}[op]


def op_for(rows, var, expr):
    """`FOR var IN expr`: a row per element; a null or empty list leaves no row; a null element is a row."""
    out = []
    for r in rows:
        assert var not in r, f"`{var}` is already declared"
        items = expr(r)
        if items is None:
            continue
        assert isinstance(items, list)
        out.extend({**r, var: item} for item in items)
    return out


def op_filter(rows, cond):
    return [r for r in rows if cond(r) is True]


def op_let(rows, var, expr):
    """`LET var = expr`: adds a column. GQL and Cypher 25 refuse a name that is already in scope."""
    out = []
    for r in rows:
        assert var not in r, f"`{var}` is already declared"
        out.append({**r, var: expr(r)})
    return out


def op_next(rows, columns):
    """`NEXT`: the rows go on with only the returned columns."""
    return [{c: r[c] for c in columns} for r in rows]


def op_group(rows, keys, aggregates):
    """`RETURN keys..., aggregates... GROUP BY keys`: one row per distinct key tuple (null equals null here); with no
    keys, one row even for no input. `keys` and `aggregates` are ordered dicts of name to function."""
    groups = {}
    for r in rows:
        k = tuple(f(r) for f in keys.values())
        groups.setdefault(json.dumps(k, sort_keys=True), (k, []))[1].append(r)
    if not keys and not groups:
        groups[""] = ((), [])
    return [{**dict(zip(keys, k)), **{name: f(members) for name, f in aggregates.items()}} for k, members in groups.values()]


def case_simple(value, whens, otherwise=None):
    """Simple CASE, extended form: each WHEN has a list of operands (`WHEN 1, 2`) or tests (`WHEN > 2`, `WHEN IS NULL`);
    the first WHEN with a test that is True wins. A test that is unknown does not match; no match gives ELSE or null."""
    for tests, result in whens:
        if any(t(value) is True for t in tests):
            return result
    return otherwise


def t_is(x):
    return lambda v: compare("=", v, x)


def t_cmp(op, x):
    return lambda v: compare(op, v, x)


def t_null(v):
    return v is None


def t_not_null(v):
    return v is not None


# ---- cases ---------------------------------------------------------------------------------------------------------
# (id, graph, payload, query, status, ordered, columns, expected-rows function or error class, note)
# status: supported  - must give exactly these rows
#         later      - in ADR 0021's "Later" column: must be rejected now; rows recorded for the day it is supported
#         rejected   - outside the first release; must be rejected with `error`
#         open       - the ADR is silent; decide before implementing (rows recorded when they are clear)
#         invalid    - not valid Cypher; must give a syntax error


def step_edges(g, kinds, direction):
    """The steps a path may take, as (edge, from node, to node), edges in file order. `direction` is out, in or both; a
    self-loop is one step."""
    steps = []
    for e in g.edges:
        if kinds and e["kind"] not in kinds:
            continue
        if direction in ("out", "both"):
            steps.append((e, e["source"], e["target"]))
        if direction in ("in", "both") and not (direction == "both" and e["source"] == e["target"]):
            steps.append((e, e["target"], e["source"]))
    return steps


def quant(kind, values):
    """`all`, `any`, `none` and `single` of a list of booleans and nulls (#518), by the definition and not by counting: the
    answer is true (false) when it is true (false) for every way of reading each null as a boolean, and null when the ways
    disagree."""
    import itertools

    holes = [i for i, v in enumerate(values) if v is None]
    answers = set()
    for fill in itertools.product([False, True], repeat=len(holes)):
        full = list(values)
        for i, b in zip(holes, fill):
            full[i] = b
        t = sum(full)
        answers.add({"all": t == len(full), "any": t > 0, "none": t == 0, "single": t == 1}[kind])
    return answers.pop() if len(answers) == 1 else None


def shortest_paths(g, src, dst, kinds=(), direction="out", lo=1, hi=None, keep=lambda e: True, keep_node=lambda n: True):
    """Every shortest path from `src` to `dst` as (node ids, edge ids) (#427; independent of the engine's parent pointers):
    the distance of every node from `src` by levels, then every walk from `src` whose levels rise by one and that ends at
    `dst` at its distance. `src` equal to `dst` gives the path of no edges when `lo` is 0, none otherwise; no path, none."""
    if not keep_node(src) or not keep_node(dst):
        return []
    if src == dst:
        return [([src], [])] if lo == 0 else []
    steps = [s for s in step_edges(g, kinds, direction) if keep(s[0]) and keep_node(s[1]) and keep_node(s[2])]
    dist = {src: 0}
    level = 0
    while dst not in dist and (hi is None or level < hi):
        level += 1
        new = {t for (_, f, t) in steps if dist.get(f) == level - 1 and t not in dist}
        if not new:
            break
        for t in new:
            dist[t] = level
    if dst not in dist:
        return []
    found = []

    def walk(node, nodes, edges):
        if node == dst:
            found.append((nodes, edges))
            return
        for (e, f, t) in steps:
            if f == node and dist.get(t) == dist[node] + 1 and dist[t] <= dist[dst]:
                walk(t, nodes + [t], edges + [e["id"]])

    walk(src, [src], [])
    return found


def first_shortest(g, src, dst, kinds=(), direction="out", lo=1, hi=None):
    """The path `shortestPath` returns (#427), by the rule the engine documents: breadth first from `src`, edges of a node in
    file order; a node keeps the first edge that reached it; the path follows those parents back from `dst`. As (node ids,
    edge ids), or None."""
    if src == dst:
        return ([src], []) if lo == 0 else None
    steps = step_edges(g, kinds, direction)
    parent = {src: None}
    frontier = [src]
    level = 0
    while frontier and dst not in parent and (hi is None or level < hi):
        level += 1
        nxt = []
        for n in frontier:
            for (e, f, t) in steps:
                if f == n and t not in parent:
                    parent[t] = (e["id"], n)
                    nxt.append(t)
        frontier = nxt
    if dst not in parent:
        return None
    nodes, edges = [dst], []
    while parent[nodes[-1]] is not None:
        e, before = parent[nodes[-1]]
        edges.append(e)
        nodes.append(before)
    return nodes[::-1], edges[::-1]


def path_json(g, nodes, edges):
    """A path as the test harness shows it: the store's index of every node (file order) and of every resolved edge."""
    node_index = {n: i for i, n in enumerate(g.nodes)}
    edge_index = {e["id"]: i for i, e in enumerate(g.edges)}
    return {"path": {"nodes": [f"node {node_index[n]}" for n in nodes], "relationships": [f"edge {edge_index[e]}" for e in edges]}}


def cases():
    C = []

    def add(cid, graph, query, status, fn=None, columns=None, ordered=False, payload=None, error=None, note=None):
        C.append((cid, graph, payload, query, status, ordered, columns, fn, error, note))

    # small.json: a self-loop, a parallel edge and an unresolved edge among five `calls` edges.
    add("small-01", "small", "MATCH (a)-[r:calls]->(b) RETURN a.id, b.id", "supported", lambda g: [[e["source"], e["target"]] for e in g.of_kind("calls")], ["a.id", "b.id"], note="the unresolved edge is excluded; the self-loop and the parallel edge each count")
    add("small-02", "small", "MATCH (a)-[r:calls]->(a) RETURN r.id", "supported", lambda g: [[e["id"]] for e in g.of_kind("calls") if e["source"] == e["target"]], ["r.id"], note="a pattern that reuses a variable finds the self-loop")
    add("small-03", "small", "MATCH (n) WHERE n.parentId = 'root' RETURN n.label ORDER BY n.label", "supported", lambda g: [[p["label"]] for p in sorted(g.nodes.values(), key=lambda p: p["label"]) if p["parentId"] == "root"], ["n.label"], ordered=True)
    add("small-04", "small", "MATCH (n:directory) RETURN count(n)", "supported", lambda g: count(len(g.nodes_of("directory"))), ["count(n)"])
    add("small-05", "small", "MATCH (a)-[r:calls]-(b) RETURN count(*)", "supported", lambda g: count(undirected_matches(g.of_kind("calls"))), ["count(*)"], note="undirected: the self-loop matches once, every other edge twice")
    add("small-06", "small", "MATCH ()-[r]->() RETURN count(r)", "supported", lambda g: count(len(g.edges)), ["count(r)"], note="five edges in the file, four resolved")
    add("small-07", "small", "MATCH (n) WHERE n.nope IS NULL RETURN count(n)", "supported", lambda g: count(len(g.nodes)), ["count(n)"], note="a property the node does not have is null")

    # #413: LIMIT without ORDER BY gives the first rows of the run without it, in the store's order (nodes as exported, the edges
    # of a node in the order of the export); #417: the count of all edges.
    add("lim-01", "layerweave-code", "MATCH (n) RETURN n.id LIMIT 10", "supported", lambda g: [[p["id"]] for p in g.nodes.values()][:10], ["n.id"], ordered=True, note="the first ten nodes of the export")
    add("lim-02", "layerweave-code", "MATCH (n:function) RETURN n.id SKIP 2 LIMIT 3", "supported", lambda g: [[p["id"]] for p in g.nodes_of("function")][2:5], ["n.id"], ordered=True)
    add("lim-03", "layerweave-code", "MATCH (n) RETURN n.id LIMIT 0", "supported", lambda g: [], ["n.id"], ordered=True)
    add("lim-04", "layerweave-code", "MATCH (n) RETURN DISTINCT n.label LIMIT 5", "supported", lambda g: [[l] for l in list(dict.fromkeys(p["label"] for p in g.nodes.values()))[:5]], ["n.label"], ordered=True, note="the first five different labels")
    add("lim-05", "layerweave-code", "MATCH (a)-[r:calls]->(b) RETURN a.id, b.id LIMIT 7", "supported", lambda g: [[e["source"], e["target"]] for p in g.nodes.values() for e in g.of_kind("calls") if e["source"] == p["id"]][:7], ["a.id", "b.id"], ordered=True, note="edges of a node in export order, nodes in export order")
    add("lim-06", "layerweave-code", "MATCH (a)-[r:calls]->(b) WHERE b.label = 'run' RETURN a.id SKIP 1 LIMIT 3", "supported", lambda g: [[e["source"]] for p in g.nodes.values() for e in g.of_kind("calls") if e["source"] == p["id"] and g.nodes[e["target"]]["label"] == "run"][1:4], ["a.id"], ordered=True)
    add("lim-07", "layerweave-code", "MATCH (n) RETURN n.id LIMIT 1000", "supported", lambda g: [[p["id"]] for p in g.nodes.values()], ["n.id"], ordered=True, note="a limit above the row count")
    add("edge-01", "layerweave-code", "MATCH ()-[r]->() RETURN count(*)", "supported", lambda g: count(len(g.edges)), ["count(*)"])
    add("edge-02", "layerweave-code", "MATCH (a)-[r]->(b) RETURN count(r) AS c", "supported", lambda g: count(len(g.edges)), ["c"])
    add("edge-03", "small", "MATCH ()-[r:calls]->() RETURN count(*)", "supported", lambda g: count(len(g.of_kind("calls"))), ["count(*)"], note="a type restriction: counted per type or scanned")
    add("edge-04", "small", "MATCH ()-[r:nothing]->() RETURN count(r)", "supported", lambda g: count(0), ["count(r)"], note="a type no edge has")
    add("edge-05", "small", "MATCH (a)-[r]->(b) RETURN count(*) + 1 AS c", "supported", lambda g: count(len(g.edges) + 1), ["c"])

    # layerweave-code.json: 148 nodes; five labels occur more than once (`run` twice, `lib.rs` eight times).
    add("code-01", "layerweave-code", "MATCH (n:function) RETURN count(n)", "supported", lambda g: count(len(g.nodes_of("function"))), ["count(n)"])
    add("code-02", "layerweave-code", "MATCH (a)-[r:calls]->(b) RETURN count(r)", "supported", lambda g: count(len(g.of_kind("calls"))), ["count(r)"])
    add("code-03", "layerweave-code", "MATCH (a)-[r]->(a) RETURN a.label ORDER BY a.label", "supported", lambda g: [[g.nodes[e["source"]]["label"]] for e in sorted((e for e in g.edges if e["source"] == e["target"]), key=lambda e: g.nodes[e["source"]]["label"])], ["a.label"], ordered=True, note="four self-loops of any kind")
    add("code-04", "layerweave-code", "MATCH (a)-[:calls]->(b)-[:calls]->(c) RETURN count(*)", "supported", lambda g: count(len(two_hops(g.of_kind("calls")))), ["count(*)"], note="relationship uniqueness: the two edges of a path differ")
    add("code-05", "layerweave-code", "MATCH (a)-[:calls]->(b) RETURN a.label, count(b) AS n ORDER BY n DESC, a.label LIMIT 3", "supported", lambda g: top_by(collections.Counter(g.nodes[e["source"]]["label"] for e in g.of_kind("calls")), 3), ["a.label", "n"], ordered=True, note="groups by the label value: two nodes called `run` form one group of 10")
    add("code-06", "layerweave-code", "MATCH (a)-[:calls]->(b) RETURN a.id, count(b) AS n ORDER BY n DESC, a.id LIMIT 3", "supported", lambda g: top_by(collections.Counter(e["source"] for e in g.of_kind("calls")), 3), ["a.id", "n"], ordered=True, note="groups by node: the same query by id gives different leaders than by label")
    add("code-07", "layerweave-code", "MATCH (n) WHERE n.parentId IS NULL RETURN count(n)", "supported", lambda g: count(sum(1 for p in g.nodes.values() if p["parentId"] is None)), ["count(n)"])
    add("code-08", "layerweave-code", "MATCH (a:container)-[r:depends]->(b:container) RETURN count(r)", "supported", lambda g: count(sum(1 for e in g.of_kind("depends") if g.nodes[e["source"]]["kind"] == "container" and g.nodes[e["target"]]["kind"] == "container")), ["count(r)"])

    # org-chart.json: edge kinds with a space need backticks.
    add("org-01", "org-chart", "MATCH (a)-[r:`reports to`]->(b) RETURN count(r)", "supported", lambda g: count(len(g.of_kind("reports to"))), ["count(r)"])
    add("org-02", "org-chart", "MATCH ()-[r:`dotted line`]->() RETURN count(r)", "supported", lambda g: count(len(g.of_kind("dotted line"))), ["count(r)"])
    add("org-03", "org-chart", "MATCH (p:person) RETURN count(p)", "supported", lambda g: count(len(g.nodes_of("person"))), ["count(p)"])
    add("org-04", "org-chart", "MATCH (a)-[:`reports to`]->(m) RETURN m.label, count(a) AS reports ORDER BY reports DESC, m.label LIMIT 3", "supported", lambda g: top_by(collections.Counter(g.nodes[e["target"]]["label"] for e in g.of_kind("reports to")), 3), ["m.label", "reports"], ordered=True)

    # network-vlan.json
    add("net-01", "network-vlan", "MATCH (n:host) RETURN count(n)", "supported", lambda g: count(len(g.nodes_of("host"))), ["count(n)"])
    add("net-02", "network-vlan", "MATCH (a)-[r:deny]->(b) RETURN a.label, b.label ORDER BY a.label, b.label", "supported", lambda g: [[g.nodes[e["source"]]["label"], g.nodes[e["target"]]["label"]] for e in sorted(g.of_kind("deny"), key=lambda e: (g.nodes[e["source"]]["label"], g.nodes[e["target"]]["label"]))], ["a.label", "b.label"], ordered=True)
    add("net-03", "network-vlan", "MATCH (a)-[r:`wan backup`]->(b) RETURN count(r)", "supported", lambda g: count(len(g.of_kind("wan backup"))), ["count(r)"])
    add("net-04", "network-vlan", "MATCH (a:switch)-[r]-(b:switch) RETURN count(*)", "supported", lambda g: count(undirected_matches([e for e in g.edges if g.nodes[e["source"]]["kind"] == "switch" and g.nodes[e["target"]]["kind"] == "switch"])), ["count(*)"], note="eleven switch-to-switch edges of different kinds, each matched in both directions")
    add("net-05", "network-vlan", "MATCH (f:firewall)-[r:allow|deny]->(s:switch) RETURN f.label, count(r) AS rules ORDER BY f.label", "supported", lambda g: sorted([[k, v] for k, v in collections.Counter(g.nodes[e["source"]]["label"] for e in g.of_kind("allow", "deny") if g.nodes[e["source"]]["kind"] == "firewall" and g.nodes[e["target"]]["kind"] == "switch").items()]), ["f.label", "rules"], ordered=True, note="relationship type alternatives with a grouping")

    # Constructs the first release must reject (ADR 0021, items 4 and 5). decypher before 0.3 dropped the first four silently; the guard now rejects them from its HIR.
    add("reject-01", "small", "MATCH p = shortestPath((a)-[*2..4]-(b)) RETURN p", "later", error="unsupported", note="a path selector with a minimum above 1 (#427); decypher 0.2 dropped shortestPath (upstream #133). shortestPath with a minimum of 0 or 1 is supported, see the path-* cases")
    add("reject-02", "small", "MATCH (a)-[:calls]->{1,3}(b) RETURN b", "later", error="unsupported", note="a quantified relationship; decypher 0.2 lowered it to one hop (upstream #134)")
    add("reject-03", "small", "MATCH (n WHERE n.label = 'Parse') RETURN n", "later", error="unsupported", note="WHERE inside a pattern; decypher 0.2 dropped it (upstream #132)")
    add("reject-04", "small", "MATCH (a)((x)-[:calls]->(y)){2}(b) RETURN b", "later", error="unsupported", note="a quantified path pattern; decypher 0.2 split it into three patterns (upstream #134)")
    add("reject-05", "small", "CREATE (n:function {label: 'x'})", "rejected", error="unsupported", note="writes are outside the first release")
    add("reject-06", "small", "MATCH (n) DETACH DELETE n", "rejected", error="unsupported")
    add("reject-07", "small", "CALL db.index.vector.queryNodes('emb', 5, $v) YIELD node, score RETURN node", "rejected", error="unsupported", note="procedures other than the ones we define")
    add("reject-08", "small", "RETURN foo_bar(1) AS x", "rejected", error="unsupported", note="decypher accepts unknown function names; our function table does not")
    add("reject-09", "small", "MATCH (n RETURN n", "invalid", error="syntax")

    # The cases of the spike (2026-11-21): a graph with a cycle, a self-loop and parallel edges. Properties come from the payload.
    P = "spike"

    def names(g, pred=lambda p: True):
        return [[p["name"]] for p in g.nodes.values() if p["kind"] == "Person" and pred(p)]

    def knows_paths(g, lo, hi):
        edges = g.of_kind("KNOWS")
        paths = [[e] for e in edges]
        found = []
        for length in range(1, hi + 1):
            if length >= lo:
                found.extend(paths)
            paths = [p + [e] for p in paths for e in edges if e["source"] == p[-1]["target"] and all(e["id"] != q["id"] for q in p)]
        return found

    add("spike-01", "spike", "MATCH (n:Person) RETURN n.name", "supported", lambda g: names(g), ["n.name"], payload=P)
    add("spike-02", "spike", "MATCH (a)-[r:KNOWS]->(b) RETURN a.name, b.name", "supported", lambda g: [[g.nodes[e["source"]]["name"], g.nodes[e["target"]]["name"]] for e in g.of_kind("KNOWS")], ["a.name", "b.name"], payload=P, note="six edges, two of them parallel and one a self-loop")
    add("spike-03", "spike", "MATCH (a)-[r:KNOWS|FOLLOWS]-(b) RETURN count(*)", "supported", lambda g: count(undirected_matches(g.of_kind("KNOWS", "FOLLOWS"))), ["count(*)"], payload=P, note="13: six KNOWS edges and one FOLLOWS edge; the self-loop once")
    def reached_names(g):
        return [[n] for n in sorted({g.nodes[p[-1]["target"]]["name"] for p in knows_paths(g, 1, 2)})]

    def optional_follows(g):
        rows = []
        for p in g.nodes.values():
            follows = [e for e in g.of_kind("FOLLOWS") if e["source"] == p["id"]]
            if follows:
                rows.extend([p["name"], g.nodes[e["target"]]["name"]] for e in follows)
            else:
                rows.append([p["name"], None])
        return rows

    add("spike-04", "spike", "MATCH (a)-[:KNOWS*1..2]->(b) RETURN DISTINCT b.name", "supported", reached_names, ["b.name"], payload=P)
    add("spike-05", "spike", "MATCH (a)-[:KNOWS*2]->(b) RETURN count(*)", "supported", lambda g: count(len(knows_paths(g, 2, 2))), ["count(*)"], payload=P, note="10 paths of exactly two distinct edges")
    add("spike-05b", "spike", "MATCH (b)<-[r:KNOWS*2]-(a {id: 'dee'}) RETURN b.name AS b, [x IN r | id(x)] AS ids", "supported", lambda g: [[g.nodes[p[-1]["target"]]["name"], [p[1]["id"], p[0]["id"]]] for p in knows_paths(g, 2, 2) if p[0]["source"] == "dee"], ["b", "ids"], payload=P, note="a pattern written from the pinned right end: the list of edges still reads from the left node (#411)")
    add("spike-06", "spike", "MATCH (a)-[r1:KNOWS]->(b)<-[r2:KNOWS]-(c) RETURN count(*)", "supported", lambda g: count(sum(1 for x in g.of_kind("KNOWS") for y in g.of_kind("KNOWS") if x["id"] != y["id"] and x["target"] == y["target"])), ["count(*)"], payload=P, note="8: r1 and r2 are different edges")
    add("spike-07", "spike", "MATCH (a:Person) OPTIONAL MATCH (a)-[:FOLLOWS]->(b) RETURN a.name, b.name", "supported", optional_follows, ["a.name", "b.name"], payload=P, note="three rows with null, one with Ann")
    add("spike-08", "spike", "MATCH (a)-[:KNOWS]->(b) WITH a, count(b) AS c WHERE c > 1 RETURN a.name, c", "supported", lambda g: [[g.nodes[k]["name"], v] for k, v in collections.Counter(e["source"] for e in g.of_kind("KNOWS")).items() if v > 1], ["a.name", "c"], payload=P)
    add("spike-09", "spike", "MATCH (n:Person) WHERE n.nick IS NULL RETURN n.name", "supported", lambda g: names(g, lambda p: "nick" not in p), ["n.name"], payload=P)
    add("spike-10", "spike", "MATCH (n:Person) WHERE n.nick = 'x' RETURN n.name", "supported", lambda g: [], ["n.name"], payload=P, note="comparing null gives null, which filters the row out")
    add("spike-11", "spike", "MATCH (n:Person) WHERE n.name STARTS WITH 'A' OR n.name =~ 'B.*' RETURN n.name", "later", lambda g: names(g, lambda p: p["name"].startswith("A") or p["name"].startswith("B")), ["n.name"], payload=P, error="unsupported", note="`=~` is in ADR 0021's Later column: Cypher's regular expressions are Java's, and `arqlet-query` has no third-party dependency")
    add("spike-20", "spike", "MATCH (n:Person) WHERE n.name STARTS WITH 'A' OR n.name ENDS WITH 'b' OR n.name CONTAINS 'i' RETURN n.name", "supported", lambda g: names(g, lambda p: p["name"].startswith("A") or p["name"].endswith("b") or "i" in p["name"]), ["n.name"], payload=P, note="the string operators that stay in the first release: Ann starts with A, Bob ends with b, Cid contains i")
    add("spike-12", "spike", "MATCH (a:Person) WHERE EXISTS { MATCH (a)-[:KNOWS]->(b) WHERE b.age > 35 } RETURN a.name", "supported", lambda g: [[p["name"]] for p in g.nodes.values() if any(e["source"] == p["id"] and g.nodes[e["target"]]["age"] > 35 for e in g.of_kind("KNOWS"))], ["a.name"], payload=P, note="EXISTS subquery (#313)")
    add("spike-13", "spike", "UNWIND [1, 2, 3] AS x RETURN x * 2", "supported", lambda g: [[2], [4], [6]], ["x * 2"], payload=P)
    add("spike-14", "spike", "MATCH (n:Person) RETURN n.name ORDER BY n.age DESC SKIP 1 LIMIT 2", "supported", lambda g: [[p["name"]] for p in sorted(g.nodes.values(), key=lambda p: -p["age"])][1:3], ["n.name"], ordered=True, payload=P)
    add("spike-15", "spike", "MATCH p = shortestPath((a:Person {name: 'Dee'})-[*]->(b:Person {name: 'Bob'})) RETURN length(p)", "supported", lambda g: count(2), ["length(p)"], payload=P, note="Dee -> Ann -> Bob (shortestPath, #427)")
    add("spike-16", "spike", "MATCH (a:Person {name: 'Ann'}) RETURN size([(a)-[:KNOWS]->(b) | b.name])", "open", lambda g: count(sum(1 for e in g.of_kind("KNOWS") if e["source"] == "ann")), ["size([(a)-[:KNOWS]->(b) | b.name])"], payload=P, note="pattern comprehension is not in the ADR's subset table")
    add("spike-17", "spike", "MATCH (n:Person) RETURN CASE WHEN n.age < 18 THEN 'minor' ELSE 'adult' END AS g ORDER BY g", "supported", lambda g: [["minor" if p["age"] < 18 else "adult"] for p in sorted(g.nodes.values(), key=lambda p: ("minor" if p["age"] < 18 else "adult"))], ["g"], ordered=True, payload=P)
    add("spike-18", "spike", "MATCH ()-[r:KNOWS {since: 2020}]->() RETURN r.id", "supported", lambda g: [[e["id"]] for e in g.of_kind("KNOWS") if e["props"].get("since") == 2020], ["r.id"], payload=P, note="a payload property on an edge, used in the pattern")
    add("spike-19", "spike", "MATCH (n:Person) RETURN n.nick", "supported", lambda g: [[None] for p in g.nodes.values() if p["kind"] == "Person"], ["n.nick"], payload=P, note="null as an output value")

    # The function table and UNION (2026-11-25). `id` and `elementId` give the model's string id.
    def people(g):
        return [p for p in g.nodes.values() if p["kind"] == "Person"]

    def per_person(fn):
        return lambda g: [fn(p) for p in people(g)]

    def edge_counts_by_type(g):
        c = collections.Counter(e["kind"] for e in g.edges)
        return [[k, c[k]] for k in sorted(c)]

    def follows_or_null(g):
        rows = []
        for p in people(g):
            follows = [e for e in g.of_kind("FOLLOWS") if e["source"] == p["id"]]
            for e in follows:
                m = g.nodes[e["target"]]
                rows.append([p["name"], e["kind"], m["id"], m["name"].upper(), len(m["name"])])
            if not follows:
                rows.append([p["name"], None, None, None, None])
        return rows

    def known_per_person(g):
        known = collections.defaultdict(list)
        for e in g.of_kind("KNOWS"):
            known[e["source"]].append(g.nodes[e["target"]]["name"])
        return [[g.nodes[k]["name"], len(v), g.nodes[k]["name"].upper()] for k, v in known.items()]

    add("fn-01", "spike", "MATCH (n:Person) RETURN id(n), elementId(n), labels(n)", "supported", per_person(lambda p: [p["id"], p["id"], [p["kind"]]]), ["id(n)", "elementId(n)", "labels(n)"], payload=P, note="a node has one label, its kind")
    add("fn-02", "spike", "MATCH (a)-[r:FOLLOWS]->(b) RETURN id(r), type(r), id(a), id(b)", "supported", lambda g: [[e["id"], e["kind"], e["source"], e["target"]] for e in g.of_kind("FOLLOWS")], ["id(r)", "type(r)", "id(a)", "id(b)"], payload=P)
    add("fn-03", "spike", "MATCH ()-[r]->() RETURN type(r) AS t, count(*) AS c ORDER BY t", "supported", edge_counts_by_type, ["t", "c"], ordered=True, payload=P, note="a function as a grouping key")
    add("fn-04", "spike", "MATCH (n:Person) RETURN toUpper(n.name), toLower(n.name), size(n.name), reverse(n.name)", "supported", per_person(lambda p: [p["name"].upper(), p["name"].lower(), len(p["name"]), p["name"][::-1]]), ["toUpper(n.name)", "toLower(n.name)", "size(n.name)", "reverse(n.name)"], payload=P)
    add("fn-05", "spike", "MATCH (n:Person) WHERE toLower(n.name) STARTS WITH 'a' RETURN n.name", "supported", lambda g: [[p["name"]] for p in people(g) if p["name"].lower().startswith("a")], ["n.name"], payload=P, note="a function in WHERE")
    add("fn-06", "spike", "RETURN size('stra\u00dfe') AS a, toUpper('stra\u00dfe') AS b, reverse('a\u00f1b') AS c, size([1, 2, 3]) AS d, reverse([1, 2, 3]) AS e", "supported", lambda g: [[len("stra\u00dfe"), "stra\u00dfe".upper(), "a\u00f1b"[::-1], 3, [3, 2, 1]]], ["a", "b", "c", "d", "e"], payload=P, note="sizes count characters, not bytes; upper case may be longer")
    add("fn-07", "spike", "RETURN trim('  a b  ') AS a, ltrim('  a ') AS b, rtrim(' a  ') AS c", "supported", lambda g: [["  a b  ".strip(), "  a ".lstrip(), " a  ".rstrip()]], ["a", "b", "c"], payload=P)
    add("fn-08", "spike", "RETURN replace('banana', 'an', 'AN') AS a, replace('ab', '', '-') AS b, split('a,b,,c,', ',') AS c", "supported", lambda g: [["banana".replace("an", "AN"), "ab".replace("", "-"), "a,b,,c,".split(",")]], ["a", "b", "c"], payload=P, note="empty parts are kept")
    add("fn-09", "spike", "RETURN substring('hello', 1) AS a, substring('hello', 1, 3) AS b, substring('hello', 9) AS c, left('hello', 2) AS d, right('hello', 2) AS e, left('hi', 9) AS f", "supported", lambda g: [["hello"[1:], "hello"[1:4], "hello"[9:], "hello"[:2], "hello"[-2:], "hi"[:9]]], ["a", "b", "c", "d", "e", "f"], payload=P, note="positions start at 0")
    add("fn-10", "spike", "MATCH (n:Person) RETURN coalesce(n.nick, n.name, 'x') AS c", "supported", per_person(lambda p: [p.get("nick") or p["name"]]), ["c"], payload=P)
    add("fn-11", "spike", "RETURN toString(42) AS a, toString(-1.5) AS b, toString(2.0) AS c, toString(true) AS d, toString('s') AS e", "supported", lambda g: [[str(42), str(-1.5), str(2.0), "true", "s"]], ["a", "b", "c", "d", "e"], payload=P)
    add("fn-12", "spike", "MATCH (n:Person) OPTIONAL MATCH (n)-[r:FOLLOWS]->(m) RETURN n.name, type(r), id(m), toUpper(m.name), size(m.name)", "supported", follows_or_null, ["n.name", "type(r)", "id(m)", "toUpper(m.name)", "size(m.name)"], payload=P, note="a function of null is null")
    add("fn-13", "spike", "MATCH (a:Person)-[:KNOWS]->(b) RETURN a.name, size(collect(b.name)) AS n, toUpper(a.name) AS u", "supported", known_per_person, ["a.name", "n", "u"], payload=P, note="a function around an aggregate, beside a function that groups")
    add("fn-14", "spike", "MATCH (n:Person) RETURN collect(toLower(n.name)) AS l", "supported", lambda g: [[[p["name"].lower() for p in people(g)]]], ["l"], payload=P, note="a function inside an aggregate")
    add("fn-15", "spike", "MATCH (n:Person) RETURN coalesce(sum(n.missing), 0) + count(*) AS x", "supported", lambda g: [[0 + len(people(g))]], ["x"], payload=P)
    add("fn-16", "spike", "RETURN toUpper(null) AS a, size(null) AS b, replace('a', null, 'b') AS c, substring(null, 1) AS d, split(null, ',') AS e, coalesce(null, null) AS f", "supported", lambda g: [[None] * 6], ["a", "b", "c", "d", "e", "f"], payload=P)
    add("fn-17", "spike", "MATCH (n:Person) RETURN n.name ORDER BY size(n.name), toLower(n.name) DESC", "supported", lambda g: [[p["name"]] for p in sorted(sorted(people(g), key=lambda p: p["name"].lower(), reverse=True), key=lambda p: len(p["name"]))], ["n.name"], ordered=True, payload=P, note="functions as sort keys")
    add("fn-18", "spike", "RETURN toInteger('1') AS x", "rejected", error="unsupported", note="not in the function table")
    add("fn-19", "spike", "RETURN trim(LEADING 'x' FROM 'xxaxx') AS a, trim(TRAILING 'x' FROM 'xxaxx') AS b, trim(BOTH 'x' FROM 'xxaxx') AS c, trim('x' FROM 'xax') AS d", "supported", lambda g: [["xxaxx".lstrip("x"), "xxaxx".rstrip("x"), "xxaxx".strip("x"), "xax".strip("x")]], ["a", "b", "c", "d"], payload=P, note="trim(... FROM ...) with a character")
    add("fn-20", "spike", "RETURN trim(LEADING FROM '  a  ') AS a, trim(TRAILING FROM '  a  ') AS b, trim(BOTH FROM '  a  ') AS c", "supported", lambda g: [["  a  ".lstrip(), "  a  ".rstrip(), "  a  ".strip()]], ["a", "b", "c"], payload=P, note="trim(... FROM ...) without a character trims whitespace")

    # #576: startNode and endNode are the stored source and target, whatever direction the pattern walks the edge in.
    def ends(g, kinds, flip=False):
        return [[e["id"], e["source"], e["target"]] + ([e["target"], e["source"]] if flip else []) for e in g.of_kind(*kinds)]

    def undirected_ends(g):
        rows = []
        for e in g.of_kind("KNOWS"):
            rows.append([e["source"], e["target"], e["source"], e["target"]])
            if e["source"] != e["target"]:
                rows.append([e["target"], e["source"], e["source"], e["target"]])
        return rows

    def start_end_or_null(g):
        rows = []
        for p in people(g):
            follows = [e for e in g.of_kind("FOLLOWS") if e["source"] == p["id"]]
            rows.extend([p["name"], e["source"], e["target"]] for e in follows)
            if not follows:
                rows.append([p["name"], None, None])
        return rows

    add("fn-21", "spike", "MATCH (a)-[r:KNOWS]->(b) RETURN id(r), id(startNode(r)), id(endNode(r))", "supported", lambda g: ends(g, ["KNOWS"]), ["id(r)", "id(startNode(r))", "id(endNode(r))"], payload=P, note="six edges, two of them parallel and one a self-loop: each has its own ends")
    add("fn-22", "spike", "MATCH (a)<-[r:KNOWS]-(b) RETURN id(r), id(startNode(r)), id(endNode(r)), id(a), id(b)", "supported", lambda g: ends(g, ["KNOWS"], flip=True), ["id(r)", "id(startNode(r))", "id(endNode(r))", "id(a)", "id(b)"], payload=P, note="a reversed pattern: startNode is the stored source, which is b, not a")
    add("fn-23", "spike", "MATCH (a)-[r:KNOWS]->(a) RETURN id(r), id(startNode(r)), id(endNode(r))", "supported", lambda g: [r for r in ends(g, ["KNOWS"]) if r[1] == r[2]], ["id(r)", "id(startNode(r))", "id(endNode(r))"], payload=P, note="a self-loop starts and ends at the same node")
    add("fn-24", "spike", "MATCH (a)-[r:KNOWS]-(b) RETURN id(a), id(b), id(startNode(r)), id(endNode(r))", "supported", undirected_ends, ["id(a)", "id(b)", "id(startNode(r))", "id(endNode(r))"], payload=P, note="an undirected pattern: the self-loop once, any other edge in both orders, the ends the same in both")
    add("fn-25", "spike", "MATCH (a)-[r:KNOWS]->(b) RETURN startNode(r) = a AS s, endNode(r) = b AS e, startNode(r) = b AS x", "supported", lambda g: [[True, True, e["source"] == e["target"]] for e in g.of_kind("KNOWS")], ["s", "e", "x"], payload=P, note="the values are nodes, equal to the nodes of the pattern")
    add("fn-26", "spike", "MATCH (n:Person) OPTIONAL MATCH (n)-[r:FOLLOWS]->(m) RETURN n.name, id(startNode(r)), id(endNode(r))", "supported", start_end_or_null, ["n.name", "id(startNode(r))", "id(endNode(r))"], payload=P, note="null for a missing relationship")
    add("fn-27", "spike", "MATCH (a {id: 'ann'})-[r:KNOWS*2]->(b) UNWIND r AS e RETURN id(e), id(startNode(e)), id(endNode(e))", "supported", lambda g: [[e["id"], e["source"], e["target"]] for p in knows_paths(g, 2, 2) if p[0]["source"] == "ann" for e in p], ["id(e)", "id(startNode(e))", "id(endNode(e))"], payload=P, note="the ids-only pattern of #576: the edges of a list, with their ends")

    def older(g, limit):
        return [p["name"] for p in people(g) if p["age"] > limit]

    def younger(g, limit):
        return [p["name"] for p in people(g) if p["age"] < limit]

    def distinct(rows):
        out = []
        for row in rows:
            if row not in out:
                out.append(row)
        return out

    def known_or_followed(g):
        rows = [[g.nodes[e["target"]]["name"], "known"] for e in g.of_kind("KNOWS")]
        rows += [[g.nodes[e["target"]]["name"], "followed"] for e in g.of_kind("FOLLOWS")]
        return distinct(rows)

    BOTH = "MATCH (n:Person) WHERE n.age > 28 RETURN n.name AS x {} MATCH (n:Person) WHERE n.age < 35 RETURN n.name AS x"
    add("union-01", "spike", BOTH.format("UNION"), "supported", lambda g: distinct([[n] for n in older(g, 28) + younger(g, 35)]), ["x"], payload=P, note="Ann is in both parts and comes once")
    add("union-02", "spike", BOTH.format("UNION ALL"), "supported", lambda g: [[n] for n in older(g, 28) + younger(g, 35)], ["x"], payload=P, note="Ann comes twice")
    add("union-03", "spike", "RETURN 1 AS x UNION ALL RETURN 2 AS x UNION ALL RETURN 1 AS x", "supported", lambda g: [[1], [2], [1]], ["x"], payload=P, note="three parts")
    add("union-04", "spike", "MATCH (a)-[:KNOWS]->(b) RETURN b.name AS name, 'known' AS how UNION MATCH (a)-[:FOLLOWS]->(b) RETURN b.name AS name, 'followed' AS how", "supported", known_or_followed, ["name", "how"], payload=P, note="UNION also removes the duplicates within one part")
    add("union-05", "spike", "MATCH (n:Person) RETURN n.name AS x ORDER BY n.age DESC LIMIT 1 UNION ALL MATCH (n:Person) RETURN n.name AS x ORDER BY n.age LIMIT 1", "supported", lambda g: [[max(people(g), key=lambda p: p["age"])["name"]], [min(people(g), key=lambda p: p["age"])["name"]]], ["x"], payload=P, note="ORDER BY and LIMIT belong to their part")
    add("union-06", "spike", "MATCH ()-[r:KNOWS]->() RETURN count(r) AS c UNION ALL MATCH ()-[r:FOLLOWS]->() RETURN count(r) AS c", "supported", lambda g: [[len(g.of_kind("KNOWS"))], [len(g.of_kind("FOLLOWS"))]], ["c"], payload=P)
    add("union-07", "spike", "MATCH (n:Person) RETURN n.nick AS x UNION RETURN null AS x", "supported", lambda g: [[None]], ["x"], payload=P, note="null is a duplicate of null")

    # Maps, list comprehension, indexing, slicing, `+` on lists, and grouping expressions beside an aggregate
    # (2026-11-25). A map in a row is written `{"map": {...}}`, as nodes and edges are tagged.
    def mp(**entries):
        return {"map": entries}

    def knows_by_source(g):
        known = collections.defaultdict(list)
        for e in g.of_kind("KNOWS"):
            known[g.nodes[e["source"]]["name"]].append(g.nodes[e["target"]]["name"])
        return known

    def dee_paths(g):
        first = [e for e in g.edges if e["source"] == "dee" and e["kind"] in ("FOLLOWS", "KNOWS")]
        return [[g.nodes[b["target"]]["name"], [a["kind"], b["kind"]]] for a in first for b in g.of_kind("FOLLOWS", "KNOWS") if b["source"] == a["target"] and b["id"] != a["id"]]

    TEN = [10, 20, 30]
    FOUR = [1, 2, 3, 4]
    add("expr-01", "spike", "RETURN {a: [1, 2, {b: 'c'}], d: null} AS m", "supported", lambda g: [[mp(a=[1, 2, mp(b="c")], d=None)]], ["m"], payload=P)
    add("expr-02", "spike", "MATCH (n:Person) RETURN {name: n.name, adult: n.age >= 18} AS m", "supported", per_person(lambda p: [mp(name=p["name"], adult=p["age"] >= 18)]), ["m"], payload=P)
    add("expr-03", "spike", "MATCH (n:Person) WITH {who: n.name, ages: [n.age]} AS m RETURN m.who, m['ages'][0], m.nope", "supported", per_person(lambda p: [p["name"], p["age"], None]), ["m.who", "m['ages'][0]", "m.nope"], payload=P)
    add("expr-04", "spike", "RETURN [10, 20, 30][0] AS a, [10, 20, 30][-1] AS b, [10, 20, 30][3] AS c, [10, 20, 30][-4] AS d, [10, 20, 30][null] AS e", "supported", lambda g: [[TEN[0], TEN[-1], None, None, None]], ["a", "b", "c", "d", "e"], payload=P, note="outside the list is null")
    add("expr-05", "spike", "RETURN [1, 2, 3, 4][1..3] AS a, [1, 2, 3, 4][..-1] AS b, [1, 2, 3, 4][2..] AS c, [1, 2, 3, 4][3..1] AS d, [1, 2, 3, 4][-9..9] AS e, [1, 2][null..] AS f", "supported", lambda g: [[FOUR[1:3], FOUR[:-1], FOUR[2:], FOUR[3:1], FOUR[-9:9], None]], ["a", "b", "c", "d", "e", "f"], payload=P)
    add("expr-06", "spike", "RETURN [x IN [1, 2, 3, 4] WHERE x % 2 = 0 | x * x] AS a, [x IN [1, 2] | x + 1] AS b, [x IN [1, 2, 3] WHERE x > 1] AS c, [x IN [] | x] AS d, [x IN null | x] AS e", "supported", lambda g: [[[x * x for x in FOUR if x % 2 == 0], [2, 3], [2, 3], [], None]], ["a", "b", "c", "d", "e"], payload=P)
    add("expr-07", "spike", "MATCH (n:Person) WITH collect(n) AS people RETURN [p IN people WHERE p.age > 28 | p.name] AS older", "supported", lambda g: [[older(g, 28)]], ["older"], payload=P)
    add("expr-08", "spike", "MATCH (a:Person {name: 'Dee'})-[path:FOLLOWS|KNOWS*2]->(b) RETURN b.name, [r IN path | type(r)] AS types", "supported", dee_paths, ["b.name", "types"], payload=P, note="the edges of a path as a list")
    add("expr-09", "spike", "WITH [1, 2] AS l RETURN [x IN l | [y IN l WHERE y >= x | y * 10]] AS n", "supported", lambda g: [[[[y * 10 for y in [1, 2] if y >= x] for x in [1, 2]]]], ["n"], payload=P, note="a comprehension inside a comprehension reads the outer variable")
    add("expr-10", "spike", "RETURN [1] + [2, 3] AS a, [1] + 2 AS b, 0 + [1] AS c, [1] + null AS d", "supported", lambda g: [[[1, 2, 3], [1, 2], [0, 1], None]], ["a", "b", "c", "d"], payload=P)
    add("expr-11", "spike", "RETURN {a: 1} = {a: 1} AS a, {a: 1} = {a: 2} AS b, {a: null} = {a: null} AS c, {a: 1} = {b: 1} AS d", "supported", lambda g: [[True, False, None, False]], ["a", "b", "c", "d"], payload=P)
    add("expr-12", "spike", "MATCH (n:Person) RETURN DISTINCT {adult: n.age >= 18} AS m", "supported", lambda g: distinct([[mp(adult=p["age"] >= 18)] for p in people(g)]), ["m"], payload=P)
    add("expr-13", "spike", "MATCH (n:Person) RETURN n['na' + 'me'] AS name, n['nope'] AS none", "supported", per_person(lambda p: [p["name"], None]), ["name", "none"], payload=P)
    add("expr-14", "spike", "MATCH (a:Person)-[:KNOWS]->(b) RETURN a.name AS n, [a.name, count(*)] AS l", "supported", lambda g: [[k, [k, len(v)]] for k, v in knows_by_source(g).items()], ["n", "l"], payload=P, note="a grouping expression beside an aggregate keeps its value")
    add("expr-15", "spike", "MATCH (a:Person)-[:KNOWS]->(b) RETURN a.name AS n, a.name + ':' + toString(count(*)) AS s", "supported", lambda g: [[k, f"{k}:{len(v)}"] for k, v in knows_by_source(g).items()], ["n", "s"], payload=P)
    add("expr-16", "spike", "MATCH (a:Person)-[:KNOWS]->(b) RETURN a.name AS n, [x IN collect(b.name) WHERE x <> a.name | x + '<' + a.name] AS l", "supported", lambda g: [[k, [f"{x}<{k}" for x in v if x != k]] for k, v in knows_by_source(g).items()], ["n", "l"], payload=P, note="a comprehension over an aggregate that uses the grouping expression")
    add("expr-17", "spike", "RETURN [1, 2, 3][..] AS a, [][..] AS b", "supported", lambda g: [[[1, 2, 3], []]], ["a", "b"], payload=P, note="a slice without bounds is the whole list (decypher #213, fixed in 0.5.0)")
    add("expr-18", "spike", "MATCH (a:Person) WITH collect(a.name) AS l RETURN size(l[..]) = size(l) AS same", "supported", lambda g: [[True]], ["same"], payload=P, note="a slice without bounds of a variable")

    # A comprehension variable may be named like a variable or alias outside it: inside, the name means the variable;
    # outside, it keeps its value (decypher 0.4.1 stopped replacing the text by a projected column, upstream #156).
    def by_name_count(g):
        return sorted(([p["name"], 1] for p in people(g)), key=lambda r: r[0], reverse=True)

    add("shadow-01", "spike", "WITH [1, 2] AS x RETURN [x IN x | x + 1] AS a, x", "supported", lambda g: [[[2, 3], [1, 2]]], ["a", "x"], payload=P, note="the collection is the outer x, the variable is a new x")
    add("shadow-02", "spike", "UNWIND [1, 2] AS x WITH x, count(*) AS c WHERE [x IN [7] | x][0] = 7 RETURN x, c", "supported", lambda g: [[1, 1], [2, 1]], ["x", "c"], payload=P, note="after a projection that has x as a column")
    add("shadow-03", "spike", "UNWIND [1, 2] AS x RETURN DISTINCT x ORDER BY [x IN [0] | x][0], x DESC", "supported", lambda g: [[2], [1]], ["x"], ordered=True, payload=P, note="in the ORDER BY of a DISTINCT projection")
    add("shadow-04", "spike", "MATCH (a:Person) RETURN a.name AS n, count(*) AS c ORDER BY [a IN [{name: 'z'}] | a.name], n DESC", "supported", by_name_count, ["n", "c"], ordered=True, payload=P, note="in the ORDER BY of an aggregation; a is also a MATCH variable")
    add("shadow-05", "spike", "WITH 7 AS x RETURN [x IN [1, 2] | x] AS l, x", "supported", lambda g: [[[1, 2], 7]], ["l", "x"], payload=P, note="the outer x keeps its value beside the comprehension")
    add("shadow-06", "spike", "WITH [1, 2] AS x RETURN [x IN x | [x IN [x, x * 10] | x + 1]] AS l", "supported", lambda g: [[[[2, 11], [3, 21]]]], ["l"], payload=P, note="nested: each inner x reads the x one level out")
    add("shadow-07", "spike", "MATCH (n:Person) RETURN n.name AS m, [n IN [1, 2] | n * 2] AS l", "supported", per_person(lambda p: [p["name"], [2, 4]]), ["m", "l"], payload=P, note="the name of a MATCH variable")
    add("shadow-08", "spike", "WITH 3 AS x, [1, 2] AS l RETURN [y IN l | [x IN [y] | x + y]] AS a, x, [x IN l WHERE x > 1] AS b", "supported", lambda g: [[[[2], [4]], 3, [2]]], ["a", "x", "b"], payload=P, note="side by side: one comprehension reads the outer x, another declares its own")

    # The same through a quantifier and reduce: the function table does not have them yet (later).
    add("shadow-09", "spike", "WITH 5 AS x RETURN any(x IN [1, 2] WHERE x > 1) AS a, all(x IN [1, 2] WHERE x > 0) AS b, none(x IN [1, 2] WHERE x > 5) AS c, single(x IN [1, 2] WHERE x > 1) AS d, x", "supported", lambda g: [[True, True, True, True, 5]], ["a", "b", "c", "d", "x"], payload=P, note="a quantifier variable named like a projected alias (supported since #518; the outer x keeps its value)")
    add("shadow-10", "spike", "WITH [1, 2, 3] AS x, 10 AS s RETURN reduce(s = 0, x IN x | s + x) AS r, s, x", "later", lambda g: [[6, 10, [1, 2, 3]]], ["r", "s", "x"], payload=P, error="unsupported", note="reduce: the accumulator and the variable are named like projected aliases")

    # The WHERE of a WITH applies after its ORDER BY, SKIP and LIMIT (#184).
    def first_names(g, key, n, skip=0, reverse=False):
        return [p["name"] for p in sorted(people(g), key=key, reverse=reverse)][skip : skip + n]

    def by_name(p):
        return p["name"]

    def top_known(g, n):
        counted = sorted(((k, len(v)) for k, v in knows_by_source(g).items()), key=lambda kv: (-kv[1], kv[0]))
        return counted[:n]

    add("where-01", "spike", "MATCH (a:Person) WITH a.name AS l ORDER BY l LIMIT 1 WHERE l <> 'Ann' RETURN l", "supported", lambda g: [[x] for x in first_names(g, by_name, 1) if x != "Ann"], ["l"], payload=P, note="the filter comes after the cut: nothing is left")
    add("where-02", "spike", "MATCH (a:Person) WITH a.name AS l ORDER BY l SKIP 1 LIMIT 2 WHERE l <> 'Bob' RETURN l", "supported", lambda g: [[x] for x in first_names(g, by_name, 2, skip=1) if x != "Bob"], ["l"], payload=P)
    add("where-03", "spike", "MATCH (a:Person) WITH a ORDER BY a.age DESC LIMIT 2 WHERE a.name <> 'Ann' RETURN a.name", "supported", lambda g: [[x] for x in first_names(g, lambda p: p["age"], 2, reverse=True) if x != "Ann"], ["a.name"], payload=P)
    add("where-04", "spike", "MATCH (a:Person)-[:KNOWS]->(b) WITH a.name AS n, count(*) AS c ORDER BY c DESC, n LIMIT 2 WHERE n <> 'Ann' RETURN n, c", "supported", lambda g: [[k, c] for k, c in top_known(g, 2) if k != "Ann"], ["n", "c"], payload=P, note="the same after an aggregation")
    add("where-05", "spike", "MATCH (a:Person) WITH DISTINCT a.name AS l ORDER BY l LIMIT 2 WHERE l <> 'Ann' RETURN l", "supported", lambda g: [[x] for x in first_names(g, by_name, 2) if x != "Ann"], ["l"], payload=P)

    # A variable written again in the same pattern keeps its label and properties, wherever the pattern goes on (#185).
    def pairs(g, first, second, joined):
        """Rows of two relationships of one MATCH: two different edges of the graph for which `joined` holds."""
        return [(a, b) for a in first for b in second if a["id"] != b["id"] and joined(a, b)]

    def named(g, node):
        return g.nodes[node]["name"]

    def through_cid(g):
        found = pairs(g, g.edges, g.edges, lambda a, b: a["target"] == b["source"] and named(g, b["source"]) == "Cid")
        return [[named(g, a["source"]), named(g, b["target"])] for a, b in found]

    def into_bob(g):
        found = pairs(g, g.edges, g.edges, lambda a, b: b["target"] == a["source"] and named(g, a["source"]) == "Bob")
        return [[named(g, a["target"]), named(g, b["source"])] for a, b in found]

    def optional_through_bob(g):
        rows = []
        for f in g.of_kind("FOLLOWS"):
            found = [
                (x, y)
                for x in g.of_kind("KNOWS")
                for y in g.of_kind("KNOWS")
                if x["source"] == f["target"] and y["source"] == x["target"] and named(g, x["target"]) == "Bob" and x["id"] != y["id"]
            ]
            rows += [[named(g, x["target"]), named(g, y["target"])] for x, y in found] or [[None, None]]
        return rows

    add("repeat-01", "spike", "MATCH (a)-->(b), (b:Nothing)-->(c) RETURN count(*)", "supported", lambda g: count(0), ["count(*)"], payload=P, note="no node has that label")
    add("repeat-02", "spike", "MATCH (a)-->(b), (b {name: 'Cid'})-->(c) RETURN a.name, c.name", "supported", through_cid, ["a.name", "c.name"], payload=P, note="the repeated node starts the second relationship")
    add("repeat-03", "spike", "MATCH (a)-->(b), (c)-->(a {name: 'Bob'}) RETURN b.name, c.name", "supported", into_bob, ["b.name", "c.name"], payload=P, note="the repeated node ends the second relationship")
    add("repeat-04", "spike", "MATCH (f)-[:FOLLOWS]->(a) OPTIONAL MATCH (a)-[:KNOWS]->(c), (c {name: 'Bob'})-[:KNOWS]->(d) RETURN c.name, d.name", "supported", optional_through_bob, ["c.name", "d.name"], payload=P)
    add("repeat-05", "spike", "MATCH (a)-[:FOLLOWS]->(b), (b {name: 'Nobody'})-[:KNOWS*1..2]->(c) RETURN count(*)", "supported", lambda g: count(0), ["count(*)"], payload=P, note="the same before a path of variable length")

    # Pattern predicates and EXISTS (#313). A pattern predicate / EXISTS is existential (a parallel edge does not repeat the
    # row), correlated with the variables of the outer row, never null (a null variable matches nothing), and its pattern
    # uses no relationship twice; it is not tied to the edges the outer MATCH bound unless it names them.
    def out_of(g, node, kinds=None):
        return [e for e in g.edges if e["source"] == node and (kinds is None or e["kind"] in kinds)]

    def into(g, node, kinds=None):
        return [e for e in g.edges if e["target"] == node and (kinds is None or e["kind"] in kinds)]

    def who(g, pred):
        return [[p["name"]] for p in people(g) if pred(g, p["id"])]

    def closed_trails(g, node, length):
        """Walks of `length` distinct KNOWS edges that start and end at `node`."""
        found = []

        def go(at, used):
            if len(used) == length:
                if at == node:
                    found.append(list(used))
                return
            for e in out_of(g, at, ["KNOWS"]):
                if e["id"] not in used:
                    go(e["target"], used + [e["id"]])

        go(node, [])
        return found

    def within_two_knows(g, node, ok):
        seen = set()
        frontier = [(node, [])]
        for _ in range(2):
            nxt = []
            for at, used in frontier:
                for e in out_of(g, at, ["KNOWS"]):
                    if e["id"] not in used:
                        seen.add(e["target"])
                        nxt.append((e["target"], used + [e["id"]]))
            frontier = nxt
        return any(ok(g.nodes[t]) for t in seen)

    def knows_cid_after_optional(g):
        rows = []
        for p in people(g):
            ms = [g.nodes[e["target"]] for e in out_of(g, p["id"], ["KNOWS"])]
            ms = [m for m in ms if any(e["target"] == "cid" for e in out_of(g, m["id"], ["KNOWS"]))]
            rows += [[p["name"], m["name"]] for m in ms] or [[p["name"], None]]
        return rows

    def nested(g, n):
        return any(any(e2["target"] == "ann" for e2 in out_of(g, e["target"], ["KNOWS"])) for e in out_of(g, n, ["KNOWS"]))

    add("exists-01", "spike", "MATCH (n:Person) WHERE (n)-[:KNOWS]->() RETURN n.name", "supported", lambda g: who(g, lambda g, n: out_of(g, n, ["KNOWS"])), ["n.name"], payload=P, note="a pattern predicate; Ann has two parallel KNOWS edges and still one row")
    add("exists-02", "spike", "MATCH (n:Person) WHERE (n)<-[:KNOWS]-() RETURN n.name", "supported", lambda g: who(g, lambda g, n: into(g, n, ["KNOWS"])), ["n.name"], payload=P, note="the other direction")
    add("exists-03", "spike", "MATCH (n:Person) WHERE NOT (n)<-[:FOLLOWS]-() RETURN n.name", "supported", lambda g: who(g, lambda g, n: not into(g, n, ["FOLLOWS"])), ["n.name"], payload=P, note="NOT: nodes without an incoming edge of a type")
    add("exists-04", "spike", "MATCH (n:Person) WHERE (n)-[:KNOWS]-() AND NOT (n)-[:FOLLOWS]-() RETURN n.name", "supported", lambda g: who(g, lambda g, n: (out_of(g, n, ["KNOWS"]) or into(g, n, ["KNOWS"])) and not (out_of(g, n, ["FOLLOWS"]) or into(g, n, ["FOLLOWS"]))), ["n.name"], payload=P, note="undirected; two predicates")
    add("exists-05", "spike", "MATCH (n:Person) WHERE NOT (n)-[:KNOWS]->() RETURN n.name", "supported", lambda g: who(g, lambda g, n: not out_of(g, n, ["KNOWS"])), ["n.name"], payload=P)
    add("exists-06", "spike", "MATCH (n:Person) WHERE exists((n)-[:KNOWS]->()) RETURN n.name", "supported", lambda g: who(g, lambda g, n: out_of(g, n, ["KNOWS"])), ["n.name"], payload=P, note="the function form")
    add("exists-07", "spike", "MATCH (a:Person), (b:Person) WHERE (a)-[:KNOWS]->(b) RETURN a.name, b.name", "supported", lambda g: [[g.nodes[a]["name"], g.nodes[b]["name"]] for a in sorted(g.nodes) for b in sorted(g.nodes) if any(e["target"] == b for e in out_of(g, a, ["KNOWS"]))], ["a.name", "b.name"], payload=P, note="both ends correlated with the outer row: one row per pair, not per edge (Ann-Bob has two edges)")
    add("exists-08", "spike", "MATCH (n:Person) WHERE (n)-[:KNOWS]->(n) RETURN n.name", "supported", lambda g: who(g, lambda g, n: any(e["target"] == n for e in out_of(g, n, ["KNOWS"]))), ["n.name"], payload=P, note="a self-loop")
    add("exists-09", "spike", "MATCH (a)-[r:KNOWS]->(b) WHERE (a)-[:KNOWS]->(b) RETURN count(*)", "supported", lambda g: count(len(g.of_kind("KNOWS"))), ["count(*)"], payload=P, note="the predicate is not tied to the edge the MATCH bound: every edge finds itself")
    add("exists-10", "spike", "MATCH (a)-[r:KNOWS]->(b) WHERE EXISTS { MATCH (a)-[r2:KNOWS]->(b) WHERE id(r2) <> id(r) } RETURN id(r)", "supported", lambda g: [[e["id"]] for e in g.of_kind("KNOWS") if any(f["id"] != e["id"] and f["source"] == e["source"] and f["target"] == e["target"] for f in g.of_kind("KNOWS"))], ["id(r)"], payload=P, note="a parallel edge, found through a correlated EXISTS with its own WHERE")
    add("exists-11", "spike", "MATCH (n:Person) WHERE (n)-[:KNOWS]->()-[:KNOWS]->(n) RETURN n.name", "supported", lambda g: who(g, lambda g, n: closed_trails(g, n, 2)), ["n.name"], payload=P, note="a cycle of two edges; a self-loop used twice does not count (Cid also has the cycle through Ann)")
    add("exists-12", "spike", "MATCH (n:Person) WHERE (n)-[:KNOWS]->(n)-[:KNOWS]->(n) RETURN n.name", "supported", lambda g: [], ["n.name"], payload=P, note="relationship uniqueness inside the pattern: one self-loop cannot be both edges")
    add("exists-13", "spike", "MATCH (n:Person) WHERE (n)-[:KNOWS*2]->(n) RETURN n.name", "supported", lambda g: who(g, lambda g, n: closed_trails(g, n, 2)), ["n.name"], payload=P, note="a variable-length pattern predicate")
    add("exists-14", "spike", "MATCH (n:Person) WHERE EXISTS { MATCH (n)-[:KNOWS*1..2]->(m) WHERE m.age > 35 } RETURN n.name", "supported", lambda g: who(g, lambda g, n: within_two_knows(g, n, lambda m: m["age"] > 35)), ["n.name"], payload=P, note="reachability within two hops, with a filter on the end node")
    add("exists-15", "spike", "MATCH (n:Person) WHERE (n)-[:FOLLOWS]->() OR (n)<-[:FOLLOWS]-() RETURN n.name", "supported", lambda g: who(g, lambda g, n: out_of(g, n, ["FOLLOWS"]) or into(g, n, ["FOLLOWS"])), ["n.name"], payload=P, note="OR")
    add("exists-16", "spike", "MATCH (n:Person) WHERE NOT ((n)-[:FOLLOWS]->() OR (n)<-[:FOLLOWS]-()) RETURN n.name", "supported", lambda g: who(g, lambda g, n: not (out_of(g, n, ["FOLLOWS"]) or into(g, n, ["FOLLOWS"]))), ["n.name"], payload=P, note="NOT over OR")
    add("exists-17", "spike", "MATCH (n:Person) WHERE n.age > 20 AND (n)-[:KNOWS {since: 2020}]->() RETURN n.name", "supported", lambda g: who(g, lambda g, n: g.nodes[n]["age"] > 20 and any(e["props"].get("since") == 2020 for e in out_of(g, n, ["KNOWS"]))), ["n.name"], payload=P, note="a property of the relationship in the predicate")
    # #379: an equality on the id in the WHERE anchors the pattern (the answers are those of a scan; the seek only makes them cheap).
    def ends_from(starts, lo, hi):
        return lambda g: [[i] for i in sorted({p[-1]["target"] for p in knows_paths(g, lo, hi) if p[0]["source"] in starts})]

    add("seek-01", "spike", "MATCH (a)-[:KNOWS*1..3]->(b) WHERE id(a) = 'cid' RETURN DISTINCT id(b)", "supported", ends_from({"cid"}, 1, 3), ["id(b)"], payload=P, note="id(a) in the WHERE anchors the variable-length pattern")
    add("seek-02", "spike", "MATCH (a)-[:KNOWS*1..3]->(b) WHERE elementId(a) = 'bob' RETURN DISTINCT id(b)", "supported", ends_from({"bob"}, 1, 3), ["id(b)"], payload=P, note="elementId(a) anchors the same way")
    add("seek-03", "spike", "MATCH (a)-[:KNOWS*1..2]->(b) WHERE a.id = 'ann' AND b.id <> 'bob' RETURN DISTINCT b.id", "supported", lambda g: [[i] for i in sorted({p[-1]["target"] for p in knows_paths(g, 1, 2) if p[0]["source"] == "ann"} - {"bob"})], ["b.id"], payload=P, note="a.id as the leftmost conjunct")
    add("seek-04", "spike", "MATCH (a)-[:KNOWS*1..3]->(b) WHERE id(a) IN ['bob', 'dee', 'nobody'] RETURN DISTINCT id(b)", "supported", ends_from({"bob", "dee"}, 1, 3), ["id(b)"], payload=P, note="a list of ids: the nodes of any of them, in node order")
    add("seek-05", "spike", "MATCH (a) WHERE id(a) = 'cid' RETURN a.name", "supported", lambda g: [["Cid"]], ["a.name"], payload=P, note="the anchor of a single node")
    add("seek-06", "spike", "MATCH (a) WHERE id(a) = 'nobody' RETURN a.name", "supported", lambda g: [], ["a.name"], payload=P, note="no node has the id")

    # #405, #406: the answer of a variable-length pattern does not depend on the spelling or on the order of the plan; the
    # unordered ones are multisets, so the breadth-first order of the engine is not in the expectation.
    def all_ends(lo, hi):
        return lambda g: [[i] for i in sorted({p[-1]["target"] for p in knows_paths(g, lo, hi)})]

    add("reach-01", "spike", "MATCH (a)-[:KNOWS*1..3]->(b) RETURN DISTINCT id(b)", "supported", all_ends(1, 3), ["id(b)"], payload=P, note="#405: no ORDER BY, no anchor: each end node once")
    add("reach-02", "spike", "MATCH (a)-[:KNOWS*1..3]->(b) RETURN DISTINCT id(b) ORDER BY id(b)", "supported", all_ends(1, 3), ["id(b)"], ordered=True, payload=P, note="#405: the same with a total order")
    add("reach-03", "spike", "MATCH (a)-[:KNOWS*2..3]->(b) RETURN DISTINCT id(b)", "supported", all_ends(2, 3), ["id(b)"], payload=P, note="#405, #313: a minimum of two goes breadth first where the layered check proves it, else the walk")
    add("reach-04", "spike", "MATCH (a)-[:KNOWS*1..3]->(b) WITH DISTINCT id(b) AS i RETURN count(i)", "supported", lambda g: count(len(all_ends(1, 3)(g))), ["count(i)"], payload=P, note="#405: counted after the distinct projection")
    add("reach-05", "spike", "MATCH (a)-[:KNOWS*1..3]->(b) RETURN DISTINCT b.name", "supported", lambda g: [[n] for n in sorted({g.nodes[p[-1]["target"]]["name"] for p in knows_paths(g, 1, 3)})], ["b.name"], payload=P, note="#405: a property other than the id keeps the walk")
    add("reach-06", "spike", "MATCH (a)-[:KNOWS*1..3]->(b) RETURN id(b) ORDER BY id(b)", "supported", lambda g: [[p[-1]["target"]] for p in sorted(knows_paths(g, 1, 3), key=lambda p: p[-1]["target"])], ["id(b)"], ordered=True, payload=P, note="#406: a sort after the expansion, every path counts")
    add("reach-07", "spike", "MATCH (a)-[:KNOWS*1..3]->(b) RETURN DISTINCT id(b) AS i LIMIT 100", "supported", all_ends(1, 3), ["i"], payload=P, note="#405: a limit that cuts nothing")

    # #313 (batch 2): `min >= 2` on the breadth-first plan. Edge-unique trails of lo..hi edges, from every start node
    # (`direction` out, in or both; no loops in the graphs used with both).
    def trail_ends(g, kinds, lo, hi, direction="out", starts=None):
        edges = g.of_kind(*kinds)
        def steps(at):
            for e in edges:
                if direction in ("out", "both") and e["source"] == at:
                    yield e, e["target"]
                if direction in ("in", "both") and e["target"] == at:
                    yield e, e["source"]
        found = []
        def walk(start, at, used):
            if len(used) >= lo:
                found.append((start, at, list(used)))
            if len(used) == hi:
                return
            for e, other in steps(at):
                if e["id"] not in used:
                    used.append(e["id"])
                    walk(start, other, used)
                    used.pop()
        for n in sorted(g.nodes):
            if starts is None or n in starts:
                walk(n, n, [])
        return found

    def ends_of(kinds, lo, hi, direction="out"):
        return lambda g: [[i] for i in sorted({e for _, e, _ in trail_ends(g, kinds, lo, hi, direction)})]

    def counts_of(kinds, lo, hi, direction="out"):
        def f(g):
            per = collections.defaultdict(set)
            for s_, e, _ in trail_ends(g, kinds, lo, hi, direction):
                per[s_].add(e)
            return [[s_, len(v)] for s_, v in sorted(per.items())]
        return f

    add("min2-01", "org-chart", "MATCH (a)-[:`reports to`*2..3]->(b) RETURN DISTINCT id(b) ORDER BY id(b)", "supported", ends_of(["reports to"], 2, 3), ["id(b)"], ordered=True, note="#313: min 2 over a tree (acyclic): the layered check proves the end nodes")
    add("min2-02", "org-chart", "MATCH (a)-[:`reports to`*2..]->(b) RETURN count(DISTINCT b)", "supported", lambda g: count(len({e for _, e, _ in trail_ends(g, ["reports to"], 2, 99)})), ["count(DISTINCT b)"], note="#313: unbounded, min 2")
    add("min2-03", "org-chart", "MATCH (a)<-[:`reports to`*2..4]-(b) RETURN a.id, count(DISTINCT b) ORDER BY a.id", "supported", lambda g: sorted(counts_of(["reports to"], 2, 4, "in")(g)), ["a.id", "count(DISTINCT b)"], ordered=True, note="#313: incoming, grouped by the start")
    add("min2-04", "org-chart", "MATCH (a)-[:`reports to`|`dotted line`*2..3]-(b) RETURN DISTINCT id(b) ORDER BY id(b)", "supported", ends_of(["reports to", "dotted line"], 2, 3, "both"), ["id(b)"], ordered=True, note="#313: undirected (a walk can take an edge back, so the check fails and the walk answers)")
    add("min2-05", "layerweave-code", "MATCH (a)-[:calls*2..3]->(b) RETURN a.id, count(DISTINCT b) ORDER BY a.id", "supported", lambda g: sorted(counts_of(["calls"], 2, 3)(g)), ["a.id", "count(DISTINCT b)"], ordered=True, note="#313: a graph with self-loops, a parallel edge and cycles: a start walked back to stays on the walk")
    add("min2-06", "spike", "MATCH (a)-[:KNOWS*3..4]->(b) RETURN DISTINCT id(b) ORDER BY id(b)", "supported", ends_of(["KNOWS"], 3, 4), ["id(b)"], ordered=True, payload=P, note="#313: min 3 on the cyclic spike graph")

    # #414: grouping and DISTINCT over properties of the end node on the breadth-first plan.
    def end_nodes(g, kinds, lo, hi, direction="out"):
        return {e for _, e, _ in trail_ends(g, kinds, lo, hi, direction)}

    add("prop-01", "spike", "MATCH (a)-[:KNOWS*1..3]->(b) RETURN b.name AS k, count(DISTINCT b) AS c ORDER BY k", "supported", lambda g: sorted([[k, n] for k, n in collections.Counter(g.nodes[e]["name"] for e in end_nodes(g, ["KNOWS"], 1, 3)).items()]), ["k", "c"], ordered=True, payload=P, note="#414: group by a property of the end node")
    add("prop-02", "spike", "MATCH (a)-[:KNOWS*1..3]->(b) RETURN DISTINCT b.age AS k ORDER BY k", "supported", lambda g: [[k] for k in sorted({g.nodes[e]["age"] for e in end_nodes(g, ["KNOWS"], 1, 3)})], ["k"], ordered=True, payload=P, note="#414: DISTINCT over a property, with a total order")
    add("prop-03", "spike", "MATCH (a)-[:KNOWS*1..3]->(b) RETURN DISTINCT b.age AS k", "supported", lambda g: [[k] for k in sorted({g.nodes[e]["age"] for e in end_nodes(g, ["KNOWS"], 1, 3)})], ["k"], payload=P, note="#414: DISTINCT over a property, no ORDER BY (rows compared as a set)")
    add("prop-04", "spike", "MATCH (a)-[:KNOWS*2..3]->(b) RETURN b.name AS k, count(DISTINCT a) AS c ORDER BY k", "supported", lambda g: sorted([[k, len(v)] for k, v in {k: {s_ for s_, e, _ in trail_ends(g, ["KNOWS"], 2, 3) if g.nodes[e]["name"] == k} for k in {g.nodes[e]["name"] for e in end_nodes(g, ["KNOWS"], 2, 3)}}.items()]), ["k", "c"], ordered=True, payload=P, note="#414: group by an end-node property, counting the starts; min 2")
    add("prop-05", "layerweave-code", "MATCH (a)-[:calls*1..2]->(b) RETURN b.label AS l, count(DISTINCT b) AS c ORDER BY c DESC, l LIMIT 5", "supported", lambda g: top_by(collections.Counter(g.nodes[e]["label"] for e in end_nodes(g, ["calls"], 1, 2)), 5), ["l", "c"], ordered=True, note="#414: two nodes called `run` form one group")
    add("prop-06", "layerweave-code", "MATCH (a)-[:calls*1..3]->(b) RETURN count(DISTINCT b.label) AS c", "supported", lambda g: count(len({g.nodes[e]["label"] for e in end_nodes(g, ["calls"], 1, 3)})), ["c"], note="#414: count(DISTINCT property) over the reach set")

    # #404: the edges of a reach set, `UNWIND r AS e RETURN DISTINCT id(e)`, without the path walk where the end node is free.
    def edge_ids_of(kinds, lo, hi, direction="out", starts=None, end=None):
        def f(g):
            ids = set()
            for _, e, used in trail_ends(g, kinds, lo, hi, direction, starts):
                if end is None or end(g, e):
                    ids.update(used)
            return ids
        return f

    add("edges-01", "spike", "MATCH (a)-[r:KNOWS*1..3]->(b) UNWIND r AS e RETURN DISTINCT id(e) AS i ORDER BY i", "supported", lambda g: [[i] for i in sorted(edge_ids_of(["KNOWS"], 1, 3)(g))], ["i"], ordered=True, payload=P, note="#404: the edges seen within three hops; parallel edges and a self-loop each once")
    add("edges-02", "spike", "MATCH (a)-[r:KNOWS*1..3]->(b) UNWIND r AS e RETURN DISTINCT id(e) AS i", "supported", lambda g: [[i] for i in sorted(edge_ids_of(["KNOWS"], 1, 3)(g))], ["i"], payload=P, note="#404: no ORDER BY (rows compared as a set)")
    add("edges-03", "spike", "MATCH (a)-[r:KNOWS*0..2]->(b) UNWIND r AS e RETURN count(DISTINCT e) AS c", "supported", lambda g: count(len(edge_ids_of(["KNOWS"], 0, 2)(g))), ["c"], payload=P, note="#404: min 0, counted")
    add("edges-04", "spike", "MATCH (a)-[r:KNOWS*1..3]->(b) WHERE id(a) = 'cid' UNWIND r AS e RETURN DISTINCT id(e) AS i ORDER BY i", "supported", lambda g: [[i] for i in sorted(edge_ids_of(["KNOWS"], 1, 3, starts={"cid"})(g))], ["i"], ordered=True, payload=P, note="#404: from one start node")
    add("edges-05", "spike", "MATCH (a)-[r:KNOWS*2..3]->(b) UNWIND r AS e RETURN DISTINCT id(e) AS i ORDER BY i", "supported", lambda g: [[i] for i in sorted(edge_ids_of(["KNOWS"], 2, 3)(g))], ["i"], ordered=True, payload=P, note="#404: min 2 stays on the path walk")
    add("edges-06", "spike", "MATCH (a)-[r:KNOWS*1..3]->(b) WHERE b.name = 'Bob' UNWIND r AS e RETURN DISTINCT id(e) AS i ORDER BY i", "supported", lambda g: [[i] for i in sorted(edge_ids_of(["KNOWS"], 1, 3, end=lambda g, e: g.nodes[e]["name"] == "Bob")(g))], ["i"], ordered=True, payload=P, note="#404: a condition on the end node: only the edges of paths that end at Bob (the walk)")
    add("edges-07", "org-chart", "MATCH (a)-[r:`reports to`*1..2]-(b) UNWIND r AS e RETURN count(DISTINCT e) AS c", "supported", lambda g: count(len(edge_ids_of(["reports to"], 1, 2, "both")(g))), ["c"], note="#404: undirected over a tree")
    add("edges-08", "layerweave-code", "MATCH (a)-[r:calls*1..3]->(b) UNWIND r AS e RETURN DISTINCT id(e) AS i ORDER BY i", "supported", lambda g: [[i] for i in sorted(edge_ids_of(["calls"], 1, 3)(g))], ["i"], ordered=True, note="#404: a graph with cycles, self-loops and a parallel edge")
    # #768: the plain spellings of the same edge ids: a comprehension of ids, and the list named before the UNWIND.
    ids3 = lambda g: [[i] for i in sorted(edge_ids_of(["KNOWS"], 1, 3)(g))]
    add("edges-09", "spike", "MATCH p = (a)-[:KNOWS*1..3]->(b) UNWIND [x IN relationships(p) | id(x)] AS i RETURN DISTINCT i ORDER BY i", "supported", ids3, ["i"], ordered=True, payload=P, note="#768: the ids of the path's relationships by a comprehension, the rows of `UNWIND r AS e RETURN DISTINCT id(e)`")
    add("edges-10", "spike", "MATCH (a)-[r:KNOWS*1..3]->(b) UNWIND [x IN r | id(x)] AS i RETURN DISTINCT i ORDER BY i", "supported", ids3, ["i"], ordered=True, payload=P, note="#768: the same over the list r")
    add("edges-11", "spike", "MATCH p = (a)-[:KNOWS*1..3]->(b) WITH relationships(p) AS rs UNWIND rs AS e RETURN DISTINCT id(e) AS i ORDER BY i", "supported", ids3, ["i"], ordered=True, payload=P, note="#768: the relationships of the path named first")
    add("edges-12", "spike", "MATCH (a)-[r:KNOWS*1..3]->(b) WITH r AS rs UNWIND rs AS e RETURN DISTINCT id(e) AS i ORDER BY i", "supported", ids3, ["i"], ordered=True, payload=P, note="#768: the list r named first")
    add("edges-13", "layerweave-code", "MATCH p = (a)-[:calls*1..3]->(b) UNWIND [x IN relationships(p) | id(x)] AS i RETURN DISTINCT i ORDER BY i", "supported", lambda g: [[i] for i in sorted(edge_ids_of(["calls"], 1, 3)(g))], ["i"], ordered=True, note="#768: a graph with cycles, self-loops and a parallel edge")
    # #768: `(a)-[*0..m]-(b)-[r]-(c) RETURN DISTINCT id(r)`, read as written: the edges after a trail of 0..m edges that do
    # not repeat an edge of the trail (not as the reach set they equal).
    def last_hop_ids(kinds, hi, direction="out", starts=None):
        def f(g):
            ids = set()
            for _, at, used in trail_ends(g, kinds, 0, hi, direction, starts):
                for e in g.of_kind(*kinds):
                    leaves = (direction in ("out", "both") and e["source"] == at) or (direction in ("in", "both") and e["target"] == at)
                    if leaves and e["id"] not in used:
                        ids.add(e["id"])
            return [[i] for i in sorted(ids)]
        return f

    add("edges-14", "spike", "MATCH (a)-[:KNOWS*0..2]-(b)-[r:KNOWS]-(c) RETURN DISTINCT id(r) AS i ORDER BY i", "supported", last_hop_ids(["KNOWS"], 2, "both"), ["i"], ordered=True, payload=P, note="#768: a prefix and one more relationship, undirected: the distinct ids of the last hop (cycles, a self-loop, parallel edges)")
    add("edges-15", "spike", "MATCH (a)-[:KNOWS*0..2]->(b)-[r:KNOWS]->(c) RETURN DISTINCT id(r) AS i ORDER BY i", "supported", last_hop_ids(["KNOWS"], 2), ["i"], ordered=True, payload=P, note="#768: the same, directed")
    add("edges-16", "spike", "MATCH (a)-[:KNOWS*0..0]-(b)-[r:KNOWS]-(c) RETURN DISTINCT id(r) AS i ORDER BY i", "supported", last_hop_ids(["KNOWS"], 0, "both"), ["i"], ordered=True, payload=P, note="#768: an empty prefix")
    add("edges-17", "layerweave-code", "MATCH (a)-[:calls*0..2]->(b)-[r:calls]->(c) RETURN DISTINCT id(r) AS i ORDER BY i", "supported", last_hop_ids(["calls"], 2), ["i"], ordered=True, note="#768: a graph with cycles, self-loops and a parallel edge")
    add("edges-18", "layerweave-code", "MATCH (a)-[:calls*0..2]-(b)-[r:calls]-(c) RETURN DISTINCT id(r) AS i ORDER BY i", "supported", last_hop_ids(["calls"], 2, "both"), ["i"], ordered=True, note="#768: the same, undirected")

    # #415: EXISTS with a variable-length step, answered for all start nodes by one search from the targets once the
    # per-start searches cost more than that (the spike graph is small enough that the switch happens within the query).
    def who_reaches(g, start_kind, kinds, lo, hi, direction, pred, negate=False):
        out = []
        for p in g.nodes.values():
            if p["kind"] != start_kind:
                continue
            hit = any(pred(g.nodes[e]) for _, e, _ in trail_ends(g, kinds, lo, hi, direction, {p["id"]}))
            if hit != negate:
                out.append(p)
        return out

    add("reachx-01", "spike", "MATCH (n:Person) WHERE EXISTS { (n)-[:KNOWS*1..3]->(:Person {name: 'Bob'}) } RETURN n.name", "supported", lambda g: [[p["name"]] for p in who_reaches(g, "Person", ["KNOWS"], 1, 3, "out", lambda m: m["name"] == "Bob")], ["n.name"], payload=P, note="#415: Ann and Cid reach Bob; Bob only through the cycle (a target decides by its own search)")
    add("reachx-02", "spike", "MATCH (n:Person) WHERE EXISTS { (n)<-[:KNOWS*1..2]-(:Person {name: 'Ann'}) } RETURN n.name", "supported", lambda g: [[p["name"]] for p in who_reaches(g, "Person", ["KNOWS"], 1, 2, "in", lambda m: m["name"] == "Ann")], ["n.name"], payload=P, note="#415: the other direction")
    add("reachx-03", "spike", "MATCH (n:Person) WHERE NOT EXISTS { (n)-[:KNOWS*1..3]->(:Person {name: 'Dee'}) } RETURN n.name", "supported", lambda g: [[p["name"]] for p in who_reaches(g, "Person", ["KNOWS"], 1, 3, "out", lambda m: m["name"] == "Dee", negate=True)], ["n.name"], payload=P, note="#415: NOT EXISTS; nobody reaches Dee over KNOWS")
    add("reachx-04", "spike", "MATCH (n:Person) WHERE EXISTS { (n)-[:KNOWS*0..2]-(:Person {name: 'Cid'}) } RETURN n.name", "supported", lambda g: [[p["name"]] for p in who_reaches(g, "Person", ["KNOWS"], 0, 2, "both", lambda m: m["name"] == "Cid")], ["n.name"], payload=P, note="#415: undirected, min 0 (a start that is a target is a path of no edges)")
    add("reachx-05", "layerweave-code", "MATCH (n:function) WHERE EXISTS { (n)-[:calls*1..3]->(:function {label: 'run'}) } RETURN count(n)", "supported", lambda g: count(len(who_reaches(g, "function", ["calls"], 1, 3, "out", lambda m: m["label"] == "run"))), ["count(n)"], note="#415: a graph of 148 nodes, two nodes called `run`")
    add("reachx-06", "spike", "MATCH (n:Person) WHERE EXISTS { (n)-[:KNOWS*2..3]->(:Person {name: 'Bob'}) } RETURN n.name", "supported", lambda g: [[p["name"]] for p in who_reaches(g, "Person", ["KNOWS"], 2, 3, "out", lambda m: m["name"] == "Bob")], ["n.name"], payload=P, note="#415: min 2 keeps the search per start node")

    add("exists-18", "spike", "MATCH (n:Person) WHERE EXISTS { (n)-[:KNOWS]->(:Person {name: 'Bob'}) } RETURN n.name", "supported", lambda g: who(g, lambda g, n: any(g.nodes[e["target"]]["name"] == "Bob" for e in out_of(g, n, ["KNOWS"]))), ["n.name"], payload=P, note="the pattern form of EXISTS, with a property of the far node")
    add("exists-19", "spike", "MATCH (n:Person) WHERE EXISTS { MATCH (n)-[:KNOWS]->(m) WHERE EXISTS { MATCH (m)-[:KNOWS]->(k) WHERE k.name = 'Ann' } } RETURN n.name", "supported", lambda g: who(g, nested), ["n.name"], payload=P, note="EXISTS inside the WHERE of an EXISTS")
    add("exists-20", "spike", "MATCH (n:Person) OPTIONAL MATCH (n)-[:FOLLOWS]->(m) WITH n, m WHERE (m)-[:KNOWS]->() RETURN n.name", "supported", lambda g: [["Dee"]], ["n.name"], payload=P, note="a null variable matches nothing: the rows without m are dropped, Dee's m is Ann")
    add("exists-21", "spike", "MATCH (n:Person) OPTIONAL MATCH (n)-[:FOLLOWS]->(m) WITH n, m WHERE NOT (m)-[:KNOWS]->() RETURN n.name", "supported", lambda g: [["Ann"], ["Bob"], ["Cid"]], ["n.name"], payload=P, note="and so NOT of it is true for the rows without m (decided here: EXISTS is false, not null, for a null variable)")
    add("exists-22", "spike", "MATCH (n:Person) RETURN n.name, EXISTS { (n)-[:FOLLOWS]->() } AS f", "supported", lambda g: [[p["name"], bool(out_of(g, p["id"], ["FOLLOWS"]))] for p in people(g)], ["n.name", "f"], payload=P, note="EXISTS as a value: true or false, never null")
    add("exists-23", "spike", "MATCH (n:Person) OPTIONAL MATCH (n)-[:KNOWS]->(m) WHERE EXISTS { (m)-[:KNOWS]->(:Person {name: 'Cid'}) } RETURN n.name, m.name", "supported", knows_cid_after_optional, ["n.name", "m.name"], payload=P, note="in the WHERE of an OPTIONAL MATCH: it belongs to the optional pattern; Dee keeps one row with null")
    add("exists-24", "spike", "MATCH (a)-[r:KNOWS]->(b) WHERE EXISTS { (a)-[r]->(b)-[:KNOWS]->(b) } RETURN id(r)", "supported", lambda g: [[e["id"]] for e in g.of_kind("KNOWS") if any(f["source"] == e["target"] == f["target"] and f["id"] != e["id"] for f in g.of_kind("KNOWS"))], ["id(r)"], payload=P, note="r is named in the subquery: the same edge, and the self-loop after it must be another edge")
    add("exists-25", "spike", "MATCH (n:Person) WHERE (n)-[:FOLLOWS]-() RETURN n.name", "supported", lambda g: who(g, lambda g, n: out_of(g, n, ["FOLLOWS"]) or into(g, n, ["FOLLOWS"])), ["n.name"], payload=P, note="undirected")
    add("exists-26", "layerweave-code", "MATCH (n:function) WHERE NOT (n)<-[:calls]-() RETURN count(n)", "supported", lambda g: count(sum(1 for p in g.nodes_of("function") if not any(e["target"] == p["id"] for e in g.of_kind("calls")))), ["count(n)"], note="functions nobody calls")
    add("exists-27", "network-vlan", "MATCH (f:firewall) WHERE (f)-[:deny]->(:switch) AND NOT (f)-[:allow]->(:switch) RETURN count(f)", "supported", lambda g: count(sum(1 for p in g.nodes_of("firewall") if any(e["source"] == p["id"] and g.nodes[e["target"]]["kind"] == "switch" for e in g.of_kind("deny")) and not any(e["source"] == p["id"] and g.nodes[e["target"]]["kind"] == "switch" for e in g.of_kind("allow")))), ["count(f)"], note="a label on the far node")
    add("exists-28", "spike", "MATCH (n:Person) WHERE (n)-[:KNOWS]->(m) RETURN n.name", "invalid", error="syntax", note="a pattern predicate cannot introduce a variable")
    add("exists-29", "spike", "MATCH (n:Person) WHERE exists(n.nick) RETURN n.name", "rejected", error="unsupported", note="exists(property) is the old property test: write IS NOT NULL")
    add("exists-30", "spike", "MATCH (n:Person) WHERE EXISTS { MATCH (n)-[:KNOWS]->(m) RETURN count(m) AS c } RETURN n.name", "rejected", error="unsupported", note="an aggregation inside EXISTS is refused (it would always give a row)")
    add("exists-31", "spike", "MATCH (n:Person) WHERE EXISTS { MATCH (n)-[:KNOWS]->(m) RETURN m ORDER BY m.age LIMIT 1 } RETURN n.name", "rejected", error="unsupported", note="ORDER BY and LIMIT inside EXISTS are refused")
    add("exists-32", "spike", "MATCH (n:Person) WHERE COUNT { (n)-[:KNOWS]->() } > 1 RETURN n.name", "later", lambda g: who(g, lambda g, n: len(out_of(g, n, ["KNOWS"])) > 1), ["n.name"], payload=P, error="unsupported", note="COUNT subqueries stay in Later")
    # A node pattern on a variable that is null matches nothing (a pattern needs a node): the row is dropped, whether the
    # pattern stands alone, beside another one or under a `WHERE`.
    def dotted_rows(g):
        return len(g.of_kind("dotted line"))

    NULLB = "MATCH (a:person) OPTIONAL MATCH (a)-[:`dotted line`]->(b) WITH a, b "
    add("null-01", "org-chart", NULLB + "MATCH (b) RETURN count(*)", "supported", lambda g: count(dotted_rows(g)), ["count(*)"], note="b is null for the persons without a dotted line: those rows are dropped")
    add("null-02", "org-chart", NULLB + "MATCH (b), (c:person) RETURN count(*)", "supported", lambda g: count(dotted_rows(g) * len(g.nodes_of("person"))), ["count(*)"])
    add("null-03", "org-chart", NULLB + "MATCH (b) WHERE true RETURN count(*)", "supported", lambda g: count(dotted_rows(g)), ["count(*)"])
    add("null-04", "org-chart", NULLB + "MATCH (b) OPTIONAL MATCH (b)-[:`reports to`]->(m) RETURN count(*)", "supported", lambda g: count(sum(max(1, sum(1 for f in g.of_kind("reports to") if f["source"] == e["target"])) for e in g.of_kind("dotted line"))), ["count(*)"], note="the rows without b are gone before the optional match")
    add("null-05", "org-chart", "MATCH (a:person)-[:`reports to`]->(b) MATCH (b) RETURN count(*)", "supported", lambda g: count(sum(1 for e in g.of_kind("reports to") if g.nodes[e["source"]]["kind"] == "person")), ["count(*)"], note="a variable bound by a pattern is never null: the bare pattern keeps every row")

    # EXISTS over a variable that may be null, and over variables out of scope (#313).
    EXB = "MATCH (a:person) OPTIONAL MATCH (a)-[:`dotted line`]->(b) WITH a, b WHERE EXISTS { %s } RETURN count(*)"
    for n, body, note in [
        ("33", "MATCH (b)", "a bare node pattern on a null variable matches nothing: false, the row goes"),
        ("34", "MATCH (b) WHERE true", "the same under a WHERE"),
        ("35", "MATCH (b), (c:person)", "and beside another pattern"),
        ("36", "UNWIND [1] AS u MATCH (b)", "after an UNWIND"),
        ("37", "MATCH (b) OPTIONAL MATCH (b)-[:`reports to`]->(m)", "before an OPTIONAL MATCH"),
    ]:
        add(f"exists-{n}", "org-chart", EXB % body, "supported", lambda g: count(dotted_rows(g)), ["count(*)"], note=note)

    def with_out_edge(g):
        return count(len({e["source"] for e in g.edges}))

    add("exists-38", "org-chart", "MATCH (a) WITH a AS n WHERE EXISTS { MATCH (n)-->(a) } RETURN count(*)", "supported", with_out_edge, ["count(*)"], note="`a` was projected away: inside the subquery it is a new variable, not the stale outer one")
    add("exists-39", "org-chart", "MATCH (a) WITH a AS n WHERE EXISTS { MATCH (n)-->() } RETURN count(*)", "supported", with_out_edge, ["count(*)"], note="the projected name is in scope")
    add("exists-40", "org-chart", "MATCH (a) WITH a.id AS i, count(*) AS k WHERE EXISTS { MATCH (a)-->() } RETURN count(*)", "supported", lambda g: count(len(g.nodes)), ["count(*)"], note="after an aggregation `a` is a new variable in the subquery: any edge will do, so every group stays")

    # Cypher 25 and GQL syntax that decypher 0.5.0 reads and the lowering runs as its openCypher equivalent (2026-12-01).
    # `FOR`, `FILTER`, `LET`, `NEXT`, `GROUP BY`, braced queries, the extended `CASE` and the `IS` label forms. The expected
    # rows come from the operators above, which are written from the GQL and Cypher 25 descriptions.
    def table(g):
        return [{"n": p} for p in people(g)]

    def out(rows, *columns):
        return [[r[c] for c in columns] for r in rows]

    def edge_rows(g, kind):
        return [{"a": g.nodes[e["source"]], "b": g.nodes[e["target"]], "r": e["props"]} for e in g.of_kind(kind)]

    # FOR x IN list (UNWIND)
    add("c25-for-01", "spike", "FOR x IN [1, 2, 3] RETURN x", "supported", lambda g: out(op_for([{}], "x", lambda r: [1, 2, 3]), "x"), ["x"], payload=P)
    add("c25-for-02", "spike", "FOR x IN [] RETURN x", "supported", lambda g: out(op_for([{}], "x", lambda r: []), "x"), ["x"], payload=P, note="an empty list leaves no row")
    add("c25-for-03", "spike", "FOR x IN null RETURN x", "supported", lambda g: out(op_for([{}], "x", lambda r: None), "x"), ["x"], payload=P, note="a null list leaves no row")
    add("c25-for-04", "spike", "MATCH (n:Person) FOR x IN [1, 2] RETURN n.name, x", "supported", lambda g: [[r["n"]["name"], r["x"]] for r in op_for(table(g), "x", lambda r: [1, 2])], ["n.name", "x"], payload=P, note="a row per incoming row and element")
    add("c25-for-05", "spike", "MATCH (n:Nothing) FOR x IN [1, 2] RETURN n.name, x", "supported", lambda g: [[r["n"]["name"], r["x"]] for r in op_for([], "x", lambda r: [1, 2])], ["n.name", "x"], payload=P, note="no incoming row, no outgoing row")
    add("c25-for-06", "spike", "FOR x IN [1, 2] FOR y IN [10, 20] RETURN x, y", "supported", lambda g: out(op_for(op_for([{}], "x", lambda r: [1, 2]), "y", lambda r: [10, 20]), "x", "y"), ["x", "y"], payload=P)
    add("c25-for-07", "spike", "FOR x IN [[1, 2], [], null, [3]] FOR y IN x RETURN x, y", "supported", lambda g: out(op_for(op_for([{}], "x", lambda r: [[1, 2], [], None, [3]]), "y", lambda r: r["x"]), "x", "y"), ["x", "y"], payload=P, note="the empty list and the null inside the list leave no row")
    add("c25-for-08", "spike", "MATCH (n:Person) FOR x IN [n.age, null] RETURN n.name, x", "supported", lambda g: [[r["n"]["name"], r["x"]] for r in op_for(table(g), "x", lambda r: [r["n"]["age"], None])], ["n.name", "x"], payload=P, note="the list reads the incoming row; a null element is a row")
    add("c25-for-09", "spike", "FOR x IN [1, 1, 2] RETURN x, count(*) AS c GROUP BY x", "supported", lambda g: out(op_group(op_for([{}], "x", lambda r: [1, 1, 2]), {"x": lambda r: r["x"]}, {"c": len}), "x", "c"), ["x", "c"], payload=P)
    add("c25-for-10", "spike", "FOR x IN [] RETURN count(*) AS c", "supported", lambda g: out(op_group(op_for([{}], "x", lambda r: []), {}, {"c": len}), "c"), ["c"], payload=P, note="a global aggregate over no rows is one row")
    add("c25-for-11", "spike", "MATCH (n:Person) WITH collect(n.name) AS names FOR x IN names RETURN x", "supported", lambda g: out(op_for([{"names": [p["name"] for p in people(g)]}], "x", lambda r: r["names"]), "x"), ["x"], payload=P, note="the list is a column of the incoming row")
    add("c25-for-12", "spike", "FOR x IN [3, 1, 2] RETURN x ORDER BY x", "supported", lambda g: sorted(out(op_for([{}], "x", lambda r: [3, 1, 2]), "x")), ["x"], ordered=True, payload=P)
    add("c25-for-13", "spike", "FOR x IN [1, 2] FOR x IN [3] RETURN x", "invalid", error="syntax", note="the variable is already declared in the incoming scope")
    add("c25-for-14", "spike", "MATCH (n:Person) FOR n IN [1] RETURN n", "invalid", error="syntax", note="the same for a variable of a MATCH")
    add("c25-for-15", "spike", "FOR x IN [1, 2] WITH ORDINALITY i RETURN x, i", "invalid", error="syntax", note="GQL has WITH ORDINALITY and WITH OFFSET; Cypher 25 does not, and decypher 0.5.0 gives a syntax error")

    # FILTER [WHERE] condition (a WHERE on the working table)
    add("c25-filter-01", "spike", "MATCH (n:Person) FILTER n.age > 20 RETURN n.name", "supported", lambda g: [[r["n"]["name"]] for r in op_filter(table(g), lambda r: compare(">", r["n"]["age"], 20))], ["n.name"], payload=P)
    add("c25-filter-02", "spike", "MATCH (n:Person) FILTER WHERE n.age > 20 RETURN n.name", "supported", lambda g: [[r["n"]["name"]] for r in op_filter(table(g), lambda r: compare(">", r["n"]["age"], 20))], ["n.name"], payload=P, note="the optional WHERE")
    add("c25-filter-03", "spike", "MATCH (n:Person) FILTER n.nick = 'x' RETURN n.name", "supported", lambda g: [[r["n"]["name"]] for r in op_filter(table(g), lambda r: compare("=", r["n"].get("nick"), "x"))], ["n.name"], payload=P, note="null = 'x' is unknown: every row goes")
    add("c25-filter-04", "spike", "MATCH (n:Person) FILTER NOT (n.nick = 'x') OR n.age > 100 RETURN n.name", "supported", lambda g: [[r["n"]["name"]] for r in op_filter(table(g), lambda r: tv_or(tv_not(compare("=", r["n"].get("nick"), "x")), compare(">", r["n"]["age"], 100)))], ["n.name"], payload=P, note="NOT unknown OR false is unknown")
    add("c25-filter-05", "spike", "MATCH (n:Person) FILTER n.nick = 'x' OR n.age > 20 RETURN n.name", "supported", lambda g: [[r["n"]["name"]] for r in op_filter(table(g), lambda r: tv_or(compare("=", r["n"].get("nick"), "x"), compare(">", r["n"]["age"], 20)))], ["n.name"], payload=P, note="unknown OR true is true")
    add("c25-filter-06", "spike", "MATCH (n:Person) FILTER n.age > 20 FILTER n.age < 40 RETURN n.name", "supported", lambda g: [[r["n"]["name"]] for r in op_filter(op_filter(table(g), lambda r: compare(">", r["n"]["age"], 20)), lambda r: compare("<", r["n"]["age"], 40))], ["n.name"], payload=P)
    add("c25-filter-07", "spike", "MATCH (n:Nothing) FILTER n.age > 1 RETURN n.name", "supported", lambda g: [], ["n.name"], payload=P, note="no input")
    add("c25-filter-08", "spike", "FOR x IN [] FILTER x > 1 RETURN count(*) AS c", "supported", lambda g: out(op_group(op_filter(op_for([{}], "x", lambda r: []), lambda r: compare(">", r["x"], 1)), {}, {"c": len}), "c"), ["c"], payload=P, note="a global aggregate after an empty FILTER input is one row")
    add("c25-filter-09", "spike", "MATCH (n:Person) WITH n.age AS age ORDER BY age LIMIT 2 FILTER age > 20 RETURN age", "supported", lambda g: [[a] for a in sorted(p["age"] for p in people(g))[:2] if a > 20], ["age"], payload=P, note="FILTER after WITH ... LIMIT filters the cut rows, as the WHERE of the WITH does")
    add("c25-filter-10", "spike", "MATCH (n:Person) FILTER EXISTS { (n)-[:FOLLOWS]->() } RETURN n.name", "supported", lambda g: who(g, lambda g, n: out_of(g, n, ["FOLLOWS"])), ["n.name"], payload=P, note="a subquery condition")
    add("c25-filter-11", "spike", "MATCH (n:Person) OPTIONAL MATCH (n)-[:FOLLOWS]->(m) FILTER m IS NULL RETURN n.name", "supported", lambda g: who(g, lambda g, n: not out_of(g, n, ["FOLLOWS"])), ["n.name"], payload=P, note="after OPTIONAL MATCH it filters the rows with null; it is not the WHERE of the optional pattern")
    add("c25-filter-12", "spike", "FILTER true RETURN 1 AS x", "supported", lambda g: [[1]], ["x"], payload=P, note="first clause of the query: the one empty row passes")
    add("c25-filter-13", "spike", "FILTER false RETURN 1 AS x", "supported", lambda g: [], ["x"], payload=P)

    # LET a = expr (adds a column)
    add("c25-let-01", "spike", "MATCH (n:Person) LET a = n.age * 2 RETURN n.name, a", "supported", lambda g: [[r["n"]["name"], r["a"]] for r in op_let(table(g), "a", lambda r: r["n"]["age"] * 2)], ["n.name", "a"], payload=P)
    add("c25-let-02", "spike", "MATCH (n:Person) LET a = n.age LET b = a + 1 RETURN n.name, b", "supported", lambda g: [[r["n"]["name"], r["b"]] for r in op_let(op_let(table(g), "a", lambda r: r["n"]["age"]), "b", lambda r: r["a"] + 1)], ["n.name", "b"], payload=P, note="a later LET reads an earlier one")
    add("c25-let-03", "spike", "LET a = 1 RETURN a", "supported", lambda g: out(op_let([{}], "a", lambda r: 1), "a"), ["a"], payload=P, note="first clause of the query")
    add("c25-let-04", "spike", "MATCH (n:Person) LET k = n.nick RETURN n.name, k", "supported", lambda g: [[r["n"]["name"], r["k"]] for r in op_let(table(g), "k", lambda r: r["n"].get("nick"))], ["n.name", "k"], payload=P, note="a null value is kept in the row")
    add("c25-let-05", "spike", "MATCH (a)-[:KNOWS]->(b) WITH a, count(*) AS c LET d = c * 10 RETURN a.name, d", "supported", lambda g: [[g.nodes[r["a"]]["name"], r["d"]] for r in op_let(op_group(edge_rows(g, "KNOWS"), {"a": lambda r: r["a"]["id"]}, {"c": len}), "d", lambda r: r["c"] * 10)], ["a.name", "d"], payload=P, note="after an aggregation")
    add("c25-let-06", "spike", "FOR x IN [1, 2, 3] FILTER x > 1 LET y = x * x RETURN x, y", "supported", lambda g: out(op_let(op_filter(op_for([{}], "x", lambda r: [1, 2, 3]), lambda r: compare(">", r["x"], 1)), "y", lambda r: r["x"] * r["x"]), "x", "y"), ["x", "y"], payload=P, note="the three together")
    add("c25-let-07", "spike", "MATCH (n:Person) LET n = 1 RETURN n", "invalid", error="syntax", payload=P, note="GQL and Cypher 25 refuse a LET of a name that is already in scope, as openCypher refuses `WITH *, 1 AS n`; decypher's HIR let the new column replace the variable, the guard now refuses it")
    add("c25-let-08", "spike", "LET a = 1 LET a = 2 RETURN a", "invalid", error="syntax", payload=P, note="the same for a name from an earlier LET")
    add("c25-let-09", "spike", "MATCH (n:Person) LET a = n.age, b = a + 1 RETURN b", "open", payload=P, note="whether a binding of one LET may read an earlier binding of the same LET is not settled here; Arqlet refuses it (unresolved variable `a`, class syntax)")
    add("c25-let-10", "spike", "MATCH (n:Person) LET c = count(*) RETURN c", "rejected", error="unsupported", payload=P, note="GQL does not define an aggregate in LET; read as `WITH *, count(*) AS c` it would group by every variable, so the guard refuses it")

    # NEXT (linear composition): the next linear query sees only the returned columns
    add("c25-next-01", "spike", "MATCH (n:Person) RETURN count(*) AS c NEXT RETURN c * 2 AS d", "supported", lambda g: [[r["c"] * 2] for r in op_group(table(g), {}, {"c": len})], ["d"], payload=P, note="an aggregation before NEXT")
    add("c25-next-02", "spike", "MATCH (n:Person) RETURN n.name AS name NEXT RETURN name, size(name) AS l", "supported", lambda g: [[p["name"], len(p["name"])] for p in people(g)], ["name", "l"], payload=P, note="several rows go through")
    add("c25-next-03", "spike", "MATCH (n:Person) RETURN n.age > 20 AS adult, count(*) AS c NEXT FILTER c > 1 RETURN adult, c", "supported", lambda g: out(op_filter(op_group(table(g), {"adult": lambda r: r["n"]["age"] > 20}, {"c": len}), lambda r: compare(">", r["c"], 1)), "adult", "c"), ["adult", "c"], payload=P, note="a grouping before NEXT, then a filter on the count (HAVING)")
    add("c25-next-04", "spike", "MATCH (n:Nothing) RETURN count(*) AS c NEXT RETURN c + 1 AS d", "supported", lambda g: [[r["c"] + 1] for r in op_group([], {}, {"c": len})], ["d"], payload=P, note="the global aggregate of no rows is one row of 0")
    add("c25-next-05", "spike", "MATCH (n:Nothing) RETURN n.name AS x NEXT RETURN count(*) AS c", "supported", lambda g: out(op_group([], {}, {"c": len}), "c"), ["c"], payload=P, note="no rows through NEXT, then a global aggregate")
    add("c25-next-06", "spike", "MATCH (n:Person) RETURN n.name AS x NEXT RETURN n.name", "invalid", error="syntax", note="n is not returned: it is not in scope after NEXT")
    add("c25-next-07", "spike", "MATCH (n:Person) RETURN n AS p NEXT MATCH (p)-[:KNOWS]->(q) RETURN p.name, q.name", "supported", lambda g: [[r["a"]["name"], r["b"]["name"]] for r in edge_rows(g, "KNOWS")], ["p.name", "q.name"], payload=P, note="a returned node is bound in the next query; parallel edges and the self-loop count")
    add("c25-next-08", "spike", "MATCH (n:Person) RETURN n.age AS a NEXT MATCH (m:Person) FILTER m.age < a RETURN a, m.name", "supported", lambda g: [[r["a"], m["name"]] for r in op_next([{"n": p, "a": p["age"]} for p in people(g)], ["a"]) for m in people(g) if compare("<", m["age"], r["a"]) is True], ["a", "m.name"], payload=P, note="MATCH after NEXT multiplies the rows; FILTER reads the carried column")
    add("c25-next-09", "spike", "RETURN 1 AS x NEXT RETURN x + 1 AS x NEXT RETURN x + 1 AS x", "supported", lambda g: [[3]], ["x"], payload=P, note="three queries, the name reused")
    add("c25-next-10", "spike", "MATCH (n:Person) RETURN DISTINCT n.age > 20 AS adult NEXT RETURN count(*) AS c", "supported", lambda g: count(len({p["age"] > 20 for p in people(g)})), ["c"], payload=P, note="DISTINCT before NEXT: two rows")
    add("c25-next-11", "spike", "RETURN [1, 2] AS l NEXT FOR x IN l RETURN x", "supported", lambda g: out(op_for([{"l": [1, 2]}], "x", lambda r: r["l"]), "x"), ["x"], payload=P)
    add("c25-next-12", "spike", "MATCH (n:Person) OPTIONAL MATCH (n)-[:FOLLOWS]->(m) RETURN n.name AS x, m IS NULL AS no NEXT FILTER no RETURN x", "supported", lambda g: who(g, lambda g, n: not out_of(g, n, ["FOLLOWS"])), ["x"], payload=P, note="a boolean column carried through NEXT")
    add("c25-next-13", "spike", "{RETURN 1 AS x UNION ALL RETURN 1 AS x} NEXT RETURN x + 1 AS y", "later", lambda g: [[2], [2]], ["y"], payload=P, error="unsupported", note="NEXT after a braced UNION: refused (a UNION must be the whole query); Neo4j and GQL run it")
    add("c25-next-14", "spike", "RETURN 1 AS x NEXT YIELD x RETURN x", "invalid", error="syntax", note="GQL's NEXT YIELD: decypher 0.5.0 gives a syntax error")

    # Braced queries and UNION between them
    add("c25-brace-01", "spike", "{MATCH (n:Person) RETURN n.name AS x}", "supported", lambda g: [[p["name"]] for p in people(g)], ["x"], payload=P)
    add("c25-brace-02", "spike", "{RETURN 1 AS x UNION RETURN 2 AS x}", "supported", lambda g: [[1], [2]], ["x"], payload=P, note="UNION inside the braces")
    add("c25-brace-03", "spike", "{MATCH (n:Person) RETURN n.name AS x} UNION {MATCH (m) RETURN m.id AS x}", "supported", lambda g: distinct([[p["name"]] for p in people(g)] + [[p["id"]] for p in g.nodes.values()]), ["x"], payload=P, note="UNION of two braced queries: names and ids differ, eight rows")
    add("c25-brace-04", "spike", "{RETURN 1 AS x} UNION ALL {RETURN 1 AS x}", "supported", lambda g: [[1], [1]], ["x"], payload=P)
    add("c25-brace-05", "spike", "{RETURN 1 AS x} UNION {RETURN 1 AS x}", "supported", lambda g: [[1]], ["x"], payload=P)
    add("c25-brace-06", "spike", "{{RETURN 1 AS x}}", "supported", lambda g: [[1]], ["x"], payload=P, note="braces nest")
    add("c25-brace-07", "spike", "{MATCH (n:Person) RETURN n.name AS x ORDER BY n.age DESC LIMIT 1} UNION ALL {MATCH (n:Person) RETURN n.name AS x ORDER BY n.age LIMIT 1}", "supported", lambda g: [[max(people(g), key=lambda p: p["age"])["name"]], [min(people(g), key=lambda p: p["age"])["name"]]], ["x"], payload=P, note="ORDER BY and LIMIT belong to their braces")
    add("c25-brace-08", "spike", "{MATCH (n:Person) FILTER n.age > 20 RETURN n.name AS x} NEXT RETURN count(*) AS c", "supported", lambda g: count(len(op_filter(table(g), lambda r: compare(">", r["n"]["age"], 20)))), ["c"], payload=P, note="braces, FILTER and NEXT together")
    add("c25-brace-09", "spike", "{RETURN 1 AS x UNION RETURN 2 AS x} UNION RETURN 2 AS x", "later", lambda g: [[1], [2]], ["x"], payload=P, error="unsupported", note="a UNION inside the braces and another outside: refused (a UNION must be the whole query, its parts without one); Neo4j and GQL run it")
    add("c25-brace-10", "spike", "{RETURN 1 AS x", "invalid", error="syntax", note="unclosed brace")
    add("c25-brace-11", "spike", "{}", "invalid", error="syntax", note="empty braces")

    # GROUP BY after the aggregation in RETURN
    def adult(r):
        return r["n"]["age"] > 20

    def known(g):
        return edge_rows(g, "KNOWS")

    add("c25-group-01", "spike", "MATCH (n:Person) RETURN n.age > 20 AS adult, count(*) AS c GROUP BY adult", "supported", lambda g: out(op_group(table(g), {"adult": adult}, {"c": len}), "adult", "c"), ["adult", "c"], payload=P, note="the key is an alias of a returned item")
    add("c25-group-02", "spike", "MATCH (n:Person) RETURN n.age > 20 AS adult, count(*) AS c GROUP BY n.age > 20", "supported", lambda g: out(op_group(table(g), {"adult": adult}, {"c": len}), "adult", "c"), ["adult", "c"], payload=P, note="the key written as the expression")
    add("c25-group-03", "spike", "MATCH (a)-[:KNOWS]->(b) RETURN a.name AS a, b.name AS b, count(*) AS c GROUP BY a, b", "supported", lambda g: out(op_group(known(g), {"a": lambda r: r["a"]["name"], "b": lambda r: r["b"]["name"]}, {"c": len}), "a", "b", "c"), ["a", "b", "c"], payload=P, note="two keys; Ann to Bob has two parallel edges")
    add("c25-group-04", "spike", "MATCH (a)-[:KNOWS]->(b) RETURN a.name, count(*) AS c GROUP BY a.name", "supported", lambda g: out(op_group(known(g), {"a.name": lambda r: r["a"]["name"]}, {"c": len}), "a.name", "c"), ["a.name", "c"], payload=P, note="a key that is a returned item without an alias")
    add("c25-group-05", "spike", "MATCH (n:Person) RETURN n.nick AS k, count(*) AS c GROUP BY k", "supported", lambda g: out(op_group(table(g), {"k": lambda r: r["n"].get("nick")}, {"c": len}), "k", "c"), ["k", "c"], payload=P, note="null is a key: one group of four")
    add("c25-group-06", "spike", "MATCH (n:Person) RETURN n.nick AS k, n.age > 20 AS adult, count(*) AS c GROUP BY k, adult", "supported", lambda g: out(op_group(table(g), {"k": lambda r: r["n"].get("nick"), "adult": adult}, {"c": len}), "k", "adult", "c"), ["k", "adult", "c"], payload=P, note="a null key beside another key")
    add("c25-group-07", "spike", "MATCH (n:Nothing) RETURN n.name AS k, count(*) AS c GROUP BY k", "supported", lambda g: out(op_group([], {"k": lambda r: r["n"]["name"]}, {"c": len}), "k", "c"), ["k", "c"], payload=P, note="with a key, no input gives no row (without a key it gives one row)")
    add("c25-group-08", "spike", "MATCH (a)-[:KNOWS]->(b) RETURN a.name AS a, count(DISTINCT b) AS d GROUP BY a", "supported", lambda g: out(op_group(known(g), {"a": lambda r: r["a"]["name"]}, {"d": lambda rs: len({r["b"]["id"] for r in rs})}), "a", "d"), ["a", "d"], payload=P, note="count(DISTINCT) per group: the parallel edges count once")
    add("c25-group-09", "spike", "MATCH (n:Person) RETURN n.age AS a, count(*) AS c GROUP BY a ORDER BY a DESC SKIP 1 LIMIT 2", "supported", lambda g: sorted(out(op_group(table(g), {"a": lambda r: r["n"]["age"]}, {"c": len}), "a", "c"), key=lambda r: -r[0])[1:3], ["a", "c"], ordered=True, payload=P, note="ORDER BY, SKIP and LIMIT after GROUP BY")
    add("c25-group-10", "spike", "MATCH (n:Person) RETURN CASE n.age WHEN > 26 THEN 'old' ELSE 'young' END AS g, count(*) AS c GROUP BY g", "supported", lambda g: out(op_group(table(g), {"g": lambda r: case_simple(r["n"]["age"], [([t_cmp(">", 26)], "old")], "young")}, {"c": len}), "g", "c"), ["g", "c"], payload=P, note="a key that is an extended CASE")
    add("c25-group-11", "spike", "MATCH (n:Person) RETURN n.age AS a GROUP BY a", "supported", lambda g: [[p["age"]] for p in people(g)], ["a"], payload=P, note="GROUP BY without an aggregate is DISTINCT")
    add("c25-group-12", "spike", "MATCH (a)-[:KNOWS]->(b) RETURN a.name AS a, b.name AS b, count(*) AS c GROUP BY a", "invalid", error="syntax", note="b is returned and is neither a key nor aggregated")
    add("c25-group-13", "spike", "MATCH (a)-[:KNOWS]->(b) RETURN count(*) AS c GROUP BY a.name", "later", lambda g: [[v] for v in collections.Counter(r["a"]["name"] for r in known(g)).values()], ["c"], payload=P, error="unsupported", note="a key that is not returned is valid GQL (one count per group); decypher's HIR does not carry it, so it is refused as unsupported")

    # The extended simple CASE: several operands per WHEN, a comparison, IS [NOT] NULL
    AGES = lambda g: [p["age"] for p in people(g)]

    def case_col(whens, otherwise=None, over="age"):
        return lambda g: [[case_simple(p.get(over), whens, otherwise)] for p in people(g)]

    add("c25-case-01", "spike", "MATCH (n:Person) RETURN CASE n.age WHEN 17, 40 THEN 'a' WHEN 25 THEN 'b' END AS c", "supported", case_col([([t_is(17), t_is(40)], "a"), ([t_is(25)], "b")]), ["c"], payload=P, note="several operands per WHEN; no ELSE gives null (Ann, 30)")
    add("c25-case-02", "spike", "MATCH (n:Person) RETURN CASE n.age WHEN > 26 THEN 'a' ELSE 'b' END AS c", "supported", case_col([([t_cmp(">", 26)], "a")], "b"), ["c"], payload=P)
    add("c25-case-03", "spike", "MATCH (n:Person) RETURN CASE n.age WHEN > 26, < 20 THEN 'a' ELSE 'b' END AS c", "supported", case_col([([t_cmp(">", 26), t_cmp("<", 20)], "a")], "b"), ["c"], payload=P, note="two comparisons in one WHEN: either one")
    add("c25-case-04", "spike", "MATCH (n:Person) RETURN CASE n.age WHEN > 35 THEN 'old' WHEN < 20 THEN 'young' END AS c", "supported", case_col([([t_cmp(">", 35)], "old"), ([t_cmp("<", 20)], "young")]), ["c"], payload=P, note="no ELSE: null for the ones in between")
    add("c25-case-05", "spike", "MATCH (n:Person) RETURN CASE n.age WHEN >= 30 THEN 'a' WHEN <= 25 THEN 'b' END AS c", "supported", case_col([([t_cmp(">=", 30)], "a"), ([t_cmp("<=", 25)], "b")]), ["c"], payload=P, note="the boundaries are included")
    add("c25-case-06", "spike", "MATCH (n:Person) RETURN CASE n.age WHEN <> 30 THEN 'a' ELSE 'b' END AS c", "supported", case_col([([t_cmp("<>", 30)], "a")], "b"), ["c"], payload=P)
    add("c25-case-07", "spike", "MATCH (n:Person) RETURN CASE n.age WHEN = 30 THEN 'a' ELSE 'b' END AS c", "supported", case_col([([t_cmp("=", 30)], "a")], "b"), ["c"], payload=P)
    add("c25-case-08", "spike", "MATCH (n:Person) RETURN CASE n.age WHEN > 20 THEN 1 WHEN > 10 THEN 2 END AS c", "supported", case_col([([t_cmp(">", 20)], 1), ([t_cmp(">", 10)], 2)]), ["c"], payload=P, note="the first WHEN that matches wins")
    add("c25-case-09", "spike", "MATCH (n:Person) RETURN CASE n.nick WHEN null, 1 THEN 'x' ELSE 'y' END AS c", "supported", case_col([([t_is(None), t_is(1)], "x")], "y", over="nick"), ["c"], payload=P, note="a null operand matches nothing, not even a null value")
    add("c25-case-10", "spike", "MATCH (n:Person) RETURN CASE n.nick WHEN > 1 THEN 'a' ELSE 'b' END AS c", "supported", case_col([([t_cmp(">", 1)], "a")], "b", over="nick"), ["c"], payload=P, note="a comparison with a null value is unknown, so ELSE")
    add("c25-case-11", "spike", "MATCH (n:Person) RETURN CASE n.age WHEN IS NULL THEN 'a' ELSE 'b' END AS c", "supported", case_col([([t_null], "a")], "b"), ["c"], payload=P)
    add("c25-case-12", "spike", "MATCH (n:Person) RETURN CASE n.nick WHEN IS NULL THEN 'a' ELSE 'b' END AS c", "supported", case_col([([t_null], "a")], "b", over="nick"), ["c"], payload=P, note="IS NULL does match a null value")
    add("c25-case-13", "spike", "MATCH (n:Person) RETURN CASE n.age WHEN IS NOT NULL THEN 'a' END AS c", "supported", case_col([([t_not_null], "a")]), ["c"], payload=P)
    add("c25-case-14", "spike", "MATCH (n:Person) RETURN CASE n.age WHEN 17, null THEN 'a' ELSE 'b' END AS c", "supported", case_col([([t_is(17), t_is(None)], "a")], "b"), ["c"], payload=P, note="a null operand beside a matching one")
    add("c25-case-15", "spike", "MATCH (n:Person) RETURN CASE n.age WHEN 1000, null THEN 'a' END AS c", "supported", case_col([([t_is(1000), t_is(None)], "a")]), ["c"], payload=P, note="nothing matches: null")
    add("c25-case-16", "spike", "MATCH (n:Person) RETURN CASE n.age WHEN 'x', 25 THEN 'a' ELSE 'b' END AS c", "supported", case_col([([t_is("x"), t_is(25)], "a")], "b"), ["c"], payload=P, note="a number is not equal to a string")
    add("c25-case-17", "spike", "MATCH (n:Person) RETURN CASE n.age WHEN > 'a' THEN 'a' ELSE 'b' END AS c", "supported", case_col([([t_cmp(">", "a")], "a")], "b"), ["c"], payload=P, note="a number and a string do not order: unknown, so ELSE")
    add("c25-case-18", "spike", "MATCH (n:Person) RETURN CASE n.name WHEN < 'B' THEN 'first' ELSE 'rest' END AS c", "supported", case_col([([t_cmp("<", "B")], "first")], "rest", over="name"), ["c"], payload=P, note="strings order by code point")
    add("c25-case-19", "spike", "RETURN CASE null WHEN null THEN 'a' ELSE 'b' END AS c", "supported", lambda g: [[case_simple(None, [([t_is(None)], "a")], "b")]], ["c"], payload=P, note="null = null is unknown")
    add("c25-case-20", "spike", "RETURN CASE 1 WHEN 1, 2 THEN 'a' END AS c, CASE 1.0 WHEN 1 THEN 'a' END AS d", "supported", lambda g: [[case_simple(1, [([t_is(1), t_is(2)], "a")]), case_simple(1.0, [([t_is(1)], "a")])]], ["c", "d"], payload=P, note="1.0 equals 1")
    add("c25-case-21", "spike", "MATCH (n:Person) RETURN CASE n.age WHEN > 26 AND < 35 THEN 'a' ELSE 'b' END AS c", "invalid", error="syntax", note="the WHEN of the extended form takes one test, or several separated by commas, not AND")

    # IS label forms. decypher 0.5.0 reads `IS label` in a pattern, `IS [NOT] LABELED label` and, as a predicate, `n IS label`;
    # it does not read `n IS :label`.
    SMALL_N = lambda g: list(g.nodes.values())
    add("c25-is-01", "small", "MATCH (n IS directory) RETURN count(n)", "supported", lambda g: count(len(g.nodes_of("directory"))), ["count(n)"], note="IS in the node pattern")
    add("c25-is-02", "small", "MATCH (a)-[r IS calls]->(b) RETURN count(r)", "supported", lambda g: count(len(g.of_kind("calls"))), ["count(r)"], note="IS in the relationship pattern; the unresolved edge is not counted")
    add("c25-is-03", "small", "MATCH (n) WHERE n IS LABELED directory RETURN count(n)", "supported", lambda g: count(len(g.nodes_of("directory"))), ["count(n)"])
    add("c25-is-04", "small", "MATCH (n) WHERE n IS NOT LABELED directory RETURN count(n)", "supported", lambda g: count(len(g.nodes) - len(g.nodes_of("directory"))), ["count(n)"])
    add("c25-is-05", "small", "MATCH (n) WHERE n IS directory RETURN count(n)", "supported", lambda g: count(len(g.nodes_of("directory"))), ["count(n)"], note="decypher's spelling of the label predicate without LABELED; the same as `n:directory`")
    add("c25-is-06", "small", "MATCH (n) RETURN n IS LABELED directory AS d, count(*) AS c GROUP BY d", "supported", lambda g: out(op_group([{"n": p} for p in g.nodes.values()], {"d": lambda r: r["n"]["kind"] == "directory"}, {"c": len}), "d", "c"), ["d", "c"], note="the predicate as a value and a GROUP BY key")
    add("c25-is-07", "small", "MATCH (n) WHERE n IS NOT LABELED nothing RETURN count(n)", "supported", lambda g: count(len(g.nodes)), ["count(n)"], note="a label no node has")
    add("c25-is-08", "spike", "MATCH (n:Person) OPTIONAL MATCH (n)-[:FOLLOWS]->(m) RETURN n.name, m IS LABELED Person AS p, m IS NOT LABELED Person AS q", "supported", lambda g: [[p["name"], (True if out_of(g, p["id"], ["FOLLOWS"]) else None), (False if out_of(g, p["id"], ["FOLLOWS"]) else None)] for p in people(g)], ["n.name", "p", "q"], payload=P, note="a label predicate on a null variable is null, and so is its negation")
    add("c25-is-09", "spike", "MATCH (n:Person) OPTIONAL MATCH (n)-[:FOLLOWS]->(m) FILTER m IS LABELED Person RETURN n.name", "supported", lambda g: who(g, lambda g, n: out_of(g, n, ["FOLLOWS"])), ["n.name"], payload=P, note="unknown filters the row out")
    add("c25-is-10", "small", "MATCH (n) WHERE n IS :directory RETURN count(n)", "invalid", error="syntax", note="`IS :label` is not GQL (GQL has `IS LABELED label` and `:label`); decypher 0.5.0 gives a syntax error")
    add("c25-is-11", "small", "MATCH (n) WHERE n IS directory|symbol RETURN count(n)", "open", lambda g: count(len(g.nodes_of("directory")) + len(g.nodes_of("symbol"))), ["count(n)"], note="a label expression: undecided in ADR 0021; Arqlet refuses it as unsupported")

    # shortestPath, allShortestPaths and path variables (#427). The oracle finds the distances by levels and walks every path
    # that rises one level at a time (`shortest_paths`), not by parent pointers. Paths come out as lists (`nodes(p)`,
    # `relationships(p)` mapped to ids) because the harness compares values, not the engine's own ids.
    def person_id(g, name):
        return [p["id"] for p in people(g) if p["name"] == name][0]

    def spike_paths(a, b, kinds, direction, lo=1, hi=None, keep=lambda e: True):
        return lambda g: shortest_paths(g, person_id(g, a), person_id(g, b), kinds, direction, lo, hi, keep)

    def rel_ids(f):
        return lambda g: [[edges] for (_, edges) in f(g)]

    def lengths(f):
        return lambda g: [[len(edges)] for (_, edges) in f(g)]

    RELS = "[r IN relationships(p) | r.id]"
    add("path-01", "spike", "MATCH p = shortestPath((a:Person {name: 'Ann'})-[:KNOWS*]->(b:Person {name: 'Cid'})) RETURN length(p) AS l, [n IN nodes(p) | n.id] AS ns, " + RELS + " AS rs", "supported", lambda g: [[len(e), n, e] for (n, e) in spike_paths("Ann", "Cid", ("KNOWS",), "out")(g)], ["l", "ns", "rs"], payload=P, note="one path, e5; the two-edge path through Bob is longer")
    add("path-02", "spike", "MATCH p = allShortestPaths((a:Person {name: 'Ann'})-[:KNOWS*]->(b:Person {name: 'Bob'})) RETURN " + RELS + " AS rs", "supported", rel_ids(spike_paths("Ann", "Bob", ("KNOWS",), "out")), ["rs"], payload=P, note="the parallel edges e1 and e2 are two paths")
    add("path-03", "spike", "MATCH p = allShortestPaths((a:Person {name: 'Ann'})-[:KNOWS*]-(b:Person {name: 'Cid'})) RETURN " + RELS + " AS rs", "supported", rel_ids(spike_paths("Ann", "Cid", ("KNOWS",), "both")), ["rs"], payload=P, note="undirected: e4 and e5 are one edge long each")
    add("path-04", "spike", "MATCH p = allShortestPaths((a:Person {name: 'Bob'})<-[:KNOWS*]-(b:Person {name: 'Ann'})) RETURN " + RELS + " AS rs, [n IN nodes(p) | n.id] AS ns", "supported", lambda g: [[e, n] for (n, e) in shortest_paths(g, person_id(g, "Bob"), person_id(g, "Ann"), ("KNOWS",), "in")], ["rs", "ns"], payload=P, note="against the direction: from Bob over the edges that end at him, back to Ann; the path starts at the left node")
    add("path-05", "spike", "MATCH p = shortestPath((a:Person {name: 'Ann'})-[*]->(b:Person {name: 'Dee'})) RETURN count(p) AS c", "supported", lambda g: count(min(1, len(spike_paths("Ann", "Dee", (), "out")(g)))), ["c"], payload=P, note="Dee has no incoming edge: no path, no row")
    add("path-06", "spike", "MATCH p = shortestPath((a:Person {name: 'Ann'})-[*]->(b:Person {name: 'Ann'})) RETURN count(p) AS c", "supported", lambda g: count(min(1, len(spike_paths("Ann", "Ann", (), "out")(g)))), ["c"], payload=P, note="start equal to end: no path with a minimum of 1 (as in Neo4j), although the cycle Ann, Bob, Cid, Ann exists")
    add("path-07", "spike", "MATCH p = shortestPath((a:Person {name: 'Ann'})-[*0..]->(b:Person {name: 'Ann'})) RETURN length(p) AS l", "supported", lambda g: lengths(spike_paths("Ann", "Ann", (), "out", 0))(g), ["l"], payload=P, note="a minimum of 0: the path of no edges")
    add("path-08", "spike", "MATCH p = shortestPath((a:Person {name: 'Dee'})-[*..1]->(b:Person {name: 'Bob'})) RETURN count(p) AS c", "supported", lambda g: count(min(1, len(spike_paths("Dee", "Bob", (), "out", 1, 1)(g)))), ["c"], payload=P, note="the maximum cuts the search: Bob is two edges away")
    add("path-09", "spike", "MATCH p = shortestPath((a:Person {name: 'Dee'})-[*..2]->(b:Person {name: 'Bob'})) RETURN length(p) AS l", "supported", lambda g: lengths(spike_paths("Dee", "Bob", (), "out", 1, 2))(g)[:1], ["l"], payload=P)
    add("path-10", "spike", "MATCH p = allShortestPaths((a:Person {name: 'Ann'})-[:KNOWS*1.. {since: 2020}]->(b:Person {name: 'Bob'})) RETURN " + RELS + " AS rs", "supported", rel_ids(spike_paths("Ann", "Bob", ("KNOWS",), "out", keep=lambda e: e["props"].get("since") == 2020)), ["rs"], payload=P, note="a property of the relationship filters the edges the search takes: only e2")
    add("path-11", "spike", "MATCH p = shortestPath((a:Person {name: 'Ann'})-[:KNOWS*1.. {since: 2019}]->(b:Person {name: 'Cid'})) RETURN count(p) AS c", "supported", lambda g: count(min(1, len(spike_paths("Ann", "Cid", ("KNOWS",), "out", keep=lambda e: e["props"].get("since") == 2019)(g)))), ["c"], payload=P, note="e5 has no `since`: no path")
    add("path-12", "spike", "MATCH p = allShortestPaths((a:Person)-[:KNOWS*]->(b:Person)) WHERE a.name <> b.name RETURN a.name, b.name, " + RELS + " AS rs", "supported", lambda g: [[g.nodes[a]["name"], g.nodes[b]["name"], e] for a in [p["id"] for p in people(g)] for b in [p["id"] for p in people(g)] if a != b for (_, e) in shortest_paths(g, a, b, ("KNOWS",), "out")], ["a.name", "b.name", "rs"], payload=P, note="both ends scanned: every ordered pair of people with a path, every shortest path of it")
    add("path-13", "spike", "MATCH p = allShortestPaths((a:Person {name: 'Dee'})-[*]->(b:Person {name: 'Bob'})) RETURN [n IN nodes(p) | n.name] AS ns, " + RELS + " AS rs", "supported", lambda g: [[[g.nodes[n]["name"] for n in ns], e] for (ns, e) in spike_paths("Dee", "Bob", (), "out")(g)], ["ns", "rs"], payload=P, note="any type: Dee, Ann, Bob over the parallel edges e1 and e2")
    add("path-14", "spike", "MATCH p = allShortestPaths((a:Person {name: 'Dee'})-[*]->(b:Person {name: 'Bob'})) RETURN " + RELS + " AS rs ORDER BY rs[1] DESC", "supported", lambda g: sorted([[e] for (_, e) in spike_paths("Dee", "Bob", (), "out")(g)], key=lambda r: r[0][1], reverse=True), ["rs"], ordered=True, payload=P, note="a path as the source of an ORDER BY")
    add("path-15", "spike", "MATCH (a:Person {name: 'Dee'}) MATCH p = shortestPath((a)-[*]->(b:Person)) WHERE b.name <> 'Dee' RETURN b.name, length(p)", "supported", lambda g: [[g.nodes[b]["name"], len(shortest_paths(g, person_id(g, "Dee"), b, (), "out")[0][1])] for b in [p["id"] for p in people(g)] if b != person_id(g, "Dee") and shortest_paths(g, person_id(g, "Dee"), b, (), "out")], ["b.name", "length(p)"], payload=P, note="the start is bound by an earlier MATCH, the end is scanned with its label")
    main = "fn:crates/runtime/src/bin/layout-command.rs::main"
    simplify = "fn:crates/routing/src/lib.rs::simplify_points"
    add("path-16", "layerweave-code", "MATCH p = allShortestPaths((a {id: '" + main + "'})-[:calls*]->(b {id: '" + simplify + "'})) RETURN length(p) AS l, [r IN relationships(p) | r.id] AS rs", "supported", lambda g: [[len(e), e] for (_, e) in shortest_paths(g, main, simplify, ("calls",), "out")], ["l", "rs"], note="twelve paths of nine calls: ties at several levels")
    add("path-17", "layerweave-code", "MATCH p = shortestPath((a {id: '" + main + "'})-[:calls*]->(b {id: '" + simplify + "'})) RETURN length(p) AS l", "supported", lambda g: [[len(shortest_paths(g, main, simplify, ("calls",), "out")[0][1])]], ["l"], note="the same pair with one path: the length is the minimal one whichever path is chosen")
    add("path-18", "layerweave-code", "MATCH p = shortestPath((a:function {label: 'main'})-[:calls*]->(b:function)) RETURN a.id, b.id, length(p) AS l", "supported", lambda g: [[a, b, len(ps[0][1])] for a in [p["id"] for p in g.nodes_of("function") if p["label"] == "main"] for b in [p["id"] for p in g.nodes_of("function")] for ps in [shortest_paths(g, a, b, ("calls",), "out")] if ps], ["a.id", "b.id", "l"], note="every function a `main` reaches, with its distance")
    add("path-19", "layerweave-code", "MATCH p = shortestPath((a {id: '" + main + "'})-[*]-(b {id: '" + simplify + "'})) RETURN length(p) AS l", "supported", lambda g: [[len(shortest_paths(g, main, simplify, (), "both")[0][1])]], ["l"], note="undirected over every edge type")

    def trails(g, start, kinds, lo, hi, direction="out"):
        """Walks of `lo` to `hi` distinct edges from `start`, as (nodes, edge ids), in the order of a depth-first search."""
        steps = step_edges(g, kinds, direction)
        found = []

        def go(node, nodes, edges):
            if len(edges) >= lo:
                found.append((nodes, edges))
            if len(edges) == hi:
                return
            for (e, f, t) in steps:
                if f == node and e["id"] not in edges:
                    go(t, nodes + [t], edges + [e["id"]])

        go(start, [start], [])
        return found

    add("path-20", "spike", "MATCH p = (a:Person {name: 'Dee'})-[:FOLLOWS|KNOWS*1..2]->(b) RETURN length(p) AS l, [n IN nodes(p) | n.id] AS ns, " + RELS + " AS rs", "supported", lambda g: [[len(e), n, e] for (n, e) in trails(g, "dee", ("FOLLOWS", "KNOWS"), 1, 2)], ["l", "ns", "rs"], payload=P, note="a path variable on a variable-length pattern: every trail of one or two edges")
    add("path-21", "spike", "MATCH (x:Person {name: 'Dee'}) MATCH p = (y)<-[:FOLLOWS|KNOWS*1..2]-(x) RETURN [n IN nodes(p) | n.id] AS ns, " + RELS + " AS rs", "supported", lambda g: [[n[::-1], e[::-1]] for (n, e) in trails(g, "dee", ("FOLLOWS", "KNOWS"), 1, 2)], ["ns", "rs"], payload=P, note="the right end is bound and the pattern is walked from there: the path still reads from the left node to the right one")
    add("path-22", "spike", "MATCH p = (a:Person {name: 'Dee'})-[r]->(b) RETURN length(p) AS l, [n IN nodes(p) | n.id] AS ns, " + RELS + " AS rs", "supported", lambda g: [[len(e), n, e] for (n, e) in trails(g, "dee", (), 1, 1)], ["l", "ns", "rs"], payload=P, note="one relationship of one hop")
    add("path-23", "spike", "MATCH (a:Person) OPTIONAL MATCH p = (a)-[:FOLLOWS]->(b) RETURN a.name, length(p) AS l", "supported", lambda g: [[p["name"], 1 if p["id"] == "dee" else None] for p in people(g)], ["a.name", "l"], payload=P, note="a path variable of an OPTIONAL MATCH is null where nothing matched")
    add("path-24", "spike", "MATCH p = (a)-[:KNOWS*1..2]->(b) RETURN count(DISTINCT p) AS c", "supported", lambda g: count(len(knows_paths(g, 1, 2))), ["c"], payload=P, note="paths are values: two paths over the parallel edges are different")
    add("path-25", "spike", "MATCH p = (a:Person {name: 'Ann'})-[:KNOWS*0..1]->(b) RETURN length(p) AS l, [n IN nodes(p) | n.id] AS ns", "supported", lambda g: [[len(e), n] for (n, e) in trails(g, "ann", ("KNOWS",), 0, 1)], ["l", "ns"], payload=P, note="a path of no edges starts and ends at the same node")
    add("path-26", "spike", "MATCH p = (a:Person {name: 'Ann'})-[:KNOWS*1..2]->(a) RETURN " + RELS + " AS rs", "supported", lambda g: [[e] for (n, e) in trails(g, "ann", ("KNOWS",), 1, 2) if n[-1] == "ann"], ["rs"], payload=P, note="a closed trail")
    add("path-27", "spike", "MATCH p = (a)-->(b)-->(c) RETURN p", "later", error="unsupported", payload=P, note="a path variable is supported for a pattern of one relationship (#427)")
    add("path-28", "spike", "MATCH p = shortestPath((a)-[*]->(b)), (c)-->(d) RETURN p", "later", error="unsupported", payload=P, note="a path selector beside other parts of the pattern (#427)")
    add("path-29", "spike", "MATCH p = SHORTEST 2 (a)-[*]->(b) RETURN p", "later", error="unsupported", payload=P, note="SHORTEST k with k above 1 (#427)")
    add("path-30", "spike", "MATCH (a) WHERE EXISTS { MATCH p = shortestPath((a)-[*]->(b)) } RETURN a", "later", error="unsupported", payload=P, note="a path selector inside EXISTS (#427)")
    add("path-31", "small", "MATCH p = shortestPath((a)-[*]-(b)) RETURN p", "supported", lambda g: [[path_json(g, *first_shortest(g, a, b, (), "both"))] for a in g.nodes for b in g.nodes if first_shortest(g, a, b, (), "both")], ["p"], note="a path as a value, over every ordered pair of nodes that has one: the answer names the store's nodes and edges in path order. Ties are broken by the documented rule (the first parent in the order of the search), which first_shortest implements on its own")
    add("path-32", "spike", "MATCH p = allShortestPaths((a:Person {name: 'Ann'})-[:KNOWS*]->(b:Person {name: 'Bob'})) RETURN p", "supported", lambda g: [[path_json(g, n, e)] for (n, e) in shortest_paths(g, person_id(g, "Ann"), person_id(g, "Bob"), ("KNOWS",), "out")], ["p"], payload=P, note="two paths over the parallel edges as values")
    add("path-33", "spike", "MATCH p = (a:Person {name: 'Dee'})-[:FOLLOWS|KNOWS*1..2]->(b) RETURN p", "supported", lambda g: [[path_json(g, n, e)] for (n, e) in trails(g, "dee", ("FOLLOWS", "KNOWS"), 1, 2)], ["p"], payload=P, note="a path variable of a variable-length pattern as a value")
    add("path-34", "spike", "MATCH (x:Person {name: 'Dee'}) MATCH p = (y)<-[:FOLLOWS|KNOWS*1..2]-(x) RETURN p", "supported", lambda g: [[path_json(g, n[::-1], e[::-1])] for (n, e) in trails(g, "dee", ("FOLLOWS", "KNOWS"), 1, 2)], ["p"], payload=P, note="walked from the bound right end, the value still reads from the left node")
    add("path-35", "spike", "MATCH p = (a:Person {name: 'Dee'})-->(b) RETURN p", "supported", lambda g: [[path_json(g, n, e)] for (n, e) in trails(g, "dee", (), 1, 1)], ["p"], payload=P, note="one relationship, one hop, as a value")
    add("path-36", "spike", "MATCH (a:Person) OPTIONAL MATCH p = (a)-[:FOLLOWS]->(b) RETURN a.name, p", "supported", lambda g: [[q["name"], path_json(g, *trails(g, "dee", ("FOLLOWS",), 1, 1)[0]) if q["id"] == "dee" else None] for q in people(g)], ["a.name", "p"], payload=P, note="null where the OPTIONAL MATCH found nothing")
    # #313: LIMIT 1 on a variable-length path keeps the first path of a breadth-first search (a path of the fewest edges to
    # the first end that fits), and the edges of a reach set read through a path variable. The oracle takes the minimum over
    # every trail it enumerates depth first, and the union of their edges, not the engine's search.
    add("path-37", "spike", "MATCH p = (a:Person {name: 'Dee'})-[*1..4]-(b:Person {name: 'Cid'}) RETURN length(p) AS l LIMIT 1", "supported", lambda g: [[min(len(e) for (n, e) in trails(g, "dee", (), 1, 4, "both") if n[-1] == person_id(g, "Cid"))]], ["l"], payload=P, note="LIMIT 1 on a path in both directions: a path of the fewest edges between the two ends (#313), whichever one the search takes")
    add("path-38", "spike", "MATCH p = (a:Person {name: 'Dee'})-[*1..3]-(b) UNWIND relationships(p) AS e RETURN DISTINCT e.id AS i ORDER BY i", "supported", lambda g: [[i] for i in sorted({x for (n, e) in trails(g, "dee", (), 1, 3, "both") for x in e})], ["i"], ordered=True, payload=P, note="the edges of a reach set through the path variable: the same as UNWIND r (#313)")
    add("path-39", "spike", "MATCH p = (a:Person {name: 'Dee'})-[*0..3]->(b) UNWIND relationships(p) AS e RETURN count(DISTINCT e) AS c", "supported", lambda g: count(len({x for (n, e) in trails(g, "dee", (), 0, 3) for x in e})), ["c"], payload=P, note="the same, counted, out direction with a minimum of 0")
    # #411 (batch 4): an `OPTIONAL MATCH` whose list of edges is unwound at once is the plain match (a start that reaches nothing
    # gives a null list, and `UNWIND null` gives no row); a `LIMIT 1` path between two nodes named by id is a shortest one;
    # `WHERE` conditions that are constants.
    add("path-40", "spike", "MATCH (a:Person) OPTIONAL MATCH p = (a)-[*1..2]->(b) UNWIND relationships(p) AS e RETURN DISTINCT e.id AS i ORDER BY i", "supported", lambda g: [[i] for i in sorted({x for q in people(g) for (n, e) in trails(g, q["id"], (), 1, 2) for x in e})], ["i"], ordered=True, payload=P, note="OPTIONAL MATCH then the edges of the paths: the rows without a path unwind to nothing")
    add("path-41", "spike", "MATCH (a:Person) OPTIONAL MATCH (a)-[r:FOLLOWS|KNOWS*0..3]->(b) UNWIND r AS e RETURN a.name AS n, count(DISTINCT e) AS c ORDER BY n", "supported", lambda g: [[q["name"], c] for q in sorted(people(g), key=lambda q: q["name"]) for c in [len({x for (n, e) in trails(g, q["id"], ("FOLLOWS", "KNOWS"), 0, 3) for x in e})] if c > 0], ["n", "c"], ordered=True, payload=P, note="the same through the list r, per start; a start with no edge has no row")
    add("path-42", "spike", "MATCH p = (a {id: '" + "dee" + "'})-[*1..4]-(b {id: '" + "cid" + "'}) RETURN length(p) AS l LIMIT 1", "supported", lambda g: [[min(len(e) for (n, e) in trails(g, "dee", (), 1, 4, "both") if n[-1] == "cid")]], ["l"], payload=P, note="LIMIT 1 between two nodes named by id: a path of the fewest edges")
    add("path-43", "spike", "MATCH (a:Person) WHERE NOT 1 = 1 XOR 1 = 1 RETURN count(*) AS c", "supported", lambda g: count(len(people(g))), ["c"], payload=P, note="NOT binds tighter than XOR: false XOR true")
    add("path-44", "spike", "MATCH (a:Person) OPTIONAL MATCH (a)-[:FOLLOWS]->(b) WHERE 1 = 2 OR NOT 1 = 1 RETURN a.name AS n, b.name AS m ORDER BY n", "supported", lambda g: [[q["name"], None] for q in sorted(people(g), key=lambda q: q["name"])], ["n", "m"], ordered=True, payload=P, note="a condition that is always false: every row is the null row")
    add("path-45", "spike", "MATCH (a:Person) OPTIONAL MATCH (a)-[r:FOLLOWS*1..2]->(b) UNWIND r AS e RETURN a.name AS n, count(e) AS c ORDER BY n", "supported", lambda g: [[q["name"], c] for q in sorted(people(g), key=lambda q: q["name"]) for c in [sum(len(e) for (n, e) in trails(g, q["id"], ("FOLLOWS",), 1, 2))] if c > 0], ["n", "c"], ordered=True, payload=P, note="a start that reaches nothing has a null list: it unwinds to no row, so it is not in the result")

    # List predicates (#518): `all`, `any`, `none` and `single` with three-valued logic. The oracle (`quant`) answers by reading
    # every null both ways, not by counting.
    def preds(items, test):
        return [test(x) for x in items]

    add("lp-01", "spike", "RETURN all(x IN [1, 2, 3] WHERE x > 0) AS a, all(x IN [1, 2, 3] WHERE x > 1) AS b, any(x IN [1, 2, 3] WHERE x > 2) AS c, any(x IN [1, 2, 3] WHERE x > 3) AS d", "supported", lambda g: [[quant("all", preds([1, 2, 3], lambda x: x > 0)), quant("all", preds([1, 2, 3], lambda x: x > 1)), quant("any", preds([1, 2, 3], lambda x: x > 2)), quant("any", preds([1, 2, 3], lambda x: x > 3))]], ["a", "b", "c", "d"], payload=P, note="plain booleans")
    add("lp-02", "spike", "RETURN none(x IN [1, 2, 3] WHERE x > 3) AS a, none(x IN [1, 2, 3] WHERE x > 2) AS b, single(x IN [1, 2, 3] WHERE x > 2) AS c, single(x IN [1, 2, 3] WHERE x > 1) AS d", "supported", lambda g: [[quant("none", preds([1, 2, 3], lambda x: x > 3)), quant("none", preds([1, 2, 3], lambda x: x > 2)), quant("single", preds([1, 2, 3], lambda x: x > 2)), quant("single", preds([1, 2, 3], lambda x: x > 1))]], ["a", "b", "c", "d"], payload=P, note="none and single: exactly one item for single")
    add("lp-03", "spike", "RETURN all(x IN [] WHERE false) AS a, any(x IN [] WHERE true) AS b, none(x IN [] WHERE true) AS c, single(x IN [] WHERE true) AS d", "supported", lambda g: [[quant("all", []), quant("any", []), quant("none", []), quant("single", [])]], ["a", "b", "c", "d"], payload=P, note="the empty list: all and none are true, any and single false")
    add("lp-04", "spike", "WITH null AS l RETURN all(x IN l WHERE x > 0) AS a, any(x IN l WHERE x > 0) AS b, none(x IN l WHERE x > 0) AS c, single(x IN l WHERE x > 0) AS d", "supported", lambda g: [[None, None, None, None]], ["a", "b", "c", "d"], payload=P, note="a null list gives null")
    def with_null(kind, test):
        return quant(kind, preds([1, None, 3], test))
    add("lp-05", "spike", "WITH [1, null, 3] AS l RETURN all(x IN l WHERE x > 0) AS a, all(x IN l WHERE x > 1) AS b, any(x IN l WHERE x > 2) AS c, any(x IN l WHERE x > 3) AS d, none(x IN l WHERE x > 2) AS e, none(x IN l WHERE x > 3) AS f, single(x IN l WHERE x > 2) AS g, single(x IN l WHERE x > 3) AS h", "supported", lambda g: [[with_null("all", lambda x: None if x is None else x > 0), with_null("all", lambda x: None if x is None else x > 1), with_null("any", lambda x: None if x is None else x > 2), with_null("any", lambda x: None if x is None else x > 3), with_null("none", lambda x: None if x is None else x > 2), with_null("none", lambda x: None if x is None else x > 3), with_null("single", lambda x: None if x is None else x > 2), with_null("single", lambda x: None if x is None else x > 3)]], ["a", "b", "c", "d", "e", "f", "g", "h"], payload=P, note="a null among the items: false and true win over null where every reading agrees, else null")
    add("lp-06", "spike", "WITH [true, null, true] AS l RETURN single(x IN l WHERE x) AS a, all(x IN l WHERE x) AS b, any(x IN l WHERE x) AS c, none(x IN l WHERE x) AS d, single(x IN [null, null] WHERE x) AS e, single(x IN [false, null] WHERE x) AS f, single(x IN [true, true, null] WHERE x) AS g", "supported", lambda g: [[quant("single", [True, None, True]), quant("all", [True, None, True]), quant("any", [True, None, True]), quant("none", [True, None, True]), quant("single", [None, None]), quant("single", [False, None]), quant("single", [True, True, None])]], ["a", "b", "c", "d", "e", "f", "g"], payload=P, note="single with nulls: two true items are false whatever the null is; a null that could be the one makes it null")
    add("lp-07", "spike", "MATCH (a:Person) RETURN a.name AS n, any(x IN [20, 35] WHERE a.age > x) AS o, all(x IN [20, 35] WHERE a.age > x) AS e ORDER BY n", "supported", lambda g: [[q["name"], quant("any", [q["age"] > 20, q["age"] > 35]), quant("all", [q["age"] > 20, q["age"] > 35])] for q in sorted(people(g), key=lambda q: q["name"])], ["n", "o", "e"], ordered=True, payload=P, note="the predicate reads a variable of the row")
    add("lp-08", "spike", "MATCH (a:Person) WHERE all(x IN [18, 20] WHERE a.age > x) RETURN a.name ORDER BY a.name", "supported", lambda g: [[q["name"]] for q in sorted(people(g), key=lambda q: q["name"]) if q["age"] > 20], ["a.name"], ordered=True, payload=P, note="in a WHERE; Dee (17) fails")
    add("lp-09", "spike", "MATCH (a:Person) WHERE none(x IN [1, 2] WHERE a.nope > x) RETURN count(*) AS c", "supported", lambda g: count(0), ["c"], payload=P, note="none over unknown is unknown, and a WHERE keeps true only")
    add("lp-10", "spike", "RETURN all(x IN [y IN [1, 2, 3] WHERE y > 1 | y * 2] WHERE x > 3) AS a, any(x IN [y IN [1, 2, 3] | y * 2] WHERE x > 5) AS b", "supported", lambda g: [[quant("all", [x > 3 for x in [4, 6]]), quant("any", [x > 5 for x in [2, 4, 6]])]], ["a", "b"], payload=P, note="a comprehension as the list")
    add("lp-11", "spike", "WITH 5 AS x RETURN all(x IN [1, 2] WHERE x < 3) AS a, x", "supported", lambda g: [[True, 5]], ["a", "x"], payload=P, note="the variable of the predicate shadows an outer one inside, the outer keeps its value")
    add("lp-12", "spike", "RETURN all(x IN [1, 2] WHERE all(y IN [3, 4] WHERE y > x)) AS a, any(x IN [1, 2] WHERE none(y IN [1, 2] WHERE y = x)) AS b", "supported", lambda g: [[quant("all", [quant("all", [y > x for y in [3, 4]]) for x in [1, 2]]), quant("any", [quant("none", [y == x for y in [1, 2]]) for x in [1, 2]])]], ["a", "b"], payload=P, note="list predicates inside list predicates")
    add("lp-13", "spike", "RETURN all(x IN [1])", "rejected", error="unsupported", payload=P, note="a list predicate without WHERE is not built (openCypher's own grammar allows it)")
    add("lp-14", "spike", "MATCH (a:Person {name: 'Ann'}) MATCH p = (a)-[:KNOWS*1..2]->(b) WHERE any(r IN relationships(p) WHERE r.since = 2020) RETURN length(p) AS l ORDER BY l", "supported", lambda g: [[len(e)] for (n, e) in sorted(trails(g, "ann", ("KNOWS",), 1, 2), key=lambda t: len(t[1])) if quant("any", [compare("=", ge(g, x).get("since"), 2020) for x in e]) is True], ["l"], ordered=True, payload=P, note="a path predicate over the relationships of a variable-length path (a filter after the walk)")

    # Path predicates on shortestPath and allShortestPaths (#518). `all(r IN relationships(p) WHERE …)` and `none(…)` over
    # relationships(p) or nodes(p) are applied during the search: the answer is the shortest path among those that pass (as in
    # Neo4j), which can be longer than the shortest one of all. The oracle builds the subgraph of the edges (nodes) that pass
    # and searches in it. Any other predicate over the path keeps the shortest length: `shortestPath` returns the first of the
    # shortest paths that passes it. The cases are chosen so that the path that passes is the only one.
    def ge(g, edge_id):
        return [e for e in g.edges if e["id"] == edge_id][0]["props"]

    def since(e, v):
        return compare("=", e["props"].get("since"), v)

    def accepted(f, test, first=True):
        def run(g):
            rows = [[edges] for (nodes, edges) in f(g) if test(g, nodes, edges)]
            return rows[:1] if first else rows
        return run

    any_since_2020 = lambda g, nodes, edges: quant("any", [compare("=", ge(g, x).get("since"), 2020) for x in edges]) is True
    RS = " RETURN [r IN relationships(p) | r.id] AS rs"
    ANN_BOB = "MATCH p = shortestPath((a:Person {name: 'Ann'})-[:KNOWS*]->(b:Person {name: 'Bob'})) WHERE "
    add("pathp-01", "spike", ANN_BOB + "all(r IN relationships(p) WHERE r.since = 2020)" + RS, "supported", rel_ids(spike_paths("Ann", "Bob", ("KNOWS",), "out", keep=lambda e: since(e, 2020) is True)), ["rs"], payload=P, note="the first shortest path (e1) fails; another of the same length (e2) passes: the search only takes edges that pass (#518)")
    add("pathp-02", "spike", ANN_BOB + "none(r IN relationships(p) WHERE r.since = 2019)" + RS, "supported", rel_ids(spike_paths("Ann", "Bob", ("KNOWS",), "out", keep=lambda e: since(e, 2019) is False)), ["rs"], payload=P, note="none: an edge passes when the predicate is false for it")
    add("pathp-03", "spike", "MATCH p = allShortestPaths((a:Person {name: 'Ann'})-[:KNOWS*]->(b:Person {name: 'Cid'})) WHERE none(r IN relationships(p) WHERE r.id = 'e5')" + RS, "supported", rel_ids(spike_paths("Ann", "Cid", ("KNOWS",), "out", keep=lambda e: e["id"] != "e5")), ["rs"], payload=P, note="the one-edge path is excluded: the answer is the shortest of the others (two edges, over the parallel edges), longer than the shortest path of all")
    add("pathp-04", "spike", "MATCH p = shortestPath((a:Person {name: 'Ann'})-[:KNOWS*]->(b:Person {name: 'Cid'})) WHERE none(r IN relationships(p) WHERE r.id = 'e5') RETURN length(p) AS l", "supported", lambda g: lengths(spike_paths("Ann", "Cid", ("KNOWS",), "out", keep=lambda e: e["id"] != "e5"))(g)[:1], ["l"], payload=P, note="the same for shortestPath: a path of two edges")
    add("pathp-05", "spike", "MATCH p = allShortestPaths((a:Person {name: 'Dee'})-[*]-(b:Person {name: 'Cid'})) WHERE none(n IN nodes(p) WHERE n.name = 'Ann') RETURN count(p) AS c", "supported", lambda g: count(len(shortest_paths(g, person_id(g, "Dee"), person_id(g, "Cid"), (), "both", keep_node=lambda n: g.nodes[n]["name"] != "Ann"))), ["c"], payload=P, note="Dee has one edge, to Ann: no path avoids Ann")
    add("pathp-06", "spike", "MATCH p = shortestPath((a:Person {name: 'Ann'})-[:KNOWS*]->(b:Person {name: 'Cid'})) WHERE all(n IN nodes(p) WHERE n.age >= 30)" + RS, "supported", lambda g: [[edges] for (nodes, edges) in shortest_paths(g, person_id(g, "Ann"), person_id(g, "Cid"), ("KNOWS",), "out", keep_node=lambda n: g.nodes[n]["age"] >= 30)], ["rs"], payload=P, note="a predicate on the nodes of the path, the ends included: Bob (25) is out, the direct edge e5 stays")
    add("pathp-07", "spike", "MATCH p = shortestPath((a:Person {name: 'Ann'})-[:KNOWS*]->(b:Person {name: 'Bob'})) WHERE all(n IN nodes(p) WHERE n.age >= 30) RETURN count(p) AS c", "supported", lambda g: count(len(shortest_paths(g, person_id(g, "Ann"), person_id(g, "Bob"), ("KNOWS",), "out", keep_node=lambda n: g.nodes[n]["age"] >= 30))), ["c"], payload=P, note="the end node itself fails the predicate: no path")
    add("pathp-08", "spike", ANN_BOB + "any(r IN relationships(p) WHERE r.since = 2020)" + RS, "supported", accepted(spike_paths("Ann", "Bob", ("KNOWS",), "out"), any_since_2020), ["rs"], payload=P, note="a predicate that is not per element: shortestPath keeps the first of the shortest paths that passes it (e2), where the first one alone (e1) would have left no row")
    add("pathp-09", "spike", "MATCH p = allShortestPaths((a:Person {name: 'Ann'})-[:KNOWS*]->(b:Person {name: 'Bob'})) WHERE any(r IN relationships(p) WHERE r.since = 2020)" + RS, "supported", accepted(spike_paths("Ann", "Bob", ("KNOWS",), "out"), any_since_2020, first=False), ["rs"], payload=P, note="allShortestPaths: the paths that pass")
    add("pathp-10", "spike", ANN_BOB + "single(r IN relationships(p) WHERE r.since = 2019)" + RS, "supported", accepted(spike_paths("Ann", "Bob", ("KNOWS",), "out"), lambda g, nodes, edges: quant("single", [compare("=", ge(g, x).get("since"), 2019) for x in edges]) is True), ["rs"], payload=P, note="single is not per element: the first path that passes")
    add("pathp-11", "spike", ANN_BOB + "relationships(p)[0].since = 2020" + RS, "supported", accepted(spike_paths("Ann", "Bob", ("KNOWS",), "out"), lambda g, nodes, edges: compare("=", ge(g, edges[0]).get("since"), 2020) is True), ["rs"], payload=P, note="an index into the path")
    add("pathp-12", "spike", "MATCH p = allShortestPaths((a:Person {name: 'Ann'})-[:KNOWS*]->(b:Person {name: 'Cid'})) WHERE none(r IN relationships(p) WHERE r.id = 'e5') AND any(r IN relationships(p) WHERE r.since = 2020)" + RS, "supported", accepted(spike_paths("Ann", "Cid", ("KNOWS",), "out", keep=lambda e: e["id"] != "e5"), any_since_2020, first=False), ["rs"], payload=P, note="both kinds: the edges that pass, then the paths of the shortest length among them that satisfy the rest")
    def free_end(g):
        ann, rows = person_id(g, "Ann"), []
        for b in [q["id"] for q in people(g)]:
            if b != ann:
                ok = [e for (n, e) in shortest_paths(g, ann, b, ("KNOWS",), "out") if any_since_2020(g, n, e)]
                if ok:
                    rows.append([g.nodes[b]["name"], ok[0]])
        return rows

    add("pathp-13", "spike", "MATCH p = shortestPath((a:Person {name: 'Ann'})-[:KNOWS*]->(b:Person)) WHERE any(r IN relationships(p) WHERE r.since = 2020) RETURN b.name AS n, [r IN relationships(p) | r.id] AS rs", "supported", free_end, ["n", "rs"], payload=P, note="a free end: Bob through e2. Cid has only the one-edge shortest path e5 (no since): shortestPath looks among the shortest paths only, so there is no row for Cid, although a longer path passes")
    return C


# ---------------------------------------------------------------------------------------------------------------------
# Write cases (ADR 0021 addendum "Cypher writes", ADR 0039). A write query changes a graph; the oracle applies the same
# change to its own copy of the graph with plain Python (no Cypher, no patch, no payload) and records the counters
# Cypher reports and the graph and content that must result. The Rust test `oracle_write_cases` in
# `crates/runtime/tests/cypher_writes.rs` runs each query through `queryWrite` with `apply: true` and compares counters
# and the whole resulting state, read back with ordinary queries. Reads inside a write query see the state before it (the
# addendum's rule), so each case computes its matches from the graph as it was.

VIRTUAL = ("id", "kind", "label", "parentId", "weight")


class WGraph:
    """A graph of the oracle that a case changes: nodes and edges with their content, and the counters."""

    def __init__(self, g):
        self.nodes = {i: dict(p) for i, p in g.nodes.items()}
        self.edges = {e["id"]: {"id": e["id"], "kind": e["kind"], "source": e["source"], "target": e["target"], "props": dict(e["props"])} for e in g.edges}
        self.c = {"nodesCreated": 0, "relationshipsCreated": 0, "propertiesSet": 0, "nodesDeleted": 0, "relationshipsDeleted": 0}
        self.made_nodes = 0
        self.made_edges = 0

    # the state before the query: matches are taken from a frozen copy
    def frozen(self):
        return copy.deepcopy(self)

    def create_node(self, prefix, kind="node", **props):
        # Neo4j counts every property the pattern gives (a null stores nothing and counts nothing), also id, label and parentId.
        self.c["propertiesSet"] += sum(1 for v in props.values() if v is not None)
        nid = props.pop("id", None)
        if nid is None:
            nid = f"{prefix}-n{self.made_nodes}"
            self.made_nodes += 1
        assert nid not in self.nodes
        label = props.pop("label", nid)
        parent = props.pop("parentId", None)
        self.nodes[nid] = {"id": nid, "kind": kind, "label": label, "parentId": parent, **props}
        self.c["nodesCreated"] += 1
        return nid

    def create_edge(self, prefix, source, target, kind, **props):
        self.c["propertiesSet"] += sum(1 for v in props.values() if v is not None)
        eid = props.pop("id", None)
        if eid is None:
            eid = f"{prefix}-e{self.made_edges}"
            self.made_edges += 1
        assert eid not in self.edges
        self.edges[eid] = {"id": eid, "kind": kind, "source": source, "target": target, "props": {"id": eid, "kind": kind, **props}}
        self.c["relationshipsCreated"] += 1

    def set_node(self, nid, key, value):
        # Neo4j's rule: removing a key the element does not have counts nothing; every other assignment counts.
        if value is None and (nid not in self.nodes or self.nodes[nid].get(key) is None):
            return
        self.c["propertiesSet"] += 1
        if nid not in self.nodes:  # removed by this query: counted, leaves nothing
            return
        if value is None:
            self.nodes[nid].pop(key, None)
        else:
            self.nodes[nid][key] = value

    def set_edge(self, eid, key, value):
        if value is None and (eid not in self.edges or self.edges[eid]["props"].get(key) is None):
            return
        self.c["propertiesSet"] += 1
        if eid not in self.edges:
            return
        if value is None:
            self.edges[eid]["props"].pop(key, None)
        else:
            self.edges[eid]["props"][key] = value

    # MERGE (openCypher): find the elements of the pattern in the graph as it is right now (rows before this one have already
    # changed it), bind every one found, and create one only when none is found. ON CREATE / ON MATCH run on what was made / found.
    def act(self, action, own_props, own_set):
        """One ON CREATE / ON MATCH item: (key, value) sets on the merged element; (key, value, other_node_id) on another node.
        A callable value reads the merged element's properties as they stand."""
        key, value, *other = action
        value = value(own_props) if callable(value) else value
        if other:
            self.set_node(other[0], key, value)
        else:
            own_set(key, value)

    def merge_node(self, prefix, kind, props, on_create=(), on_match=()):
        found = [
            i
            for i in sorted(self.nodes)
            if (kind is None or self.nodes[i]["kind"] == kind) and all(ceq(self.nodes[i].get(k), v) for k, v in props.items())
        ]
        if not found:
            nid = self.create_node(prefix, kind=kind or "node", **props)
            for action in on_create:
                self.act(action, self.nodes[nid], lambda k, v, nid=nid: self.set_node(nid, k, v))
            return [nid]
        for i in found:
            for action in on_match:
                self.act(action, self.nodes[i], lambda k, v, i=i: self.set_node(i, k, v))
        return found

    def merge_edge(self, prefix, a, b, kind, props, directed=True, on_create=(), on_match=()):
        ends = {(a, b)} if directed else {(a, b), (b, a)}
        found = [
            e["id"]
            for e in sorted(self.edges.values(), key=lambda e: e["id"])
            if (e["source"], e["target"]) in ends and e["kind"] == kind and all(ceq(e["props"].get(k), v) for k, v in props.items())
        ]
        if not found:
            self.create_edge(prefix, a, b, kind, **props)
            eid = props.get("id", f"{prefix}-e{self.made_edges - 1}")
            for action in on_create:
                self.act(action, self.edges[eid]["props"], lambda k, v, eid=eid: self.set_edge(eid, k, v))
            return [eid]
        for e in found:
            for action in on_match:
                self.act(action, self.edges[e]["props"], lambda k, v, e=e: self.set_edge(e, k, v))
        return found

    def subtree(self, nid):
        out = [nid]
        for i, p in self.nodes.items():
            if p["parentId"] == nid:
                out += self.subtree(i)
        return out

    def delete_node(self, nid, detach):
        """Cypher's rule: a node with relationships or with nodes below it needs DETACH. Returns False when refused."""
        tree = self.subtree(nid)
        touching = [e for e in self.edges.values() if e["source"] in tree or e["target"] in tree]
        if not detach and (len(tree) > 1 or touching):
            return False
        for e in touching:
            del self.edges[e["id"]]
        for i in tree:
            del self.nodes[i]
        self.c["nodesDeleted"] += len(tree)
        self.c["relationshipsDeleted"] += len(touching)
        return True

    def delete_edge(self, eid):
        del self.edges[eid]
        self.c["relationshipsDeleted"] += 1

    def state(self):
        nodes = sorted([[i, p["kind"], p["label"], p["parentId"]] for i, p in self.nodes.items()])
        edges = sorted([[e["id"], e["kind"], e["source"], e["target"]] for e in self.edges.values()])
        content = {"nodes": {}, "edges": {}}
        for i, p in sorted(self.nodes.items()):
            rest = {k: v for k, v in p.items() if k not in VIRTUAL}
            if rest:
                content["nodes"][i] = rest
        for e in sorted(self.edges.values(), key=lambda e: e["id"]):
            rest = {k: v for k, v in e["props"].items() if k not in VIRTUAL}
            if rest:
                content["edges"][e["id"]] = rest
        weights = {e["id"]: e["props"].get("weight", 1) for e in sorted(self.edges.values(), key=lambda e: e["id"])}  # the engine reads 1 for an edge without a weight
        return {"nodes": nodes, "edges": edges, "content": content, "weights": weights}


def write_cases():
    W = []

    def add(cid, graph, query, status, fn=None, payload=None, prefix="w", error=None, note=None):
        W.append((cid, graph, payload, query, status, prefix, fn, error, note))

    def children(w, parent):
        return sorted(i for i, p in w.nodes.items() if p["parentId"] == parent)

    # small.json (no payload): a self-loop, a parallel pair and a container.
    def c01(w):
        w.create_node("w1", id="c", kind="symbol", label="New", parentId="root", loc=7)
        w.create_edge("w1", "c", "a", "calls", id="ca")

    add("write-01", "small", "MATCH (a {id: 'a'}) CREATE (n:symbol {id: 'c', label: 'New', parentId: 'root', loc: 7})-[:calls {id: 'ca'}]->(a)", "supported", c01, prefix="w1", note="a node with a label, a parent and content, and a relationship to a matched node")

    def c02(w):
        for i in children(w, "root"):
            w.set_node(i, "label", w.nodes[i]["label"].upper())
            w.set_node(i, "seen", True)

    add("write-02", "small", "MATCH (n) WHERE n.parentId = 'root' SET n.label = toUpper(n.label), n.seen = true", "supported", c02, note="a field (label) and a content key, per row, in the order written; four assignments")

    def c03(w):
        assert w.delete_node("a", True)

    add("write-03", "small", "MATCH (n {id: 'a'}) DETACH DELETE n", "supported", c03, note="the self-loop counts once; the parallel pair counts twice; four edges go")
    add("write-04", "small", "MATCH (n {id: 'a'}) DELETE n", "supported", error="runtime", note="a node with relationships needs DETACH, as in Cypher; the patch would remove them silently, so the executor refuses")

    def c05(w):
        w.delete_edge("ab2")

    add("write-05", "small", "MATCH ()-[r {id: 'ab2'}]->() DELETE r", "supported", c05, note="a relationship alone: no DETACH needed, its ends stay")

    def c06(w):
        assert w.delete_node("root", True)

    add("write-06", "small", "MATCH (n {id: 'root'}) DETACH DELETE n", "supported", c06, note="a container takes its whole subtree and every edge touching it: three nodes, four edges")
    add("write-07", "small", "MATCH (n {id: 'root'}) DELETE n", "supported", error="runtime", note="a container with nodes below needs DETACH too")

    def c08(w):
        w.create_node("w9", kind="symbol")
        w.create_node("w9", kind="symbol")

    add("write-08", "small", "UNWIND [1, 2] AS i CREATE (:symbol)", "supported", c08, prefix="w9", note="generated ids are prefix-n0, prefix-n1 in row order, never random; a node without a label has its id as the label")

    def c09(w):
        w.nodes["b"]["parentId"] = None
        w.c["propertiesSet"] += 1

    add("write-09", "small", "MATCH (n {id: 'b'}) SET n.parentId = null", "supported", c09, note="parentId is a field: null moves the node to the top level")

    def c10(w):
        w.nodes["b"]["kind"] = "function"
        w.c["propertiesSet"] += 1

    add("write-10", "small", "MATCH (n {id: 'b'}) SET n.kind = 'function'", "supported", c10, note="the label is the kind: SET n.kind retypes a node")
    add("write-11", "small", "MATCH (n {id: 'b'}) SET n.id = 'z'", "supported", error="unsupported", note="an id names the element and never changes")
    add("write-12", "small", "CREATE (:symbol {id: 'a'})", "supported", error="runtime", note="CREATE of an id that exists is an error, never a silent merge")

    def c13(w):
        w.create_edge("w", "a", "a", "calls", id="aa2")
        w.create_edge("w", "b", "a", "calls", id="ba2", weight=3)

    add("write-13", "small", "MATCH (a {id: 'a'}), (b {id: 'b'}) CREATE (a)-[:calls {id: 'aa2'}]->(a), (b)-[:calls {id: 'ba2', weight: 3}]->(a)", "supported", c13, note="a second self-loop and a parallel relationship; weight is a field of the relationship")
    add("write-14", "small", "MATCH (n {id: 'nope'}) DETACH DELETE n", "supported", lambda w: None, note="nothing matched: no change, all counters zero")

    # spike.json with its payload: content on every node and on two edges; a cycle, a self-loop, parallel edges.
    P = "spike"

    def s01(w):
        for i in sorted(w.nodes):
            if w.nodes[i]["age"] > 20:
                w.set_node(i, "adult", True)

    add("write-20", "spike", "MATCH (p:Person) WHERE p.age > 20 SET p.adult = true", "supported", s01, payload=P, note="three of four nodes")

    def s02(w):
        w.set_node("ann", "age", None)

    add("write-21", "spike", "MATCH (p:Person {name: 'Ann'}) REMOVE p.age", "supported", s02, payload=P, note="REMOVE of a content key unsets it; the count is Cypher's for an assignment")

    def s03(w):
        for e in ("e1", "e2"):
            w.set_edge(e, "since", None)

    add("write-22", "spike", "MATCH ()-[r:KNOWS]->() WHERE r.since IS NOT NULL REMOVE r.since", "supported", s03, payload=P, note="REMOVE on relationships: the two parallel e1 and e2 are matched, the others have no value")

    def s04(w):
        w.set_node("ann", "name", None)

    add("write-23", "spike", "MATCH (p {id: 'ann'}) SET p.name = null", "supported", s04, payload=P, note="SET to null is REMOVE")

    def s05(w):
        assert w.delete_node("ann", True)

    add("write-24", "spike", "MATCH (p {id: 'ann'}) DETACH DELETE p", "supported", s05, payload=P, note="five edges go, and the content of the node and of e1 and e2 goes with them")

    def s06(w):
        assert w.delete_node("cid", True)

    add("write-25", "spike", "MATCH (p {id: 'cid'}) DETACH DELETE p", "supported", s06, payload=P, note="a self-loop (e6) and a cycle through the node: four edges, the self-loop once")

    def s07(w):
        w.create_edge("w", "bob", "dee", "KNOWS", id="e8", since=2024)

    add("write-26", "spike", "MATCH (a {id: 'bob'}), (b {id: 'dee'}) CREATE (a)-[:KNOWS {id: 'e8', since: 2024}]->(b)", "supported", s07, payload=P, note="a relationship with content between existing nodes")

    def s08(w):
        for i in sorted(w.nodes):
            w.set_node(i, "next", w.nodes[i]["age"] + 1)

    add("write-27", "spike", "MATCH (p:Person) SET p.next = p.age + 1", "supported", s08, payload=P, note="a value computed from the row")

    def s09(w):
        for i in sorted(w.nodes):
            w.set_node(i, "tmp", 1)
        for i in sorted(w.nodes):
            w.set_node(i, "tmp", None)

    add("write-28", "spike", "MATCH (p:Person) SET p.tmp = 1 REMOVE p.tmp", "supported", s09, payload=P, note="clauses apply in the order written, per row; the key is gone, eight assignments are counted")

    def s10(w):
        w.set_node("dee", "nokey", None)

    add("write-29", "spike", "MATCH (p {id: 'dee'}) REMOVE p.nokey", "supported", s10, payload=P, note="REMOVE of a key the element does not have: nothing changes and nothing is counted (as in Neo4j; decided by the owner 2026-12-10, ADR 0021 addendum question 1); SET k = null on an absent key is the same")

    def s11(w):
        w.set_node("dee", "nokey", None)

    add("write-34", "spike", "MATCH (p {id: 'dee'}) SET p.nokey = null", "supported", s11, payload=P, note="SET to null of an absent key: the same as REMOVE, nothing counted")

    add("write-30", "spike", "MATCH (p {id: 'dee'}) REMOVE p:Person", "supported", error="unsupported", payload=P, note="labels are the kind; label sets are #303")
    def m00(w):
        w.merge_node("w", None, {"id": "zed"})

    add("write-31", "spike", "MATCH (p {id: 'dee'}) MERGE (q {id: 'zed'})", "supported", m00, payload=P, note="MERGE without a label creates a node of the kind node (built 2026-12-10; it was refused by name before)")
    add("write-32", "spike", "MATCH (p {id: 'dee'}) REMOVE p.label", "supported", error="unsupported", payload=P, note="label is a field and cannot be removed; refused in the lowering, with no row needed")
    add("write-33", "spike", "MATCH (p {id: 'dee'}) CREATE (q:Person {id: 'zed'}) RETURN q", "supported", error="unsupported", payload=P, note="RETURN after a write: the reads of a write query see the state before it")

    # MERGE (ADR 0021 addendum section 6, built 2026-12-10): openCypher's rule on a node pattern or on one relationship between
    # bound nodes. The model is `WGraph.merge_node` / `merge_edge`: match on the live graph, bind all matches, else create.
    add("write-40", "small", "MERGE (n:symbol {id: 'a'})", "supported", lambda w: w.merge_node("w", "symbol", {"id": "a"}), note="a match: nothing is created, nothing changes, all counters zero")

    add("write-41", "small", "MERGE (n:symbol {id: 'c', label: 'New'})", "supported", lambda w: w.merge_node("w", "symbol", {"id": "c", "label": "New"}), note="no match: one node is created with the given properties")

    add(
        "write-42",
        "small",
        "MERGE (n:symbol {id: 'c'}) ON CREATE SET n.fresh = true ON MATCH SET n.fresh = false",
        "supported",
        lambda w: w.merge_node("w", "symbol", {"id": "c"}, on_create=[("fresh", True)], on_match=[("fresh", False)]),
        note="ON CREATE runs on the node just made, ON MATCH does not run",
    )
    add(
        "write-43",
        "small",
        "MERGE (n:symbol {id: 'a'}) ON CREATE SET n.fresh = true ON MATCH SET n.seen = 1",
        "supported",
        lambda w: w.merge_node("w", "symbol", {"id": "a"}, on_create=[("fresh", True)], on_match=[("seen", 1)]),
        note="ON MATCH runs on the node found, ON CREATE does not run",
    )
    add(
        "write-44",
        "small",
        "MERGE (n:symbol {parentId: 'root'}) ON MATCH SET n.hit = true",
        "supported",
        lambda w: w.merge_node("w", "symbol", {"parentId": "root"}, on_match=[("hit", True)]),
        note="several matches: every one is bound, ON MATCH runs on each (a and b)",
    )

    def m05(w):
        for k in ["x", "x", "y", "x"]:
            w.merge_node("w", "symbol", {"id": k}, on_create=[("made", 1)], on_match=[("again", 1)])

    add(
        "write-45",
        "small",
        "UNWIND ['x', 'x', 'y', 'x'] AS k MERGE (n:symbol {id: k}) ON CREATE SET n.made = 1 ON MATCH SET n.again = 1",
        "supported",
        m05,
        note="a duplicate in one statement: the second row finds the node the first made, so two nodes are created and x is matched twice",
    )

    def m06(w):
        for i in [1, 1, 2]:
            w.merge_node("w5", "symbol", {"rank": i})

    add("write-46", "small", "UNWIND [1, 1, 2] AS i MERGE (n:symbol {rank: i})", "supported", m06, prefix="w5", note="a content key, no id: generated ids w5-n0 and w5-n1, in row order; the second row matches the first node")

    def m07(w):
        w.merge_node("w", None, {"id": "c"})
        w.merge_node("w", None, {"id": "c"})

    add("write-47", "small", "UNWIND [1, 2] AS i MERGE (n {id: 'c'})", "supported", m07, note="the same pattern on every row makes one node, and without a label it has the kind node")

    def m08(w):
        w.merge_node("w", "symbol", {"id": "c"}, on_create=[("k", 1)])
        w.merge_node("w", "symbol", {"id": "c"}, on_match=[("k", 2)])

    add(
        "write-48",
        "small",
        "MERGE (n:symbol {id: 'c'}) ON CREATE SET n.k = 1 MERGE (m:symbol {id: 'c'}) ON MATCH SET m.k = 2",
        "supported",
        m08,
        note="a second MERGE of the statement sees the node the first made; the later assignment wins",
    )

    def m09(w):
        w.set_node("dee", "tag", "x")
        w.merge_node("w", "Person", {"tag": "x"})

    add("write-49", "spike", "MATCH (p {id: 'dee'}) SET p.tag = 'x' MERGE (q:Person {tag: 'x'})", "supported", m09, payload=P, note="a MERGE sees an assignment made before it in the same statement: it matches dee, nothing is created")

    def m10(w):
        w.merge_node("w", "Person", {"name": "Ann"})
        w.merge_node("w", "Person", {"name": "Zed", "age": 3})

    add("write-50", "spike", "MERGE (p:Person {name: 'Ann'}) MERGE (q:Person {name: 'Zed', age: 3})", "supported", m10, payload=P, note="a match on a content key, then a creation with generated id w-n0")

    def m11(w):
        w.merge_node("w", "Person", {"name": "Ann", "age": 31})

    add("write-51", "spike", "MERGE (p:Person {name: 'Ann', age: 31})", "supported", m11, payload=P, note="all the given properties must match: Ann is 30, so a new node is created")

    def r01(w):
        w.merge_edge("w", "ann", "bob", "KNOWS", {}, on_match=[("seen", True)])

    add("write-52", "spike", "MATCH (a {id: 'ann'}), (b {id: 'bob'}) MERGE (a)-[r:KNOWS]->(b) ON MATCH SET r.seen = true", "supported", r01, payload=P, note="parallel relationships e1 and e2 both match: both are bound, ON MATCH runs on each")

    def r02(w):
        w.merge_edge("w", "bob", "dee", "KNOWS", {"since": 2024}, on_create=[("new", True)])

    add("write-53", "spike", "MATCH (a {id: 'bob'}), (b {id: 'dee'}) MERGE (a)-[r:KNOWS {since: 2024}]->(b) ON CREATE SET r.new = true", "supported", r02, payload=P, note="no match: one relationship is created with its properties, then ON CREATE")

    def r03(w):
        w.merge_edge("w", "bob", "ann", "KNOWS", {}, directed=False, on_match=[("m", 1)])

    add("write-54", "spike", "MATCH (a {id: 'bob'}), (b {id: 'ann'}) MERGE (a)-[r:KNOWS]-(b) ON MATCH SET r.m = 1", "supported", r03, payload=P, note="undirected: matches either direction (e1 and e2 run ann to bob)")

    def r04(w):
        w.merge_edge("w", "bob", "dee", "FOLLOWS", {}, directed=False)

    add("write-55", "spike", "MATCH (a {id: 'bob'}), (b {id: 'dee'}) MERGE (a)-[:FOLLOWS]-(b)", "supported", r04, payload=P, note="undirected, no match: created from the left node to the right node as written (bob to dee)")

    def r05(w):
        w.merge_edge("w", "dee", "bob", "FOLLOWS", {})

    add("write-56", "spike", "MATCH (a {id: 'bob'}), (b {id: 'dee'}) MERGE (a)<-[:FOLLOWS]-(b)", "supported", r05, payload=P, note="a pattern that points left creates the relationship from the right node to the left (dee to bob)")

    def r06(w):
        for i in [1, 2]:
            w.merge_edge("w", "bob", "dee", "KNOWS", {})

    add("write-57", "spike", "MATCH (a {id: 'bob'}), (b {id: 'dee'}) UNWIND [1, 2] AS i MERGE (a)-[:KNOWS]->(b)", "supported", r06, payload=P, note="the second row finds the relationship the first made")

    def r07(w):
        w.merge_node("w", "Person", {"id": "zed"})
        w.merge_edge("w", "zed", "bob", "KNOWS", {})

    add("write-58", "spike", "MATCH (b {id: 'bob'}) MERGE (n:Person {id: 'zed'}) MERGE (n)-[:KNOWS]->(b)", "supported", r07, payload=P, note="a relationship between a node the statement merged and a matched one")

    def r08(w):
        w.merge_edge("w", "cid", "cid", "KNOWS", {})

    add("write-59", "spike", "MATCH (c {id: 'cid'}) MERGE (c)-[r:KNOWS]->(c)", "supported", r08, payload=P, note="a self-loop pattern matches the self-loop e6; nothing is created")

    def r09(w):
        w.merge_edge("w", "dee", "dee", "KNOWS", {})

    add("write-60", "spike", "MATCH (c {id: 'dee'}) MERGE (c)-[r:KNOWS]->(c)", "supported", r09, payload=P, note="no self-loop at dee: one is created")

    def r10(w):
        w.merge_edge("w", "ann", "bob", "KNOWS", {"since": 2019})

    add("write-61", "spike", "MATCH (a {id: 'ann'}), (b {id: 'bob'}) MERGE (a)-[r:KNOWS {since: 2019}]->(b)", "supported", r10, payload=P, note="a property narrows the match to e1")

    # What MERGE refuses, by name.
    add("write-62", "spike", "MERGE (a:Person {id: 'a1'})-[:KNOWS]->(b:Person {id: 'b1'})", "supported", error="unsupported", payload=P, note="a relationship MERGE needs both ends bound earlier")
    add("write-63", "spike", "MATCH (a {id: 'ann'}) MERGE (a)-[:KNOWS]->(:Person {id: 'x'})", "supported", error="unsupported", payload=P, note="an unbound end with a label and properties")
    add("write-64", "spike", "MATCH (a {id: 'ann'}) MERGE (a)-[:KNOWS]->(b)-[:KNOWS]->(c)", "supported", error="unsupported", payload=P, note="a pattern longer than one hop")
    add("write-65", "spike", "MERGE (n:Person {id: 'zed'}) RETURN n", "supported", error="unsupported", payload=P, note="RETURN after a write stays refused")
    add("write-66", "spike", "MERGE (n:Person {id: null})", "supported", error="runtime", payload=P, note="a null property value cannot be merged on (openCypher refuses it too)")
    add("write-67", "spike", "MERGE (n:Person {kind: 'x'})", "supported", error="unsupported", payload=P, note="kind is the label: write it as the label")
    add("write-68", "spike", "MATCH (p {id: 'dee'}) MERGE (q:Person {id: 'zed'}) DETACH DELETE p", "supported", error="unsupported", payload=P, note="MERGE and DELETE in one statement are not supported")
    add("write-69", "spike", "MERGE (n:Person {id: 'ann', label: 'Other'})", "supported", error="runtime", payload=P, note="no node matches id and label together, but the id exists: creating it would clash, so the statement is refused")
    add("write-71", "spike", "MATCH (a {id: 'ann'}), (b {id: 'bob'}) MERGE (a)-[:KNOWS|FOLLOWS]->(b)", "supported", error="syntax", payload=P, note="the parser already requires exactly one type for a MERGE relationship")

    def x01(w):
        for _ in w.merge_edge("w", "ann", "bob", "KNOWS", {}):
            w.create_node("w", kind="Mark")

    add("write-70", "spike", "MATCH (a {id: 'ann'}), (b {id: 'bob'}) MERGE (a)-[r:KNOWS]->(b) CREATE (:Mark)", "supported", x01, payload=P, note="two parallel relationships match: the CREATE after the MERGE runs once per match (w-n0, w-n1)")

    def x02(w):
        w.set_node("ann", "name", None)
        w.merge_node("w", "Person", {"name": "Ann"})

    add("write-72", "spike", "MATCH (p {id: 'ann'}) REMOVE p.name MERGE (q:Person {name: 'Ann'})", "supported", x02, payload=P, note="REMOVE then MERGE on the removed key: nothing matches any more, so a node is created")

    def x03(w):
        w.set_node("ann", "age", None)
        w.merge_node("w", "Person", {"name": "Ann"}, on_match=[("seen", True)])

    add("write-73", "spike", "MATCH (p {id: 'ann'}) REMOVE p.age MERGE (q:Person {name: 'Ann'}) ON MATCH SET q.seen = true", "supported", x03, payload=P, note="ON MATCH after a REMOVE: the node still matches on its name; the assignment counts, the removal counted only the key that existed")

    add("write-74", "spike", "MATCH (a {id: 'ann'}), (b {id: 'bob'}) MERGE (a)-[:KNOWS {since: null}]->(b)", "supported", error="runtime", payload=P, note="a null property value in a relationship MERGE is refused, as for a node")

    def x05(w):
        w.merge_node("w", "Person", {"name": 1})

    add("write-75", "spike", "MERGE (n:Person {name: 1})", "supported", x05, payload=P, note="an int key against string-valued names matches nothing: a node is created")

    def x06(w):
        w.set_node("ann", "flag", 1)
        w.merge_node("w", "Person", {"flag": True})

    add("write-76", "spike", "MATCH (p {id: 'ann'}) SET p.flag = 1 MERGE (q:Person {flag: true})", "supported", x06, payload=P, note="a boolean key never equals an int (true is not 1): no match, a node is created")


    # ON CREATE / ON MATCH values that read the merged variable: each action sees the element as the statement has left it.
    def h01(w):
        w.set_node("a", "hits", 5)
        w.merge_node("w", "symbol", {"id": "a"}, on_create=[("hits", 1)], on_match=[("hits", lambda p: p["hits"] + 1)])

    add("write-77", "small", "MATCH (n {id: 'a'}) SET n.hits = 5 MERGE (m:symbol {id: 'a'}) ON MATCH SET m.hits = m.hits + 1 ON CREATE SET m.hits = 1", "supported", h01, note="ON MATCH reads the value an earlier SET of the same statement left: 5 becomes 6")

    def h02(w):
        w.merge_node("w", "symbol", {"id": "q"}, on_create=[("hits", 1)], on_match=[("hits", lambda p: p["hits"] + 1)])

    add("write-78", "small", "MERGE (m:symbol {id: 'q'}) ON MATCH SET m.hits = m.hits + 1 ON CREATE SET m.hits = 1", "supported", h02, note="no match: ON CREATE sets hits to 1; the pattern's id and the assignment are two properties set")

    def h03(w):
        for k in ["x", "x", "x"]:
            w.merge_node("w", "symbol", {"id": k}, on_create=[("hits", 1)], on_match=[("hits", lambda p: p["hits"] + 1)])

    add("write-79", "small", "UNWIND ['x', 'x', 'x'] AS k MERGE (m:symbol {id: k}) ON CREATE SET m.hits = 1 ON MATCH SET m.hits = m.hits + 1", "supported", h03, note="the first row creates, the next two match the node the statement made: hits is 3")

    def h04(w):
        w.merge_node("w", "Person", {}, on_match=[("age", lambda p: p["age"] + 1)])

    add("write-80", "spike", "MERGE (p:Person) ON MATCH SET p.age = p.age + 1", "supported", h04, payload=P, note="four matches, each evaluates its own age and is incremented")

    def h05(w):
        w.set_edge("e1", "w", 1)
        w.merge_edge("w", "ann", "bob", "KNOWS", {"since": 2019}, on_match=[("w", lambda p: p["w"] + 1)])

    add("write-81", "spike", "MATCH (a {id: 'ann'}), (b {id: 'bob'}) MATCH (a)-[x:KNOWS {since: 2019}]->(b) SET x.w = 1 MERGE (a)-[r:KNOWS {since: 2019}]->(b) ON MATCH SET r.w = r.w + 1", "supported", h05, payload=P, note="a relationship MERGE: r.w reads the value the SET just left (1) and writes 2")

    # The SET of an action may name another element than the merged one and still read the merged one's properties. With several
    # matches the action runs once per match, in id order, so the last match's value stays on the same target.
    def h06(w):
        w.merge_node("w", None, {"id": "ann"}, on_match=[("copy", lambda p: p["name"], "bob")])

    add("write-82", "spike", "MATCH (o {id: 'bob'}) MERGE (n {id: 'ann'}) ON MATCH SET o.copy = n.name", "supported", h06, payload=P, note="the SET targets another node (o) and reads the merged one (n): bob.copy is Ann's name")

    def h07(w):
        for m in ["ann", "bob", "cid", "dee"]:
            w.merge_node("w", None, {"id": "ann"}, on_match=[("l", lambda p: p["name"], m)])

    add("write-83", "spike", "MATCH (m:Person) MERGE (n {id: 'ann'}) ON MATCH SET m.l = n.name", "supported", h07, payload=P, note="the target is bound by an earlier MATCH over four rows: each row sets its own node from the merged one")

    def h08(w):
        w.merge_node("w", "Person", {}, on_match=[("last", lambda p: p["name"], "dee")])

    add("write-84", "spike", "MATCH (o {id: 'dee'}) MERGE (n:Person) ON MATCH SET o.last = n.name", "supported", h08, payload=P, note="four matches set the same target in id order (ann, bob, cid, dee): the last, Dee's name, stays; four properties set")

    def h09(w):
        w.merge_edge("w", "ann", "bob", "KNOWS", {"id": "e1"}, on_match=[("x", lambda p: p["since"], "ann")])

    add("write-85", "spike", "MATCH (a {id: 'ann'}), (b {id: 'bob'}) MERGE (a)-[r:KNOWS {id: 'e1'}]->(b) ON MATCH SET a.x = r.since", "supported", h09, payload=P, note="a relationship MERGE whose SET targets a node and reads r.since")

    return W


def build_writes():
    graphs = {}
    lines = []
    for cid, graph, payload, query, status, prefix, fn, error, note in write_cases():
        key = (graph, payload)
        if key not in graphs:
            graphs[key] = Graph(graph, payload)
        record = {"id": cid, "graph": graph}
        if payload:
            record["payload"] = payload
        record["query"] = query
        record["status"] = status
        record["idPrefix"] = prefix
        before = WGraph(graphs[key])
        w = WGraph(graphs[key])
        if error:
            record["error"] = error
            w = before  # a refusal leaves the graph as it was: the test compares it
        else:
            fn(w)
            record["counters"] = w.c
            record["after"] = w.state()
        keys = set()
        for part in (before.state()["content"], w.state()["content"]):
            for table in part.values():
                for props in table.values():
                    keys |= set(props)
        record["keys"] = sorted(keys)
        if note:
            record["note"] = note
        lines.append(json.dumps(record, ensure_ascii=False))
    return "\n".join(lines) + "\n"


def build():
    graphs = {}
    lines = []
    for cid, graph, payload, query, status, ordered, columns, fn, error, note in cases():
        key = (graph, payload)
        if key not in graphs:
            graphs[key] = Graph(graph, payload)
        record = {"id": cid, "graph": graph}
        if payload:
            record["payload"] = payload
        record["query"] = query
        record["status"] = status
        if fn is not None:
            rows = fn(graphs[key])
            if not ordered:
                rows = sorted(rows, key=lambda r: json.dumps(r, sort_keys=True))
            record["ordered"] = ordered
            record["columns"] = columns
            record["rows"] = rows
        if error:
            record["error"] = error
        if note:
            record["note"] = note
        lines.append(json.dumps(record, ensure_ascii=False))
    return "\n".join(lines) + "\n"


def sums():
    out = []
    root = os.path.join(HERE, "graphs")
    for name in sorted(os.listdir(root)):
        if name.endswith(".json"):
            out.append(f"{hashlib.sha256(open(os.path.join(root, name), 'rb').read()).hexdigest()}  {name}")
    return "\n".join(out) + "\n"


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--write", action="store_true")
    ap.add_argument("--check", action="store_true")
    ap.add_argument("--summary", action="store_true")
    a = ap.parse_args()
    text = build()
    if a.write:
        open(OUT, "w").write(text)
        open(SUMS, "w").write(sums())
        open(WRITES, "w").write(build_writes())
        print(f"wrote {OUT}, {WRITES} and {SUMS}")
    if a.check:
        bad = []
        if not os.path.exists(OUT) or open(OUT).read() != text:
            bad.append("cases.jsonl differs from the oracle")
        if not os.path.exists(WRITES) or open(WRITES).read() != build_writes():
            bad.append("writes.jsonl differs from the oracle")
        if not os.path.exists(SUMS) or open(SUMS).read() != sums():
            bad.append("graphs/SHA256SUMS differs from the graph files")
        # The generated queries (#500): the rows the engine gave on small random graphs, against the oracle's own answers
        # computed from the graph and the query's spec (generated_check.py). The Rust test `coverage` writes the file.
        import generated_check

        generated = generated_check.check()
        if generated:
            print("\n".join(generated[:20]))
            bad.append(f"generated.jsonl: {len(generated)} cases differ from the oracle")
        if bad:
            print("FAIL: " + "; ".join(bad))
            sys.exit(1)
        print("ok: cases.jsonl, writes.jsonl, graphs/SHA256SUMS and generated.jsonl match")
    if a.summary or not (a.write or a.check):
        c = collections.Counter()
        for line in text.splitlines():
            r = json.loads(line)
            c[(r["graph"], r["status"])] += 1
        for (graph, status), n in sorted(c.items()):
            print(f"{graph:16} {status:10} {n}")
        print(f"total {sum(c.values())}")


if __name__ == "__main__":
    main()
