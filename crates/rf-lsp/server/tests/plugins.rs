//! The language server loads a plugin library itself: the plugin's widget
//! completes in an editor without the app running, and when the library
//! is built again with another property list, the next completion shows
//! the new attribute. The plugin is a small C file built here with the C
//! compiler (`CC`, else `cc`); without one the test says so and passes.

use rf_util::Json;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const PLUGIN: &str = r#"
#include "renderfi/renderfi_plugin.h"
#include <string.h>

RF_PLUGIN_INSTALL(lspdemo) {
    RfPropertyDesc props[2];
    RfTypeCreateInfo info;
    RfTypeId type;
    uint32_t count = 1;
    memset(props, 0, sizeof props);
    props[0].sType = RF_STRUCTURE_TYPE_PROPERTY_DESC;
    props[0].name = "level";
    props[0].nameLength = 5;
    props[0].valueType = RF_VALUE_TYPE_FLOAT;
#ifdef LSPDEMO_V2
    props[1].sType = RF_STRUCTURE_TYPE_PROPERTY_DESC;
    props[1].name = "needle";
    props[1].nameLength = 6;
    props[1].valueType = RF_VALUE_TYPE_COLOR;
    count = 2;
#endif
    memset(&info, 0, sizeof info);
    info.sType = RF_STRUCTURE_TYPE_TYPE_CREATE_INFO;
    info.name = "lsp-dial";
    info.nameLength = 8;
    info.base = "box";
    info.baseLength = 3;
    info.pProperties = props;
    info.propertyCount = count;
    return rfRegisterType(pContext->context, &info, &type);
}
"#;

fn compiler() -> Option<String> {
    let cc = std::env::var("CC").unwrap_or_else(|_| "cc".into());
    Command::new(&cc).arg("--version").output().ok().filter(|o| o.status.success()).map(|_| cc)
}

fn library(dir: &Path) -> PathBuf {
    dir.join(if cfg!(windows) { "lspdemo.dll" } else if cfg!(target_vendor = "apple") { "liblspdemo.dylib" } else { "liblspdemo.so" })
}

fn build(cc: &str, dir: &Path, v2: bool) {
    let include = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../include");
    let mut cmd = Command::new(cc);
    cmd.args(["-std=c11", "-shared", "-fPIC", "-DRF_PLUGIN_DYNAMIC"]).arg(format!("-I{}", include.display()));
    if v2 {
        cmd.arg("-DLSPDEMO_V2");
    }
    // build next to it, then move: the server never sees half a file
    let tmp = dir.join("build.tmp");
    let status = cmd.arg(dir.join("plugin.c")).arg("-o").arg(&tmp).status().unwrap();
    assert!(status.success(), "the C compiler failed");
    std::fs::rename(&tmp, library(dir)).unwrap();
}

struct Client {
    input: std::process::ChildStdin,
    output: BufReader<std::process::ChildStdout>,
}

impl Client {
    fn send(&mut self, json: &str) {
        write!(self.input, "Content-Length: {}\r\n\r\n{json}", json.len()).unwrap();
        self.input.flush().unwrap();
    }

    fn receive(&mut self) -> Json {
        let mut length = 0;
        loop {
            let mut line = String::new();
            assert!(self.output.read_line(&mut line).unwrap() > 0, "the server ended");
            let line = line.trim();
            if line.is_empty() {
                break;
            }
            if let Some(n) = line.strip_prefix("Content-Length:") {
                length = n.trim().parse().unwrap();
            }
        }
        let mut body = vec![0; length];
        self.output.read_exact(&mut body).unwrap();
        Json::parse(std::str::from_utf8(&body).unwrap()).unwrap()
    }

    /// The labels of a completion at (line, character) of the document.
    fn complete(&mut self, id: i64, line: usize, character: usize) -> Vec<String> {
        self.send(&format!(r#"{{"jsonrpc":"2.0","id":{id},"method":"textDocument/completion","params":{{"textDocument":{{"uri":"file:///app/main.rfml"}},"position":{{"line":{line},"character":{character}}}}}}}"#));
        let answer = self.receive();
        answer.get("result").get("items").items().iter().filter_map(|i| i.get("label").as_str()).map(str::to_string).collect()
    }
}

#[test]
fn plugin_widgets_complete_and_reload() {
    let Some(cc) = compiler() else {
        println!("skipped: no C compiler (set CC)");
        return;
    };
    let dir = std::env::temp_dir().join(format!("rf-lsp-plugins-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("plugin.c"), PLUGIN).unwrap();
    std::fs::write(dir.join("lspdemo.rfplugin"), "name lspdemo\nversion 0.1.0\nlibrary lspdemo\nwidgets lsp-dial\n").unwrap();
    build(&cc, &dir, false);

    let mut child = Command::new(env!("CARGO_BIN_EXE_rfml-language-server"))
        .arg("--plugins")
        .arg(&dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut client = Client { input: child.stdin.take().unwrap(), output: BufReader::new(child.stdout.take().unwrap()) };
    client.send(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#);
    let init = client.receive();
    assert_eq!(init.get("result").get("serverInfo").get("name").as_str(), Some("rfml-language-server"));
    client.send(r#"{"jsonrpc":"2.0","method":"initialized","params":{}}"#);
    let text = "<\\n<lsp-dial \\n";
    client.send(&format!(r#"{{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{{"textDocument":{{"uri":"file:///app/main.rfml","languageId":"rfml","version":1,"text":"{text}"}}}}}}"#));

    // the plugin's widget completes as a tag, with its attribute
    let tags = client.complete(2, 0, 1);
    assert!(tags.iter().any(|t| t == "lsp-dial"), "{tags:?}");
    let attrs = client.complete(3, 1, 10);
    assert!(attrs.iter().any(|a| a == "level") && !attrs.iter().any(|a| a == "needle"), "{attrs:?}");

    // a new build with one more property: the server loads it before the next request
    std::thread::sleep(std::time::Duration::from_millis(20));
    build(&cc, &dir, true);
    let attrs = client.complete(4, 1, 10);
    assert!(attrs.iter().any(|a| a == "level") && attrs.iter().any(|a| a == "needle"), "after the rebuild: {attrs:?}");

    client.send(r#"{"jsonrpc":"2.0","id":5,"method":"shutdown"}"#);
    client.receive();
    client.send(r#"{"jsonrpc":"2.0","method":"exit"}"#);
    assert!(child.wait().unwrap().success());
    let _ = std::fs::remove_dir_all(&dir);
}
