//! Routes and history for renderfi apps: what React Router and the web's
//! History API give a web app.
//!
//! - **A route table in markup**: `<routes>` with `<route path="/users/:id">`,
//!   nested routes, index routes, an `<outlet/>` where a child route shows,
//!   redirects (`redirect="/users/:id"`) and a not-found route (`path="*"`).
//!   A route shows a component (`component="user-page"`), the markup inside
//!   the `<route>` element, or a file that is loaded at the first visit
//!   (`src="pages/settings.rfml"`).
//! - **Params and the query in markup**: data paths `route.params.id`,
//!   `route.query.tab`, `route.path` ... (`<text text={route.params.id}/>`).
//! - **Links**: `<nav-link to="/users/3">` (and `<a href>` of the HTML
//!   preset) navigate without a reload; the link of the current page gets
//!   the class `active` and `aria-current="page"` (React Router's
//!   `NavLink`). Any node can navigate with `on-click="navigate:/settings"`,
//!   `on-click="router:back"` or `on-click="router:forward"`.
//! - **History**: back and forward with Alt+Left and Alt+Right (Cmd+[ and
//!   Cmd+] on macOS), the mouse's back and forward buttons. Each entry
//!   keeps the scroll places and the focused node, and they come back with
//!   the entry. A new page starts at the top (or at its `#hash`) and moves
//!   the focus into the new content.
//! - **Deep links**: [`start_url`] reads the start URL from the program's
//!   arguments, [`Router::open_url`] takes a URL of the app's own scheme
//!   (the OS's `AppEvent::OpenUrls`). On the web the router uses the
//!   browser's History API and the real URL (`Router::browser`).
//! - **Work that belongs to a route stops with it**: [`Router::signal`] is
//!   a cancel token that ends when the user leaves the route (give it to
//!   `rf_net::Request::signal` or `UiExecutor::spawn_in`).
//!
//! The UI never calls the app: the router reads the actions and the input
//! the app gives it, changes the UI, and tells the app what happened
//! ([`Router::take_navigations`]).
//!
//! ```
//! use renderfi::Ui;
//! use rf_router::Router;
//! let mut ui = Ui::new();
//! rf_router::register(&mut ui).unwrap();
//! let root = ui.load_markup(r#"<box>
//!   <nav-link id="home" to="/">Home</nav-link>
//!   <routes>
//!     <route path="/"><text>Start</text></route>
//!     <route path="/users/:id"><text id="name" text={route.params.id}/></route>
//!   </routes>
//! </box>"#).unwrap();
//! ui.set_root(root).unwrap();
//! let mut router = Router::new();
//! router.start(&mut ui, "/users/7");
//! assert_eq!(router.param("id"), Some("7"));
//! ui.update(300.0, 200.0); // bound properties take their values at the update
//! assert_eq!(ui.get(ui.find("name").unwrap(), "text").unwrap().as_str(), Some("7"));
//! router.navigate(&mut ui, "/");
//! router.back(&mut ui);
//! assert_eq!(router.location().path, "/users/7");
//! ```

mod history;
pub mod path;
mod table;
#[cfg(target_arch = "wasm32")]
pub mod web;

pub use history::{Entry, History};
pub use path::{Location, Pattern};
pub use table::{Content, Def, Match, Route, RouteTable};

use renderfi::native::prop;
use renderfi::{Action, CancelReason, CancelToken, Error, Input, Key, Kind, NodeId, PointerButton, ScrollIntoView, Ui, Value};

/// The node types: `routes`, `route`, `outlet` and `nav-link`. Call it
/// once, before loading markup that uses them. A second call does nothing.
pub fn register(ui: &mut Ui) -> Result<(), Error> {
    if type_id(ui, "routes").is_some() {
        return Ok(());
    }
    let column = [("flex-direction", Value::from("column")), ("flex-grow", Value::from("1"))];
    let ctx = ui.context_mut();
    ctx.add_type("routes", "box", "The route table and the place where the matched top route shows. Its <route> children are read by rf-router's Router and taken out of the tree.", &column, Vec::new())?;
    ctx.add_type("outlet", "box", "Where the matched child route of the route around it shows (React Router's <Outlet/>).", &column, Vec::new())?;
    let route = ctx.add_type(
        "route",
        "box",
        "One route of a <routes> table. Its markup (not the nested <route> elements) is a template, built when the route shows.",
        &[("display", Value::from("none"))],
        vec![
            prop("path", Kind::String, "").with_doc("The pattern, relative to the parent route: '/', 'users', ':id', ':lang?', '*'. Empty: a layout route without a path."),
            prop("index", Kind::Bool, false).with_doc("An index route: it shows when the parent's path is matched exactly."),
            prop("component", Kind::String, "").with_doc("The component this route shows. Its props with the names of params get their values."),
            prop("src", Kind::String, "").with_doc("A markup file (or URL) the route shows, loaded at the first visit and not before."),
            prop("redirect", Kind::String, "").with_doc("Go there instead (the entry is replaced). ':name' parts are filled from the match."),
            prop("title", Kind::String, "").with_doc("The page title: the data path route.title."),
        ],
    )?;
    ctx.add_type(
        "nav-link",
        "box",
        "A link inside the app (React Router's <Link> and <NavLink>): a click navigates to 'to'. The link of the current page has the class 'active' and aria-current='page'.",
        &[("on-click", Value::from(LINK_ACTION)), ("role", Value::from("link")), ("focusable", Value::Bool(true)), ("cursor", Value::from("pointer"))],
        vec![
            prop("to", Kind::String, "").with_doc("Where the link goes: '/users/3', '../list', '?page=2', '#part'."),
            prop("replace", Kind::Bool, false).with_doc("Replace the current entry instead of adding one."),
            prop("end", Kind::Bool, false).with_doc("Active only on its own path, not on the paths below it."),
        ],
    )?;
    ui.add_template_type(route);
    Ok(())
}

/// The action of `<nav-link>`.
pub const LINK_ACTION: &str = "router:link";

/// How the app got to a page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavKind {
    /// A new entry (a link, `navigate`).
    Push,
    /// The current entry was changed (`replace`, a redirect, the start).
    Replace,
    /// Back, forward or `go`.
    Pop,
}

/// What happened at a navigation ([`Router::take_navigations`]): load the
/// data of the new page here.
#[derive(Clone, Debug, PartialEq)]
pub struct Navigation {
    pub from: Option<Location>,
    pub to: Location,
    pub kind: NavKind,
    /// The full pattern of the route (`/users/:id`); empty when no route
    /// matched.
    pub pattern: String,
    pub params: Vec<(String, String)>,
    /// False when no route matched (and there is no `*` route).
    pub found: bool,
}

/// A browser's history (or a test's): the router tells it about new
/// entries and asks it to move. With a host, back and forward wait for the
/// host's answer ([`Router::popstate`]); without one the router moves at
/// once.
pub trait HistoryHost {
    /// `history.pushState({ index }, "", url)`, or `replaceState`.
    fn push(&mut self, url: &str, index: usize, replace: bool);
    /// `history.go(delta)`.
    fn go(&mut self, delta: i32);
}

/// A route on the screen.
struct Mounted {
    route: usize,
    outlet: NodeId,
    /// What the route built into the outlet.
    content: Vec<NodeId>,
    token: CancelToken,
    /// The params of this route's own pattern (a change renews `token`).
    params: Vec<(String, String)>,
}

/// What to do once the new page has a layout.
#[derive(Clone, Debug)]
enum Restore {
    /// A new page: to the top, or to the node of the hash.
    Top { hash: String, focus: bool },
    /// Back or forward: the places and the focus the entry kept.
    Saved { scroll: Vec<(String, f32, f32)>, focus: Option<String> },
}

/// The router of an app. See the crate docs.
pub struct Router {
    table: RouteTable,
    history: History,
    host: Option<Box<dyn HistoryHost>>,
    routes_node: Option<NodeId>,
    mounted: Vec<Mounted>,
    current: Option<Match>,
    /// The `route.params.*` and `route.query.*` paths set last time.
    data_paths: Vec<String>,
    /// The `<route>` nodes read from the markup (out of the tree): their
    /// templates are the content of the routes.
    owned: Vec<NodeId>,
    restore: Option<Restore>,
    /// Levels that wait for their outlet (content from a URL).
    pending: Option<Match>,
    navigations: Vec<Navigation>,
    /// Move the focus into a new page.
    pub focus_on_navigate: bool,
    /// The data path the router writes to (default `route`).
    data_root: String,
    started: bool,
}

impl Default for Router {
    fn default() -> Self {
        Router::new()
    }
}

impl std::fmt::Debug for Router {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.debug_struct("Router").field("location", &self.location().href()).field("routes", &self.table.len()).field("history", &self.history.len()).finish()
    }
}

impl Router {
    /// A router that reads its table from the markup at [`Router::start`].
    pub fn new() -> Router {
        Router {
            table: RouteTable::new(),
            history: History::default(),
            host: None,
            routes_node: None,
            mounted: Vec::new(),
            current: None,
            data_paths: Vec::new(),
            owned: Vec::new(),
            restore: None,
            pending: None,
            navigations: Vec::new(),
            focus_on_navigate: true,
            data_root: "route".into(),
            started: false,
        }
    }

    /// A router with a table made in code. The content shows in the first
    /// `<routes>` (or `<outlet>`) node of the UI.
    pub fn with_table(table: RouteTable) -> Router {
        Router { table, ..Router::new() }
    }

    /// Tell `host` about new entries and let it move back and forward (a
    /// browser). See [`HistoryHost`].
    pub fn set_host(&mut self, host: Box<dyn HistoryHost>) {
        self.host = Some(host);
    }

    /// The router of a web build: the browser's History API and URL. Start
    /// it with [`Router::start_browser`].
    #[cfg(target_arch = "wasm32")]
    pub fn browser() -> Router {
        let mut r = Router::new();
        r.set_host(Box::new(web::BrowserHistory));
        r
    }

    /// The web build: start at the page's URL, as the browser has it.
    #[cfg(target_arch = "wasm32")]
    pub fn start_browser(&mut self, ui: &mut Ui) -> bool {
        let (index, url) = web::location();
        self.history.set_at(index, Location::parse(&url));
        self.start(ui, &url)
    }

    /// Show the routes in this node, and read the table from its `<route>`
    /// children (instead of the first `<routes>` node of the UI).
    pub fn set_routes_node(&mut self, node: NodeId) {
        self.routes_node = Some(node);
    }

    /// The data path the router writes to, instead of `route`.
    pub fn set_data_root(&mut self, root: &str) {
        self.data_root = root.to_string();
    }

    // ---- start ---------------------------------------------------------

    /// Read the route table from the markup (when none was given in code)
    /// and show `url`: the first entry. False when no route matches.
    pub fn start(&mut self, ui: &mut Ui, url: &str) -> bool {
        if self.table.is_empty() {
            self.read_markup(ui);
        }
        if self.routes_node.is_none_or(|n| ui.context().node(n).is_none()) {
            self.routes_node = find_type(ui, None, "routes").or_else(|| find_type(ui, None, "outlet"));
        }
        self.started = true;
        let to = Location::root().resolve(url);
        let first = self.history.is_empty();
        if first {
            self.history.push(to.clone());
        }
        self.go_to(ui, to, NavKind::Replace)
    }

    /// Read the `<route>` elements of the first `<routes>` node into the
    /// table. They leave the tree (the `<routes>` node stays: the top route
    /// shows in it). Returns the number of routes.
    pub fn read_markup(&mut self, ui: &mut Ui) -> usize {
        let given = self.routes_node.filter(|&n| ui.context().node(n).is_some());
        let Some(routes) = given.or_else(|| find_type(ui, None, "routes")) else { return 0 };
        self.routes_node = Some(routes);
        let Some(route_ty) = type_id(ui, "route") else { return 0 };
        let kids: Vec<NodeId> = ui.context().node(routes).map(|n| n.children.clone()).unwrap_or_default();
        let mut list = Vec::new();
        for k in kids {
            if ui.context().node(k).is_some_and(|n| n.ty == route_ty) {
                let _ = ui.context_mut().detach(k);
                list.push(read_route(ui, k, route_ty, &mut self.owned));
            }
        }
        self.table = RouteTable::from_routes(list);
        self.table.len()
    }

    /// The router is done (its page goes away): the content it built and
    /// the `<route>` nodes it took out of the tree are destroyed, and the
    /// tokens of the routes end. Without this the route nodes stay in the
    /// `Ui` after the router is dropped.
    pub fn close(&mut self, ui: &mut Ui) {
        self.unmount_from(ui, 0);
        let owned = std::mem::take(&mut self.owned);
        if !owned.is_empty() {
            // (a table from the markup: start reads it again; a table made
            // in code stays)
            self.table = RouteTable::new();
        }
        for n in owned {
            if ui.context().node(n).is_some() {
                let _ = ui.destroy(n);
            }
        }
        self.current = None;
        self.started = false;
    }

    // ---- moving ----------------------------------------------------------

    /// Go to `href`: a new entry. A relative path is below the current
    /// path (`ann` from `/users` is `/users/ann`, `..` goes up), as React
    /// Router's `navigate(to, { relative: "path" })`. False when no route
    /// matches.
    pub fn navigate(&mut self, ui: &mut Ui, href: &str) -> bool {
        let to = self.location().resolve_route(href);
        self.go_to(ui, to, NavKind::Push)
    }

    /// Go to `href` in place of the current entry.
    pub fn replace(&mut self, ui: &mut Ui, href: &str) -> bool {
        let to = self.location().resolve_route(href);
        self.go_to(ui, to, NavKind::Replace)
    }

    pub fn back(&mut self, ui: &mut Ui) -> bool {
        self.go(ui, -1)
    }

    pub fn forward(&mut self, ui: &mut Ui) -> bool {
        self.go(ui, 1)
    }

    /// Move `delta` entries. With a host (a browser) the move happens when
    /// the host answers ([`Router::popstate`]). False when there is no such
    /// entry.
    pub fn go(&mut self, ui: &mut Ui, delta: i32) -> bool {
        let to = self.history.index() as i64 + delta as i64;
        if delta == 0 || to < 0 || to >= self.history.len() as i64 {
            return false;
        }
        if let Some(host) = &mut self.host {
            host.go(delta);
            return true;
        }
        self.save_view(ui);
        let Some(e) = self.history.go(delta) else { return false };
        let loc = e.location.clone();
        self.go_to(ui, loc, NavKind::Pop)
    }

    /// The host moved to entry `index` with this URL (a browser's
    /// `popstate`). The web build calls it from [`Router::poll`].
    pub fn popstate(&mut self, ui: &mut Ui, index: usize, url: &str) -> bool {
        self.save_view(ui);
        let loc = Location::root().resolve(url);
        self.history.set_at(index, loc.clone());
        self.go_to(ui, loc, NavKind::Pop)
    }

    /// A URL of the app's own scheme from the OS (`myapp://users/3`), or a
    /// path: go there (a new entry). Other schemes are not the app's: false.
    pub fn open_url(&mut self, ui: &mut Ui, url: &str, scheme: &str) -> bool {
        match app_path(url, scheme) {
            Some(p) => self.navigate(ui, &p),
            None => false,
        }
    }

    /// Navigate for a link, a back or forward action. True when the action
    /// was the router's (the app need not look at it).
    ///
    /// - `<nav-link to>` (`router:link`), `<a href>` of the HTML preset
    ///   (`link`) with a path in the app. A link with `target="_blank"`, a
    ///   URL with a scheme (`https:`, `mailto:`) or a click with Ctrl, Cmd
    ///   or Shift is not the router's: open it yourself (`rfOpenUrl`).
    /// - `navigate:<href>`, `router:back`, `router:forward` on any node.
    pub fn handle(&mut self, ui: &mut Ui, action: &Action) -> bool {
        if action.event != "click" && action.event != "tap" {
            return false;
        }
        let name = &*action.name;
        let text = |ui: &Ui, prop: &str| ui.get(action.node, prop).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
        let new_window = action.mods.ctrl || action.mods.logo || action.mods.shift;
        match name {
            LINK_ACTION | "link" => {
                let href = if name == LINK_ACTION {
                    text(ui, "to")
                } else {
                    action.payload.as_str().map(str::to_string).unwrap_or_else(|| text(ui, "href"))
                };
                if new_window || text(ui, "target") == "_blank" || has_scheme(&href) || href.starts_with("//") {
                    return false;
                }
                let replace = ui.get(action.node, "replace").ok().and_then(as_bool).unwrap_or(false);
                // an <a href> follows the web's rules for relative URLs
                let here = self.location();
                let to = if name == LINK_ACTION { here.resolve_route(&href) } else { here.resolve(&href) };
                self.go_to(ui, to, if replace { NavKind::Replace } else { NavKind::Push });
                true
            }
            "router:back" => {
                self.back(ui);
                true
            }
            "router:forward" => {
                self.forward(ui);
                true
            }
            _ => match name.strip_prefix("navigate:") {
                Some(href) => {
                    self.navigate(ui, href);
                    true
                }
                None => false,
            },
        }
    }

    /// Back and forward from the keyboard and the mouse: Alt+Left and
    /// Alt+Right (Cmd+[ and Cmd+], Cmd+Left and Cmd+Right on macOS), and
    /// the mouse's buttons 8 (back) and 9 (forward). Give it each input
    /// before `ui.input`; true: it was the router's (do not pass it on).
    pub fn input(&mut self, ui: &mut Ui, input: &Input) -> bool {
        let delta = match input {
            Input::Key { key, pressed: true, mods } => {
                let only_alt = mods.alt && !mods.ctrl && !mods.logo && !mods.shift;
                let only_cmd = cfg!(target_os = "macos") && mods.logo && !mods.ctrl && !mods.alt && !mods.shift;
                match key {
                    Key::Left if only_alt || only_cmd => -1,
                    Key::Right if only_alt || only_cmd => 1,
                    Key::Char('[') if only_cmd => -1,
                    Key::Char(']') if only_cmd => 1,
                    _ => return false,
                }
            }
            Input::PointerDown { button: PointerButton::Other(8), .. } => -1,
            Input::PointerDown { button: PointerButton::Other(9), .. } => 1,
            // the release of those buttons is the router's too
            Input::PointerUp { button: PointerButton::Other(8 | 9), .. } => return true,
            _ => return false,
        };
        self.go(ui, delta);
        true
    }

    /// Once per turn of the event loop: answers of a browser's history,
    /// child routes whose outlet came later (a file from a URL), and the
    /// scroll places of a page that had no layout yet.
    pub fn poll(&mut self, ui: &mut Ui) {
        #[cfg(target_arch = "wasm32")]
        for (index, url) in web::take_popstates() {
            self.popstate(ui, index, &url);
        }
        if let Some(m) = self.pending.take() {
            self.mount(ui, &m);
            self.update_links(ui);
        }
        if self.restore.is_some() {
            self.apply_restore(ui);
        }
    }

    /// True when [`Router::poll`] has work to do.
    pub fn needs_poll(&self) -> bool {
        self.pending.is_some() || self.restore.is_some()
    }

    // ---- what the app reads ---------------------------------------------

    /// The current location (`/` before the start).
    pub fn location(&self) -> Location {
        self.history.current().map(|e| e.location.clone()).unwrap_or_else(Location::root)
    }

    /// The match of the current location; None when no route matched.
    pub fn current(&self) -> Option<&Match> {
        self.current.as_ref()
    }

    /// The params of the current route (`useParams`).
    pub fn params(&self) -> &[(String, String)] {
        self.current.as_ref().map_or(&[], |m| &m.params)
    }

    pub fn param(&self, name: &str) -> Option<&str> {
        self.params().iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    /// A value of the query (`useSearchParams().get(key)`).
    pub fn query(&self, key: &str) -> Option<String> {
        self.location().query_value(key)
    }

    /// The full pattern of the current route (`/users/:id`).
    pub fn pattern(&self) -> &str {
        self.current.as_ref().map_or("", |m| m.pattern.as_str())
    }

    /// A cancel token that ends when the user leaves the current route or
    /// its params change: give it to the requests and tasks of the page.
    pub fn signal(&self) -> CancelToken {
        match self.mounted.last() {
            Some(m) => m.token.clone(),
            None => {
                let t = CancelToken::new();
                t.cancel_with(CancelReason::Gone);
                t
            }
        }
    }

    /// The token of the route at `level` (0: the top route), for work of a
    /// layout that lives while its child routes change.
    pub fn signal_at(&self, level: usize) -> Option<CancelToken> {
        self.mounted.get(level).map(|m| m.token.clone())
    }

    /// The navigations since the last call, oldest first.
    pub fn take_navigations(&mut self) -> Vec<Navigation> {
        std::mem::take(&mut self.navigations)
    }

    pub fn history(&self) -> &History {
        &self.history
    }

    pub fn can_go_back(&self) -> bool {
        self.history.can_go_back()
    }

    pub fn can_go_forward(&self) -> bool {
        self.history.can_go_forward()
    }

    pub fn table(&self) -> &RouteTable {
        &self.table
    }

    /// The title of the current route (its `title`), or "".
    pub fn title(&self) -> &str {
        self.current.as_ref().and_then(|m| m.chain.iter().rev().find_map(|&i| self.table.def(i).route.title.as_deref())).unwrap_or("")
    }

    /// The app's state of the current entry (`history.state`).
    pub fn state(&self) -> Option<&str> {
        self.history.current().and_then(|e| e.state.as_deref())
    }

    /// Keep a state with the current entry (`replaceState(state)`): it comes
    /// back with the entry.
    pub fn set_state(&mut self, state: Option<&str>) {
        if let Some(e) = self.history.current_mut() {
            e.state = state.map(str::to_string);
        }
    }

    /// The nodes that the route at `level` built into its outlet.
    pub fn content(&self, level: usize) -> &[NodeId] {
        self.mounted.get(level).map_or(&[], |m| &m.content)
    }

    // ---- the work --------------------------------------------------------

    fn go_to(&mut self, ui: &mut Ui, to: Location, kind: NavKind) -> bool {
        let from = self.current.as_ref().map(|m| m.location.clone());
        if kind != NavKind::Pop {
            self.save_view(ui);
        }
        let m = self.table.resolve(&to);
        let loc = m.as_ref().map_or(to.clone(), |m| m.location.clone());
        let redirected = m.as_ref().is_some_and(|m| m.redirected);
        match kind {
            NavKind::Push => {
                self.history.push(loc.clone());
                self.tell_host(false);
            }
            NavKind::Replace => {
                self.history.replace(loc.clone());
                self.tell_host(true);
            }
            NavKind::Pop if redirected => {
                self.history.replace(loc.clone());
                self.tell_host(true);
            }
            NavKind::Pop => {}
        }
        let restore = match kind {
            NavKind::Pop => {
                let e = self.history.current();
                Restore::Saved { scroll: e.map(|e| e.scroll.clone()).unwrap_or_default(), focus: e.and_then(|e| e.focus.clone()) }
            }
            // the first page keeps the focus where it is
            _ => Restore::Top { hash: loc.hash.clone(), focus: self.focus_on_navigate && from.is_some() },
        };
        let found = m.is_some();
        match &m {
            Some(m) => self.mount(ui, m),
            None => self.unmount_from(ui, 0),
        }
        self.current = m.clone();
        self.set_data(ui, &loc);
        self.update_links(ui);
        self.restore = Some(restore);
        self.apply_restore(ui);
        self.navigations.push(Navigation {
            from,
            to: loc,
            kind,
            pattern: m.as_ref().map(|m| m.pattern.clone()).unwrap_or_default(),
            params: m.map(|m| m.params).unwrap_or_default(),
            found,
        });
        found
    }

    fn tell_host(&mut self, replace: bool) {
        let index = self.history.index();
        if let (Some(host), Some(e)) = (&mut self.host, self.history.current()) {
            host.push(&e.location.href(), index, replace);
        }
    }

    /// Show the routes of `m`: levels that stay keep their nodes (a change
    /// of their params renews their token), the rest is built again.
    fn mount(&mut self, ui: &mut Ui, m: &Match) {
        let own = |table: &RouteTable, route: usize| {
            let names = table.def(route).pattern.params();
            m.params.iter().filter(|(k, _)| names.contains(&k.as_str())).cloned().collect::<Vec<_>>()
        };
        let mut keep = 0;
        while keep < self.mounted.len() && keep < m.chain.len() && self.mounted[keep].route == m.chain[keep] {
            let params = own(&self.table, m.chain[keep]);
            let level = &mut self.mounted[keep];
            if level.params != params {
                level.token.cancel_with(CancelReason::Gone);
                level.token = CancelToken::new();
                level.params = params;
                // a component gets its new params
                for &n in &level.content.clone() {
                    set_param_props(ui, n, &m.params);
                }
            }
            keep += 1;
        }
        self.unmount_from(ui, keep);
        for i in keep..m.chain.len() {
            let route = m.chain[i];
            let outlet = if i == 0 {
                self.routes_node.filter(|&n| ui.context().node(n).is_some())
            } else {
                let above = &self.mounted[i - 1];
                if self.table.def(above.route).route.content == Content::None {
                    Some(above.outlet)
                } else {
                    above.content.iter().find_map(|&c| find_type(ui, Some(c), "outlet"))
                }
            };
            let Some(outlet) = outlet else {
                // the outlet is not there yet (a file from a URL): later
                self.pending = Some(m.clone());
                return;
            };
            let content = self.build(ui, route, outlet, &m.params);
            self.mounted.push(Mounted { route, outlet, content, token: CancelToken::new(), params: own(&self.table, route) });
        }
    }

    /// Take the routes from `level` down off the screen: their tokens end
    /// and their nodes are destroyed (with the scopes of those nodes).
    fn unmount_from(&mut self, ui: &mut Ui, level: usize) {
        while self.mounted.len() > level {
            let Some(m) = self.mounted.pop() else { break };
            m.token.cancel_with(CancelReason::Gone);
            for n in m.content {
                let _ = ui.destroy(n);
            }
        }
        if self.pending.is_some() && level == 0 {
            self.pending = None;
        }
    }

    /// Build the content of `route` into `outlet`.
    fn build(&mut self, ui: &mut Ui, route: usize, outlet: NodeId, params: &[(String, String)]) -> Vec<NodeId> {
        let made: Vec<NodeId> = match self.table.def(route).route.content.clone() {
            Content::None => Vec::new(),
            Content::Component(name) => match ui.add(None, &name, "") {
                Ok(n) => {
                    set_param_props(ui, n, params);
                    vec![n]
                }
                Err(e) => {
                    ui.warn(format!("route {}: {e}", self.table.def(route).pattern));
                    Vec::new()
                }
            },
            Content::Src(src) => match ui.load_markup(&format!("<include src=\"{}\"/>", attr_escape(&src))) {
                Ok(n) => vec![n],
                Err(d) => {
                    let text: Vec<String> = d.iter().map(|d| d.to_string()).collect();
                    ui.warn(format!("route {}: {src}: {}", self.table.def(route).pattern, text.join("; ")));
                    Vec::new()
                }
            },
            Content::Template(tpl) => {
                let route_ty = type_id(ui, "route");
                let mut out = Vec::new();
                for n in ui.instantiate_template(tpl, &self.data_root) {
                    // the nested <route> elements are the table, not content
                    if route_ty.is_some() && ui.context().node(n).map(|x| x.ty) == route_ty {
                        let _ = ui.destroy(n);
                    } else {
                        out.push(n);
                    }
                }
                out
            }
        };
        for &n in &made {
            let _ = ui.append_child(outlet, n);
        }
        made
    }

    /// The data paths of the location: `route.path`, `route.params.id`, ...
    fn set_data(&mut self, ui: &mut Ui, loc: &Location) {
        let root = self.data_root.clone();
        let p = |k: &str| format!("{root}.{k}");
        ui.set_data(&p("path"), loc.path.as_str());
        ui.set_data(&p("url"), loc.href());
        ui.set_data(&p("hash"), loc.hash.as_str());
        ui.set_data(&p("search"), loc.query.as_str());
        ui.set_data(&p("pattern"), self.pattern().to_string());
        ui.set_data(&p("title"), self.title().to_string());
        ui.set_data(&p("found"), self.current.is_some());
        ui.set_data(&p("can-back"), self.can_go_back());
        ui.set_data(&p("can-forward"), self.can_go_forward());
        let mut paths = Vec::new();
        for (k, v) in self.params().to_vec() {
            let k = if k == "*" { "splat".to_string() } else { k };
            if valid_name(&k) {
                let path = p(&format!("params.{k}"));
                ui.set_data(&path, v);
                paths.push(path);
            }
        }
        for (k, v) in loc.query_pairs() {
            if valid_name(&k) {
                let path = p(&format!("query.{k}"));
                if !paths.contains(&path) {
                    ui.set_data(&path, v);
                    paths.push(path);
                }
            }
        }
        // params and query keys of the last page that this one has not
        for old in std::mem::take(&mut self.data_paths) {
            if !paths.contains(&old) {
                ui.set_data(&old, "");
            }
        }
        self.data_paths = paths;
    }

    /// The class `active` and `aria-current` on the links of the current
    /// page.
    fn update_links(&self, ui: &mut Ui) {
        let here = self.location();
        let mut links: Vec<(NodeId, String)> = Vec::new();
        for n in ui.select("nav-link").unwrap_or_default() {
            let to = ui.get(n, "to").ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
            links.push((n, here.resolve_route(&to).path));
        }
        if type_id(ui, "a").is_some() {
            for n in ui.select("a").unwrap_or_default() {
                let href = ui.get(n, "href").ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
                if !href.is_empty() && !has_scheme(&href) && !href.starts_with('#') {
                    links.push((n, here.resolve(&href).path));
                }
            }
        }
        for (n, target) in links {
            let end = ui.get(n, "end").ok().and_then(as_bool).unwrap_or(false);
            let active = is_active(&here.path, &target, end);
            if active {
                let _ = ui.add_class(n, "active");
            } else if ui.has_class(n, "active") {
                let _ = ui.remove_class(n, "active");
            }
            let _ = ui.set(n, "aria-current", if active { "page" } else { "false" });
        }
    }

    // ---- scroll places and focus -----------------------------------------

    /// Keep the scroll places and the focus of the page the user leaves.
    fn save_view(&mut self, ui: &mut Ui) {
        let Some(routes) = self.routes_node.filter(|&n| ui.context().node(n).is_some()) else { return };
        let mut scroll = Vec::new();
        let mut stack = vec![routes];
        while let Some(n) = stack.pop() {
            let (x, y) = ui.scroll_offset(n);
            if x != 0.0 || y != 0.0 {
                scroll.push((place(ui, routes, n), x, y));
            }
            if let Some(node) = ui.context().node(n) {
                stack.extend(node.children.iter().copied());
            }
        }
        // the scroll containers around the routes (a page that scrolls)
        let mut up = ui.context().node(routes).and_then(|n| n.parent);
        let mut k = 1;
        while let Some(a) = up {
            let (x, y) = ui.scroll_offset(a);
            if x != 0.0 || y != 0.0 {
                scroll.push((format!("^{k}"), x, y));
            }
            up = ui.context().node(a).and_then(|n| n.parent);
            k += 1;
        }
        let focus = ui.focused().filter(|&f| f == routes || ui.context().tree().is_ancestor(routes, f)).map(|f| place(ui, routes, f));
        if let Some(e) = self.history.current_mut() {
            e.scroll = scroll;
            e.focus = focus;
        }
    }

    /// Scroll and focus as the restore says, once the page has a layout.
    fn apply_restore(&mut self, ui: &mut Ui) {
        let Some(restore) = self.restore.clone() else { return };
        let Some(routes) = self.routes_node.filter(|&n| ui.context().node(n).is_some()) else {
            self.restore = None;
            return;
        };
        if self.pending.is_some() {
            return; // the page is not complete yet
        }
        let (w, h) = ui.viewport();
        if w <= 0.0 || h <= 0.0 {
            return; // no layout yet: the next poll
        }
        // the new nodes need their boxes before they can scroll
        ui.update(w, h);
        self.restore = None;
        match restore {
            Restore::Top { hash, focus } => {
                let mut up = ui.context().node(routes).and_then(|n| n.parent);
                while let Some(a) = up {
                    if ui.scroll_offset(a) != (0.0, 0.0) {
                        ui.set_scroll_offset(a, 0.0, 0.0);
                    }
                    up = ui.context().node(a).and_then(|n| n.parent);
                }
                let target = if hash.is_empty() { None } else { ui.find(&path::decode(&hash)) };
                ui.set_target(target);
                if let Some(t) = target {
                    ui.scroll_into_view(t, ScrollIntoView::default());
                }
                if focus && let Some(f) = self.focus_target(ui) {
                    ui.focus(Some(f));
                }
            }
            Restore::Saved { scroll, focus } => {
                for (key, x, y) in scroll {
                    if let Some(n) = node_at(ui, routes, &key) {
                        ui.set_scroll_offset(n, x, y);
                    }
                }
                let f = focus.and_then(|k| node_at(ui, routes, &k)).or_else(|| if self.focus_on_navigate { self.focus_target(ui) } else { None });
                if f.is_some() {
                    ui.focus(f);
                }
            }
        }
    }

    /// Where the focus goes on a new page: a node with `autofocus` (or
    /// `data-autofocus`), else the first heading, else the page itself.
    fn focus_target(&self, ui: &Ui) -> Option<NodeId> {
        let content = self.mounted.iter().rev().find(|m| !m.content.is_empty())?.content.clone();
        let mut first_heading = None;
        let mut stack: Vec<NodeId> = content.iter().rev().copied().collect();
        while let Some(n) = stack.pop() {
            let flag = |p: &str| ui.get(n, p).ok().is_some_and(|v| as_bool(v.clone()) == Some(true) || v.as_str().is_some_and(|s| s != "false"));
            if flag("autofocus") || flag("data-autofocus") {
                return Some(n);
            }
            if first_heading.is_none() && ui.get(n, "role").ok().is_some_and(|v| ui.format_value(&v).trim_matches('"') == "heading") {
                first_heading = Some(n);
            }
            if let Some(node) = ui.context().node(n) {
                stack.extend(node.children.iter().rev().copied());
            }
        }
        first_heading.or(content.first().copied())
    }
}

/// Read one `<route>` element (and its nested ones) into a [`Route`].
/// The route nodes go into `owned`: they are out of the tree and the
/// router destroys them at [`Router::close`].
fn read_route(ui: &mut Ui, node: NodeId, route_ty: renderfi::TypeId, owned: &mut Vec<NodeId>) -> Route {
    owned.push(node);
    let text = |ui: &Ui, p: &str| ui.get(node, p).ok().and_then(|v| v.as_str().map(str::to_string)).filter(|s| !s.is_empty());
    let mut r = Route {
        path: text(ui, "path"),
        index: ui.get(node, "index").ok().and_then(as_bool).unwrap_or(false),
        redirect: text(ui, "redirect"),
        title: text(ui, "title"),
        ..Route::default()
    };
    r.content = if let Some(c) = text(ui, "component") {
        Content::Component(c)
    } else if let Some(s) = text(ui, "src") {
        Content::Src(s)
    } else {
        Content::None
    };
    if ui.has_template(node) {
        // build the template once to find the nested routes; what else it
        // has is the route's own content
        let mut has_content = false;
        for n in ui.instantiate_template(node, "route") {
            if ui.context().node(n).is_some_and(|x| x.ty == route_ty) {
                r.children.push(read_route(ui, n, route_ty, owned));
            } else {
                has_content = true;
            }
            // (nested <route> nodes keep their own templates alive while
            // the router holds them: detached, not destroyed)
            if ui.context().node(n).is_some_and(|x| x.ty != route_ty) {
                let _ = ui.destroy(n);
            }
        }
        if has_content && r.content == Content::None {
            r.content = Content::Template(node);
        }
    }
    r
}

/// Give a component instance the params that are its props.
fn set_param_props(ui: &mut Ui, node: NodeId, params: &[(String, String)]) {
    let Some(ty) = ui.context().node(node).map(|n| n.ty) else { return };
    if !ui.components().contains(&ty) {
        return;
    }
    for (k, v) in params {
        if valid_name(k) {
            let _ = ui.set(node, k.as_str(), v.as_str());
        }
    }
}

/// The first node of type `ty` at or below `from` (the whole tree: None).
fn find_type(ui: &Ui, from: Option<NodeId>, ty: &str) -> Option<NodeId> {
    let ty = type_id(ui, ty)?;
    let start = from.or_else(|| ui.context().root())?;
    let mut stack = vec![start];
    while let Some(n) = stack.pop() {
        let node = ui.context().node(n)?;
        if node.ty == ty {
            return Some(n);
        }
        stack.extend(node.children.iter().rev().copied());
    }
    None
}

/// The place of `node` below `root`: the child numbers on the way, or its
/// id when it has one (`#list`).
fn place(ui: &Ui, root: NodeId, node: NodeId) -> String {
    if let Some(id) = ui.get(node, "id").ok().and_then(|v| v.as_str().map(str::to_string)).filter(|s| !s.is_empty()) {
        return format!("#{id}");
    }
    let mut parts = Vec::new();
    let mut cur = node;
    while cur != root {
        let Some(parent) = ui.context().node(cur).and_then(|n| n.parent) else { break };
        let i = ui.context().node(parent).map_or(0, |p| p.children.iter().position(|&c| c == cur).unwrap_or(0));
        parts.push(i.to_string());
        cur = parent;
    }
    parts.reverse();
    parts.join("/")
}

/// The node at a place of [`place`].
fn node_at(ui: &Ui, root: NodeId, key: &str) -> Option<NodeId> {
    if let Some(id) = key.strip_prefix('#') {
        return ui.find(id);
    }
    if let Some(k) = key.strip_prefix('^') {
        let mut n = root;
        for _ in 0..k.parse::<usize>().ok()? {
            n = ui.context().node(n)?.parent?;
        }
        return Some(n);
    }
    let mut n = root;
    for part in key.split('/').filter(|p| !p.is_empty()) {
        n = *ui.context().node(n)?.children.get(part.parse::<usize>().ok()?)?;
    }
    Some(n)
}

/// Is a link to `target` active at `path`? `/` and `end` links only on
/// their own path; others also below it (`/users` at `/users/3`).
fn is_active(path: &str, target: &str, end: bool) -> bool {
    let trim = |s: &str| s.trim_end_matches('/').to_ascii_lowercase();
    let (p, t) = (trim(path), trim(target));
    if p == t {
        return true;
    }
    !end && !t.is_empty() && p.starts_with(&format!("{t}/"))
}

/// The type named `name`.
fn type_id(ui: &Ui, name: &str) -> Option<renderfi::TypeId> {
    let ctx = ui.context();
    ctx.registry().find(ctx.lookup_atom(name)?)
}

fn as_bool(v: Value) -> Option<bool> {
    match v {
        Value::Bool(b) => Some(b),
        Value::String(s) => Some(&*s == "true"),
        _ => None,
    }
}

/// A data path part: letters, digits, `_` and `-`.
fn valid_name(k: &str) -> bool {
    !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// `https:`, `mailto:` ...: a URL that leaves the app.
fn has_scheme(href: &str) -> bool {
    match href.find(':') {
        Some(i) => {
            let s = &href[..i];
            !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c)) && !href[..i].contains('/')
        }
        None => false,
    }
}

fn attr_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;")
}

/// The path of a URL of the app's own scheme (`myapp://users/3?x=1` and
/// `myapp:/users/3` are `/users/3?x=1`). A path (`/users/3`) stays as it is.
/// None: another scheme.
pub fn app_path(url: &str, scheme: &str) -> Option<String> {
    let url = url.trim();
    if url.starts_with('/') {
        return Some(url.to_string());
    }
    let rest = url.strip_prefix(scheme)?.strip_prefix(':')?;
    let rest = rest.strip_prefix("//").unwrap_or(rest);
    Some(if rest.starts_with('/') { rest.to_string() } else { format!("/{rest}") })
}

/// The start URL of a deep link from the program's arguments: `--url=/x`,
/// `--url /x`, or an argument with the app's scheme (`myapp://users/3`, as
/// the OS passes it on Linux and Windows). None: start at the default.
pub fn start_url(args: impl IntoIterator<Item = String>, scheme: &str) -> Option<String> {
    let mut args = args.into_iter().skip(1);
    while let Some(a) = args.next() {
        if let Some(u) = a.strip_prefix("--url=") {
            return app_path(u, scheme);
        }
        if a == "--url" {
            return args.next().and_then(|u| app_path(&u, scheme));
        }
        if !a.starts_with('/')
            && let Some(p) = app_path(&a, scheme)
        {
            return Some(p);
        }
    }
    None
}

#[cfg(test)]
mod tests;
