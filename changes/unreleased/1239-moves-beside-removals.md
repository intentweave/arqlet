- A patch that moves nodes (`changeNodes` with `parentId`) or gives edges new ends and also removes nodes or edges updates the
  kept structure instead of building the whole graph again (#1239, provisional), so with `communities` such a deferred write
  only makes the communities again where members or links changed. A move into a removed node, and graphs with ports or buses
  that communities are made of, take the whole-graph path as before; answers are the same.
