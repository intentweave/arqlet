// A scenario failure always names its seed (and how to rerun it) and carries the first differing answer.
import assert from 'node:assert/strict';

export async function scenario(name, seed, fn) {
  try {
    return await fn();
  } catch (error) {
    const message = `${name} (seed ${seed}; reproduce: E2E_SEED=${seed} node --test tests/e2e/*.test.mjs): ${error?.message ?? error}`;
    const wrapped = new assert.AssertionError({message, actual: error?.actual, expected: error?.expected, operator: error?.operator});
    wrapped.cause = error;
    throw wrapped;
  }
}

export function ok(answer, what) {
  assert.ok(answer && answer.ok !== false, `${what}: ${answer?.error ?? JSON.stringify(answer)}`);
  return answer;
}
