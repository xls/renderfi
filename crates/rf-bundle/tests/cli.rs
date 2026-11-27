//! Runs the built `rf-bundle` binary: pack, list, unpack.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_rf-bundle"))
        .args(args)
        .output()
        .expect("run rf-bundle")
}

fn temp_dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("rf-bundle-cli-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn s(p: &Path) -> &str {
    p.to_str().unwrap()
}

#[test]
fn pack_list_unpack() {
    let d = temp_dir("round");
    let src = d.join("ui");
    std::fs::create_dir_all(src.join("fonts")).unwrap();
    std::fs::write(src.join("app.css"), "a { color: red; }").unwrap();
    std::fs::write(src.join("fonts/big.bin"), "glyph data ".repeat(2000)).unwrap();
    std::fs::write(src.join(".hidden"), "skip me").unwrap();

    let rfb = d.join("ui.rfb");
    let out = run(&["pack", s(&src), "-o", s(&rfb)]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );

    let out = run(&["list", s(&rfb)]);
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 2, "{text}");
    assert_eq!(lines[0], "app.css\t17\t17\tstored");
    assert!(
        lines[1].starts_with("fonts/big.bin\t22000\t") && lines[1].ends_with("\tdeflate"),
        "{}",
        lines[1]
    );

    let back = d.join("back");
    let out = run(&["unpack", s(&rfb), "-o", s(&back)]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        rf_bundle::collect(&back).unwrap(),
        rf_bundle::collect(&src).unwrap()
    );
    assert!(!back.join(".hidden").exists());

    let c = d.join("ui.c");
    let out = run(&[
        "pack",
        s(&src),
        "-o",
        s(&c),
        "--no-compress",
        "--symbol",
        "ui_assets",
    ]);
    assert!(out.status.success());
    let text = std::fs::read_to_string(&c).unwrap();
    let n = rf_bundle::write_rfb(&rf_bundle::collect(&src).unwrap(), false).len();
    assert!(text.contains(&format!("const unsigned long ui_assets_size = {n};")));

    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn errors() {
    let d = temp_dir("errors");
    // An archive with a `..` path.
    let mut evil = b"RFB1\x01\0\0\0".to_vec();
    evil.extend_from_slice(&4u16.to_le_bytes());
    evil.extend_from_slice(b"../x\0\x01\0\0\0\x01\0\0\0x");
    let evil_path = d.join("evil.rfb");
    std::fs::write(&evil_path, &evil).unwrap();
    let out = run(&["unpack", s(&evil_path), "-o", s(&d.join("out"))]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("bad path"));
    assert!(!d.join("x").exists() && !d.join("out").exists());

    for args in [
        &["list", s(&d.join("missing.rfb"))][..],
        &["pack", s(&d), "-o", s(&d.join("x.zip"))],
        &["pack", s(&d), "-o", s(&d.join("x.c")), "--symbol", "1bad"],
        &["pack", s(&d)],
        &["frob"],
        &["list", "--bogus"],
    ] {
        let out = run(args);
        assert_eq!(out.status.code(), Some(1), "{args:?}");
        assert!(!out.stderr.is_empty() && out.stdout.is_empty(), "{args:?}");
    }

    let out = run(&["--help"]);
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).contains("Usage:"));
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn keygen_sign_verify() {
    let d = temp_dir("sign");
    let src = d.join("ui");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::write(src.join("main.rfml"), "<box/>").unwrap();
    let rfb = d.join("ui.rfb");
    assert!(run(&["pack", s(&src), "-o", s(&rfb)]).status.success());

    let name = d.join("app");
    let out = run(&["keygen", "-o", s(&name)]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let (key, public) = (d.join("app.key"), d.join("app.pub"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&key).unwrap().permissions().mode();
        assert_eq!(mode & 0o077, 0, "the secret key is for the user only");
    }
    // a second keygen does not replace the key
    assert!(!run(&["keygen", "-o", s(&name)]).status.success());

    // not signed yet
    assert!(!run(&["verify", s(&rfb), "--pub", s(&public)]).status.success());
    assert!(run(&["sign", s(&rfb), "--key", s(&key)]).status.success());
    assert!(run(&["verify", s(&rfb), "--pub", s(&public)]).status.success());
    // the key as hex works too, and list still reads the signed file
    let hex = std::fs::read_to_string(&public).unwrap();
    assert!(run(&["verify", s(&rfb), "--pub", hex.trim()]).status.success());
    assert!(run(&["list", s(&rfb)]).status.success());

    // one changed byte
    let mut bytes = std::fs::read(&rfb).unwrap();
    bytes[10] ^= 1;
    std::fs::write(&rfb, &bytes).unwrap();
    let out = run(&["verify", s(&rfb), "--pub", s(&public)]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("signature"));
    let _ = std::fs::remove_dir_all(&d);
}
