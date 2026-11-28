//! tree-view columns and sorting, on a file tree like the showcase's:
//! every column shows with its cells under it, a click on a header sorts
//! (and turns the order at each click), sizes sort as numbers, folders
//! come first, and the open items, the selection and the scroll stay.

mod common;

use common::{Test, WidgetTest};
use renderfi::{NodeId, Value};
use rf_widgets::tree_view::{ItemId, TreeEvent, TreeModel, TreeSort};

const FILES: &str = r#"
<box id="root" style="padding: 10; flex-direction: column; align-items: flex-start">
  <tree-view id="tree" style="width: 420; height: 200" row-height="24" folders-first="true" on-sort="sort">
    <tree-columns>
      <tree-column id="c-name" sort="label">Name</tree-column>
      <tree-column id="c-sync" width="40">Sync</tree-column>
      <tree-column id="c-size" width="96" sort="bytes">Size</tree-column>
    </tree-columns>
    <tree-template kind="folder">
      <tree-cell><tree-indent/><tree-twirl/><tree-label/></tree-cell>
      <tree-cell><checkbox checked={item.synced}/></tree-cell>
      <tree-cell><text class="kind" text="folder"/></tree-cell>
    </tree-template>
    <tree-template>
      <tree-cell><tree-indent/><tree-twirl/><tree-label/></tree-cell>
      <tree-cell/>
      <tree-cell><text class="size" text={item.size}/></tree-cell>
    </tree-template>
  </tree-view>
</box>"#;

/// A file: its size in kB is shown as text ("12 kB") and kept as a
/// number of bytes for sorting.
fn file(m: &mut TreeModel, parent: ItemId, name: &str, kb: u32) -> ItemId {
    let id = m.add(Some(parent), name);
    m.set_field(id, "size", if kb >= 1000 { format!("{:.1} MB", kb as f64 / 1000.0) } else { format!("{kb} kB") });
    m.set_field(id, "bytes", kb as i64 * 1000);
    id
}

fn folder(m: &mut TreeModel, parent: Option<ItemId>, name: &str) -> ItemId {
    let id = m.add_kind(parent, name, "folder");
    m.set_field(id, "synced", true);
    id
}

/// project/ { src/ { main.rs, lib.rs, view.rs, a.rs, file 1..12 }, README.md, docs/ (lazy), logo.svg }, Network (lazy)
fn files() -> (Test, NodeId, TreeModel) {
    let mut t = Test::open(FILES);
    let tree = t.by_id("tree");
    let mut m = TreeModel::new();
    let project = folder(&mut m, None, "project");
    let src = folder(&mut m, Some(project), "src");
    for (name, kb) in [("main.rs", 12), ("lib.rs", 96), ("view.rs", 1200), ("a.rs", 4)] {
        file(&mut m, src, name, kb);
    }
    for k in 1..=12 {
        file(&mut m, src, &format!("file {k}.txt"), 100 + k);
    }
    file(&mut m, project, "README.md", 9);
    let docs = folder(&mut m, Some(project), "docs");
    m.item_mut(docs).lazy = true;
    file(&mut m, project, "logo.svg", 48);
    let net = folder(&mut m, None, "Network");
    m.item_mut(net).lazy = true;
    m.set_expanded(project, true);
    m.set_expanded(src, true);
    t.app.set_tree_model(&mut t.ui, tree, m.clone()).unwrap();
    t.update();
    let warnings = t.ui.take_warnings();
    assert!(warnings.is_empty(), "{warnings:#?}");
    (t, tree, m)
}

fn id(t: &Test, tree: NodeId, label: &str) -> ItemId {
    let m = t.app.tree_model(tree).unwrap();
    m.preorder().into_iter().find(|&i| m.item(i).label == label).unwrap_or_else(|| panic!("no item {label}"))
}

/// The labels of the children of `label` (None: the roots), in order.
fn kids(t: &Test, tree: NodeId, label: Option<&str>) -> Vec<String> {
    let m = t.app.tree_model(tree).unwrap();
    let parent = label.map(|l| id(t, tree, l));
    m.children_of(parent).iter().map(|&i| m.item(i).label.clone()).collect()
}

fn order(t: &Test, column: &str) -> String {
    t.ui.get(t.by_id(column), "order").unwrap().as_str().unwrap().to_string()
}

fn click(t: &mut Test, column: &str) -> Vec<renderfi::Action> {
    let at = t.at(column);
    t.click(at).0
}

/// The header shows the three columns side by side inside the view, and
/// every row on screen (folders and files) has three cells, each under
/// its column.
fn check_columns(t: &Test, tree: NodeId) {
    let cols = [t.by_id("c-name"), t.by_id("c-sync"), t.by_id("c-size")];
    let view = t.rect_of(tree);
    let header = t.ui.context().node(cols[0]).unwrap().parent.unwrap();
    let mut right = view.x;
    for (c, title) in cols.iter().zip(["Name", "Sync", "Size"]) {
        let r = t.rect_of(*c);
        assert!(r.width > 20.0 && r.x >= right - 0.5 && r.x + r.width <= view.x + view.width + 0.5, "{title}: {r:?} in {view:?}");
        assert_eq!(t.ui.text_content(*c).trim(), title);
        right = r.x + r.width;
    }
    assert_eq!((t.rect_of(cols[1]).width, t.rect_of(cols[2]).width), (40.0, 96.0));
    assert!(t.rect_of(header).height > 0.0);
    let m = t.app.tree_model(tree).unwrap();
    let on_screen: Vec<ItemId> = t.app.tree_visible(tree).into_iter().filter(|&i| t.app.tree_row(tree, i).is_some()).collect();
    assert!(on_screen.iter().any(|&i| &*m.item(i).kind == "folder") && on_screen.iter().any(|&i| m.item(i).kind.is_empty()), "folder and file rows");
    for item in on_screen {
        let label = &m.item(item).label;
        let row = t.app.tree_row(tree, item).unwrap();
        let cells = t.ui.context().node(row).unwrap().children.clone();
        assert_eq!(cells.len(), 3, "{label}");
        for (cell, col) in cells.iter().zip(cols) {
            let (a, b) = (t.rect_of(*cell), t.rect_of(col));
            assert!((a.x - b.x).abs() < 0.5 && (a.width - b.width).abs() < 0.5, "{label}: cell {a:?} under column {b:?}");
        }
    }
}

#[test]
fn every_column_shows_with_its_header_and_cells() {
    let (t, tree, _) = files();
    check_columns(&t, tree);
    // the size text shows in the Size column
    let row = t.app.tree_row(tree, id(&t, tree, "main.rs")).unwrap();
    let size_cell = t.ui.context().node(row).unwrap().children[2];
    assert_eq!(t.ui.text_content(size_cell).trim(), "12 kB");
}

#[test]
fn name_sorts_up_and_down_at_every_click() {
    let (mut t, tree, _) = files();
    let up = ["a.rs", "file 1.txt", "file 2.txt"];
    let down = ["view.rs", "main.rs", "lib.rs"];
    for click_no in 0..5 {
        let actions = click(&mut t, "c-name");
        let descending = click_no % 2 == 1;
        assert_eq!(Test::names(&actions), ["sort/sort"], "click {click_no}");
        assert_eq!(t.app.tree_event(tree), Some(&TreeEvent::Sort { column: 0, key: "label".into(), descending }));
        assert_eq!(order(&t, "c-name"), if descending { "desc" } else { "asc" });
        let src = kids(&t, tree, Some("src"));
        // natural order: "file 2" before "file 10"
        if descending {
            assert_eq!(&src[..3], down);
            assert_eq!(kids(&t, tree, Some("project")), ["src", "docs", "README.md", "logo.svg"], "folders first, both ways");
        } else {
            assert_eq!(&src[..3], up);
            assert_eq!(src[src.len() - 3..], ["lib.rs", "main.rs", "view.rs"]);
            assert_eq!(kids(&t, tree, Some("project")), ["docs", "src", "logo.svg", "README.md"]);
        }
        // the visible rows follow the model
        let m = t.app.tree_model(tree).unwrap();
        let shown: Vec<&str> = t.app.tree_visible(tree).iter().take(3).map(|&i| m.item(i).label.as_str()).collect();
        assert_eq!(shown, if descending { ["project", "src", "view.rs"] } else { ["Network", "project", "docs"] });
        check_columns(&t, tree);
    }
}

#[test]
fn size_sorts_as_numbers_both_ways() {
    let (mut t, tree, _) = files();
    click(&mut t, "c-size");
    assert_eq!(order(&t, "c-size"), "asc");
    assert_eq!(order(&t, "c-name"), "");
    assert_eq!(t.app.tree_event(tree), Some(&TreeEvent::Sort { column: 2, key: "bytes".into(), descending: false }));
    // 4 kB, 12 kB, 96 kB, 101 kB ... 112 kB, 1.2 MB: not as text
    let src = kids(&t, tree, Some("src"));
    assert_eq!(&src[..4], ["a.rs", "main.rs", "lib.rs", "file 1.txt"]);
    assert_eq!(src.last().unwrap(), "view.rs");
    assert_eq!(kids(&t, tree, Some("project")), ["src", "docs", "README.md", "logo.svg"], "folders (no size) first, files by size");
    click(&mut t, "c-size");
    assert_eq!(order(&t, "c-size"), "desc");
    let src = kids(&t, tree, Some("src"));
    assert_eq!(&src[..2], ["view.rs", "file 12.txt"]);
    assert_eq!(src[src.len() - 3..], ["lib.rs", "main.rs", "a.rs"]);
    assert_eq!(kids(&t, tree, Some("project")), ["src", "docs", "logo.svg", "README.md"]);
    // the shown size text is in the right rows
    let row = t.app.tree_row(tree, id(&t, tree, "view.rs")).unwrap();
    assert_eq!(t.ui.text_content(t.ui.context().node(row).unwrap().children[2]).trim(), "1.2 MB");
}

#[test]
fn folders_first_is_a_choice() {
    let (mut t, tree, _) = files();
    t.ui.set(tree, "folders-first", false).unwrap();
    t.update();
    click(&mut t, "c-name");
    assert_eq!(kids(&t, tree, Some("project")), ["docs", "logo.svg", "README.md", "src"]);
    assert_eq!(kids(&t, tree, None), ["Network", "project"]);
    click(&mut t, "c-name");
    assert_eq!(kids(&t, tree, Some("project")), ["src", "README.md", "logo.svg", "docs"]);
}

#[test]
fn sorting_keeps_open_items_selection_and_scroll() {
    let (mut t, tree, _) = files();
    let lib = id(&t, tree, "lib.rs");
    t.app.tree_model_mut(tree).unwrap().select_only(lib);
    t.update();
    t.ui.set_scroll_offset(tree, 0.0, 60.0);
    t.update();
    let scrolled = t.ui.scroll_offset(tree).1;
    assert!(scrolled > 0.0);
    for _ in 0..3 {
        click(&mut t, "c-size");
        let m = t.app.tree_model(tree).unwrap();
        assert!(m.item(id(&t, tree, "project")).expanded && m.item(id(&t, tree, "src")).expanded);
        assert!(!m.item(id(&t, tree, "docs")).expanded);
        assert_eq!(m.selected(), [lib]);
        assert_eq!(m.active(), Some(lib));
        assert_eq!(t.ui.scroll_offset(tree).1, scrolled, "the view stays where it was");
        assert_eq!(t.app.tree_visible(tree).len(), 22);
    }
}

#[test]
fn the_order_holds_for_items_that_come_later() {
    let (mut t, tree, _) = files();
    click(&mut t, "c-name");
    click(&mut t, "c-name");
    assert_eq!(order(&t, "c-name"), "desc");
    // a lazy folder loads: its children go to their place
    let docs = id(&t, tree, "docs");
    let m = t.app.tree_model_mut(tree).unwrap();
    for (name, kb) in [("a.md", 1), ("c.md", 3), ("b.md", 2)] {
        file(m, docs, name, kb);
    }
    folder(m, Some(docs), "old");
    m.set_loaded(docs);
    m.set_expanded(docs, true);
    t.update();
    assert_eq!(kids(&t, tree, Some("docs")), ["old", "c.md", "b.md", "a.md"]);
    // a new root, and a field the app changes
    let m = t.app.tree_model_mut(tree).unwrap();
    m.add(None, "Zeta");
    t.update();
    assert_eq!(kids(&t, tree, None), ["project", "Network", "Zeta"]);
    click(&mut t, "c-size");
    let a = id(&t, tree, "a.md");
    t.app.tree_model_mut(tree).unwrap().set_field(a, "bytes", 9_000_000);
    t.update();
    assert_eq!(kids(&t, tree, Some("docs")), ["old", "b.md", "c.md", "a.md"]);
    // the app's own order replaces the view's; the arrow stays
    t.app.tree_model_mut(tree).unwrap().sort_by(|a, b| b.label.len().cmp(&a.label.len()));
    t.update();
    t.app.tree_model_mut(tree).unwrap().add(None, "Alpha 1");
    t.update();
    assert_eq!(kids(&t, tree, None), ["project", "Network", "Zeta", "Alpha 1"], "not sorted: the app's order");
    assert_eq!(order(&t, "c-size"), "asc");
    // the app sets an order: the arrows follow
    t.app.tree_model_mut(tree).unwrap().set_sort(Some(TreeSort { descending: true, ..TreeSort::by("label") }));
    t.update();
    assert_eq!((order(&t, "c-name").as_str(), order(&t, "c-size").as_str()), ("desc", ""));
    t.app.tree_model_mut(tree).unwrap().set_sort(None);
    t.update();
    assert_eq!(order(&t, "c-name"), "");
}

#[test]
fn an_order_in_markup_sorts_a_new_model() {
    let markup = FILES.replace(r#"sort="bytes">"#, r#"sort="bytes" order="desc">"#);
    let mut t = Test::open(&markup);
    let tree = t.by_id("tree");
    let mut m = TreeModel::new();
    let root = folder(&mut m, None, "root");
    m.set_expanded(root, true);
    for (name, kb) in [("small", 1), ("big", 900), ("mid", 50)] {
        file(&mut m, root, name, kb);
    }
    t.app.set_tree_model(&mut t.ui, tree, m).unwrap();
    t.update();
    assert_eq!(kids(&t, tree, Some("root")), ["big", "mid", "small"]);
    assert_eq!(t.app.tree_model(tree).unwrap().sorting().map(|s| (&*s.key, s.descending)), Some(("bytes", true)));
    assert_eq!(t.ui.get(tree, "folders-first").unwrap(), Value::Bool(true));
}
