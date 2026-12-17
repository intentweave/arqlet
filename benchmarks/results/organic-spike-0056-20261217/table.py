"""python3 -I table.py DIR METHOD...: one row per organic view, the instructions (e9) and the scores of each method.

DIR holds sc-<method>.jsonl (score2.mjs of the stress record) and <method>/instr.txt (corpus.sh) for each METHOD.
Cell: instructions e9, geometry issues g, overlaps o, line-node hits h, crossings x, bends b, area per node box a.
Only the `imp-` and `org-` views have organic areas.
"""
import json
import sys

root = sys.argv[1]
methods = sys.argv[2:]


def load(m):
    rows, instr = {}, {}
    for line in open(f"{root}/sc-{m}.jsonl"):
        j = json.loads(line)
        rows[j["name"]] = j
    for line in open(f"{root}/{m}/instr.txt"):
        a = line.split()
        if len(a) == 2:
            instr[a[0]] = int(a[1])
    return rows, instr


data = {m: load(m) for m in methods}
names = sorted(n for n in data[methods[0]][0] if n.startswith(("imp-", "org-")))


def cell(m, n):
    rows, instr = data[m]
    x = rows.get(n, {})
    if "error" in x:
        return "ERR"
    return (
        f"{instr[n] / 1e9:.2f} g{x['geom']} o{x['overlaps']} h{x['hits']} "
        f"x{x['crossings']} b{x['bends']} a{x['area']}"
    )


print("view | " + " | ".join(methods))
for n in names:
    print(n + " | " + " | ".join(cell(m, n) for m in methods))
