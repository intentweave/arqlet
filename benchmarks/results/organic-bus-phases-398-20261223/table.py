import json,sys
# python3 table.py rows.jsonl : one line per (input, variant): instr e9, phases ms, quality
keys=['layout','organicStress','separation','placement','repair','portResolution','routing','buses']
print('input | variant | instr e9 | load | layout | stress | sep | place | repair | ports | routing | buses | o | h | x | b | area')
for l in open(sys.argv[1]):
    r=json.loads(l)
    if 'error' in r: print(r['name'],r['variant'],'ERR',r['error']); continue
    ms=r['ms']; g=lambda k:ms.get(k,0)
    print(r['name'],r['variant'],'%.2f'%(r['instr']/1e9),r['load'],*[g(k) for k in keys],r['overlaps'],r['hits'],r['crossings'],r['bends'],r['area'],sep=' | ')
