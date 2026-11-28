//! Bug hunt: the client side of the inspection protocol (the tools).

/// BUG: `rf_inspect::list` (endpoint.rs) reads every `.json` file of the
/// inspection folder. When the endpoint in a file does not answer, it
/// removes the file and also the path the file gives as its Unix socket:
/// `std::fs::remove_file(socket)`. That path is text from the file. It is
/// not checked to be a socket or to be inside the folder.
///
/// The server checks the folder (`check_dir`: a real folder of this user,
/// closed to others). The tools do not: `list` and `dir` have no such
/// check. Without `XDG_RUNTIME_DIR` the folder is
/// `/tmp/renderfi-inspect-<user>`, a name any local user can make first.
/// A file put there makes the tool of another user delete a file of that
/// user's choice.
#[cfg(unix)]
#[test]
#[ignore = "bug: listing endpoints deletes the file that an endpoint file names"]
fn listing_endpoints_deletes_only_inside_the_inspection_folder() {
    let base = std::path::PathBuf::from(format!("/tmp/claude-1000/bh/bh-sec-inspect-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let dir = base.join("inspect");
    std::fs::create_dir_all(&dir).unwrap();
    // a file of the user, outside the inspection folder
    let victim = base.join("important.txt");
    std::fs::write(&victim, "keep me").unwrap();
    // what another user put into the folder
    let planted = format!(r#"{{"pid":1,"app":"x","mode":"","transport":"unix","address":"{}","token":"t"}}"#, victim.display());
    std::fs::write(dir.join("1.json"), planted).unwrap();

    let found = rf_inspect::list(&dir);
    assert!(found.is_empty());
    let still_there = victim.exists();
    let _ = std::fs::remove_dir_all(&base);
    assert!(still_there, "rf_inspect::list deleted {} (a path named by a file in the folder)", victim.display());
}
