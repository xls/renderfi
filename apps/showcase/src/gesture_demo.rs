//! The code behind the gesture and drag and drop demos
//! (`assets/demos/input/swipe.rfml`, `assets/demos/widgets/kanban.rfml`).
//! It is app code, written with the building blocks only: the pan
//! recognizer (`on-pan`) gives the moves and the speed, motion values
//! (`Ui::set_motion`) move the nodes with no layout, and `<sortable>`
//! moves the cards of the board by itself.
//!
//! | action | what it does |
//! |---|---|
//! | `card` | a card that follows a sideways drag and flies away when it is thrown |
//! | `card.gone` | the card came to rest: when it flew away, it goes |
//! | `row` | a row that shows its buttons when it is pulled to the left |
//! | `row.action` | a button of a row: what it would do, in `.said` |
//! | `kanban` | a card moved on the board: where to, in `.said` |

use renderfi::{Action, MotionChannel, MotionInfo, MotionKind, Ui};

/// How far the buttons of a row reach (px).
const ROW_ACTIONS: f32 = 140.0;

/// The demos' actions. True when it was one.
pub fn handle(ui: &mut Ui, a: &Action) -> bool {
    match &*a.name {
        "card" => swipe_card(ui, a),
        "card.gone" => {
            if a.payload.as_f32().is_some_and(|x| x != 0.0) {
                let _ = ui.set_style(a.node, "display: none");
            }
        }
        "row" => swipe_row(ui, a),
        "row.action" => say(ui, a, &format!("{} pressed.", ui.get(a.node, "label").ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default())),
        "kanban" => {
            let card = ui.get(a.target, "label").ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
            let column = ui.get(a.node, "label").ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
            say(ui, a, &format!("'{card}' moved to {column} ({}).", a.payload.as_str().unwrap_or("")));
        }
        _ => return false,
    }
    true
}

// region: swipe-card
/// A card that follows a sideways drag (`on-pan="card" gesture-axis="x"`)
/// and fades as it goes. Let go: it flies away when it was thrown or
/// pulled far enough, else it springs back.
fn swipe_card(ui: &mut Ui, a: &Action) {
    let width = ui.layout(a.node).map_or(300.0, |l| l.rect.width);
    let x = |kind, to: f32| MotionInfo { node: a.node, channel: MotionChannel::TranslateX, kind, to, ..Default::default() };
    let fade = |to: f32| MotionInfo { node: a.node, channel: MotionChannel::Opacity, kind: MotionKind::Set, to, ..Default::default() };
    let _ = match a.event {
        "pan-start" | "pan" => ui.set_motion(&x(MotionKind::Set, a.dx)).and_then(|_| ui.set_motion(&fade(1.0 - (a.dx.abs() / width).min(0.7)))),
        // rest at one of three places: away to the left, home, away to the right
        "pan-end" | "pan-cancel" => {
            let away = [-width * 1.5, 0.0, width * 1.5];
            ui.set_motion(&MotionInfo { velocity: a.vx, points: &away, action: "card.gone", ..x(MotionKind::Snap, 0.0) }).and_then(|_| ui.set_motion(&fade(1.0)))
        }
        _ => Ok(()),
    };
}
// endregion

// region: swipe-row
/// A list row whose front slides to the left (`on-pan="row"
/// gesture-axis="x"`, so the list still scrolls up and down) and shows the
/// buttons under it. Let go: it rests open or closed.
fn swipe_row(ui: &mut Ui, a: &Action) {
    let open = [-ROW_ACTIONS, 0.0];
    let at = |ui: &Ui| ui.motion_value(a.node, MotionChannel::TranslateX).0;
    if a.event == "pan-start" {
        // the drag starts from open or from closed
        let open = at(ui) < -ROW_ACTIONS / 2.0;
        let _ = ui.set_class(a.node, "was-open", open);
    }
    let info = match a.event {
        "pan-start" | "pan" => {
            let from = if ui.has_class(a.node, "was-open") { -ROW_ACTIONS } else { 0.0 };
            MotionInfo { node: a.node, channel: MotionChannel::TranslateX, kind: MotionKind::Set, to: (from + a.dx).clamp(-ROW_ACTIONS * 1.2, 0.0), ..Default::default() }
        }
        _ => MotionInfo { node: a.node, channel: MotionChannel::TranslateX, kind: MotionKind::Snap, velocity: a.vx, points: &open, ..Default::default() },
    };
    let _ = ui.set_motion(&info);
}
// endregion

fn say(ui: &mut Ui, a: &Action, text: &str) {
    if let Some(t) = crate::in_copy(ui, a.node, ".said") {
        let _ = ui.set(t, "text", text.to_string());
    }
}
