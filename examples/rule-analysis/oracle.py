#!/usr/bin/env python3
"""Independent oracle of the rule analysis (`arqlet-rule-analysis`, #1203).

Every expected answer in `cases.json` is computed here, in plain Python straight from the graphs, with its own reading of the
rules (brute force: truth tables by recursion, cycles by reachability). `hand.json` holds answers written by hand; the oracle
is checked against them, and so is the crate (`crates/rule-analysis/tests/fixtures.rs`).

    python3 examples/rule-analysis/oracle.py --write    # regenerate cases.json
    python3 examples/rule-analysis/oracle.py --check    # fail if cases.json differs or a hand answer disagrees

Texts of findings and refusals are the crate's own wording and are not compared.
"""
import argparse
import itertools
import json
import os
import random
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
CASES = os.path.join(HERE, "cases.json")
HAND = os.path.join(HERE, "hand.json")
CHECKERS = ("rule", "invariant")


def node(i, kind, label=None):
    return {"id": i, "kind": kind, "label": label or i}


def edge(n, kind, source, target):
    return {"id": f"e{n}", "kind": kind, "source": source, "target": target}


class Graph:
    def __init__(self, graph):
        self.nodes = {n["id"]: n for n in graph["nodes"]}
        self.order = [n["id"] for n in graph["nodes"]]
        self.edges = [e for e in graph["edges"] if e.get("target") in self.nodes]

    def of_kind(self, kind):
        return [i for i in self.order if self.nodes[i]["kind"] == kind]

    def into(self, target, *kinds):
        return [e for e in self.edges if e["target"] == target and e["kind"] in kinds]

    def value(self, i, causes):
        """The truth value of a cause or gate under an assignment of causes."""
        n = self.nodes[i]
        if n["kind"] == "cause":
            return causes[i]
        inputs = [self.value(e["source"], causes) != (e["kind"] == "negated") for e in self.into(i, "flow", "negated")]
        op = n["label"].lower()
        if op == "not":
            return not inputs[0]
        return all(inputs) if op == "and" else any(inputs)

    def cone(self, roots, constraints):
        """The causes the roots depend on, closed under constraints that share a cause, in node order."""
        seen, todo = set(), list(roots)
        while todo:
            i = todo.pop()
            if i in seen:
                continue
            seen.add(i)
            if self.nodes[i]["kind"] != "cause":
                todo += [e["source"] for e in self.into(i, "flow", "negated", "clears")]
            for c in constraints:
                if i in c["members"]:
                    todo += c["members"]
        return [c for c in self.of_kind("cause") if c in seen]


def feasible(causes, constraints):
    for c in constraints:
        if not all(m in causes for m in c["members"]):
            continue
        values = [causes[m] for m in c["members"]]
        ok = {"E": sum(values) <= 1, "I": sum(values) >= 1, "O": sum(values) == 1,
              "R": not values[0] or all(values[1:])}[c["type"]]
        if not ok:
            return False
    return True


def assignments(ids):
    for bits in itertools.product((False, True), repeat=len(ids)):
        yield dict(zip(ids, bits))


def decision_table(graph, constraints=(), effect=None):
    g = Graph(graph)
    effects = [effect] if effect else g.of_kind("effect")
    causes = g.cone([effect], constraints) if effect else g.of_kind("cause")
    columns, findings = [], []
    for k, values in enumerate(assignments(causes)):
        if not feasible(values, constraints):
            continue
        name = f"K{k + 1}"
        results, lit_edges = {}, set()
        for e in effects:
            sets = clears = False
            for edge_ in g.into(e, "flow", "negated", "clears"):
                if g.value(edge_["source"], values) != (edge_["kind"] == "negated"):
                    lit_edges.add(edge_["id"])
                    if edge_["kind"] == "clears":
                        clears = True
                    else:
                        sets = True
            results[e] = "both" if sets and clears else True if sets else False if clears else None
        # The elements a combination lights: true causes and gates, set or cleared effects, and the edges that carry a value into them.
        relevant, todo = set(), list(effects)
        while todo:
            i = todo.pop()
            if i not in relevant:
                relevant.add(i)
                todo += [e["source"] for e in g.into(i, "flow", "negated", "clears")] if g.nodes[i]["kind"] != "cause" else []
        for gate in g.of_kind("gate"):
            if gate in relevant and g.value(gate, values):
                for edge_ in g.into(gate, "flow", "negated"):
                    if g.value(edge_["source"], values) != (edge_["kind"] == "negated"):
                        lit_edges.add(edge_["id"])
        path = [i for i in g.order if i in relevant and (
            results.get(i) is not None if g.nodes[i]["kind"] == "effect" else g.value(i, values))]
        path += [e["id"] for e in g.edges if e["id"] in lit_edges]
        columns.append({"id": name, "causes": values, "effects": results, "path": path})
        if effects and all(v is None for v in results.values()):
            findings.append({"kind": "gap", "elements": [name]})
        for e in effects:
            if results[e] == "both":
                findings.append({"kind": "conflict", "elements": [name, e, f"{name}/{e}"]})
    return {"causes": [{"id": c, "label": g.nodes[c]["label"]} for c in causes],
            "effects": [{"id": e, "label": g.nodes[e]["label"]} for e in effects],
            "columns": columns, "findings": findings}


def overlap(g, a, b, constraints, max_causes):
    """'yes', 'no' or 'possible': can the conditions of two rules hold together?"""
    conditions = [g.into(r, "flow", "negated") for r in (a, b)]
    if not all(conditions):
        return "possible"
    causes = g.cone([c[0]["source"] for c in conditions], constraints)
    if len(causes) > max_causes:
        return "possible"
    for values in assignments(causes):
        if feasible(values, constraints) and all(
                g.value(c[0]["source"], values) != (c[0]["kind"] == "negated") for c in conditions):
            return "yes"
    return "no"


def rule_dependencies(graph, constraints=(), checkers=CHECKERS, max_causes=12):
    g = Graph(graph)
    rules = g.of_kind("rule")
    writes = [e for e in g.edges if e["kind"] == "writes" and e["source"] in rules]
    reads = [e for e in g.edges if e["kind"] == "reads"]
    triggers = []
    for a in rules:
        for b in rules:
            shared = [x for x in g.order if any(w["source"] == a and w["target"] == x for w in writes)
                      and any(r["source"] == x and r["target"] == b for r in reads)]
            if shared:
                triggers.append({"from": a, "to": b, "attributes": shared})
    next_ = {r: {t["to"] for t in triggers if t["from"] == r} for r in rules}

    def reach(start):
        seen, todo = set(), list(next_[start])
        while todo:
            r = todo.pop()
            if r not in seen:
                seen.add(r)
                todo += next_[r]
        return seen

    reached = {r: reach(r) for r in rules}
    findings, done = [], set()
    attributes = [x for x in g.order if any(w["target"] == x for w in writes)]
    for x in attributes:
        writers = [r for r in rules if any(w["source"] == r and w["target"] == x for w in writes)]
        pairs = {"yes": [], "possible": []}
        for a, b in itertools.combinations(writers, 2):
            verdict = overlap(g, a, b, constraints, max_causes)
            if verdict != "no":
                pairs[verdict].append([a, b])
        for verdict in ("yes", "possible"):
            if pairs[verdict]:
                involved = {r for p in pairs[verdict] for r in p}
                finding = {"kind": "conflict", "elements": [x] + [w["id"] for w in writes if w["target"] == x and w["source"] in involved],
                           "pairs": pairs[verdict]}
                if verdict == "possible":
                    finding["possible"] = True
                findings.append(finding)
    for x in attributes:
        if not any(r["source"] == x and g.nodes[r["target"]]["kind"] in checkers for r in reads):
            findings.append({"kind": "unchecked", "elements": [x]})
    for r in rules:
        if r in done or r not in reached[r]:
            continue
        cycle = [s for s in rules if s in reached[r] and r in reached[s]]
        done |= set(cycle)
        written = {w["target"] for w in writes if w["source"] in cycle}
        read = {e["source"] for e in reads if e["target"] in cycle}
        edges = [e["id"] for e in g.edges
                 if (e["kind"] == "writes" and e["source"] in cycle and e["target"] in read)
                 or (e["kind"] == "reads" and e["target"] in cycle and e["source"] in written)]
        findings.append({"kind": "cycle", "elements": cycle + edges})
    return {"triggers": triggers, "findings": findings}


def random_rules(seed):
    """Rules over a few attributes and causes: parallel edges, self-triggers, conditions on some rules, an invariant."""
    r = random.Random(seed)
    causes = [f"C{i}" for i in range(1, 4)]
    gates = [("G1", "AND"), ("G2", "OR"), ("N1", "NOT")]
    rules = [f"R{i}" for i in range(1, r.randint(3, 6) + 1)]
    fields = [f"f{i}" for i in range(1, r.randint(2, 5) + 1)]
    nodes = [node(c, "cause") for c in causes] + [node(i, "gate", op) for i, op in gates]
    nodes += [node(x, "rule") for x in rules] + [node(x, "field") for x in fields] + [node("I1", "invariant")]
    edges = []

    def add(kind, source, target):
        edges.append(edge(len(edges), kind, source, target))

    for gate, op in gates:
        for c in r.sample(causes, 1 if op == "NOT" else 2):
            add(r.choice(["flow", "negated"]), c, gate)
    for rule in rules:
        for x in r.sample(fields, r.randint(0, 2)):
            add("reads", x, rule)
        for x in r.sample(fields, r.randint(1, 2)):
            add("writes", rule, x)
            if r.random() < 0.15:
                add("writes", rule, x)
        if r.random() < 0.6:
            add(r.choice(["flow", "negated"]), r.choice(causes + [g for g, _ in gates]), rule)
    for x in r.sample(fields, 1):
        add("reads", x, "I1")
    return {"nodes": nodes, "edges": edges}


def random_table(seed):
    """A cause-effect graph: gates over causes and earlier gates, effects set and cleared."""
    r = random.Random(seed)
    causes = [f"C{i}" for i in range(1, r.randint(2, 4) + 1)]
    gates, edges = [], []

    def add(kind, source, target):
        edges.append(edge(len(edges), kind, source, target))

    for i in range(1, r.randint(2, 5) + 1):
        op = r.choice(["AND", "OR", "NOT"])
        for s in r.sample(causes + [g for g, _ in gates], 1 if op == "NOT" else 2):
            add(r.choice(["flow", "flow", "negated"]), s, f"G{i}")
        gates.append((f"G{i}", op))
    effects = [f"E{i}" for i in range(1, r.randint(1, 3) + 1)]
    for e in effects:
        for _ in range(r.randint(1, 2)):
            add(r.choice(["flow", "flow", "negated", "clears"]), r.choice(causes + [g for g, _ in gates]), e)
    nodes = [node(c, "cause") for c in causes] + [node(g, "gate", op) for g, op in gates] + [node(e, "effect") for e in effects]
    constraints = []
    if r.random() < 0.6:
        constraints.append({"type": r.choice("EIOR"), "members": r.sample(causes, 2)})
    return {"nodes": nodes, "edges": edges}, constraints


def cases():
    out = []
    for seed in range(1, 41):
        graph = random_rules(seed)
        constraints = [{"type": "E", "members": ["C1", "C2"]}] if seed % 3 == 0 else []
        out.append({"name": f"rules-{seed}", "op": "rules", "graph": graph, "constraints": constraints,
                    "expected": rule_dependencies(graph, constraints)})
    for seed in range(1, 31):
        graph, constraints = random_table(seed)
        out.append({"name": f"table-{seed}", "op": "table", "graph": graph, "constraints": constraints,
                    "expected": decision_table(graph, constraints)})
        effect = next(n["id"] for n in graph["nodes"] if n["kind"] == "effect")
        out.append({"name": f"reduced-{seed}", "op": "table", "graph": graph, "constraints": constraints, "effect": effect,
                    "expected": decision_table(graph, constraints, effect)})
    return out


def check_hand():
    """The oracle against the answers written by hand."""
    failures = []
    for case in json.load(open(HAND)):
        graph = case.get("graph") or json.load(open(os.path.join(HERE, case["graphFile"])))
        if case["op"] == "rules":
            got = rule_dependencies(graph, case.get("constraints", []), tuple(case.get("checkers", CHECKERS)))["findings"]
        else:
            got = decision_table(graph, case.get("constraints", []), case.get("effect"))["findings"]
        if got != case["findings"]:
            failures.append(f"{case['name']}: expected {case['findings']}, the oracle says {got}")
    return failures


def text():
    return "[\n" + ",\n".join(json.dumps(c, separators=(",", ":"), sort_keys=True) for c in cases()) + "\n]\n"


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--write", action="store_true")
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    if args.write:
        open(CASES, "w").write(text())
    failures = check_hand()
    if args.check and open(CASES).read() != text():
        failures.append("cases.json differs from the oracle: run --write")
    for f in failures:
        print(f, file=sys.stderr)
    sys.exit(1 if failures else 0)


if __name__ == "__main__":
    main()
