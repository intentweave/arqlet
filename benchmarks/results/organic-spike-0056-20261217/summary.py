"""python3 -I summary.py DIR: sums and per-view comparison of `def`, `fin-res`, `fin-con` (inputs as for table.py)."""
import json
import sys

root = sys.argv[1]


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


data = {m: load(m) for m in ("def", "fin-res", "fin-con")}
names = sorted(n for n in data["def"][0] if n.startswith(("imp-", "org-")))
for group, sel in (
    ("imports (8)", [n for n in names if n.startswith("imp-")]),
    ("org views (34)", [n for n in names if n.startswith("org-")]),
):
    print(group)
    for m, (r, i) in data.items():
        print(
            f"  {m}: instr {sum(i[n] for n in sel) / 1e9:.1f}e9",
            *(f"{k} {sum(r[n][k] for n in sel)}" for k in ("geom", "overlaps", "hits", "crossings", "bends")),
        )
d = data["def"][0]
for m in ("fin-res", "fin-con"):
    r = data[m][0]
    changed = [n for n in names if any(r[n][k] != d[n][k] for k in ("geom", "hits", "crossings", "bends", "area"))]
    not_worse = [n for n in changed if all(r[n][k] <= d[n][k] for k in ("geom", "hits", "crossings", "bends"))]
    wide = [n for n in changed if r[n]["area"] > 2 * d[n]["area"]]
    print(f"{m}: {len(changed)} of {len(names)} views differ from the default; {len(not_worse)} of those are not worse on geometry issues, hits, crossings and bends; area over 2x the default in {len(wide)}: {wide}")
