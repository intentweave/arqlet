import os, math
A = os.environ['TMPDIR'] + '/arqlet-885/'
def load(files):
    d = {}
    for f in files:
        for line in open(f):
            n, i, t = line.split()
            d[n] = (int(i), float(t.replace(',', '.')))
    return d
base = load([A + 'o1/instr.txt', A + 'o2/instr.txt', A + 'o3/instr.txt'])
after = load([A + 'out-5-req/instr.txt'])
mid = load([A + 'out-3-req/instr.txt'])
def slope(d, style, strat):
    xs = [10, 25, 50, 100, 200]
    pts = [(math.log(n), math.log(d[f'{style}-{n}-{strat}'][0])) for n in xs if f'{style}-{n}-{strat}' in d]
    # exponent between 100 and 200 and overall least squares
    n = len(pts); mx = sum(p[0] for p in pts) / n; my = sum(p[1] for p in pts) / n
    b = sum((p[0] - mx) * (p[1] - my) for p in pts) / sum((p[0] - mx) ** 2 for p in pts)
    last = (pts[-1][1] - pts[-2][1]) / (pts[-1][0] - pts[-2][0])
    return b, last
print('| style | buses | strategy | before (1e9 instr) | after (1e9 instr) | factor |')
print('|---|---:|---|---:|---:|---:|')
for style in ['bar', 'lines']:
    for n in [10, 25, 50, 100, 200]:
        for strat in ['layered', 'octilinear', 'organic']:
            k = f'{style}-{n}-{strat}'
            if k in base and k in after:
                print(f'| {style} | {n} | {strat} | {base[k][0]/1e9:.2f} | {after[k][0]/1e9:.2f} | {base[k][0]/after[k][0]:.1f} |')
print()
for style in ['bar', 'lines']:
    for strat in ['layered', 'octilinear', 'organic']:
        print(style, strat, 'before fit/last', [round(x, 2) for x in slope(base, style, strat)], 'after', [round(x, 2) for x in slope(after, style, strat)])
