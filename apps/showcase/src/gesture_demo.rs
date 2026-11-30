//! The code behind the gesture and drag and drop demos
//! (`assets/demos/input/swipe.rfml`, `assets/demos/widgets/kanban.rfml`).
//! It is app code, written with the building blocks only: the pan
//! recognizer (`on-pan`) gives the moves and the speed, motion values
//! (`Ui::set_motion`) move the nodes with no layout, and `<sortable>`
//! moves the cards of the board by itself.
//!
//! | action | what it does |
//! |---|---|
//! | `card` | a card that follows a sideways drag, fades with the distance and flies away when it is thrown |
//! | `card.gone` | the card flew away: it goes |
//! | `row` | a row that shows its buttons when it is pulled to the left, and goes when it is pulled far |
//! | `row.gone` | the front of a row slid out: the row goes |
//! | `row.action` | a button of a row: what it would do, in `.said`; Delete removes the row |
//! | `kanban` | a card moved on the board: where to, in `.said` |

use renderfi::{Action, MotionChannel, MotionInfo, MotionKind, NodeId, Ui};

/// How far the buttons of a row reach (px).
const ROW_ACTIONS: f32 = 140.0;
/// A row pulled past this part of its width is deleted.
const ROW_DELETE: f32 = 0.6;

/// The demos' actions. True when it was one.
pub fn handle(ui: &mut Ui, a: &Action) -> bool {
    match &*a.name {
        "card" => swipe_card(ui, a),
        // the card flew away: it goes, and the card under it moves up (CSS)
        "card.gone" => {
            let _ = ui.remove(a.node);
        }
        "row" => swipe_row(ui, a),
        "row.gone" => remove_row(ui, a.node),
        "row.action" => {
            let label = ui.get(a.node, "label").ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
            say(ui, a, &format!("{label} pressed."));
            if label == "Delete" {
                remove_row(ui, a.node);
            }
        }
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
/// and fades with the distance: at `away` it cannot be seen. Let go: it
/// flies away when it was thrown or pulled far enough, else it springs
/// back. The fade keeps to the distance while it flies.
fn swipe_card(ui: &mut Ui, a: &Action) {
    let away = ui.layout(a.node).map_or(300.0, |l| l.rect.width);
    let seen = |x: f32| (1.0 - x.abs() / away).max(0.0);
    let motion = |channel, kind, to: f32, velocity: f32| MotionInfo { node: a.node, channel, kind, to, velocity, ..Default::default() };
    let (x, fade) = match a.event {
        "pan-start" | "pan" => (motion(MotionChannel::TranslateX, MotionKind::Set, a.dx, 0.0), motion(MotionChannel::Opacity, MotionKind::Set, seen(a.dx), 0.0)),
        "pan-end" | "pan-cancel" => {
            // rest where a fling would: away to the left, home, or away to the right
            let from = ui.motion_value(a.node, MotionChannel::TranslateX).0;
            let to = renderfi::motion::nearest_point(&[-away, 0.0, away], from + a.vx * renderfi::motion::DECAY_TAU);
            // two equal springs: the opacity is a straight function of x on the whole way
            let rate = if to == from { 0.0 } else { (seen(to) - seen(from)) / (to - from) };
            let x = MotionInfo { action: if to == 0.0 { "" } else { "card.gone" }, ..motion(MotionChannel::TranslateX, MotionKind::Spring, to, a.vx) };
            (x, motion(MotionChannel::Opacity, MotionKind::Spring, seen(to), a.vx * rate))
        }
        _ => return,
    };
    let _ = ui.set_motion(&x).and_then(|_| ui.set_motion(&fade));
}
// endregion

// region: swipe-row
/// A list row whose front slides to the left (`on-pan="row"
/// gesture-axis="x"`, so the list still scrolls up and down) and shows the
/// buttons under it. Let go: it rests open or closed; pulled past
/// `ROW_DELETE` of its width, it slides out and the row goes.
fn swipe_row(ui: &mut Ui, a: &Action) {
    let width = ui.layout(a.node).map_or(300.0, |l| l.rect.width);
    let at = ui.motion_value(a.node, MotionChannel::TranslateX).0;
    if a.event == "pan-start" {
        // the drag starts from open or from closed
        let _ = ui.set_class(a.node, "was-open", at < -ROW_ACTIONS / 2.0);
    }
    let x = |kind, to: f32| MotionInfo { node: a.node, channel: MotionChannel::TranslateX, kind, to, velocity: a.vx, ..Default::default() };
    let info = match a.event {
        "pan-start" | "pan" => {
            let from = if ui.has_class(a.node, "was-open") { -ROW_ACTIONS } else { 0.0 };
            MotionInfo { velocity: 0.0, ..x(MotionKind::Set, (from + a.dx).clamp(-width, 0.0)) }
        }
        "pan-end" if at < -width * ROW_DELETE => MotionInfo { action: "row.gone", ..x(MotionKind::Spring, -width) },
        _ => MotionInfo { points: &[-ROW_ACTIONS, 0.0], ..x(MotionKind::Snap, 0.0) },
    };
    let _ = ui.set_motion(&info);
}

/// The row of `node` goes: it fades, and the rows under it glide up into
/// its place (`.item:exiting` and `transition: layout` in the CSS).
fn remove_row(ui: &mut Ui, node: NodeId) {
    if let Some(item) = crate::ancestors(ui, node).into_iter().find(|&n| ui.has_class(n, "item")) {
        let _ = ui.remove(item);
    }
}
// endregion

fn say(ui: &mut Ui, a: &Action, text: &str) {
    if let Some(t) = crate::in_copy(ui, a.node, ".said") {
        let _ = ui.set(t, "text", text.to_string());
    }
}
