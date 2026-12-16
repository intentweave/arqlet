import json, sys
rows = {}
for l in open('scores-def-scal.jsonl'):
    r = json.loads(l)
    rows[(r['dir'], r['name'])] = r
def instr(d):
    m = {}
    for l in open(d + '/instr.txt'):
        a = l.split()
        if len(a) == 2: m[a[0]] = int(a[1])
    return m
idef, iscal = instr('out-d2'), instr('out-s2')
import filecmp
print('| view | nodes/edges | instr def | instr scal | geom def/scal | routing issues def/scal | hits def/scal | crossings def/scal | bends def/scal | area def/scal |')
print('|---|---|---:|---:|---|---|---|---|---|---|')
same = []
for name in sorted(idef):
    d, s = rows[('out-skip', name)], rows[('out-scal', name)]
    k = ('geom','route','hits','crossings','bends','area')
    if all(d[x]==s[x] for x in k):
        same.append(name); continue
    print(f"| {name} | {d['nodes']}/{d['edges']} | {idef[name]/1e9:.2f}e9 | {iscal[name]/1e9:.2f}e9 | {d['geom']}/{s['geom']} | {d['route']}/{s['route']} | {d['hits']}/{s['hits']} | {d['crossings']}/{s['crossings']} | {d['bends']}/{s['bends']} | {d['area']}/{s['area']} |")
print('identical answers (no organic area):', len(same))
