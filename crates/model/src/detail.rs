//! Provisional (#460, step 2): the detail tiers of a large view. The cost estimate the engine makes before a layout, from
//! what it knows then (the boxes B and the routes R of the candidate view), and the report of what the tier did.
//!
//! The estimate is pure: integers in, integer microseconds out, with `libm` through `PortableMath` for the one power, so it is
//! the same on every platform and never depends on a clock. It estimates the layout time of a **reference host** (an Apple M3,
//! release build, one thread; `benchmarks/results/detail-tiers-20261206.md`), not of the machine it runs on: a host that is
//! slower scales the target (`detailTargetMs`), the estimate stays what it is.

use crate::math::PortableMath;
use serde::{Deserialize, Serialize};

/// The default interactive target, in milliseconds of the reference host (owner, #460).
pub const DEFAULT_TARGET_MS: u64 = 250;
/// From this estimate (milliseconds) a UI should warn that a full-detail layout takes long ("about N s").
pub const WARN_SLOW_MS: u64 = 5_000;
/// From this estimate (milliseconds) a UI should warn that a full-detail layout takes minutes.
pub const WARN_MINUTES_MS: u64 = 60_000;

/// Microseconds a box costs: 21 µs, the slope of the box-only series of the idle round (4 views of 498 to 4,986 boxes without
/// edges, 13 to 23 µs a box; `benchmarks/results/idle-round-20261206.md`, block C). Until 2026-12-06 it was 30.
pub const BOX_US: u64 = 21;
/// The coefficient of the route term in thousandths of a microsecond: 0.84 µs, fitted with `BOX_US` and the exponent below on
/// the 13 dense points of the idle round (relative least squares in log space; was 1.0).
pub const ROUTE_MILLI_US: f64 = 840.;
/// The exponent of the routes: layout time grows with `R^1.81` on dense views (`dense-view-layout-20261205.md`).
pub const ROUTE_EXPONENT: f64 = 1.81;

/// The estimated layout time in microseconds of a view with `boxes` boxes and `routes` routes: `21 µs * B + 0.84 µs * R^1.81`.
/// Monotone in both, saturating (never overflows, whatever the width of `usize`).
pub fn estimate_us(boxes: u64, routes: u64) -> u64 {
    let route_term = (routes as f64).p_powf(ROUTE_EXPONENT) * (ROUTE_MILLI_US / 1000.);
    // `as u64` saturates for a float beyond the range.
    BOX_US
        .saturating_mul(boxes)
        .saturating_add(route_term as u64)
}

/// Provisional (ADR 0037, #440): `localToggleAuto` tries the local toggle only where the estimated full layout of the new
/// view lies from this many microseconds on (200 ms): below it a full layout is cheap, a local toggle saves little in absolute terms
/// and the small views lose quality in it (bends 1.11 of the fresh layout, `local-toggle-default-20261204.md`). The 12k
/// collapsed scenario, the smallest that pays clearly (17.8 times faster), is estimated at 293 to 306 ms.
pub const LOCAL_TOGGLE_MIN_US: u64 = 200_000;
/// Provisional (ADR 0037, #440): up to this estimate (2.2 s) the local toggle is tried. The edge lies between two measured
/// scenarios: the 24k collapsed view (estimated 2.06 to 2.09 s, the clearest win of ADR 0037) is inside it, the layerweave-code
/// view with everything open (estimated 2.39 to 2.90 s, the chain takes 1.27 times the full layouts) is outside. Above it a
/// decline, which burns the work budget (600 million steps and more, 1.5 to 3 s) before the full layout runs, costs as much as the
/// layout it falls back to, and the views of that size with everything open (3 700 to 11 400 routes) decline 9 to 33 % of their
/// toggles. Measured below it (estimated 0.9 and 1.5 s, everything open at 2 000 and 3 000 nodes): 96.6 % local, the chain 0.62 to 0.71
/// and 0.41 to 0.43 of the full layouts. The edge is thin on both sides: views estimated between 2.2 and 2.4 s were not measured.
pub const LOCAL_TOGGLE_MAX_US: u64 = 2_200_000;

/// The rule's own copy of the estimate (`30 µs * B + 1 µs * R^1.81`): the window below was measured with these constants
/// (`local-toggle-auto-20261206.md`), so the rule must not move when `estimate_us` is recalibrated (the detail tiers refit it
/// on the dense series). A refit of the window is a measurement of its own, not a side effect of the tiers.
const RULE_BOX_US: u64 = 30;
const RULE_ROUTE_EXPONENT: f64 = 1.81;

fn rule_estimate_us(boxes: u64, routes: u64) -> u64 {
    let route_term = (routes as f64).p_powf(RULE_ROUTE_EXPONENT);
    RULE_BOX_US
        .saturating_mul(boxes)
        .saturating_add(route_term as u64)
}

/// What the rule of `localToggleAuto` decided for one toggle, with the estimate it used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalToggleRule {
    /// Whether the local toggle is tried.
    pub attempt: bool,
    /// The estimated microseconds of a full layout of the new view (`estimate_us`).
    pub estimate_us: u64,
}

/// Provisional (ADR 0037, #440): decides before the attempt whether a toggle into a view of `boxes` boxes and `routes` routes
/// tries the local path: when the estimated full layout (the rule's frozen copy of `estimate_us`) lies in `LOCAL_TOGGLE_MIN_US` to `LOCAL_TOGGLE_MAX_US`
/// (both inclusive). Pure and integer in, so the same on every platform and for any thread count; a function of the new view
/// only, never of a clock, the zoom or the viewport.
pub fn local_toggle_rule(boxes: u64, routes: u64) -> LocalToggleRule {
    let estimate_us = rule_estimate_us(boxes, routes);
    LocalToggleRule {
        attempt: (LOCAL_TOGGLE_MIN_US..=LOCAL_TOGGLE_MAX_US).contains(&estimate_us),
        estimate_us,
    }
}

/// The largest target (microseconds, about 11 days) a search works with: a larger one is the same unreachable limit, and the
/// estimate saturates near `u64::MAX`, where "the largest `routes` that fits" has no end.
pub const MAX_TARGET_US: u64 = 1_000_000_000_000_000;

/// The most routes a view of `boxes` boxes may draw within `target_us` (at most `MAX_TARGET_US`), or `None` when the boxes
/// alone exceed it.
pub fn max_routes(boxes: u64, target_us: u64) -> Option<u64> {
    let target_us = target_us.min(MAX_TARGET_US);
    let left = target_us.checked_sub(BOX_US.saturating_mul(boxes))?;
    let mut routes = (left as f64 / (ROUTE_MILLI_US / 1000.)).p_powf(1. / ROUTE_EXPONENT) as u64;
    // The float root can be a little off in either direction: settle on the largest `routes` the estimate accepts. Both loops
    // end: below the cap the estimate is strictly increasing and far from saturating.
    while routes > 0 && estimate_us(boxes, routes) > target_us {
        routes -= 1;
    }
    while estimate_us(boxes, routes + 1) <= target_us {
        routes += 1;
    }
    Some(routes)
}

/// Provisional (#460): the choice the tier `auto` made, stored in the options of the snapshot beside the user's own values,
/// so that an import with those options (a re-import, a restore, a view of the same source) can tell the tier's `communities`
/// and `hubRefs` from the user's and decide again when the target changed. Written by the engine; leave it unset.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct DetailChosen {
    /// The `communities` threshold the tier set (the options' `communities` hold it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional, type = "number"))]
    pub communities: Option<usize>,
    /// The `hubRefs` threshold the tier set (the options' `hubRefs` hold it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional, type = "number"))]
    pub hub_refs: Option<usize>,
    /// Provisional (#469): the `communityLinks` the tier set (the options' `communityLinks` hold it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional, type = "number"))]
    pub community_links: Option<usize>,
}

/// Provisional (#460): which tier a view is laid out in (`LevelOfDetail::detail`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum DetailTier {
    /// Coarsen the view until the estimate is within the target (communities, then hub references).
    Auto,
    /// No coarsening: the view the other options give, with its estimate reported.
    Full,
}

/// Provisional (#460): how long a layout of the estimated time warrants a notice.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum DetailWarning {
    /// The estimate is at least `warn_slow_ms`: "about N seconds".
    Slow,
    /// The estimate is at least `warn_minutes_ms`: "minutes".
    Minutes,
}

/// Provisional (#460, `Snapshot::detail`): what the detail tier did to the first view of an import, so that a UI can say
/// "3,000 of 21,902 edges drawn" and offer full detail. Every figure is of that first view; later edits keep the report.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct DetailReport {
    pub tier: DetailTier,
    /// The estimated layout time of the view as drawn, in milliseconds of the reference host, rounded up.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub estimate_ms: u64,
    /// The target the tier aimed at (`detailTargetMs`, default 250).
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub target_ms: u64,
    /// Whether `estimate_ms` is within `target_ms`. Tier `full` may be over it; tier `auto` is, unless no coarsening fits.
    pub within_target: bool,
    /// The boxes of the view (leaves and collapsed containers).
    pub boxes: usize,
    /// The routes the view draws as lines (one per pair of ends, weights summed).
    pub drawn_routes: usize,
    /// The edges of the imported graph that both ends resolve (all of them are drawn, aggregated, inside a box or a stub).
    pub source_edges: usize,
    /// The communities the view is divided into.
    pub communities: usize,
    /// The edges drawn as stubs to a hub (`Snapshot::hub_refs`) instead of lines. Counted, named and reachable.
    pub hub_refs: usize,
    /// Whether the view is coarser than the options alone give (a division or hub references the tier added).
    pub simplified: bool,
    /// A notice the estimate warrants (full detail only reaches it): omitted below `warn_slow_ms`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub warning: Option<DetailWarning>,
    /// The constants of the notices, for a UI to read: `WARN_SLOW_MS` and `WARN_MINUTES_MS`.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub warn_slow_ms: u64,
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub warn_minutes_ms: u64,
}

impl DetailReport {
    /// The report of a view of `boxes` and `drawn_routes` for a tier aiming at `target_ms`.
    pub fn new(
        tier: DetailTier,
        target_ms: u64,
        boxes: usize,
        drawn_routes: usize,
        source_edges: usize,
    ) -> Self {
        let us = estimate_us(boxes as u64, drawn_routes as u64);
        let estimate_ms = us.div_ceil(1000);
        DetailReport {
            tier,
            estimate_ms,
            target_ms,
            within_target: us <= target_ms.saturating_mul(1000),
            boxes,
            drawn_routes,
            source_edges,
            communities: 0,
            hub_refs: 0,
            simplified: false,
            warning: if estimate_ms >= WARN_MINUTES_MS {
                Some(DetailWarning::Minutes)
            } else if estimate_ms >= WARN_SLOW_MS {
                Some(DetailWarning::Slow)
            } else {
                None
            },
            warn_slow_ms: WARN_SLOW_MS,
            warn_minutes_ms: WARN_MINUTES_MS,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_estimate_is_monotone_deterministic_and_saturating() {
        let mut last = 0;
        for r in (0..5000).step_by(7) {
            let t = estimate_us(100, r);
            assert!(t >= last);
            last = t;
            assert_eq!(t, estimate_us(100, r));
        }
        let mut last = 0;
        for b in 0..3000 {
            let t = estimate_us(b, 500);
            assert!(t >= last);
            last = t;
        }
        // The widest inputs a 32-bit `usize` and a 64-bit one hold do not overflow.
        for v in [u32::MAX as u64, u64::MAX] {
            assert!(estimate_us(v, v) >= estimate_us(1, 1));
        }
        assert_eq!(estimate_us(u64::MAX, u64::MAX), u64::MAX);
        assert_eq!(estimate_us(0, 0), 0);
    }

    #[test]
    fn the_estimate_matches_measured_points_within_the_known_error() {
        // (boxes, routes, measured seconds): the dense points of the idle round (benchmarks/results/idle-round-20261206.md,
        // block C); the fit's range over them is 0.69 to 1.35 of the measured time, rms of ln 0.198.
        for (b, r, t) in [
            (2592, 500, 0.107),
            (2592, 1000, 0.293),
            (2592, 3000, 1.277),
            (2592, 6000, 7.362),
            (2592, 12000, 19.81),
            (2592, 21902, 55.022),
            (498, 1245, 0.456),
            (498, 3089, 1.889),
            (1002, 2505, 1.353),
            (1002, 7460, 8.576),
            (2592, 6480, 5.368),
            (4986, 12465, 16.705),
            (4986, 43671, 304.1),
        ] {
            let ratio = estimate_us(b, r) as f64 / 1e6 / t;
            assert!((0.68..=1.36).contains(&ratio), "{b} {r}: {ratio}");
        }
        // The box-only series (no routes): 0.93 to 1.62 of the measured time.
        for (b, t) in [(498, 0.01), (1002, 0.013), (2592, 0.044), (4986, 0.113)] {
            let ratio = estimate_us(b, 0) as f64 / 1e6 / t;
            assert!((0.9..=1.65).contains(&ratio), "{b}: {ratio}");
        }
        // Structured code-index views stay over-estimated (the safe side): 2.9 to 9.
        for (b, r, t) in [
            (1000, 2527, 0.429),
            (3000, 5275, 0.926),
            (9000, 12986, 2.617),
        ] {
            let ratio = estimate_us(b, r) as f64 / 1e6 / t;
            assert!(ratio > 2.5, "{b} {r}: {ratio}");
        }
    }

    #[test]
    fn the_constants_are_the_idle_round_fit() {
        assert_eq!(BOX_US, 21);
        assert_eq!(ROUTE_MILLI_US, 840.);
        assert_eq!(ROUTE_EXPONENT, 1.81);
        assert_eq!(estimate_us(100, 0), 2_100);
        // 0.84 * 1000^1.81 = 0.84 * 10^5.43, about 224,000 us.
        let t = estimate_us(0, 1000);
        assert!((220_000..=229_000).contains(&t), "{t}");
    }

    #[test]
    fn max_routes_ends_for_a_huge_target() {
        // The estimate saturates near `u64::MAX`; the target is capped well below that.
        for target in [u64::MAX, u64::MAX - 1, MAX_TARGET_US + 1, MAX_TARGET_US] {
            let routes = max_routes(1, target).expect("fits");
            assert!(routes > 1_000_000);
            assert!(estimate_us(1, routes) <= MAX_TARGET_US);
            assert!(estimate_us(1, routes + 1) > MAX_TARGET_US);
        }
        assert_eq!(max_routes(1, u64::MAX), max_routes(1, MAX_TARGET_US));
        assert_eq!(max_routes(u64::MAX, u64::MAX), None);
    }

    #[test]
    fn max_routes_is_the_largest_that_fits() {
        for boxes in [0, 1, 97, 300, 1000, 8000] {
            for target in [1_000, 250_000, 5_000_000] {
                match max_routes(boxes, target) {
                    Some(r) => {
                        assert!(estimate_us(boxes, r) <= target);
                        assert!(estimate_us(boxes, r + 1) > target);
                    }
                    None => assert!(BOX_US * boxes > target),
                }
            }
        }
    }

    #[test]
    fn the_local_toggle_rule_is_a_window_of_the_estimate() {
        // The measured scenarios of the idle round (boxes, routes): collapsed 12k, one level open, medium views open.
        let tried = [
            (60, 1050),
            (311, 1547),
            (2286, 1881),
            (2772, 2526),
            (108, 3089),
        ];
        for (b, r) in tried {
            let rule = local_toggle_rule(b, r);
            assert!(rule.attempt, "{b} boxes, {r} routes: {}", rule.estimate_us);
            assert_eq!(rule.estimate_us, 30 * b + (r as f64).powf(1.81) as u64);
        }
        // Cheap full layouts (small views), then the dense class (3 700 routes, 11 400 routes, 24k open).
        let skipped = [
            (12, 78),
            (180, 424),
            (2282, 100),
            (2611, 3664),
            (11581, 11351),
            (23000, 23000),
        ];
        for (b, r) in skipped {
            assert!(!local_toggle_rule(b, r).attempt, "{b} boxes, {r} routes");
        }
        // Monotone in the routes: once above the window, always above.
        let mut above = false;
        for r in (0..6000).step_by(50) {
            let rule = local_toggle_rule(300, r);
            if rule.estimate_us > LOCAL_TOGGLE_MAX_US {
                above = true;
            }
            assert!(!above || !rule.attempt);
        }
        // The edges of the window are inside.
        assert!(local_toggle_rule(0, 0).estimate_us == 0 && !local_toggle_rule(0, 0).attempt);
        assert!(!local_toggle_rule(u64::MAX, u64::MAX).attempt);
    }

    #[test]
    fn the_rule_edges_are_pinned_in_microseconds() {
        // Exact edges of the window (boxes 0 and 60): the last route count inside and the first outside, both edges.
        for (boxes, last_in, first_out, first_in, last_below) in
            [(0, 3192, 3193, 849, 848), (60, 3190, 3191, 845, 844)]
        {
            assert!(local_toggle_rule(boxes, last_in).attempt);
            assert!(!local_toggle_rule(boxes, first_out).attempt);
            assert!(local_toggle_rule(boxes, first_in).attempt);
            assert!(!local_toggle_rule(boxes, last_below).attempt);
        }
        assert_eq!(local_toggle_rule(0, 3192).estimate_us, 2_199_651);
        assert_eq!(local_toggle_rule(0, 3193).estimate_us, 2_200_898);
        assert_eq!(local_toggle_rule(0, 848).estimate_us, 199_708);
        assert_eq!(local_toggle_rule(0, 849).estimate_us, 200_134);
        // Measured points: in and out (60 boxes, 1050 routes in; layerweave-code open-all out).
        assert!(local_toggle_rule(60, 1050).attempt);
        assert!(!local_toggle_rule(2611, 3664).attempt);
        // Frozen: the rule is not `estimate_us` (which the tiers may refit).
        assert_eq!(
            local_toggle_rule(60, 1050).estimate_us,
            30 * 60 + local_toggle_rule(0, 1050).estimate_us
        );
    }
}
