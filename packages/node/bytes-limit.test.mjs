// Provisional (#614, ADR 0030 addendum): a string answer above V8's limit is refused clearly. The limit is lowered for this process
// (`ARQLET_STRING_LIMIT`, read once when the module starts) so that the case is small; the real limit is 536,870,888.
process.env.ARQLET_STRING_LIMIT = '30000';
const {default: test} = await import('node:test');
const {default: assert} = await import('node:assert/strict');
const {loadEngine, nativeAvailable, nativeLoadError} = await import('./index.js');

const native = nativeAvailable();
if (!native && (process.env.CI || process.env.ARQLET_REQUIRE_NATIVE)) throw nativeLoadError();
const skip = !native && 'no native module';

const graph = n => ({
  nodes: Array.from({length: n}, (_, i) => ({id: `n${i}`, kind: 'fn', label: `n${i} ${'x'.repeat(200)}`})),
  edges: Array.from({length: n - 1}, (_, i) => ({id: `e${i}`, kind: 'calls', source: `n${i}`, target: `n${i + 1}`})),
});

test('an answer above the string limit is refused in the string API and complete through bytes', {skip}, async () => {
  const run = await loadEngine({engine: 'native'});
  const s = await run.openSession();
  const imported = await s.run({op: 'import', graph: graph(200), limit: 1000, scene: false});
  assert.equal(imported.ok, true);
  const refused = await s.run({op: 'export'});
  assert.equal(refused.ok, false);
  assert.equal(refused.error, 'tooLargeForString');
  assert.equal(refused.limit, 30000);
  assert.ok(refused.length > 30000);
  assert.match(refused.hint, /bytes/);
  // Stateless dispatch refuses the same way.
  assert.equal(JSON.parse(await run.text(JSON.stringify({op: 'export'}))).ok, false);
  // The session is unchanged and the bytes call answers in full, with the length the refusal named.
  const full = await s.bytes(Buffer.from('{"op":"export"}'));
  assert.equal(full.toString('utf8').length, refused.length);
  assert.equal(JSON.parse(full).ok, true);
  assert.equal((await s.run({op: 'sessionLimit'})).ok, true);
  await s.close();
});

test('a request too long for JSON.stringify names the bytes call', {skip}, async () => {
  const run = await loadEngine({engine: 'native'});
  const s = await run.openSession();
  const hostile = {toJSON() { throw Object.assign(new RangeError('Invalid string length'), {code: 'ERR_STRING_TOO_LONG'}); }};
  await assert.rejects(s.run({op: 'import', graph: hostile}), /bytes/);
  await assert.rejects(run({op: 'import', graph: hostile}), /bytes/);
  await s.close();
});
