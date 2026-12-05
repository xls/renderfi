// Embed the page (page/index.html and page/style.css), so the program
// runs from any folder and in a browser with no files next to it.
fn main() {
    rf_bundle::embed("page", "assets.rs").expect("embed page/");
}
