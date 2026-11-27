// Embed the app's markup and the demos (assets/), so the binary runs from
// any folder with no files next to it.
fn main() {
    rf_bundle::embed("assets", "assets.rs").expect("embed apps/showcase/assets");
}
