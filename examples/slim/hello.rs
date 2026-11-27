//! Hello world on the core engine alone: markup, CSS, a click. The smallest
//! line of the size table in docs/guide/slim-builds.md.
//!
//!   cargo run --release -p slim-builds --bin hello

mod run;

use renderfi::Ui;

const HELLO: &str = r##"
<box style="flex-direction: column; gap: 10; padding: 20; width: 100%; height: 100%; background-color: #1d1f23; color: #d8dbe0">
  <style>
    .title { font-size: 22; font-weight: bold }
    .btn { align-self: flex-start; padding: 6 14; border-radius: 4; background-color: #383b42; cursor: pointer }
    .btn:hover { background-color: #454953 }
  </style>
  <text class="title">Hello renderfi</text>
  <text text={msg}>Click the button.</text>
  <box class="btn" on-click="hello"><text>Say hello</text></box>
</box>"##;

fn main() {
    let mut ui = Ui::new();
    let root = ui.load_markup(HELLO).expect("markup");
    ui.set_root(root).unwrap();
    let mut clicks = 0;
    run::run("Hello", ui, |ui, input| ui.input(input), |_| false, |ui, action| {
        if &*action.name == "hello" {
            clicks += 1;
            ui.set_data("msg", format!("Hello! You clicked {clicks} time(s)."));
        }
    });
}
