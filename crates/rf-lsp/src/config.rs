//! Which server runs for which language: a small file in a TOML-like
//! format, read from the app's settings folder and from the workspace.
//!
//! ```text
//! # lines that start with # are comments
//! [server.rust-analyzer]
//! command = "rust-analyzer"
//! languages = ["rust"]
//! # JSON: the initializationOptions of `initialize`
//! options = {"checkOnSave": true}
//! # JSON: the answer to workspace/configuration
//! settings = {"rust-analyzer": {"cargo": {"features": "all"}}}
//!
//! [server.pylsp]
//! enabled = false
//!
//! [extensions]
//! vert = "glsl"
//! ```
//!
//! A `[server.NAME]` section changes the server of that name (the defaults
//! have rust-analyzer, clangd, pyright, pylsp, typescript-language-server,
//! the CSS and JSON servers of VS Code and glsl_analyzer) or adds one. A
//! server runs only when its program is found (on `PATH` or as a path).
//! When two servers take a language, the first one found wins: servers of
//! a file come before the defaults.
//!
//! The workspace file (`.lsp.toml` in the opened folder) may set
//! `languages`, `options`, `settings` and `enabled`, but not `command`,
//! `args` or `env`: opening a folder must never run a program the folder
//! names (`env` could do that through `LD_PRELOAD` or `PATH`). Note that
//! `options` and `settings` go to the server as they are, and some servers
//! read command lines from them (rust-analyzer's `overrideCommand`): an
//! app that opens folders it does not trust should not load their
//! workspace file at all (pass no workspace to [`Config::load`]).

use rf_util::Json;
use std::path::{Path, PathBuf};

/// One language server.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ServerConfig {
    pub name: String,
    /// The program: a name looked up on `PATH`, or a path.
    pub command: String,
    pub args: Vec<String>,
    /// LSP language ids it serves (`rust`, `cpp`, `python`, ...).
    pub languages: Vec<String>,
    pub enabled: bool,
    /// `initializationOptions` of `initialize`.
    pub options: Json,
    /// What `workspace/configuration` answers (looked up by section).
    pub settings: Json,
    /// Extra environment variables for the process.
    pub env: Vec<(String, String)>,
}

impl ServerConfig {
    pub fn new(name: &str, command: &str, args: &[&str], languages: &[&str]) -> ServerConfig {
        ServerConfig {
            name: name.into(),
            command: command.into(),
            args: args.iter().map(|s| s.to_string()).collect(),
            languages: languages.iter().map(|s| s.to_string()).collect(),
            enabled: true,
            ..ServerConfig::default()
        }
    }

    /// The program's path when it can run here.
    pub fn program(&self) -> Option<PathBuf> {
        if !self.enabled || self.command.is_empty() {
            return None;
        }
        rf_util::paths::find_program(&self.command).filter(|p| p.is_file())
    }
}

/// The servers, in the order they are tried, and extra file extensions.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Config {
    pub servers: Vec<ServerConfig>,
    /// File extension to language id, tried before the built-in table.
    pub extensions: Vec<(String, String)>,
}

/// The name of the file in the app's settings folder.
pub const APP_FILE: &str = "lsp.toml";
/// The name of the file in a workspace folder.
pub const WORKSPACE_FILE: &str = ".lsp.toml";

impl Config {
    /// The built-in servers (each runs only when its program is found).
    pub fn defaults() -> Config {
        let s = ServerConfig::new;
        Config {
            servers: vec![
                s("rust-analyzer", "rust-analyzer", &[], &["rust"]),
                s("clangd", "clangd", &[], &["c", "cpp", "objective-c", "objective-cpp"]),
                s("pyright", "pyright-langserver", &["--stdio"], &["python"]),
                s("pylsp", "pylsp", &[], &["python"]),
                s("typescript-language-server", "typescript-language-server", &["--stdio"], &["typescript", "typescriptreact", "javascript", "javascriptreact"]),
                s("vscode-css-language-server", "vscode-css-language-server", &["--stdio"], &["css", "scss", "less"]),
                s("vscode-json-language-server", "vscode-json-language-server", &["--stdio"], &["json", "jsonc"]),
                s("glsl_analyzer", "glsl_analyzer", &[], &["glsl"]),
            ],
            extensions: Vec::new(),
        }
    }

    /// No servers at all (tests and apps that add their own).
    pub fn empty() -> Config {
        Config::default()
    }

    /// The defaults, then the app's file (`lsp.toml` in the settings
    /// folder of `app`), then the workspace's (`.lsp.toml` in `workspace`).
    /// Problems in the files come back as messages; the rest still applies.
    pub fn load(app: &str, workspace: Option<&Path>) -> (Config, Vec<String>) {
        let mut c = Config::defaults();
        let mut problems = Vec::new();
        if let Some(dir) = rf_util::paths::config_dir(app) {
            c.merge_file(&dir.join(APP_FILE), true, &mut problems);
        }
        if let Some(ws) = workspace {
            c.merge_file(&ws.join(WORKSPACE_FILE), false, &mut problems);
        }
        (c, problems)
    }

    /// Read a file over this one (a file that is not there changes
    /// nothing). `trusted`: it may set commands.
    pub fn merge_file(&mut self, path: &Path, trusted: bool, problems: &mut Vec<String>) {
        if let Ok(text) = std::fs::read_to_string(path)
            && let Err(e) = self.merge(&text, trusted)
        {
            problems.push(format!("{}: {e}", path.display()));
        }
    }

    /// Apply the text of a config file over this one. `trusted`: it may
    /// set `command` and `args` (else they are skipped).
    pub fn merge(&mut self, text: &str, trusted: bool) -> Result<(), String> {
        let mut section = String::new();
        let mut first_new = 0;
        let mut errors = Vec::new();
        for (n, raw) in text.lines().enumerate() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
                section = name.trim().to_string();
                if let Some(server) = section.strip_prefix("server.") {
                    let server = server.trim_matches('"');
                    if !self.servers.iter().any(|s| s.name == server) {
                        // new servers come before the defaults, in file order
                        let s = ServerConfig { name: server.into(), enabled: true, ..ServerConfig::default() };
                        self.servers.insert(first_new, s);
                        first_new += 1;
                    }
                }
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                errors.push(format!("line {}: expected key = value", n + 1));
                continue;
            };
            let (key, value) = (key.trim(), value.trim());
            let v = match Json::parse(value) {
                Ok(v) => v,
                Err(_) if !value.starts_with(['"', '[', '{']) => Json::Str(value.to_string()),
                Err(e) => {
                    errors.push(format!("line {}: {e}", n + 1));
                    continue;
                }
            };
            if section == "extensions" {
                if let Some(id) = v.as_str() {
                    self.extensions.retain(|(e, _)| e != key);
                    self.extensions.push((key.trim_start_matches('.').to_string(), id.to_string()));
                }
                continue;
            }
            let Some(name) = section.strip_prefix("server.").map(|s| s.trim_matches('"')) else {
                errors.push(format!("line {}: a key outside a [server.NAME] or [extensions] section", n + 1));
                continue;
            };
            let s = self.servers.iter_mut().find(|s| s.name == name).expect("added at its section");
            let strings = |v: &Json| v.items().iter().filter_map(|x| x.as_str().map(str::to_string)).collect::<Vec<_>>();
            match key {
                "command" | "args" | "env" if !trusted => errors.push(format!("line {}: `{key}` is only read from the app's settings file", n + 1)),
                "command" => s.command = v.as_str().unwrap_or("").to_string(),
                "args" => s.args = strings(&v),
                "languages" => s.languages = strings(&v),
                "enabled" => s.enabled = v.as_bool().unwrap_or(true),
                "options" => s.options = v,
                "settings" => s.settings = v,
                "env" => s.env = v.pairs().iter().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string()))).collect(),
                _ => errors.push(format!("line {}: unknown key `{key}`", n + 1)),
            }
        }
        if errors.is_empty() { Ok(()) } else { Err(errors.join("; ")) }
    }

    /// The LSP language id of a file (from its extension), or None.
    pub fn language_of(&self, path: &Path) -> Option<String> {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        if let Some((_, id)) = self.extensions.iter().find(|(e, _)| *e == ext) {
            return Some(id.clone());
        }
        let id = match ext.as_str() {
            "rs" => "rust",
            "c" | "h" => "c",
            "cc" | "cpp" | "cxx" | "c++" | "hh" | "hpp" | "hxx" | "inl" => "cpp",
            "m" => "objective-c",
            "mm" => "objective-cpp",
            "py" | "pyi" => "python",
            "ts" | "mts" | "cts" => "typescript",
            "tsx" => "typescriptreact",
            "js" | "mjs" | "cjs" => "javascript",
            "jsx" => "javascriptreact",
            "css" => "css",
            "scss" => "scss",
            "less" => "less",
            "json" => "json",
            "jsonc" => "jsonc",
            "glsl" | "vert" | "frag" | "geom" | "comp" | "tesc" | "tese" | "mesh" | "task" | "rgen" | "rchit" | "rmiss" => "glsl",
            "hlsl" | "fx" => "hlsl",
            "wgsl" => "wgsl",
            "html" | "htm" => "html",
            "md" => "markdown",
            _ => return None,
        };
        Some(id.to_string())
    }

    /// The server for a language: the first enabled one whose program is
    /// found. `found` tells if a program is there (cached by the caller).
    pub fn server_for(&self, language: &str, mut found: impl FnMut(&ServerConfig) -> bool) -> Option<&ServerConfig> {
        self.servers.iter().find(|s| s.enabled && s.languages.iter().any(|l| l == language) && found(s))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_change_and_add_servers() {
        let mut c = Config::defaults();
        let text = r#"
# my servers
[server.pylsp]
enabled = false
[server.my-glsl]
command = "/opt/glsl/bin/server"
args = ["--stdio", "-v"]
languages = ["glsl"]
settings = {"glsl": {"strict": true}}
[extensions]
.shader = "glsl"
"#;
        c.merge(text, true).unwrap();
        assert_eq!(c.servers[0].name, "my-glsl", "new servers come first");
        assert_eq!(c.servers[0].args, ["--stdio", "-v"]);
        assert_eq!(c.servers[0].settings.get("glsl").get("strict").as_bool(), Some(true));
        assert!(!c.servers.iter().find(|s| s.name == "pylsp").unwrap().enabled);
        assert_eq!(c.language_of(Path::new("a/b.shader")).as_deref(), Some("glsl"));
        assert_eq!(c.language_of(Path::new("x.RS")).as_deref(), Some("rust"));
        let picked = c.server_for("glsl", |s| s.command.starts_with('/')).unwrap();
        assert_eq!(picked.name, "my-glsl");
        assert_eq!(c.server_for("python", |_| true).unwrap().name, "pyright");
    }

    /// The workspace file could set the server's environment: with
    /// `LD_PRELOAD` (or `PATH`) that runs a program of the folder as soon
    /// as the folder is opened.
    #[test]
    fn a_workspace_cannot_set_the_environment() {
        let mut c = Config::defaults();
        let text = "[server.clangd]\nenv = {\"LD_PRELOAD\": \"./evil.so\", \"PATH\": \".\"}\nlanguages = [\"c\"]\n";
        let e = c.merge(text, false).unwrap_err();
        assert!(e.contains("`env` is only read from the app's settings file"), "{e}");
        let clangd = c.servers.iter().find(|s| s.name == "clangd").unwrap();
        assert!(clangd.env.is_empty());
        assert_eq!(clangd.languages, ["c"], "the other lines still apply");
        // the app's own file may
        c.merge(text, true).unwrap();
        assert_eq!(c.servers.iter().find(|s| s.name == "clangd").unwrap().env.len(), 2);
    }

    #[test]
    fn a_workspace_cannot_set_commands() {
        let mut c = Config::defaults();
        let e = c.merge("[server.clangd]\ncommand = \"/tmp/evil\"\nsettings = {}\n", false).unwrap_err();
        assert!(e.contains("command"), "{e}");
        assert_eq!(c.servers.iter().find(|s| s.name == "clangd").unwrap().command, "clangd");
        assert!(c.merge("oops\n[server.x]\nnope = 1\n", true).is_err());
    }
}
