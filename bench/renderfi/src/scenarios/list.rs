//! B. list: 10,000 rows in a virtual list, scrolled from code.

use crate::{Scenario, hash};
use renderfi::{NodeId, Row, Ui};

pub const ROWS: usize = 10_000;
const STATUS: [&str; 4] = ["Open", "Closed", "Pending", "Review"];

#[derive(Default)]
pub struct List {
    scroll: Option<NodeId>,
}

impl Scenario for List {
    const NAME: &'static str = "list";
    const FRAMES: usize = 600;

    fn markup(&self) -> String {
        r#"<box class="app">
  <style>
    .r { flex-direction: row; align-items: center; height: 24; padding: 0 8; width: 1264 }
    .r > text { flex-shrink: 0 }
    .n { width: 60 } .name { width: 200 } .v { width: 100 }
    .odd { background-color: var(--panel) }
  </style>
  <text class="title">10,000 rows</text>
  <box id="scroll" class="grow" style="overflow: scroll">
    <repeat each={rows} row-height="24" style="flex-direction: column">
      <box class={item.cls}>
        <text class="n" text={item.n}/><text class="name" text={item.name}/>
        <text class="v" text={item.value}/><text text={item.status}/>
      </box>
    </repeat>
  </box>
</box>"#
            .into()
    }

    fn setup(&mut self, ui: &mut Ui) {
        let rows = (0..ROWS)
            .map(|i| {
                let h = hash(i);
                Row::new(i.to_string())
                    .with("cls", if i % 2 == 1 { "r odd" } else { "r" })
                    .with("n", format!("{:05}", i + 1))
                    .with("name", format!("Item {}", i + 1))
                    .with("value", format!("{:.2}", (h % 100_000) as f64 / 100.0))
                    .with("status", STATUS[(h % 4) as usize])
            })
            .collect();
        ui.set_list("rows", rows);
        self.scroll = ui.find("scroll");
    }

    fn step(&mut self, ui: &mut Ui, k: usize) {
        ui.set_scroll_offset(self.scroll.expect("the list"), 0.0, (k * 40) as f32);
    }
}
