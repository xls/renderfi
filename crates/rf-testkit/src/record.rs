//! Record the input of a live app as a script, and replay it in a test.
//!
//! A script has one event per line; numbers are logical pixels and seconds:
//!
//! ```text
//! move 120 40
//! down 120 40 primary Ctrl
//! up 120 40 primary
//! wheel 0 3
//! leave
//! key down Ctrl+s
//! key up Ctrl+s
//! text "hello"
//! ime "ni"
//! ime-finish
//! autofill 4294967300 3 3 "ada"
//! paste text "hello"
//! access click 4294967300 0
//! access set-text 4294967301 0 "ada"
//! cancel
//! drop-enter 40 60 "text/uri-list"
//! drop-move 42 60
//! drop 42 60 "text/uri-list" "file:///tmp/a.png\r\n"
//! drop-leave
//! wait 0.25
//! ```
//!
//! An app records with [`Recorder::from_env`] (`RF_RECORD=file`) and calls
//! [`Recorder::record`] for every input event it gives the UI; the script is
//! written when the recorder is dropped. A test plays it with
//! [`TestApp::replay`].

use crate::app::{Actions, TestApp};
use crate::driver::Driver;
use crate::keys;
use renderfi::access_request::{AccessId, AccessRequest, ClipboardOp};
use renderfi::{Input, Modifiers, PinchPhase, PointerEvent, PointerKind, PointerPhase, ScrollPhase, ScrollSource};
use std::fmt::Write;
use std::path::PathBuf;

/// Pauses shorter than this are not written.
const MIN_WAIT: f64 = 0.01;

/// Collects input events with their times.
#[derive(Default)]
pub struct Recorder {
    lines: Vec<String>,
    last: Option<f64>,
    path: Option<PathBuf>,
}

impl Recorder {
    pub fn new() -> Recorder {
        Recorder::default()
    }

    /// A recorder that writes to the file named by `RF_RECORD` when it is
    /// dropped, or `None` when the variable is not set.
    pub fn from_env() -> Option<Recorder> {
        let path = rf_util::env::text("RF_RECORD")?;
        Some(Recorder { lines: Vec::new(), last: None, path: Some(path.into()) })
    }

    /// Record one event given to the UI at time `now` (`Ui::now`).
    pub fn record(&mut self, now: f64, event: &Input) {
        if let Some(last) = self.last
            && now - last >= MIN_WAIT
        {
            self.lines.push(format!("wait {:.3}", now - last));
        }
        self.last = Some(now);
        self.lines.push(line(event));
    }

    /// The script so far.
    pub fn script(&self) -> String {
        let mut out = String::new();
        for l in &self.lines {
            let _ = writeln!(out, "{l}");
        }
        out
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        if let Some(p) = &self.path {
            match std::fs::write(p, self.script()) {
                Ok(()) => eprintln!("recorded {} events to {}", self.lines.len(), p.display()),
                Err(e) => eprintln!("RF_RECORD: {}: {e}", p.display()),
            }
        }
    }
}

fn mods_suffix(m: Modifiers) -> String {
    // "Ctrl+Shift+" without the last '+', or nothing
    let s = keys::format(&renderfi::Key::Char('x'), m);
    s.strip_suffix("+x").map(|p| format!(" {p}")).unwrap_or_default()
}

/// One script line for an event.
pub fn line(event: &Input) -> String {
    match event {
        Input::PointerMove { x, y } => format!("move {x} {y}"),
        Input::PointerDown { x, y, button, mods } => format!("down {x} {y} {}{}", keys::button_name(*button), mods_suffix(*mods)),
        Input::PointerUp { x, y, button } => format!("up {x} {y} {}", keys::button_name(*button)),
        Input::PointerLeave => "leave".into(),
        Input::Wheel { dx, dy } => format!("wheel {dx} {dy}"),
        Input::Scroll { dx, dy, source } => format!("scroll {dx} {dy} {}", source_name(*source)),
        Input::ScrollPhase(p) => format!("scroll-phase {}", phase_name(*p)),
        Input::Key { key, pressed, mods } => format!("key {} {}", if *pressed { "down" } else { "up" }, keys::format(key, *mods)),
        Input::Text(t) => format!("text {t:?}"),
        Input::ImePreedit(t) => format!("ime {t:?}"),
        Input::ImeFinish => "ime-finish".into(),
        // `autofill <node> <start> <end> "text"` (`-` for no selection)
        Input::Autofill { node, text, selection } => {
            let sel = selection.map_or("- -".to_string(), |(a, b)| format!("{a} {b}"));
            format!("autofill {} {sel} {text:?}", node.0)
        }
        // `paste text "t"`, `paste html "h"`, `paste both "t" "h"`, `paste none`
        Input::Paste { text: Some(t), html: None } => format!("paste text {t:?}"),
        Input::Paste { text: None, html: Some(h) } => format!("paste html {h:?}"),
        Input::Paste { text: Some(t), html: Some(h) } => format!("paste both {t:?} {h:?}"),
        Input::Paste { text: None, html: None } => "paste none".into(),
        // `access <what> <node> <part> ...`
        Input::Access(r) => access_line(r),
        Input::PointerCancel => "cancel".into(),
        Input::DropEnter { x, y, mimes } => format!("drop-enter {x} {y}{}", mimes.iter().map(|m| format!(" {m:?}")).collect::<String>()),
        Input::DropMove { x, y } => format!("drop-move {x} {y}"),
        Input::DropLeave => "drop-leave".into(),
        // the data as text: drops are file lists and text
        Input::Drop { x, y, mime, data } => format!("drop {x} {y} {mime:?} {:?}", String::from_utf8_lossy(data)),
        Input::Pinch { x, y, phase: PinchPhase::Begin, .. } => format!("pinch-begin {x} {y}"),
        Input::Pinch { x, y, phase: PinchPhase::End, .. } => format!("pinch-end {x} {y}"),
        Input::Pinch { x, y, scale, rotation, phase: PinchPhase::Change } => format!("pinch {x} {y} {scale} {rotation}"),
        // `touch down 1 10 20 primary`: the device, what it did, its id, where, the button
        Input::Pointer(e) => {
            let kind = KINDS.iter().find(|k| k.0 == e.kind).map_or("touch", |k| k.1);
            let phase = POINTER_PHASES.iter().find(|p| p.0 == e.phase).map_or("move", |p| p.1);
            format!("{kind} {phase} {} {} {} {}", e.id, e.x, e.y, keys::button_name(e.button))
        }
    }
}

const KINDS: [(PointerKind, &str); 3] = [(PointerKind::Mouse, "mouse"), (PointerKind::Pen, "pen"), (PointerKind::Touch, "touch")];
const POINTER_PHASES: [(PointerPhase, &str); 5] =
    [(PointerPhase::Move, "move"), (PointerPhase::Down, "down"), (PointerPhase::Up, "up"), (PointerPhase::Cancel, "cancel"), (PointerPhase::Leave, "leave")];

const SOURCES: [(ScrollSource, &str); 4] = [(ScrollSource::Unknown, "unknown"), (ScrollSource::Wheel, "wheel"), (ScrollSource::Touchpad, "touchpad"), (ScrollSource::Touch, "touch")];
const PHASES: [(ScrollPhase, &str); 5] = [
    (ScrollPhase::Began, "began"),
    (ScrollPhase::Ended, "ended"),
    (ScrollPhase::Cancelled, "cancelled"),
    (ScrollPhase::MomentumBegan, "momentum-began"),
    (ScrollPhase::MomentumEnded, "momentum-ended"),
];

fn source_name(s: ScrollSource) -> &'static str {
    SOURCES.iter().find(|x| x.0 == s).map_or("unknown", |x| x.1)
}

fn phase_name(p: ScrollPhase) -> &'static str {
    PHASES.iter().find(|x| x.0 == p).map_or("began", |x| x.1)
}

/// A step of a script.
#[derive(Clone, Debug, PartialEq)]
pub enum ScriptStep {
    Input(Input),
    Wait(f64),
}

/// Read a script. Empty lines and lines starting with `#` are skipped.
pub fn parse(script: &str) -> Result<Vec<ScriptStep>, String> {
    let mut out = Vec::new();
    for (i, raw) in script.lines().enumerate() {
        let l = raw.trim();
        if l.is_empty() || l.starts_with('#') {
            continue;
        }
        let bad = |what: &str| format!("line {}: {what}: {l:?}", i + 1);
        let (word, rest) = l.split_once(' ').unwrap_or((l, ""));
        let nums = || -> Result<Vec<f32>, String> { rest.split_whitespace().take(2).map(|n| n.parse().map_err(|_| bad("not a number"))).collect() };
        let xy = || -> Result<(f32, f32), String> {
            match nums()?.as_slice() {
                [x, y] => Ok((*x, *y)),
                _ => Err(bad("needs two numbers")),
            }
        };
        let quoted = || -> Result<String, String> { unquote(rest).ok_or_else(|| bad("needs a quoted text")) };
        let step = match word {
            "move" => {
                let (x, y) = xy()?;
                Input::PointerMove { x, y }
            }
            "down" | "up" => {
                let (x, y) = xy()?;
                let mut more = rest.split_whitespace().skip(2);
                let button = keys::parse_button(more.next().unwrap_or("primary")).ok_or_else(|| bad("unknown button"))?;
                if word == "up" {
                    Input::PointerUp { x, y, button }
                } else {
                    let mods = match more.next() {
                        Some(m) => keys::parse(&format!("{m}+x")).map_err(|e| bad(&e))?.1,
                        None => Modifiers::default(),
                    };
                    Input::PointerDown { x, y, button, mods }
                }
            }
            "leave" => Input::PointerLeave,
            "wheel" => {
                let (dx, dy) = xy()?;
                Input::Wheel { dx, dy }
            }
            "scroll" => {
                let (dx, dy) = xy()?;
                let name = rest.split_whitespace().nth(2).unwrap_or("unknown");
                let source = SOURCES.iter().find(|x| x.1 == name).ok_or_else(|| bad("unknown scroll source"))?.0;
                Input::Scroll { dx, dy, source }
            }
            "scroll-phase" => Input::ScrollPhase(PHASES.iter().find(|x| x.1 == rest.trim()).ok_or_else(|| bad("unknown scroll phase"))?.0),
            "key" => {
                let (dir, combo) = rest.split_once(' ').ok_or_else(|| bad("needs down or up and a key"))?;
                let (key, mods) = keys::parse(combo).map_err(|e| bad(&e))?;
                Input::Key { key, pressed: dir == "down", mods }
            }
            "text" => Input::Text(quoted()?),
            "ime" => Input::ImePreedit(quoted()?),
            "ime-finish" => Input::ImeFinish,
            "autofill" => {
                let mut words = rest.splitn(4, ' ');
                let mut word = || words.next().ok_or_else(|| bad("needs a node, a selection and a quoted text"));
                let node = renderfi::NodeId(word()?.parse().map_err(|_| bad("not a node"))?);
                let selection = match (word()?, word()?) {
                    ("-", "-") => None,
                    (a, b) => Some((a.parse().map_err(|_| bad("not a number"))?, b.parse().map_err(|_| bad("not a number"))?)),
                };
                let text = unquote(word()?).ok_or_else(|| bad("needs a quoted text"))?;
                Input::Autofill { node, text, selection }
            }
            "paste" => {
                let (kind, after) = rest.split_once(' ').unwrap_or((rest, ""));
                let texts = quoted_list(after).ok_or_else(|| bad("needs quoted texts"))?;
                match (kind, texts.as_slice()) {
                    ("text", [t]) => Input::Paste { text: Some(t.clone()), html: None },
                    ("html", [h]) => Input::Paste { text: None, html: Some(h.clone()) },
                    ("both", [t, h]) => Input::Paste { text: Some(t.clone()), html: Some(h.clone()) },
                    ("none", []) => Input::Paste { text: None, html: None },
                    _ => return Err(bad("needs text, html, both or none, with quoted texts")),
                }
            }
            "access" => Input::Access(parse_access(rest).ok_or_else(|| bad("not a screen reader's request"))?),
            "cancel" => Input::PointerCancel,
            "drop-leave" => Input::DropLeave,
            "drop-move" => {
                let (x, y) = xy()?;
                Input::DropMove { x, y }
            }
            "drop-enter" | "drop" => {
                let (x, y) = xy()?;
                let after = rest.split_whitespace().take(2).fold(rest.trim_start(), |r, n| r[n.len()..].trim_start());
                let texts = quoted_list(after).ok_or_else(|| bad("needs quoted texts"))?;
                match (word, texts.as_slice()) {
                    ("drop", [mime, data]) => Input::Drop { x, y, mime: mime.clone(), data: data.clone().into_bytes() },
                    ("drop", _) => return Err(bad("needs a quoted type and quoted data")),
                    _ => Input::DropEnter { x, y, mimes: texts },
                }
            }
            "pinch-begin" | "pinch-end" => {
                let (x, y) = xy()?;
                let phase = if word == "pinch-begin" { PinchPhase::Begin } else { PinchPhase::End };
                Input::Pinch { x, y, scale: 1.0, rotation: 0.0, phase }
            }
            "pinch" => {
                let n: Vec<f32> = rest.split_whitespace().map(|n| n.parse().map_err(|_| bad("not a number"))).collect::<Result<_, _>>()?;
                let [x, y, scale, rotation] = n[..] else { return Err(bad("needs x, y, the scale change and the angle change")) };
                Input::Pinch { x, y, scale, rotation, phase: PinchPhase::Change }
            }
            "touch" | "pen" | "mouse" => {
                let kind = KINDS.iter().find(|k| k.1 == word).map_or(PointerKind::Touch, |k| k.0);
                let mut words = rest.split_whitespace();
                let phase = words.next().and_then(|w| POINTER_PHASES.iter().find(|p| p.1 == w)).ok_or_else(|| bad("unknown pointer phase"))?.0;
                let n: Vec<f32> = words.by_ref().take(3).map(|n| n.parse().map_err(|_| bad("not a number"))).collect::<Result<_, _>>()?;
                let [id, x, y] = n[..] else { return Err(bad("needs the id, x and y")) };
                let button = keys::parse_button(words.next().unwrap_or("primary")).ok_or_else(|| bad("unknown button"))?;
                Input::Pointer(PointerEvent { phase, x, y, button, kind, id: id as u32, ..Default::default() })
            }
            "wait" => {
                out.push(ScriptStep::Wait(rest.trim().parse().map_err(|_| bad("not a number"))?));
                continue;
            }
            _ => return Err(bad("unknown event")),
        };
        out.push(ScriptStep::Input(step));
    }
    Ok(out)
}

/// Quoted texts after each other: `"a" "b\"c"`.
fn quoted_list(s: &str) -> Option<Vec<String>> {
    let mut out = Vec::new();
    let mut rest = s.trim_start();
    while !rest.is_empty() {
        // the closing quote is the first one not escaped
        let body = rest.strip_prefix('"')?;
        let mut end = None;
        let mut escaped = false;
        for (i, c) in body.char_indices() {
            match c {
                _ if escaped => escaped = false,
                '\\' => escaped = true,
                '"' => {
                    end = Some(i);
                    break;
                }
                _ => {}
            }
        }
        let end = end?;
        out.push(unquote(&rest[..end + 2])?);
        rest = body[end + 1..].trim_start();
    }
    Some(out)
}

/// A `"..."` text as Rust's `{:?}` writes it (with `\"`, `\\`, `\n`, `\t`, `\u{..}`).
/// The script line of a screen reader's request (without `access `).
fn access_line(r: &AccessRequest) -> String {
    let at = |id: &AccessId| format!("{} {}", id.node.0, id.part);
    let what = match r {
        AccessRequest::Click(id) => format!("click {}", at(id)),
        AccessRequest::Focus(id) => format!("focus {}", at(id)),
        AccessRequest::SetText(id, t) => format!("set-text {} {t:?}", at(id)),
        AccessRequest::Part(id, name) => format!("part {} {name:?}", at(id)),
        AccessRequest::SetValue(id, v) => format!("set-value {} {v}", at(id)),
        AccessRequest::Select(id, a, b) => format!("select {} {a} {b}", at(id)),
        AccessRequest::Edit(id, a, b, t) => format!("edit {} {a} {b} {t:?}", at(id)),
        AccessRequest::Clipboard(id, op, a, b) => format!("clipboard {} {} {a} {b}", at(id), op.event()),
        AccessRequest::ScrollIntoView(id) => format!("scroll-into-view {}", at(id)),
        AccessRequest::Step(id, up) => format!("step {} {}", at(id), if *up { "up" } else { "down" }),
        AccessRequest::Expand(id, open) => format!("expand {} {}", at(id), if *open { "open" } else { "close" }),
    };
    format!("access {what}")
}

/// A screen reader's request from its script line (after `access `).
fn parse_access(rest: &str) -> Option<AccessRequest> {
    let mut words = rest.trim().splitn(4, ' ');
    let what = words.next()?;
    let id = AccessId { node: renderfi::NodeId(words.next()?.parse().ok()?), part: words.next()?.parse().ok()? };
    let more = words.next().unwrap_or("");
    let mut nums = more.split_whitespace();
    let mut num = || nums.next()?.parse::<usize>().ok();
    Some(match what {
        "click" => AccessRequest::Click(id),
        "focus" => AccessRequest::Focus(id),
        "set-text" => AccessRequest::SetText(id, unquote(more)?),
        "part" => AccessRequest::Part(id, part_name(&unquote(more)?)),
        "set-value" => AccessRequest::SetValue(id, more.trim().parse().ok()?),
        "select" => AccessRequest::Select(id, num()?, num()?),
        "edit" => {
            let (a, b) = (num()?, num()?);
            let text = more.split_whitespace().skip(2).fold(more.trim_start(), |r, n| r[n.len()..].trim_start());
            AccessRequest::Edit(id, a, b, unquote(text)?)
        }
        "clipboard" => {
            let mut w = more.split_whitespace();
            let op = match w.next()? {
                "copy" => ClipboardOp::Copy,
                "cut" => ClipboardOp::Cut,
                "paste" => ClipboardOp::Paste,
                _ => return None,
            };
            AccessRequest::Clipboard(id, op, w.next()?.parse().ok()?, w.next()?.parse().ok()?)
        }
        "scroll-into-view" => AccessRequest::ScrollIntoView(id),
        "step" => AccessRequest::Step(id, more.trim() == "up"),
        "expand" => AccessRequest::Expand(id, more.trim() == "open"),
        _ => return None,
    })
}

/// A widget part's action name as the request holds it (`&'static str`):
/// each name a script uses is kept once for the whole run.
fn part_name(name: &str) -> &'static str {
    static NAMES: std::sync::Mutex<Vec<&'static str>> = std::sync::Mutex::new(Vec::new());
    let mut names = NAMES.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(n) = names.iter().find(|n| **n == name) {
        return n;
    }
    let n: &'static str = Box::leak(name.to_string().into_boxed_str());
    names.push(n);
    n
}

fn unquote(s: &str) -> Option<String> {
    let inner = s.trim().strip_prefix('"')?.strip_suffix('"')?;
    let mut out = String::new();
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next()? {
            'n' => out.push('\n'),
            't' => out.push('\t'),
            'r' => out.push('\r'),
            '0' => out.push('\0'),
            'u' => {
                let hex: String = chars.by_ref().skip(1).take_while(|&c| c != '}').collect();
                out.push(char::from_u32(u32::from_str_radix(&hex, 16).ok()?)?);
            }
            c => out.push(c),
        }
    }
    Some(out)
}

impl<D: Driver> TestApp<D> {
    /// Play a recorded script (see [`crate::record`]): each event with a
    /// frame, each `wait` moves the clock. Returns all actions.
    #[track_caller]
    pub fn replay(&mut self, script: &str) -> Actions {
        let steps = parse(script).unwrap_or_else(|e| panic!("replay: {e}"));
        let mut all = Vec::new();
        for s in steps {
            match s {
                ScriptStep::Input(e) => all.extend(self.send(e).0),
                ScriptStep::Wait(t) => self.advance(t),
            }
        }
        Actions(all)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use renderfi::{Key, PointerButton};

    #[test]
    fn a_script_reads_back_what_was_recorded() {
        let ctrl = Modifiers { ctrl: true, ..Modifiers::default() };
        let events = [
            Input::PointerMove { x: 10.5, y: 20.0 },
            Input::PointerDown { x: 10.5, y: 20.0, button: PointerButton::Secondary, mods: ctrl },
            Input::PointerUp { x: 10.5, y: 20.0, button: PointerButton::Secondary },
            Input::Wheel { dx: 0.0, dy: -3.0 },
            Input::Scroll { dx: 1.5, dy: 48.0, source: ScrollSource::Wheel },
            Input::ScrollPhase(ScrollPhase::Began),
            Input::Scroll { dx: 0.0, dy: -2.0, source: ScrollSource::Touchpad },
            Input::ScrollPhase(ScrollPhase::MomentumEnded),
            Input::Key { key: Key::Char('s'), pressed: true, mods: ctrl },
            Input::Key { key: Key::F(2), pressed: false, mods: Modifiers::default() },
            Input::Text("a \"b\"\n\u{1F600}".into()),
            Input::ImePreedit("ni".into()),
            Input::ImeFinish,
            Input::Autofill { node: renderfi::NodeId(4294967300), text: "ada \"b\"".into(), selection: Some((3, 3)) },
            Input::Autofill { node: renderfi::NodeId(7), text: String::new(), selection: None },
            Input::Paste { text: Some("a \"b\"".into()), html: None },
            Input::Paste { text: None, html: Some("<b>x</b>".into()) },
            Input::Paste { text: Some("x".into()), html: Some("<i>x</i>".into()) },
            Input::Paste { text: None, html: None },
            Input::Access(AccessRequest::Click(AccessId::node(renderfi::NodeId(4294967300)))),
            Input::Access(AccessRequest::Focus(AccessId { node: renderfi::NodeId(5), part: 2 })),
            Input::Access(AccessRequest::SetText(AccessId::node(renderfi::NodeId(5)), "a \"b\"".into())),
            Input::Access(AccessRequest::Part(AccessId { node: renderfi::NodeId(5), part: 3 }, "increment")),
            Input::Access(AccessRequest::SetValue(AccessId::node(renderfi::NodeId(6)), 12.5)),
            Input::Access(AccessRequest::Select(AccessId::node(renderfi::NodeId(6)), 1, 3)),
            Input::Access(AccessRequest::Edit(AccessId::node(renderfi::NodeId(6)), 1, 1, "x".into())),
            Input::Access(AccessRequest::Clipboard(AccessId::node(renderfi::NodeId(6)), ClipboardOp::Cut, 0, 2)),
            Input::Access(AccessRequest::ScrollIntoView(AccessId::node(renderfi::NodeId(7)))),
            Input::Access(AccessRequest::Step(AccessId::node(renderfi::NodeId(7)), false)),
            Input::Access(AccessRequest::Expand(AccessId::node(renderfi::NodeId(7)), true)),
            Input::PointerLeave,
            Input::PointerCancel,
            Input::DropEnter { x: 1.0, y: 2.0, mimes: vec!["text/uri-list".into(), "text/plain;charset=utf-8".into()] },
            Input::DropMove { x: 3.0, y: 4.0 },
            Input::Drop { x: 3.0, y: 4.0, mime: "text/uri-list".into(), data: b"file:///a \"b\".png\r\n".to_vec() },
            Input::DropLeave,
            Input::Pointer(renderfi::PointerEvent { phase: renderfi::PointerPhase::Down, x: 5.0, y: 6.5, kind: renderfi::PointerKind::Touch, id: 3, ..Default::default() }),
            Input::Pointer(renderfi::PointerEvent { phase: renderfi::PointerPhase::Up, x: 5.0, y: 6.5, button: PointerButton::Secondary, kind: renderfi::PointerKind::Pen, id: 2, ..Default::default() }),
        ];
        let mut r = Recorder::new();
        for (i, e) in events.iter().enumerate() {
            r.record(i as f64 * 0.5, e);
        }
        let steps = parse(&r.script()).unwrap();
        let inputs: Vec<Input> = steps.iter().filter_map(|s| if let ScriptStep::Input(e) = s { Some(e.clone()) } else { None }).collect();
        assert_eq!(inputs, events);
        assert_eq!(steps[1], ScriptStep::Wait(0.5));
        assert!(parse("jump 1 2").unwrap_err().contains("line 1"));
    }
}
