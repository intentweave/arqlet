import json,sys,collections
rows=[json.loads(l) for l in open(sys.argv[1])]
g=collections.OrderedDict()
for r in rows: g.setdefault((r['input'],r['threads']),[]).append(r)
print("input threads | instr e9 (min) | real s (min/max) | user s min | rss MB | hashes | layout/stress/sep/placement/repair/port/routing ms (min)")
for (i,t),rs in g.items():
    if rs[0].get('timedOut'): print(i,t,'TIMEOUT',rs[0]['timeoutS']); continue
    if not rs[0].get('ok'): print(i,t,'ERR',str(rs[0].get('error'))[:100]); continue
    mn=lambda k:min(r['ms'].get(k,0) for r in rs)
    print(i,t,len(rs),'%.2f'%(min(r['instr'] for r in rs)/1e9),'%.2f/%.2f'%(min(r['real'] for r in rs),max(r['real'] for r in rs)),min(r['user'] for r in rs),round(rs[0]['maxrss']/1e6),sorted(set(r['hash'] for r in rs)),*['%.0f'%mn(k) for k in ['layout','organicStress','separation','placement','repair','portResolution','routing','total']])
