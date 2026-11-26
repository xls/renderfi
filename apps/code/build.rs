// Embed the editor's markup and the sample project (examples/code), so the
// binary runs from any folder with no files next to it.
fn main() {
    rf_bundle::embed("../../examples/code", "assets.rs").expect("embed examples/code");
}
