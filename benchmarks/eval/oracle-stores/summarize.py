#!/usr/bin/env python3
"""Markdown tables from the jsonl of run.mjs. Usage: summarize.py RESULTS.jsonl"""
import json, sys, collections

rows = [json.loads(l) for l in open(sys.argv[1])]
STORES = ['arqlet', 'sqlite', 'ladybug', 'grafeo', 'duckdb', 'duckpgq', 'graphqlite', 'relate', 'none']
sizes = sorted({r['nodes'] for r in rows})
CASES = ['point', 'hop1', 'hop2', 'hop3', 'typed2', 'scan-filter', 'agg-node-kind', 'agg-edge-kind', 'agg-degree-top']


def label(s):
    return s + ' (no index)' if s in ('duckdb', 'duckpgq') else s


def pick(n, store, run, metric):
    return [r for r in rows if r['nodes'] == n and r['store'] == store and r['run'] == run and r['metric'] == metric]


def f(x, d=2):
    if x is None:
        return '-'
    if x >= 100:
        return f'{x:,.0f}'
    return f'{x:.{d}f}'


for n in sizes:
    print(f'\n### {n:,} nodes\n')
    present = [s for s in STORES if any(r['store'] == s and r['nodes'] == n for r in rows)]
    loads = {s: (pick(n, s, 'mem', 'load') or pick(n, s, 'full', 'load') or [None])[0] for s in present}
    mems = {s: (pick(n, s, 'mem', 'memory') or [None])[0] for s in present}
    ctrl = mems.get('none')
    print('Cold start and memory (memory run: load, then collect garbage, then read the resident size)\n')
    print('| store | load ms | disk MB | process RSS MB | RSS minus control MB | store child RSS MB | Arqlet heap MB |')
    print('|---|---|---|---|---|---|---|')
    for s in present:
        if s == 'none':
            continue
        l, m = loads[s], mems[s]
        if not l:
            print(f'| {label(s)} | no load line (failed or timed out) | | | | | |')
            continue
        disk = l.get('diskBytes')
        rss = (m or l).get('rssMB')
        delta = rss - ctrl['rssMB'] if ctrl and rss else None
        print(f"| {label(s)} | {f(l['loadMs'])} | {f(disk / 1048576) if disk else '-'} | {f(rss)} | {f(delta)} | {f((m or l).get('storeProcessRssMB'))} | {f((m or {}).get('arqletHeapMB'))} |")
    ref = {r['id']: r.get('resultHash') for r in pick(n, 'arqlet', 'full', 'case')}
    print('\nQuery latency, median ms (7 runs after one first run; seeded cases rotate over 7 seed nodes). `!` = result hash differs from Arqlet, `x` = not run or failed\n')
    print('| case | ' + ' | '.join(label(s) for s in present if s != 'none') + ' |')
    print('|---|' + '---|' * len([s for s in present if s != 'none']))
    for c in CASES:
        cells = []
        for s in present:
            if s == 'none':
                continue
            cr = [r for r in pick(n, s, 'full', 'case') if r['id'] == c]
            if not cr or cr[0]['status'] != 'ok':
                cells.append('x')
                continue
            r = cr[0]
            mark = '' if r['resultHash'] == ref.get(c) else '!'
            cells.append(f"{f(r['median'], 3)}{mark}")
        print(f'| {c} | ' + ' | '.join(cells) + ' |')
    print('\nRead-through expand, median ms over 5 seeds: store / hand-over / Arqlet layout / total (context size nodes/edges)\n')
    print('| store | k=1 | k=2 | k=3 | k=5 |')
    print('|---|---|---|---|---|')
    for s in present:
        if s == 'none':
            continue
        cells = []
        for k in (1, 2, 3, 5):
            e = [r for r in pick(n, s, 'full', 'expand') if r['k'] == k]
            if not e:
                cells.append('x')
                continue
            e = e[0]
            cells.append(f"{f(e['storePart']['median'])} / {f(e['handOverPart']['median'], 3)} / {f(e['layoutPart']['median'])} / **{f(e['totalPart']['median'])}** ({e['ctxNodesMedian']:.0f}/{e['ctxEdgesMedian']:.0f})")
        print(f'| {label(s)} | ' + ' | '.join(cells) + ' |')
    print('\nWrite-through, median ms per write (10 to 20 writes per type). B/C: store commit + describe (queryWrite apply:false) + apply (change, scene) = total. A: in-engine write on the whole-graph session (bounded 400-node view returned)\n')
    print('| store | write | commit | describe | apply | total |')
    print('|---|---|---|---|---|---|')
    for s in present:
        if s == 'none':
            continue
        for t in ('addNode', 'addEdge', 'setProp', 'deleteEdge'):
            w = [r for r in pick(n, s, 'full', 'write') if r['type'] == t]
            if not w or not w[0].get('total'):
                print(f'| {label(s)} | {t} | x | x | x | x |')
                continue
            w = w[0]
            if 'inEngine' in w:
                print(f"| {label(s)} | {t} | in engine {f(w['inEngine']['median'])} | | | {f(w['total']['median'])} |")
            else:
                print(f"| {label(s)} | {t} | {f(w['commit']['median'], 3)} | {f(w['describe']['median'], 3)} | {f(w['apply']['median'], 3)} | {f(w['total']['median'], 3)} |")
    fails = [r for r in rows if r['nodes'] == n and r['metric'] in ('failure', 'timeout')]
    if fails:
        print('\nFailures and timeouts\n')
        for r in fails:
            print(f"- {r['store']} ({r['run']}): {r['metric']} {r.get('phase', '')} {str(r.get('error', r.get('limitSeconds', '')))[:200]}")
    loads_seen = [r['loadavg'][0] for r in rows if r['nodes'] == n and 'loadavg' in r]
    if loads_seen:
        print(f'\n1-minute load during these lines: min {min(loads_seen):.1f}, max {max(loads_seen):.1f}')
