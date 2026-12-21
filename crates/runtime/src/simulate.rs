//! Provisional (ADR 0060, #888): the operation `simulate`, a force simulation of a flat view that the host steps and watches.
//! The state (positions, velocities, pins, alpha, the input log) lives in the session beside the snapshot and is never part
//! of it; the host owns the clock and pulls frames: `start`, `step`, `stop` (and `rest`, not built yet). A frame is positions
//! only (box centres, in the snapshot's box order), tagged with the revision, the layout version, the simulation's id and the
//! step. A change of the view (a new revision or layout version) ends the simulation: the next `step` is refused `stale`.
//! Refusals are answers `{"ok": false, "error": <code>, ...}` that name what is wrong; nothing is applied then.

use arqlet_layout::simulation::{
    node_spacing, Input, LoggedInput, SimError, SimOptions, Simulation, State,
};
use arqlet_model::Snapshot;
use serde_json::{json, Value};

/// The most boxes a simulation takes (`tooLarge` above; a request may ask for less). A sketch until it is set by
/// measurement (ADR 0060, slice 5).
pub const MAX_NODES: usize = 500;
/// The most steps one `step` call runs. A sketch until it is set by measurement.
pub const MAX_STEPS_PER_CALL: u64 = 100;

/// The simulation of a session: the counter of ids and the simulation that runs, if any.
#[derive(Default)]
pub(crate) struct Slot {
    next_id: u64,
    current: Option<Running>,
}

struct Running {
    id: u64,
    /// The ids of the boxes, in the snapshot's box order (sorted), the order of the frame's columns.
    ids: Vec<String>,
    sim: Simulation,
    revision: u64,
    layout_version: u64,
}

fn refuse(error: &str, fields: Value) -> Value {
    let mut answer = json!({"ok": false, "error": error});
    if let (Some(map), Some(extra)) = (answer.as_object_mut(), fields.as_object()) {
        map.extend(extra.clone());
    }
    answer
}

fn bad_request(message: &str) -> Value {
    refuse("badRequest", json!({"message": message}))
}

fn option_refusal(error: SimError) -> Value {
    match error {
        SimError::Dims("unsupported") => refuse(
            "unsupportedDims",
            json!({"option": "dims", "message": "dims 3 is not built yet: only dims 2 is accepted"}),
        ),
        SimError::Dims("invalid") => refuse(
            "badOptions",
            json!({"option": "dims", "message": "dims is 2 or 3"}),
        ),
        SimError::Option(name) => refuse("badOptions", json!({"option": name})),
        SimError::Dims(field) | SimError::Input(field) => {
            refuse("badInput", json!({"field": field}))
        }
    }
}

/// The options `o` (a partial object, camelCase keys) over `base`.
fn merge_options(base: &SimOptions, o: &Value) -> Result<SimOptions, Value> {
    let Some(map) = o.as_object() else {
        return Err(bad_request("options is an object"));
    };
    let mut options = base.clone();
    for (key, value) in map {
        let bad = || refuse("badOptions", json!({"option": key}));
        let number = || value.as_f64().ok_or_else(bad);
        let count = || value.as_u64().ok_or_else(bad);
        match key.as_str() {
            "dims" => options.dims = usize::try_from(count()?).map_err(|_| bad())?,
            "linkDistance" => options.link_distance = number()?,
            "linkStrength" => options.link_strength = number()?,
            "charge" => options.charge = number()?,
            "collideStrength" => options.collide_strength = number()?,
            "collideIterations" => {
                options.collide_iterations = usize::try_from(count()?).map_err(|_| bad())?
            }
            "collidePadding" => options.collide_padding = number()?,
            "xStrength" => options.x_strength = number()?,
            "yStrength" => options.y_strength = number()?,
            "velocityDecay" => options.velocity_decay = number()?,
            "alphaDecay" => options.alpha_decay = number()?,
            "alphaMin" => options.alpha_min = number()?,
            "alphaTarget" => options.alpha_target = number()?,
            "reheatAlpha" => options.reheat_alpha = number()?,
            "maxSteps" => options.max_steps = count()?,
            "seed" => options.seed = count()?,
            // zStrength and the depth are 3D options; theta, distanceMin and distanceMax belong to the later approximation.
            _ => return Err(bad()),
        }
    }
    options.validate().map_err(option_refusal)?;
    Ok(options)
}

fn frame(running: &Running, first: bool) -> Value {
    let sim = &running.sim;
    let mut answer = json!({
        "ok": true, "op": "simulate", "id": running.id, "step": sim.step_count(), "alpha": sim.alpha(),
        "state": match sim.state() { State::Running => "running", State::Cooled => "cooled" },
        "revision": running.revision, "layoutVersion": running.layout_version,
        "dims": sim.options().dims, "anchor": "centre",
        "x": sim.column(0), "y": sim.column(1),
    });
    if first {
        answer["ids"] = json!(running.ids);
    }
    answer
}

/// The `expectedRevision` and `expectedLayoutVersion` of the request against the snapshot's (both default to it).
fn check_expected(snapshot: &Snapshot, v: &Value) -> Option<Value> {
    let named = |key: &str| v.get(key).filter(|x| !x.is_null());
    let (r, l) = (named("expectedRevision"), named("expectedLayoutVersion"));
    if r.is_some_and(|x| x.as_u64() != Some(snapshot.revision))
        || l.is_some_and(|x| x.as_u64() != Some(snapshot.layout_version))
    {
        return Some(refuse(
            "stale",
            json!({"revision": snapshot.revision, "layoutVersion": snapshot.layout_version,
                "expectedRevision": r, "expectedLayoutVersion": l,
                "message": format!("Stale simulate request: expected revision {} and layoutVersion {}, the session is at revision {} and layoutVersion {}",
                    r.map_or("-".into(), Value::to_string), l.map_or("-".into(), Value::to_string),
                    snapshot.revision, snapshot.layout_version)}),
        ));
    }
    None
}

/// The operation, on the snapshot the session holds.
pub(crate) fn run(slot: &mut Slot, snapshot: &Snapshot, v: &Value) -> Result<Value, String> {
    Ok(match v["action"].as_str() {
        Some("start") => start(slot, snapshot, v),
        Some("step") => step(slot, snapshot, v),
        Some("stop") => stop(slot, v),
        Some("rest") => rest(slot, v),
        _ => bad_request("simulate needs an action: start, step, stop or rest"),
    })
}

fn start(slot: &mut Slot, snapshot: &Snapshot, v: &Value) -> Value {
    if let Some(stale) = check_expected(snapshot, v) {
        return stale;
    }
    if let Some(from) = v.get("from").filter(|f| !f.is_null()) {
        if from != "layout" {
            return bad_request("from is \"layout\" (a simulation from a seed is not built yet)");
        }
    }
    let bound = match v.get("maxNodes").filter(|m| !m.is_null()) {
        None => MAX_NODES,
        Some(m) => match m.as_u64().and_then(|m| usize::try_from(m).ok()) {
            Some(m) if (1..=MAX_NODES).contains(&m) => m,
            _ => return bad_request(&format!("maxNodes is a whole number from 1 to {MAX_NODES}")),
        },
    };
    if let Some(running) = &slot.current {
        let ended = running.revision != snapshot.revision
            || running.layout_version != snapshot.layout_version;
        if !ended && v["replace"].as_bool() != Some(true) {
            return refuse(
                "running",
                json!({"id": running.id, "message": "a simulation runs: step or stop it, or start with replace: true"}),
            );
        }
    }
    let nodes = snapshot.boxes.len();
    if snapshot.graph.nodes.iter().any(|n| n.parent_id.is_some())
        || !snapshot.collapsed_ids.is_empty()
    {
        return refuse(
            "notFlat",
            json!({"message": "a simulation takes a flat view: this one has containers"}),
        );
    }
    if nodes > bound {
        return refuse(
            "tooLarge",
            json!({"nodes": nodes, "maxNodes": bound,
                "message": format!("the view has {nodes} boxes, a simulation takes at most {bound}")}),
        );
    }
    // The ids and the centres, in the snapshot's box order.
    let ids: Vec<String> = snapshot.boxes.keys().cloned().collect();
    let extent: Vec<(f64, f64)> = snapshot
        .boxes
        .values()
        .map(|b| (b.width, b.height))
        .collect();
    let positions: Vec<Vec<f64>> = snapshot
        .boxes
        .values()
        .map(|b| vec![b.x + b.width / 2., b.y + b.height / 2.])
        .collect();
    let index = |id: &str| ids.binary_search_by(|k| k.as_str().cmp(id)).ok();
    let edges: Vec<(usize, usize)> = snapshot
        .graph
        .edges
        .iter()
        .filter_map(|e| Some((index(&e.source)?, index(e.target.as_deref()?)?)))
        .collect();
    let pinned: Vec<usize> = snapshot
        .options
        .pins
        .keys()
        .filter_map(|k| index(k))
        .collect();
    let base = SimOptions::organic(node_spacing(&extent));
    let options = match v.get("options").filter(|o| !o.is_null()) {
        Some(o) => match merge_options(&base, o) {
            Ok(o) => o,
            Err(refusal) => return refusal,
        },
        None => base,
    };
    let sim = match Simulation::new(&positions, &extent, &edges, &pinned, options) {
        Ok(sim) => sim,
        Err(e) => return option_refusal(e),
    };
    slot.next_id += 1;
    let running = Running {
        id: slot.next_id,
        ids,
        sim,
        revision: snapshot.revision,
        layout_version: snapshot.layout_version,
    };
    let answer = frame(&running, true);
    slot.current = Some(running);
    answer
}

/// The simulation of the request's `id`, or the refusal (`unknownSimulation`: none, another, or one that was stopped).
fn find<'a>(slot: &'a mut Slot, v: &Value) -> Result<&'a mut Running, Value> {
    let Some(id) = v.get("id").and_then(Value::as_u64) else {
        return Err(bad_request("id is the number a start answered"));
    };
    match slot.current.as_mut() {
        Some(running) if running.id == id => Ok(running),
        _ => Err(refuse(
            "unknownSimulation",
            json!({"id": id, "message": "no simulation with this id runs (it was stopped, replaced or never started)"}),
        )),
    }
}

fn step(slot: &mut Slot, snapshot: &Snapshot, v: &Value) -> Value {
    let running = match find(slot, v) {
        Ok(r) => r,
        Err(refusal) => return refusal,
    };
    if let Some(stale) = check_expected(snapshot, v) {
        return stale;
    }
    if running.revision != snapshot.revision || running.layout_version != snapshot.layout_version {
        return refuse(
            "stale",
            json!({"revision": snapshot.revision, "layoutVersion": snapshot.layout_version,
                "simulation": {"revision": running.revision, "layoutVersion": running.layout_version},
                "message": "the view changed after this simulation started: start a new one"}),
        );
    }
    let steps = match v.get("steps").filter(|s| !s.is_null()) {
        None => 1,
        Some(s) => match s.as_u64() {
            Some(s) if s >= 1 => s,
            _ => return bad_request("steps is a whole number of at least 1"),
        },
    };
    if steps > MAX_STEPS_PER_CALL {
        return refuse(
            "tooManySteps",
            json!({"steps": steps, "maxStepsPerCall": MAX_STEPS_PER_CALL,
                "message": format!("a call runs at most {MAX_STEPS_PER_CALL} steps")}),
        );
    }
    let inputs = match parse_inputs(running, v.get("inputs"), steps) {
        Ok(inputs) => inputs,
        Err(refusal) => return refusal,
    };
    match running.sim.step(steps, &inputs) {
        Ok(()) => frame(running, false),
        Err(e) => option_refusal(e),
    }
}

/// The inputs of a step call, each with the step it takes effect at (the counter now when `atStep` is left out).
fn parse_inputs(
    running: &Running,
    inputs: Option<&Value>,
    steps: u64,
) -> Result<Vec<LoggedInput>, Value> {
    let Some(inputs) = inputs.filter(|i| !i.is_null()) else {
        return Ok(Vec::new());
    };
    let Some(list) = inputs.as_array() else {
        return Err(bad_request("inputs is a list"));
    };
    let counter = running.sim.step_count();
    let mut options = running.sim.options().clone();
    let node = |name: &Value| -> Result<usize, Value> {
        let id = name
            .as_str()
            .ok_or_else(|| refuse("badInput", json!({"field": "node"})))?;
        running
            .ids
            .binary_search_by(|k| k.as_str().cmp(id))
            .map_err(|_| refuse("unknownNode", json!({"node": id})))
    };
    let mut out = Vec::with_capacity(list.len());
    for input in list {
        let Some(map) = input.as_object() else {
            return Err(refuse("badInput", json!({"field": "inputs"})));
        };
        let at_step = match map.get("atStep").filter(|a| !a.is_null()) {
            None => counter,
            Some(a) => a
                .as_u64()
                .ok_or_else(|| refuse("badInput", json!({"field": "atStep"})))?,
        };
        if at_step < counter || at_step > counter + steps {
            return Err(refuse(
                "badInput",
                json!({"field": "atStep", "step": counter,
                    "message": format!("atStep is from the counter {counter} to {}", counter + steps)}),
            ));
        }
        let kinds: Vec<&str> = ["pin", "release", "reheat", "options"]
            .into_iter()
            .filter(|k| map.contains_key(*k))
            .collect();
        let [kind] = kinds[..] else {
            return Err(refuse(
                "badInput",
                json!({"field": "inputs", "message": "an input has one of pin, release, reheat or options"}),
            ));
        };
        let value = &map[kind];
        let input = match kind {
            "pin" => {
                let Some(pin) = value.as_object() else {
                    return Err(refuse("badInput", json!({"field": "pin"})));
                };
                let coordinate = |key: &str| {
                    pin.get(key)
                        .and_then(Value::as_f64)
                        .ok_or_else(|| refuse("badInput", json!({"field": key})))
                };
                if pin.get("z").is_some_and(|z| !z.is_null()) {
                    return Err(refuse(
                        "badInput",
                        json!({"field": "dims", "message": "a pin with z needs dims 3"}),
                    ));
                }
                let at = vec![coordinate("x")?, coordinate("y")?];
                Input::Pin {
                    node: node(pin.get("node").unwrap_or(&Value::Null))?,
                    at,
                }
            }
            "release" => Input::Release { node: node(value)? },
            "reheat" => Input::Reheat {
                alpha: match value {
                    Value::Null => None,
                    Value::Bool(true) => None,
                    other => Some(
                        other
                            .as_f64()
                            .filter(|a| (0. ..=1.).contains(a))
                            .ok_or_else(|| refuse("badInput", json!({"field": "reheat"})))?,
                    ),
                },
            },
            _ => {
                options = merge_options(&options, value)?;
                Input::Options(Box::new(options.clone()))
            }
        };
        out.push(LoggedInput { at_step, input });
    }
    Ok(out)
}

fn stop(slot: &mut Slot, v: &Value) -> Value {
    if let Err(refusal) = find(slot, v) {
        return refusal;
    }
    match slot.current.take() {
        Some(running) => {
            let mut last = frame(&running, false);
            last["stopped"] = json!(true);
            last
        }
        None => bad_request("no simulation"),
    }
}

fn rest(slot: &mut Slot, v: &Value) -> Value {
    if let Err(refusal) = find(slot, v) {
        return refusal;
    }
    refuse(
        "notYet",
        json!({"message": "rest (the finish: repair, ports, routing) is not built yet; keep the last frame or stop the simulation"}),
    )
}
