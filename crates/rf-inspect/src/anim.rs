//! The `Animation` domain: the transitions and keyframe animations that
//! run, and the animation clock (pause, slow down, seek, replay).

use crate::agent::{Agent, Error, Outcome, Params, node_id};
use renderfi::{AnimationInfo, AnimationKind, DeclState, Easing, NodeId, Ui};
use rf_util::Json;

/// The rule that gives a node the declaration a running animation comes
/// from: the strongest active one of `names`. Its style id, file, line and
/// selectors.
fn source_rule(ui: &Ui, node: NodeId, names: &[&str]) -> Json {
    let styles = ui.matched_styles(node);
    let rules = styles.own.iter().chain(styles.rules.iter().rev());
    for r in rules {
        if r.declarations.iter().any(|d| names.contains(&d.name.as_str()) && d.state != DeclState::Disabled) {
            let mut j = Json::obj([("styleId", crate::agent::style_id(ui, &r.target).into()), ("selector", r.selectors.as_str().into())]);
            if let Some(f) = &r.file {
                j.set("sourceURL", f.as_str());
            }
            if r.line > 0 {
                j.set("line", r.line);
            }
            return j;
        }
    }
    Json::Null
}

/// The easing as numbers, for a tool that draws its curve.
fn curve_json(e: Easing) -> Json {
    match e {
        Easing::Linear => Json::obj([("type", "linear".into())]),
        Easing::CubicBezier(a, b, c, d) => Json::obj([("type", "cubic-bezier".into()), ("points", Json::arr([a, b, c, d]))]),
        Easing::Steps(n) => Json::obj([("type", "steps".into()), ("steps", n.into()), ("jumpStart", false.into())]),
        Easing::StepsStart(n) => Json::obj([("type", "steps".into()), ("steps", n.into()), ("jumpStart", true.into())]),
        Easing::Points(_) => Json::obj([("type", "linear-points".into()), ("points", Json::arr(e.points().into_iter().flat_map(|(x, y)| [x, y])))]),
    }
}

fn animation_json(ui: &Ui, a: &AnimationInfo) -> Json {
    let transition = a.kind == AnimationKind::Transition;
    let kind = if transition { "transition" } else { "animation" };
    let state = if a.finished {
        "finished"
    } else if a.paused {
        "paused"
    } else {
        "running"
    };
    let names: &[&str] = if transition { &["transition", "transition-property"] } else { &["animation", "animation-name"] };
    let mut j = Json::obj([
        ("id", format!("{}/{kind}/{}", a.node.0, a.name).into()),
        ("nodeId", node_id(a.node)),
        ("description", ui.describe(a.node).into()),
        ("kind", kind.into()),
        ("name", a.name.as_str().into()),
        ("properties", Json::arr(a.properties.iter().map(String::as_str))),
        ("from", a.from.as_str().into()),
        ("to", a.to.as_str().into()),
        ("startTime", a.start.into()),
        ("delay", a.delay.into()),
        ("duration", a.duration.into()),
        ("easing", a.easing.css().into()),
        ("curve", curve_json(a.easing)),
        ("iterations", a.iterations.map_or(Json::Null, Json::from)),
        ("iteration", a.iteration.into()),
        ("progress", a.progress.into()),
        ("currentTime", a.elapsed.into()),
        ("direction", a.direction.into()),
        ("fill", a.fill.into()),
        ("playState", state.into()),
        ("source", source_rule(ui, a.node, names)),
    ]);
    if a.line > 0 {
        j.set("keyframesLine", a.line);
    }
    j
}

fn clock_json(ui: &Ui) -> Json {
    let c = ui.animation_clock();
    Json::obj([("time", c.time.into()), ("playbackRate", c.rate.into()), ("paused", c.paused.into())])
}

impl Agent {
    /// The `Animation.*` methods.
    pub(crate) fn anim_call(&mut self, ui: &mut Ui, method: &str, params: &Json) -> Option<Result<Outcome, Error>> {
        let p = Params(params);
        let done = match method {
            "Animation.getAnimations" => (|| {
                let mut list = ui.animations();
                if let Some(node) = p.opt_node(ui)? {
                    let tree = ui.context().tree();
                    let inside = p.flag("subtree", false);
                    list.retain(|a| a.node == node || (inside && tree.is_ancestor(node, a.node)));
                }
                if !p.flag("finished", true) {
                    list.retain(|a| !a.finished);
                }
                let mut j = clock_json(ui);
                j.set("animations", Json::arr(list.iter().map(|a| animation_json(ui, a))));
                Ok(j)
            })(),
            "Animation.getPlaybackState" => Ok(clock_json(ui)),
            "Animation.pause" => {
                let c = ui.animation_clock();
                ui.set_animation_clock(c.rate, p.flag("paused", true));
                Ok(clock_json(ui))
            }
            "Animation.setPlaybackRate" => (|| {
                let rate = p.num("playbackRate")? as f64;
                if rate <= 0.0 {
                    return Err(Error::params("playbackRate is a number above 0 (1 is real time)"));
                }
                ui.set_animation_clock(rate, ui.animation_clock().paused);
                Ok(clock_json(ui))
            })(),
            "Animation.seek" => (|| {
                ui.seek_animations(params.get("time").as_f64().ok_or_else(|| Error::params("the parameter 'time' (seconds on the animation clock, as startTime) is missing"))?);
                Ok(clock_json(ui))
            })(),
            "Animation.replay" => (|| {
                let node = p.opt_node(ui)?;
                ui.replay_animations(node);
                Ok(clock_json(ui))
            })(),
            _ => return None,
        };
        Some(done.map(Outcome::Done))
    }
}
