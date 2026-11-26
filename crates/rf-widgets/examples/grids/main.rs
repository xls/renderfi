//! Pictures of the two grid widgets, in the dark and the light theme.
//! Everything is headless: input events go only to the `Ui`.
//!
//!   cargo run --release -p rf-widgets --example grids   # -> out/grids-*.png

#[path = "../../../renderfi/tests/common/guide.rs"]
mod guide;

mod data;
mod props;

fn main() {
    std::fs::create_dir_all("out").unwrap();
    data::run();
    props::run();
}
