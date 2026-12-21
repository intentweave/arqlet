// The link of the try-it page (#986): the text (or the JSON) and the options live in the URL fragment, which a browser never sends
// to a server, so nothing leaves the page. Pure; no DOM. Provisional (ADR 0047).
import {STRATEGIES} from './live.js';

const DIRECTIONS = ['tb', 'bt', 'lr', 'rl'];
const PREFIX = 'v1=';
const MODE_CODE = {text: 't', json: 'j', cypher: 'c'};
const CODE_MODE = {t: 'text', j: 'json', c: 'cypher'};

const fromBase64Url = text => Uint8Array.from(atob(text.replace(/-/g, '+').replace(/_/g, '/')), c => c.charCodeAt(0));

/** The fragment (without `#`) for a state: `{mode: 'text' | 'json' | 'cypher', source, strategy, direction, collapsed}`. */
export function encodeState(state) {
  const body = {m: MODE_CODE[state.mode] ?? 't', x: state.source};
  if (state.strategy && state.strategy !== 'layered') body.s = state.strategy;
  if (state.direction) body.d = state.direction;
  if (state.collapsed?.length) body.c = state.collapsed;
  const bytes = new TextEncoder().encode(JSON.stringify(body));
  // Chunks, so that a long text does not overflow the argument list of `fromCharCode`.
  let binary = '';
  for (let i = 0; i < bytes.length; i += 8192) binary += String.fromCharCode(...bytes.subarray(i, i + 8192));
  return PREFIX + btoa(binary).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
}

/** The state of a fragment (with or without `#`), or `null` when it holds none; `{error}` when it holds one that cannot be read. */
export function decodeState(fragment) {
  const text = String(fragment ?? '').replace(/^#/, '');
  if (!text) return null;
  if (!text.startsWith(PREFIX)) return {error: 'the link is not one this page made'};
  try {
    const body = JSON.parse(new TextDecoder('utf-8', {fatal: true}).decode(fromBase64Url(text.slice(PREFIX.length))));
    if (!body || typeof body !== 'object' || typeof body.x !== 'string' || !(body.m in CODE_MODE)) throw Error('shape');
    const strategy = body.s === undefined ? 'layered' : body.s;
    if (!STRATEGIES.includes(strategy)) throw Error('strategy');
    if (body.d !== undefined && !DIRECTIONS.includes(body.d)) throw Error('direction');
    if (body.c !== undefined && !(Array.isArray(body.c) && body.c.every(id => typeof id === 'string'))) throw Error('collapsed');
    return {mode: CODE_MODE[body.m], source: body.x, strategy, direction: body.d ?? null, collapsed: body.c ?? []};
  } catch {
    return {error: 'the link is damaged or from another version of this page, and was not read'};
  }
}
