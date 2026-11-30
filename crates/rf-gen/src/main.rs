//! rf-gen: spec/renderfi.rfspec -> C header, Rust FFI types, reflection tables, JSON schema,
//! bindings (C++, Python, Swift, AngelScript, QuickJS with TypeScript declarations) and the ABI manifest; and the
//! headers, bindings and tables of plugins.
//!
//!   cargo run -p rf-gen            regenerate all outputs
//!   cargo run -p rf-gen -- --check exit 1 if any output is stale (CI)
//!
//! For plugins (docs/guide/plugins.md):
//!
//!   rf-gen --plugin x.rfspec [--c x.h] [--rust functions.rs]
//!       the plugin's C header (default: next to the spec), and its Rust functions
//!   rf-gen --merge a.rfspec b.rfspec ... --out DIR
//!       static mode: the core and the plugins' specs as one header and one binding set
//!   rf-gen --static-plugins a.rfplugin b.rfplugin ... --out FILE.c
//!       the table that installs the plugins linked into an app
//!
//! The example plugins of this repository (examples/plugins/*/*.rfspec and
//! the plugin template, templates/plugin) are
//! outputs of the plain run, so `--check` covers them.
//!
//! No dependencies outside the workspace. The spec syntax is documented at the top of the spec file.

mod abi;
mod emit_angelscript;
mod emit_c;
mod emit_cpp;
mod emit_json;
mod emit_python;
mod emit_quickjs;
mod emit_rust;
mod emit_swift;
mod marks;
mod model;
#[cfg(test)]
mod msvc;
mod plugin;
#[cfg(test)]
mod snapshots;
mod spec;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// The checked-in ABI manifest and the notes every ABI change needs.
const ABI_PATH: &str = "spec/renderfi.abi";
const ABI_NOTES: &str = "spec/ABI-CHANGES.md";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let check = args.iter().any(|a| a == "--check");
    let root = workspace_root();
    let spec = match load_spec(&root) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("rf-gen: {e}");
            return ExitCode::FAILURE;
        }
    };
    let files = match plugin_mode(&root, &spec, &args) {
        Ok(Some(files)) => files,
        Ok(None) => {
            for check in [check_features, check_guards, check_abi_change] {
                if let Err(e) = check(&root, &spec) {
                    eprintln!("rf-gen: {e}");
                    return ExitCode::FAILURE;
                }
            }
            match outputs(&root, &spec).and_then(|mut o| plugin_outputs(&root, &spec).map(|p| { o.extend(p); o })) {
                Ok(o) => o,
                Err(e) => {
                    eprintln!("rf-gen: {e}");
                    return ExitCode::FAILURE;
                }
            }
        }
        Err(e) => {
            eprintln!("rf-gen: {e}");
            return ExitCode::FAILURE;
        }
    };

    let mut stale = false;
    for (path, content) in files {
        let old = std::fs::read_to_string(&path).ok();
        if old.as_deref() == Some(content.as_str()) {
            continue;
        }
        if check {
            eprintln!("rf-gen: stale: {}", rel(&root, &path));
            stale = true;
        } else {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir).expect("create output dir");
            }
            std::fs::write(&path, content).expect("write output");
            println!("rf-gen: wrote {}", rel(&root, &path));
        }
    }
    if stale {
        eprintln!("rf-gen: run `cargo run -p rf-gen` (with the same options) to regenerate");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

/// The value after an option.
fn option<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).map(String::as_str)
}

/// The files of `--plugin`, `--merge` and `--static-plugins`, or `None`
/// for the plain run. Paths are relative to the current folder.
fn plugin_mode(root: &Path, spec: &spec::Spec, args: &[String]) -> Result<Option<Vec<(PathBuf, String)>>, String> {
    // the arguments after a mode that are not options
    let rest = |from: usize| args[from..].iter().take_while(|a| !a.starts_with("--")).map(PathBuf::from).collect::<Vec<_>>();
    let mode = args.iter().position(|a| matches!(a.as_str(), "--plugin" | "--merge" | "--static-plugins"));
    let Some(at) = mode else { return Ok(None) };
    let inputs = rest(at + 1);
    if inputs.is_empty() {
        return Err(format!("{} needs at least one file", args[at]));
    }
    let _ = root;
    match args[at].as_str() {
        "--plugin" => {
            let [path] = inputs.as_slice() else { return Err("--plugin takes one spec".into()) };
            let p = load_plugin(spec, path)?;
            let c = option(args, "--c").map(PathBuf::from).unwrap_or_else(|| path.with_file_name(format!("{}.h", p.own.name)));
            let mut out = vec![(c, plugin::header(&p))];
            if let Some(rust) = option(args, "--rust") {
                out.push((PathBuf::from(rust), plugin::rust(&p)));
            }
            Ok(Some(out))
        }
        "--merge" => {
            let dir = PathBuf::from(option(args, "--out").ok_or("--merge needs --out DIR")?);
            let mut merged = spec.clone();
            for path in &inputs {
                let p = load_plugin(&merged, path)?;
                merged = p.merged;
            }
            let script = emit_angelscript::generate(&merged);
            let js = emit_quickjs::generate(&merged);
            Ok(Some(vec![
                (dir.join("renderfi/renderfi.h"), emit_c::header(&merged)),
                (dir.join("renderfi/renderfi.hpp"), emit_cpp::header(&merged)),
                (dir.join("renderfi.py"), emit_python::binding(&merged)),
                (dir.join("RenderFi.swift"), emit_swift::binding(&merged)),
                (dir.join("renderfi_as.h"), script.header),
                (dir.join("renderfi_as.cpp"), script.source),
                (dir.join("as.predefined"), script.predefined),
                (dir.join("renderfi_qjs.h"), js.header),
                (dir.join("renderfi_qjs.cpp"), js.source),
                (dir.join("renderfi.d.ts"), js.dts),
            ]))
        }
        _ => {
            let file = PathBuf::from(option(args, "--out").ok_or("--static-plugins needs --out FILE.c")?);
            let manifests = inputs.iter().map(|m| rf_util::plugin::Manifest::load(m)).collect::<Result<Vec<_>, _>>()?;
            Ok(Some(vec![(file, plugin::static_table(&manifests))]))
        }
    }
}

fn load_plugin(core: &spec::Spec, path: &Path) -> Result<plugin::PluginSpec, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    plugin::load(core, &text).map_err(|e| format!("{}:{e}", path.display()))
}

/// The example plugins of this repository and the plugin template: each
/// `examples/plugins/*/*.rfspec` and `templates/*/*.rfspec` gets its C
/// header next to it, and a plugin crate (a Cargo.toml in the folder) gets
/// `src/functions.rs`.
fn plugin_outputs(root: &Path, spec: &spec::Spec) -> Result<Vec<(PathBuf, String)>, String> {
    let mut out = Vec::new();
    let mut specs = Vec::new();
    for top in ["examples/plugins", "templates"] {
        let Ok(dirs) = std::fs::read_dir(root.join(top)) else { continue };
        specs.extend(dirs.flatten().filter_map(|d| std::fs::read_dir(d.path()).ok()).flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "rfspec")));
    }
    specs.sort();
    for path in specs {
        let p = load_plugin(spec, &path)?;
        out.push((path.with_file_name(format!("{}.h", p.own.name)), plugin::header(&p)));
        if path.with_file_name("Cargo.toml").is_file() {
            out.push((path.with_file_name("src/functions.rs"), plugin::rust(&p)));
        }
    }
    Ok(out)
}

/// Every `feature=` of the spec names a Cargo feature of rf-capi (a name
/// in the `[features]` table of crates/rf-capi/Cargo.toml).
fn check_features(root: &Path, spec: &spec::Spec) -> Result<(), String> {
    let path = root.join("crates/rf-capi/Cargo.toml");
    let toml = std::fs::read_to_string(&path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let features = cargo_features(&toml);
    let tags = spec.funcs().filter_map(|f| Some((f.name.as_str(), f.feature.as_deref()?)));
    let tags = tags.chain(spec.structs().filter_map(|s| Some((s.name.as_str(), s.feature.as_deref()?))));
    for (name, feature) in tags {
        if !features.iter().any(|f| f == feature) {
            return Err(format!("{name}: feature={feature} is not a Cargo feature of rf-capi ({})", path.display()));
        }
    }
    Ok(())
}

/// Every exported function of rf-capi starts with its panic guard
/// (`guard` or `guard_or` in crates/rf-capi/src/lib.rs): a panic must not
/// cross the C boundary.
fn check_guards(root: &Path, spec: &spec::Spec) -> Result<(), String> {
    let dir = root.join("crates/rf-capi/src");
    let mut sources = Vec::new();
    let entries = std::fs::read_dir(&dir).map_err(|e| format!("cannot read {}: {e}", dir.display()))?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().is_some_and(|e| e == "rs") && path.file_name().is_some_and(|n| n != "generated.rs") {
            let text = std::fs::read_to_string(&path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
            sources.push((path, text));
        }
    }
    let mut missing = Vec::new();
    for f in spec.funcs() {
        let needle = format!("extern \"C\" fn {}(", f.name);
        for (path, text) in &sources {
            let Some(at) = text.find(&needle) else { continue };
            if !guarded(&text[at + needle.len()..]) {
                missing.push(format!("{} ({})", f.name, rel(root, path)));
            }
        }
    }
    if missing.is_empty() {
        Ok(())
    } else {
        Err(format!("exported functions without a panic guard (start the body with `guard(|| ...)` or `guard_or(...)`): {}", missing.join(", ")))
    }
}

/// Does the function whose parameter list starts `rest` begin its body
/// with a guard?
fn guarded(rest: &str) -> bool {
    // the end of the parameter list, then the brace of the body
    let mut depth = 1;
    let mut end = None;
    for (i, c) in rest.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    end = Some(i);
                    break;
                }
            }
            _ => {}
        }
    }
    let Some(end) = end else { return false };
    let Some(open) = rest[end..].find('{') else { return false };
    let body = rest[end + open + 1..].trim_start();
    body.starts_with("guard(") || body.starts_with("guard_or(") || body.starts_with("let _ = guard(")
}

/// The names of a Cargo.toml's `[features]` table.
fn cargo_features(toml: &str) -> Vec<String> {
    let mut inside = false;
    let mut names = Vec::new();
    for line in toml.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            inside = line == "[features]";
        } else if inside && let Some((name, _)) = line.split_once('=') {
            let name = name.trim();
            if !name.is_empty() && !name.starts_with('#') && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
                names.push(name.to_string());
            }
        }
    }
    names
}

fn load_spec(root: &Path) -> Result<spec::Spec, String> {
    let spec_path = root.join("spec/renderfi.rfspec");
    let text = std::fs::read_to_string(&spec_path).map_err(|e| format!("cannot read {}: {e}", spec_path.display()))?;
    spec::parse(&text).and_then(|s| spec::validate(&s).and_then(|_| marks::require_groups(&s)).map(|_| s)).map_err(|e| format!("{}:{e}", spec_path.display()))
}

fn outputs(root: &Path, spec: &spec::Spec) -> Result<Vec<(PathBuf, String)>, String> {
    let script = emit_angelscript::generate(spec);
    let js = emit_quickjs::generate(spec);
    Ok(vec![
        (root.join("include/renderfi/renderfi.h"), emit_c::header(spec)),
        (root.join("include/renderfi/renderfi.hpp"), emit_cpp::header(spec)),
        (root.join("crates/rf-capi/src/generated.rs"), emit_rust::capi(spec)),
        (root.join("crates/rf-plugin/src/abi.rs"), emit_rust::abi(spec)),
        (root.join("crates/rf-core/src/builtin.rs"), emit_rust::builtin(spec)),
        (root.join("docs/api.json"), emit_json::schema(spec)),
        (root.join("bindings/python/renderfi.py"), emit_python::binding(spec)),
        (root.join("examples/swift/Sources/RenderFi/RenderFi.swift"), emit_swift::binding(spec)),
        (root.join("bindings/angelscript/renderfi_as.h"), script.header),
        (root.join("bindings/angelscript/renderfi_as.cpp"), script.source),
        (root.join("bindings/angelscript/as.predefined"), script.predefined),
        (root.join("bindings/quickjs/renderfi_qjs.h"), js.header),
        (root.join("bindings/quickjs/renderfi_qjs.cpp"), js.source),
        (root.join("bindings/quickjs/renderfi.d.ts"), js.dts),
        (root.join(ABI_PATH), abi::manifest(spec)),
        (root.join("crates/rf-capi/tests/abi_check.c"), abi::c_check(spec)),
        (root.join("include/renderfi/renderfi_plugin.h"), plugin::dispatch_header(spec)),
    ])
}

/// From 1.0 on, an ABI change needs a new version in the spec and a note
/// for that version in spec/ABI-CHANGES.md (a heading `## <version>`).
/// Before 1.0 nothing is released, so the ABI changes freely: the manifest
/// is just written again (its C and Rust layout checks still run).
fn check_abi_change(root: &Path, spec: &spec::Spec) -> Result<(), String> {
    if spec.version.0 == 0 {
        return Ok(());
    }
    let new = abi::manifest(spec);
    let Ok(old) = std::fs::read_to_string(root.join(ABI_PATH)) else { return Ok(()) };
    let body = |t: &str| t.lines().skip(1).collect::<Vec<_>>().join("\n");
    if body(&old) == body(&new) {
        return Ok(());
    }
    let (ma, mi, pa) = spec.version;
    let version = format!("{ma}.{mi}.{pa}");
    if abi::manifest_version(&old) == Some(version.as_str()) {
        return Err(format!(
            "the ABI changed but the version did not: bump `api renderfi {version}` in the spec and say what changed in {ABI_NOTES}"
        ));
    }
    if !has_note(root, &version) {
        return Err(format!("the ABI changed for version {version}: add a `## {version}` section to {ABI_NOTES} that says what changed"));
    }
    Ok(())
}

/// True when spec/ABI-CHANGES.md has a `## <version>` heading.
fn has_note(root: &Path, version: &str) -> bool {
    let notes = std::fs::read_to_string(root.join(ABI_NOTES)).unwrap_or_default();
    notes.lines().any(|l| l.trim() == format!("## {version}"))
}

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().expect("workspace root")
}

fn rel(root: &Path, p: &Path) -> String {
    p.strip_prefix(root).unwrap_or(p).display().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every function of the spec has a group, no group is larger than
    /// marks::MAX_GROUP, and the guide's table of objects names each group.
    #[test]
    fn every_function_has_a_group_and_the_guide_lists_them() {
        let root = workspace_root();
        let spec = load_spec(&root).unwrap();
        marks::require_groups(&spec).unwrap();
        let m = model::Model::new(&spec);
        let guide = std::fs::read_to_string(root.join("docs/guide/c-and-bindings.md")).unwrap();
        let mut sizes = Vec::new();
        for g in spec.groups() {
            let n = m.members(&g.path).len();
            assert!(n <= marks::MAX_GROUP, "group {} has {n} methods", g.path);
            assert!(n > 0 || !m.children(&g.path).is_empty(), "group {} has no methods and no parts", g.path);
            assert!(guide.contains(&format!("`{}`", g.path)), "docs/guide/c-and-bindings.md#objects does not name the group `{}`", g.path);
            sizes.push(format!("{} {n}", g.path));
        }
        // every function is a method of exactly one group (and of a second with also=)
        for f in spec.funcs() {
            let groups = spec.groups().filter(|g| m.members(&g.path).iter().any(|x| x.f.name == f.name)).count();
            assert_eq!(groups, 1 + f.also.is_some() as usize, "{} is in {groups} groups", f.name);
        }
        eprintln!("groups: {}", sizes.join(", "));
    }

    /// The checked-in ABI manifest matches the spec, and its version has a
    /// note. Fails when the spec changed the ABI and rf-gen was not run (or
    /// refused to run because the version or the note is missing).
    #[test]
    fn abi_manifest_is_current() {
        let root = workspace_root();
        let spec = load_spec(&root).unwrap();
        check_abi_change(&root, &spec).unwrap();
        let stored = std::fs::read_to_string(root.join(ABI_PATH)).expect("spec/renderfi.abi exists");
        assert!(
            stored == abi::manifest(&spec),
            "{ABI_PATH} is stale: run `cargo run -p rf-gen` (an ABI change also needs a version bump and a note in {ABI_NOTES})"
        );
        let version = abi::manifest_version(&stored).unwrap();
        assert!(spec.version.0 == 0 || has_note(&root, version), "{ABI_NOTES} has no `## {version}` section");
    }

    /// Every generated file is current (the same as `rf-gen --check`).
    #[test]
    fn outputs_are_current() {
        let root = workspace_root();
        let spec = load_spec(&root).unwrap();
        for (path, content) in outputs(&root, &spec).unwrap().into_iter().chain(plugin_outputs(&root, &spec).unwrap()) {
            assert!(std::fs::read_to_string(&path).ok().as_deref() == Some(content.as_str()), "{} is stale: run `cargo run -p rf-gen`", rel(&root, &path));
        }
    }

    /// Struct layout follows the C rules: fields at their alignment, the size rounded up.
    #[test]
    fn layout_rules() {
        let spec = spec::parse("api t 1.0.0\nstruct A \"\"\n  uint8_t a \"\"\n  double b \"\"\n  uint32_t c[3] \"\"\nend\n").unwrap();
        let l = &abi::layouts(&spec)[0];
        assert_eq!((l.size, l.align), (32, 8));
        assert_eq!(l.fields.iter().map(|f| f.offset).collect::<Vec<_>>(), [0, 8, 16]);
    }
}
