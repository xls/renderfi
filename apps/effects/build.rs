// Embed the effects gallery (examples/effects), so the binary runs
// from any folder with no files next to it.
fn main() {
    rf_bundle::embed("../../examples/effects", "assets.rs").expect("embed examples/effects");
}
