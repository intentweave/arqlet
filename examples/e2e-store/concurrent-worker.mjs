// One writer process of `concurrent.test.mjs` (#837, acceptance 3): opens the database FILE the test made, and commits through the same
// writer as the in-process scenarios. A host in this role keeps the protocol of ADR 0042 section 5: read the revision, describe the change,
// commit at that revision, and on `conflict` read again and describe it again (the store never merges).
//   node concurrent-worker.mjs FILE NAME MODE ARG [START]   (START `ipc`: the process says it is ready over IPC and begins when the parent answers, so that both begin together)
//   MODE `once`: one commit at the revision ARG (given by the test, so two workers that get the same one must conflict), prints the answer.
//   MODE `race`: ARG commits, each a read-modify-write of the counter node `ctr` (count + 1) and a new node of its own, retried on conflict.
import {GraphStore} from './store.mjs';
import {createWriter} from './writes.mjs';

const [file, name, mode, arg, start] = process.argv.slice(2);
const store = new GraphStore(file, {timeout: 30000});
const writer = createWriter(store);

// The revision and the counter, read in one transaction (a snapshot), so the count belongs to the revision.
function read() {
  store.db.exec('BEGIN');
  try {
    return {revision: store.revision(), count: JSON.parse(store.prepare("SELECT properties FROM entities WHERE id = 'ctr'").get().properties).count};
  } finally { store.db.exec('COMMIT'); }
}

const sleep = ms => Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, ms);
if (start === 'ipc') {
  const go = new Promise(resolve => process.once('message', resolve));
  process.send({ready: true});
  await go;
}

const out = {name, committed: 0, conflicts: 0, answers: []};
if (mode === 'once') {
  out.answers.push(writer.commit({patch: {nodes: [{id: `n-${name}`, kind: 'fn', label: name}]}}, {expectedRevision: Number(arg), requestId: `${name}-once`}));
} else {
  for (let i = 0; i < Number(arg); i++) {
    for (let attempt = 0; ; attempt++) {
      const {revision, count} = read();
      sleep(1 + (i % 3)); // the host describes its change: the window in which the other process commits
      const answer = writer.commit({
        patch: {nodes: [{id: `n-${name}-${i}`, kind: 'fn', label: `${name} ${i}`}], edges: [{id: `e-${name}-${i}`, kind: 'calls', source: 'ctr', target: `n-${name}-${i}`}]},
        payload: {set: {nodes: {ctr: {count: count + 1}}}},
      }, {expectedRevision: revision, requestId: `${name}-${i}`});
      if (answer.ok) { out.committed++; break; }
      if (answer.reason !== 'conflict') throw Error(`unexpected refusal: ${JSON.stringify(answer)}`);
      out.conflicts++;
      if (attempt > 10000) throw Error('no progress');
    }
  }
}
store.close();
console.log(JSON.stringify(out));
if (start === 'ipc') process.disconnect();
