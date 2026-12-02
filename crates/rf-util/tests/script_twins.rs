//! Every shell script in `scripts/` that applies on Windows has two twins
//! with the same name: a PowerShell one (`.ps1`) and one for cmd.exe
//! (`.cmd`). This test reads the files (it runs none of them) and checks:
//!
//! - each `.sh` has both twins, or is in the list of scripts that are not
//!   for Windows;
//! - each `.ps1` and `.cmd` belongs to a `.sh`, or is in the list of files
//!   that only Windows has;
//! - the twins name the options (`--no-test`), the words (`size`) and the
//!   `RF_...` variables the `.sh` reads. A `.cmd` that only runs its `.ps1`
//!   with the same arguments (`%*`) needs none of them;
//! - the `.ps1` files stop at errors, the files are ASCII (Windows
//!   PowerShell 5 reads other bytes in the system's code page), and the
//!   `.cmd` files have CRLF line ends;
//! - `scripts/README.md` lists all of them.
//!
//! A new script: add its twins, or put it in `NOT_FOR_WINDOWS`.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

/// Shell scripts with no twins: they are for macOS (iOS apps are built on a
/// Mac only), or they check the code
/// of another system from Linux or macOS.
const NOT_FOR_WINDOWS: &[&str] = &["build_ios", "remote_ios", "build_swift_example", "compile_metal_shaders", "sign_bundle", "check_windows", "check-apple", "check_hlsl_on_vulkan"];

/// PowerShell files with no `.sh` and no `.cmd`: code the other scripts share.
const WINDOWS_SHARED: &[&str] = &["win_common"];

/// Scripts only Windows has (a `.ps1` and a `.cmd`, no `.sh`).
const WINDOWS_ONLY: &[&str] = &["compile_shaders_hlsl"];

/// Words a script takes as its first argument. They are not found by
/// themselves (options and variables are), so they are named here.
const WORDS: &[(&str, &[&str])] = &[("check_features", &["size", "size-only"]), ("check_web", &["check", "clippy"])];

fn scripts_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts")
}

/// The names (without the ending) of the files in `scripts/` with this ending.
fn stems(ending: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for entry in fs::read_dir(scripts_dir()).expect("scripts/ is there") {
        let path = entry.expect("a folder entry").path();
        if path.extension().and_then(|e| e.to_str()) == Some(ending) {
            out.insert(path.file_stem().and_then(|s| s.to_str()).expect("a UTF-8 file name").to_string());
        }
    }
    out
}

fn read(stem: &str, ending: &str) -> String {
    let path = scripts_dir().join(format!("{stem}.{ending}"));
    fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// The lines of a shell script that are code (not comments).
fn code_lines(sh: &str) -> impl Iterator<Item = &str> {
    sh.lines().filter(|l| !l.trim_start().starts_with('#'))
}

/// What a twin must name: the options the `.sh` reads in a `case`
/// (`--no-test)`), the `RF_...` variables in its code, and its `WORDS`.
fn names_of(stem: &str, sh: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for line in code_lines(sh) {
        let bytes = line.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            let option = line[i..].starts_with("--") && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric());
            let variable = line[i..].starts_with("RF_") && (i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_'));
            if !option && !variable {
                i += 1;
                continue;
            }
            let is_part = |b: u8| if option { b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' } else { b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_' };
            let mut end = i;
            while end < bytes.len() && is_part(bytes[end]) {
                end += 1;
            }
            // an option counts when it is a label of a `case`: `--name)`,
            // or `--name | --other)`
            let rest = line[end..].trim_start();
            let label = rest.starts_with(')') || rest.strip_prefix('|').is_some_and(|r| r.trim_start().starts_with("--"));
            let wanted = if option { end > i + 2 && label } else { end > i + 3 };
            if wanted {
                out.insert(line[i..end].to_string());
            }
            i = end.max(i + 1);
        }
    }
    for (name, words) in WORDS {
        if *name == stem {
            for word in *words {
                assert!(sh.contains(word), "{stem}.sh does not have the word `{word}` that this test names for it");
                out.insert((*word).to_string());
            }
        }
    }
    out
}

/// A `.cmd` that runs its `.ps1` with the arguments it got.
fn is_wrapper(stem: &str, cmd: &str) -> bool {
    cmd.contains(&format!("-File \"%~dp0{stem}.ps1\" %*"))
}

#[test]
fn the_parser_finds_options_and_variables() {
    let sh = "#!/bin/sh\n# --not-this RF_NOT_THIS\ncase \"$a\" in\n--no-test) test=0 ;;\n--a | --b-c) ;;\nesac\ncargo build --release \"$RF_WEB_NAME\"\nRF_PLATFORM=headless ./x\n";
    let found: Vec<String> = names_of("x", sh).into_iter().collect();
    assert_eq!(found, ["--a", "--b-c", "--no-test", "RF_PLATFORM", "RF_WEB_NAME"]);
}

#[test]
fn every_script_for_windows_has_twins() {
    let sh = stems("sh");
    let ps1 = stems("ps1");
    let cmd = stems("cmd");
    for name in NOT_FOR_WINDOWS {
        assert!(sh.contains(*name), "NOT_FOR_WINDOWS names {name}.sh, which is not there");
        assert!(!ps1.contains(*name) && !cmd.contains(*name), "{name} has a twin: take it out of NOT_FOR_WINDOWS");
    }
    for stem in &sh {
        if NOT_FOR_WINDOWS.contains(&stem.as_str()) {
            continue;
        }
        assert!(ps1.contains(stem), "scripts/{stem}.sh has no {stem}.ps1 (add it, or put the script in NOT_FOR_WINDOWS)");
        assert!(cmd.contains(stem), "scripts/{stem}.sh has no {stem}.cmd (add it, or put the script in NOT_FOR_WINDOWS)");
    }
    for stem in &ps1 {
        let known = sh.contains(stem) || WINDOWS_SHARED.contains(&stem.as_str()) || WINDOWS_ONLY.contains(&stem.as_str());
        assert!(known, "scripts/{stem}.ps1 has no {stem}.sh");
        if !WINDOWS_SHARED.contains(&stem.as_str()) {
            assert!(cmd.contains(stem), "scripts/{stem}.ps1 has no {stem}.cmd");
        }
    }
    for stem in &cmd {
        assert!(ps1.contains(stem), "scripts/{stem}.cmd has no {stem}.ps1");
    }
}

#[test]
fn the_twins_name_what_the_shell_script_reads() {
    let ps1 = stems("ps1");
    for stem in stems("sh") {
        if !ps1.contains(&stem) {
            continue;
        }
        let names = names_of(&stem, &read(&stem, "sh"));
        let power = read(&stem, "ps1");
        let cmd = read(&stem, "cmd");
        for name in &names {
            assert!(power.contains(name.as_str()), "scripts/{stem}.ps1 does not name `{name}`, which {stem}.sh reads");
            assert!(is_wrapper(&stem, &cmd) || cmd.contains(name.as_str()), "scripts/{stem}.cmd does not name `{name}`, which {stem}.sh reads, and does not pass its arguments to {stem}.ps1");
        }
    }
}

#[test]
fn the_windows_files_are_well_formed() {
    for stem in stems("ps1") {
        let text = read(&stem, "ps1");
        assert!(text.is_ascii(), "scripts/{stem}.ps1 has bytes that are not ASCII");
        assert!(text.contains("Set-StrictMode -Version Latest"), "scripts/{stem}.ps1 does not set the strict mode");
        assert!(text.contains("$ErrorActionPreference = \"Stop\""), "scripts/{stem}.ps1 does not stop at errors");
        if !WINDOWS_SHARED.contains(&stem.as_str()) {
            assert!(text.contains("-ExecutionPolicy Bypass -File"), "scripts/{stem}.ps1 does not say how to run it where scripts are not allowed");
            assert!(!text.contains("Set-ExecutionPolicy"), "scripts/{stem}.ps1 changes the execution policy");
        }
    }
    for stem in stems("cmd") {
        let text = read(&stem, "cmd");
        assert!(text.is_ascii(), "scripts/{stem}.cmd has bytes that are not ASCII");
        assert!(text.starts_with("@echo off\r\n"), "scripts/{stem}.cmd does not start with `@echo off`");
        assert_eq!(text.matches('\n').count(), text.matches("\r\n").count(), "scripts/{stem}.cmd has line ends that are not CRLF");
        assert!(text.ends_with("\r\n"), "scripts/{stem}.cmd does not end with a line end");
    }
}

#[test]
fn the_readme_lists_every_script() {
    let readme = fs::read_to_string(scripts_dir().join("README.md")).expect("scripts/README.md is there");
    for ending in ["sh", "ps1", "cmd"] {
        for stem in stems(ending) {
            assert!(readme.contains(&format!("`{stem}.{ending}`")), "scripts/README.md does not list `{stem}.{ending}`");
        }
    }
}
