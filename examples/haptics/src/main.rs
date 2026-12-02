//! Haptics: see `lib.rs`.

fn main() {
    if let Err(e) = rf_app::run(haptics::App::default()) {
        eprintln!("cannot open a window: {e}");
        std::process::exit(1);
    }
}
