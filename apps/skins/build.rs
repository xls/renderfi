// Embed the skin gallery (examples/skins), so the binary runs
// from any folder with no files next to it.
fn main() {
    rf_bundle::embed("../../examples/skins", "assets.rs").expect("embed examples/skins");
}
