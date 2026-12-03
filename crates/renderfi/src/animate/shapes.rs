//! Transitions and keyframe animations of the elements inside an SVG
//! picture (svg_shapes.rs): a progress ring whose `stroke-dashoffset`
//! moves, a pupil that moves with a `transform`, a tag that stamps in.
//!
//! The elements are not nodes, so the node animator's tracks (typed fields
//! of a computed style) do not hold them. Here the values are the text of
//! the declarations the page gives each element. When a value of an
//! element with a `transition` changes, a track runs from the value shown
//! now to the new one; a keyframe animation of an element gives its values
//! from its `@keyframes`. Each frame while something moves, the svg node is
//! styled again (it is one of `Animator::active`), the moving values go
//! after the others (with `!`: they win over the `style` attribute too),
//! and the node's picture is made again for them. When nothing moves, the
//! node is not styled again and no picture is made.

use super::{Animation, Easing, Phase, lists, parse_animations, parse_time, segment};
use crate::svg_shapes::ShapeValue;
use rf_core::NodeId;
use std::collections::HashMap;

/// What moves in the pictures, by svg node.
#[derive(Default)]
pub(crate) struct ShapeMotion {
    nodes: HashMap<NodeId, Moves>,
}

/// What moves in the picture of one svg node.
#[derive(Default)]
struct Moves {
    /// The number of elements of the picture (another picture: start again).
    count: usize,
    /// The last value of each property that a transition watches:
    /// (element, name, value).
    targets: Vec<(u32, String, String)>,
    tracks: Vec<Track>,
    playing: Vec<Play>,
    /// Something moves now: the node is styled in each frame.
    moving: bool,
}

/// A property of an element in a transition.
struct Track {
    el: u32,
    name: String,
    from: ShapeValue,
    to: ShapeValue,
    start: f64,
    delay: f64,
    duration: f64,
    easing: Easing,
}

impl Track {
    /// The value at `now`, and whether the track is done.
    fn value(&self, now: f64) -> (ShapeValue, bool) {
        let t = ((now - self.start - self.delay) / self.duration.max(1e-9)).clamp(0.0, 1.0) as f32;
        if t >= 1.0 {
            return (self.to.clone(), true);
        }
        (self.from.mix(&self.to, self.easing.apply(t)).unwrap_or_else(|| self.to.clone()), false)
    }
}

/// The keyframe animations of an element: its `animation` value as text.
struct Play {
    el: u32,
    value: String,
    list: Vec<Animation>,
    start: f64,
}

/// One entry of the `transition` value of an element: the property (or
/// `all`), the duration, the delay and the curve.
struct Spec {
    name: String,
    duration: f64,
    delay: f64,
    easing: Easing,
}

/// The entries of a `transition` value. Entries that do not read are
/// left out.
fn specs(value: &str) -> Vec<Spec> {
    let Some(l) = lists("transition", value) else { return Vec::new() };
    let mut out = Vec::new();
    for i in 0..l[0].len() {
        let at = |k: usize| l[k][i % l[k].len()].as_str();
        if let (Some(duration), Some(easing), Some(delay)) = (parse_time(at(1)), Easing::parse(at(2)), parse_time(at(3)))
            && duration > 0.0
            && at(0) != "none"
        {
            out.push(Spec { name: at(0).to_string(), duration, delay, easing });
        }
    }
    out
}

/// The value of property `name` before any CSS sets it.
fn initial(name: &str) -> Option<&'static str> {
    Some(match name {
        "opacity" | "fill-opacity" | "stroke-opacity" | "stop-opacity" | "stroke-width" => "1",
        "stroke-dashoffset" => "0",
        "stroke-miterlimit" => "4",
        "transform" => "none",
        "fill" | "stop-color" => "#000000",
        _ => return None,
    })
}

/// The properties a transition of `all` watches.
const MOVING: [&str; 11] = ["fill", "stroke", "color", "stop-color", "opacity", "fill-opacity", "stroke-opacity", "stop-opacity", "stroke-width", "stroke-dashoffset", "transform"];

/// The shorthand `shorthand` (`transition` or `animation`) of one element
/// put together from its declarations (the shorthand, then longhands).
fn joined(decls: &[(u32, String, String)], shorthand: &str) -> Option<String> {
    let mut base: Option<&str> = None;
    let mut parts: Vec<(&str, &str)> = Vec::new();
    let mut any = false;
    for (_, name, value) in decls {
        let name = name.strip_prefix('!').unwrap_or(name);
        if name == shorthand {
            base = Some(value);
            parts.clear();
            any = true;
        } else if name.strip_prefix(shorthand).is_some_and(|r| r.starts_with('-')) {
            parts.retain(|p| p.0 != name);
            parts.push((name, value));
            any = true;
        }
    }
    if !any {
        return None;
    }
    rf_markup::join_lists(shorthand, base, &parts)
}

impl ShapeMotion {
    /// Something of the picture of `node` moves (see [`Moves::moving`]).
    pub fn is_moving(&self, node: NodeId) -> bool {
        self.nodes.get(&node).is_some_and(|m| m.moving)
    }

    /// The svg nodes whose pictures move.
    pub fn active(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.nodes.iter().filter(|(_, m)| m.moving).map(|(n, _)| *n)
    }

    pub fn is_idle(&self) -> bool {
        self.nodes.values().all(|m| !m.moving)
    }

    /// How many svg nodes have something that moves now.
    pub fn count(&self) -> usize {
        self.nodes.values().filter(|m| m.moving).count()
    }

    pub fn has(&self, node: NodeId) -> bool {
        !self.nodes.is_empty() && self.nodes.contains_key(&node)
    }

    /// End the transitions of `node` now (the values jump to their end).
    pub fn finish(&mut self, node: NodeId) -> bool {
        match self.nodes.get_mut(&node) {
            Some(m) if !m.tracks.is_empty() => {
                m.tracks.clear();
                m.moving = false;
                true
            }
            _ => false,
        }
    }

    pub fn forget(&mut self, node: NodeId) {
        if !self.nodes.is_empty() {
            self.nodes.remove(&node);
        }
    }

    pub fn prune(&mut self, alive: impl Fn(NodeId) -> bool) {
        self.nodes.retain(|n, _| alive(*n));
    }

    /// Move the declarations `decls` of the elements of the picture of
    /// `node` (svg_shapes.rs: in cascade order per element, the elements in
    /// order): the `transition` and `animation` declarations are taken out,
    /// and the values that move now go after the others. `shapes`: the
    /// elements of the picture (their attributes are the values no rule
    /// sets). `vars`: the node's custom properties, for `var()` in
    /// keyframes. True: something moves, style the node again in the next
    /// frame.
    #[allow(clippy::too_many_arguments)]
    pub fn apply(&mut self, node: NodeId, decls: &mut Vec<(u32, String, String)>, shapes: &[rf_svg::Shape], keyframes: &HashMap<String, rf_markup::Keyframes>, vars: &rf_markup::Vars, env: &rf_core::LenEnv, now: f64, errors: &mut Vec<String>) -> bool {
        let motion = |n: &str| {
            let n = n.strip_prefix('!').unwrap_or(n);
            n.starts_with("transition") || n.starts_with("animation")
        };
        if !decls.iter().any(|d| motion(&d.1)) {
            self.forget(node);
            return false;
        }
        // (element, its transition entries, its animation value)
        let mut each: Vec<(u32, Vec<Spec>, Option<String>)> = Vec::new();
        let mut from = 0;
        while from < decls.len() {
            let el = decls[from].0;
            let to = from + decls[from..].iter().take_while(|d| d.0 == el).count();
            let own = &decls[from..to];
            if own.iter().any(|d| motion(&d.1)) {
                let t = joined(own, "transition").map(|v| specs(&v)).unwrap_or_default();
                let a = joined(own, "animation").filter(|v| v.trim() != "none");
                if !t.is_empty() || a.is_some() {
                    each.push((el, t, a));
                }
            }
            from = to;
        }
        decls.retain(|d| !motion(&d.1));
        let m = self.nodes.entry(node).or_default();
        if m.count != shapes.len() {
            *m = Moves { count: shapes.len(), ..Moves::default() };
        }
        // the value of `name` for element `el` without what moves
        let value_of = |decls: &[(u32, String, String)], el: u32, name: &str| -> Option<String> {
            let set = decls.iter().rev().find(|d| d.0 == el && d.1.strip_prefix('!').unwrap_or(&d.1) == name).map(|d| d.2.clone());
            set.or_else(|| shapes.get(el as usize).and_then(|s| s.attr(name)).map(str::to_string)).or_else(|| initial(name).map(str::to_string))
        };
        let mut moved: Vec<(u32, String, String)> = Vec::new();
        let mut moving = false;
        // keyframe animations (the transitions go over them)
        m.playing.retain(|p| each.iter().any(|e| e.0 == p.el && e.2.as_deref() == Some(p.value.as_str())));
        for (el, _, value) in &each {
            let Some(value) = value else { continue };
            if !m.playing.iter().any(|p| p.el == *el) {
                m.playing.push(Play { el: *el, value: value.clone(), list: parse_animations(value, errors), start: now });
            }
        }
        for p in &m.playing {
            for a in p.list.iter().filter(|a| !a.driven()) {
                let Some(kf) = keyframes.get(&a.name) else { continue };
                let at = match a.phase(now - p.start) {
                    Phase::Waiting => {
                        moving = true;
                        continue;
                    }
                    Phase::Over => continue,
                    Phase::At { p, finished } => {
                        moving |= !finished && !a.paused;
                        p
                    }
                };
                let mut names: Vec<&str> = kf.frames.iter().flat_map(|(_, ds)| ds.iter().map(|d| d.name.as_str())).collect();
                rf_util::sort::sort(&mut names);
                names.dedup();
                for name in names {
                    let under = value_of(decls, p.el, name);
                    let read = |t: &str| rf_markup::substitute_vars(t, vars).map(|t| crate::svg_shapes::normalize(name, &t, env).into_owned());
                    let mut points: Vec<(f32, String)> = kf.frames.iter().filter_map(|(o, ds)| ds.iter().rev().find(|d| d.name == name).and_then(|d| read(&d.value)).map(|v| (*o, v))).collect();
                    let Some(under) = under.or_else(|| points.first().map(|p| p.1.clone())) else { continue };
                    if points.first().is_none_or(|x| x.0 > 0.0) {
                        points.insert(0, (0.0, under.clone()));
                    }
                    if points.last().is_none_or(|x| x.0 < 1.0) {
                        points.push((1.0, under));
                    }
                    let (i, t) = segment(&points, at);
                    let t = a.easing.apply(t);
                    let (x, y) = (&points[i - 1].1, &points[i].1);
                    let mixed = ShapeValue::read(name, x, env).zip(ShapeValue::read(name, y, env)).and_then(|(x, y)| x.mix(&y, t)).map(|v| v.text());
                    // (values that do not blend change half way)
                    let v = mixed.unwrap_or_else(|| if t < 0.5 { x.clone() } else { y.clone() });
                    moved.retain(|d| !(d.0 == p.el && d.1[1..] == *name));
                    moved.push((p.el, format!("!{name}"), v));
                }
            }
        }
        // transitions: a new value of a property starts a track from the
        // value shown now
        let mut targets: Vec<(u32, String, String)> = Vec::new();
        for (el, specs, _) in each.iter().filter(|e| !e.1.is_empty()) {
            let all = specs.iter().any(|s| s.name == "all");
            let mut names: Vec<&str> = specs.iter().map(|s| s.name.as_str()).filter(|n| *n != "all").collect();
            if all {
                names.extend(MOVING.iter().filter(|n| decls.iter().any(|d| d.0 == *el && d.1.strip_prefix('!').unwrap_or(&d.1) == **n)));
                names.extend(m.targets.iter().filter(|t| t.0 == *el).map(|t| t.1.as_str()));
            }
            rf_util::sort::sort(&mut names);
            names.dedup();
            for name in names {
                let Some(new) = value_of(decls, *el, name) else { continue };
                let old = m.targets.iter().find(|t| t.0 == *el && t.1 == name).map(|t| t.2.as_str());
                if let Some(old) = old.filter(|o| *o != new)
                    && let Some(spec) = specs.iter().rev().find(|s| s.name == name || s.name == "all")
                {
                    let at = m.tracks.iter().position(|t| t.el == *el && t.name == name);
                    let shown = match at {
                        Some(k) => Some(m.tracks[k].value(now).0),
                        None => ShapeValue::read(name, old, env),
                    };
                    if let Some(k) = at {
                        m.tracks.remove(k);
                    }
                    if let (Some(from), Some(to)) = (shown, ShapeValue::read(name, &new, env))
                        && from.mix(&to, 0.5).is_some()
                    {
                        m.tracks.push(Track { el: *el, name: name.to_string(), from, to, start: now, delay: spec.delay, duration: spec.duration, easing: spec.easing });
                    }
                }
                targets.push((*el, name.to_string(), new));
            }
        }
        m.targets = targets;
        m.tracks.retain(|t| m.targets.iter().any(|g| g.0 == t.el && g.1 == t.name));
        m.tracks.retain(|t| {
            let (v, done) = t.value(now);
            moved.retain(|d| !(d.0 == t.el && d.1[1..] == *t.name));
            moved.push((t.el, format!("!{}", t.name), v.text()));
            moving |= !done;
            !done
        });
        m.moving = moving;
        if !moved.is_empty() {
            decls.extend(moved);
            rf_util::sort::sort_by_key(decls, |d| d.0);
        }
        if m.tracks.is_empty() && m.playing.is_empty() && m.targets.is_empty() {
            self.nodes.remove(&node);
        }
        moving
    }
}
