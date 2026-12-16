// Provisional (#788): at most `ARQLET_HEAVY_READS` full-pass reads (`query`, `exportRows`, `diffRows`) run at once on the read threads;
// the other reads are not held back, and every answer is the serial one. The setting is read once per process, so the check
// runs in a child process with the variable set. Needs the native module.
import test from 'node:test';
import assert from 'node:assert/strict';
import {execFileSync} from 'node:child_process';
import {nativeAvailable} from './index.js';

const skip = nativeAvailable() ? false : 'no native module';
const script = `
import {loadNativeEngine} from ${JSON.stringify(new URL('./index.js', import.meta.url).href)};
const engine = loadNativeEngine();
const nodes = Array.from({length: 2000}, (_, i) => ({id: 'n' + i, kind: 'service', label: 'Node ' + i}));
const edges = Array.from({length: 3000}, (_, i) => ({id: 'e' + i, kind: 'calls', source: 'n' + (i * 7) % 2000, target: 'n' + (i * 13 + 1) % 2000}));
const session = await engine.openSession();
await session.run({op: 'import', graph: {nodes, edges}, limit: 500, scene: false});
const texts = [];
for (let i = 0; i < 12; i++) texts.push(JSON.stringify({op: 'exportRows', limit: 100 + i}), JSON.stringify({op: 'neighbourhood', nodeId: 'n' + i, hops: 2}), JSON.stringify({op: 'diffRows', limit: 100 + i}));
const expected = [];
for (const t of texts) expected.push(await session.text(t));
const got = await Promise.all(texts.map(t => session.text(t)));
console.log(JSON.stringify({same: JSON.stringify(got) === JSON.stringify(expected), n: got.length}));
`;

for (const heavy of ['1', '2', 'bad']) {
  test(`ARQLET_HEAVY_READS=${heavy}: reads in flight together answer as one after the other (#788)`, {skip}, () => {
    const out = execFileSync(process.execPath, ['--input-type=module', '-e', script], {env: {...process.env, ARQLET_HEAVY_READS: heavy}, encoding: 'utf8'});
    assert.deepEqual(JSON.parse(out.trim().split('\n').pop()), {same: true, n: 36});
  });
}
