// region: build-rs
// build.rs: embed the modeler's markup, CSS, languages and icons
// (examples/modeler), so the binary runs from any folder with no files
// next to it. Cargo.toml has `rf-bundle` under [build-dependencies].
fn main() {
    rf_bundle::embed("../../examples/modeler", "assets.rs").expect("embed examples/modeler");
}
// endregion
