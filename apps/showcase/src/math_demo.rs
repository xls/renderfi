//! The code behind the equation editor demo
//! (`assets/demos/input/math-editor.rfml`). The editor is a `math` node
//! with `editable`; the toolbar is normal buttons. Each button runs one
//! command with `rf_math::edit`, and after each edit or move of the caret
//! the buttons follow the caret (`rf_math::edit_state`). The formula is
//! bound to the signal `math.eq` as MathML.
//!
//! | action | what it does |
//! |---|---|
//! | `math.frac` ... `math.redo` | one command of the toolbar |
//! | `math.input`, `math.moved` | the formula changed or the caret moved: the toolbar and the lines below follow |

use renderfi::{Action, NodeId, Ui};
use rf_math::edit::{Command, Editor, Structure};

/// The formula the demo starts with.
const START: &str = r"x = \frac{-b \pm \sqrt{b^2 - 4ac}}{2a}";

/// Give the signal of the demo its first formula (once, when the app starts).
pub fn init(ui: &mut Ui) {
    if let Ok(tree) = rf_math::tex::parse(START) {
        ui.set_data("math.eq", Editor::new(tree).mathml(true));
    }
}

/// The demo's actions. True when it was one.
pub fn handle(ui: &mut Ui, a: &Action) -> bool {
    let Some(name) = a.name.strip_prefix("math.") else { return false };
    let Some(eq) = ui.find("math-eq") else { return true };
    let symbol = |s: &str| Command::InsertSymbol(s.into());
    let command = match name {
        "frac" => Command::Fraction,
        "sqrt" => Command::SquareRoot,
        "root" => Command::Root,
        "sup" => Command::Superscript,
        "sub" => Command::Subscript,
        "paren" => Command::Parentheses,
        "matrix" => Command::Matrix { rows: 2, cols: 2 },
        "row" => Command::AddRow,
        "col" => Command::AddColumn,
        "alpha" | "pi" | "leq" | "sum" | "int" => symbol(name),
        "undo" => Command::Undo,
        "redo" => Command::Redo,
        "input" | "moved" => {
            sync(ui, eq);
            return true;
        }
        _ => return false,
    };
    rf_math::edit(ui, eq, &command);
    // the button took the focus: give it back, as editors of the web do
    ui.focus(Some(eq));
    sync(ui, eq);
    true
}

/// The toolbar and the lines below the formula follow the caret.
fn sync(ui: &mut Ui, eq: NodeId) {
    let Some(st) = rf_math::edit_state(ui, eq) else { return };
    for (id, on) in [("me-frac", st.structure == Structure::Fraction), ("me-sqrt", st.structure == Structure::Root), ("me-sup", st.structure == Structure::Script), ("me-matrix", st.structure == Structure::Matrix), ("me-paren", st.structure == Structure::Fence)] {
        if let Some(n) = ui.find(id) {
            let _ = ui.set_class(n, "on", on);
        }
    }
    for (id, enabled) in [("me-undo", st.can_undo), ("me-redo", st.can_redo), ("me-row", st.rows > 0), ("me-col", st.rows > 0)] {
        if let Some(n) = ui.find(id) {
            let _ = ui.set(n, "disabled", !enabled);
        }
    }
    let Some((linear, place)) = rf_math::with_editor(ui, eq, |e, _| (e.tex(), e.describe())) else { return };
    let matrix = if st.rows > 0 { format!(" (matrix {} x {}, cell {}, {})", st.rows, st.cols, st.row + 1, st.col + 1) } else { String::new() };
    for (id, text) in [("math-where", format!("caret: {place}{matrix}")), ("math-tex", format!("TeX: {linear}"))] {
        if let Some(n) = ui.find(id) {
            let _ = ui.set(n, "text", text);
        }
    }
}
