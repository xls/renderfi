//! Scenario "dashboard" of bench/SCENARIOS.md in a window (`--headless`: without one).

fn main() {
    rf_bench::run(rf_bench::scenarios::dashboard::Dashboard::default());
}
