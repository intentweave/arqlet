/** Provisional (ADR 0061, #1154): the notation profiles Arqlet ships, as data. The format is in profile.d.ts. */
import type {Profile} from './profile.js';
export * from './profile.js';
/** `state-machine`, and the viewer's presets `callGraph`, `ruleDependencies` and `causeEffect` as profiles. */
export const PROFILES: Readonly<Record<'state-machine' | 'call-graph' | 'rule-dependencies' | 'cause-effect', Readonly<Profile>> & Record<string, Readonly<Profile>>>;
