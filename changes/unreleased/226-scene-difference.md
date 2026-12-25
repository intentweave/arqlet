- Scene differences for render-only clients (#226, ADR 0023 step D1, provisional): the operation `sceneDifference` answers
  the difference between two scenes by element id, in a session or between two snapshots, and
  `applySceneDifference` of `@arqlet/engine-client/scene-difference.js` applies it. A difference from another version of
  the scene is refused.
