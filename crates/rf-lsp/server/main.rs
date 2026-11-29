//! `rfml-language-server`: code completion, hover docs and color values
//! for RFML markup and CSS in any editor that speaks the Language Server
//! Protocol (VS Code, Neovim, Helix, Zed...). It talks on stdin and stdout.
//!
//! The answers come from a `Ui` with the widgets of rf-widgets: the same
//! registry an app has. An app with widgets of its own serves its own
//! registry with `rf_lsp::serve::run`.

use renderfi::Ui;

const USAGE: &str = "rfml-language-server [--assets DIR] [--components FILE]... [--css FILE]...

A language server for RFML markup and CSS, on stdin and stdout.

  --assets DIR        the asset folder: image, font, markup and CSS paths
                      complete from it (default: the workspace folder)
  --components FILE   a markup file with <component> definitions: they
                      complete as tags
  --css FILE          a stylesheet: its variables, classes and parts complete
  --stdio             accepted and ignored (stdin and stdout are the only way)";

fn fail(message: &str) -> ! {
    eprintln!("rfml-language-server: {message}");
    std::process::exit(2)
}

fn main() {
    let mut ui = Ui::new();
    if let Err(e) = rf_widgets::install(&mut ui, &rf_widgets::WidgetsInfo::default()) {
        fail(&format!("the widgets: {e}"));
    }
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = || args.next().unwrap_or_else(|| fail(&format!("{arg} needs a value")));
        match arg.as_str() {
            "--assets" => ui.set_assets(renderfi::DirAssets::new(value())),
            "--components" => {
                let path = value();
                let text = std::fs::read_to_string(&path).unwrap_or_else(|e| fail(&format!("{path}: {e}")));
                if let Err(errors) = ui.load_components(&text) {
                    fail(&format!("{path}: {}", errors.iter().map(|d| format!("{}: {}", d.pos, d.message)).collect::<Vec<_>>().join("; ")));
                }
            }
            "--css" => {
                let path = value();
                let text = std::fs::read_to_string(&path).unwrap_or_else(|e| fail(&format!("{path}: {e}")));
                if let Err(errors) = ui.set_stylesheet(&path, &text) {
                    fail(&format!("{path}: {}", errors.iter().map(|d| format!("{}: {}", d.pos, d.message)).collect::<Vec<_>>().join("; ")));
                }
            }
            "--stdio" => {}
            "--help" | "-h" => {
                println!("{USAGE}");
                return;
            }
            other => fail(&format!("unknown option {other}\n\n{USAGE}")),
        }
    }
    let (stdin, stdout) = (std::io::stdin(), std::io::stdout());
    let clean = rf_lsp::serve::run(&mut ui, &mut stdin.lock(), &mut stdout.lock());
    std::process::exit(if matches!(clean, Ok(true)) { 0 } else { 1 });
}
