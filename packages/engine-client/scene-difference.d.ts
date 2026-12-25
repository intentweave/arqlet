// Provisional (ADR 0023, D1): the operation `sceneDifference` and its application; the API may change in any release.
import type {Scene} from '@arqlet/contracts';

/** Names a scene: a scene can change while its revision and layout version stay, so the digest of its text is part of it. */
export interface SceneVersion {
  revision: number;
  layoutVersion: number;
  digest: string;
}

/** The change of one list of a scene: keys removed, elements added and changed, and the order when it is not implied. */
export interface SceneListDifference {
  /** Ids; for labels `[kind, id]`, for crossings `[edgeId, containerId, ordinal]`. */
  removed?: (string | (string | number)[])[];
  added?: object[];
  changed?: object[];
  /** `[start, count]` copies a run of the old list, a number takes that many of `added`. */
  order?: ([number, number] | number)[];
}

export interface SceneDifference {
  lists?: Partial<Record<'nodes' | 'routes' | 'ports' | 'labels' | 'crossings', SceneListDifference>>;
  /** Other fields of the scene that differ, whole. */
  set?: Partial<Scene>;
  unset?: string[];
}

/**
 * The answer of `sceneDifference`: the whole scene (asked without `from`), the difference from the version the request named
 * (`from`), or the whole scene in its place when the difference would be at least as large (`reason`). In a session with
 * `maxBytes`, `tooLarge` when the scene it would keep does not fit; nothing changes then.
 */
export type SceneDifferenceAnswer =
  | {ok: true; to: SceneVersion; scene: Scene}
  | {ok: true; from: SceneVersion; to: SceneVersion; scene: Scene; reason: 'differenceNotSmaller'}
  | {ok: true; from: SceneVersion; to: SceneVersion; difference: SceneDifference}
  | {ok: false; error: string; reason?: 'otherVersion'; held?: SceneVersion}
  | {ok: false; error: 'tooLarge'; bytes: number; cap: number; held: number};

/** A scene a render-only client holds, with its version. */
export interface HeldScene {
  scene: Scene;
  version: SceneVersion;
}

/** What is held after `answer`; throws on a refused answer and on a difference from another version than `held`'s. */
export function applySceneDifference(held: HeldScene | null, answer: SceneDifferenceAnswer): HeldScene;
