//! Assertions about elements, with the tree around the element in the
//! failure message.

use crate::app::TestApp;
use crate::driver::Driver;
use crate::locator::{Locator, visible_rect};
use crate::report::{excerpt, overview};
use renderfi::Value;

/// Assertions about what a locator finds; made by [`TestApp::expect`].
/// They check the state now: call `settle` or `wait_for` first when
/// something still moves. Each returns `self`, so they chain.
pub struct Expect<'a, D: Driver> {
    app: &'a TestApp<D>,
    loc: Locator,
}

impl<'a, D: Driver> Expect<'a, D> {
    pub(crate) fn new(app: &'a TestApp<D>, loc: Locator) -> Self {
        Expect { app, loc }
    }

    #[track_caller]
    fn fail(&self, problem: String) -> ! {
        let ui = &self.app.ui;
        let around = match self.app.resolve(&self.loc).first() {
            Some(f) => excerpt(ui, f.node),
            None => overview(ui, 60),
        };
        panic!("expect {}: {problem}\n{around}", self.loc)
    }

    #[track_caller]
    fn check(&self, ok: bool, problem: impl FnOnce() -> String) -> &Self {
        if !ok {
            self.fail(problem());
        }
        self
    }

    /// Its shown text, trimmed, is exactly `want`.
    #[track_caller]
    pub fn text(&self, want: &str) -> &Self {
        let got = self.app.text(&self.loc);
        self.check(got.trim() == want, || format!("the text is {got:?}, want {want:?}"))
    }

    #[track_caller]
    pub fn text_contains(&self, part: &str) -> &Self {
        let got = self.app.text(&self.loc);
        self.check(got.contains(part), || format!("the text {got:?} does not contain {part:?}"))
    }

    /// Found, and a user can see it.
    #[track_caller]
    pub fn visible(&self) -> &Self {
        let f = self.app.find(&self.loc);
        match visible_rect(&self.app.ui, &f) {
            Ok(_) => self,
            Err(why) => self.fail(format!("it is hidden: {why}")),
        }
    }

    /// Not found, or found but not visible.
    #[track_caller]
    pub fn hidden(&self) -> &Self {
        let shown = self.app.resolve(&self.loc).into_iter().find(|f| visible_rect(&self.app.ui, f).is_ok());
        self.check(shown.is_none(), || "it is visible".into())
    }

    #[track_caller]
    pub fn enabled(&self) -> &Self {
        self.check(self.app.is_enabled(&self.loc), || "it is disabled".into())
    }

    #[track_caller]
    pub fn disabled(&self) -> &Self {
        self.check(!self.app.is_enabled(&self.loc), || "it is enabled".into())
    }

    #[track_caller]
    pub fn checked(&self) -> &Self {
        self.check(self.app.is_checked(&self.loc), || "it is not checked".into())
    }

    #[track_caller]
    pub fn unchecked(&self) -> &Self {
        self.check(!self.app.is_checked(&self.loc), || "it is checked".into())
    }

    /// It, or a node inside it, has the keyboard focus.
    #[track_caller]
    pub fn focused(&self) -> &Self {
        self.check(self.app.is_focused(&self.loc), || {
            let ui = &self.app.ui;
            let at = ui.focused().map_or_else(|| "nothing".into(), |n| crate::report::describe(ui, n));
            format!("it does not have the focus ({at} has it)")
        })
    }

    /// Its value (see [`TestApp::value`]) is `want`.
    #[track_caller]
    pub fn value(&self, want: &str) -> &Self {
        let got = self.app.value(&self.loc);
        self.check(got.as_deref() == Some(want), || format!("the value is {got:?}, want {want:?}"))
    }

    /// The locator finds exactly `n` elements.
    #[track_caller]
    pub fn count(&self, n: usize) -> &Self {
        let got = self.app.count(&self.loc);
        self.check(got == n, || format!("found {got} elements, want {n}"))
    }

    /// The computed value of a CSS property, compared as typed values:
    /// `computed("background-color", "#4a8cff")` matches `#4a8cffff`.
    #[track_caller]
    pub fn computed(&self, prop: &str, want: &str) -> &Self {
        let ui = &self.app.ui;
        let f = self.app.find(&self.loc);
        let got = self.app.computed(&self.loc, prop);
        let atom = ui.context().lookup_atom(prop);
        let want_v = atom.and_then(|a| ui.context().convert(f.node, a, &Value::from(want)).ok());
        let Some(want_v) = want_v else { self.fail(format!("{want:?} is not a value of {prop}")) };
        self.check(got == want_v, || format!("{prop} is {}, want {}", ui.format_value(&got), ui.format_value(&want_v)))
    }

    /// Its accessibility role is `role` and its accessible name is `name`.
    #[track_caller]
    pub fn accessible(&self, role: &str, name: &str) -> &Self {
        let a = self.app.access(&self.loc);
        self.check(a.role == role && a.name == name, || format!("it is {} {:?}, want {role} {name:?}", a.role, a.name))
    }
}
