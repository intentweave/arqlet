import json, os, sys
root = sys.argv[1]
out = sys.argv[2]
os.makedirs(out, exist_ok=True)
names = ['vehicle-buses', 'vehicle-buses-organic', 'vehicle-trunk', 'vehicle-zonal', 'vehicle-metro', 'can-bus', 'metro-map']
for n in names:
    g = json.load(open(f'{root}/benchmarks/datasets/{n}.json'))
    variants = {'': g}
    for st in ['organic', 'octilinear']:
        v = dict(g)
        v['defaultStrategy'] = st
        if st == 'octilinear':
            v['defaultDirection'] = 'auto'
        variants[st + '-'] = v
    for k, v in variants.items():
        req = {'op': 'import', 'graph': v, 'scene': True, 'limit': len(v['nodes'])}
        json.dump(req, open(f'{out}/view-{k}{n}.json', 'w'))
