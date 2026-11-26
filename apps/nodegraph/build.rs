// Embed the node editor's markup (examples/nodegraph), so the binary runs
// from any folder with no files next to it.
fn main() {
    rf_bundle::embed("../../examples/nodegraph", "assets.rs").expect("embed examples/nodegraph");
}
