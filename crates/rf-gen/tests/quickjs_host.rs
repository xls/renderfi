//! The QuickJS example host (examples/quickjs: JavaScript and TypeScript)
//! builds against the generated bindings (bindings/quickjs) and passes its
//! headless test: the API from script, a script UI, a native widget class,
//! script sections, ES modules, hot reload that keeps state, the type
//! stripper on its corpus, signals, timers, Promises, fetch with cancel
//! against a local server, the compile stage and editor help. Then the host
//! serves an editor as its language server. No window is opened.
//!
//! It needs a C and a C++ compiler, QuickJS in third_party/quickjs
//! (scripts/bootstrap_quickjs.sh) and the C library
//! (cargo build --release -p rf-capi). Without one of them it is skipped
//! with a message: it never downloads anything and never runs cargo.

mod common;

use common::{ask, mtime, newest_source, send};
use std::path::Path;
use std::process::Command;

#[test]
fn quickjs_example_host() {
    if !cfg!(target_os = "linux") {
        eprintln!("skipped: scripts/build_quickjs_example.sh runs on Linux here (docs/guide/typescript.md has the other systems) (docs/guide/scripting.md has the other systems)");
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
    let out = Command::new("sh").arg(root.join("scripts/build_quickjs_example.sh")).args(["--no-cargo", "--no-fetch"]).current_dir(&root).output();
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
    assert!(out.status.success(), "the QuickJS example failed:\n{text}");
    assert!(text.contains("PASSED"), "the QuickJS test did not pass:\n{text}");
    eprintln!("{text}");
    host_serves_an_editor(&root);
}

/// The host as the language server of an editor (VS Code): completion,
/// hover and signature help for a .ts file, from renderfi.d.ts and the file.
fn host_serves_an_editor(root: &Path) {
    use std::io::BufReader;
    use std::process::Stdio;
    let mut child = Command::new(root.join("out/quickjs/rf_qjs_host"))
        .args(["--language-server"])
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
    let uri = rf_util::uri::path_to_file_uri(&root.join("examples/quickjs/scripts/widget.ts"));
    let text = "class Dial implements rf.NativeWidget {\n    \n}\nfunction f(n: rf.Node) {\n    ui.;\n    ui.styles.set(\"a\", \n}\n";
    let quoted = rf_util::Json::from(text).to_string();
    send(&mut to, &format!(r#"{{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{{"textDocument":{{"uri":"{uri}","languageId":"typescript","version":1,"text":{quoted}}}}}}}"#));
    let at = |id: i64, method: &str, line: u32, ch: u32, to: &mut std::process::ChildStdin, from: &mut BufReader<std::process::ChildStdout>| {
        ask(to, from, id, method, &format!(r#"{{"textDocument":{{"uri":"{uri}"}},"position":{{"line":{line},"character":{ch}}}}}"#))
    };
    let labels = |m: &rf_util::Json| m.get("result").get("items").items().iter().filter_map(|i| i.get("label").as_str().map(str::to_string)).collect::<Vec<_>>();
    let list = at(2, "textDocument/completion", 4, 7, &mut to, &mut from);
    let names = labels(&list);
    assert!(names.iter().any(|l| l == "loadMarkup") && names.iter().any(|l| l == "querySelector") && names.iter().any(|l| l == "styles"), "ui. completes: {:?}", &names[..names.len().min(10)]);
    let list = at(3, "textDocument/completion", 1, 4, &mut to, &mut from);
    let names = labels(&list);
    assert_eq!(names.first().map(String::as_str), Some("Implement missing members"), "{names:?}");
    assert!(names.iter().any(|l| l == "paint") && names.iter().any(|l| l == "event"));
    let sig = at(4, "textDocument/signatureHelp", 5, 23, &mut to, &mut from);
    assert_eq!(sig.get("result").get("activeParameter").as_i64(), Some(1), "{sig}");
    assert!(sig.get("result").get("signatures").items()[0].get("label").as_str().unwrap().contains("set(name: string, css: string)"), "{sig}");
    let hover = at(5, "textDocument/hover", 4, 5, &mut to, &mut from);
    assert!(hover.get("result").get("contents").get("value").as_str().unwrap_or("").contains("context"), "{hover}");
    ask(&mut to, &mut from, 6, "shutdown", "null");
    send(&mut to, r#"{"jsonrpc":"2.0","method":"exit"}"#);
    let status = child.wait().unwrap();
    assert!(status.success(), "the language server ends cleanly after shutdown and exit");
}
