// Provisional (ADR 0061, #1154): the notation profiles Arqlet ships. The format is in profile.js.
import stateMachine from './profiles/state-machine.json' with {type: 'json'};
import callGraph from './profiles/call-graph.json' with {type: 'json'};
import ruleDependencies from './profiles/rule-dependencies.json' with {type: 'json'};
import causeEffect from './profiles/cause-effect.json' with {type: 'json'};
import flowchart from './profiles/flowchart.json' with {type: 'json'};

export * from './profile.js';

/** The profiles Arqlet ships, by name. Frozen. */
export const PROFILES = Object.freeze(Object.fromEntries([stateMachine, callGraph, ruleDependencies, causeEffect, flowchart].map(p => [p.name, Object.freeze(p)])));
