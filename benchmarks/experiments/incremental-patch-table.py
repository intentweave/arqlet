#!/usr/bin/env python3
"""Table of benchmarks/results/incremental-patch-*.jsonl (written by bus-patch.mjs, labels incremental-on and incremental-off):
per case and patch size, the median time of today's patch (option off), of the incremental patch (on) and of a fresh import
of the patched graph, the path taken, line-node hits, crossings, bends and area of the drawings, and the gate."""
import json, sys
from collections import defaultdict

rows = [json.loads(l) for l in open(sys.argv[1]) if l.strip()]
by = defaultdict(dict)
for r in rows:
    mode = f"small {r['small']}" if r.get('small') else ('partial' if r.get('partial') else 'large')
    key = (mode, r['case'])
    side = 'on' if r['label'].endswith('-on') else 'off'
    by[key][(side, r['request'])] = r

def ms(r):
    return None if not r or r.get('timedOut') or 'totalsMs' not in r else sorted(r['totalsMs'])[(len(r['totalsMs']) - 1) // 2]

def hits(r):
    m = (r or {}).get('metrics') or {}
    return (m.get('lineNodeHits', 0) or 0) + (r.get('tapsThroughBoxes', 0) or 0) if m else None

def mt(r, k):
    return ((r or {}).get('metrics') or {}).get(k)

def path(r):
    d = [x for x in (r or {}).get('diagnostics', []) if x.startswith('incrementalPatch')]
    return d[-1].replace('incrementalPatch: ', '')[:60] if d else '-'

print('| patch | view (units/buses/strategy/style/children/edges) | nodes+edges | fresh ms | today ms | incr ms | incr/fresh | layout / rest, today (ms) | layout / rest, incr (ms) | path | hits before / fresh / today / incr | crossings fresh / incr | bends fresh / incr | area fresh / incr (M) | load |')
print('|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|')
for (mode, case), d in sorted(by.items(), key=lambda kv: (['small 4', 'small 12', 'partial', 'large'].index(kv[0][0]), kv[0][1])):
    fresh, today, inc = d.get(('on', 'fresh')), d.get(('off', 'patch')), d.get(('on', 'patch'))
    f, t, i = ms(fresh), ms(today), ms(inc)
    ratio = f'{i / f:.2f}' if f and i else '-'
    area = lambda r: f"{mt(r, 'area') / 1e6:.1f}" if mt(r, 'area') else '-'
    load = (inc or {}).get('load', ['-'])[0]
    split = lambda r: '-' if not r or 'timingsMs' not in r else f"{round(r['timingsMs']['layout'])} / {round(r['timingsMs']['total'] - r['timingsMs']['layout'])}"
    print(f"| {mode} | {case} | {(inc or {}).get('patchNodes')}+{(inc or {}).get('patchEdges')} | {f} | {t} | {i} | {ratio} | {split(today)} | {split(inc)} | {path(inc)} | {hits(d.get(('on', 'import')))} / {hits(fresh)} / {hits(today)} / {hits(inc)} | {mt(fresh, 'crossings')} / {mt(inc, 'crossings')} | {mt(fresh, 'bends')} / {mt(inc, 'bends')} | {area(fresh)} / {area(inc)} | {load} |")
