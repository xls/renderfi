//! Scenario "list" of bench/SCENARIOS.md in a window (`--headless`: without one).

fn main() {
    rf_bench::run(rf_bench::scenarios::list::List::default());
}
