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
OUT = os.path.join(HERE, "expected.json")

LAYERED = {"strategy": "layered", "as": "containers"}
LANES = {"strategy": "layered", "as": "lanes"}
BY_WORKPLACE = {"by": {"relation": "worksAt", "container": "target"}}
BY_AWARD = {"by": {"relation": "award", "container": "target"}}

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
    relations = {s["by"]["relation"] for s in steps if s["by"] != "kind"}

    def values(member, step):
        by = step["by"]
        if by == "kind":
            return [(f"kind:{nodes[member]['kind']}", nodes[member]["kind"], None)]
        near, far = ("source", "target") if by["container"] == "target" else ("target", "source")
        ends = sorted({e[far] for e in edges if e["kind"] == by["relation"] and e[near] == member and e["source"] != e["target"]})
        return [(i, nodes[i]["label"], i) for i in ends]

    # group nodes: the far ends of a step's relation, seen from the nodes that are kept
    group_nodes = set()
    for step in steps:
        if step["by"] != "kind":
            for member in kept:
                group_nodes.update(i for i, _, _ in values(member, step))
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


def box_ids(members, groups, references, lens):
    ids = set(members) | {r["id"] for r in references}
    if lens["render"]["as"] == "containers":
        ids |= set(groups)
    return ids


def expected():
    graph = json.load(open(GRAPH))
    out = {}
    resolved = {}
    for name, lens in CASES.items():
        members, groups, places, references, drawn, dropped = resolve(graph, lens)
        resolved[name] = (members, groups, places, references, drawn, dropped)
        top = sorted(g for g, v in groups.items() if v["parent"] is None)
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
    for a, b in SWITCHES:
        was = box_ids(resolved[a][0], resolved[a][1], resolved[a][3], CASES[a])
        now = box_ids(resolved[b][0], resolved[b][1], resolved[b][3], CASES[b])
        out.setdefault("switch", {})[f"{a}->{b}"] = {
            "from": a, "to": b, "shared": sorted(was & now), "added": sorted(now - was), "removed": sorted(was - now),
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
