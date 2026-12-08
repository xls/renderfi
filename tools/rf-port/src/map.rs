//! The port map: which files of the port follow which files of the web
//! app, and the web commit that was ported last. `rf-port changes` reads
//! it, asks git what changed in the web app since that commit, and lists
//! the port files and the captures to look at again.
//!
//! The file (`port-map.txt` in the port's folder):
//!
//! ```text
//! web ../my-web-app
//! commit 3f2a9c1
//! captures captures
//!
//! src/components/TaskItem.jsx   ui/parts/task-item.rfml  @tasks
//! src/App.jsx                   ui/app.rfml src/app.rs   @app
//! src/**/*.css                  ui/web/
//! ```
//!
//! A line is a web path (with `*` for any name and `**` for any folders),
//! then the port files that follow it. A word `@name` names a capture: the
//! last ported one is `<captures>/<name>.html`.

use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PortMap {
    /// The web app's folder, relative to the map file.
    pub web: String,
    /// The web commit that the port follows now.
    pub commit: String,
    /// The folder of the captures of the last ported version.
    pub captures: String,
    pub lines: Vec<MapLine>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MapLine {
    pub pattern: String,
    pub port: Vec<String>,
    pub captures: Vec<String>,
}

impl PortMap {
    pub fn parse(text: &str) -> Result<PortMap, String> {
        let mut m = PortMap { captures: "captures".into(), ..PortMap::default() };
        for (n, line) in text.lines().enumerate() {
            let line = line.split(" #").next().unwrap_or("").trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let mut words = line.split_whitespace();
            let first = words.next().unwrap();
            let rest: Vec<&str> = words.collect();
            match first {
                "web" | "commit" | "captures" => {
                    let [value] = rest[..] else { return Err(format!("line {}: `{first}` takes one value", n + 1)) };
                    match first {
                        "web" => m.web = value.into(),
                        "commit" => m.commit = value.into(),
                        _ => m.captures = value.into(),
                    }
                }
                pattern => {
                    if rest.is_empty() {
                        return Err(format!("line {}: `{pattern}` names no port file", n + 1));
                    }
                    let (caps, port): (Vec<&str>, Vec<&str>) = rest.iter().partition(|w| w.starts_with('@'));
                    m.lines.push(MapLine { pattern: pattern.into(), port: port.iter().map(|s| s.to_string()).collect(), captures: caps.iter().map(|s| s[1..].to_string()).collect() });
                }
            }
        }
        if m.web.is_empty() {
            return Err("the map has no `web <folder>` line".into());
        }
        if m.commit.is_empty() {
            return Err("the map has no `commit <id>` line".into());
        }
        Ok(m)
    }

    /// The lines whose pattern matches a web path.
    pub fn lines_for(&self, path: &str) -> Vec<&MapLine> {
        self.lines.iter().filter(|l| glob(&l.pattern, path)).collect()
    }

    /// The text of the map with another commit.
    pub fn with_commit(text: &str, commit: &str) -> String {
        let mut out = String::new();
        for line in text.lines() {
            if line.trim_start().starts_with("commit ") {
                out.push_str(&format!("commit {commit}"));
            } else {
                out.push_str(line);
            }
            out.push('\n');
        }
        out
    }
}

/// `*` is any name (no `/`), `**` any number of folders.
pub fn glob(pattern: &str, path: &str) -> bool {
    let p: Vec<&str> = pattern.split('/').collect();
    let s: Vec<&str> = path.split('/').collect();
    segs(&p, &s)
}

fn segs(p: &[&str], s: &[&str]) -> bool {
    match p.first() {
        None => s.is_empty(),
        Some(&"**") => (0..=s.len()).any(|k| segs(&p[1..], &s[k..])),
        Some(first) => !s.is_empty() && name(first.as_bytes(), s[0].as_bytes()) && segs(&p[1..], &s[1..]),
    }
}

fn name(p: &[u8], s: &[u8]) -> bool {
    match p.first() {
        None => s.is_empty(),
        Some(b'*') => (0..=s.len()).any(|k| name(&p[1..], &s[k..])),
        Some(c) => s.first() == Some(c) && name(&p[1..], &s[1..]),
    }
}

/// A changed web file: git's status letter (A, M, D, R) and the path (the
/// new one for a rename, with the old one).
#[derive(Clone, Debug, PartialEq)]
pub struct Changed {
    pub status: char,
    pub path: String,
    pub old: Option<String>,
}

fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    let out = std::process::Command::new("git").arg("-C").arg(dir).args(args).output().map_err(|e| format!("git: {e}"))?;
    if !out.status.success() {
        return Err(format!("git {}: {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// What `rf-port changes` prints, and the commit `to` resolved.
pub fn changes(map_path: &Path, to: &str) -> Result<(String, String), String> {
    let text = std::fs::read_to_string(map_path).map_err(|e| format!("{}: {e}", map_path.display()))?;
    let map = PortMap::parse(&text).map_err(|e| format!("{}: {e}", map_path.display()))?;
    let base = map_path.parent().map(Path::to_path_buf).unwrap_or_default();
    let web: PathBuf = base.join(&map.web);
    let to_id = git(&web, &["rev-parse", "--verify", &format!("{to}^{{commit}}")])?.trim().to_string();
    let from_id = git(&web, &["rev-parse", "--verify", &format!("{}^{{commit}}", map.commit)])?.trim().to_string();
    let commits = git(&web, &["rev-list", "--count", &format!("{from_id}..{to_id}")])?.trim().to_string();
    let names = git(&web, &["diff", "--name-status", "-M", &from_id, &to_id])?;
    let mut changed = Vec::new();
    for line in names.lines() {
        let parts: Vec<&str> = line.split('\t').collect();
        let status = parts[0].chars().next().unwrap_or('M');
        match (status, parts.len()) {
            ('R' | 'C', 3) => changed.push(Changed { status, path: parts[2].into(), old: Some(parts[1].into()) }),
            (_, 2) => changed.push(Changed { status, path: parts[1].into(), old: None }),
            _ => {}
        }
    }
    Ok((report(&map, map_path, &changed, &from_id, &to_id, &commits), to_id))
}

/// The list of what to port, from the changed files.
pub fn report(map: &PortMap, map_path: &Path, changed: &[Changed], from: &str, to: &str, commits: &str) -> String {
    let short = |id: &str| id.chars().take(10).collect::<String>();
    let mut s = format!("web app {}: {commits} commit(s) from {} to {}\n", map.web, short(from), short(to));
    if changed.is_empty() {
        s.push_str("no web file changed: nothing to port\n");
        return s;
    }
    let mut unmapped = Vec::new();
    let mut port_files: Vec<String> = Vec::new();
    let mut captures: Vec<String> = Vec::new();
    s.push_str("\nchanged web files and the port files that follow them:\n");
    for c in changed {
        let mut lines = map.lines_for(&c.path);
        if lines.is_empty()
            && let Some(old) = &c.old
        {
            lines = map.lines_for(old);
        }
        if lines.is_empty() {
            unmapped.push(c);
            continue;
        }
        let what = match c.status {
            'A' => "added",
            'D' => "deleted",
            'R' => "renamed",
            _ => "changed",
        };
        match &c.old {
            Some(old) => s.push_str(&format!("  {what:8} {} (was {old})\n", c.path)),
            None => s.push_str(&format!("  {what:8} {}\n", c.path)),
        }
        for l in lines {
            for p in &l.port {
                s.push_str(&format!("             {p}\n"));
                if !port_files.contains(p) {
                    port_files.push(p.clone());
                }
            }
            for cap in &l.captures {
                if !captures.contains(cap) {
                    captures.push(cap.clone());
                }
            }
        }
    }
    if !unmapped.is_empty() {
        s.push_str("\nchanged web files that no line of the map names (port them, then add a line):\n");
        for c in unmapped {
            s.push_str(&format!("  {} {}\n", c.status, c.path));
        }
    }
    if !captures.is_empty() {
        s.push_str("\ncaptures to take again from the new web version, then compare with the last ported one:\n");
        for c in &captures {
            s.push_str(&format!("  @{c}: rf-port diff {}/{c}.html out/{c}.html\n", map.captures));
        }
    }
    s.push_str(&format!(
        "\nwhen the port follows the new version: copy the new captures to {}/ and run\n  rf-port changes {} --to {} --write\n",
        map.captures,
        map_path.display(),
        short(to)
    ));
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAP: &str = "web ../web\ncommit abc123\n\n# the components\nsrc/components/TaskItem.jsx  ui/parts/task-item.rfml @tasks\nsrc/App.jsx ui/app.rfml src/app.rs @app\nsrc/**/*.css ui/web/\n";

    #[test]
    fn reads_a_map() {
        let m = PortMap::parse(MAP).unwrap();
        assert_eq!(m.web, "../web");
        assert_eq!(m.commit, "abc123");
        assert_eq!(m.captures, "captures");
        assert_eq!(m.lines.len(), 3);
        assert_eq!(m.lines[1].port, ["ui/app.rfml", "src/app.rs"]);
        assert_eq!(m.lines[1].captures, ["app"]);
        assert!(PortMap::parse("commit x\n").is_err());
    }

    #[test]
    fn globs() {
        assert!(glob("src/**/*.css", "src/app.css"));
        assert!(glob("src/**/*.css", "src/ui/deep/base.css"));
        assert!(!glob("src/**/*.css", "src/App.jsx"));
        assert!(glob("src/*.jsx", "src/App.jsx"));
        assert!(!glob("src/*.jsx", "src/ui/App.jsx"));
    }

    #[test]
    fn a_report_names_port_files_and_captures() {
        let m = PortMap::parse(MAP).unwrap();
        let changed = vec![
            Changed { status: 'M', path: "src/components/TaskItem.jsx".into(), old: None },
            Changed { status: 'M', path: "src/ui/base.css".into(), old: None },
            Changed { status: 'A', path: "src/components/Footer.jsx".into(), old: None },
        ];
        let r = report(&m, Path::new("port-map.txt"), &changed, "abc123", "def456", "3");
        assert!(r.contains("ui/parts/task-item.rfml"), "{r}");
        assert!(r.contains("ui/web/"), "{r}");
        assert!(r.contains("@tasks: rf-port diff captures/tasks.html out/tasks.html"), "{r}");
        assert!(r.contains("A src/components/Footer.jsx"), "{r}");
    }

    #[test]
    fn the_commit_is_written() {
        let t = PortMap::with_commit(MAP, "def456");
        assert_eq!(PortMap::parse(&t).unwrap().commit, "def456");
    }
}
