//! The stepper of the force simulation (ADR 0060, provisional): state over `dims` axes, a d3-force style alpha schedule, the
//! organic link and collision forces (`forces`), an exact many-body charge, a per-axis pull, pins, and an input log applied at
//! step boundaries. Pure, synchronous and deterministic: no clock, no threads, no I/O. Only `dims` 2 is accepted for now.

use crate::forces;
use arqlet_model::math::PortableMath;

/// The default node clearance, the same as the organic refinement's (`organic::GAP`).
pub const CLEARANCE: f64 = crate::organic::GAP;

/// The link distance of `SimOptions::organic` as a multiple of the node spacing.
pub const LINK_FACTOR: f64 = 2.2;

/// The node spacing the organic refinement uses for boxes of these sizes: the mean of (width + height) / 2, plus the clearance.
/// `SimOptions::organic` takes it as the link distance.
pub fn node_spacing(extent: &[(f64, f64)]) -> f64 {
    if extent.is_empty() {
        return 1.;
    }
    extent
        .iter()
        .map(|(w, h)| (w + h) / 2. + CLEARANCE)
        .sum::<f64>()
        / extent.len() as f64
}

/// The factors `clear_lines` spreads the drawing by, in turn, while the push does not come to rest.
const CLEAR_SPREAD: [f64; 6] = [1.1, 1.2, 1.35, 1.5, 1.75, 2.];

/// Pushes the boxes off the straight lines between the centres of linked boxes, and keeps the gap between boxes (provisional,
/// #1086): the organic refinement's last ticks without its springs and repulsion, so the shape of the drawing stays. The finish
/// of a simulation at rest runs it before the repair, which clears a line through a node one trial scan at a time. In a frame
/// too dense for the push to come to rest (it only moves a box into the way of another line), the drawing is spread out about
/// its centre by the smallest of `CLEAR_SPREAD` at which it does; a uniform spread keeps every crossing. `positions` are the
/// centres, `extent` the box sizes, `pinned` the boxes that stay. Pure and deterministic.
pub fn clear_lines(
    positions: &mut [(f64, f64)],
    extent: &[(f64, f64)],
    edges: &[(usize, usize)],
    pinned: &[bool],
) {
    let first = positions.to_vec();
    if crate::organic::clear_lines(positions, edges, extent, pinned).is_some() || first.is_empty() {
        return;
    }
    let n = first.len() as f64;
    let (cx, cy) = first
        .iter()
        .fold((0., 0.), |(a, b), p| (a + p.0 / n, b + p.1 / n));
    for factor in CLEAR_SPREAD {
        for (k, at) in positions.iter_mut().enumerate() {
            *at = if pinned[k] {
                first[k]
            } else {
                (
                    cx + (first[k].0 - cx) * factor,
                    cy + (first[k].1 - cy) * factor,
                )
            };
        }
        if crate::organic::clear_lines(positions, edges, extent, pinned).is_some() {
            return;
        }
    }
}

/// Why a request to the simulation is refused. `Dims` and `Option` name the offending field.
#[derive(Clone, Debug, PartialEq)]
pub enum SimError {
    /// `dims` is not 2 or 3 (`Invalid`), or 3 while the 3D slice is not built (`Unsupported`).
    Dims(&'static str),
    /// An option is out of range; names the option.
    Option(&'static str),
    /// A node index is out of range, or an input names an earlier step than the counter.
    Input(&'static str),
}

/// The options of a simulation; the names are d3-force's where the meaning is the same.
#[derive(Clone, Debug, PartialEq)]
pub struct SimOptions {
    pub dims: usize,
    pub link_distance: f64,
    pub link_strength: f64,
    /// d3's many-body `strength`: negative repels.
    pub charge: f64,
    pub collide_strength: f64,
    pub collide_iterations: usize,
    pub collide_padding: f64,
    pub x_strength: f64,
    pub y_strength: f64,
    pub velocity_decay: f64,
    pub alpha_decay: f64,
    pub alpha_min: f64,
    pub alpha_target: f64,
    /// The alpha a `reheat` input without a value sets.
    pub reheat_alpha: f64,
    /// A simulation ends (cools) at this many steps at the latest.
    pub max_steps: u64,
    /// Seeds the generator that separates coincident nodes.
    pub seed: u64,
}

impl SimOptions {
    /// The defaults of the organic force refinement for the node spacing `length` (ADR 0060 section 5); the schedule is
    /// d3's (300 steps from 1 to `alpha_min`). Provisional until measured.
    pub fn organic(length: f64) -> Self {
        // 2.2 times the spacing: measured (`benchmarks/results/simulate-*.md`), at the spacing itself the drawing at rest is
        // too dense for the repair and the router (lines through nodes from about 100 boxes).
        let distance = LINK_FACTOR * length;
        Self {
            dims: 2,
            link_distance: distance,
            link_strength: 1.,
            charge: -distance * distance / 44.,
            collide_strength: 0.7,
            collide_iterations: 1,
            collide_padding: CLEARANCE,
            x_strength: 0.05,
            y_strength: 0.05,
            velocity_decay: 0.4,
            alpha_decay: 1. - 0.001f64.p_powf(1. / 300.),
            alpha_min: 0.001,
            alpha_target: 0.,
            reheat_alpha: 0.3,
            max_steps: 1000,
            seed: 1,
        }
    }

    /// Checks the options; the error names the first one that is out of range.
    pub fn validate(&self) -> Result<(), SimError> {
        match self.dims {
            2 => {}
            3 => return Err(SimError::Dims("unsupported")),
            _ => return Err(SimError::Dims("invalid")),
        }
        let finite = |v: f64| v.is_finite();
        let checks: [(&'static str, bool); 15] = [
            (
                "linkDistance",
                finite(self.link_distance) && self.link_distance > 0.,
            ),
            (
                "linkStrength",
                finite(self.link_strength) && self.link_strength >= 0.,
            ),
            ("charge", finite(self.charge) && self.charge <= 0.),
            (
                "collideStrength",
                finite(self.collide_strength) && self.collide_strength >= 0.,
            ),
            ("collideIterations", self.collide_iterations <= 16),
            (
                "collidePadding",
                finite(self.collide_padding) && self.collide_padding >= 0.,
            ),
            (
                "xStrength",
                finite(self.x_strength) && self.x_strength >= 0.,
            ),
            (
                "yStrength",
                finite(self.y_strength) && self.y_strength >= 0.,
            ),
            (
                "velocityDecay",
                finite(self.velocity_decay) && (0. ..1.).contains(&self.velocity_decay),
            ),
            (
                "alphaDecay",
                finite(self.alpha_decay) && self.alpha_decay > 0. && self.alpha_decay <= 1.,
            ),
            (
                "alphaMin",
                finite(self.alpha_min) && self.alpha_min > 0. && self.alpha_min < 1.,
            ),
            (
                "alphaTarget",
                finite(self.alpha_target) && (0. ..=1.).contains(&self.alpha_target),
            ),
            (
                "reheatAlpha",
                finite(self.reheat_alpha) && (0. ..=1.).contains(&self.reheat_alpha),
            ),
            ("maxSteps", self.max_steps > 0),
            ("seed", true),
        ];
        match checks.iter().find(|(_, ok)| !ok) {
            Some((name, _)) => Err(SimError::Option(name)),
            None => Ok(()),
        }
    }
}

/// What an input does at a step boundary.
#[derive(Clone, Debug, PartialEq)]
pub enum Input {
    /// Fixes a node at a position (all `dims` coordinates) with zero velocity.
    Pin {
        node: usize,
        at: Vec<f64>,
    },
    Release {
        node: usize,
    },
    /// Sets alpha (the options' `reheat_alpha` without a value).
    Reheat {
        alpha: Option<f64>,
    },
    /// Replaces the options (the host merges its partial options over the current ones).
    Options(Box<SimOptions>),
}

/// An input with the step counter it takes effect at (the state after step `at_step` includes it).
#[derive(Clone, Debug, PartialEq)]
pub struct LoggedInput {
    pub at_step: u64,
    pub input: Input,
}

/// Whether the simulation still moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Running,
    Cooled,
}

/// The state of a simulation: positions and velocities (`dims` components per node, node-major), pins, alpha, the step counter,
/// the options and the log of the inputs applied so far. The state after step `s` is a function of the start, the options and
/// the log.
#[derive(Clone, Debug)]
pub struct Simulation {
    options: SimOptions,
    n: usize,
    x: Vec<f64>,
    v: Vec<f64>,
    fixed: Vec<bool>,
    extent: Vec<(f64, f64)>,
    edges: Vec<(usize, usize)>,
    degree: Vec<usize>,
    max_extent: f64,
    /// The target of the per-axis pull: the centre of the start bounding box.
    target: Vec<f64>,
    alpha: f64,
    step: u64,
    log: Vec<LoggedInput>,
}

/// SplitMix64: the generator for the separation of coincident nodes (`u64` arithmetic only).
fn splitmix(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

impl Simulation {
    /// Starts at `positions` (centres, one `[x, y]`-style slice of `dims` components per node), with the box sizes `extent`
    /// (width, height), the edges as node indices (self-loops and parallel edges allowed, direction irrelevant to the forces)
    /// and the nodes that start `pinned`. Alpha is 1 and the counter 0.
    pub fn new(
        positions: &[Vec<f64>],
        extent: &[(f64, f64)],
        edges: &[(usize, usize)],
        pinned: &[usize],
        options: SimOptions,
    ) -> Result<Self, SimError> {
        options.validate()?;
        let n = positions.len();
        let dims = options.dims;
        if extent.len() != n {
            return Err(SimError::Input("extent"));
        }
        if positions
            .iter()
            .any(|p| p.len() != dims || p.iter().any(|c| !c.is_finite()))
        {
            return Err(SimError::Dims("positions"));
        }
        if edges.iter().any(|&(a, b)| a >= n || b >= n) || pinned.iter().any(|&p| p >= n) {
            return Err(SimError::Input("node"));
        }
        let mut x: Vec<f64> = positions.iter().flatten().copied().collect();
        let mut degree = vec![0usize; n];
        for &(a, b) in edges {
            degree[a] += 1;
            degree[b] += 1;
        }
        let target = (0..dims)
            .map(|axis| {
                let (lo, hi) = (0..n).fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), i| {
                    (lo.min(x[i * dims + axis]), hi.max(x[i * dims + axis]))
                });
                if n == 0 {
                    0.
                } else {
                    (lo + hi) / 2.
                }
            })
            .collect();
        // Coincident nodes are separated by a small seeded offset, in index order, so the repulsion has a direction.
        let mut rng = options.seed;
        for i in 1..n {
            let same = (0..i).any(|j| (0..dims).all(|a| x[j * dims + a] == x[i * dims + a]));
            if same {
                for a in 0..dims {
                    let r = (splitmix(&mut rng) >> 11) as f64 / (1u64 << 53) as f64;
                    x[i * dims + a] += (r - 0.5) * 2.;
                }
            }
        }
        let mut fixed = vec![false; n];
        for &p in pinned {
            fixed[p] = true;
        }
        let max_extent = extent.iter().map(|(w, h)| w.max(*h)).fold(0., f64::max);
        Ok(Self {
            options,
            n,
            v: vec![0.; n * dims],
            x,
            fixed,
            extent: extent.to_vec(),
            edges: edges.to_vec(),
            degree,
            max_extent,
            target,
            alpha: 1.,
            step: 0,
            log: Vec::new(),
        })
    }

    pub fn alpha(&self) -> f64 {
        self.alpha
    }

    pub fn step_count(&self) -> u64 {
        self.step
    }

    pub fn options(&self) -> &SimOptions {
        &self.options
    }

    /// The inputs applied so far, with the step each took effect at.
    pub fn log(&self) -> &[LoggedInput] {
        &self.log
    }

    pub fn state(&self) -> State {
        if self.alpha < self.options.alpha_min || self.step >= self.options.max_steps {
            State::Cooled
        } else {
            State::Running
        }
    }

    /// The position of node `i` on `axis` (0 is x, 1 is y).
    pub fn position(&self, i: usize, axis: usize) -> f64 {
        self.x[i * self.options.dims + axis]
    }

    /// One column of the positions (`axis` 0 is x, 1 is y), in node order.
    pub fn column(&self, axis: usize) -> Vec<f64> {
        (0..self.n).map(|i| self.position(i, axis)).collect()
    }

    /// Whether node `i` is pinned.
    pub fn is_pinned(&self, i: usize) -> bool {
        self.fixed[i]
    }

    /// Runs up to `steps` steps (fewer when the simulation cools first). Every input is applied when the counter reaches its
    /// `at_step`; one that lies beyond the last step taken is applied at the counter reached. An input before the counter,
    /// an unknown node or invalid options refuse the whole call before anything changes. The state after a call is the
    /// same for any split of the same steps and inputs into calls.
    pub fn step(&mut self, steps: u64, inputs: &[LoggedInput]) -> Result<(), SimError> {
        let dims = self.options.dims;
        let mut pending: Vec<&LoggedInput> = Vec::with_capacity(inputs.len());
        for input in inputs {
            if input.at_step < self.step {
                return Err(SimError::Input("atStep"));
            }
            match &input.input {
                Input::Pin { node, at } => {
                    if *node >= self.n {
                        return Err(SimError::Input("node"));
                    }
                    if at.len() != dims || at.iter().any(|c| !c.is_finite()) {
                        return Err(SimError::Dims("pin"));
                    }
                }
                Input::Release { node } if *node >= self.n => return Err(SimError::Input("node")),
                Input::Reheat { alpha: Some(a) } if !(0. ..=1.).contains(a) => {
                    return Err(SimError::Input("reheat"))
                }
                Input::Options(o) => o.validate()?,
                _ => {}
            }
            pending.push(input);
        }
        pending.sort_by_key(|i| i.at_step);
        let mut next = 0;
        let mut taken = 0u64;
        loop {
            while next < pending.len() && pending[next].at_step <= self.step {
                self.apply(pending[next]);
                next += 1;
            }
            if taken >= steps || self.state() == State::Cooled {
                break;
            }
            self.tick();
            taken += 1;
        }
        // Inputs beyond the steps taken (a simulation that cooled first) take effect at the counter reached.
        while next < pending.len() {
            self.apply(pending[next]);
            next += 1;
        }
        Ok(())
    }

    /// The frames of a recorded run: a new simulation from the same start, `steps` steps, the whole `log` applied.
    pub fn replay(
        positions: &[Vec<f64>],
        extent: &[(f64, f64)],
        edges: &[(usize, usize)],
        pinned: &[usize],
        options: SimOptions,
        log: &[LoggedInput],
        steps: u64,
    ) -> Result<Self, SimError> {
        let mut sim = Self::new(positions, extent, edges, pinned, options)?;
        sim.step(steps, log)?;
        Ok(sim)
    }

    fn apply(&mut self, logged: &LoggedInput) {
        let dims = self.options.dims;
        match &logged.input {
            Input::Pin { node, at } => {
                self.fixed[*node] = true;
                for a in 0..dims {
                    self.x[node * dims + a] = at[a];
                    self.v[node * dims + a] = 0.;
                }
            }
            Input::Release { node } => self.fixed[*node] = false,
            Input::Reheat { alpha } => self.alpha = alpha.unwrap_or(self.options.reheat_alpha),
            Input::Options(o) => self.options = (**o).clone(),
        }
        // The log keeps the step the input took effect at, which is the counter now.
        self.log.push(LoggedInput {
            at_step: self.step,
            input: logged.input.clone(),
        });
    }

    /// One step: the alpha update, the forces, the velocity decay and the move.
    fn tick(&mut self) {
        let o = &self.options;
        let (n, dims) = (self.n, o.dims);
        self.alpha += (o.alpha_target - self.alpha) * o.alpha_decay;
        let alpha = self.alpha;
        // The shared forces work on (x, y) pairs; dims 2 is the only dimension accepted.
        let x2: Vec<(f64, f64)> = (0..n).map(|i| (self.x[i * 2], self.x[i * 2 + 1])).collect();
        let mut v2: Vec<(f64, f64)> = (0..n).map(|i| (self.v[i * 2], self.v[i * 2 + 1])).collect();
        forces::link_force(
            &x2,
            &mut v2,
            &self.edges,
            &[],
            &self.degree,
            o.link_distance,
            alpha * o.link_strength,
        );
        // Many-body charge, exact: every pair once, in index order (d3's distanceMin 1).
        let k = o.charge * alpha;
        for i in 0..n {
            for j in i + 1..n {
                let (dx, dy) = (x2[j].0 - x2[i].0, x2[j].1 - x2[i].1);
                let l2 = dx * dx + dy * dy;
                if l2 == 0. {
                    continue;
                }
                let w = k / l2.max(1.);
                v2[i].0 += dx * w;
                v2[i].1 += dy * w;
                v2[j].0 -= dx * w;
                v2[j].1 -= dy * w;
            }
        }
        for _ in 0..o.collide_iterations {
            forces::collide_force(
                &x2,
                &mut v2,
                &self.extent,
                &self.fixed,
                o.collide_padding,
                o.collide_strength,
                self.max_extent,
            );
        }
        // The pull of every node toward the start box's centre, per axis.
        let strength = [o.x_strength, o.y_strength];
        for i in 0..n {
            v2[i].0 += (self.target[0] - x2[i].0) * strength[0] * alpha;
            v2[i].1 += (self.target[1] - x2[i].1) * strength[1] * alpha;
        }
        let keep = 1. - o.velocity_decay;
        for i in 0..n {
            for a in 0..dims {
                let k = i * dims + a;
                if self.fixed[i] {
                    self.v[k] = 0.;
                    continue;
                }
                self.v[k] = if a == 0 { v2[i].0 } else { v2[i].1 } * keep;
                self.x[k] += self.v[k];
            }
        }
        self.step += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LENGTH: f64 = 120.;

    /// A ring of `n` nodes with a chord, a parallel edge, a self-loop and a reversed edge (a cycle), from a spread start.
    fn ring(n: usize) -> (Vec<Vec<f64>>, Vec<(f64, f64)>, Vec<(usize, usize)>) {
        let positions = (0..n)
            .map(|i| {
                let t = i as f64 * 2.399963;
                vec![
                    (i as f64 + 1.).sqrt() * 40. * t.p_cos(),
                    (i as f64 + 1.).sqrt() * 40. * t.p_sin(),
                ]
            })
            .collect();
        let extent = (0..n).map(|i| (60. + (i % 3) as f64 * 10., 40.)).collect();
        let mut edges: Vec<(usize, usize)> = (0..n).map(|i| (i, (i + 1) % n)).collect();
        edges.extend([(0, n / 2), (0, 1), (3, 3), (2, 1)]);
        (positions, extent, edges)
    }

    fn sim(n: usize, pinned: &[usize]) -> Simulation {
        let (p, e, ed) = ring(n);
        Simulation::new(&p, &e, &ed, pinned, SimOptions::organic(LENGTH)).unwrap()
    }

    fn bits(s: &Simulation) -> Vec<u64> {
        [s.column(0), s.column(1)]
            .concat()
            .iter()
            .map(|c| c.to_bits())
            .collect()
    }

    fn fnv(values: &[u64]) -> u64 {
        values.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, v| {
            v.to_le_bytes()
                .iter()
                .fold(h, |h, b| (h ^ *b as u64).wrapping_mul(0x100_0000_01b3))
        })
    }

    fn at(step: u64, input: Input) -> LoggedInput {
        LoggedInput {
            at_step: step,
            input,
        }
    }

    #[test]
    fn alpha_cools_monotonically_to_the_minimum() {
        let mut s = sim(12, &[]);
        let mut last = s.alpha();
        assert_eq!((s.step_count(), last, s.state()), (0, 1., State::Running));
        let mut guard = 0;
        while s.state() == State::Running {
            s.step(1, &[]).unwrap();
            assert!(s.alpha() < last, "alpha rises at step {}", s.step_count());
            last = s.alpha();
            guard += 1;
            assert!(guard <= s.options().max_steps);
        }
        // d3's schedule: about 300 steps from 1 to alphaMin.
        assert!((295..=305).contains(&s.step_count()), "{}", s.step_count());
        // A cooled simulation does not move without an input.
        let before = bits(&s);
        s.step(10, &[]).unwrap();
        assert_eq!((bits(&s), s.step_count()), (before, guard));
    }

    #[test]
    fn the_last_steps_barely_move_and_no_coordinate_is_not_a_number() {
        let mut s = sim(12, &[]);
        s.step(298, &[]).unwrap();
        let a = (s.column(0), s.column(1));
        s.step(1, &[]).unwrap();
        let b = (s.column(0), s.column(1));
        assert!(a
            .0
            .iter()
            .chain(&a.1)
            .chain(&b.0)
            .chain(&b.1)
            .all(|c| c.is_finite()));
        let moved = |p: &Vec<f64>, q: &Vec<f64>| {
            p.iter()
                .zip(q)
                .map(|(a, b)| (a - b).abs())
                .fold(0., f64::max)
        };
        assert!(moved(&a.0, &b.0).max(moved(&a.1, &b.1)) < 0.5);
    }

    #[test]
    fn a_pinned_node_never_moves_and_a_pin_input_places_it_exactly() {
        let mut s = sim(12, &[4]);
        let start = (s.position(4, 0), s.position(4, 1));
        for _ in 0..40 {
            s.step(1, &[]).unwrap();
            assert_eq!((s.position(4, 0), s.position(4, 1)), start);
        }
        let pin = at(
            40,
            Input::Pin {
                node: 7,
                at: vec![123.5, -77.25],
            },
        );
        s.step(5, &[pin, at(40, Input::Reheat { alpha: Some(0.3) })])
            .unwrap();
        assert_eq!((s.position(7, 0), s.position(7, 1)), (123.5, -77.25));
        assert!(s.is_pinned(7));
        s.step(1, &[at(45, Input::Release { node: 7 })]).unwrap();
        assert!(!s.is_pinned(7));
        s.step(5, &[]).unwrap();
        assert_ne!((s.position(7, 0), s.position(7, 1)), (123.5, -77.25));
        // The log has what was applied, with the step it took effect at.
        let steps: Vec<u64> = s.log().iter().map(|l| l.at_step).collect();
        assert_eq!(steps, vec![40, 40, 45]);
    }

    #[test]
    fn a_reheat_input_sets_alpha_and_the_simulation_cools_again() {
        let mut s = sim(12, &[]);
        s.step(400, &[]).unwrap();
        assert_eq!(s.state(), State::Cooled);
        s.step(1, &[at(s.step_count(), Input::Reheat { alpha: None })])
            .unwrap();
        assert_eq!(s.state(), State::Running);
        assert!(s.alpha() < 0.3 && s.alpha() > 0.29, "{}", s.alpha());
        s.step(1000, &[]).unwrap();
        assert_eq!(s.state(), State::Cooled);
    }

    fn drag_log() -> Vec<LoggedInput> {
        vec![
            at(
                10,
                Input::Pin {
                    node: 2,
                    at: vec![50., 60.],
                },
            ),
            at(10, Input::Reheat { alpha: Some(0.9) }),
            at(
                30,
                Input::Pin {
                    node: 2,
                    at: vec![-40., 90.],
                },
            ),
            at(60, Input::Release { node: 2 }),
        ]
    }

    #[test]
    fn any_batching_of_the_steps_gives_the_same_state_and_replay_gives_the_recorded_one() {
        let log = drag_log();
        let mut whole = sim(12, &[]);
        whole.step(100, &log).unwrap();
        // A host that sends each input in the call that starts at its step, in calls of `call` steps.
        let batched = |call: u64| {
            let mut s = sim(12, &[]);
            let mut sent = 0;
            while s.step_count() < 100 {
                let from = s.step_count();
                let to = from + call.min(100 - from);
                let due: Vec<LoggedInput> = log
                    .iter()
                    .skip(sent)
                    .take_while(|l| l.at_step <= to)
                    .cloned()
                    .collect();
                sent += due.len();
                s.step(to - from, &due).unwrap();
            }
            s
        };
        for call in [1, 7, 33] {
            let s = batched(call);
            assert_eq!(bits(&s), bits(&whole), "calls of {call}");
            assert_eq!(s.alpha().to_bits(), whole.alpha().to_bits());
        }
        // The recorded log replays to the recorded state.
        let (p, e, ed) = ring(12);
        let replayed = Simulation::replay(
            &p,
            &e,
            &ed,
            &[],
            SimOptions::organic(LENGTH),
            whole.log(),
            100,
        )
        .unwrap();
        assert_eq!(bits(&replayed), bits(&whole));
        assert_eq!(replayed.log(), whole.log());
    }

    #[test]
    fn dims_other_than_two_are_refused_naming_dims_and_a_pin_must_match() {
        let (p, e, ed) = ring(6);
        for (dims, why) in [(3, "unsupported"), (4, "invalid"), (0, "invalid")] {
            let options = SimOptions {
                dims,
                ..SimOptions::organic(LENGTH)
            };
            let refused = Simulation::new(&p, &e, &ed, &[], options).err();
            assert_eq!(refused, Some(SimError::Dims(why)));
        }
        let mut s = sim(6, &[]);
        let before = bits(&s);
        let bad = at(
            0,
            Input::Pin {
                node: 0,
                at: vec![1., 2., 3.],
            },
        );
        assert_eq!(s.step(3, &[bad]), Err(SimError::Dims("pin")));
        assert_eq!(
            (bits(&s), s.step_count()),
            (before, 0),
            "a refused call changes nothing"
        );
    }

    #[test]
    fn refused_options_and_inputs_name_what_is_wrong() {
        let (p, e, ed) = ring(6);
        let named = |f: &dyn Fn(&mut SimOptions)| {
            let mut o = SimOptions::organic(LENGTH);
            f(&mut o);
            Simulation::new(&p, &e, &ed, &[], o).err()
        };
        assert_eq!(named(&|o| o.charge = 5.), Some(SimError::Option("charge")));
        assert_eq!(
            named(&|o| o.link_distance = 0.),
            Some(SimError::Option("linkDistance"))
        );
        assert_eq!(
            named(&|o| o.alpha_decay = f64::NAN),
            Some(SimError::Option("alphaDecay"))
        );
        let mut s = sim(6, &[]);
        s.step(5, &[]).unwrap();
        assert_eq!(
            s.step(1, &[at(2, Input::Release { node: 0 })]),
            Err(SimError::Input("atStep"))
        );
        assert_eq!(
            s.step(1, &[at(5, Input::Release { node: 9 })]),
            Err(SimError::Input("node"))
        );
    }

    #[test]
    fn the_two_dimensional_frames_are_recorded() {
        // The fingerprint of the positions after 1, 10 and 100 steps of the fixture; a change of the arithmetic (or of what
        // `dims` does to it) shows here. Recorded from the first run of this test, and again when the link distance became `LINK_FACTOR` times the spacing.
        let mut s = sim(12, &[]);
        let mut seen = Vec::new();
        for step in [1, 9, 90] {
            s.step(step, &[]).unwrap();
            seen.push(fnv(&bits(&s)));
        }
        assert_eq!(seen, RECORDED_FRAMES, "{seen:?}");
    }

    const RECORDED_FRAMES: [u64; 3] = [
        7564856698985204015,
        10711731585835062420,
        4891462031340611494,
    ];

    /// Three components (a triangle, a pair, a single node) from a spread start.
    fn parts() -> (Vec<Vec<f64>>, Vec<(f64, f64)>, Vec<(usize, usize)>) {
        let positions = vec![
            vec![-200., 0.],
            vec![-150., 40.],
            vec![-180., -50.],
            vec![200., 10.],
            vec![260., -30.],
            vec![0., 300.],
        ];
        (
            positions,
            vec![(60., 40.); 6],
            vec![(0, 1), (1, 2), (2, 0), (3, 4)],
        )
    }

    fn farthest(s: &Simulation) -> f64 {
        (0..6)
            .flat_map(|i| [s.position(i, 0).abs(), s.position(i, 1).abs()])
            .fold(0., f64::max)
    }

    #[test]
    fn the_per_axis_pull_holds_disconnected_components() {
        let (p, e, ed) = parts();
        let run = |pull: f64| {
            let options = SimOptions {
                x_strength: pull,
                y_strength: pull,
                charge: -2000.,
                ..SimOptions::organic(LENGTH)
            };
            let mut s = Simulation::new(&p, &e, &ed, &[], options).unwrap();
            s.step(2000, &[]).unwrap();
            s
        };
        // The start box has half extents 260 and 300. With the pull every centre stays inside it enlarged by a factor of 2
        // (479 measured); without it the repulsion throws them out (990 measured).
        let (held, free) = (farthest(&run(0.05)), farthest(&run(0.)));
        assert!(held < 300. * 2., "{held}");
        assert!(free > 300. * 2., "{free}");
    }

    #[test]
    fn coincident_nodes_are_separated_and_loops_and_parallel_edges_stay_finite() {
        let positions = vec![vec![0., 0.]; 5];
        let extent = vec![(50., 30.); 5];
        let edges = vec![(0, 0), (0, 1), (1, 0), (0, 1), (2, 3), (3, 4), (4, 2)];
        let mut s = Simulation::new(
            &positions,
            &extent,
            &edges,
            &[],
            SimOptions::organic(LENGTH),
        )
        .unwrap();
        s.step(400, &[]).unwrap();
        for i in 0..5 {
            assert!(s.position(i, 0).is_finite() && s.position(i, 1).is_finite());
            for j in i + 1..5 {
                let d = (s.position(i, 0) - s.position(j, 0)).abs()
                    + (s.position(i, 1) - s.position(j, 1)).abs();
                assert!(d > 1., "{i} and {j} coincide");
            }
        }
    }
}
