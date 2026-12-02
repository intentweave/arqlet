// Seeded randomness for the scenarios: every run of a scenario is a function of its seed.
export function rng(seed) {
  let a = seed >>> 0;
  const next = () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = a;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
  next.int = n => Math.floor(next() * n);
  next.pick = list => list[Math.floor(next() * list.length)];
  next.chance = p => next() < p;
  return next;
}

/** The seeds of a scenario: `E2E_SEED=n` runs that one (to reproduce a failure), else a fixed list. `E2E_LARGE=1` is the large run. */
export const LARGE = process.env.E2E_LARGE === '1';
export const seeds = (defaults = [1, 2, 3]) => (process.env.E2E_SEED ? [Number(process.env.E2E_SEED)] : defaults);
/** Modules of a graph: a few thousand for the regular run, more behind E2E_LARGE. */
export const size = (regular = 6000) => Number(process.env.E2E_MODULES ?? (LARGE ? 50_000 : regular));
