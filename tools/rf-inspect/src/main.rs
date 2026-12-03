//! rf-inspect: look into a running renderfi app and drive it.
//!
//! It is a client of the inspection protocol (the `rf-inspect` crate). An
//! app serves the protocol in debug or editor mode (`RF_MODE=debug`), or
//! with `RF_INSPECT=1`. See docs/guide/inspecting.md.

use rf_inspect::{Client, Endpoint, Json};
use std::process::ExitCode;

const HELP: &str = "rf-inspect: look into a running renderfi app and drive it

usage: rf-inspect [--pid N | --app NAME] [--json] <command> [arguments]
       rf-inspect --connect HOST:PORT [--code CODE] [--json] <command> [arguments]

  --connect HOST:PORT           an app on another device (a phone): its remote listener,
                                or a port forwarded to it over USB (127.0.0.1:47815).
                                The app runs with RF_INSPECT=remote or RF_INSPECT=lan
  --code CODE                   the pairing code that the app shows. Without it the tool
                                asks; after one pairing it is not needed again while the
                                app runs
  --listen [PORT]               the other way round: listen (default port 47816), print
                                this computer's address and a new key, and wait for the
                                first app that dials in. Start the app with
                                RF_INSPECT=connect RF_INSPECT_HOST=<address>:<port>
                                RF_INSPECT_KEY=<key> (scripts/remote_ios.sh --wifi and
                                scripts/remote_android.sh --wifi do that). Then run the
                                command on that app
  --key KEY                     with --listen: this key, not a new one

  list                          the apps that can be inspected
  info                          app, mode, viewport, node count
  tree [depth]                  the node tree (type#id.class, bounds, source)
  snapshot [target]             role, name and state of every element (for AI agents)
  query <selector>              the nodes a CSS selector matches
  find <target>                 elements with role, name, bounds, visible, enabled
  styles <target>               the node's own values and the matching rules, with file:line
  computed <target> [property]  computed style values
  props <target>                every property of the node (reflection)
  parts <target>                the parts inside a native widget (or one part), with properties
  set-part <part> <name> <value>        change a part's property through its widget
  box <target>                  margin, border, padding and content boxes
  source <target>               where the node is in markup
  set-style <target> <name> <value>     a live edit of the node's own style
  set-rule <styleId> <name> <value>     a live edit of a rule (styleId from 'styles')
  toggle <styleId> <name> [on|off]      switch a declaration off or on
  edits | diff | revert [editId]        list, export, take back live edits
  set <target> <name> <value>   set a property (an attribute); a text with a language
                                key changes the key's text in the language on show
  set <target> <name> <value> --this-node   only this node: its key goes, the text is its own
  highlight <target> | unhighlight
  click <target> | hover <target> | scroll <target> <dy>
  type <text> [target]          type text (into the element, when given)
  press <key>                   a key with modifiers: Ctrl+S, Enter, Shift+Tab
  wait <target> [visible|hidden|attached|detached] [timeout-ms]
  screenshot <file.png> [target]
  edit on | off | state         the layout editor (the app goes into editor mode)
  edit select <target>
  edit move <target> into <target> [before <target>]
  edit copy <target> into <target> [before <target>]
  edit insert <markup> into <target> [before <target>]
  edit delete <target> | edit unwrap <target>
  edit wrap <target> [row|column|grid|<type>]
  edit attr <target> <name> [value]     set an attribute in the UI and the markup (no value: remove it)
  edit style <target> <name> [value]    one property of the style attribute
  edit class <target> <class>           make the rule .class from the style attribute
  edit component <target> <name> [attributes to keep...]
  edit markup <target>          the element as its file has it now
  edit palette                  what can be inserted
  edit diff | save [css-file] | revert | undo | redo
  edit export <file> <path>     write a file that cannot be saved where it came from
  lang list                     the languages: code, file, keys, which one is on show
  lang get <key>                the key's text in every language, and the nodes that use it
  lang set <key> <text> [--lang <code>]   a key's text (default: the language on show);
                                in editor mode 'edit save' writes it to the language file
  lang keys [search]            every key in every language; missing ones are marked
  lang use <code> | lang off    show another language, or none
  profile [--frames N] [--seconds S] [--no-zones] [--save file.rftrace]
                                record the app's trace for N frames (default 60; S seconds
                                at most, default 10): frame times and the zones that take
                                the most time. --save writes a capture that the profiler loads
  memory                        where the app's memory goes: bytes, peak and change per
                                category, the heap when counted, leak hints
  memory snapshot               take a snapshot (the app keeps the latest 16)
  memory diff [from] [to]       what grew from a snapshot (default: the latest) to another
                                (default: now), nodes by type and images by name too
  anim [list [target]]          the transitions and animations (of the target and inside it)
  anim pause | resume           stop the animation clock, or let it run
  anim rate <r> | seek <time>   run it at r (0.25: four times slower); move it to a time
  anim replay [target]          start the animations again (of the target, or all)
  log [--level L] [text]        the app's log lines (L: error, warn, info, debug)
  log follow | log clear        print lines as they come; forget them
  eval <line>                   a console line: $('selector'), or Domain.method {json}
  methods                       every protocol method with its parameters
  call <Method> [json]          any method, with JSON parameters

a <target> is one of:
  a CSS selector                '#save'  '.row > text'
  a part selector after >>      'timeline >> key[layer=2][time=12]'  'data-grid >> row:selected cell#3'
  a part id                     4294967338/row:12/cell:3   (from tree, find or parts)
  key=value pairs               role=button name=Save     text='Open file'     id=save nth=1
  a node id                     4294967338   (from tree, query, find or snapshot)
  a point (click, hover)        120,48

environment: RF_INSPECT_DIR is the folder where apps announce themselves.";

/// What a command prints, or why it failed.
type Out = Result<String, String>;

struct Cli {
    client: Client,
    json: bool,
}

/// The parameters a target names (see the help text).
fn target(words: &[String]) -> Result<Json, String> {
    if words.is_empty() {
        return Err("a target is missing: a selector, key=value pairs, a node id or a point".into());
    }
    let known = ["selector", "role", "name", "nameContains", "text", "textContains", "hasText", "id", "nodeId", "nth", "visible", "enabled"];
    let pairs: Vec<(&str, &str)> = words.iter().filter_map(|w| w.split_once('=')).filter(|(k, _)| known.contains(k)).collect();
    if pairs.len() == words.len() {
        let mut out = Json::obj::<&str>([]);
        for (k, v) in pairs {
            match k {
                "nodeId" | "nth" => out.set(k, Json::Int(v.parse().map_err(|_| format!("{k}={v}: not a number"))?)),
                "visible" | "enabled" => out.set(k, v != "false"),
                _ => out.set(k, v),
            };
        }
        return Ok(out);
    }
    let one = words.join(" ");
    if let Ok(id) = one.parse::<i64>() {
        return Ok(Json::obj([("nodeId", Json::Int(id))]));
    }
    // a part id: the node id, then the part's path
    if one.split_once('/').is_some_and(|(n, path)| n.parse::<u64>().is_ok() && path.contains(':')) {
        return Ok(Json::obj([("partId", Json::Str(one))]));
    }
    if let Some((x, y)) = one.split_once(',')
        && let (Ok(x), Ok(y)) = (x.trim().parse::<f64>(), y.trim().parse::<f64>())
    {
        return Ok(Json::obj([("x", Json::Num(x)), ("y", Json::Num(y))]));
    }
    Ok(Json::obj([("selector", Json::Str(one))]))
}

fn text_of(v: &Json) -> String {
    match v {
        Json::Str(s) => s.clone(),
        other => other.to_string(),
    }
}

/// "ok", with what the app says about the change: a text of a language
/// key was changed in the language, and what to look at.
fn done(result: &Json) -> String {
    let mut out = match result.get("note").as_str() {
        Some(note) => format!("ok: {note}"),
        None => "ok".into(),
    };
    for k in ["warning", "hint"] {
        if let Some(w) = result.get(k).as_str() {
            out.push_str(&format!("\n{k}: {w}"));
        }
    }
    out
}

/// `[x y w h]` of a bounds array.
fn bounds(v: &Json) -> String {
    let n: Vec<String> = v.items().iter().map(|n| format!("{}", n.as_f64().unwrap_or(0.0).round())).collect();
    if n.len() == 4 { format!("[{} {} {}x{}]", n[0], n[1], n[2], n[3]) } else { String::new() }
}

/// A node as `type#id.class`, from its name and attributes.
fn label(node: &Json) -> String {
    let attrs = node.get("attributes").items();
    let attr = |name: &str| attrs.chunks(2).find(|c| c[0].as_str() == Some(name)).and_then(|c| c.get(1)).and_then(Json::as_str);
    let mut out = node.get("nodeName").as_str().unwrap_or("?").to_string();
    if let Some(id) = attr("id") {
        out.push_str(&format!("#{id}"));
    }
    for class in attr("class").unwrap_or("").split_whitespace() {
        out.push_str(&format!(".{class}"));
    }
    if let Some(text) = attr("text").filter(|t| !t.is_empty()) {
        let short: String = text.chars().take(40).collect();
        out.push_str(&format!(" {short:?}"));
    }
    out
}

/// A part with its properties and CSS variables, and the parts inside it.
fn part_lines(p: &Json, depth: usize, out: &mut String) {
    let pad = "  ".repeat(depth);
    let states: String = p.get("states").items().iter().map(|s| format!(" :{}", text_of(s))).collect();
    out.push_str(&format!("{pad}{} {}{states}  {}\n", label(p), bounds(p.get("bounds")), text_of(p.get("partId"))));
    for q in p.get("properties").items() {
        let edit = if q.get("editable").as_bool() == Some(true) { " (editable)" } else { "" };
        out.push_str(&format!("{pad}    {} = {}{edit}\n", text_of(q.get("name")), text_of(q.get("value"))));
    }
    for v in p.get("vars").items() {
        out.push_str(&format!("{pad}    {}: {}  [{}]\n", text_of(v.get("name")), text_of(v.get("value")), text_of(v.get("styleId"))));
    }
    for c in p.get("children").items() {
        part_lines(c, depth + 1, out);
    }
}

fn tree_lines(node: &Json, depth: usize, out: &mut String) {
    let source = node.get("source");
    let place = match (source.get("file").as_str(), source.get("line").as_u64()) {
        (Some(f), Some(l)) => format!("  {f}:{l}"),
        (None, Some(l)) => format!("  markup:{l}"),
        _ => String::new(),
    };
    // a part inside a native widget is drawn by the widget: marked with ~
    let part = if node.get("virtual").as_bool() == Some(true) { "~" } else { "" };
    out.push_str(&format!("{}{part}{} {} id={}{place}\n", "  ".repeat(depth), label(node), bounds(node.get("bounds")), text_of(node.get("nodeId"))));
    for c in node.get("children").items() {
        tree_lines(c, depth + 1, out);
    }
    // children below the depth asked for are only counted
    let hidden = node.get("childNodeCount").as_u64().unwrap_or(0);
    if hidden > 0 && node.get("children").is_null() {
        out.push_str(&format!("{}... {hidden} inside\n", "  ".repeat(depth + 1)));
    }
}

/// The declarations of a style, one per line, marked as an inspector shows them.
fn style_lines(style: &Json, out: &mut String) {
    for p in style.get("cssProperties").items() {
        let flag = |name: &str| p.get(name).as_bool() == Some(true);
        let mark = if flag("disabled") {
            "  (off)"
        } else if flag("overridden") {
            "  (overridden)"
        } else {
            ""
        };
        let important = if flag("important") { " !important" } else { "" };
        let edited = match p.get("originalValue").as_str() {
            Some(was) => format!("  (edited, was {was})"),
            None if !p.get("editId").is_null() && !flag("disabled") => "  (added)".to_string(),
            None => String::new(),
        };
        out.push_str(&format!("  {}: {}{important};{mark}{edited}\n", text_of(p.get("name")), text_of(p.get("value"))));
    }
}

impl Cli {
    fn call(&mut self, method: &str, params: Json) -> Result<Json, String> {
        self.client.call(method, params)
    }

    /// The id of the first node a target finds.
    fn node(&mut self, words: &[String]) -> Result<Json, String> {
        let t = target(words)?;
        if !t.get("nodeId").is_null() && t.pairs().len() == 1 {
            return Ok(t.get("nodeId").clone());
        }
        // (a part id stands for itself: the methods that take a node take it as nodeId)
        if let Some(part) = t.get("partId").as_str() {
            return Ok(Json::from(part));
        }
        let found = self.call("Renderfi.find", t)?;
        found.get("nodes").items().first().map(|n| n.get("nodeId").clone()).ok_or_else(|| format!("'{}' finds no element", words.join(" ")))
    }

    fn node_params(&mut self, words: &[String]) -> Result<Json, String> {
        Ok(Json::obj([("nodeId", self.node(words)?)]))
    }

    /// `anim ...`: the transitions and animations, and their clock.
    fn anim(&mut self, args: &[String]) -> Out {
        let what = args.first().map(String::as_str).unwrap_or("list");
        let rest = &args[args.len().min(1)..];
        let number = |what: &str| rest.first().and_then(|v| v.parse::<f64>().ok()).ok_or_else(|| format!("anim: {what} is a number"));
        let (method, params): (&str, Json) = match what {
            "list" => ("Animation.getAnimations", if rest.is_empty() { Json::Null } else { Json::obj([("nodeId", self.node(rest)?), ("subtree", true.into())]) }),
            "pause" => ("Animation.pause", Json::Null),
            "resume" => ("Animation.pause", Json::obj([("paused", false.into())])),
            "rate" => ("Animation.setPlaybackRate", Json::obj([("playbackRate", number("the rate")?.into())])),
            "seek" => ("Animation.seek", Json::obj([("time", number("the time")?.into())])),
            "replay" => ("Animation.replay", if rest.is_empty() { Json::Null } else { self.node_params(rest)? }),
            other => return Err(format!("anim: no '{other}': list, pause, resume, rate, seek, replay")),
        };
        let result = self.call(method, params)?;
        if self.json {
            return Ok(result.pretty());
        }
        let clock = format!("clock: {:.3}s, rate {}{}", result.get("time").as_f64().unwrap_or(0.0), text_of(result.get("playbackRate")), if result.get("paused").as_bool() == Some(true) { ", paused" } else { "" });
        let mut out = String::new();
        for a in result.get("animations").items() {
            let f = |k: &str| a.get(k).as_f64().unwrap_or(0.0);
            let src = a.get("source");
            let place = match (src.get("sourceURL").as_str(), src.get("line").as_u64()) {
                (Some(file), Some(line)) => format!("  {file}:{line}"),
                _ => String::new(),
            };
            let count = a.get("iterations").as_f64().map_or("infinite".to_string(), |c| c.to_string());
            out.push_str(&format!(
                "{} {} {}  {} -> {}  {}s {} delay {}s x{count}  {:.0}% {}{place}  [node {}]\n",
                text_of(a.get("description")),
                text_of(a.get("kind")),
                text_of(a.get("name")),
                text_of(a.get("from")),
                text_of(a.get("to")),
                f("duration"),
                text_of(a.get("easing")),
                f("delay"),
                f("progress") * 100.0,
                text_of(a.get("playState")),
                text_of(a.get("nodeId")),
            ));
        }
        out.push_str(&clock);
        Ok(out)
    }

    /// `log ...`: the app's log lines; `log follow` prints them as they come.
    fn log(&mut self, args: &[String]) -> Out {
        let line = |e: &Json| {
            let place = match (e.get("file").as_str(), e.get("line").as_u64()) {
                (Some(f), Some(l)) => format!("  ({f}:{l})"),
                _ => String::new(),
            };
            format!("{:5} {}: {}{place}", text_of(e.get("level")), text_of(e.get("source")), text_of(e.get("text")))
        };
        if args.first().map(String::as_str) == Some("follow") {
            self.call("Log.enable", Json::Null)?;
            loop {
                if let Some(e) = self.client.next_event(std::time::Duration::from_secs(1))?
                    && e.get("method").as_str() == Some("Log.entryAdded")
                {
                    println!("{}", line(e.get("params")));
                }
            }
        }
        let mut params = Json::obj::<&str>([]);
        let mut words = args.iter();
        let mut text = Vec::new();
        while let Some(w) = words.next() {
            match w.as_str() {
                "--level" => {
                    params.set("level", words.next().ok_or("log: --level needs error, warn, info or debug")?.as_str());
                }
                "clear" => return self.call("Log.clear", Json::Null).map(|_| "ok".into()),
                other => text.push(other.to_string()),
            }
        }
        if !text.is_empty() {
            params.set("text", text.join(" "));
        }
        let result = self.call("Log.getEntries", params)?;
        if self.json {
            return Ok(result.pretty());
        }
        let lines: Vec<String> = result.get("entries").items().iter().map(line).collect();
        Ok(if lines.is_empty() { "no log lines".into() } else { lines.join("\n") })
    }

    /// `eval <line>`: a line as the inspector's console reads it.
    fn eval(&mut self, args: &[String]) -> Out {
        match rf_inspect::eval::parse(&args.join(" "), None)? {
            rf_inspect::Eval::Call { method, params, .. } => self.call(&method, params).map(|r| r.pretty()),
            rf_inspect::Eval::Help => Ok(rf_inspect::eval::HELP.into()),
            rf_inspect::Eval::Clear => self.call("Log.clear", Json::Null).map(|_| "ok".into()),
            rf_inspect::Eval::Nothing => Ok(String::new()),
        }
    }

    /// `edit <what> ...`: the layout editor.
    fn edit(&mut self, args: &[String]) -> Out {
        let what = args.first().map(String::as_str).ok_or("edit: say what to do: on, off, state, select, move, copy, insert, delete, wrap, unwrap, attr, style, class, component, markup, palette, diff, save, revert, undo, redo, export")?;
        let rest = &args[1..];
        // `<a> into <b> [before <c>]`: the three parts
        let places = |rest: &[String]| -> Result<[Vec<String>; 3], String> {
            let into = rest.iter().position(|w| w == "into").ok_or_else(|| format!("edit {what}: say where: ... into <target> [before <target>]"))?;
            let before = rest.iter().position(|w| w == "before").filter(|b| *b > into).unwrap_or(rest.len());
            Ok([rest[..into].to_vec(), rest[into + 1..before].to_vec(), rest.get(before + 1..).unwrap_or_default().to_vec()])
        };
        let (method, params): (&str, Json) = match what {
            "on" => ("Editor.enable", Json::Null),
            "off" => ("Editor.disable", Json::Null),
            "state" => ("Editor.getState", Json::Null),
            "palette" => ("Editor.getPalette", Json::Null),
            "diff" => ("Editor.diff", Json::Null),
            "revert" => ("Editor.revert", Json::Null),
            "undo" => ("Editor.undo", Json::Null),
            "redo" => ("Editor.redo", Json::Null),
            "save" => ("Editor.save", rest.first().map_or(Json::Null, |f| Json::obj([("file", f.as_str().into())]))),
            "export" => match rest {
                [file, path] => ("Editor.export", Json::obj([("file", file.as_str().into()), ("path", path.as_str().into())])),
                _ => return Err("edit export: give the file (as 'edit diff' names it) and a path".into()),
            },
            "select" => ("Editor.select", Json::obj([("nodeIds", Json::arr([self.node(rest)?]))])),
            "markup" => ("Editor.getSource", self.node_params(rest)?),
            "delete" => ("DOM.removeNode", self.node_params(rest)?),
            "unwrap" => ("DOM.unwrapNode", self.node_params(rest)?),
            "wrap" => {
                // the last word may be the container
                let kinds = ["row", "column", "grid"];
                let split = if rest.len() > 1 && (kinds.contains(&rest[rest.len() - 1].as_str()) || !rest[rest.len() - 1].contains(['=', '#', '.', ' '])) { rest.len() - 1 } else { rest.len() };
                let mut p = self.node_params(&rest[..split])?;
                if let Some(kind) = rest.get(split) {
                    p.set("container", kind.as_str());
                }
                ("DOM.wrapNodes", p)
            }
            "move" | "copy" | "insert" => {
                let [first, into, before] = places(rest)?;
                let mut p = Json::obj([("targetNodeId", self.node(&into)?)]);
                if !before.is_empty() {
                    p.set("insertBeforeNodeId", self.node(&before)?);
                }
                if what == "insert" {
                    p.set("markup", first.join(" "));
                    ("DOM.insertMarkup", p)
                } else {
                    p.set("nodeId", self.node(&first)?);
                    (if what == "move" { "DOM.moveTo" } else { "DOM.copyTo" }, p)
                }
            }
            "attr" | "style" => {
                // a target, a name, and maybe a value
                let (node, name, value) = match rest.len() {
                    0 | 1 => return Err(format!("edit {what}: give a target, a name and a value (no value takes it away)")),
                    // (a word with = before the last one belongs to a key=value target)
                    n => match self.node(&rest[..n - 2]).ok().filter(|_| n > 2 && !rest[n - 2].contains('=')) {
                        Some(node) => (node, rest[n - 2].as_str(), Some(rest[n - 1].as_str())),
                        None => (self.node(&rest[..n - 1])?, rest[n - 1].as_str(), None),
                    },
                };
                let mut p = Json::obj([("nodeId", node), ("name", name.into())]);
                match (what, value) {
                    ("attr", Some(v)) => {
                        p.set("value", v);
                        ("DOM.setAttributeValue", p)
                    }
                    ("attr", None) => ("DOM.removeAttribute", p),
                    (_, v) => {
                        p.set("value", v.map_or(Json::Null, Json::from));
                        ("Editor.setStyle", p)
                    }
                }
            }
            "class" => {
                let n = rest.len().max(1);
                let mut p = self.node_params(&rest[..n - 1])?;
                p.set("className", rest.last().map(|c| c.trim_start_matches('.')).unwrap_or_default());
                ("CSS.extractClass", p)
            }
            "component" => {
                // the target is the first word; then the name and the attributes to keep
                let (target, words) = rest.split_first().ok_or("edit component: give a target and a name")?;
                let mut p = self.node_params(std::slice::from_ref(target))?;
                p.set("name", words.first().map(String::as_str).ok_or("edit component: the name is missing")?);
                p.set("props", Json::arr(words[1..].iter().map(String::as_str)));
                ("Editor.saveAsComponent", p)
            }
            other => return Err(format!("no 'edit {other}' (see rf-inspect --help)")),
        };
        let result = self.call(method, params)?;
        if self.json {
            return Ok(result.pretty());
        }
        let list = |v: &Json| v.items().iter().map(text_of).collect::<Vec<_>>().join(" ");
        Ok(match what {
            "on" | "off" | "state" | "select" | "undo" | "redo" | "revert" => {
                let step = |k: &str| result.get(k).as_str().map(|l| format!("  {k}: {l}")).unwrap_or_default();
                let done = if result.get("done").as_bool() == Some(false) { "nothing to do\n" } else { "" };
                format!("{done}editing: {}  mode: {}  selection: [{}]{}{}{}", text_of(result.get("enabled")), text_of(result.get("mode")), list(result.get("selection")), step("undo"), step("redo"), if result.get("dirty").as_bool() == Some(true) { "  (unsaved changes)" } else { "" })
            }
            "palette" => result.get("entries").items().iter().map(|e| format!("{:10} {:22} {}\n{:33} {}", text_of(e.get("group")), text_of(e.get("name")), text_of(e.get("markup")), "", text_of(e.get("doc")))).collect::<Vec<_>>().join("\n"),
            "markup" if result.get("editable").as_bool() == Some(true) => format!("/* {}{} */\n{}", text_of(result.get("file")), if result.get("writable").as_bool() == Some(true) { "" } else { " (cannot be saved there)" }, text_of(result.get("markup"))),
            "markup" => format!("made in code: no markup (the element around it: {})", text_of(result.get("editableNodeId"))),
            "diff" => {
                let mut out = text_of(result.get("text"));
                for f in result.get("files").items().iter().filter(|f| f.get("writable").as_bool() != Some(true)) {
                    out.push_str(&format!("{} cannot be saved where it came from: rf-inspect edit export {} <path>\n", text_of(f.get("file")), text_of(f.get("file"))));
                }
                for note in result.get("notes").items() {
                    out.push_str(&format!("not written: {}\n", text_of(note)));
                }
                if out.is_empty() { "no unsaved changes".into() } else { out }
            }
            "save" => {
                let mut out: Vec<String> = result.get("saved").items().iter().map(|f| format!("saved {}", text_of(f))).collect();
                out.extend(result.get("skipped").items().iter().map(|k| format!("not saved: {} {}", text_of(k.get("file")), text_of(k.get("reason")))));
                if out.is_empty() { "nothing to save".into() } else { out.join("\n") }
            }
            "move" | "copy" | "insert" | "wrap" => format!("ok: id={}", text_of(result.get("nodeId"))),
            "unwrap" => format!("ok: ids={}", list(result.get("nodeIds"))),
            "component" => format!("ok: id={}  file {}", text_of(result.get("nodeId")), text_of(result.get("file"))),
            "class" => format!("ok: {}", text_of(result.get("styleId"))),
            _ => done(&result),
        })
    }

    /// `lang <what> ...`: the languages of the app.
    fn memory(&mut self, args: &[String]) -> Out {
        use rf_inspect::mem::{Usage, bytes_text, change_text};
        let number = |i: usize| -> Result<Option<u64>, String> { args.get(i).map(|a| a.parse::<u64>().map_err(|_| format!("memory: '{a}' is not a snapshot id"))).transpose() };
        match args.first().map(String::as_str) {
            None | Some("usage") => {
                let result = self.call("Memory.getUsage", Json::Null)?;
                if self.json {
                    return Ok(result.pretty());
                }
                let usage = Usage::from_json(&result);
                let mut out = format!("{} in all", bytes_text(usage.total()));
                if let Some(h) = usage.heap {
                    out += &format!(", heap {} in {} blocks ({} allocations so far)", bytes_text(h.live), h.blocks, h.allocs);
                }
                out += &format!("\n{:<32} {:>11} {:>11} {:>11} {:>8}", "category", "bytes", "peak", "change", "count");
                let mut rows: Vec<&Json> = result.get("rows").items().iter().collect();
                rows.sort_by_key(|r| std::cmp::Reverse(r.get("bytes").as_u64().unwrap_or(0)));
                for r in rows.iter().filter(|r| r.get("bytes").as_u64() > Some(0)) {
                    let n = |k: &str| r.get(k).as_u64().unwrap_or(0);
                    out += &format!("\n{:<32} {:>11} {:>11} {:>11} {:>8}", text_of(r.get("category")), bytes_text(n("bytes")), bytes_text(n("peak")), change_text(r.get("change").as_f64().unwrap_or(0.0) as i64), n("count"));
                }
                for h in result.get("leakHints").items() {
                    out += &format!("\nleak? {} grew {} in {} idle samples", text_of(h.get("category")), change_text(h.get("bytes").as_f64().unwrap_or(0.0) as i64), h.get("samples").as_u64().unwrap_or(0));
                }
                Ok(out)
            }
            Some("snapshot") => {
                let result = self.call("Memory.snapshot", Json::Null)?;
                if self.json {
                    return Ok(result.pretty());
                }
                Ok(format!("snapshot {}: {} in all, {} details", result.get("snapshotId").as_u64().unwrap_or(0), bytes_text(result.get("total").as_u64().unwrap_or(0)), result.get("details").as_u64().unwrap_or(0)))
            }
            Some("diff") => {
                let mut p = Json::obj::<&str>([]);
                if let Some(from) = number(1)? {
                    p.set("from", from);
                }
                if let Some(to) = number(2)? {
                    p.set("to", to);
                }
                let result = self.call("Memory.diff", p)?;
                if self.json {
                    return Ok(result.pretty());
                }
                let mut out = format!("from snapshot {}: {} in all", result.get("from").as_u64().unwrap_or(0), change_text(result.get("total").as_f64().unwrap_or(0.0) as i64));
                for c in result.get("changes").items() {
                    let what = match c.get("key").as_str() {
                        Some("") | None => text_of(c.get("category")),
                        Some(key) => format!("  {} {key}", text_of(c.get("category"))),
                    };
                    out += &format!("\n{what:<40} {:>11} {:>+8}", change_text(c.get("bytes").as_f64().unwrap_or(0.0) as i64), c.get("count").as_f64().unwrap_or(0.0) as i64);
                }
                if let Some(more) = result.get("more").as_u64().filter(|m| *m > 0) {
                    out += &format!("\n... and {more} more");
                }
                Ok(out)
            }
            Some(other) => Err(format!("no 'memory {other}' (see rf-inspect --help)")),
        }
    }

    fn lang(&mut self, args: &[String]) -> Out {
        let what = args.first().map(String::as_str).ok_or("lang: say what to do: list, get, set, keys, use, off")?;
        let rest = &args[1..];
        let (method, params): (&str, Json) = match what {
            "list" => ("Language.getLanguages", Json::Null),
            "get" | "keys" => ("Language.getTable", Json::obj([("search", rest.join(" ").into())])),
            "set" => {
                let mut words = rest.to_vec();
                let mut p = Json::obj::<&str>([]);
                if let Some(k) = words.iter().position(|w| w == "--lang") {
                    let code = words.get(k + 1).cloned().ok_or("lang set: --lang needs a code")?;
                    words.drain(k..k + 2);
                    p.set("code", code);
                }
                let [key, text @ ..] = words.as_slice() else { return Err("lang set: give a key and a text".into()) };
                if text.is_empty() {
                    return Err("lang set: give a key and a text".into());
                }
                p.set("key", key.as_str()).set("text", text.join(" "));
                ("Language.setTranslation", p)
            }
            "use" => ("Language.setLanguage", Json::obj([("code", rest.first().ok_or("lang use: give a language code")?.as_str().into())])),
            "off" => ("Language.setLanguage", Json::obj([("code", Json::Null)])),
            other => return Err(format!("no 'lang {other}' (see rf-inspect --help)")),
        };
        let mut result = self.call(method, params)?;
        if what == "get" {
            // the one key asked for, and who uses it
            let key = rest.first().ok_or("lang get: give a key")?;
            let row = result.get("keys").items().iter().find(|k| k.get("key").as_str() == Some(key.as_str())).cloned();
            let usage = self.call("Language.getKeyUsage", Json::obj([("key", key.as_str().into())]))?;
            if self.json {
                return Ok(Json::obj([("key", key.as_str().into()), ("row", row.into()), ("usage", usage)]).pretty());
            }
            let langs: Vec<String> = result.get("languages").items().iter().map(text_of).collect();
            let row = row.unwrap_or_default();
            let mut out: Vec<String> = langs.iter().map(|c| match row.get("values").get(c).as_str() {
                Some(v) => format!("{c}: {v}"),
                None => format!("{c}: (missing)"),
            }).collect();
            out.extend(usage.get("nodes").items().iter().map(|n| format!("used by {} id={} ({})", text_of(n.get("description")), text_of(n.get("nodeId")), text_of(n.get("property")))));
            return Ok(out.join("\n"));
        }
        if self.json {
            return Ok(result.pretty());
        }
        Ok(match what {
            "list" | "use" | "off" => {
                let lines: Vec<String> = result.get("languages").items().iter().map(|l| {
                    let file = match (l.get("file").as_str(), l.get("writable").as_bool() == Some(true)) {
                        (Some(f), true) => f.to_string(),
                        (Some(f), false) => format!("{f} (cannot be written)"),
                        (None, _) => "from code (cannot be written)".to_string(),
                    };
                    format!("{}{:4}{:>5} keys  {file}", if l.get("active").as_bool() == Some(true) { "* " } else { "  " }, text_of(l.get("code")), text_of(l.get("keys")))
                }).collect();
                if lines.is_empty() { "no languages are loaded".into() } else { lines.join("\n") }
            }
            "keys" => {
                let langs: Vec<String> = result.get("languages").items().iter().map(text_of).collect();
                let rows: Vec<String> = result.get("keys").items().iter().map(|k| {
                    let missing = k.get("missing").items().iter().map(text_of).collect::<Vec<_>>();
                    let mark = if missing.is_empty() { String::new() } else { format!("  (missing in {})", missing.join(", ")) };
                    let values = langs.iter().filter_map(|c| k.get("values").get(c).as_str().map(|v| format!("{c}={v:?}"))).collect::<Vec<_>>().join(" ");
                    format!("{}  {values}{mark}", text_of(k.get("key")))
                }).collect();
                if rows.is_empty() { "no keys".into() } else { rows.join("\n") }
            }
            _ => {
                let file = match (result.get("file").as_str(), result.get("writeBack").as_bool() == Some(true)) {
                    (Some(f), true) => format!("  ({f}: 'rf-inspect edit save' writes it)"),
                    _ => String::new(),
                };
                result.set("note", format!("{}={:?} in '{}'{file}", text_of(result.get("key")), text_of(result.get("text")), text_of(result.get("code"))));
                done(&result)
            }
        })
    }

    /// Record the app's trace over the protocol (`Profiler.enable`) and
    /// say where the time goes.
    fn profile(&mut self, args: &[String]) -> Out {
        use rf_util::time::Instant;
        use std::time::Duration;
        let (mut frames, mut seconds, mut zones, mut save) = (60usize, 10.0f64, true, None);
        let mut rest = args.iter();
        while let Some(a) = rest.next() {
            let mut number = |what: &str| rest.next().and_then(|v| v.parse::<f64>().ok()).filter(|v| *v > 0.0).ok_or_else(|| format!("profile: {what} wants a number above 0"));
            match a.as_str() {
                "--frames" => frames = number("--frames")? as usize,
                "--seconds" => seconds = number("--seconds")?,
                "--no-zones" => zones = false,
                "--save" => save = Some(rest.next().ok_or("profile: --save wants a file name")?.clone()),
                other => return Err(format!("profile: no option '{other}' (see rf-inspect --help)")),
            }
        }
        self.client.events.clear();
        self.client.call("Profiler.enable", Json::obj([("interval", Json::Int(50)), ("zones", zones.into())]))?;
        let mut viewer = rf_trace::Collector::remote(3600.0);
        let deadline = Instant::now() + Duration::from_secs_f64(seconds);
        let mut dropped = 0;
        let mut broken = None;
        while viewer.capture().frames.len() < frames && Instant::now() < deadline {
            let Some(event) = self.client.next_event(Duration::from_millis(100))? else { continue };
            if event.get("method").as_str() != Some("Profiler.data") {
                continue;
            }
            let p = event.get("params");
            let names: Vec<&str> = p.get("names").items().iter().filter_map(Json::as_str).collect();
            let data = p.get("data").as_str().and_then(rf_inspect::base64_decode).unwrap_or_default();
            dropped += p.get("dropped").as_u64().unwrap_or(0);
            if let Err(e) = viewer.feed(p.get("firstName").as_u64().unwrap_or(1) as u32, &names, &data) {
                broken = Some(e.to_string());
                break;
            }
        }
        let _ = self.client.call("Profiler.disable", Json::Null);
        if let Some(e) = broken {
            return Err(e);
        }
        viewer.add_lost(dropped);
        let c = viewer.capture();
        if let Some(path) = &save {
            c.save(path).map_err(|e| format!("{path}: {e}"))?;
        }
        // the frames, in milliseconds
        let ms = |ns: u64| ns as f64 / 1e6;
        let times: Vec<f64> = c.frames.iter().take(frames).map(|f| ms(f.end - f.start)).collect();
        // the zones by name, over every lane: (name, count, total, longest)
        let mut by_name: Vec<(u32, u64, u64, u64)> = Vec::new();
        for zone in c.threads.iter().flat_map(|t| &t.rows).flatten() {
            match by_name.iter_mut().find(|z| z.0 == zone.name) {
                Some(z) => *z = (z.0, z.1 + 1, z.2 + zone.duration(), z.3.max(zone.duration())),
                None => by_name.push((zone.name, 1, zone.duration(), zone.duration())),
            }
        }
        by_name.sort_by(|a, b| b.2.cmp(&a.2).then(a.0.cmp(&b.0)));
        if self.json {
            let zones = by_name.iter().map(|z| Json::obj([("name", c.name(z.0).into()), ("count", z.1.into()), ("totalMs", ms(z.2).into()), ("maxMs", ms(z.3).into())]));
            let counters = c.counters.iter().map(|t| Json::obj([("name", c.name(t.name).into()), ("samples", (t.samples.len() as u64).into()), ("last", t.samples.back().map_or(Json::Null, |s| s.1.into()))]));
            let lanes = c.threads.iter().map(|t| Json::obj([("name", t.name.as_str().into()), ("zones", (t.rows.iter().map(|r| r.len()).sum::<usize>() as u64).into())]));
            return Ok(Json::obj([("frames", Json::arr(times.iter().copied())), ("zones", Json::arr(zones)), ("counters", Json::arr(counters)), ("lanes", Json::arr(lanes)), ("lost", c.lost.into()), ("saved", save.map_or(Json::Null, Json::Str))]).pretty());
        }
        let mut out = Vec::new();
        if times.is_empty() {
            out.push(format!("no frame in {seconds} seconds: the app is idle (it draws only when something changes)"));
        } else {
            let mut sorted = times.clone();
            sorted.sort_by(f64::total_cmp);
            let mean = times.iter().sum::<f64>() / times.len() as f64;
            let slowest = times.iter().copied().enumerate().max_by(|a, b| a.1.total_cmp(&b.1)).expect("a frame");
            out.push(format!("{} frames: mean {mean:.2} ms ({:.0} fps), median {:.2} ms, slowest {:.2} ms (frame {})", times.len(), 1000.0 / mean.max(1e-6), sorted[sorted.len() / 2], slowest.1, slowest.0));
            if times.len() < frames {
                out.push(format!("(the app drew {} frames in {seconds} seconds, not {frames}: it draws only when something changes)", times.len()));
            }
        }
        if !by_name.is_empty() {
            out.push(format!("{:>10} {:>8} {:>10} {:>10}  zone", "total ms", "count", "mean ms", "max ms"));
            for z in by_name.iter().take(20) {
                out.push(format!("{:>10.2} {:>8} {:>10.3} {:>10.3}  {}", ms(z.2), z.1, ms(z.2) / z.1 as f64, ms(z.3), c.name(z.0)));
            }
        }
        for track in &c.counters {
            if let Some((_, last)) = track.samples.back() {
                out.push(format!("counter {}: {last} ({} samples)", c.name(track.name), track.samples.len()));
            }
        }
        if c.lost > 0 {
            out.push(format!("{} records were lost (the app's ring was full, or the connection was slow)", c.lost));
        }
        if let Some(path) = save {
            out.push(format!("saved {path}: load it in the profiler (Load)"));
        }
        Ok(out.join("\n"))
    }

    fn run(&mut self, command: &str, args: &[String]) -> Out {
        if command == "edit" {
            return self.edit(args);
        }
        if command == "lang" {
            return self.lang(args);
        }
        match command {
            "anim" => return self.anim(args),
            "log" => return self.log(args),
            "eval" => return self.eval(args),
            "memory" => return self.memory(args),
            "profile" => return self.profile(args),
            _ => {}
        }
        let none = Json::Null;
        let arg = |i: usize, what: &str| args.get(i).map(String::as_str).ok_or_else(|| format!("{command}: {what} is missing (see rf-inspect --help)"));
        // commands that print the raw answer with --json, or as text
        let (method, params): (&str, Json) = match command {
            "info" => ("Inspector.getInfo", none),
            "tree" => ("DOM.getDocument", Json::obj([("depth", Json::Int(args.first().and_then(|d| d.parse().ok()).unwrap_or(-1)))])),
            "snapshot" => ("Renderfi.snapshot", if args.is_empty() { none } else { self.node_params(args)? }),
            "query" => ("Renderfi.find", Json::obj([("selector", Json::Str(args.join(" ")))])),
            "find" => ("Renderfi.find", target(args)?),
            "styles" => ("CSS.getMatchedStylesForNode", self.node_params(args)?),
            "computed" => {
                // the last word may be a property name
                let split = if args.len() > 1 && !args[args.len() - 1].contains(['=', '#', '.', ' ']) { args.len() - 1 } else { args.len() };
                let node = self.node_params(&args[..split])?;
                let style = self.call("CSS.getComputedStyleForNode", node)?;
                let wanted = args.get(split);
                let lines: Vec<String> = style.get("computedStyle").items().iter().filter(|p| wanted.is_none_or(|w| p.get("name").as_str() == Some(w))).map(|p| format!("{}: {}", text_of(p.get("name")), text_of(p.get("value")))).collect();
                return if self.json { Ok(style.pretty()) } else { Ok(lines.join("\n")) };
            }
            "props" => ("Renderfi.getProperties", self.node_params(args)?),
            "parts" => match self.node(args)? {
                Json::Str(part) => ("Renderfi.getParts", Json::obj([("partId", Json::Str(part))])),
                node => ("Renderfi.getParts", Json::obj([("nodeId", node)])),
            },
            "set-part" => {
                let n = args.len();
                if n < 3 {
                    return Err("set-part: give a part (a part id or a selector with >>), a name and a value".into());
                }
                let part = match self.node(&args[..n - 2])? {
                    Json::Str(part) => part,
                    _ => return Err("set-part: the target is a node, not a part (use a part id or a selector with >>)".into()),
                };
                let value = match args[n - 1].as_str() {
                    "true" => Json::Bool(true),
                    "false" => Json::Bool(false),
                    v => v.parse::<f64>().map_or_else(|_| Json::from(v), Json::Num),
                };
                ("Renderfi.setPartProperty", Json::obj([("partId", Json::Str(part)), ("name", args[n - 2].as_str().into()), ("value", value)]))
            }
            "box" => ("DOM.getBoxModel", self.node_params(args)?),
            "source" => ("DOM.getSource", self.node_params(args)?),
            "set-style" | "set" => {
                let this_node = command == "set" && args.iter().any(|a| a == "--this-node");
                let args: Vec<String> = args.iter().filter(|a| *a != "--this-node").cloned().collect();
                let n = args.len();
                if n < 3 {
                    return Err(format!("{command}: give a target, a name and a value"));
                }
                let node = self.node(&args[..n - 2])?;
                if command == "set" {
                    ("DOM.setAttributeValue", Json::obj([("nodeId", node), ("name", args[n - 2].as_str().into()), ("value", args[n - 1].as_str().into()), ("thisNode", this_node.into())]))
                } else {
                    ("CSS.setProperty", Json::obj([("styleId", format!("node:{}", text_of(&node)).into()), ("name", args[n - 2].as_str().into()), ("value", args[n - 1].as_str().into())]))
                }
            }
            "set-rule" => ("CSS.setProperty", Json::obj([("styleId", arg(0, "the styleId")?.into()), ("name", arg(1, "the property name")?.into()), ("value", args.get(2..).unwrap_or_default().join(" ").into())])),
            "toggle" => ("CSS.toggleProperty", Json::obj([("styleId", arg(0, "the styleId")?.into()), ("name", arg(1, "the property name")?.into()), ("disabled", (args.get(2).map(String::as_str) != Some("on")).into())])),
            "edits" => ("CSS.getEdits", none),
            "diff" => ("CSS.exportDiff", none),
            "revert" => match args.first() {
                Some(id) => ("CSS.revertEdit", Json::obj([("editId", Json::Int(id.parse().map_err(|_| "revert: the edit id is a number")?))])),
                None => ("CSS.revertAll", none),
            },
            "highlight" => ("Overlay.highlightNode", self.node_params(args)?),
            "unhighlight" => ("Overlay.hideHighlight", none),
            "click" => ("Renderfi.click", target(args)?),
            "hover" => ("Renderfi.hover", target(args)?),
            "scroll" => {
                let n = args.len().max(1);
                let mut p = target(&args[..n - 1])?;
                p.set("deltaY", Json::Num(arg(n - 1, "the amount")?.parse().map_err(|_| "scroll: the amount is a number of pixels")?));
                ("Renderfi.scroll", p)
            }
            "type" => {
                let mut p = if args.len() > 1 { target(&args[1..])? } else { Json::obj::<&str>([]) };
                // the element is named by the other keys: `text` is what to type
                if !p.get("text").is_null() {
                    return Err("type: name the element by selector, role, id or a node id (text= is what to type)".into());
                }
                p.set("text", arg(0, "the text")?);
                ("Renderfi.type", p)
            }
            "press" => ("Renderfi.press", Json::obj([("key", arg(0, "the key")?.into())])),
            "wait" => {
                let states = ["visible", "hidden", "attached", "detached"];
                let mut words = args.to_vec();
                let timeout = words.last().and_then(|w| w.parse::<i64>().ok()).filter(|_| words.len() > 1);
                if timeout.is_some() {
                    words.pop();
                }
                let state = words.last().filter(|w| states.contains(&w.as_str()) && words.len() > 1).cloned();
                if state.is_some() {
                    words.pop();
                }
                let mut p = target(&words)?;
                if let Some(s) = state {
                    p.set("state", s);
                }
                if let Some(t) = timeout {
                    p.set("timeout", t);
                }
                ("Renderfi.waitFor", p)
            }
            "screenshot" => {
                let file = arg(0, "the file name")?;
                let params = if args.len() > 1 { self.node_params(&args[1..])? } else { none };
                let shot = self.call("Page.captureScreenshot", params)?;
                let png = rf_inspect::base64_decode(shot.get("data").as_str().unwrap_or("")).ok_or("the app sent a picture that cannot be read")?;
                std::fs::write(file, &png).map_err(|e| format!("{file}: {e}"))?;
                return Ok(format!("{file}: {}x{} pixels, {} bytes", text_of(shot.get("width")), text_of(shot.get("height")), png.len()));
            }
            "methods" => ("Inspector.getMethods", none),
            "call" => {
                let params = match args.get(1) {
                    Some(text) => Json::parse(text).map_err(|e| format!("the parameters are not JSON: {e}"))?,
                    None => none,
                };
                return self.call(arg(0, "the method name")?, params).map(|r| r.pretty());
            }
            other => return Err(format!("no command '{other}' (see rf-inspect --help)")),
        };
        let result = self.call(method, params)?;
        if self.json {
            return Ok(result.pretty());
        }
        Ok(match command {
            "info" => result.pairs().iter().map(|(k, v)| format!("{k}: {}", text_of(v))).collect::<Vec<_>>().join("\n"),
            "tree" => {
                let mut out = String::new();
                tree_lines(result.get("root"), 0, &mut out);
                out
            }
            "parts" => {
                let mut out = String::new();
                let list = if result.get("part").is_null() { result.get("parts").items().to_vec() } else { vec![result.get("part").clone()] };
                for p in &list {
                    part_lines(p, 0, &mut out);
                }
                if out.is_empty() { "no parts".into() } else { out }
            }
            "set-part" => if result.get("queued").as_bool() == Some(true) { "ok (the widget makes the change at its next frame)".into() } else { "ok".into() },
            "snapshot" => text_of(result.get("snapshot")),
            "query" | "find" => {
                let lines: Vec<String> = result
                    .get("nodes")
                    .items()
                    .iter()
                    .map(|n| {
                        let role = match (n.get("role").as_str().unwrap_or(""), n.get("name").as_str().unwrap_or("")) {
                            ("", _) => String::new(),
                            (r, "") => format!("  {r}"),
                            (r, name) => format!("  {r} {name:?}"),
                        };
                        let state = [("visible", "hidden"), ("enabled", "disabled")].iter().filter(|(k, _)| n.get(k).as_bool() == Some(false)).map(|(_, w)| format!(" ({w})")).collect::<String>();
                        format!("{} {} id={}{role}{state}", text_of(n.get("description")), bounds(n.get("bounds")), text_of(n.get("nodeId")))
                    })
                    .collect();
                if lines.is_empty() { "nothing found".into() } else { lines.join("\n") }
            }
            "styles" => {
                let mut out = String::new();
                let rule = |r: &Json, out: &mut String| {
                    let place = match (r.get("sourceURL").as_str(), r.get("line").as_u64(), r.get("styleSheetId").as_str()) {
                        (Some(f), Some(l), _) => format!("{f}:{l}"),
                        (None, Some(l), Some(s)) => format!("{s}:{l}"),
                        (_, _, s) => s.unwrap_or("").to_string(),
                    };
                    let media = r.get("media").as_str().map(|m| format!("@media {m} ")).unwrap_or_default();
                    out.push_str(&format!("{media}{} {{    /* {place}  {} */\n", text_of(r.get("selectorList").get("text")), text_of(r.get("styleId"))));
                    style_lines(r.get("style"), out);
                    out.push_str("}\n");
                };
                if !result.get("inlineStyle").is_null() {
                    out.push_str(&format!("element.style {{    /* {} */\n", text_of(result.get("inlineStyle").get("styleId"))));
                    style_lines(result.get("inlineStyle"), &mut out);
                    out.push_str("}\n");
                }
                // the strongest rule first, as an inspector shows them
                for r in result.get("matchedCSSRules").items().iter().rev() {
                    rule(r.get("rule"), &mut out);
                }
                for from in result.get("inherited").items() {
                    out.push_str(&format!("\ninherited from {}\n", text_of(from.get("description"))));
                    for r in from.get("matchedCSSRules").items().iter().rev() {
                        rule(r.get("rule"), &mut out);
                    }
                }
                out
            }
            "props" => {
                let lines: Vec<String> = result.get("properties").items().iter().map(|p| format!("{}{} = {}  ({})", if p.get("isSet").as_bool() == Some(true) { "* " } else { "  " }, text_of(p.get("name")), text_of(p.get("value")), text_of(p.get("kind")))).collect();
                format!("{}{}\n{}\n(* = set on the node)", text_of(result.get("type")), if result.get("native").as_bool() == Some(true) { "  (native widget)" } else { "" }, lines.join("\n"))
            }
            "box" => {
                let m = result.get("model");
                let quad = |name: &str| {
                    let q: Vec<f64> = m.get(name).items().iter().filter_map(Json::as_f64).collect();
                    if q.len() == 8 { format!("{name:8} [{} {} {}x{}]", q[0], q[1], q[4] - q[0], q[5] - q[1]) } else { String::new() }
                };
                let widths = |name: &str| m.get(name).items().iter().map(text_of).collect::<Vec<_>>().join(" ");
                format!("{}\n{}\n{}\n{}\nmargin {}  border {}  padding {}  (top right bottom left)", quad("margin"), quad("border"), quad("padding"), quad("content"), widths("marginWidths"), widths("borderWidths"), widths("paddingWidths"))
            }
            "source" => format!("{}:{}:{}", result.get("file").as_str().unwrap_or("markup"), text_of(result.get("line")), text_of(result.get("column"))),
            "edits" => {
                let lines: Vec<String> = result
                    .get("edits")
                    .items()
                    .iter()
                    .map(|e| {
                        let what = if e.get("disabled").as_bool() == Some(true) { "off".to_string() } else { text_of(e.get("value")) };
                        let place = e.get("selector").as_str().map(str::to_string).unwrap_or_else(|| format!("node {}", text_of(e.get("nodeId"))));
                        format!("{}  {place} {{ {}: {what} }}  {}", text_of(e.get("editId")), text_of(e.get("name")), text_of(e.get("styleId")))
                    })
                    .collect();
                if lines.is_empty() { "no live edits".into() } else { lines.join("\n") }
            }
            "diff" => text_of(result.get("text")),
            "methods" => {
                let line = |m: &Json| format!("{}({})\n    {}", text_of(m.get("name")), text_of(m.get("params")), text_of(m.get("doc")));
                let methods: Vec<String> = result.get("methods").items().iter().map(line).collect();
                let events: Vec<String> = result.get("events").items().iter().map(|e| format!("{}\n    {}", text_of(e.get("name")), text_of(e.get("doc")))).collect();
                format!("{}\n\nevents:\n{}", methods.join("\n"), events.join("\n"))
            }
            "click" | "hover" | "scroll" => format!("{command} at ({}, {}) on {}", text_of(result.get("x")), text_of(result.get("y")), text_of(result.get("target"))),
            "wait" => format!("ok: {} found, id={}", text_of(result.get("count")), text_of(result.get("nodeId"))),
            "set-style" | "set-rule" | "toggle" if !result.get("editId").is_null() => format!("ok: edit {}", text_of(result.get("editId"))),
            _ => done(&result),
        })
    }
}

/// The app to talk to: the one with the pid or name asked for, or the only one.
fn pick(apps: Vec<Endpoint>, pid: Option<u32>, app: Option<&str>) -> Result<Endpoint, String> {
    let listing = |apps: &[Endpoint]| apps.iter().map(|e| format!("  {} {} ({})", e.pid, e.app, e.mode)).collect::<Vec<_>>().join("\n");
    let matching: Vec<Endpoint> = apps.iter().filter(|e| pid.is_none_or(|p| e.pid == p) && app.is_none_or(|a| e.app.contains(a))).cloned().collect();
    match matching.len() {
        1 => Ok(matching.into_iter().next().unwrap()),
        0 if apps.is_empty() => Err("no app can be inspected. Start one in debug or editor mode (RF_MODE=debug), or with RF_INSPECT=1".into()),
        0 => Err(format!("no app matches; these run:\n{}", listing(&apps))),
        _ => Err(format!("several apps run; pick one with --pid or --app:\n{}", listing(&matching))),
    }
}

fn main() -> ExitCode {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let (mut pid, mut app, mut json) = (None, None, false);
    let (mut connect, mut code) = (None, None);
    let (mut listen, mut key) = (None, None);
    // options come before the command
    while args.first().is_some_and(|a| a.starts_with("--")) {
        let option = args.remove(0);
        let value = |args: &mut Vec<String>| if args.is_empty() { None } else { Some(args.remove(0)) };
        match option.as_str() {
            "--help" => {
                println!("{HELP}");
                return ExitCode::SUCCESS;
            }
            "--json" => json = true,
            "--pid" => pid = value(&mut args).and_then(|v| v.parse().ok()),
            "--app" => app = value(&mut args),
            "--connect" => connect = value(&mut args),
            "--code" => code = value(&mut args),
            "--listen" => {
                // (the port is optional: a number right after it)
                let port = args.first().and_then(|a| a.parse::<u16>().ok());
                if port.is_some() {
                    args.remove(0);
                }
                listen = Some(port.unwrap_or(rf_inspect::pair::LISTEN_PORT));
            }
            "--key" => key = value(&mut args),
            other => {
                eprintln!("rf-inspect: no option '{other}' (see --help)");
                return ExitCode::from(2);
            }
        }
    }
    let Some(command) = args.first().cloned() else {
        println!("{HELP}");
        return ExitCode::from(2);
    };
    if command == "help" {
        println!("{HELP}");
        return ExitCode::SUCCESS;
    }
    if let Some(port) = listen {
        // the app dials this tool: wait for the first one that proves the key
        let result = wait_for_app(port, key).and_then(|client| Cli { client, json }.run(&command, &args[1..]));
        return finish(result);
    }
    if let Some(address) = &connect {
        // an app on another device: pair with the code it shows (or the session kept from before)
        let result = Client::connect_device(address, code.as_deref(), &mut ask_code).and_then(|(client, _)| Cli { client, json }.run(&command, &args[1..]));
        return finish(result);
    }
    let apps = rf_inspect::list(&rf_inspect::dir());
    if command == "list" {
        if json {
            println!("{}", Json::Arr(apps.iter().map(|e| e.to_json()).collect()).pretty());
        } else if apps.is_empty() {
            println!("no app can be inspected (start one with RF_MODE=debug or RF_INSPECT=1)");
        } else {
            for e in &apps {
                println!("{}  {}  {}  {:?}", e.pid, e.app, e.mode, e.address);
            }
        }
        return ExitCode::SUCCESS;
    }
    let result = pick(apps, pid, app.as_deref()).and_then(|endpoint| {
        let (client, _) = Client::connect(&endpoint)?;
        Cli { client, json }.run(&command, &args[1..])
    });
    finish(result)
}

/// `--listen`: listen on `port` of every IPv4 address, say how to start
/// the app (on stderr: stdout is the command's answer), and wait for the
/// first app that proves the key.
fn wait_for_app(port: u16, key: Option<String>) -> Result<Client, String> {
    let listener = rf_inspect::AppListener::bind(std::net::SocketAddr::from(([0, 0, 0, 0], port)), key).map_err(|e| format!("cannot listen: {e}"))?;
    for line in listener.banner("rf-inspect") {
        eprintln!("{line}");
    }
    loop {
        match listener.next(std::time::Duration::from_secs(3600)) {
            Some(rf_inspect::Arrival::App { client, info, peer }) => {
                eprintln!("rf-inspect: {} dialed in from {}", info.get("app").as_str().unwrap_or("an app"), peer.ip());
                return Ok(client);
            }
            Some(rf_inspect::Arrival::Refused { peer, app, why }) => eprintln!("rf-inspect: {} from {} was refused: {why}", app.as_deref().unwrap_or("a connection"), peer.ip()),
            None => {}
        }
    }
}

/// Print what a command gave, or why it failed.
fn finish(result: Out) -> ExitCode {
    match result {
        Ok(text) => {
            println!("{}", text.trim_end());
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("rf-inspect: {e}");
            ExitCode::FAILURE
        }
    }
}

/// Ask the person at the terminal for the pairing code the app shows.
/// `None` when nobody is there to ask (a script: it gives `--code`).
fn ask_code() -> Option<String> {
    use std::io::{IsTerminal, Write};
    if !std::io::stdin().is_terminal() {
        return None;
    }
    eprintln!("{}", rf_inspect::pair::WHERE_THE_CODE_IS);
    eprint!("pairing code (418 207 or 418207): ");
    let _ = std::io::stderr().flush();
    let mut line = String::new();
    std::io::stdin().read_line(&mut line).ok()?;
    Some(line.trim().to_string()).filter(|code| !code.is_empty())
}
