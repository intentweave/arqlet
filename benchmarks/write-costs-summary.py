#!/usr/bin/env python3
"""Provisional (#859): a table from the JSONL that `crates/runtime/examples/write_costs.rs` writes (through `benchmarks/idle-sweep-019.sh`).

    python3 benchmarks/write-costs-summary.py write-costs.jsonl [full-passes.jsonl ...]

Per nodes, case and form: the median over repetitions of wall time (ms) and instructions retired (millions), the `memory` total after
the case (MB), and whether the answer equals the flat form's (`answerHash`, `stateHash` of the same case, byte comparison of the
answer with its volatile fields left out). A case a form refuses is shown as "not supported: <error>". Maximum resident set size comes
from the `process` lines, per nodes, form and group.
"""
import json
import statistics
import sys
from collections import defaultdict

rows = []
for path in sys.argv[1:]:
    with open(path) as f:
        rows += [json.loads(line) for line in f if line.strip()]
cases = [r for r in rows if r.get("measure") == "case"]
processes = [r for r in rows if r.get("measure") == "process"]
order = ["import", "small_add", "small_change", "small_remove", "large_add", "large_change", "large_remove",
         "full_nodes_query_cold", "full_nodes_query_warm", "full_edges_query_cold", "full_edges_query_warm",
         "export_rows_first_page", "export_rows_all_pages", "diff_rows_after_small_patch"]
forms = ["flat", "chunked", "compact"]
by = defaultdict(list)
for r in cases:
    by[(r["nodes"], r["case"], r["form"])].append(r)


def med(rs, key):
    v = [r[key] for r in rs if key in r and r[key] is not None]
    return statistics.median(v) if v else None


def fmt(x, scale=1.0, digits=1):
    return "-" if x is None else f"{x / scale:,.{digits}f}"


print("| nodes | case | form | wall ms | Minstr | held MB | same answer as flat | reps |")
print("|--:|---|---|--:|--:|--:|---|--:|")
for nodes in sorted({k[0] for k in by}):
    for case in order:
        flat = by.get((nodes, case, "flat"), [])
        flat_hashes = {(r.get("answerHash"), r.get("stateHash")) for r in flat if r.get("supported")}
        for form in forms:
            rs = by.get((nodes, case, form), [])
            if not rs:
                continue
            ok = [r for r in rs if r.get("supported")]
            if not ok:
                err = rs[0].get("refusalError") or rs[0].get("refusal") or "refused"
                print(f"| {nodes} | {case} | {form} | not supported: {err} | | | | {len(rs)} |")
                continue
            hashes = {(r.get("answerHash"), r.get("stateHash")) for r in ok}
            if case == "import":
                same = "(n/a: the answer names the form)"
            elif form == "flat":
                same = "(reference)"
            elif len(hashes) > 1:
                same = "NO (varies between reps)"
            elif not flat_hashes:
                same = "no flat answer"
            else:
                same = "yes" if hashes == flat_hashes else "NO"
            print(f"| {nodes} | {case} | {form} | {fmt(med(ok, 'wallMs'), 1, 2)} | {fmt(med(ok, 'instructions'), 1e6, 1)} | "
                  f"{fmt(med(ok, 'heldBytes'), 1e6, 1)} | {same} | {len(ok)} |")
print()
print("| nodes | form | group | max RSS MB | peak footprint MB | instructions retired (G) | reps |")
print("|--:|---|---|--:|--:|--:|--:|")
groups = defaultdict(list)
for p in processes:
    groups[(p["nodes"], p["form"], p["group"])].append(p)
for (nodes, form, group), ps in sorted(groups.items()):
    print(f"| {nodes} | {form} | {group} | {fmt(med(ps, 'maxRssBytes'), 1e6)} | {fmt(med(ps, 'peakFootprintBytes'), 1e6)} | "
          f"{fmt(med(ps, 'instructionsRetired'), 1e9, 2)} | {len(ps)} |")
