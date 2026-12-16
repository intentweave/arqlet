//! Provisional (phase timings): a clock the host may install, and the time the layout spends in its phases.
//!
//! The core reads no clock of its own: a host that wants timings installs one (`install`: a native host from
//! `std::time::Instant`, the WASM module from the host's `performance.now`). The times are only reported, never used by the
//! layout, so the output stays the same with and without a clock. Without one every time is 0.

use std::sync::{Mutex, OnceLock};

static NOW: OnceLock<fn() -> f64> = OnceLock::new();

/// The phases the layout reports, in the order of `Phases`' fields.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Phases {
    /// Laying out the view, in ms (every phase below is part of it).
    pub layout: f64,
    pub placement: f64,
    pub organic_stress: f64,
    pub separation: f64,
    pub repair: f64,
    pub port_resolution: f64,
    pub routing: f64,
    /// Single pass (#152), parts of `routing`: the abstract plan, the channels' growth, the construction of the routes,
    /// the router for the edges handed back to it, and the finalization.
    pub plan: f64,
    pub channel_growth: f64,
    pub construction: f64,
    pub fallback_routing: f64,
    pub finalization: f64,
    /// Drawing the explicit buses on the routes (#152).
    pub buses: f64,
    /// Provisional (#880): the steps that give routes their style, after the routes exist (straight and octilinear edges,
    /// the orthogonal routes around them, their labels and diagnostics), outside the stage timers above.
    pub edge_styles: f64,
    /// Provisional (#880): reading the request and writing the answer of an operation, outside the layout.
    pub exchange: f64,
    /// Provisional (#880): the steps that finish drawn routes: labels and route diagnostics, bundles, resolved ports and
    /// boundary crossings, where the layout does them outside the stage timers above.
    pub finishing: f64,
    /// Provisional (#880): a single pass that failed and was laid out again by the other pipeline: the time of the attempt,
    /// whose stage times are not kept.
    pub abandoned: f64,
    /// Provisional (#880): the part of a layout after the layout proper (routes routed again, the choice of the routing
    /// engine), without the phases it names itself.
    pub reroute: f64,
    /// Provisional (#880): the geometry check and the snapshot made of a placement and its routes.
    pub assembly: f64,
    /// Provisional (#880): the corridor-clearance gaps (`requiredClearance`), outside `routing`.
    pub corridor_gaps: f64,
    /// Provisional (#880): an import's selection, structure and first projection, before its layout.
    pub prepare: f64,
    /// `elkLayout` (#152): translating the ELK graph and writing the result back, outside `layout`.
    pub elk_translation: f64,
    /// Refinement on request, outside `layout`.
    pub refinement: f64,
    /// A batch commit (#497): computing the net change, then applying it (`change`, which includes its layout).
    pub batch_net: f64,
    pub batch_change: f64,
}

impl Phases {
    /// Provisional (#880): the time the phases account for, without counting a phase twice. `placement` holds `organic_stress`
    /// and `separation`; `routing` holds `plan` to `finalization`; `port_resolution` is part of `repair` and `routing`.
    pub fn accounted(&self) -> f64 {
        self.placement
            + self.repair
            + self.routing
            + self.buses
            + self.edge_styles
            + self.exchange
            + self.finishing
            + self.abandoned
            + self.reroute
            + self.assembly
            + self.corridor_gaps
            + self.prepare
            + self.elk_translation
            + self.refinement
    }
}

static SPENT: Mutex<Phases> = Mutex::new(Phases {
    layout: 0.,
    placement: 0.,
    organic_stress: 0.,
    separation: 0.,
    repair: 0.,
    port_resolution: 0.,
    routing: 0.,
    plan: 0.,
    channel_growth: 0.,
    construction: 0.,
    fallback_routing: 0.,
    finalization: 0.,
    buses: 0.,
    edge_styles: 0.,
    exchange: 0.,
    finishing: 0.,
    abandoned: 0.,
    reroute: 0.,
    assembly: 0.,
    corridor_gaps: 0.,
    prepare: 0.,
    elk_translation: 0.,
    refinement: 0.,
    batch_net: 0.,
    batch_change: 0.,
});

/// Installs the host's clock (milliseconds from any fixed origin). The first one installed stays.
pub fn install(now: fn() -> f64) {
    let _ = NOW.set(now);
}

/// The host clock's time in ms, or `None` without a clock.
pub fn now() -> Option<f64> {
    NOW.get().map(|f| f())
}

/// Adds the times of one layout.
pub fn add(phases: Phases) {
    if let Ok(mut spent) = SPENT.lock() {
        spent.layout += phases.layout;
        spent.placement += phases.placement;
        spent.organic_stress += phases.organic_stress;
        spent.separation += phases.separation;
        spent.repair += phases.repair;
        spent.port_resolution += phases.port_resolution;
        spent.routing += phases.routing;
        spent.plan += phases.plan;
        spent.channel_growth += phases.channel_growth;
        spent.construction += phases.construction;
        spent.fallback_routing += phases.fallback_routing;
        spent.finalization += phases.finalization;
        spent.buses += phases.buses;
        spent.edge_styles += phases.edge_styles;
        spent.exchange += phases.exchange;
        spent.finishing += phases.finishing;
        spent.abandoned += phases.abandoned;
        spent.reroute += phases.reroute;
        spent.assembly += phases.assembly;
        spent.corridor_gaps += phases.corridor_gaps;
        spent.prepare += phases.prepare;
        spent.elk_translation += phases.elk_translation;
        spent.refinement += phases.refinement;
        spent.batch_net += phases.batch_net;
        spent.batch_change += phases.batch_change;
    }
}

/// Provisional (#880): the time the phases added so far account for (`Phases::accounted`), to read a stretch's own phases.
pub fn spent_accounted() -> f64 {
    SPENT.lock().map(|spent| spent.accounted()).unwrap_or(0.)
}

/// The times added since the last `take`, and starts again from 0.
pub fn take() -> Phases {
    SPENT
        .lock()
        .map(|mut spent| std::mem::take(&mut *spent))
        .unwrap_or_default()
}

static MARKS: Mutex<Vec<(&'static str, f64)>> = Mutex::new(Vec::new());
static COLLECT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Provisional (#513): marks are collected only after a measurement asks for them (the WASM module and the bins always install a clock,
/// so without this switch every request would add to `MARKS`). Off by default; the `overview_floor` example turns it on.
pub fn collect_marks(on: bool) {
    COLLECT.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// Provisional (#513): adds the time since `since` (a reading of `now`) to the named mark. The marks are for measurements: a
/// phase of an operation the phases above do not name (the overview's hierarchy, arrangement, arrays). Nothing without a clock.
pub fn mark(name: &'static str, since: Option<f64>) {
    if !COLLECT.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let (Some(start), Some(now)) = (since, now()) else {
        return;
    };
    if let Ok(mut marks) = MARKS.lock() {
        match marks.iter_mut().find(|(n, _)| *n == name) {
            Some((_, ms)) => *ms += now - start,
            None => marks.push((name, now - start)),
        }
    }
}

/// The marks added since the last call, in order of first use, and starts again from none.
pub fn take_marks() -> Vec<(&'static str, f64)> {
    MARKS
        .lock()
        .map(|mut marks| std::mem::take(&mut *marks))
        .unwrap_or_default()
}
