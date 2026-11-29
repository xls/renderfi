//! The AngelScript example host (examples/angelscript) builds against the
//! generated bindings (bindings/angelscript) and passes its headless test:
//! a script UI, native widgets written in script, a forced script exception
//! that becomes a diagnostic, hot reload that keeps state, and a plugin that
//! is unloaded and loaded again, editor help and the compile stage. Then the
//! host serves an editor as its language server. No window is opened.
//!
//! It needs a C++ compiler, AngelScript in third_party/angelscript
//! (scripts/bootstrap_angelscript.sh) and the C library
//! (cargo build --release -p rf-capi). Without one of them it is skipped
//! with a message: it never downloads anything and never runs cargo.

use std::path::Path;
use std::process::Command;
use std::time::SystemTime;

fn mtime(p: &Path) -> Option<SystemTime> {
    std::fs::metadata(p).and_then(|m| m.modified()).ok()
}

/// The newest change to what the C library is built from.
fn newest_source(root: &Path) -> Option<SystemTime> {
    let mut newest = mtime(&root.join("spec/renderfi.rfspec"))?;
    for e in std::fs::read_dir(root.join("crates/rf-capi/src")).ok()?.flatten() {
        if let Some(t) = mtime(&e.path()) {
            newest = newest.max(t);
        }
    }
    Some(newest)
}

#[test]
fn angelscript_example_host() {
    if !cfg!(target_os = "linux") {
        eprintln!("skipped: scripts/build_angelscript_example.sh is for Linux (docs/guide/scripting.md has the other systems)");
        return;
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap();
    let target = std::env::var_os("CARGO_TARGET_DIR").map(Into::into).unwrap_or_else(|| root.join("target"));
    let lib = target.join("release/librenderfi_c.a");
    match (mtime(&lib), newest_source(&root)) {
        (None, _) => {
            eprintln!("skipped: {} is not built (cargo build --release -p rf-capi)", lib.display());
            return;
        }
        (Some(built), Some(source)) if built < source => {
            eprintln!("skipped: {} is older than its sources (cargo build --release -p rf-capi)", lib.display());
            return;
        }
        _ => {}
    }
    let out = Command::new("sh").arg(root.join("scripts/build_angelscript_example.sh")).args(["--no-cargo", "--no-fetch"]).current_dir(&root).output();
    let out = match out {
        Ok(o) => o,
        Err(e) => {
            eprintln!("skipped: cannot run sh ({e})");
            return;
        }
    };
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    if out.status.code() == Some(77) {
        eprintln!("{}", text.trim());
        return;
    }
    assert!(out.status.success(), "the AngelScript example failed:\n{text}");
    assert!(text.contains("PASSED"), "the AngelScript test did not pass:\n{text}");
    eprintln!("{text}");
    host_serves_an_editor(&root);
}

/// One message of the Language Server Protocol: a header, then JSON.
fn send(to: &mut impl std::io::Write, json: &str) {
    write!(to, "Content-Length: {}\r\n\r\n{json}", json.len()).unwrap();
    to.flush().unwrap();
}

fn receive(from: &mut impl std::io::BufRead) -> rf_util::Json {
    let mut length = 0;
    loop {
        let mut line = String::new();
        assert!(from.read_line(&mut line).unwrap() > 0, "the server ended its output");
        let line = line.trim();
        if line.is_empty() {
            break;
        }
        if let Some(n) = line.strip_prefix("Content-Length:") {
            length = n.trim().parse().unwrap();
        }
    }
    let mut body = vec![0; length];
    from.read_exact(&mut body).unwrap();
    rf_util::Json::parse(std::str::from_utf8(&body).unwrap()).unwrap()
}

/// Send a request and take messages until its answer comes.
fn ask(to: &mut impl std::io::Write, from: &mut impl std::io::BufRead, id: i64, method: &str, params: &str) -> rf_util::Json {
    send(to, &format!(r#"{{"jsonrpc":"2.0","id":{id},"method":"{method}","params":{params}}}"#));
    loop {
        let m = receive(from);
        if m.get("id").as_i64() == Some(id) {
            return m;
        }
    }
}

/// The host as the language server of an editor (VS Code): completion,
/// hover and signature help for an .as file, from the running engine.
fn host_serves_an_editor(root: &Path) {
    use std::io::BufReader;
    use std::process::Stdio;
    let mut child = Command::new(root.join("out/angelscript/rf_as_host"))
        .args(["--language-server", "examples/angelscript/scripts/widget.as"])
        .env("RF_PLATFORM", "headless")
        .current_dir(root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("the host starts as a language server");
    let mut to = child.stdin.take().unwrap();
    let mut from = BufReader::new(child.stdout.take().unwrap());
    let init = ask(&mut to, &mut from, 1, "initialize", r#"{"capabilities":{}}"#);
    assert!(init.get("result").get("capabilities").get("signatureHelpProvider").get("triggerCharacters").items().iter().any(|t| t.as_str() == Some("(")));
    send(&mut to, r#"{"jsonrpc":"2.0","method":"initialized","params":{}}"#);
    let uri = rf_util::uri::path_to_file_uri(&root.join("examples/angelscript/scripts/widget.as"));
    let text = "class Dial : NativeWidget {\n    \n}\nvoid f(Node n) {\n    ui.;\n    ui.styles.set(\"a\", \n}\n";
    let quoted = rf_util::Json::from(text).to_string();
    send(&mut to, &format!(r#"{{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{{"textDocument":{{"uri":"{uri}","languageId":"angelscript","version":1,"text":{quoted}}}}}}}"#));
    let at = |id: i64, method: &str, line: u32, ch: u32, to: &mut std::process::ChildStdin, from: &mut BufReader<std::process::ChildStdout>| {
        ask(to, from, id, method, &format!(r#"{{"textDocument":{{"uri":"{uri}"}},"position":{{"line":{line},"character":{ch}}}}}"#))
    };
    let labels = |m: &rf_util::Json| m.get("result").get("items").items().iter().filter_map(|i| i.get("label").as_str().map(str::to_string)).collect::<Vec<_>>();
    // members of the API after `ui.`, with the spec's docs
    let list = at(2, "textDocument/completion", 4, 7, &mut to, &mut from);
    let names = labels(&list);
    assert!(names.iter().any(|l| l == "loadMarkup") && names.iter().any(|l| l == "querySelector") && names.iter().any(|l| l == "styles"), "ui. completes: {:?}", &names[..names.len().min(10)]);
    // the callbacks a widget class does not have, as snippets
    let list = at(3, "textDocument/completion", 1, 4, &mut to, &mut from);
    let names = labels(&list);
    assert_eq!(names.first().map(String::as_str), Some("Implement missing members"), "{names:?}");
    assert!(names.iter().any(|l| l == "paint") && names.iter().any(|l| l == "event"));
    // signature help in a call, and the doc on hover
    let sig = at(4, "textDocument/signatureHelp", 5, 23, &mut to, &mut from);
    assert_eq!(sig.get("result").get("activeParameter").as_i64(), Some(1), "{sig}");
    assert!(sig.get("result").get("signatures").items()[0].get("label").as_str().unwrap().contains("set(const string&in name"), "{sig}");
    let hover = at(5, "textDocument/hover", 4, 5, &mut to, &mut from);
    assert!(hover.get("result").get("contents").get("value").as_str().unwrap_or("").contains("context"), "{hover}");
    ask(&mut to, &mut from, 6, "shutdown", "null");
    send(&mut to, r#"{"jsonrpc":"2.0","method":"exit"}"#);
    let status = child.wait().unwrap();
    assert!(status.success(), "the language server ends cleanly after shutdown and exit");
}
