import json,sys,collections
# python3 totals.py rows-corpus.jsonl : per variant, over the requests that have all three variants: sums and phase shares
rows=[json.loads(l) for l in open(sys.argv[1])]
by=collections.defaultdict(dict)
for r in rows:
    if 'error' not in r: by[r['name']][r['variant']]=r
names=[n for n,v in by.items() if len(v)==3]
groups={'imports(8)':[n for n in names if n.startswith('imp-')],'views(rest)':[n for n in names if not n.startswith('imp-')],'all':names}
keys=['layout','organicStress','separation','repair','portResolution','routing']
for g,ns in groups.items():
    print(g,len(ns))
    for v in ['default','norepair','auto']:
        rs=[by[n][v] for n in ns]
        s=lambda f:sum(f(r) for r in rs)
        ph={k:s(lambda r:r['ms'].get(k,0)) for k in keys}
        print(' ',v,'instr e9 %.1f'%(s(lambda r:r['instr'])/1e9),'geom',s(lambda r:r['geom']),'o',s(lambda r:r['overlaps']),'h',s(lambda r:r['hits']),'x',s(lambda r:r['crossings']),'b',s(lambda r:r['bends']),'ms',ph)
