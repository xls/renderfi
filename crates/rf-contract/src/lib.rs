//! rf-contract: the checklist for native widgets. Every native widget type
//! of a `Ui` is run through the same checks, so a widget that breaks a rule
//! of the engine fails a test. rf-testkit gives it to tests (with the cases
//! of the widgets of rf-widgets); the C API runs it for widgets of any
//! language (`rfCheckNativeWidgets`), and a script host shows its problems
//! in the editor.
//!
//! A native widget paints its own content, but it is a node, and the
//! engine applies the rules of nodes to it (see `renderfi::native`): Tab
//! and the focus, the focus ring, `disabled` and `inert`, `user-select`,
//! copy, the cursor, the screen reader's name. This module checks what the
//! widget must add, and that it does not work against the engine:
//!
//! | rule | what is checked |
//! |---|---|
//! | [`Rule::ScreenReader`] | the node, or a part it describes, has a role and a name |
//! | [`Rule::Tab`] | a widget that takes the focus is reached by Tab |
//! | [`Rule::TabOut`] | Tab and Shift+Tab leave the widget again: it does not use the Tab key |
//! | [`Rule::FocusRing`] | with the focus from the keyboard, the picture is another one |
//! | [`Rule::Disabled`] | `disabled`, `inert` and `pointer-events: none`: no input reaches the widget, no action, no clipboard; the cursor of CSS shows; screen readers hear "disabled" |
//! | [`Rule::UserSelect`] | a widget that is selected by `user-select` is not selected without it, and is with it |
//! | [`Rule::Copy`] | copy gives what the widget offers; a widget that offers nothing puts nothing on the clipboard; no widget copies when the app serves the clipboard keys |
//! | [`Rule::Cursor`] | the cursor the widget asks for is a CSS cursor keyword |
//!
//! ```no_run
//! use rf_contract::{NativeCase, check_native_widgets};
//! let problems = check_native_widgets(
//!     &|| {
//!         let mut ui = renderfi::Ui::with_threads(1);
//!         // register the types of the crate here
//!         Box::new(ui)
//!     },
//!     &[NativeCase::new("level-meter").markup(r#"<level-meter id="w" value="0.4"/>"#)],
//! );
//! assert!(problems.is_empty(), "{}", problems.join("\n"));
//! ```

use renderfi::{ClipboardRequest, Input, Key, Modifiers, NodeId, PointerButton, Selectable, Ui};
use std::ops::DerefMut;

/// One rule of the checklist (see the module documentation).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rule {
    ScreenReader,
    Tab,
    TabOut,
    FocusRing,
    Disabled,
    UserSelect,
    Copy,
    Cursor,
}

impl Rule {
    pub const ALL: [Rule; 8] = [Rule::ScreenReader, Rule::Tab, Rule::TabOut, Rule::FocusRing, Rule::Disabled, Rule::UserSelect, Rule::Copy, Rule::Cursor];
}

/// How one native widget type is checked: its markup, its data, and the
/// rules that do not hold for it (with the reason).
pub struct NativeCase {
    ty: String,
    markup: Option<String>,
    #[allow(clippy::type_complexity)]
    setup: Option<Box<dyn Fn(&mut Ui, NodeId)>>,
    skip: Vec<(Rule, String)>,
}

impl NativeCase {
    /// The case of the node type `ty`. Without more, the widget is checked
    /// as `<ty id="w" style="width: 240; height: 120"/>`.
    pub fn new(ty: &str) -> NativeCase {
        NativeCase { ty: ty.to_string(), markup: None, setup: None, skip: Vec::new() }
    }

    /// The markup of the widget: the element with `id="w"` is checked (it
    /// may be inside others, for a type that only works inside its parent).
    pub fn markup(mut self, markup: &str) -> NativeCase {
        self.markup = Some(markup.to_string());
        self
    }

    /// Give the widget its data after the page is loaded (rows, a text).
    pub fn setup(mut self, f: impl Fn(&mut Ui, NodeId) + 'static) -> NativeCase {
        self.setup = Some(Box::new(f));
        self
    }

    /// A rule that does not hold for this type, and why. The reason is for
    /// the reader: say it in the test.
    pub fn skip(mut self, rule: Rule, why: &str) -> NativeCase {
        self.skip.push((rule, why.to_string()));
        self
    }
}

const W: f32 = 640.0;
const H: f32 = 480.0;

/// The CSS cursor keywords (the values of the `cursor` property).
const CURSORS: [&str; 36] = [
    "auto", "default", "none", "context-menu", "help", "pointer", "progress", "wait", "cell", "crosshair", "text", "vertical-text", "alias", "copy", "move", "no-drop", "not-allowed", "grab",
    "grabbing", "all-scroll", "col-resize", "row-resize", "n-resize", "e-resize", "s-resize", "w-resize", "ne-resize", "nw-resize", "se-resize", "sw-resize", "ew-resize", "ns-resize", "nesw-resize",
    "nwse-resize", "zoom-in", "zoom-out",
];

const CTRL: Modifiers = Modifiers { ctrl: true, shift: false, alt: false, logo: false };

/// A page with the widget of a case in it, between two lines of text.
struct Scene<H> {
    ui: H,
    w: NodeId,
}

impl<H: DerefMut<Target = Ui>> Scene<H> {
    /// `page`: CSS declarations of the page; `css`: rules.
    fn new(make: &dyn Fn() -> H, case: &NativeCase, page: &str, css: &str) -> Result<Scene<H>, String> {
        let mut ui = make();
        ui.set_time(1.0);
        // (the PC table on every OS: the same keys in every run)
        ui.set_edit_keys(renderfi::EditKeys::Pc);
        let ty = &case.ty;
        let widget = case.markup.clone().unwrap_or_else(|| format!(r#"<{ty} id="w" style="width: 240; height: 120"/>"#));
        let markup = format!(
            r##"<box id="page" style="flex-direction: column; align-items: flex-start; padding: 20; gap: 10; width: 100%; height: 100%; background-color: #202428; color: #e0e4e8; {page}">
  <style>{css}</style>
  <text id="before">before</text>
  <box id="stop" focusable="true" style="width: 20; height: 10"/>
  {widget}
  <text id="after">after</text>
</box>"##
        );
        let root = ui.load_markup(&markup).map_err(|e| format!("the markup does not load: {e:?}"))?;
        ui.set_root(root).map_err(|e| e.to_string())?;
        let w = ui.find("w").ok_or("the markup has no element with id=\"w\"")?;
        ui.update(W, H);
        if let Some(setup) = &case.setup {
            setup(&mut ui, w);
        }
        let mut s = Scene { ui, w };
        s.frame();
        if !s.ui.is_native(s.w) {
            return Err("the element with id=\"w\" is not a native widget".into());
        }
        let r = s.ui.screen_rect(s.w).unwrap_or_default();
        if r.width < 8.0 || r.height < 8.0 {
            return Err(format!("the widget is {} x {} pixels: too small to check. Give it a size in the markup of its case", r.width, r.height));
        }
        s.ui.take_clipboard_requests();
        Ok(s)
    }

    /// One frame: layout, the widget's frame events, a display list.
    fn frame(&mut self) {
        for _ in 0..3 {
            self.ui.update(W, H);
            self.ui.display_list();
        }
        self.ui.take_actions();
    }

    /// The middle of the widget, in window coordinates.
    fn point(&self, fx: f32, fy: f32) -> (f32, f32) {
        let r = self.ui.screen_rect(self.w).unwrap_or_default();
        (r.x + r.width * fx, r.y + r.height * fy)
    }

    /// How many of these actions come from the widget (a press on a
    /// widget that takes no input goes to what is behind it: those
    /// actions are not the widget's).
    fn own(&self, actions: Vec<renderfi::Action>) -> usize {
        actions.iter().filter(|a| a.node == self.w || a.target == self.w).count()
    }

    /// Send an event. Returns the number of actions of the widget.
    fn send(&mut self, event: Input) -> usize {
        let actions = self.ui.input(event);
        self.own(actions)
    }

    fn press(&mut self, fx: f32, fy: f32) -> usize {
        let (x, y) = self.point(fx, fy);
        let mut n = self.send(Input::PointerMove { x, y });
        n += self.send(Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() });
        n += self.send(Input::PointerUp { x, y, button: PointerButton::Primary });
        n
    }

    fn key(&mut self, key: Key, mods: Modifiers) -> usize {
        let n = self.send(Input::Key { key: key.clone(), pressed: true, mods });
        n + self.send(Input::Key { key, pressed: false, mods })
    }

    /// What was put on the clipboard since the last call.
    fn copied(&mut self) -> Vec<renderfi::Clip> {
        self.ui.take_clipboard_requests().into_iter().filter_map(|r| if let ClipboardRequest::Set { primary: false, clip } = r { Some(clip) } else { None }).collect()
    }

    /// How much input the widget got so far.
    fn inputs(&self) -> u32 {
        self.ui.native_stats(self.w).map_or(0, |s| s.inputs)
    }

    /// A number for what the widget looks like now.
    fn picture(&mut self) -> u64 {
        self.frame();
        #[cfg(all(feature = "cpu-renderer", not(target_arch = "wasm32")))]
        {
            self.ui.render(W as u32, H as u32, 1.0).hash()
        }
        #[cfg(not(all(feature = "cpu-renderer", not(target_arch = "wasm32"))))]
        {
            // without the CPU renderer: what is drawn, as the display list says it
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            format!("{:?}", self.ui.display_list()).hash(&mut h);
            h.finish()
        }
    }

    /// The accessibility node of the widget.
    fn access(&self) -> Option<renderfi::AccessNode> {
        fn find(n: &renderfi::AccessNode, w: NodeId) -> Option<&renderfi::AccessNode> {
            if n.node == w && n.virtual_id == 0 {
                return Some(n);
            }
            n.children.iter().find_map(|c| find(c, w))
        }
        let tree = self.ui.accessibility_tree()?;
        find(&tree, self.w).cloned()
    }
}

/// Run every native widget type that `make` registers through the
/// checklist (see the module documentation). `make` gives a new `Ui` with
/// the types registered (a `Box<Ui>`, or anything that owns one and gives
/// it out, like a context of the C API); it is called once per check. `cases` say how a
/// type is shown and which rules do not hold for it; a type without a
/// case is checked as an empty element. Returns the problems, one text
/// per broken rule; empty when every type keeps every rule.
pub fn check_native_widgets<H: DerefMut<Target = Ui>>(make: &dyn Fn() -> H, cases: &[NativeCase]) -> Vec<String> {
    check_types(make, cases, &[]).iter().map(Problem::to_string).collect()
}

/// A rule that a native widget type breaks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    /// The node type.
    pub ty: String,
    /// The rule, or None when the check itself could not run (a case for
    /// a type that is not there, markup that does not load).
    pub rule: Option<Rule>,
    /// What is wrong and what to do.
    pub message: String,
}

impl std::fmt::Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self.rule {
            Some(rule) => write!(f, "<{}> breaks the rule {rule:?}: {}", self.ty, self.message),
            None => write!(f, "<{}>: {}", self.ty, self.message),
        }
    }
}

/// [`check_native_widgets`] for some types only (`only` empty: all of
/// them), with the problems as values: what a tool that points at code
/// needs (the rule names the callback to look at).
pub fn check_types<H: DerefMut<Target = Ui>>(make: &dyn Fn() -> H, cases: &[NativeCase], only: &[&str]) -> Vec<Problem> {
    let types = make().native_types();
    let mut problems = Vec::new();
    for c in cases {
        if !types.iter().any(|t| **t == *c.ty) {
            problems.push(Problem { ty: c.ty.clone(), rule: None, message: "there is a case for it, but no native widget type with this name is registered".into() });
        }
    }
    for name in only {
        if !types.iter().any(|t| **t == **name) {
            problems.push(Problem { ty: name.to_string(), rule: None, message: "no native widget type with this name is registered".into() });
        }
    }
    for ty in types {
        if !only.is_empty() && !only.iter().any(|o| **o == *ty) {
            continue;
        }
        let default = NativeCase::new(&ty);
        let case = cases.iter().find(|c| *c.ty == *ty).unwrap_or(&default);
        for rule in Rule::ALL {
            if case.skip.iter().any(|(r, _)| *r == rule) {
                continue;
            }
            if let Err(why) = check(make, case, rule) {
                problems.push(Problem { ty: ty.to_string(), rule: Some(rule), message: why });
            }
        }
    }
    problems
}

fn check<H: DerefMut<Target = Ui>>(make: &dyn Fn() -> H, case: &NativeCase, rule: Rule) -> Result<(), String> {
    match rule {
        Rule::ScreenReader => screen_reader(make, case),
        Rule::Tab => tab(make, case),
        Rule::TabOut => tab_out(make, case),
        Rule::FocusRing => focus_ring(make, case),
        Rule::Disabled => disabled(make, case),
        Rule::UserSelect => user_select(make, case),
        Rule::Copy => copy(make, case),
        Rule::Cursor => cursor(make, case),
    }
}

fn screen_reader<H: DerefMut<Target = Ui>>(make: &dyn Fn() -> H, case: &NativeCase) -> Result<(), String> {
    let s = Scene::new(make, case, "", "")?;
    if s.ui.accessibility_tree().is_none() {
        return Ok(()); // a UI without the accessibility feature has no tree to check
    }
    let node = s.access().ok_or("the widget is not in the accessibility tree")?;
    fn named(n: &renderfi::AccessNode) -> bool {
        (!n.role.is_empty() && !n.name.trim().is_empty()) || n.children.iter().any(named)
    }
    if node.role.is_empty() {
        return Err("the node has no role: give the type a `role` default".into());
    }
    if !named(&node) {
        return Err(format!("a screen reader has nothing to say: the node (role '{}') has no name, and `access` describes no part with a name. Give the type a `label` default, set `label` from the content, or describe the parts in `access`", node.role));
    }
    Ok(())
}

/// Tab until the widget has the focus. False: Tab does not reach it.
fn tab_to<H: DerefMut<Target = Ui>>(s: &mut Scene<H>) -> bool {
    let stops = s.ui.focus_order(None).len();
    for _ in 0..=stops {
        s.key(Key::Tab, Modifiers::default());
        if s.ui.focused() == Some(s.w) {
            return true;
        }
    }
    false
}

fn tab<H: DerefMut<Target = Ui>>(make: &dyn Fn() -> H, case: &NativeCase) -> Result<(), String> {
    let mut s = Scene::new(make, case, "", "")?;
    let takes_focus = {
        s.press(0.5, 0.5);
        s.ui.focused() == Some(s.w)
    };
    let mut s = Scene::new(make, case, "", "")?;
    if s.ui.can_focus(s.w) {
        if !tab_to(&mut s) {
            return Err("the widget can take the focus, but Tab does not reach it (it is not in the focus order)".into());
        }
    } else if takes_focus && s.ui.native_selectable(s.w).is_some_and(|k| k == Selectable::Own) {
        return Err("a press gives the widget the focus and it keeps a selection, but Tab does not stop at it: give the type the default `focusable: true`".into());
    }
    Ok(())
}

fn tab_out<H: DerefMut<Target = Ui>>(make: &dyn Fn() -> H, case: &NativeCase) -> Result<(), String> {
    for (name, shift) in [("Tab", false), ("Shift+Tab", true)] {
        let mut s = Scene::new(make, case, "", "")?;
        if !s.ui.can_focus(s.w) || !tab_to(&mut s) {
            return Ok(());
        }
        // (the page has another Tab stop before the widget, and Tab goes round)
        s.key(Key::Tab, Modifiers { shift, ..Modifiers::default() });
        if s.ui.focused() == Some(s.w) {
            return Err(format!("{name} does not leave the widget: it uses the Tab key, so a keyboard user is caught in it"));
        }
    }
    Ok(())
}

fn focus_ring<H: DerefMut<Target = Ui>>(make: &dyn Fn() -> H, case: &NativeCase) -> Result<(), String> {
    let mut s = Scene::new(make, case, "", "")?;
    if !s.ui.can_focus(s.w) {
        return Ok(());
    }
    let plain = s.picture();
    if !tab_to(&mut s) {
        return Err("Tab does not reach the widget".into());
    }
    if s.picture() == plain {
        return Err("the widget has the focus from the keyboard and looks the same as without it. Call `cx.focus_ring(painter, rect, radius)` in `paint`, or give the type a `:focus-visible` rule in its stylesheet".into());
    }
    Ok(())
}

/// Every kind of pointer input at the widget. Returns the actions that came back.
fn pointer_input<H: DerefMut<Target = Ui>>(s: &mut Scene<H>) -> usize {
    let (x, y) = s.point(0.5, 0.5);
    let mut actions = s.send(Input::PointerMove { x, y });
    actions += s.send(Input::Wheel { dx: 0.0, dy: 40.0 });
    for (fx, fy) in [(0.5, 0.5), (0.1, 0.1), (0.9, 0.9), (0.5, 0.5)] {
        actions += s.press(fx, fy);
    }
    actions
}

/// Every kind of keyboard input, edit command and paste. Returns the
/// actions that came back.
fn key_input<H: DerefMut<Target = Ui>>(s: &mut Scene<H>) -> usize {
    let mut actions = 0;
    for key in [Key::Char('a'), Key::Enter, Key::Char(' '), Key::Down, Key::Right, Key::Delete, Key::Escape] {
        actions += s.key(key, Modifiers::default());
    }
    for c in ['a', 'c', 'x', 'v', 'z'] {
        actions += s.key(Key::Char(c), CTRL);
    }
    actions += s.send(Input::Text("x".into()));
    for cmd in renderfi::EditCommand::ALL {
        let out = s.ui.edit_command(cmd);
        actions += s.own(out);
    }
    let out = s.ui.paste(Some("pasted"), None);
    actions + s.own(out)
}

fn disabled<H: DerefMut<Target = Ui>>(make: &dyn Fn() -> H, case: &NativeCase) -> Result<(), String> {
    for (what, prop) in [("disabled", "disabled"), ("inert", "inert")] {
        let mut s = Scene::new(make, case, "", "#w:disabled { cursor: not-allowed }")?;
        s.ui.set(s.w, prop, true).map_err(|e| e.to_string())?;
        s.frame();
        s.ui.take_clipboard_requests();
        // the pointer
        let inputs = s.inputs();
        let actions = pointer_input(&mut s);
        s.frame();
        if actions != 0 {
            return Err(format!("{what}: the pointer made {actions} action(s)"));
        }
        if s.inputs() != inputs {
            return Err(format!("{what}: the widget got pointer input"));
        }
        // the keyboard, with the focus from code, as an app can give it:
        // keys must still not arrive
        s.ui.focus(Some(s.w));
        s.frame();
        let actions = key_input(&mut s);
        s.frame();
        if actions != 0 {
            return Err(format!("{what}: keys, text, edit commands or a paste made {actions} action(s)"));
        }
        if s.inputs() != inputs {
            return Err(format!("{what}: the widget got keys, text, an edit command or a paste"));
        }
        if !s.ui.take_clipboard_requests().is_empty() {
            return Err(format!("{what}: input reached the clipboard"));
        }
        if prop == "disabled" {
            let (x, y) = s.point(0.5, 0.5);
            s.ui.input(Input::PointerMove { x, y });
            let cursor = s.ui.context().atom_name(s.ui.cursor()).unwrap_or_default();
            if &*cursor != "not-allowed" {
                return Err(format!("disabled: the stylesheet says `cursor: not-allowed`, the cursor is '{cursor}'"));
            }
            if !s.access().is_some_and(|n| n.disabled) {
                return Err("disabled: screen readers do not hear that the widget is disabled".into());
            }
        }
    }
    // `pointer-events: none`: the pointer goes through
    let mut s = Scene::new(make, case, "", "#w { pointer-events: none }")?;
    let inputs = s.inputs();
    let mut actions = s.press(0.5, 0.5);
    let (x, y) = s.point(0.5, 0.5);
    actions += s.send(Input::PointerMove { x, y });
    actions += s.send(Input::Wheel { dx: 0.0, dy: 40.0 });
    s.frame();
    if actions != 0 || s.inputs() != inputs {
        return Err("pointer-events: none: the widget still gets the pointer".into());
    }
    Ok(())
}

fn user_select<H: DerefMut<Target = Ui>>(make: &dyn Fn() -> H, case: &NativeCase) -> Result<(), String> {
    let first = Scene::new(make, case, "", "")?;
    let kind = first.ui.native_selectable(first.w).unwrap_or_default();
    if !matches!(kind, Selectable::Whole | Selectable::Text(_)) {
        // nothing of it takes part in the text selection: `user-select` has nothing to decide
        return Ok(());
    }
    // not opted in, and `none`: neither a press, a drag nor Select All selects
    for page in ["", "user-select: none"] {
        let mut s = Scene::new(make, case, page, "")?;
        s.press(0.5, 0.5);
        let (a, b) = (s.point(0.1, 0.5), s.point(0.9, 0.5));
        s.ui.input(Input::PointerDown { x: a.0, y: a.1, button: PointerButton::Primary, mods: Modifiers::default() });
        s.ui.input(Input::PointerMove { x: b.0, y: b.1 });
        s.ui.input(Input::PointerUp { x: b.0, y: b.1, button: PointerButton::Primary });
        s.ui.select_all_text(None);
        if s.ui.text_selection().iter().any(|e| e.0 == s.w) {
            return Err(format!("with '{page}' on the page the widget is selected (selection is opt-in)"));
        }
        s.copied();
        s.key(Key::Char('c'), CTRL);
        if !s.copied().is_empty() {
            return Err(format!("with '{page}' on the page Ctrl+C copies"));
        }
    }
    // `text`: Select All takes it, and a press selects a widget that is selected as a whole
    let mut s = Scene::new(make, case, "user-select: text", "")?;
    s.ui.select_all_text(None);
    let has_content = !matches!(&kind, Selectable::Text(t) if t.is_empty());
    if has_content && !s.ui.text_selection().iter().any(|e| e.0 == s.w && e.1 < e.2) {
        return Err("with `user-select: text` Select All does not select the widget".into());
    }
    if kind == Selectable::Whole {
        let mut s = Scene::new(make, case, "user-select: text", "")?;
        s.press(0.5, 0.5);
        if s.ui.text_selection() != [(s.w, 0, 1)] {
            return Err("with `user-select: text` a press does not select the widget (it used the press itself?)".into());
        }
        let plain = Scene::new(make, case, "user-select: text", "")?.picture();
        if s.picture() == plain {
            return Err("the selection does not show".into());
        }
    }
    Ok(())
}

fn copy<H: DerefMut<Target = Ui>>(make: &dyn Fn() -> H, case: &NativeCase) -> Result<(), String> {
    let mut s = Scene::new(make, case, "user-select: text", "")?;
    let kind = s.ui.native_selectable(s.w).unwrap_or_default();
    match kind {
        Selectable::None => {
            // nothing offered: nothing may reach the clipboard
            s.press(0.5, 0.5);
            s.key(Key::Char('a'), CTRL);
            s.copied();
            s.key(Key::Char('c'), CTRL);
            s.key(Key::Insert, CTRL);
            if s.ui.text_selection().is_empty() && !s.copied().is_empty() {
                return Err("the widget puts something on the clipboard, but it says that it offers nothing to select (`selectable`). Say `Selectable::Own` and give the content in `copy`".into());
            }
        }
        Selectable::Whole => {
            // a press selects the widget alone: Ctrl+C must give what it is
            s.press(0.5, 0.5);
            if s.ui.text_selection() != [(s.w, 0, 1)] {
                return Ok(()); // (the rule UserSelect says why)
            }
            s.copied();
            s.key(Key::Char('c'), CTRL);
            if !s.copied().iter().any(|c| !c.text.is_empty()) {
                return Err("the widget is selected, but Ctrl+C copies no text (`copy` gives nothing)".into());
            }
            // the edit menu's Copy: the same
            s.ui.edit_command(renderfi::EditCommand::Copy);
            if s.copied().is_empty() {
                return Err("the Copy command (the edit menu) copies nothing".into());
            }
        }
        Selectable::Text(text) => {
            // Select All takes the text of the widget with the text around it
            s.ui.select_all_text(None);
            s.copied();
            s.key(Key::Char('c'), CTRL);
            let clips = s.copied();
            if !text.is_empty() && !clips.iter().any(|c| c.text.contains(&*text)) {
                return Err("the text of the widget is selected, but Ctrl+C does not copy it (`copy` gives another text)".into());
            }
        }
        Selectable::Own => {
            // the app serves the clipboard keys itself: the widget stays away from the clipboard
            s.ui.set_clipboard_keys(false);
            s.press(0.5, 0.5);
            s.key(Key::Char('a'), CTRL);
            s.ui.take_clipboard_requests();
            for c in ['c', 'x', 'v'] {
                s.key(Key::Char(c), CTRL);
            }
            if !s.ui.take_clipboard_requests().is_empty() {
                return Err("with the clipboard keys off (`Ui::set_clipboard_keys(false)`) the widget still uses the clipboard: use `cx.copy_to_clipboard` and `cx.request_paste`".into());
            }
            // and with them on, Select All and Copy agree with `Ui::copy_selection`
            let mut s = Scene::new(make, case, "", "")?;
            s.press(0.5, 0.5);
            s.key(Key::Char('a'), CTRL);
            s.copied();
            s.key(Key::Char('c'), CTRL);
            let (clips, selection) = (s.copied(), s.ui.copy_selection());
            if selection.as_ref().is_some_and(|c| !c.text.is_empty()) && clips.is_empty() && s.ui.focused() == Some(s.w) {
                return Err("the widget has a selection (`copy` gives text), but Ctrl+C copies nothing".into());
            }
        }
    }
    Ok(())
}

fn cursor<H: DerefMut<Target = Ui>>(make: &dyn Fn() -> H, case: &NativeCase) -> Result<(), String> {
    let mut s = Scene::new(make, case, "", "")?;
    for (fx, fy) in [(0.5, 0.5), (0.02, 0.02), (0.98, 0.5), (0.5, 0.98), (0.25, 0.75)] {
        let (x, y) = s.point(fx, fy);
        s.ui.input(Input::PointerMove { x, y });
        if let Some(word) = s.ui.native_cursor_keyword()
            && !CURSORS.contains(&word.as_str())
        {
            return Err(format!("`cursor` gives '{word}', which is no CSS cursor keyword"));
        }
    }
    // the widget does not choose the cursor when CSS turns the pointer off
    let mut s = Scene::new(make, case, "", "#w { pointer-events: none }")?;
    let (x, y) = s.point(0.5, 0.5);
    s.ui.input(Input::PointerMove { x, y });
    if s.ui.native_cursor_keyword().is_some() {
        return Err("with `pointer-events: none` the widget still chooses the cursor".into());
    }
    Ok(())
}
