- `sceneDifference` answers the whole scene, with `reason: "differenceNotSmaller"`, when the difference would be at least as
  long (#1233, provisional). The scene it keeps now counts in a session's `maxBytes`: a scene that would not fit is refused
  as `tooLarge` and nothing changes. `applySceneDifference` refuses a late whole scene sent in place of a difference.
- `sceneDifference` on a session whose layout is deferred makes the layout, as `scene` does, instead of failing.
