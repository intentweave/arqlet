// Sources stuck to pods (provisional, #279): rendezvous (highest random weight) hashing of a source id over the pods that are
// up. A pure function of the source id and the list of pod names: no state, no ring to keep in step between routers, the order of
// the list does not matter, and when a pod joins or leaves only the sources of that pod move (a joining pod takes about 1/n of
// them from the others; a leaving pod gives its sources to the survivors). Every router that sees the same list routes the same.
// The hash is a 53-bit mix over UTF-16 code units (cyrb53), computed with 32-bit integer arithmetic, so it is the same on every
// platform and in the browser; it is not cryptographic (pod names and source ids are not secrets).

function hash(text) {
  let h1 = 0xdeadbeef;
  let h2 = 0x41c6ce57;
  for (let i = 0; i < text.length; i++) {
    const c = text.charCodeAt(i);
    h1 = Math.imul(h1 ^ c, 2654435761);
    h2 = Math.imul(h2 ^ c, 1597334677);
  }
  h1 = Math.imul(h1 ^ (h1 >>> 16), 2246822507) ^ Math.imul(h2 ^ (h2 >>> 13), 3266489909);
  h2 = Math.imul(h2 ^ (h2 >>> 16), 2246822507) ^ Math.imul(h1 ^ (h1 >>> 13), 3266489909);
  return 4294967296 * (2097151 & h2) + (h1 >>> 0);
}

/** The pods by preference for a source, best first: the first is the owner, the next ones are where it goes when the owner is down. */
export function rankPods(sourceId, pods) {
  if (!Array.isArray(pods) || pods.some(p => typeof p !== 'string')) throw TypeError('pods must be a list of names');
  return [...new Set(pods)]
    .map(pod => ({pod, weight: hash(`${pod}\u0000${sourceId}`)}))
    // A tie (rare: 53 bits) goes to the smaller name, so it never depends on the order of the list.
    .sort((a, b) => b.weight - a.weight || (a.pod < b.pod ? -1 : a.pod > b.pod ? 1 : 0))
    .map(entry => entry.pod);
}

/** The pod that owns the source: every request for the source goes there. Throws where no pod is up. */
export function routeSource(sourceId, pods) {
  const ranked = rankPods(sourceId, pods);
  if (ranked.length === 0) throw Error('no pod to route to');
  return ranked[0];
}
