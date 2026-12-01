// The details panel's text for `state.details` of a view controller (#336, provisional): the engine's facts, then the
// properties (a description first), or the loading and error states while they arrive. Pure, so the page and its test share it.
const shown = v => (typeof v === 'string' ? v : JSON.stringify(v));

/** `{facts, description, properties: [[key, text]], state}`: `state` is 'loading', 'error' or null; no DOM. */
export function describeDetails(details) {
  if (!details) return null;
  const n = details.node, e = details.edge;
  const own = n?.properties ?? e?.properties ?? {};
  const {description, ...rest} = own;
  // Fields the structural details do not know are absent: nothing is said about them.
  const facts = n
    ? [`${n.label ?? n.id}${n.kind ? ` (${n.kind})` : ''}`,
      ...(n.parents?.length ? [`in ${n.parents.join(' › ')}`] : []),
      ...(n.incoming !== undefined ? [`${n.incoming} in, ${n.outgoing} out`] : [])]
    : e ? [e.source !== undefined ? `edge ${e.source} → ${e.target}` : `edge ${e.id}`] : [];
  return {
    facts, description: description === undefined ? null : shown(description),
    properties: Object.entries(rest).map(([k, v]) => [k, shown(v)]),
    state: details.properties === 'loading' || details.properties === 'error' ? details.properties : null,
    error: details.propertiesError ?? null,
  };
}

/** One line for a tooltip or a status: facts, then the description or the state of loading it. */
export function detailsLine(details) {
  const d = describeDetails(details);
  if (!d) return '';
  const tail = d.state === 'loading' ? 'loading properties …' : d.state === 'error' ? `properties failed: ${d.error}`
    : d.description ?? '';
  return [...d.facts, ...(tail ? [tail] : [])].join(' · ');
}
