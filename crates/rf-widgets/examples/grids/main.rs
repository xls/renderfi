//! Pictures of the grid widgets, without a window. Everything is headless:
//! the input events go only to the `Ui`.
//!
//!   cargo run --release -p rf-widgets --example grids   # -> out/grids-*.png

#[path = "../../../renderfi/tests/common/guide.rs"]
mod guide;

mod data;

fn main() {
    std::fs::create_dir_all("out").unwrap();
    data::run();
    // props::run();
}
