//! One module per scenario of bench/SCENARIOS.md.

pub mod app;
pub mod cards;
pub mod dashboard;
pub mod editor;
pub mod form;
pub mod hello;
pub mod list;

/// The scenario names, in the order of SCENARIOS.md.
pub const NAMES: [&str; 7] = ["hello", "list", "form", "dashboard", "editor", "cards", "app"];

/// Run the scenario called `name` without a window. False for an unknown name.
pub fn run_headless(name: &str, cfg: &crate::Config) -> bool {
    use crate::run_headless as run;
    match name {
        "hello" => run(hello::Hello, cfg),
        "list" => run(list::List::default(), cfg),
        "form" => run(form::Form::default(), cfg),
        "dashboard" => run(dashboard::Dashboard::default(), cfg),
        "editor" => run(editor::Editor, cfg),
        "cards" => run(cards::Cards::default(), cfg),
        "app" => run(app::AppShell::default(), cfg),
        _ => return false,
    }
    true
}
