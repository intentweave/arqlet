// The engine in a worker, for the whole page (the explorer and the tour): `run(request)` is a stateless request, `openSession()` a
// session kept inside the worker (its state stays in the engine; the page holds only the handle). Answers are matched by id.
// A newer view overtakes an older computation on the page's side; the engine does not cancel a request that has started.
// Provisional (ADR 0047).
import {createEngineWorker} from './vendor/engine-client/engine.js';

const worker = createEngineWorker({query: true});
let nextId = 0;
const waiting = new Map();
worker.onmessage = ({data}) => {
  const {requestId, ...answer} = data;
  waiting.get(requestId)?.(answer);
  waiting.delete(requestId);
};
worker.onerror = event => {
  for (const settle of waiting.values()) settle({ok: false, error: event.message ?? 'The engine worker failed'});
  waiting.clear();
};
/** What was sent to the worker, for the browser walk (counted there: no request on a scroll event, one session opened and closed). */
export const stats = globalThis.__engineStats = {requests: [], opened: 0, closed: 0};
const send = message => new Promise(settle => {
  const requestId = ++nextId;
  if (message.request) stats.requests.push(message.request.op); else if (message.session === 'open') stats.opened++; else if (message.close) stats.closed++;
  waiting.set(requestId, settle);
  worker.postMessage({requestId, ...message});
});

export const run = request => send({request});

/** A session in the worker: `{run(request), close()}`, or `{ok: false}` when the engine cannot open one. */
export async function openSession() {
  const opened = await send({session: 'open'});
  if (!opened.ok) return opened;
  const id = opened.session;
  return {ok: true, run: request => send({session: id, request}), close: () => send({session: id, close: true})};
}
