//! The route table: routes with nested routes, and the match of a path.

use crate::path::{Location, Pattern};
use renderfi::NodeId;

/// What a route shows in its outlet.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Content {
    /// Nothing of its own: the children show in the parent's outlet (a
    /// group of routes under one path).
    #[default]
    None,
    /// An instance of this component (`component="user-page"`).
    Component(String),
    /// The markup of this file or URL, loaded at the first visit and not
    /// before (`src="pages/settings.rfml"`, React's `lazy()`).
    Src(String),
    /// The markup inside the `<route>` element (kept as a template).
    Template(NodeId),
}

/// One route. Build a table in code with [`Route::new`] and
/// [`RouteTable::add`], or write it in markup (`<routes>` with `<route>`).
#[derive(Clone, Debug, Default)]
pub struct Route {
    /// The pattern, relative to the parent route (`/users`, `:id`). None:
    /// a route without a path of its own (a layout around its children).
    pub path: Option<String>,
    /// An index route: it shows when the parent's path is matched exactly.
    pub index: bool,
    pub content: Content,
    /// Go to this URL instead (a `replace`). Params of the match fill
    /// `:name` parts: `/u/:id` to `/users/:id`.
    pub redirect: Option<String>,
    /// The title of the page (`route.title`; the app may show it in the
    /// window title, as `document.title`).
    pub title: Option<String>,
    pub children: Vec<Route>,
}

impl Route {
    /// A route with a path (`"/"`, `"/users/:id"`, `"*"`).
    pub fn new(path: &str) -> Route {
        Route { path: Some(path.to_string()), ..Route::default() }
    }

    /// An index route of its parent.
    pub fn index() -> Route {
        Route { index: true, ..Route::default() }
    }

    /// A route without a path: a layout for its children.
    pub fn layout() -> Route {
        Route::default()
    }

    pub fn component(mut self, name: &str) -> Route {
        self.content = Content::Component(name.to_string());
        self
    }

    pub fn src(mut self, file: &str) -> Route {
        self.content = Content::Src(file.to_string());
        self
    }

    pub fn redirect(mut self, to: &str) -> Route {
        self.redirect = Some(to.to_string());
        self
    }

    pub fn title(mut self, title: &str) -> Route {
        self.title = Some(title.to_string());
        self
    }

    pub fn child(mut self, child: Route) -> Route {
        self.children.push(child);
        self
    }
}

/// A route of the table, with its place.
#[derive(Clone, Debug)]
pub struct Def {
    pub route: Route,
    /// The full pattern from the root.
    pub pattern: Pattern,
    pub parent: Option<usize>,
}

/// A path through the table: the routes from the top to the leaf.
#[derive(Clone, Debug)]
struct Branch {
    chain: Vec<usize>,
    pattern: Pattern,
    score: i32,
}

/// The routes of an app.
#[derive(Clone, Debug, Default)]
pub struct RouteTable {
    defs: Vec<Def>,
    branches: Vec<Branch>,
}

/// The result of a match.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Match {
    /// The routes from the top to the leaf (indices of [`RouteTable::def`]).
    pub chain: Vec<usize>,
    /// The params of the whole path, decoded.
    pub params: Vec<(String, String)>,
    /// The location after redirects.
    pub location: Location,
    /// The leaf's full pattern (`/users/:id`).
    pub pattern: String,
    /// True when a redirect changed the location.
    pub redirected: bool,
}

impl RouteTable {
    pub fn new() -> RouteTable {
        RouteTable::default()
    }

    /// Add a top-level route (with its children).
    pub fn add(&mut self, route: Route) -> &mut RouteTable {
        self.insert(route, None, &Pattern::default());
        self.sort();
        self
    }

    /// A table of these top-level routes.
    pub fn from_routes(routes: impl IntoIterator<Item = Route>) -> RouteTable {
        let mut t = RouteTable::new();
        for r in routes {
            t.insert(r, None, &Pattern::default());
        }
        t.sort();
        t
    }

    fn insert(&mut self, mut route: Route, parent: Option<usize>, base: &Pattern) -> usize {
        let children = std::mem::take(&mut route.children);
        let own = route.path.as_deref().map(Pattern::parse).unwrap_or_default();
        // a child path that starts with `/` is from the root, as React
        // Router allows when it starts with the parent's path
        let pattern = match route.path.as_deref() {
            Some(p) if p.starts_with('/') && parent.is_some() => own,
            _ => base.join(&own),
        };
        let at = self.defs.len();
        self.defs.push(Def { route, pattern: pattern.clone(), parent });
        let mut chain = Vec::new();
        let mut cur = Some(at);
        while let Some(c) = cur {
            chain.push(c);
            cur = self.defs[c].parent;
        }
        chain.reverse();
        let has_index = children.iter().any(|c| c.index);
        // a parent with children matches its own path only through an
        // index child, or when it has a path and shows something itself
        let r = &self.defs[at].route;
        let leaf = children.is_empty() || (!has_index && r.path.is_some() && r.content != Content::None);
        if leaf || self.defs[at].route.redirect.is_some() {
            let mut score = pattern.score();
            if self.defs[at].route.index {
                score += 2;
            }
            self.branches.push(Branch { chain, pattern: pattern.clone(), score });
        }
        for c in children {
            self.insert(c, Some(at), &pattern);
        }
        at
    }

    /// Best first; equal scores keep their order.
    fn sort(&mut self) {
        self.branches.sort_by_key(|b| std::cmp::Reverse(b.score));
    }

    pub fn is_empty(&self) -> bool {
        self.defs.is_empty()
    }

    pub fn len(&self) -> usize {
        self.defs.len()
    }

    /// A route by index.
    pub fn def(&self, i: usize) -> &Def {
        &self.defs[i]
    }

    /// The routes, in table order.
    pub fn defs(&self) -> &[Def] {
        &self.defs
    }

    /// The best route for `path`, without redirects.
    fn find(&self, path: &str) -> Option<(&Branch, Vec<(String, String)>)> {
        self.branches.iter().find_map(|b| b.pattern.matches(path).map(|p| (b, p)))
    }

    /// Match a location; redirects are followed (8 at most: a loop ends
    /// with no match). None: no route matches and there is no `*` route.
    pub fn resolve(&self, location: &Location) -> Option<Match> {
        let mut loc = location.clone();
        let mut redirected = false;
        for _ in 0..8 {
            let (branch, params) = self.find(&loc.path)?;
            let leaf = &self.defs[*branch.chain.last()?];
            if let Some(to) = &leaf.route.redirect {
                // `:name` parts are filled from the match; a relative target
                // is from the matched path
                let target = if to.contains(':') || to.contains('*') {
                    let (p, rest) = match to.find(['?', '#']) {
                        Some(i) => to.split_at(i),
                        None => (to.as_str(), ""),
                    };
                    let filled = Pattern::parse(p).fill(&params);
                    let filled = if p.starts_with('/') { filled } else { filled.trim_start_matches('/').to_string() };
                    format!("{filled}{rest}")
                } else {
                    to.clone()
                };
                let mut next = loc.resolve(&target);
                // the query and the hash stay unless the target has its own
                if next.query.is_empty() && !target.contains('?') {
                    next.query = loc.query.clone();
                }
                if next.hash.is_empty() && !target.contains('#') {
                    next.hash = loc.hash.clone();
                }
                loc = next;
                redirected = true;
                continue;
            }
            return Some(Match { chain: branch.chain.clone(), params, location: loc, pattern: branch.pattern.to_string(), redirected });
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table() -> RouteTable {
        RouteTable::from_routes([
            Route::new("/").component("home"),
            Route::new("/users")
                .component("users-layout")
                .child(Route::index().component("users-list"))
                .child(Route::new("new").component("user-new"))
                .child(Route::new(":id").component("user").child(Route::new("posts/*").component("posts"))),
            Route::layout().component("shell").child(Route::new("/settings").component("settings")).child(Route::new("/about").src("about.rfml")),
            Route::new("/u/:id").redirect("/users/:id"),
            Route::new("/old").redirect("/users?from=old"),
            Route::new("/loop").redirect("/loop"),
            Route::new("*").component("not-found"),
        ])
    }

    fn names(t: &RouteTable, m: &Match) -> Vec<String> {
        m.chain
            .iter()
            .map(|&i| match &t.def(i).route.content {
                Content::Component(c) | Content::Src(c) => c.clone(),
                _ => "-".into(),
            })
            .collect()
    }

    fn go(t: &RouteTable, url: &str) -> (Vec<String>, Vec<(String, String)>, String) {
        let m = t.resolve(&Location::parse(url)).expect("a match");
        (names(t, &m), m.params.clone(), m.location.href())
    }

    #[test]
    fn nested_routes_index_params_and_ranking() {
        let t = table();
        assert_eq!(go(&t, "/").0, ["home"]);
        assert_eq!(go(&t, "/users").0, ["users-layout", "users-list"]);
        assert_eq!(go(&t, "/users/").0, ["users-layout", "users-list"]);
        // a static part wins over a param
        assert_eq!(go(&t, "/users/new").0, ["users-layout", "user-new"]);
        let (n, params, _) = go(&t, "/users/42");
        assert_eq!(n, ["users-layout", "user"]);
        assert_eq!(params, [("id".to_string(), "42".to_string())]);
        let (n, params, _) = go(&t, "/users/42/posts/2024/05");
        assert_eq!(n, ["users-layout", "user", "posts"]);
        assert_eq!(params[1], ("*".to_string(), "2024/05".to_string()));
        // a layout route without a path; its children start from the root
        assert_eq!(go(&t, "/settings").0, ["shell", "settings"]);
        assert_eq!(go(&t, "/about").0, ["shell", "about.rfml"]);
        assert_eq!(t.resolve(&Location::parse("/users/42")).unwrap().pattern, "/users/:id");
    }

    #[test]
    fn not_found_and_redirects() {
        let t = table();
        assert_eq!(go(&t, "/nothing/here").0, ["not-found"]);
        assert_eq!(go(&t, "/users/42/likes").0, ["not-found"]);
        let m = t.resolve(&Location::parse("/u/7#bio")).unwrap();
        assert!(m.redirected);
        assert_eq!(m.location.href(), "/users/7#bio");
        assert_eq!(names(&t, &m), ["users-layout", "user"]);
        assert_eq!(go(&t, "/old").2, "/users?from=old");
        // a redirect loop ends without a match
        assert!(t.resolve(&Location::parse("/loop")).is_none());
        // without a `*` route, nothing matches
        let small = RouteTable::from_routes([Route::new("/").component("home")]);
        assert!(small.resolve(&Location::parse("/x")).is_none());
    }
}
