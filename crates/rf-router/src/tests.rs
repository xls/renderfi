//! The router against a real `Ui`: no window, no network.

use super::*;
use renderfi::{AssetSource, Modifiers};
use std::borrow::Cow;
use std::cell::RefCell;
use std::rc::Rc;

// region: router-markup
/// The route table of a small app: a layout with links, nested routes with
/// an outlet, a redirect, a file that loads at the first visit and a page
/// for every other path.
const APP: &str = r##"
<box id="app" style="flex-direction: column">
  <component name="user-page" scoped props="id">
    <text class="title" role="heading">User {id}</text>
    <outlet/>
  </component>
  <box id="nav" style="flex-direction: row; gap: 8">
    <nav-link id="to-home" to="/">Home</nav-link>
    <nav-link id="to-users" to="/users">Users</nav-link>
    <nav-link id="to-ann" to="/users/ann?tab=posts">Ann</nav-link>
  </box>
  <routes id="pages">
    <route path="/" title="Home">
      <text id="home" role="heading">Home</text>
    </route>
    <route path="/users" title="Users">
      <box id="users-layout" style="flex-direction: row">
        <box id="list" style="height: 100; overflow: scroll; flex-direction: column">
          <box style="height: 1000; flex-shrink: 0"/>
        </box>
        <outlet id="detail"/>
      </box>
      <route index>
        <text id="pick">Pick a user</text>
      </route>
      <route path=":id" component="user-page" title="A user">
        <route path="posts/*">
          <text id="posts" text={route.params.splat}/>
        </route>
      </route>
    </route>
    <route path="/people/:id" redirect="/users/:id"/>
    <route path="/settings" src="pages/settings.rfml"/>
    <route path="*">
      <text id="not-found" text={route.path}/>
    </route>
  </routes>
</box>"##;
// endregion

/// Files from memory.
struct Files(Vec<(&'static str, &'static str)>);

impl AssetSource for Files {
    fn read(&self, path: &str) -> Option<Cow<'_, [u8]>> {
        self.0.iter().find(|(p, _)| *p == path).map(|(_, t)| Cow::Borrowed(t.as_bytes()))
    }
}

fn app() -> (Ui, Router) {
    let mut ui = Ui::new();
    register(&mut ui).unwrap();
    ui.set_assets(Files(vec![("pages/settings.rfml", r#"<box id="settings"><text>Settings</text></box>"#)]));
    let root = ui.load_markup(APP).unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    let router = Router::new();
    (ui, router)
}

fn exists(ui: &Ui, id: &str) -> bool {
    ui.find(id).is_some()
}

fn text_of(ui: &Ui, id: &str) -> String {
    ui.get(ui.find(id).unwrap(), "text").unwrap().as_str().unwrap_or_default().to_string()
}

fn data(ui: &Ui, path: &str) -> String {
    match ui.data(path) {
        Some(Value::String(s)) => s.to_string(),
        Some(v) => format!("{v:?}"),
        None => String::new(),
    }
}

fn click(ui: &Ui, id: &str) -> Action {
    let node = ui.find(id).unwrap();
    let name = ui.get(node, "on-click").unwrap().as_str().unwrap_or(LINK_ACTION).to_string();
    Action { name: name.into(), event: "click", node, target: node, ..Default::default() }
}

#[test]
fn a_table_in_markup_with_nesting_params_and_not_found() {
    let (mut ui, mut router) = app();
    assert!(router.start(&mut ui, "/"));
    assert_eq!(router.table().len(), 8);
    // the <route> elements left the tree; the page shows in <routes>
    assert!(exists(&ui, "home") && !exists(&ui, "pick"));
    assert_eq!(ui.context().node(ui.find("pages").unwrap()).unwrap().children.len(), 1);
    assert_eq!(router.title(), "Home");

    // an index route inside a layout with an outlet
    assert!(router.navigate(&mut ui, "/users"));
    assert!(!exists(&ui, "home") && exists(&ui, "users-layout") && exists(&ui, "pick"));
    let detail = ui.find("detail").unwrap();
    assert!(ui.context().tree().is_ancestor(detail, ui.find("pick").unwrap()));

    // a param: the component gets it as a prop, markup as route.params.id
    let layout = ui.find("users-layout").unwrap();
    assert!(router.navigate(&mut ui, "ann"));
    assert_eq!(router.location().path, "/users/ann");
    assert_eq!(router.param("id"), Some("ann"));
    assert_eq!(router.pattern(), "/users/:id");
    assert_eq!(data(&ui, "route.params.id"), "ann");
    let title = ui.select("user-page .title").unwrap()[0];
    assert_eq!(ui.shown_text(title), "User ann");
    // the layout stayed: its nodes are the same
    assert_eq!(ui.find("users-layout"), Some(layout));

    // a splat in a nested route, bound in markup
    assert!(router.navigate(&mut ui, "/users/ann/posts/2024/05?sort=new"));
    assert_eq!(text_of(&ui, "posts"), "2024/05");
    assert_eq!(router.query("sort").as_deref(), Some("new"));
    assert_eq!(data(&ui, "route.query.sort"), "new");

    // not found: the `*` route, which shows the path
    assert!(router.navigate(&mut ui, "/nothing/here"));
    assert_eq!(text_of(&ui, "not-found"), "/nothing/here");
    assert!(!exists(&ui, "users-layout"));
    // the params and query of the last page are cleared
    assert_eq!(data(&ui, "route.params.id"), "");
    assert_eq!(data(&ui, "route.query.sort"), "");
    let navs = router.take_navigations();
    assert_eq!(navs.len(), 5);
    assert_eq!(navs.last().unwrap().pattern, "/*");
}

#[test]
fn redirects_replace_the_entry_and_a_table_without_a_match_shows_nothing() {
    let (mut ui, mut router) = app();
    router.start(&mut ui, "/");
    router.navigate(&mut ui, "/people/bo#bio");
    assert_eq!(router.location().href(), "/users/bo#bio");
    assert_eq!(router.history().len(), 2);
    assert_eq!(router.history().entries()[1].location.path, "/users/bo");

    // a table in code without a `*` route
    let mut ui2 = Ui::new();
    register(&mut ui2).unwrap();
    let root = ui2.load_markup(r#"<box><routes id="r"/></box>"#).unwrap();
    ui2.set_root(root).unwrap();
    let mut r = Router::with_table(RouteTable::from_routes([Route::new("/").component("nothing-like-this")]));
    assert!(!r.start(&mut ui2, "/x"));
    assert!(r.current().is_none());
    assert_eq!(data(&ui2, "route.found"), "Bool(false)");
}

#[test]
fn links_navigate_and_show_which_page_is_active() {
    let (mut ui, mut router) = app();
    router.start(&mut ui, "/");
    let active = |ui: &Ui, id: &str| ui.has_class(ui.find(id).unwrap(), "active");
    assert!(active(&ui, "to-home") && !active(&ui, "to-users"));
    let a = click(&ui, "to-ann");
    assert!(router.handle(&mut ui, &a));
    assert_eq!(router.location().href(), "/users/ann?tab=posts");
    // `/users` is active below its path too; `/` only on its own
    assert!(active(&ui, "to-users") && active(&ui, "to-ann") && !active(&ui, "to-home"));
    assert_eq!(ui.get(ui.find("to-ann").unwrap(), "aria-current").unwrap().as_str(), Some("page"));
    // Ctrl+click is for a new window: not the router's
    let mut a = click(&ui, "to-home");
    a.mods = Modifiers { ctrl: true, ..Default::default() };
    assert!(!router.handle(&mut ui, &a));
    // actions that any node can send
    let back = Action { name: "router:back".into(), event: "click", ..Default::default() };
    assert!(router.handle(&mut ui, &back));
    assert_eq!(router.location().path, "/");
    let go = Action { name: "navigate:/users/bo".into(), event: "click", ..Default::default() };
    assert!(router.handle(&mut ui, &go));
    assert_eq!(router.param("id"), Some("bo"));
    // other actions are the app's
    let other = Action { name: "save".into(), event: "click", ..Default::default() };
    assert!(!router.handle(&mut ui, &other));
}

#[test]
fn html_links_navigate_inside_the_app_only() {
    let mut ui = Ui::new();
    register(&mut ui).unwrap();
    let root = ui
        .load_markup(
            r#"<link rel="preset" href="html"><div>
                 <a id="in" href="/about">About</a>
                 <a id="out" href="https://example.com/">Away</a>
                 <a id="blank" href="/x" target="_blank">New window</a>
                 <routes><route path="/about"><p id="about">About us</p></route><route path="*"><p>Other</p></route></routes>
               </div>"#,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    let mut router = Router::new();
    router.start(&mut ui, "/");
    let link = |ui: &Ui, id: &str| {
        let node = ui.find(id).unwrap();
        Action { name: "link".into(), event: "click", node, payload: ui.get(node, "href").unwrap(), ..Default::default() }
    };
    let (out, blank, inside) = (link(&ui, "out"), link(&ui, "blank"), link(&ui, "in"));
    assert!(!router.handle(&mut ui, &out));
    assert!(!router.handle(&mut ui, &blank));
    assert!(router.handle(&mut ui, &inside));
    assert!(exists(&ui, "about"));
    assert!(ui.has_class(ui.find("in").unwrap(), "active"));
}

#[test]
fn back_and_forward_bring_back_scroll_places_and_focus() {
    let (mut ui, mut router) = app();
    router.start(&mut ui, "/users");
    ui.update(400.0, 300.0);
    let list = ui.find("list").unwrap();
    ui.set_scroll_offset(list, 0.0, 250.0);
    assert_eq!(ui.scroll_offset(list), (0.0, 250.0));
    let ann = ui.find("to-ann").unwrap();
    ui.focus(Some(ann));
    // a new page: the layout stays, so does its list
    router.navigate(&mut ui, "/users/ann");
    assert_eq!(ui.scroll_offset(ui.find("list").unwrap()), (0.0, 250.0));
    // the focus went into the new page: its heading
    let heading = ui.select("user-page .title").unwrap()[0];
    assert_eq!(ui.focused(), Some(heading));
    // another page: everything goes
    router.navigate(&mut ui, "/");
    assert!(!exists(&ui, "list"));
    assert_eq!(ui.focused(), ui.find("home"));
    // back: the page is built again with its scroll place and its focus
    assert!(router.input(&mut ui, &Input::Key { key: Key::Left, pressed: true, mods: Modifiers { alt: true, ..Default::default() } }));
    assert_eq!(router.location().path, "/users/ann");
    let list = ui.find("list").unwrap();
    assert_eq!(ui.scroll_offset(list), (0.0, 250.0));
    assert_eq!(ui.focused(), Some(ui.select("user-page .title").unwrap()[0]));
    // the mouse's back button
    assert!(router.input(&mut ui, &Input::PointerDown { x: 0.0, y: 0.0, button: PointerButton::Other(8), mods: Modifiers::default() }));
    assert_eq!(router.location().path, "/users");
    assert!(router.can_go_forward());
    assert_eq!(data(&ui, "route.can-forward"), "Bool(true)");
    // forward with Alt+Right
    router.input(&mut ui, &Input::Key { key: Key::Right, pressed: true, mods: Modifiers { alt: true, ..Default::default() } });
    assert_eq!(router.location().path, "/users/ann");
    router.forward(&mut ui);
    assert_eq!(router.location().path, "/");
    assert!(!router.forward(&mut ui));
    // other keys are the app's
    assert!(!router.input(&mut ui, &Input::Key { key: Key::Left, pressed: true, mods: Modifiers::default() }));
    let kinds: Vec<NavKind> = router.take_navigations().iter().map(|n| n.kind).collect();
    assert_eq!(kinds, [NavKind::Replace, NavKind::Push, NavKind::Push, NavKind::Pop, NavKind::Pop, NavKind::Pop, NavKind::Pop]);
}

#[test]
fn a_new_page_starts_at_the_top_or_at_its_hash() {
    let mut ui = Ui::new();
    register(&mut ui).unwrap();
    let root = ui
        .load_markup(
            r#"<box id="page" style="height: 200; overflow: scroll; flex-direction: column">
                 <routes>
                   <route path="/a"><box style="height: 900"/><text id="end">End</text></route>
                   <route path="/b"><box style="height: 900"/></route>
                 </routes>
               </box>"#,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    ui.update(300.0, 200.0);
    let mut router = Router::new();
    router.start(&mut ui, "/a");
    let page = ui.find("page").unwrap();
    ui.set_scroll_offset(page, 0.0, 300.0);
    router.navigate(&mut ui, "/b");
    assert_eq!(ui.scroll_offset(page), (0.0, 0.0));
    router.back(&mut ui);
    assert_eq!(ui.scroll_offset(page), (0.0, 300.0));
    // a hash: the node with that id is the target and comes into view
    router.navigate(&mut ui, "/a#end");
    let end = ui.find("end").unwrap();
    assert_eq!(ui.target(), Some(end));
    assert!(ui.scroll_offset(page).1 > 600.0, "{:?}", ui.scroll_offset(page));
}

#[test]
fn work_of_a_route_stops_when_the_user_leaves_it() {
    let (mut ui, mut router) = app();
    router.start(&mut ui, "/users/ann");
    let layout_token = router.signal_at(0).unwrap();
    let page = router.signal();
    let node_scope = ui.scope(router.content(1)[0]);
    // other params: the page's work is old, the layout's is not
    router.navigate(&mut ui, "/users/bo");
    assert_eq!(page.reason(), Some(CancelReason::Gone));
    assert!(!layout_token.is_cancelled());
    // the component stayed (its prop changed), so its scope did too
    assert!(!node_scope.is_cancelled());
    let title = ui.select("user-page .title").unwrap()[0];
    assert_eq!(ui.shown_text(title), "User bo");
    // another route: all of it goes, and the scopes of its nodes
    router.navigate(&mut ui, "/");
    assert!(layout_token.is_cancelled() && node_scope.is_cancelled());
    assert!(!router.signal().is_cancelled());
}

#[test]
fn a_file_route_loads_at_the_first_visit() {
    let (mut ui, mut router) = app();
    router.start(&mut ui, "/");
    assert!(!exists(&ui, "settings"));
    router.navigate(&mut ui, "/settings");
    assert!(exists(&ui, "settings"), "{}", ui.dump_tree());
    router.navigate(&mut ui, "/");
    assert!(!exists(&ui, "settings"));
}

#[test]
fn deep_links_from_arguments_and_the_os() {
    let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert_eq!(start_url(args(&["app", "--url=/users/3"]), "myapp").as_deref(), Some("/users/3"));
    assert_eq!(start_url(args(&["app", "--url", "myapp://users/3?tab=a"]), "myapp").as_deref(), Some("/users/3?tab=a"));
    assert_eq!(start_url(args(&["app", "myapp:/settings"]), "myapp").as_deref(), Some("/settings"));
    assert_eq!(start_url(args(&["app", "other://x", "--verbose"]), "myapp"), None);
    assert_eq!(start_url(args(&["app"]), "myapp"), None);
    let (mut ui, mut router) = app();
    router.start(&mut ui, &start_url(args(&["app", "myapp://users/zoe"]), "myapp").unwrap());
    assert_eq!(router.param("id"), Some("zoe"));
    // the OS opens a link of the app while it runs
    assert!(router.open_url(&mut ui, "myapp://users/kim", "myapp"));
    assert_eq!(router.param("id"), Some("kim"));
    assert!(!router.open_url(&mut ui, "https://example.com", "myapp"));
}

/// A browser's history for the test: what the router asked of it.
#[derive(Default)]
struct FakeBrowser {
    log: Vec<String>,
}

struct Host(Rc<RefCell<FakeBrowser>>);

impl HistoryHost for Host {
    fn push(&mut self, url: &str, index: usize, replace: bool) {
        self.0.borrow_mut().log.push(format!("{} {index} {url}", if replace { "replace" } else { "push" }));
    }
    fn go(&mut self, delta: i32) {
        self.0.borrow_mut().log.push(format!("go {delta}"));
    }
}

#[test]
fn a_browser_history_is_told_and_answers_back_and_forward() {
    let (mut ui, mut router) = app();
    let browser = Rc::new(RefCell::new(FakeBrowser::default()));
    router.set_host(Box::new(Host(browser.clone())));
    router.start(&mut ui, "/");
    router.navigate(&mut ui, "/users");
    router.navigate(&mut ui, "/people/ann");
    assert_eq!(browser.borrow().log, ["replace 0 /", "push 1 /users", "push 2 /users/ann"]);
    // back asks the browser; nothing moves until its popstate
    assert!(router.back(&mut ui));
    assert_eq!(router.location().path, "/users/ann");
    assert_eq!(browser.borrow().log.last().unwrap(), "go -1");
    router.popstate(&mut ui, 1, "/users");
    assert_eq!(router.location().path, "/users");
    assert!(exists(&ui, "pick"));
    // the user typed a URL or came from another page: an entry the router
    // did not make
    router.popstate(&mut ui, 5, "/users/kim");
    assert_eq!(router.param("id"), Some("kim"));
    assert_eq!(router.history().index(), 5);
    // a popstate to a redirect: the browser's entry is replaced
    router.popstate(&mut ui, 2, "/people/bo");
    assert_eq!(browser.borrow().log.last().unwrap(), "replace 2 /users/bo");
}

/// The `<route>` nodes leave the tree but stay in the `Ui` while the
/// router holds them. `close` destroys them with the page it showed, so a
/// screen with a router that is built again and again leaves no nodes
/// behind.
#[test]
fn close_destroys_the_route_nodes() {
    let (mut ui, mut router) = app();
    let pages = ui.find("pages").unwrap();
    assert!(router.start(&mut ui, "/"));
    router.close(&mut ui);
    assert!(!exists(&ui, "home"));
    ui.update(400.0, 300.0);
    let nodes = ui.context().tree().len();
    let markup = r#"<route path="/"><text id="r-home">Home</text></route><route path="/a"><text>A</text><route path="b"><text>B</text></route></route><route path="/c" redirect="/"/>"#;
    for round in 0..3 {
        // a new table in markup, as when the screen is built again
        let table = ui.load_markup(&format!(r#"<box>{markup}</box>"#)).unwrap();
        for r in ui.context().node(table).unwrap().children.clone() {
            ui.append_child(pages, r).unwrap();
        }
        ui.destroy(table).unwrap();
        let mut router = Router::new();
        router.set_routes_node(pages);
        assert!(router.start(&mut ui, "/"));
        assert_eq!(router.table().len(), 4);
        assert!(exists(&ui, "r-home"));
        router.close(&mut ui);
        assert!(!exists(&ui, "r-home"));
        ui.update(400.0, 300.0);
        assert_eq!(ui.context().tree().len(), nodes, "round {round}: nodes were left behind");
    }
}
