#!/usr/bin/env python3
"""python3 table.py rows.jsonl : per view default vs auto, the verdict by the gates, totals. Standard library only.
Order of the gates: error, geometry issues + overlaps + line-node hits (validity), crossings, bends (never traded for area or length).
FAIL = auto is worse than a valid default on crossings or bends, or invalid where the default is valid or auto has more issues."""
import json, sys
rows = [json.loads(l) for l in open(sys.argv[1]) if l.strip()]
by = {}
for r in rows: by.setdefault(r["name"], {})[r["variant"]] = r
fails, tot = [], {"default": [0]*6, "auto": [0]*6}
print("| view | cat | n/e | instr e9 d/a | g/o/h default | g/o/h auto | x default | x auto | b default | b auto | area d/a | same geometry | verdict |")
print("|---|---|---|---|---|---|---:|---:|---:|---:|---|---|---|")
for name, v in by.items():
    d, a = v.get("default"), v.get("auto")
    if not d or not a or "error" in d or "error" in a:
        print(f"| {name} | | | | error | | | | | | | | FAIL (error {d and d.get('error')} / {a and a.get('error')}) |"); fails.append((name, "error")); continue
    inv = lambda r: r["geom"] + r["overlaps"] + r["hits"]
    why = []
    if inv(a) > inv(d) or (inv(a) > 0 and inv(d) == 0): why.append(f"validity {inv(d)}->{inv(a)}")
    elif inv(d) == 0:  # valid default: crossings, then bends
        if a["crossings"] > d["crossings"]: why.append(f"crossings {d['crossings']}->{a['crossings']} (+{100*(a['crossings']/max(d['crossings'],1)-1):.1f}%)")
        if a["bends"] > d["bends"]: why.append(f"bends {d['bends']}->{a['bends']} (+{100*(a['bends']/max(d['bends'],1)-1):.1f}%)")
    else:  # invalid default: auto valid is a win; if auto is valid no further condition
        if inv(a) == 0: pass
    verdict = "FAIL: " + "; ".join(why) if why else ("identical" if d["geomHash"] == a["geomHash"] else ("better (default invalid)" if inv(d) > 0 else "not worse"))
    if why: fails.append((name, verdict))
    for k, r in (("default", d), ("auto", a)):
        for i, f in enumerate(("instr", "geom", "overlaps", "hits", "crossings", "bends")): tot[k][i] += r[f]
    print(f"| {name} | {d['cat']} | {d['nodes']}/{d['edges']} | {d['instr']/1e9:.2f} / {a['instr']/1e9:.2f} | {d['geom']}/{d['overlaps']}/{d['hits']} | {a['geom']}/{a['overlaps']}/{a['hits']} | {d['crossings']} | {a['crossings']} | {d['bends']} | {a['bends']} | {d['area']} / {a['area']} | {'yes' if d['geomHash']==a['geomHash'] else 'no'} | {verdict} |")
print()
print("| totals | instr e9 | geometry issues | overlaps | hits | crossings | bends |\n|---|---:|---:|---:|---:|---:|---:|")
for k in tot: t = tot[k]; print(f"| {k} | {t[0]/1e9:.1f} | {t[1]} | {t[2]} | {t[3]} | {t[4]} | {t[5]} |")
print(f"\nviews: {len(by)}, failures: {len(fails)}")
for n, w in fails: print(f"- {n}: {w}")
