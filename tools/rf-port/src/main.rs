//! rf-port: port a web app to renderfi from captures of the running app,
//! and port it again when the web app changes. See `rf-port --help` and
//! docs/guide/howto-port-by-diff.md.

use rf_port::{check, convert, diff, html, jsx, map};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const HELP: &str = "rf-port: tools to port a web app to renderfi, and to port it again when it changes

  rf-port rfml <capture.html> [options]
      The captured DOM (tools/rf-port/capture.mjs) as RFML of the HTML preset.
      The web's class names are kept, so the web's CSS applies unchanged.
      With the JSX source, text values become bindings, lists <repeat>,
      conditions <show> and handlers on-* actions. The report (on stderr)
      lists what could not be mapped and what renderfi warns about.
        --source <file.tsx>   a JSX or TSX source file (more than one: repeat it)
        --select <css>        convert this element of the capture (tag, .class, #id, [attr])
        --component <name>    write a <component> of this name, with the props of the source
        --boxes <file.txt>    the capture's box file (default: <capture>.txt when it exists)
        --css <file.css>      load this stylesheet in the check (more than one: repeat it)
        --out <file.rfml>     write the RFML here (default: stdout)
        --report <file>       write the report here (default: stderr)
        --no-check            do not load the output into renderfi
        --all-notes           also list what was mapped (lists, conditions, handlers)

  rf-port diff <old.html> <new.html> [options]
      The structural difference of two captures of the same component:
      elements added, removed and moved, classes, texts and attributes changed.
        --select <css>        compare this element of both captures
        --numbers             report text changes that are only digits (counts, clocks)
        --no-text             do not report text changes
        --no-fold             compare every row of a list, not only the first
        --no-snippets         do not print the RFML of added elements
        --ignore-attr <name>  do not report changes of this attribute (repeat it)
        --lines <n>           lines of RFML for each added element (default 12)

  rf-port changes [port-map.txt] [--to <commit>] [--write]
      What changed in the web app since the commit of the port map, and the
      port files and captures to look at. --write sets the map's commit to --to.
";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("rfml") => rfml(&args[1..]),
        Some("diff") => diff_cmd(&args[1..]),
        Some("changes") => changes(&args[1..]),
        Some("-h" | "--help" | "help") | None => {
            print!("{HELP}");
            Ok(())
        }
        Some(other) => Err(format!("unknown command `{other}`: see rf-port --help")),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("rf-port: {e}");
            ExitCode::FAILURE
        }
    }
}

/// The command line: positional words, flags, and options with values.
struct Args {
    words: Vec<String>,
    opts: Vec<(String, String)>,
    flags: Vec<String>,
}

impl Args {
    fn parse(args: &[String], with_value: &[&str]) -> Result<Args, String> {
        let mut a = Args { words: Vec::new(), opts: Vec::new(), flags: Vec::new() };
        let mut i = 0;
        while i < args.len() {
            let w = &args[i];
            if let Some(name) = w.strip_prefix("--") {
                if with_value.contains(&name) {
                    let v = args.get(i + 1).ok_or(format!("--{name} needs a value"))?;
                    a.opts.push((name.to_string(), v.clone()));
                    i += 2;
                    continue;
                }
                a.flags.push(name.to_string());
            } else {
                a.words.push(w.clone());
            }
            i += 1;
        }
        Ok(a)
    }

    fn get(&self, name: &str) -> Option<&str> {
        self.opts.iter().rev().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
    }

    fn all(&self, name: &str) -> Vec<&str> {
        self.opts.iter().filter(|(n, _)| n == name).map(|(_, v)| v.as_str()).collect()
    }

    fn flag(&self, name: &str) -> bool {
        self.flags.iter().any(|f| f == name)
    }
}

fn read(path: &str) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))
}

/// The nodes of a capture, or of the element `--select` picks in it.
fn capture(path: &str, select: Option<&str>) -> Result<Vec<html::Node>, String> {
    let nodes = html::parse(&read(path)?);
    match select {
        None => Ok(nodes),
        Some(sel) => html::select(&nodes, sel).map(|e| vec![html::Node::Element(e.clone())]).ok_or(format!("{path}: no element matches `{sel}`")),
    }
}

fn rfml(args: &[String]) -> Result<(), String> {
    let a = Args::parse(args, &["source", "select", "component", "boxes", "css", "out", "report"])?;
    let [path] = &a.words[..] else { return Err("rf-port rfml <capture.html>: one capture".into()) };
    let nodes = capture(path, a.get("select"))?;
    let mut sources = Vec::new();
    for s in a.all("source") {
        sources.push(jsx::Source::read(s, &read(s)?));
    }
    let boxes = match a.get("boxes") {
        Some(b) => Some(read(b)?),
        None => {
            let guess = Path::new(path).with_extension("txt");
            std::fs::read_to_string(guess).ok()
        }
    };
    let opts = convert::Options { sources, displays: boxes.as_deref().map(rf_port::displays), component: a.get("component").map(str::to_string) };
    let out = convert::convert(&nodes, &opts);

    let mut report = String::new();
    let info = ["matched", "handler", "list", "condition", "props"];
    let (mapped, open): (Vec<_>, Vec<_>) = out.notes.iter().partition(|n| info.contains(&n.kind));
    report.push_str(&format!("rf-port rfml {path}: {} note(s) to check, {} mapped\n", open.len(), mapped.len()));
    for n in &open {
        report.push_str(&format!("  {}: {}\n", n.kind, n.text));
    }
    if a.flag("all-notes") {
        for n in &mapped {
            report.push_str(&format!("  {}: {}\n", n.kind, n.text));
        }
    }
    if !a.flag("no-check") {
        let mut css = Vec::new();
        for c in a.all("css") {
            css.push((c.to_string(), read(c)?));
        }
        let messages = check::check(&out.rfml, &css, (1280.0, 900.0));
        report.push_str(&format!("renderfi: {} message(s) when it loads the output\n", messages.len()));
        for m in counted(&messages) {
            report.push_str(&format!("  {m}\n"));
        }
    }
    match a.get("out") {
        Some(o) => std::fs::write(o, &out.rfml).map_err(|e| format!("{o}: {e}"))?,
        None => print!("{}", out.rfml),
    }
    match a.get("report") {
        Some(r) => std::fs::write(r, &report).map_err(|e| format!("{r}: {e}"))?,
        None => eprint!("{report}"),
    }
    Ok(())
}

/// Equal messages once, with their count.
fn counted(messages: &[String]) -> Vec<String> {
    let mut out: Vec<(String, usize)> = Vec::new();
    for m in messages {
        match out.iter_mut().find(|(t, _)| t == m) {
            Some(slot) => slot.1 += 1,
            None => out.push((m.clone(), 1)),
        }
    }
    out.into_iter().map(|(m, n)| if n > 1 { format!("{m} ({n} times)") } else { m }).collect()
}

fn diff_cmd(args: &[String]) -> Result<(), String> {
    let a = Args::parse(args, &["select", "ignore-attr", "lines"])?;
    let [old, new] = &a.words[..] else { return Err("rf-port diff <old.html> <new.html>".into()) };
    let mut opts = diff::DiffOptions { text: !a.flag("no-text"), numbers: a.flag("numbers"), fold_lists: !a.flag("no-fold"), snippets: !a.flag("no-snippets"), ..diff::DiffOptions::default() };
    opts.ignore_attrs.extend(a.all("ignore-attr").into_iter().map(str::to_string));
    let lines = a.get("lines").map(|l| l.parse().map_err(|_| format!("--lines {l}: not a number"))).transpose()?.unwrap_or(12);
    let changes = diff::diff(&capture(old, a.get("select"))?, &capture(new, a.get("select"))?, &opts);
    print!("{}", diff::print(&changes, lines));
    Ok(())
}

fn changes(args: &[String]) -> Result<(), String> {
    let a = Args::parse(args, &["to"])?;
    let map_path = PathBuf::from(a.words.first().map(String::as_str).unwrap_or("port-map.txt"));
    let to = a.get("to").unwrap_or("HEAD");
    let (text, to_id) = map::changes(&map_path, to)?;
    print!("{text}");
    if a.flag("write") {
        let old = read(&map_path.to_string_lossy())?;
        std::fs::write(&map_path, map::PortMap::with_commit(&old, &to_id)).map_err(|e| format!("{}: {e}", map_path.display()))?;
        println!("{}: commit {to_id}", map_path.display());
    }
    Ok(())
}
