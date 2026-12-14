// Type-level check (#764): every scope kind and demand block the engine accepts is typed, without a cast.
import type {Session, ScopeSpec, ScopeDemand, ScopeBlock, LoadBlocks} from '@arqlet/engine-client/session.js';

declare const session: Session;

const scopes: ScopeSpec[] = [
  {kind: 'neighbourhood', anchors: ['a'], hops: 2, direction: 'out', edgeTypes: ['calls']},
  {kind: 'subtree', root: 'a', depth: 3},
  {kind: 'subtree', root: 'a'},
  {kind: 'labels', kinds: ['person']},
  {kind: 'labels', kinds: ['person'], anchors: ['a'], hops: 2},
];

const load: LoadBlocks = (demand: ScopeDemand) => {
  const blocks: ScopeBlock[] = [];
  for (const b of demand.blocks) {
    if (b.on === 'adjacency') {
      blocks.push({on: 'adjacency', ids: b.ids, direction: 'both', revision: 1, complete: true, nodes: [], edges: [],
        counts: {}, missing: [], ...(b.children ? {children: {}, childCounts: {}} : {})});
    } else if (b.on === 'subtree') {
      // #765: the host announces `subtreeBlocks` and answers a whole subtree in one block.
      const depth: number | undefined = b.depth;
      blocks.push({on: 'subtree', root: b.root, ...(depth === undefined ? {} : {depth}), ids: [b.root], direction: 'both', revision: 1,
        complete: true, nodes: [], edges: [], counts: {}, missing: [], childCounts: {}, children: {}});
    } else {
      const after: Record<string, string> = b.after ?? {};
      blocks.push({on: 'kind', kinds: b.kinds, revision: 1, complete: true, nodes: [], kindCounts: {}, byKind: {},
        more: Object.keys(after).length > b.limit ? [] : undefined});
    }
  }
  return blocks;
};

export async function openAll(): Promise<void> {
  for (const scope of scopes) await session.openScopeWith(scope, load);
  await session.openScopeWith(scopes[1], load, {subtreeBlocks: true});
  await session.expandScopeWith({moreDepth: 2}, load, {subtreeBlocks: true});
}
