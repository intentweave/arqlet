// What the engine and the viewer support, as far as a profile may name it. Hand-kept lists (this package has no dependency);
// `profile.test.mjs` compares them with the engine contract (`LayoutOptions.ts`) and the viewer's `style.d.ts`.

const all = (names, type) => names.split(' ').map(name => [name, type]);

/** The engine options with a scalar value a profile may set: `'boolean'`, `'number'` or the allowed values. An option the engine gets later is refused until it is added here. */
export const LAYOUT_OPTIONS = Object.freeze(Object.fromEntries([
  ...all('bundleLabels expectWrites markBackEdges routingCandidate orientationBackEdges labelRoom flatRegion'
  + ' ' + 'extendedConflictSelection strictClearance componentPacking borderOrderByPeers uncrossTracks orderByFixedPorts alignPorts'
  + ' ' + 'orderPortsByApproach spreadPorts separateTracks sideNodesByPeers orderFramePorts alignFramePorts keepPortsOffCorners'
  + ' ' + 'sharedBorderRanks alignStacked isolatedGrid holdMemberships singlePassReversed straightDetours regionPorts'
  + ' ' + 'regionChildPorts channelsByDemand nestedEdgesByDetour directionsFirst forceDirected sparseRepairGrid incrementalPatch'
  + ' ' + 'stableOrder fixedBlocks separateContainers localToggle carryToggle localToggleStrict localToggleWiden localToggleAuto'
  + ' ' + 'localPatch pinsInSinglePass vpscOverlapRemoval directedRepair organicForces organicRepair organicWarmStart loopSpace'
  + ' ' + 'nodeEdgeRepulsion sparseStress scalableStress sizeAwareStress octilinearRefine octilinearCompact octilinearLinks'
  + ' ' + 'layeredConstruction abstractRouting singlePass singlePassAuto globalLayering hierarchicalOrdering simplexRanks'
  + ' ' + 'routedCandidates portSides routeSearchWindow singlePassMixed singlePassPolyline incrementalClearanceWidening'
  + ' ' + 'routingCorridors routingTrackSeparation freePlacement focusBlock', 'boolean'),
  ...all('selfLoopClearance minPortSpacing placementGrid routingClearance isolatedGridFrom hubRefs hubRefRoom organicIterations'
  + ' ' + 'organicGap octilinearAspect orderSeed visibleNodeBudget communities bundleFrom liftEdgesFrom communityResolution'
  + ' ' + 'communityLinks maxExtent archiveRefinement trackSpacing nodeSpacing layerSpacing requiredClearance placementSearch', 'number'),
  ['bundling', ['none', 'complete']],
  ['hybridBy', ['compact', 'endToEnd']],
  ['rowPortOrder', ['peer', 'middle']],
  ['trunks', ['off', 'sourcePort', 'targetPort', 'ports']],
  ['portPlacement', ['symmetric', 'optimized', 'angular']],
  ['sharedTracks', ['target']],
  ['membershipHull', ['rectangle', 'polygon']],
  ['busStyle', ['bar', 'trunk', 'lines']],
  ['edgeRouting', ['orthogonal', 'straight']],
  ['organicFallback', ['none', 'scalableStress']],
  ['organicMethod', ['none', 'reserved', 'constructive', 'auto']],
  ['liftEdges', [true, false, 'auto']],
  ['crossingEdges', ['lifted', 'bundled', 'individual', 'auto']],
  ['communityAlgorithm', ['louvain', 'leiden']],
  ['routingEngine', ['legacy', 'channel']],
]));

export const ARROW_SHAPES = ['triangle', 'hollowTriangle', 'open', 'diamond', 'filledDiamond', 'circle', 'none'];
export const THEME_TOKENS = ('frameFill frameStroke title leafFill leafStroke text row selectedFill selectedStroke invalid route activeRoute arrow bus'
  + ' ' + 'busText hubFill hubStroke portSource portTarget crossing labelFill labelText junctionFill junctionStroke pin control'
  + ' ' + 'controlIcon hover trace').split(' ');
// The properties of a style rule: `'string'`, `'number'`, the two mixed ones, or the allowed values.
export const NODE_STYLE = {fill: 'string', stroke: 'string', strokeWidth: 'number', text: 'string', dash: 'string', radius: 'radius', glyph: ['dot', 'tick', 'pill'],
  glyphSize: 'number', ring: 'number', strokeStyle: ['sketch', 'plain'], roughness: 'number', hatch: 'hatch'};
export const EDGE_STYLE = {stroke: 'string', arrow: 'string', arrowHead: ARROW_SHAPES, arrowStart: ARROW_SHAPES, width: 'number', widthBy: ['weight'], count: ['none'],
  opacity: 'number', dash: 'string', strokeStyle: ['sketch', 'plain'], roughness: 'number'};
