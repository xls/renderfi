//! Bug hunt: the client side of the inspection protocol (the tools).
//!
//! The bug: `rf_inspect::list` (endpoint.rs) read every `.json` file of the
//! inspection folder. When the endpoint in a file did not answer, it
//! removed the file and also the path the file gave as its Unix socket.
//! That path was text from the file. It was not checked to be a socket or
//! to be inside the folder, and the folder was not checked at all. Without
//! `XDG_RUNTIME_DIR` the folder is `/tmp/renderfi-inspect-<user>`, a name
//! any local user can make first. A file put there made the tool of
//! another user delete a file of that user's choice.
//!
//! Now `list` reads only a folder that is a real folder of this user and
//! closed to others, and it removes only what an app of this user made
//! there: endpoint files, and sockets directly in the folder.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

/// A new empty folder for one test, with `inspect` inside it (the
/// inspection folder, with the permissions `mode`).
fn folders(name: &str, mode: u32) -> (PathBuf, PathBuf) {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let base = std::env::temp_dir().join(format!("rf-inspect-bughunt-{}-{name}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    let _ = std::fs::remove_dir_all(&base);
    let dir = base.join("inspect");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(mode)).unwrap();
    (base, dir)
}

/// An endpoint file whose app does not answer, with `address` as its socket.
fn plant(dir: &Path, file: &str, address: &Path) -> PathBuf {
    let path = dir.join(file);
    std::fs::write(&path, format!(r#"{{"pid":1,"app":"x","mode":"","transport":"unix","address":"{}","token":"t"}}"#, address.display())).unwrap();
    path
}

#[test]
fn listing_endpoints_deletes_only_inside_the_inspection_folder() {
    let (base, dir) = folders("outside", 0o700);
    // a file of the user, outside the inspection folder
    let victim = base.join("important.txt");
    std::fs::write(&victim, "keep me").unwrap();
    let planted = plant(&dir, "1.json", &victim);
    // the same file, named by a path that starts in the folder
    let planted2 = plant(&dir, "2.json", &dir.join("..").join("important.txt"));

    let found = rf_inspect::list(&dir);
    assert!(found.is_empty());
    let still_there = victim.exists();
    let stale_gone = !planted.exists() && !planted2.exists();
    let _ = std::fs::remove_dir_all(&base);
    assert!(still_there, "rf_inspect::list deleted {} (a path named by a file in the folder)", victim.display());
    assert!(stale_gone, "the endpoint files of apps that are gone are removed");
}

/// Inside the folder, only a socket is removed: not a plain file, not a
/// folder, and not what a link points to.
#[test]
fn listing_endpoints_deletes_only_sockets() {
    let (base, dir) = folders("kinds", 0o700);
    let victim = base.join("important.txt");
    std::fs::write(&victim, "keep me").unwrap();
    let plain = dir.join("notes.txt");
    std::fs::write(&plain, "a plain file in the folder").unwrap();
    let link = dir.join("link.sock");
    std::os::unix::fs::symlink(&victim, &link).unwrap();
    let sub = dir.join("sub");
    std::fs::create_dir(&sub).unwrap();
    // a socket of an app that is gone: bound, then closed
    let socket = dir.join("77.sock");
    drop(std::os::unix::net::UnixListener::bind(&socket).unwrap());
    assert!(socket.exists());
    plant(&dir, "1.json", &plain);
    plant(&dir, "2.json", &link);
    plant(&dir, "3.json", &sub);
    let stale = plant(&dir, "77.json", &socket);

    assert!(rf_inspect::list(&dir).is_empty());
    let state = (victim.exists(), plain.exists(), link.symlink_metadata().is_ok(), sub.exists(), socket.exists(), stale.exists());
    let _ = std::fs::remove_dir_all(&base);
    assert_eq!(state, (true, true, true, true, false, false), "(victim, plain file, link, folder, stale socket, its endpoint file)");
}

/// A folder that other users can open, or that is a link, is not read at
/// all: its files could be somebody else's.
#[test]
fn a_folder_that_is_not_private_is_not_read() {
    let (base, dir) = folders("open", 0o755);
    let victim = base.join("important.txt");
    std::fs::write(&victim, "keep me").unwrap();
    let socket = dir.join("77.sock");
    drop(std::os::unix::net::UnixListener::bind(&socket).unwrap());
    let planted = plant(&dir, "1.json", &victim);
    let planted2 = plant(&dir, "77.json", &socket);
    assert!(rf_inspect::list(&dir).is_empty());
    assert!(victim.exists() && planted.exists() && planted2.exists() && socket.exists(), "nothing in an open folder is touched");

    // a link to a private folder is not the folder
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    let link = base.join("link");
    std::os::unix::fs::symlink(&dir, &link).unwrap();
    assert!(rf_inspect::list(&link).is_empty());
    assert!(planted.exists() && planted2.exists() && socket.exists(), "nothing behind a link is touched");

    // an endpoint file that is a link is not followed
    let outside = plant(&base, "outside.json", &socket);
    std::fs::remove_file(&planted).unwrap();
    std::os::unix::fs::symlink(&outside, &planted).unwrap();
    std::fs::remove_file(&planted2).unwrap();
    assert!(rf_inspect::list(&dir).is_empty());
    let state = (outside.exists(), planted.symlink_metadata().is_ok(), socket.exists());
    let _ = std::fs::remove_dir_all(&base);
    assert_eq!(state, (true, true, true), "(the file the link points to, the link, the socket)");
}
