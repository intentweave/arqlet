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
BY_WORKPLACE = {"by": {"relation": "worksAt", "container": "target"}}
BY_AWARD = {"by": {"relation": "award", "container": "target"}}

# name -> lens definition, exactly as a request sends it
CASES = {
    "byInstitution": {"grouping": [BY_WORKPLACE], "filter": {"nodeKinds": ["award"]}, "render": LAYERED},
    "byInstitutionAndAward": {"grouping": [BY_WORKPLACE, BY_AWARD], "render": LAYERED},
    "byKind": {"grouping": [{"by": "kind"}], "render": LAYERED},
    "byKindThenInstitution": {"grouping": [{"by": "kind"}, BY_WORKPLACE], "filter": {"nodeKinds": ["award"]}, "render": LAYERED},
    "byInstitutionNoKnows": {"grouping": [BY_WORKPLACE], "filter": {"nodeKinds": ["award"], "edgeKinds": ["knows"]}, "render": LAYERED},
}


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
    steps = lens.get("grouping", [])

    def values(member, step):
        by = step["by"]
        if by == "kind":
            return [(f"kind:{nodes[member]['kind']}", nodes[member]["kind"], None)]
        near, far = ("source", "target") if by["container"] == "target" else ("target", "source")
        ends = sorted({e[far] for e in edges if e["kind"] == by["relation"] and e[near] == member})
        return [(i, nodes[i]["label"], i) for i in ends]

    # group nodes: the far ends of a step's relation, seen from the nodes that are kept
    group_nodes = set()
    for step in steps:
        if step["by"] != "kind":
            for member in kept:
                group_nodes.update(i for i, _, _ in values(member, step))
    members = sorted(kept - group_nodes)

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
    drawn = [e for e in edges if e["kind"] not in dropped_edges and e["source"] in members and e["target"] in members]
    return members, groups, places, references, drawn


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


def expected():
    graph = json.load(open(GRAPH))
    out = {}
    for name, lens in CASES.items():
        members, groups, places, references, drawn = resolve(graph, lens)
        top = sorted(g for g, v in groups.items() if v["parent"] is None)
        out[name] = {
            "lens": lens,
            "members": members,
            "groups": [groups[g] for g in sorted(groups)],
            "places": {m: places[m] for m in members},
            "references": references,
            "edges": [{"id": e["id"], "source": e["source"], "target": e["target"]} for e in drawn],
            "open": collapse(groups, places, references, drawn, set()),
            "collapse": {g: collapse(groups, places, references, drawn, {g}) for g in top},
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
