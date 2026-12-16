import json, os, subprocess, sys
bin_, req_dir, names = sys.argv[1], sys.argv[2], sys.argv[3:]
for n in names:
    r = json.load(open(f'{req_dir}/{n}.json'))
    r['timings'] = True
    best = None
    for _ in range(2):
        out = subprocess.run([bin_], input=json.dumps(r).encode(), capture_output=True).stdout
        t = json.loads(out)['timings']
        if best is None or t['total'] < best['total']:
            best = t
    keep = {k: round(v) for k, v in best.items() if v >= 1}
    print(n, keep, 'unaccounted-in-total', round(best['total'] - best['layout']), 'layout-minus-parts', round(best['layout'] - sum(v for k, v in best.items() if k not in ('layout', 'total'))))
