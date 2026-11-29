//! The checklist for native widgets (crate rf-contract), with the cases of
//! the native widgets of rf-widgets.

pub use rf_contract::{NativeCase, Problem, Rule, check_native_widgets, check_types};

/// The cases of the native widgets of rf-widgets (the code editor, the
/// data grid, the carousel), with data in them and the rules that do not
/// hold for them. For the checklist of an app or a crate that installs
/// the widgets: add its own cases to these.
pub fn widget_cases() -> Vec<NativeCase> {
    use rf_widgets::datagrid::{self, CellValue, Column, VecSource};
    vec![
        NativeCase::new("code-editor")
            .markup(r#"<code-editor id="w" style="width: 300; height: 120"/>"#)
            .setup(|ui, w| {
                rf_widgets::code::set_text(ui, w, "let a = 1;\nlet b = 2;\n");
            })
            .skip(Rule::TabOut, "Tab and Shift+Tab indent in a code editor, as in every code editor"),
        NativeCase::new("data-grid")
            .markup(r#"<data-grid id="w" style="width: 320; height: 160"/>"#)
            .setup(|ui, w| {
                let mut source = VecSource::new(vec![Column::text("Name"), Column::number("Size", 0)]);
                source.extend((0..5).map(|i| vec![CellValue::Text(format!("row {i}")), CellValue::Number(i as f64)]));
                datagrid::set_source(ui, w, Box::new(source));
            })
            .skip(Rule::TabOut, "Tab and Shift+Tab move to the next and the last cell, as in a spreadsheet"),
        NativeCase::new("carousel").markup(
            r##"<carousel id="w" label="Pictures" style="width: 300; height: 120">
                 <box style="background-color: #204060"><text>one</text></box>
                 <box style="background-color: #406020"><text>two</text></box>
               </carousel>"##,
        ),
    ]
}
