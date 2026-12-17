#!/usr/bin/env python3
"""Fits and checks the count-based import estimate (#912) on the rows of `import_sweep.py`.

    python3 benchmarks/memory-estimate/fit_import.py ROWS.jsonl [--table]

The model is `bytes = base + nodes * A + edges * B + (nodes + edges) * meanIdBytes * C`, fitted by least squares on the relative error
(each row weighs the same, whatever its size), separately for `residentBytes` and `peakBytes`. It prints the coefficients,
the ratio estimate / measured per row, and the range over all rows. With `--table` it prints the rows as a markdown table.
Standard library only.
"""
import json
import sys

FEATURES = [
    lambda r: 1,
    lambda r: r["nodes"],
    lambda r: r["edges"],
    lambda r: (r["nodes"] + r["edges"]) * r["meanIdBytes"],
]


def solve(a, b):
    """Normal equations by Gauss-Jordan elimination."""
    n = len(a[0])
    m = [[sum(r[i] * r[j] for r in a) for j in range(n)] + [sum(r[i] * y for r, y in zip(a, b))] for i in range(n)]
    for i in range(n):
        p = max(range(i, n), key=lambda k: abs(m[k][i]))
        m[i], m[p] = m[p], m[i]
        for k in range(n):
            if k != i:
                f = m[k][i] / m[i][i]
                m[k] = [x - f * y for x, y in zip(m[k], m[i])]
    return [m[i][n] / m[i][i] for i in range(n)]


def fit(rows, key):
    a = [[f(r) / r[key] for f in FEATURES] for r in rows]
    return solve(a, [1.0] * len(rows))


def estimate(c, r):
    return sum(f(r) * x for f, x in zip(FEATURES, c))


if __name__ == "__main__":
    rows = [json.loads(l) for l in open(sys.argv[1])]
    fits = {key: fit(rows, key) for key in ("residentBytes", "peakBytes")}
    for key, c in fits.items():
        ratios = [estimate(c, r) / r[key] for r in rows]
        print(f"{key}: base {c[0]:.0f}, nodes {c[1]:.2f}, edges {c[2]:.2f}, (nodes+edges)*meanIdBytes {c[3]:.2f}; "
              f"measured/estimate {1 / max(ratios):.2f} to {1 / min(ratios):.2f}")
    if "--table" in sys.argv:
        print("| graph | nodes | edges | mean id | resident MB | est/meas | peak MB | est/meas |")
        print("|---|---|---|---|---|---|---|---|")
        for r in rows:
            cells = [r["file"].removesuffix(".json"), r["nodes"], r["edges"], r["meanIdBytes"]]
            for key in ("residentBytes", "peakBytes"):
                cells += [f"{r[key] / 1e6:.3f}", f"{estimate(fits[key], r) / r[key]:.2f}"]
            print("| " + " | ".join(str(x) for x in cells) + " |")
