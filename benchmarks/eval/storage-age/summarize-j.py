#!/usr/bin/env python3
"""Markdown tables of schema J lines of a results file (run-j.mjs). Usage: summarize-j.py FILE.jsonl [SIZE ...]
Lines of other schemas (R, G from run.mjs) are used for the comparison columns where present."""
import json, sys
from collections import defaultdict

path = sys.argv[1]
rows = [json.loads(l) for l in open(path) if l.strip()]
sizes = sorted({r['nodes'] for r in rows if r.get('schema') == 'J'})
if len(sys.argv) > 2:
    sizes = [int(x) for x in sys.argv[2:]]


def f(x, d=2):
    if x is None:
        return '-'
    if isinstance(x, float):
        return f'{x:,.{d}f}'
    return f'{x:,}' if isinstance(x, int) else str(x)


def med(s, key='median'):
    return None if not s else s.get(key)


def table(head, body):
    out = ['| ' + ' | '.join(head) + ' |', '|' + '---|' * len(head)]
    out += ['| ' + ' | '.join(str(c) for c in r) + ' |' for r in body]
    return '\n'.join(out)


def mb(b):
    return None if b is None else round(b / 1048576, 1)


for n in sizes:
    J = [r for r in rows if r.get('nodes') == n and (r.get('schema') == 'J' or r['metric'] == 'scope-R-reference')]
    O = [r for r in rows if r.get('nodes') == n and r.get('schema') != 'J' and r['metric'] != 'scope-R-reference']
    print(f'\n### {n:,} nodes (schema J)\n')
    ld = [r['loadavg'][0] for r in J]
    print(f'1-minute load average during this series (min / median / max of the lines): {min(ld)} / {sorted(ld)[len(ld)//2]} / {max(ld)}\n')
    L = [r for r in J if r['metric'] == 'load']
    if L:
        l = L[0]
        print('Load (ms; sizes in MB)\n')
        print(table(['schema', 'copy entities', 'copy relationships', 'indexes', 'vacuum analyze', 'total', 'database MB', 'tables MB', 'indexes MB'],
                    [['J', f(l['copyNodesMs'], 0), f(l['copyEdgesMs'], 0), f(l['indexMs'], 0), f(l['vacuumMs'], 0), f(l['totalMs'], 0), mb(l['dbBytes']), mb(l['tableBytes']), mb(l['indexBytes'])]]
                    + [[o['schema'], f(o.get('copyNodesMs'), 0), f(o.get('copyEdgesMs'), 0), f(o.get('indexMs'), 0), f(o.get('vacuumMs'), 0), f(o.get('totalMs'), 0), mb(o.get('dbBytes')), mb(o.get('tableBytes')), mb(o.get('indexBytes'))]
                       for o in O if o['metric'] == 'load' and o['nodes'] == n]))
        print('\nIndex sizes of J (MB) and build times (ms): ' + ', '.join(f"{k} {mb(v)} MB / {f(l['indexBuildMs'].get(k), 0)}" for k, v in l['indexBytesBy'].items()))
        print()

    # scope
    print('1. loadScope (24 seeds; median of the second pass, ms; `seeds/passes` where the series was shortened)\n')
    body = []
    base = {r['k']: r for r in J if r['metric'] == 'scope' and r.get('variant') == 'base'}
    ref = {r['k']: r for r in J if r['metric'] == 'scope-R-reference'}
    for k in (1, 2, 3):
        if k in ref:
            body.append(['R (reference, same run)', '-', '-', '', k, f(med(ref[k].get('warm'))), f(med(ref[k].get('rows'))), f(med(ref[k].get('members')))])
    scopes = defaultdict(dict)
    for r in J:
        if r['metric'] == 'scope' and r.get('variant') == 'base':
            scopes[(0, 0, 'tables', r.get('form', 'in'))][r['k']] = r
        if r['metric'] == 'scope' and r.get('variant') == 'overlay':
            scopes[(r['depth'], r['pct'], r['style'], r.get('form', 'in'))][r['k']] = r
    for (depth, pct, style, form), ks in sorted(scopes.items(), key=lambda x: ({'lateral': 0, 'in': 1}[x[0][3]], {'tables': 0, 'lookup': 1, 'distinct': 2}[x[0][2]], x[0][0], x[0][1])):
        for k in (1, 2, 3):
            r = ks.get(k)
            if not r:
                continue
            w = r.get('warm') or r.get('first')
            note = '' if r.get('status') == 'ok' and r['seeds'] == 24 and r['passes'] == 2 else f" ({r.get('seeds')}/{r.get('passes')})"
            body.append([f'J {style} ({form} form)' if style == 'tables' else f'J overlay {style} ({form} form)', depth if style != 'tables' else '-', f'{pct} %' if style != 'tables' else '-', '', k, (f(med(w)) + note) if r.get('status') == 'ok' else 'failed', f(med(r.get('rows'))), f(med(r.get('members')))])
    print(table(['store', 'chain depth', 'overlay size', '', 'k', 'median ms', 'rows median', 'members'], body))
    ag = [r for r in J if r['metric'] == 'scope-agreement']
    bad = [r for r in ag if r['differing']]
    print(f"\nAgreement (per-seed counts of members, edges, open ends, stubs, boundary): {len(ag)} comparisons ({sum(r['compared'] for r in ag)} seed counts), differing: {sum(r['differing'] for r in ag)}."
          f" J base against R; each overlay read against the same query on its materialised snapshot (size 0 against the base).")
    if bad:
        print('Differing: ' + str([(r['k'], r.get('depth'), r.get('pct'), r.get('style'), r['differing']) for r in bad]))

    # blocks
    print('\n2. loadBlocks (7 sets per size, median ms of the second pass)\n')
    body = []
    for r in J:
        if r['metric'] == 'blocks':
            if r.get('variant') == 'base':
                body.append([f"J base ({r.get('form', 'in')} form)", '-', '-', '-', r['ids'], f(med(r.get('warm'))), f(r.get('rowsMedian')), r.get('sameRowsAsR')])
            else:
                body.append([f"J overlay {r['style']} ({r.get('form', 'in')} form)", r['depth'], f"{r['pct']} %", '', r['ids'], f(med(r.get('warm'))), f(r.get('rowsMedian')), r.get('sameRowsAsSnapshot')])
    print(table(['store', 'depth', 'overlay', '', 'ids', 'median ms', 'rows', 'rows equal R / snapshot'], body))

    # materialise
    print('\n3a. Materialisation of an overlay into a new snapshot (ms)\n')
    body = []
    for r in J:
        if r['metric'] == 'materialise':
            body.append([r['depth'], f"{r['pct']} %", r['style'], 'yes' if r['withIndexes'] else 'no', f(r['ctasEntityMs'], 0), f(r['ctasRelationshipMs'], 0), f(r.get('indexMs'), 0), f(r.get('totalMs', r['ctasMs']), 0), f(r['entities']), f(r['relationships']), mb(r['bytes'])])
    print(table(['depth', 'overlay', 'merge style', 'PK and indexes built', 'CTAS entities', 'CTAS relationships', 'indexes + analyze', 'total', 'entities', 'relationships', 'MB'], body))

    # commit
    print('\n3b. commit into an overlay (one transaction; ms = client wall time of the three round trips)\n')
    body = []
    for r in J:
        if r['metric'] == 'commit':
            row = r.get('row') or {}
            body.append([r.get('form', 'any-array'), r['depth'], f"{r['pct']} %", r['size'], r['elements'], f(row.get('change_rows')), f(row.get('overlay_entity_rows', 0) + row.get('overlay_relationship_rows', 0)) if row else '-', 'ok' if r['ok'] else r.get('reason'), f(r['ms'], 1), f(r.get('beginMs'), 1), f(r.get('dataMs'), 1), f(r.get('commitMs'), 1), f((r.get('bytes') or 0) / 1024, 0), f((r.get('walBytes') or 0) / 1024, 0)])
    print(table(['read form of the set and removal', 'depth', 'base overlay', 'size', 'elements', 'change rows', 'overlay rows', 'result', 'total ms', 'begin + rev', 'data', 'commit', 'change KB', 'WAL KB'], body))
    print('\nRepeats (20 commits each, whole-graph universe): median [p90] ms\n')
    body = [[r.get('form', 'any-array'), r['depth'], f"{r['pct']} %", r['size'], r['runs'], f(med(r['total'])), f(r['total']['p90']), f(med(r['data'])), f(med(r['walBytes']) / 1024, 0)] for r in J if r['metric'] == 'commit-repeat']
    print(table(['form', 'depth', 'base overlay', 'size', 'runs', 'total median', 'p90', 'data median', 'WAL KB median'], body))
    ck = [r for r in J if r['metric'] == 'commit-check']
    print(f"\nCounts through the merged view after each commit equal the expected counts: {sum(1 for r in ck if r['agrees'])} of {len(ck)} (both series).")
    for r in J:
        if r['metric'] in ('conflict', 'atomicity'):
            print(f"- {r['metric']} ({r.get('form', 'any-array')} form, depth {r['depth']}): " + (f"result {r['result']}, median {f(med(r['runs']))} ms, " if r['metric'] == 'conflict' else f"error `{r['error']}`, {f(r['ms'], 0)} ms, ") + f"store unchanged: {r['unchanged']}")

    # feed
    print('\n4. storeChangesSince: the change table against the overlay rows (read of the commit just made; median ms of 5 warm reads)\n')
    body = [[r.get('form', 'any-array'), r['depth'], r['size'], r['source'], f(r['rows']), f(r['bytes'] / 1024, 0), f(r['firstMs']), f(med(r['warm']))] for r in J if r['metric'] == 'feed']
    print(table(['form', 'depth', 'size', 'source', 'rows', 'KB', 'first ms', 'median ms'], body))
    print('\nThe whole overlay as a feed from the base (all rows of the chain), and the newest row per element across the chain:\n')
    body = []
    for r in J:
        if r['metric'] in ('feed-all', 'feed-coalesced'):
            body.append([r['depth'], f"{r['pct']} %", 'newest per element' if r['metric'] == 'feed-coalesced' else 'all rows', f(r['rows']), f(med(r['warm']))])
    print(table(['depth', 'overlay', 'read', 'rows', 'median ms'], body))

    # filters
    print('\n5. Property filters on jsonb (#539; median ms of 7 runs, count)\n')
    exp = [r for r in J if r['metric'] == 'filter-expect']
    if exp:
        print(f"since = {exp[0]['x']} matches {exp[0]['eq']:,} of {exp[0]['edges']:,} relationships; since > {exp[0]['y']} matches {exp[0]['range']:,}.\n")
    body = []
    for r in J:
        if r['metric'] == 'filter' and r.get('where') != 'snapshot' and r.get('status') != 'failed':
            where = r['where'] + (f" (overlay depth {r['depth']}, {r['pct']} %)" if r.get('depth') else '')
            body.append([where, r['case'] + (' (GIN off)' if r.get('noGin') else ''), 'yes' if r.get('exprIndex') else 'no', f(r['count']), f(r['median'], 2), r['usesIndex'] if r.get('usesIndex') is not None else '-'])
    print(table(['where', 'case', 'btree expression index present', 'count', 'median ms', 'plan uses an index'], body))
    fi = [r for r in J if r['metric'] == 'filter-index']
    for r in fi:
        print(f"\nIndex {r['index']}: build {f(r['buildMs'], 0)} ms, {mb(r['bytes'])} MB.")
    fc = [r for r in J if r['metric'] == 'filter-check']
    print(f"\nCounts through the overlay equal those of the materialised snapshot: {sum(1 for r in fc if r['agrees'])} of {len(fc)}.")

    # parent
    print('\n6. Parent containment: a column against props->>\'parentId\' (children of 100 parents, 9 children each; median ms of 7)\n')
    body = [[r['case'], r['rows'], f(r['median'], 2)] for r in J if r['metric'] == 'parent']
    print(table(['case', 'rows', 'median ms'], body))
    pb = [r for r in J if r['metric'] == 'parent-build']
    if pb:
        p = pb[0]
        print(f"\nIndex sizes: btree on the column {mb(p['entity_p_parentBytes'])} MB, btree on the expression {mb(p['entity_p_parentidBytes'])} MB, GIN jsonb_path_ops {mb(p['entity_p_propsBytes'])} MB; table with the extra key {mb(p['tableBytes'])} MB.")

    # variants
    print('\n7. Overlay storage and chain resolution\n')
    body = [[r['depth'], f"{r['pct']} %", r['rows']['entities'], r['rows']['relationships'], mb(r['overlayBytes']), f(med(r['chainResolveMs']), 2)] for r in J if r['metric'] == 'variant']
    print(table(['depth', 'overlay', 'entity rows', 'relationship rows', 'overlay tables + indexes MB (growth)', 'chain resolve median ms'], body))
    s = [r for r in J if r['metric'] == 'sizes']
    if s:
        s = s[0]
        print('\nEnd sizes (MB): database ' + str(mb(s['J'])) + '; ' + ', '.join(f"{k} table {mb(v['table'])} + indexes {mb(v['indexes'])} ({v['rows']:,} rows)" for k, v in s['tables'].items()))
        print('\nComparison rows (R, G) of the same series, MB:')
        for o in O:
            if o['metric'] == 'load':
                print(f"- {o['schema']}: tables {mb(o.get('tableBytes'))}, indexes {mb(o.get('indexBytes'))}, database {mb(o.get('dbBytes'))}")
