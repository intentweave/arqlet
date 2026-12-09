// Control: generates the graph, drops it and holds nothing. Its resident size is what graph generation leaves behind in the
// process, to be subtracted from the other stores' resident sizes.
export const info = {name: 'none', setup: '-', version: () => 'control', license: '-', source: '-', isArqlet: false};
export async function open() {
  return {supports: () => false, async load() { return {}; }, diskBytes: () => null, async close() {}};
}
