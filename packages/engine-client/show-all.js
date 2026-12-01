// Controller-only planning for an explicit "show all children" action. Membership and layout stay in the engine.
export function showAllRequest(scene, id, {maxChildren = 500} = {}) {
  if (!Number.isSafeInteger(maxChildren) || maxChildren < 1) throw Error('maxChildren must be a positive safe integer');
  const node = scene?.nodes?.find(n => n.id === id);
  if (!node) throw Error(`Unknown visible aggregation: ${id}`);
  if (!node.aggregate && !node.container && node.kind !== 'rest') throw Error(`Not an aggregation: ${id}`);
  const container = node.kind === 'rest' && node.id.startsWith('rest:') ? node.parentId : node.id;
  if (!container) throw Error(`Rest has no container: ${id}`);
  const count = node.hiddenCount ?? (node.collapsed ? node.childCount : 0);
  if (!Number.isSafeInteger(count) || count < 0) throw Error(`Unknown hidden child count: ${id}`);
  if (count > maxChildren) throw Error(`Showing ${count} hidden children exceeds maxChildren (${maxChildren}); page with showRest or raise the limit explicitly`);
  return count ? {op: 'reveal', more: {container, count}} : null;
}
