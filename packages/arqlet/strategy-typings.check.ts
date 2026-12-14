// Type-level check (#796): the strategies the import takes in `defaultStrategy` and `containerStrategies` are typed, without
// a cast. They are `LayoutStrategy` without `shortest`, which the strategy fields refuse (an optimization criterion).
import type {Graph, LayoutStrategy} from '@arqlet/contracts';

type Accepted = Exclude<LayoutStrategy, 'shortest'>;
type Same<A, B> = [A] extends [B] ? ([B] extends [A] ? true : false) : false;

// The single names of the field are exactly the accepted strategies, and `auto`.
const sameNames: Same<Extract<NonNullable<Graph['defaultStrategy']>, string>, Accepted | 'auto'> = true;
const nodes: Graph['nodes'] = [];
const graph: Graph = {
  nodes,
  edges: [],
  defaultStrategy: 'organic',
  containerStrategies: {a: 'tree', b: ['organic', 'radial'], c: 'auto', d: 'octilinear'},
};

// @ts-expect-error `shortest` is a criterion, refused by the import
const criterion: Graph = {nodes, edges: [], defaultStrategy: 'shortest'};
// @ts-expect-error an unknown strategy
const unknown: Graph = {nodes, edges: [], containerStrategies: {a: 'bogus'}};

export {sameNames, graph, criterion, unknown};
