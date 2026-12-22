import type {Scene} from '@arqlet/contracts';
import type {StyleSheet, ResolvedStyle, NodeStyle, EdgeStyle} from './style.js';

/** Provisional (#1008): a problem a host found, by the ids of its elements (nodes and routes). The engine knows no kinds: a kind is a key of the looks. */
export interface Finding { kind: string; elements: string[]; text?: string }
/** Provisional (#1008): `conflict` (red, thick, labelled), `unchecked` (grey) and `cycle` (dashed amber). */
export const FINDING_LOOKS: Readonly<Record<'conflict' | 'unchecked' | 'cycle', Readonly<NodeStyle & EdgeStyle>>>;
export interface FindingsOptions {
  /** A sheet the rules are added after (a preset such as `STYLE_PRESETS.ruleDependencies`). */
  base?: StyleSheet;
  /** Looks by kind, over `FINDING_LOOKS`. */
  looks?: Record<string, NodeStyle & EdgeStyle>;
  /** The kinds whose `text` is drawn as a label at the middle of every named route (default `['conflict']`). */
  labelKinds?: string[];
}
export interface FindingsOverlay {
  /** The scene with the labels added; nodes and routes are the same objects, so the layout is unchanged. */
  scene: Scene;
  /** `base` with a rule per marked element, for every renderer. */
  style: StyleSheet;
  /** The ids of the nodes and routes marked. */
  marked: Set<string>;
  /** Named ids that are not in the scene. */
  unknown: string[];
}
/** Provisional (#1008): lays findings over a scene as style and markers. Throws on an id with a space or a bracket. */
export function findingsOverlay(scene: Scene, findings: Finding[], options?: FindingsOptions): FindingsOverlay;
/** The resolved style of an overlay. */
export function overlayStyle(overlay: FindingsOverlay): ResolvedStyle;
