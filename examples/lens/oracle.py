#!/usr/bin/env python3
"""Independent oracle for lenses rendered layered (ADR 0049 addendum, #726, step 0).

It reads `people.json` and the lens definitions of `CASES` and computes, in plain Python and with no engine involved, what a lens
resolves to: its members, its group tree (ids, labels, the node a group stands for), the places of every member (a primary place and
the references of the other places), the edges drawn, and what collapsing a top-level group shows (the hidden count and the edges
between the visible boxes, aggregated with their weights).

    python3 examples/lens/oracle.py --write   # regenerate expected.json
    python3 examples/lens/oracle.py --check   # fail when expected.json differs from what the oracle computes (CI)

Reading of the definition (ADR 0049 addendum A3, A9, A14):
- `filter` drops nodes by `nodeKinds` / `nodes` and edges by `edgeKinds`. A node that is the far end of a grouping step's relation
  for some kept node is a group node, never a leaf, whatever `nodeKinds` says.
- `grouping` is a list of steps, outermost first. `{"by": "kind"}`: the group `kind:<kind>`, labelled with the kind.
  `{"by": {"relation": r, "container": "source" | "target"}}`: the node at the `container` end of the member's edges of kind r, ordered
  by id; that node is the group (id = node id, label = its label). A member without a value in a step is in the group `none:<step>`,
  labelled "No group".
- `{"by": "query", "query": Q}` (#753): the rows of Q (columns `member`, a node, and `group`, a string or a node) in the result order of Q.
  The oracle does not run Q: `QUERIES` states the rows of each query text that `CASES` uses, computed in Python from the kept graph (the
  nodes the filter keeps and the edges between them whose kind it keeps). A string group is the group `query:<string>` labelled with the
  string; a node group is that node (id = node id, label = its label, as for a relation). A member's values are its rows in order, a
  repeated group once, so the first row is the primary place and the later rows give references. A member without a row is in `none:<step>`.
- A member's places are the product of its values per step (first step slowest). The group of a place is the path of the ids joined by
  "/" (a top-level group is its id, a nested one `parent/id`). The first place is the primary (the member's own box); every other
  place is a leaf reference `ref:<group id>:<member id>` (`\\` and `:` escaped by `\\`) in that group.
- A group exists once a place is in it. An edge is drawn when both ends are members and its kind is kept.
"""
import argparse
import collections
import itertools
import json
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
GRAPH = os.path.join(HERE, "people.json")
VEHICLE = os.path.join(HERE, "vehicle.json")
OUT = os.path.join(HERE, "expected.json")

LAYERED = {"strategy": "layered", "as": "containers"}
LANES = {"strategy": "layered", "as": "lanes"}
BY_WORKPLACE = {"by": {"relation": "worksAt", "container": "target"}}
BY_AWARD = {"by": {"relation": "award", "container": "target"}}
# #753: the queries of the lenses below; their rows are stated in `QUERIES`
Q_NAMES = "MATCH (p)-[:worksAt]->(o) RETURN p AS member, o.label AS group ORDER BY p.id, o.id"
Q_NAMES_DESC = "MATCH (p)-[:worksAt]->(o) RETURN p AS member, o.label AS group ORDER BY p.id, o.id DESC"
Q_PROPS = "MATCH (p)-[:worksAt]->(o) RETURN p AS member, o.name AS group ORDER BY p.id, o.id"
Q_NODES = "MATCH (p)-[:worksAt]->(o) RETURN p AS member, o AS group ORDER BY p.id, o.id"

PACK = {"strategy": "pack"}
OVERVIEW = {"strategy": "overview"}
ORGANIC = {"strategy": "organic"}
BUS_BAR = {"strategy": "layered", "as": "containers", "busStyle": "bar"}
NETS = {"strategy": "layered", "as": "containers", "trunks": "sourcePort"}
BY_ZONE = {"by": {"relation": "inZone", "container": "target"}}
BUS = {"strategy": "layered", "as": "bus"}

# name -> lens definition, exactly as a request sends it
CASES = {
    "byInstitution": {"grouping": [BY_WORKPLACE], "filter": {"nodeKinds": ["award"]}, "render": LAYERED},
    "byInstitutionAndAward": {"grouping": [BY_WORKPLACE, BY_AWARD], "render": LAYERED},
    "byKind": {"grouping": [{"by": "kind"}], "render": LAYERED},
    "byKindThenInstitution": {"grouping": [{"by": "kind"}, BY_WORKPLACE], "filter": {"nodeKinds": ["award"]}, "render": LAYERED},
    "byInstitutionNoKnows": {"grouping": [BY_WORKPLACE], "filter": {"nodeKinds": ["award"], "edgeKinds": ["knows"]}, "render": LAYERED},
    # the group is the node at the source end of the relation (the employees group the institutions)
    "byEmployee": {"grouping": [{"by": {"relation": "worksAt", "container": "source"}}], "render": LAYERED},
    # three levels, and a node that is a group of one step and has a place of its own in the next (the city of an institution)
    "threeLevels": {"grouping": [{"by": "kind"}, BY_WORKPLACE, BY_AWARD], "filter": {"nodeKinds": ["city"]}, "render": LAYERED},
    "institutionThenCity": {"grouping": [BY_WORKPLACE, {"by": {"relation": "locatedIn", "container": "target"}}], "render": LAYERED},
    # a relation of a node to itself groups nothing
    "selfRelation": {"grouping": [{"by": {"relation": "mentors", "container": "target"}}], "render": LAYERED},
    # the same lens without the filter (a filter switch of byInstitution: the awards become members of the group "No group")
    "byInstitutionAll": {"grouping": [BY_WORKPLACE], "render": LAYERED},
    # step 2: one lane per group (one grouping step only, ADR 0022's lane limit), references in each further lane
    "lanesByInstitution": {"grouping": [BY_WORKPLACE], "filter": {"nodeKinds": ["award"]}, "render": LANES},
    "lanesByInstitutionAll": {"grouping": [BY_WORKPLACE], "render": LANES},
    "lanesByKind": {"grouping": [{"by": "kind"}], "render": LANES},
    # step 3 (#803): the same lenses as a pack of the groups (`overview` is its other name) and as the organic fallback
    "packByInstitution": {"grouping": [BY_WORKPLACE], "filter": {"nodeKinds": ["award"]}, "render": PACK},
    "overviewByInstitution": {"grouping": [BY_WORKPLACE], "filter": {"nodeKinds": ["award"]}, "render": OVERVIEW},
    "organicByInstitution": {"grouping": [BY_WORKPLACE], "filter": {"nodeKinds": ["award"]}, "render": ORGANIC},
    "packNested": {"grouping": [BY_WORKPLACE, BY_AWARD], "render": PACK},
    "organicByKindThenInstitution": {"grouping": [{"by": "kind"}, BY_WORKPLACE], "filter": {"nodeKinds": ["award"]}, "render": ORGANIC},
    # #829: each group of the relation drawn as a bus line, its members the taps on it
    "busByInstitution": {"grouping": [BY_WORKPLACE], "filter": {"nodeKinds": ["award"]}, "render": BUS},
    "busByInstitutionPerGroup": {"grouping": [BY_WORKPLACE], "filter": {"nodeKinds": ["award"]}, "render": {**BUS, "members": "perGroup"}},
    "organicBusByInstitution": {"grouping": [BY_WORKPLACE], "filter": {"nodeKinds": ["award"]}, "render": {**BUS, "strategy": "organic"}},
    # #829 part 2: the same as the overview's top level (`busRelation`; no filter, the awards are members on no bus)
    "overviewBusByInstitution": {"grouping": [BY_WORKPLACE], "render": {**BUS, "strategy": "organic"}},
    "overviewBusPerGroup": {"grouping": [BY_WORKPLACE], "render": {**BUS, "strategy": "organic", "members": "perGroup"}},
    "overviewBusByEmployee": {"grouping": [{"by": {"relation": "worksAt", "container": "source"}}], "render": {**BUS, "strategy": "organic"}},
    "busByEmployee": {"grouping": [{"by": {"relation": "worksAt", "container": "source"}}], "render": BUS},
    # #753: groups by the rows of a query: string groups (the first row is the primary place), the same in the other order, node groups
    # (the same groups as byInstitution), and nested with a grouping by kind
    "queryByWorkplaceName": {"grouping": [{"by": "query", "query": Q_NAMES}], "render": LAYERED},
    "queryByWorkplaceNameDesc": {"grouping": [{"by": "query", "query": Q_NAMES_DESC}], "render": LAYERED},
    "queryByWorkplaceNode": {"grouping": [{"by": "query", "query": Q_NODES}], "filter": {"nodeKinds": ["award"]}, "render": LAYERED},
    # the group is a property of the content the request brings (`content`, as the operation query reads it)
    "queryByWorkplaceProperty": {"grouping": [{"by": "query", "query": Q_PROPS}], "render": LAYERED},
    "queryThenKind": {"grouping": [{"by": "query", "query": Q_NAMES}, {"by": "kind"}], "filter": {"nodeKinds": ["award"]}, "render": LAYERED},
}


# the content of queryByWorkplaceProperty: the property name of the institutions (the odd one has none: its rows are no rows of a string group)
CASE_CONTENT = {
    "queryByWorkplaceProperty": {"nodes": {"i1": {"name": "Acme"}, "i2": {"name": "Beta"}, "inst/3:b\\c": {"name": "Odd"}}},
}


def worksat_rows(nodes, edges, descending, as_node):
    """The rows of Q_NAMES, Q_NAMES_DESC and Q_NODES: one per worksAt edge, by the person's id, then the institution's id."""
    rows = sorted((e["source"], e["target"]) for e in edges if e["kind"] == "worksAt")
    rows.sort(key=lambda r: r[0])  # stable: the institution order within a person stays ascending
    if descending:
        by_person = {}
        for p, o in rows:
            by_person.setdefault(p, []).append(o)
        rows = [(p, o) for p in sorted(by_person) for o in sorted(by_person[p], reverse=True)]
    return [(m, ("node", g) if as_node else ("str", nodes[g]["label"])) for m, g in rows]


# the rows of each query text that CASES uses: (kept nodes by id, kept edges) -> [(member id, ("str", s) | ("node", id))]
QUERIES = {
    Q_NAMES: lambda nodes, edges: worksat_rows(nodes, edges, False, False),
    Q_NAMES_DESC: lambda nodes, edges: worksat_rows(nodes, edges, True, False),
    Q_PROPS: lambda nodes, edges: [
        (m, ("str", CASE_CONTENT["queryByWorkplaceProperty"]["nodes"][g[1]]["name"]))
        for m, g in worksat_rows(nodes, edges, False, True)
    ],
    Q_NODES: lambda nodes, edges: worksat_rows(nodes, edges, False, True),
}

# step 3 (#803), buses in a layered lens, over the vehicle graph: an explicit bus (b1 to b3 into the gateway) and a 1 to N net (the
# gateway's edges to the displays). The oracle states which edges are in which bus or net, not how they are drawn.
VEHICLE_CASES = {
    "busByZone": {"grouping": [BY_ZONE], "render": BUS_BAR},
    "netsByZone": {"grouping": [BY_ZONE], "render": NETS},
    "busAndNetsByZone": {"grouping": [BY_ZONE], "render": {**NETS, "busStyle": "bar"}},
    "busByZoneFiltered": {"grouping": [BY_ZONE], "filter": {"nodes": ["ecu3"]}, "render": BUS_BAR},
    "busByKind": {"grouping": [{"by": "kind"}], "render": BUS_BAR},
    # taps: a bus given by taps keeps the taps at members, minus those of a filtered edge kind; and gone when none is left
    "tapsFilteredKind": {"grouping": [BY_ZONE], "filter": {"edgeKinds": ["lin2"]}, "render": BUS_BAR},
    "tapsFilteredNode": {"grouping": [BY_ZONE], "filter": {"nodes": ["ecu1", "ecu3", "d1"]}, "render": BUS_BAR},
    "packByZone": {"grouping": [BY_ZONE], "render": PACK},
    "organicByZoneFiltered": {"grouping": [BY_ZONE], "filter": {"nodes": ["ecu3"]}, "render": ORGANIC},
    "noBusOptions": {"grouping": [BY_ZONE], "render": LAYERED},
}

# step 2, collapse in one request (`containers` and `to`, as the general toggle of #727): all groups, the groups a list names, and the groups at level n
# (level 0 is the top level; the groups collapsed are those shown)
LISTS = {"byInstitution": ["i2", "i1"], "byInstitutionAndAward": ["i1/a1", "i2"]}
DEPTHS = {"byInstitutionAndAward": [0, 1], "threeLevels": [0, 1, 2]}

# step 2, switching the grouping or the filter of a lens view (from, to): what the two drawings share, and what the switch adds
# and removes (ids of boxes: groups, members and references)
SWITCHES = [
    ("byInstitution", "byInstitutionNoKnows"),
    ("byInstitution", "byInstitutionAll"),
    ("byInstitution", "byInstitutionAndAward"),
    ("byInstitution", "byKindThenInstitution"),
    ("lanesByInstitution", "lanesByInstitutionAll"),
    ("lanesByInstitution", "lanesByKind"),
    # L2 (ADR 0055): a regroup from kind to a relation, and back, and to a nested grouping
    ("byKind", "byInstitution"),
    ("byInstitution", "byKind"),
    ("byKind", "byInstitutionAndAward"),
]


def escape(part):
    return part.replace("\\", "\\\\").replace(":", "\\:")


def reference_id(group, node):
    return f"ref:{escape(group)}:{escape(node)}"


def resolve(graph, lens):
    nodes = {n["id"]: n for n in graph["nodes"]}
    flt = lens.get("filter", {})
    dropped_kinds, dropped_ids = set(flt.get("nodeKinds", [])), set(flt.get("nodes", []))
    dropped_edges = set(flt.get("edgeKinds", []))
    kept = {i for i, n in nodes.items() if n["kind"] not in dropped_kinds and i not in dropped_ids}
    # unresolved edges are excluded before anything else
    edges = [e for e in graph["edges"] if e.get("target") in nodes and e["source"] in nodes]
    unresolved = [e for e in graph["edges"] if e not in edges]
    steps = lens.get("grouping", [])
    relations = {s["by"]["relation"] for s in steps if isinstance(s["by"], dict)}
    # the query layer sees the kept nodes and the edges between them whose kind is kept
    seen_nodes = {i: nodes[i] for i in kept}
    seen_edges = [e for e in edges if e["source"] in kept and e["target"] in kept and e["kind"] not in dropped_edges]

    def values(member, step):
        by = step["by"]
        if by == "kind":
            return [(f"kind:{nodes[member]['kind']}", nodes[member]["kind"], None)]
        if by == "query":
            out = []
            for m, (form, g) in QUERIES[step["query"]](seen_nodes, seen_edges):
                value = (f"query:{g}", g, None) if form == "str" else (g, nodes[g]["label"], g)
                if m == member and not (form == "node" and g == member) and value not in out:
                    out.append(value)
            return out
        near, far = ("source", "target") if by["container"] == "target" else ("target", "source")
        ends = sorted({e[far] for e in edges if e["kind"] == by["relation"] and e[near] == member and e["source"] != e["target"]})
        return [(i, nodes[i]["label"], i) for i in ends]

    # group nodes: the far ends of a step's relation, seen from the nodes that are kept
    group_nodes = set()
    for step in steps:
        if step["by"] != "kind":
            for member in kept:
                group_nodes.update(i for i, _, of in values(member, step) if of)
    members = sorted(kept - group_nodes)
    # nothing is dropped silently: what the lens leaves out is counted by reason (the answer's `dropped`)
    dropped = {"nodes": collections.Counter(), "edges": collections.Counter()}
    for i in nodes:
        if i not in kept and i not in group_nodes:
            dropped["nodes"]["filtered"] += 1
    for g in group_nodes:
        if g in kept and any(values(g, step) for step in steps if step["by"] != "kind"):
            dropped["nodes"]["group node: its own places in other steps are not drawn"] += 1
    dropped["edges"]["unresolved"] += len(unresolved)

    groups, places = {}, {}
    for member in members:
        per_step = [values(member, step) or [(f"none:{s}", "No group", None)] for s, step in enumerate(steps)]
        paths = []
        for combo in itertools.product(*per_step):
            parent = None
            for vid, label, of in combo:
                gid = vid if parent is None else f"{parent}/{vid}"
                groups.setdefault(gid, {"id": gid, "label": label, "parent": parent, "of": of})
                parent = gid
            paths.append(parent)
        places[member] = paths
    references = [
        {"id": reference_id(g, m), "of": m, "group": g} for m, paths in places.items() for g in paths[1:]
    ]
    references.sort(key=lambda r: r["id"])
    drawn = []
    for e in edges:
        if e["kind"] in relations and (e["source"] in group_nodes or e["target"] in group_nodes):
            dropped["edges"]["grouping relation"] += 1
        elif e["kind"] in dropped_edges:
            dropped["edges"]["edge kind filtered"] += 1
        elif e["source"] not in members or e["target"] not in members:
            dropped["edges"]["an end is not a member"] += 1
        else:
            drawn.append(e)
    dropped = {k: {r: n for r, n in sorted(c.items()) if n} for k, c in dropped.items()}
    return members, groups, places, references, drawn, dropped


def collapse(groups, places, references, drawn, closed):
    """What shows when the groups in `closed` are collapsed: the leaf count of each, and the edges between the visible boxes."""
    primary = {m: p[0] for m, p in places.items()}

    def chain(group):
        out = []
        while group is not None:
            out.append(group)
            group = groups[group]["parent"]
        return out[::-1]

    leaf_groups = list(primary.values()) + [r["group"] for r in references]
    # the engine's `hiddenCount` of a collapsed container: its direct children (leaves, references and nested groups)
    hidden = {
        g: sum(1 for lg in leaf_groups if lg == g) + sum(1 for v in groups.values() if v["parent"] == g) for g in closed
    }
    aggregated = collections.Counter()
    for e in drawn:
        a, b = chain(primary[e["source"]]) + [e["source"]], chain(primary[e["target"]]) + [e["target"]]
        # what is drawn of a chain stops at the first collapsed container; the edge joins the outermost boxes in which the two differ
        for side in (a, b):
            for i, x in enumerate(side):
                if x in closed:
                    del side[i + 1:]
                    break
        common = 0
        while common < min(len(a), len(b)) - 1 and a[common] == b[common]:
            common += 1
        a, b = a[common:], b[common:]
        if a == b and a[0] in closed:
            continue  # inside one collapsed container: not drawn
        aggregated[(a[0], b[0])] += 1
    return {
        "closed": sorted(closed),
        "hiddenCount": {g: hidden[g] for g in sorted(closed)},
        "edges": [{"source": s, "target": t, "weight": w} for (s, t), w in sorted(aggregated.items())],
    }


def level(groups, g):
    n = 0
    while groups[g]["parent"] is not None:
        g, n = groups[g]["parent"], n + 1
    return n


def lane_view(groups, places, references, drawn):
    """Lanes (as: lanes): one lane per group (sorted by id), the leaves in it (primary members and references), and the edges
    between members drawn as they are (no group is a box that edges are lifted to)."""
    assert all(v["parent"] is None for v in groups.values()), "lanes take one grouping step"
    lanes = {g: [] for g in sorted(groups)}
    for m, paths in places.items():
        lanes[paths[0]].append(m)
    for r in references:
        lanes[r["group"]].append(r["id"])
    counted = collections.Counter((e["source"], e["target"]) for e in drawn)
    return {
        "lanes": [{"id": g, "label": groups[g]["label"], "leaves": sorted(v)} for g, v in lanes.items()],
        "open": {"closed": [], "hiddenCount": {}, "edges": [{"source": s, "target": t, "weight": w} for (s, t), w in sorted(counted.items())]},
    }


def pack_links(groups, places, drawn):
    """What the pack (the overview) draws between boxes: per container (a group id, or null for the top level), the pairs of its
    children that edges join, with the number of edges, whatever their direction. An edge joins the two children of the lowest
    container that holds both ends (the member's primary place is its box); an edge inside one box (a self-loop) joins nothing."""
    primary = {m: p[0] for m, p in places.items()}

    def chain(m):
        out, g = [m], primary[m]
        while g is not None:
            out.append(g)
            g = groups[g]["parent"]
        return out[::-1]

    counted = collections.Counter()
    for e in drawn:
        a, b = chain(e["source"]), chain(e["target"])
        i = 0
        while i < min(len(a), len(b)) and a[i] == b[i]:
            i += 1
        if i == len(a) or i == len(b):
            continue
        container = a[i - 1] if i else None
        counted[(container, *sorted((a[i], b[i])))] += 1
    return [{"container": c, "a": x, "b": y, "count": n} for (c, x, y), n in sorted(counted.items(), key=lambda kv: (kv[0][0] or "", kv[0][1], kv[0][2]))]


def bus_view(graph, members, places, drawn, trunks, edge_kinds):
    """The explicit buses and the 1 to N nets the lens draws: a bus keeps the edges that are drawn (and is gone with none); a net
    (with `trunks: sourcePort` only) is the set of edges that leave one source and are in no bus, from two edges up (self-loops stay out), id `net:<source>`. An edge
    between members of different groups is not drawn on its own (the boxes of the groups are joined by one route for all such
    edges), so it is in no net: a net holds edges between members of one group."""
    ids = {e["id"] for e in drawn}
    buses, taps, gone = {}, {}, 0
    for b in graph.get("buses", []):
        if b.get("taps"):
            # a bus given by taps keeps the taps at a member whose edge kind the lens does not filter
            kept = [t["edge"] for t in b["taps"] if t["node"] in members and t["kind"] not in edge_kinds]
            if kept:
                taps[b["id"]] = kept
            else:
                gone += 1
            continue
        kept = [e for e in b["edges"] if e in ids]
        if kept:
            buses[b["id"]] = kept
        else:
            gone += 1
    in_bus = {e for edges in buses.values() for e in edges}
    by_source = collections.defaultdict(list)
    for e in drawn:
        if e["id"] not in in_bus and e["source"] != e["target"] and places[e["source"]][0] == places[e["target"]][0]:
            by_source[e["source"]].append(e["id"])
    nets = {f"net:{s}": v for s, v in sorted(by_source.items()) if len(v) >= 2} if trunks == "sourcePort" else {}
    return {"buses": buses, "tapBuses": taps, "droppedBuses": gone, "nets": nets}


def group_buses(graph, lens, groups, places, references):
    """#829, `as: bus`: one bus per group (not the group "No group"), a tap per member on it. The tap is the member's own edge of
    the grouping relation to the group (the first in the graph's order), so it keeps that edge's id and direction: it runs to the
    bus (`toBus`) when the member is the edge's source, i.e. when the group is the edge's target. A member is one box with a tap on
    each bus of its groups; with `members: perGroup` it has a reference box on each bus but its first, and that box carries the tap."""
    by = lens["grouping"][0]["by"]
    to_bus = by["container"] == "target"
    per_group = lens["render"].get("members") == "perGroup"
    buses = {}
    for member, paths in places.items():
        for i, g in enumerate(paths):
            if g.startswith("none:"):
                continue
            edge = next(
                e for e in graph["edges"]
                if e["kind"] == by["relation"] and e.get("target") is not None and e["source"] != e["target"]
                and (e["source"], e["target"]) == ((member, g) if to_bus else (g, member))
            )
            node = reference_id(g, member) if (i > 0 and per_group) else member
            buses.setdefault(g, {"label": groups[g]["label"], "taps": []})["taps"].append(
                {"edge": edge["id"], "node": node, "toBus": to_bus, "kind": edge["kind"]}
            )
    for b in buses.values():
        b["taps"].sort(key=lambda t: t["edge"])
    boxes = set(places) | ({r["id"] for r in references} if per_group else set())
    return {"groupBuses": dict(sorted(buses.items())), "boxes": sorted(boxes)}


def box_ids(members, groups, references, lens):
    ids = set(members) | {r["id"] for r in references}
    if lens["render"].get("as", "containers") == "containers":
        ids |= set(groups)
    return ids


def packed(name, lens, groups, places, drawn):
    """The pack and organic renderings: the form drawn and the links of every container."""
    strategy = lens["render"]["strategy"]
    form = {"strategy": "pack" if strategy == "overview" else strategy, "as": "containers", "form": "pack"}
    if strategy == "organic":
        form["inside"] = "organic"
    return {"render": form, "links": pack_links(groups, places, drawn)}


def expected():
    graph = json.load(open(GRAPH))
    out = {}
    resolved = {}
    for name, lens in CASES.items():
        members, groups, places, references, drawn, dropped = resolve(graph, lens)
        resolved[name] = (members, groups, places, references, drawn, dropped)
        top = sorted(g for g, v in groups.items() if v["parent"] is None)
        if lens["render"].get("as") == "bus":
            visible = {g: v for g, v in groups.items() if not g.startswith("none:")}
            refs = references if lens["render"].get("members") == "perGroup" else []
            out[name] = {
                "lens": lens, "members": members, "groups": [visible[g] for g in sorted(visible)],
                "places": {m: places[m] for m in members}, "dropped": dropped,
                "edges": [{"id": e["id"], "source": e["source"], "target": e["target"]} for e in drawn],
                **group_buses(graph, lens, groups, places, references),
            }
            continue
        if lens["render"]["strategy"] in ("pack", "overview", "organic"):
            out[name] = {
                "lens": lens, "members": members, "groups": [groups[g] for g in sorted(groups)],
                "places": {m: places[m] for m in members}, "references": references, "dropped": dropped,
                "edges": [{"id": e["id"], "source": e["source"], "target": e["target"]} for e in drawn],
                **packed(name, lens, groups, places, drawn),
            }
            continue
        lanes = lens["render"]["as"] == "lanes"
        out[name] = {
            "lens": lens,
            "members": members,
            "groups": [groups[g] for g in sorted(groups)],
            "places": {m: places[m] for m in members},
            "references": references,
            "dropped": dropped,
            "edges": [{"id": e["id"], "source": e["source"], "target": e["target"]} for e in drawn],
            "open": collapse(groups, places, references, drawn, set()),
            "collapse": {g: collapse(groups, places, references, drawn, {g}) for g in top},
        }
        if lanes:
            out[name].update(lane_view(groups, places, references, drawn))
            out[name]["collapse"] = {}
        else:
            out[name]["collapseAll"] = collapse(groups, places, references, drawn, set(groups))
            if name in LISTS:
                out[name]["collapseList"] = {"ids": LISTS[name], **collapse(groups, places, references, drawn, set(LISTS[name]))}
            out[name]["collapseDepth"] = {
                str(n): collapse(groups, places, references, drawn, {g for g in groups if level(groups, g) == n})
                for n in DEPTHS.get(name, [])
            }
    for name, content in CASE_CONTENT.items():
        out[name]["content"] = content
    vehicle = json.load(open(VEHICLE))
    for name, lens in VEHICLE_CASES.items():
        members, groups, places, references, drawn, dropped = resolve(vehicle, lens)
        if lens["render"]["strategy"] in ("pack", "overview", "organic"):
            out[name] = {
                "graph": "vehicle", "lens": lens, "members": members, "groups": [groups[g] for g in sorted(groups)],
                "places": {m: places[m] for m in members}, "references": references, "dropped": dropped,
                "edges": [{"id": e["id"], "source": e["source"], "target": e["target"]} for e in drawn],
                **packed(name, lens, groups, places, drawn),
            }
            continue
        out[name] = {
            "graph": "vehicle", "lens": lens, "members": members, "groups": [groups[g] for g in sorted(groups)],
            "places": {m: places[m] for m in members}, "references": references, "dropped": dropped,
            "edges": [{"id": e["id"], "source": e["source"], "target": e["target"]} for e in drawn],
            "open": collapse(groups, places, references, drawn, set()),
            **bus_view(vehicle, set(members), places, drawn, lens["render"].get("trunks"), set(lens.get("filter", {}).get("edgeKinds", []))),
        }
    for a, b in SWITCHES:
        was = box_ids(resolved[a][0], resolved[a][1], resolved[a][3], CASES[a])
        now = box_ids(resolved[b][0], resolved[b][1], resolved[b][3], CASES[b])
        out.setdefault("switch", {})[f"{a}->{b}"] = {
            "from": a, "to": b, "shared": sorted(was & now), "added": sorted(now - was), "removed": sorted(was - now),
            # L2 (ADR 0055): the containers (groups) of the two group trees, the new and the dropped ones
            # (the groups of a lanes lens are its lanes: the same ids, the form says how they are drawn)
            "groupsAdded": sorted(set(resolved[b][1]) - set(resolved[a][1])),
            "groupsRemoved": sorted(set(resolved[a][1]) - set(resolved[b][1])),
        }
    return out


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--write", action="store_true")
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    text = json.dumps(expected(), indent=1, sort_keys=True) + "\n"
    if args.write:
        open(OUT, "w").write(text)
        print(f"wrote {OUT}")
    elif args.check:
        if not os.path.exists(OUT) or open(OUT).read() != text:
            print("examples/lens/expected.json differs from the oracle; run oracle.py --write and review", file=sys.stderr)
            sys.exit(1)
        print("lens oracle: expected.json is current")
    else:
        sys.stdout.write(text)


if __name__ == "__main__":
    main()
