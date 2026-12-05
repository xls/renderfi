//! The seven scenarios without a window, on the CPU renderer: the
//! regression set of bench/renderfi-only.
//!
//!   rf-bench-headless \<scenario>   one scenario (what bench/run.py runs, one process each)
//!   rf-bench-headless              all seven, one after the other

use rf_bench::scenarios::{NAMES, run_headless};
use rf_bench::{Config, report};

fn main() {
    let cfg = Config::from_env();
    let names: Vec<String> = std::env::args().skip(1).filter(|a| !a.starts_with('-')).collect();
    let names = if names.is_empty() { NAMES.iter().map(|s| s.to_string()).collect() } else { names };
    for name in names {
        report(&format!("scenario {name}"));
        if !run_headless(&name, &cfg) {
            eprintln!("unknown scenario {name}; the scenarios are {}", NAMES.join(", "));
            std::process::exit(2);
        }
    }
}
