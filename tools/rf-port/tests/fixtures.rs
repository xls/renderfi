//! rf-port on its fixtures (small files of our own, not taken from an app):
//! a captured React app and its JSX, two captures of a settings page
//! before and after a redesign, and a port map over a git repository.
//! docs/guide/howto-port-by-diff.md shows these outputs; the tests keep
//! the page true.

use rf_port::{check, convert, diff, html, jsx, map};
use std::path::{Path, PathBuf};
use std::process::Command;

fn fixture(path: &str) -> String {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(path);
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

fn guide_page() -> String {
    std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/guide/howto-port-by-diff.md")).expect("the guide page")
}

/// The lines of a file without its region markers.
fn without_regions(text: &str) -> String {
    text.lines().filter(|l| !l.contains("region:") && !l.contains("endregion")).map(|l| format!("{l}\n")).collect()
}

#[test]
fn a_capture_and_its_jsx_become_rfml_that_loads() {
    let nodes = html::parse(&fixture("tasks/capture.html"));
    let opts = convert::Options { sources: vec![jsx::Source::read("App.jsx", &fixture("tasks/App.jsx"))], ..convert::Options::default() };
    let out = convert::convert(&nodes, &opts);
    assert_eq!(out.rfml, without_regions(&fixture("tasks/expected.rfml")), "the output changed: check it, then write it to tests/fixtures/tasks/expected.rfml");
    // nothing to check by hand: every value, list, condition and handler was mapped
    let open: Vec<_> = out.notes.iter().filter(|n| !["matched", "handler", "list", "condition", "props"].contains(&n.kind)).collect();
    assert!(open.is_empty(), "{open:#?}");
    let messages = check::check(&out.rfml, &[], (800.0, 600.0));
    assert!(messages.is_empty(), "renderfi: {messages:#?}");
}

#[test]
fn two_captures_give_the_list_of_edits() {
    let old = html::parse(&fixture("settings/old.html"));
    let new = html::parse(&fixture("settings/new.html"));
    let text = diff::print(&diff::diff(&old, &new, &diff::DiffOptions::default()), 12);
    assert_eq!(text, fixture("settings/changes.txt"), "the output changed: check it, then write it to tests/fixtures/settings/changes.txt");
    // (the page shows it in a step of a numbered list: three spaces in)
    let shown: String = text.lines().map(|l| format!("   {l}\n")).collect();
    assert!(guide_page().contains(&shown), "docs/guide/howto-port-by-diff.md shows another output of `rf-port diff`: copy tests/fixtures/settings/changes.txt into it");
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git").arg("-C").arg(dir).args(args).output().expect("git");
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

#[test]
fn the_port_map_lists_what_a_new_web_version_changed() {
    if Command::new("git").arg("--version").output().is_err() {
        eprintln!("no git: skipped");
        return;
    }
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("rf-port-map");
    let _ = std::fs::remove_dir_all(&root);
    let web = root.join("web");
    let port = root.join("port");
    std::fs::create_dir_all(web.join("src/components")).unwrap();
    std::fs::create_dir_all(&port).unwrap();
    git(&web, &["init", "-q"]);
    git(&web, &["config", "user.email", "port@example.org"]);
    git(&web, &["config", "user.name", "port"]);
    std::fs::write(web.join("src/App.jsx"), "export default function App() { return <main className=\"app\" />; }\n").unwrap();
    std::fs::write(web.join("src/components/TaskItem.jsx"), "export function TaskItem() { return <li className=\"task\" />; }\n").unwrap();
    std::fs::write(web.join("src/app.css"), ".app { color: red }\n").unwrap();
    git(&web, &["add", "."]);
    git(&web, &["commit", "-q", "-m", "first"]);
    let first = git(&web, &["rev-parse", "HEAD"]);
    // the new version: a component changed, the CSS changed, a new file
    std::fs::write(web.join("src/components/TaskItem.jsx"), "export function TaskItem() { return <li className=\"task task--new\" />; }\n").unwrap();
    std::fs::write(web.join("src/app.css"), ".app { color: blue }\n").unwrap();
    std::fs::write(web.join("src/components/Footer.jsx"), "export function Footer() { return <footer />; }\n").unwrap();
    git(&web, &["add", "."]);
    git(&web, &["commit", "-q", "-m", "second"]);

    let map_text = fixture("port-map.txt").replace("commit 3f2a9c1", &format!("commit {first}"));
    let map_path = port.join("port-map.txt");
    std::fs::write(&map_path, &map_text).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_rf-port")).arg("changes").arg(&map_path).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("1 commit(s)"), "{text}");
    assert!(text.contains("changed  src/components/TaskItem.jsx\n             ui/parts/task-item.rfml\n"), "{text}");
    assert!(text.contains("changed  src/app.css\n             ui/web/app.css\n"), "{text}");
    assert!(text.contains("A src/components/Footer.jsx"), "{text}");
    assert!(text.contains("@tasks: rf-port diff captures/tasks.html out/tasks.html"), "{text}");
    assert!(!text.contains("App.jsx"), "App.jsx did not change: {text}");

    // the port follows the new version: the map's commit moves
    let out = Command::new(env!("CARGO_BIN_EXE_rf-port")).args(["changes"]).arg(&map_path).args(["--write"]).output().unwrap();
    assert!(out.status.success());
    let written = map::PortMap::parse(&std::fs::read_to_string(&map_path).unwrap()).unwrap();
    assert_eq!(written.commit, git(&web, &["rev-parse", "HEAD"]));
    let out = Command::new(env!("CARGO_BIN_EXE_rf-port")).arg("changes").arg(&map_path).output().unwrap();
    assert!(String::from_utf8_lossy(&out.stdout).contains("nothing to port"));
}

#[test]
fn the_guide_shows_the_port_map_of_the_fixture() {
    let map = fixture("port-map.txt");
    assert!(guide_page().contains(&map), "docs/guide/howto-port-by-diff.md shows another port map: copy tests/fixtures/port-map.txt into it");
    map::PortMap::parse(&map).unwrap();
}
