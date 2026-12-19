import type {EngineRequest, EngineResponse} from './wasm-client.js';
import type {LoadBlocks, ScopeBlock, ScopeDemand} from './session.js';

/** Provisional (#650, ADR 0049 section 5a): a node of an overlay, with its box in the overlay's layout (absolute, final). */
export interface OverlayNode {
  id: string;
  parentId?: string;
  x: number;
  y: number;
  width: number;
  height: number;
}

/** Provisional (#650): an aggregated edge: every edge of the model between the two ends, lifted to the outermost differing containers. */
export interface OverlayLink {
  source: string;
  target: string;
  count: number;
}

/** Provisional (#650): a precomputed layout of the whole model: the grouping tree with a box for every node, and the aggregated edges. */
export interface Overlay {
  /** The store revision it was made at (required; compared as a JSON value). */
  revision: number | string;
  nodes: OverlayNode[];
  /** Absent: a resident `graph` lifts them; without either, no edges. */
  links?: OverlayLink[];
}

export interface OpenOverlayInit {
  /** Groups to open (with their ancestors); the top level is always shown. */
  expand?: string[];
  /** The blocks held (`blocks` of an earlier answer). */
  blocks?: ScopeBlock[];
  /** The most demand rounds (default 20). */
  maxRounds?: number;
  /** A demand over this many ids loads nothing (`demandTooLarge`). */
  maxDemand?: number;
  /** The store revision of the request; default the overlay's. Another than the overlay's is refused as `stale`. */
  revision?: number | string;
  /** Provisional (#836): draw the edges of an opened child to nodes outside its group from the child (`real` on the scene edge). */
  realEdges?: boolean;
  /** Provisional (#836): the payload of the shown nodes (with `payload: {nodes: {id: P}}` for a resident `graph`). */
  withPayload?: boolean;
  payload?: {nodes: Record<string, unknown>};
  graph?: unknown;
  signal?: AbortSignal;
}

/**
 * Provisional (#650): the answer of `openOverlay`: the scene of the cut through the overlay's tree (`nodes` at the overlay's
 * places with `below`, `open`, `edgesInside`; `edges` between visible nodes with `count`; `detail`), plus the blocks held. A refusal is
 * `{ok: false, error}` (`stale` with `storeRevision`, `blockMismatch`, `overlay`, `demandRounds`, `demandTooLarge`).
 */
export type OpenOverlayAnswer = EngineResponse & {ok: boolean; error?: string; blocks?: ScopeBlock[]; demand?: ScopeDemand};

/**
 * Provisional (#650): the demand loop of `openOverlay` on any engine function: the top level is demanded first, then the children
 * of the groups in `expand` and nothing deeper. The engine moves nothing; the coordinates are the overlay's.
 */
export function openOverlayWith(
  run: (request: EngineRequest) => EngineResponse | Promise<EngineResponse>,
  overlay: Overlay,
  loadBlocks: LoadBlocks,
  init?: OpenOverlayInit,
): Promise<OpenOverlayAnswer>;

/**
 * Provisional (#836): the session form: `first` is `{op: 'openOverlay', open: true, overlay, ...}`, `{op: 'openOverlay', ...}` (on the
 * held overlay) or `{op: 'refreshOverlay', overlay, ...}`; the loop then sends only the new blocks. `held`, `refreshed` and
 * `expandDropped` are on the answer.
 */
export function overlaySessionWith(
  run: (request: EngineRequest) => EngineResponse | Promise<EngineResponse>,
  first: EngineRequest,
  loadBlocks: LoadBlocks,
  init?: {maxRounds?: number; signal?: AbortSignal},
): Promise<OpenOverlayAnswer>;

/** Provisional (#836): delivers an overlay to a session in pieces (`overlayPiece`), following the cursor the engine states. */
export function deliverOverlay(
  run: (request: EngineRequest) => EngineResponse | Promise<EngineResponse>,
  overlay: Overlay,
  init?: {pageSize?: number; signal?: AbortSignal},
): Promise<EngineResponse & {ok: boolean; error?: string; cursor?: number; done?: boolean; refreshed?: {from: number | string; to: number | string}}>;
