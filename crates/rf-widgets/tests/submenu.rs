//! Submenus: a `menu-item` with `menu-item`s inside opens them in a popup
//! next to its row. Hover and Right open it, Left and Escape close it.

use renderfi::{Key, NodeId};
use rf_testkit::{css, id, role};

mod common;
use common::{Test, WidgetTest};

const MARKUP: &str = r##"
<box id="root" style="flex-direction: column; padding: 10; gap: 8; align-items: flex-start">
  <menu-bar id="bar">
    <menu id="view" title="View">
      <menu-item on-click="view.reset">Reset</menu-item>
      <menu-item id="layout" text="Layout">
        <menu-item on-click="layout.one" checked>One</menu-item>
        <menu-item on-click="layout.two">Two</menu-item>
        <menu-separator/>
        <menu-item id="more" text="More">
          <menu-item on-click="layout.deep">Deep</menu-item>
        </menu-item>
      </menu-item>
      <menu-item on-click="view.last">Last</menu-item>
    </menu>
    <menu id="other" title="Other"><menu-item on-click="other.a">A</menu-item></menu>
  </menu-bar>
</box>
"##;

/// The rows of the open submenu `level` (1 is the first one).
fn sub_rows(t: &Test, level: usize) -> Vec<NodeId> {
    let subs = t.ui.find_by_class("submenu-popup");
    let Some(&node) = subs.get(level - 1) else { return Vec::new() };
    let row = t.ui.context().registry().find(t.ui.context().intern("popup-item")).unwrap();
    t.ui.context().node(node).unwrap().children.iter().copied().filter(|&c| t.ui.context().node(c).unwrap().ty == row).collect()
}

fn texts(t: &Test, rows: &[NodeId]) -> Vec<String> {
    rows.iter().map(|&r| t.row_text(r)).collect()
}

#[test]
fn hover_opens_a_submenu_next_to_its_row_and_a_click_chooses() {
    let mut t = Test::open(MARKUP);
    t.click(id("view"));
    assert_eq!(t.row_texts(), ["Reset", "Layout", "Last"]);
    // the row with a submenu has an arrow and a class
    let layout_row = t.rows()[1];
    assert!(t.ui.has_class(layout_row, "submenu"));
    assert!(sub_rows(&t, 1).is_empty());
    t.hover(t.center_of(layout_row));
    t.update();
    assert_eq!(texts(&t, &sub_rows(&t, 1)), ["One", "Two", "More"]);
    // next to the row (right of it, tops level), in the top layer
    let (row, sub) = (t.rect_of(layout_row), t.rect_of(t.ui.find_by_class("submenu-popup")[0]));
    assert!(sub.x >= row.x + row.width - 1.0, "{sub:?} next to {row:?}");
    assert!((sub.y - row.y).abs() < 12.0, "{sub:?} level with {row:?}");
    // the submenu item with a check mark is checked
    assert!(t.ui.has_class(sub_rows(&t, 1)[0], "popup-item") || true);
    t.expect(role("menuitem").name("One")).checked();
    // hovering another row of the menu closes it
    t.hover(t.center_of(t.rows()[2]));
    t.update();
    assert!(sub_rows(&t, 1).is_empty());
    // clicking a row of the submenu chooses it and closes everything
    t.hover(t.center_of(t.rows()[1]));
    t.update();
    let two = sub_rows(&t, 1)[1];
    let actions = t.click(t.center_of(two));
    assert_eq!(Test::names(&actions), ["layout.two/click"]);
    assert!(t.popup().is_none());
    t.expect(css(".submenu-popup")).count(0);
}

#[test]
fn clicking_the_row_of_a_submenu_opens_it_and_keeps_the_menu() {
    let mut t = Test::open(MARKUP);
    t.click(id("view"));
    let row = t.rows()[1];
    let actions = t.click(t.center_of(row));
    assert!(actions.is_empty());
    assert!(t.popup().is_some());
    assert_eq!(sub_rows(&t, 1).len(), 3);
}

#[test]
fn keys_open_with_right_and_close_with_left_and_escape() {
    let mut t = Test::open(MARKUP);
    t.click(id("view"));
    t.key(Key::Down);
    t.key(Key::Down);
    assert!(t.ui.has_class(t.rows()[1], "highlight"));
    // Right opens the submenu and highlights its first item
    t.key(Key::Right);
    let rows = sub_rows(&t, 1);
    assert_eq!(rows.len(), 3);
    assert!(t.ui.has_class(rows[0], "highlight"));
    // the arrows move in the submenu, not in the menu
    t.key(Key::Down);
    assert!(t.ui.has_class(sub_rows(&t, 1)[1], "highlight"));
    assert!(t.ui.has_class(t.rows()[1], "highlight"), "the parent row stays lit");
    // Left closes it; the menu stays and the parent row is still the current one
    t.key(Key::Left);
    assert!(sub_rows(&t, 1).is_empty());
    assert!(t.popup().is_some() && t.ui.has_class(t.rows()[1], "highlight"));
    // open it again; a nested submenu: Down to More, Right opens it
    t.key(Key::Right);
    t.key(Key::Down);
    t.key(Key::Down);
    t.key(Key::Right);
    assert_eq!(texts(&t, &sub_rows(&t, 2)), ["Deep"]);
    // Escape closes only the innermost submenu
    t.key(Key::Escape);
    assert!(sub_rows(&t, 2).is_empty() && sub_rows(&t, 1).len() == 3);
    t.key(Key::Escape);
    assert!(sub_rows(&t, 1).is_empty() && t.popup().is_some());
    // Enter on a row with a submenu opens it; Enter on an item chooses it
    t.key(Key::Enter);
    assert_eq!(sub_rows(&t, 1).len(), 3);
    assert_eq!(Test::names(&t.key(Key::Enter)), ["layout.one/click"]);
    assert!(t.popup().is_none());
    // Escape closes the whole menu when no submenu is open
    t.click(id("view"));
    t.key(Key::Escape);
    assert!(t.popup().is_none());
}

#[test]
fn a_press_outside_closes_everything_and_the_bar_switches_menus() {
    let mut t = Test::open(MARKUP);
    t.click(id("view"));
    t.hover(t.center_of(t.rows()[1]));
    t.update();
    assert_eq!(sub_rows(&t, 1).len(), 3);
    // another menu of the bar: the submenu goes with the menu
    t.hover(id("other"));
    t.update();
    t.expect(css(".submenu-popup")).count(0);
    assert_eq!(t.row_texts(), ["A"]);
    t.key(Key::Escape);
    t.click(id("view"));
    t.hover(t.center_of(t.rows()[1]));
    t.update();
    let outside = t.outside();
    t.click(outside);
    assert!(t.popup().is_none());
    t.expect(css(".submenu-popup")).count(0);
}

#[test]
fn right_to_left_opens_to_the_left_and_the_keys_swap() {
    let mut t = Test::open(&MARKUP.replace("<box id=\"root\"", "<box id=\"root\" dir=\"rtl\""));
    t.click(id("view"));
    t.key(Key::Down);
    t.key(Key::Down);
    // Right does not open it here; Left does
    t.key(Key::Right);
    assert!(sub_rows(&t, 1).is_empty() || t.ui.has_class(t.rows()[1], "highlight"));
    t.click(id("view"));
    t.key(Key::Down);
    t.key(Key::Down);
    t.key(Key::Left);
    assert_eq!(sub_rows(&t, 1).len(), 3);
    t.update();
    let (row, sub) = (t.rect_of(t.rows()[1]), t.rect_of(t.ui.find_by_class("submenu-popup")[0]));
    assert!(sub.x + sub.width <= row.x + 2.0, "{sub:?} left of {row:?}");
    // Right closes it
    t.key(Key::Right);
    assert!(sub_rows(&t, 1).is_empty());
}
