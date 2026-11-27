//! The Animations and Console tabs. Like the rest of the panel they reach
//! the app only through protocol calls (the `Animation` and `Log`
//! domains), so they work for an app in another process too.

use super::{Ref, Tab, View, button, num, obj, text_of};
use crate::link::Link;
use renderfi::{Builder, NodeId};
use rf_inspect::Json;
use rf_inspect::eval::{self, Eval};
use renderfi::log::Level;

/// Most lines the console keeps.
const MAX_LINES: usize = 1000;

/// What a console line is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    /// A log line of the app.
    Log,
    /// What the user typed.
    Input,
    /// What a typed line gave.
    Result,
    /// A typed line that did not work.
    Error,
}

/// One line of the console.
#[derive(Clone, Debug)]
pub(super) struct Line {
    kind: Kind,
    level: Level,
    source: String,
    text: String,
    /// `file:line` the line is about.
    place: String,
    /// Nodes a selector found: node id (a number, or a part id) and what it is.
    nodes: Vec<(Json, String)>,
}

impl Line {
    fn new(kind: Kind, text: impl Into<String>) -> Line {
        let level = if kind == Kind::Error { Level::Error } else { Level::Info };
        Line { kind, level, source: String::new(), text: text.into(), place: String::new(), nodes: Vec::new() }
    }

    fn log(e: &Json) -> Line {
        let place = match (e.get("file").as_str(), e.get("line").as_u64()) {
            (Some(f), Some(l)) => match e.get("column").as_u64().filter(|c| *c > 0) {
                Some(c) => format!("{f}:{l}:{c}"),
                None => format!("{f}:{l}"),
            },
            (None, Some(l)) => format!("line {l}"),
            _ => String::new(),
        };
        Line { kind: Kind::Log, level: e.get("level").as_str().and_then(Level::parse).unwrap_or(Level::Info), source: text_of(e.get("source")), text: text_of(e.get("text")), place, nodes: Vec::new() }
    }
}

/// The easing curve as a small SVG: x is time, y is progress.
fn curve_svg(curve: &Json) -> String {
    let (w, h, top) = (40.0f64, 20.0f64, 6.0f64);
    let y = |v: f64| top + h - v * h;
    let path = match curve.get("type").as_str() {
        Some("cubic-bezier") => {
            let p: Vec<f64> = curve.get("points").items().iter().map(|v| v.as_f64().unwrap_or(0.0)).collect();
            if p.len() == 4 {
                format!("M0 {} C{} {} {} {} {w} {}", y(0.0), p[0] * w, y(p[1]), p[2] * w, y(p[3]), y(1.0))
            } else {
                String::new()
            }
        }
        Some("steps") => {
            let n = curve.get("steps").as_u64().unwrap_or(1).max(1) as f64;
            let start = curve.get("jumpStart").as_bool() == Some(true);
            let mut d = format!("M0 {}", y(if start { 1.0 / n } else { 0.0 }));
            for k in 1..=n as u64 {
                let k = k as f64;
                let level = if start { ((k + 1.0) / n).min(1.0) } else { k / n };
                d.push_str(&format!(" H{} V{}", k / n * w, y(level)));
            }
            d
        }
        _ => format!("M0 {} L{w} {}", y(0.0), y(1.0)),
    };
    format!(r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 40 32"><path d="M0 {b} H40" stroke="#555a63" stroke-width="1" fill="none"/><path d="{path}" stroke="#8fc7ff" stroke-width="1.5" fill="none"/></svg>"##, b = y(0.0))
}

/// Seconds as short text: `1.5s`, `250ms`.
fn secs(v: f64) -> String {
    if v != 0.0 && v.abs() < 1.0 { format!("{}ms", num(v * 1000.0)) } else { format!("{}s", num(v)) }
}

/// The times the scrubber covers: from the first start to the last end
/// (an infinite animation counts three iterations), and at least to now.
pub(super) fn anim_range(data: &Json) -> (f64, f64) {
    let now = data.get("time").as_f64().unwrap_or(0.0);
    let list = data.get("animations").items();
    let start = list.iter().filter_map(|a| a.get("startTime").as_f64()).fold(now, f64::min);
    let end = list
        .iter()
        .map(|a| {
            let f = |k: &str| a.get(k).as_f64().unwrap_or(0.0);
            f("startTime") + f("delay") + f("duration") * a.get("iterations").as_f64().unwrap_or(3.0)
        })
        .fold(now, f64::max);
    (start, end.max(start + 0.001))
}

impl View {
    /// True while the Animations tab shows animations that move: it asks
    /// again at the refresh rate, though nothing else changes.
    pub fn wants_tick(&self) -> bool {
        self.tab == Tab::Animations && self.data.get("paused").as_bool() == Some(false) && self.data.get("animations").items().iter().any(|a| a.get("playState").as_str() == Some("running"))
    }

    /// A call of the Animation domain; a failure shows above the tab.
    pub(super) fn anim_call(&mut self, link: &mut dyn Link, method: &str, params: Json) {
        match link.call(method, &params) {
            Ok(clock) => {
                // (the clock is on show at once: the next gather brings the rest)
                for k in ["time", "paused", "playbackRate"] {
                    if !clock.get(k).is_null() {
                        self.data.set(k, clock.get(k).clone());
                    }
                }
            }
            Err(e) => self.flash = Some(e.message),
        }
    }

    /// Scrub: the time at `frac` (0 to 1) of the scrubber. The clock stops
    /// there.
    pub(super) fn scrub(&mut self, link: &mut dyn Link, frac: f32) {
        let (t0, t1) = anim_range(&self.data);
        if self.data.get("paused").as_bool() != Some(true) {
            self.anim_call(link, "Animation.pause", obj(&[("paused", true.into())]));
        }
        self.anim_call(link, "Animation.seek", obj(&[("time", (t0 + (t1 - t0) * frac as f64).into())]));
    }

    /// The Animations tab: the clock's buttons, the scrubber, and each
    /// node's transitions and animations.
    pub(super) fn animations(&self, b: &mut Builder, refs: &mut Vec<Ref>, j: &Json) {
        let paused = j.get("paused").as_bool() == Some(true);
        let rate = j.get("playbackRate").as_f64().unwrap_or(1.0);
        b.node("box").key("bar").class("ins-actions").children(|b| {
            button(b, refs, "pause", Ref::AnimPause, if paused { "Resume" } else { "Pause" }, if paused { "ins-btn on" } else { "ins-btn" });
            for r in [0.1, 0.25, 1.0] {
                let class = if (rate - r).abs() < 1e-6 { "ins-btn on" } else { "ins-btn" };
                button(b, refs, &format!("rate{r}"), Ref::AnimRate(r), &format!("{r}x"), class);
            }
            button(b, refs, "replay", Ref::AnimReplay(None), "Replay all", "ins-btn");
            b.node("box").key("grow").class("ins-grow");
            b.text(&format!("{}", secs(j.get("time").as_f64().unwrap_or(0.0)))).key("time").class("ins-place");
        });
        let list = j.get("animations").items();
        if list.is_empty() {
            b.text("No transitions or animations run now. They show here while they run, and finished ones while they keep their end value.").key("none").class("ins-empty");
            return;
        }
        // the scrubber: a click or a drag moves the clock (and stops it)
        let (t0, t1) = anim_range(j);
        let at = |t: f64| ((t - t0) / (t1 - t0)).clamp(0.0, 1.0) * 100.0;
        refs.push(Ref::AnimScrub);
        let scrub = refs.len() - 1;
        b.node("box").key("scrub").class("ins-scrub").id(&format!("ins-r{scrub}")).set("role", "slider").set("label", "Animation time").on_click("rf-inspector:do").set("on-drag", "rf-inspector:do").children(|b| {
            for (i, a) in list.iter().enumerate() {
                let f = |k: &str| a.get(k).as_f64().unwrap_or(0.0);
                let (s, e) = (f("startTime") + f("delay"), f("startTime") + f("delay") + f("duration") * a.get("iterations").as_f64().unwrap_or(3.0));
                b.node("box").key(format!("span{i}")).class("ins-scrub-span").style(&format!("left: {:.2}%; width: {:.2}%; top: {}", at(s), (at(e) - at(s)).max(0.5), 2 + (i % 4) * 3));
            }
            b.node("box").key("head").class("ins-scrub-head").style(&format!("left: {:.2}%", at(j.get("time").as_f64().unwrap_or(0.0))));
        });
        b.node("box").key("ends").class("ins-scrub-ends").children(|b| {
            b.text(&secs(t0)).key("t0");
            b.node("box").key("grow").class("ins-grow");
            b.text(&secs(t1)).key("t1");
        });
        let selected = self.selected.map(|n| n.0);
        let mut last_node = None;
        for (i, a) in list.iter().enumerate() {
            let node = a.get("nodeId").as_u64().unwrap_or(0);
            if last_node != Some(node) {
                last_node = Some(node);
                let class = if Some(node) == selected { "ins-anim-node sel" } else { "ins-anim-node" };
                b.node("box").key(format!("node{node}")).class(class).children(|b| {
                    refs.push(Ref::Select(node));
                    b.node("box").key("name").class("ins-link").id(&format!("ins-r{}", refs.len() - 1)).set("role", "link").on_click("rf-inspector:do").children(|b| {
                        b.text(&text_of(a.get("description")));
                    });
                    b.node("box").key("grow").class("ins-grow");
                    button(b, refs, "replay", Ref::AnimReplay(Some(node)), "Replay", "ins-btn");
                });
            }
            self.animation_row(b, refs, i, a);
        }
    }

    /// One transition or animation: what moves, the curve, the timing,
    /// where it is, and the rule it comes from.
    fn animation_row(&self, b: &mut Builder, refs: &mut Vec<Ref>, i: usize, a: &Json) {
        let f = |k: &str| a.get(k).as_f64().unwrap_or(0.0);
        let kind = text_of(a.get("kind"));
        let state = text_of(a.get("playState"));
        b.node("box").key(format!("anim{i}")).class(&format!("ins-anim {state}")).children(|b| {
            b.node("box").key("top").class("ins-anim-top").children(|b| {
                b.text(&kind).key("kind").class("ins-anim-kind");
                b.text(&text_of(a.get("name"))).key("name").class("ins-prop");
                let (from, to) = (text_of(a.get("from")), text_of(a.get("to")));
                if !from.is_empty() || !to.is_empty() {
                    b.text(&format!("{from}  ->  {to}")).key("values").class("ins-anim-values");
                }
            });
            b.node("box").key("mid").class("ins-anim-mid").children(|b| {
                b.node("svg").key("curve").class("ins-curve").set("src", curve_svg(a.get("curve"))).set("label", text_of(a.get("easing")));
                b.node("box").key("timing").class("ins-anim-timing").children(|b| {
                    let mut timing = format!("{} {}", secs(f("duration")), text_of(a.get("easing")));
                    if f("delay") != 0.0 {
                        timing.push_str(&format!(", delay {}", secs(f("delay"))));
                    }
                    if kind == "animation" {
                        let count = a.get("iterations").as_f64().map_or("infinite".to_string(), num);
                        timing.push_str(&format!(", {count} x {}, iteration {}", text_of(a.get("direction")), num(f("iteration") + 1.0)));
                        if a.get("fill").as_str() != Some("none") {
                            timing.push_str(&format!(", fill {}", text_of(a.get("fill"))));
                        }
                    }
                    b.text(&timing).key("text").class("ins-anim-text");
                    b.node("box").key("bar").class("ins-progress").children(|b| {
                        b.node("box").key("fill").class("ins-progress-fill").style(&format!("width: {:.1}%", f("progress").clamp(0.0, 1.0) * 100.0));
                    });
                });
                b.text(&format!("{}%  {state}", num(f("progress") * 100.0))).key("state").class("ins-place");
            });
            // the rule that gives it: a click shows it in Styles
            let src = a.get("source");
            if !src.is_null() {
                let place = match (src.get("sourceURL").as_str(), src.get("line").as_u64()) {
                    (Some(file), Some(line)) => format!("{file}:{line}"),
                    (None, Some(line)) => format!("line {line}"),
                    _ => String::new(),
                };
                let keyframes = a.get("keyframesLine").as_u64().map(|l| format!("   @keyframes {} at line {l}", text_of(a.get("name")))).unwrap_or_default();
                refs.push(Ref::AnimSource(a.get("nodeId").as_u64().unwrap_or(0)));
                b.node("box").key("src").class("ins-link ins-anim-src").id(&format!("ins-r{}", refs.len() - 1)).set("role", "link").set("label", "Show the rule in Styles").on_click("rf-inspector:do").children(|b| {
                    b.text(&format!("{} {{ }}  {place}{keyframes}", text_of(src.get("selector"))));
                });
            }
        });
    }

    // ---- the console --------------------------------------------------------------------

    /// New log lines of the app (`Log.getEntries` after the newest one it has).
    pub(super) fn take_log(&mut self, link: &mut dyn Link) -> Result<Json, String> {
        let got = link.call("Log.getEntries", &obj(&[("since", self.log_next.into())])).map_err(|e| e.message)?;
        let lines = got.get("entries").items();
        if !lines.is_empty() {
            self.console.extend(lines.iter().map(Line::log));
            self.console_end = true;
        }
        self.log_next = got.get("next").as_u64().unwrap_or(self.log_next);
        if self.console.len() > MAX_LINES {
            self.console.drain(..self.console.len() - MAX_LINES);
        }
        Ok(Json::Null)
    }

    /// Run a line typed into the console.
    pub(super) fn eval(&mut self, link: &mut dyn Link, text: &str) {
        let selected = self.selected.map(|n| n.0);
        let parsed = eval::parse(text, selected);
        if !matches!(parsed, Ok(Eval::Nothing)) {
            self.console.push(Line::new(Kind::Input, text.trim()));
        }
        self.console_end = true;
        let line = match parsed {
            Ok(Eval::Nothing) => return,
            Ok(Eval::Help) => Line::new(Kind::Result, eval::HELP),
            Ok(Eval::Clear) => {
                let _ = link.call("Log.clear", &Json::Null);
                self.console.clear();
                return;
            }
            Err(e) => Line::new(Kind::Error, e),
            Ok(Eval::Call { method, params, select }) => match link.call(&method, &params) {
                Err(e) => Line::new(Kind::Error, e.message),
                Ok(result) if select => {
                    let found = result.get("nodes").items();
                    let nodes: Vec<(Json, String)> = found
                        .iter()
                        .map(|n| {
                            let id = n.get("nodeId").clone();
                            let what = text_of(n.get("description")).trim().to_string();
                            let what = if what.is_empty() { format!("{} {}", text_of(n.get("kind")), text_of(&id)).trim().to_string() } else { what };
                            (id, what)
                        })
                        .collect();
                    // the first one is selected, as in a browser's console
                    match found.first().map(|n| n.get("nodeId")) {
                        Some(Json::Str(part)) => {
                            if let Some(owner) = part.split_once('/').and_then(|(o, _)| o.parse().ok()) {
                                self.select_part(link, NodeId(owner), part);
                            }
                        }
                        Some(id) if id.as_u64().is_some() => self.select(link, id.as_u64().map(NodeId)),
                        _ => {}
                    }
                    let text = match nodes.len() {
                        0 => "nothing found".to_string(),
                        1 => "1 found, selected".to_string(),
                        n => format!("{n} found, the first one selected"),
                    };
                    Line { nodes, ..Line::new(Kind::Result, text) }
                }
                Ok(result) => {
                    let text = result.pretty();
                    Line::new(Kind::Result, if text.chars().count() > 4000 { format!("{}...", text.chars().take(4000).collect::<String>()) } else { text })
                }
            },
        };
        self.console.push(line);
    }

    /// The Console tab: the level and text filters, the lines, and the
    /// line to type into.
    pub(super) fn console_tab(&self, b: &mut Builder, refs: &mut Vec<Ref>) {
        b.node("box").key("bar").class("ins-actions").children(|b| {
            for (name, level) in [("All", None), ("Errors", Some(Level::Error)), ("Warnings", Some(Level::Warn)), ("Info", Some(Level::Info)), ("Debug", Some(Level::Debug))] {
                let class = if self.log_level == level { "ins-word on" } else { "ins-word" };
                button(b, refs, name, Ref::LogLevel(level), name, class);
            }
            b.node("box").key("filter").class("ins-grow").children(|b| self.field(b, refs, Ref::LogFilter, "ins-field", &self.log_text, "filter"));
            button(b, refs, "clear", Ref::LogClear, "Clear", "ins-btn");
        });
        let needle = self.log_text.trim().to_lowercase();
        let shown: Vec<&Line> = self
            .console
            .iter()
            .filter(|l| l.kind != Kind::Log || self.log_level.is_none_or(|max| l.level <= max))
            .filter(|l| l.kind != Kind::Log || needle.is_empty() || l.text.to_lowercase().contains(&needle) || l.source.to_lowercase().contains(&needle))
            .collect();
        b.node("box").key("lines").class("ins-console").children(|b| {
            if shown.is_empty() {
                b.text("The app's log lines, the warnings of its UI and the changes that failed show here. Type below: $('selector') selects nodes, Domain.method {json} calls the protocol, help says more.").key("none").class("ins-empty");
            }
            for (i, l) in shown.iter().enumerate() {
                let class = match l.kind {
                    Kind::Log => format!("ins-log {}", l.level.name()),
                    Kind::Input => "ins-log input".into(),
                    Kind::Result => "ins-log result".into(),
                    Kind::Error => "ins-log error".into(),
                };
                let key = format!("l{}", self.console.len() - shown.len() + i);
                let node = b.node("box").key(&key).class(&class);
                let node = if i + 1 == shown.len() { node.id("ins-console-end") } else { node };
                node.children(|b| {
                    b.node("box").key("head").class("ins-log-head").children(|b| {
                        let mark = match l.kind {
                            Kind::Input => ">".to_string(),
                            Kind::Result => "<".to_string(),
                            Kind::Error => "x".to_string(),
                            Kind::Log => l.level.name().to_string(),
                        };
                        b.text(&mark).key("mark").class("ins-log-mark");
                        if !l.source.is_empty() {
                            b.text(&l.source).key("source").class("ins-log-source");
                        }
                        b.text(&l.text).key("text").class("ins-log-text");
                        if !l.place.is_empty() {
                            b.text(&l.place).key("place").class("ins-place");
                        }
                    });
                    for (k, (id, what)) in l.nodes.iter().enumerate().take(50) {
                        let target = match (id.as_u64(), id.as_str()) {
                            (Some(n), _) => Ref::Select(n),
                            (None, Some(part)) => Ref::SelectPart(part.to_string()),
                            _ => continue,
                        };
                        refs.push(target);
                        b.node("box").key(format!("n{k}")).class("ins-link ins-log-node").id(&format!("ins-r{}", refs.len() - 1)).set("role", "link").on_click("rf-inspector:do").children(|b| {
                            b.text(what);
                        });
                    }
                });
            }
        });
        b.node("box").key("eval").class("ins-line ins-eval").children(|b| {
            b.text(">").key("prompt").class("ins-log-mark");
            self.field(b, refs, Ref::Eval, "ins-field", "", "$('button.primary')  or  DOM.getBoxModel {\"nodeId\": $0}");
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curves_and_ranges() {
        let ease = Json::obj([("type", "cubic-bezier".into()), ("points", Json::arr([0.25, 0.1, 0.25, 1.0]))]);
        assert!(curve_svg(&ease).contains("M0 26 C10 24 10 6 40 6"), "{}", curve_svg(&ease));
        let steps = Json::obj([("type", "steps".into()), ("steps", 2u64.into()), ("jumpStart", false.into())]);
        assert!(curve_svg(&steps).contains("M0 26 H20 V16 H40 V6"), "{}", curve_svg(&steps));
        assert_eq!((secs(0.25), secs(1.5), secs(0.0)), ("250ms".into(), "1.5s".into(), "0s".into()));
        let data = Json::parse(r#"{"time": 12, "animations": [{"startTime": 10, "delay": 0.5, "duration": 1, "iterations": 2}, {"startTime": 11, "delay": 0, "duration": 2, "iterations": null}]}"#).unwrap();
        assert_eq!(anim_range(&data), (10.0, 17.0));
    }
}
