//! [`UiHook`]: code that lives in a `Ui` and sees its input first.
//!
//! A `Ui` has a short list of hooks. The host (rf-app) keeps its add-ins
//! in one, such as the developer tools. rf-widgets can keep its widgets
//! in another, so that `Ui::input` alone runs them. Each hook goes
//! wherever the UI goes. A UI without hooks pays one branch per input
//! event and per update.
//!
//! The hooks are asked in order. A hook that takes an event can give it
//! on with `Ui::input`: it then goes to the hooks after it, and then to
//! the UI. So the tools (first) can keep a key for themselves, and the
//! widgets (after them) see what is left.

use crate::{Action, Input, Ui};
use std::any::Any;

/// Code that lives in a [`Ui`] ([`Ui::add_hook`]). It sees each input
/// event ([`Ui::input`]) and each paste ([`Ui::paste`]) before the UI
/// does, and can take it. While a method of a hook runs, the hook is out
/// of the UI: input that the hook gives to the UI goes to the hooks after
/// it and then straight in.
pub trait UiHook: Any + Send {
    /// An input event, before the UI handles it. `Some(actions)`: the
    /// hook took the event, and `Ui::input` returns these actions. The
    /// hook can call `ui.input` itself to pass the event on and change
    /// what comes back. `None`: the event is not for this hook.
    fn input(&mut self, ui: &mut Ui, input: &Input) -> Option<Vec<Action>>;

    /// Pasted text, before the UI takes it. `Some(actions)`: the hook
    /// took it.
    fn paste(&mut self, _ui: &mut Ui, _text: Option<&str>, _html: Option<&str>) -> Option<Vec<Action>> {
        None
    }

    /// An update ([`Ui::update`]) starts: what the hook changes in the tree
    /// now is styled and laid out in this update. For data that arrived
    /// since the last frame (a terminal's output): one layout shows it.
    fn before_update(&mut self, _ui: &mut Ui) {}

    /// The UI was updated ([`Ui::update`]): the layout is new. A hook
    /// that changes the tree here can call `ui.update` again.
    fn updated(&mut self, _ui: &mut Ui) {}
}

/// One hook of a UI. `hook` is empty while the hook runs.
struct Slot {
    /// Stays the same while the list changes around the slot.
    id: u64,
    hook: Option<Box<dyn UiHook>>,
}

/// The hooks of a UI, in the order they are asked.
#[derive(Default)]
pub(crate) struct Hooks {
    list: Vec<Slot>,
    next_id: u64,
    /// The hook that runs now (the innermost one): a call from inside it
    /// starts with the hooks after it.
    running: Option<u64>,
}

impl Hooks {
    fn slot(&mut self, hook: Box<dyn UiHook>) -> Slot {
        self.next_id += 1;
        Slot { id: self.next_id, hook: Some(hook) }
    }

    fn find<T: UiHook>(&self) -> Option<usize> {
        self.list.iter().position(|s| s.hook.as_deref().is_some_and(|h| (h as &dyn Any).is::<T>()))
    }

    /// Put a hook back into its slot after a call.
    fn put_back(&mut self, id: u64, hook: Box<dyn UiHook>) -> Option<usize> {
        // (an empty slot is never taken away, so it is still there)
        let p = self.list.iter().position(|s| s.id == id)?;
        self.list[p].hook = Some(hook);
        Some(p)
    }
}

impl Ui {
    /// Put a hook into the UI, after the hooks it has.
    pub fn add_hook(&mut self, hook: Box<dyn UiHook>) {
        let slot = self.hooks.slot(hook);
        self.hooks.list.push(slot);
    }

    /// Put a hook into the UI before the hooks it has: it sees the input
    /// first. This is for the host (rf-app's add-ins).
    pub fn add_hook_first(&mut self, hook: Box<dyn UiHook>) {
        let slot = self.hooks.slot(hook);
        self.hooks.list.insert(0, slot);
    }

    /// Take the first hook of type `T` out of the UI.
    pub fn take_hook<T: UiHook>(&mut self) -> Option<Box<dyn UiHook>> {
        let p = self.hooks.find::<T>()?;
        self.hooks.list.remove(p).hook
    }

    /// True when the UI has a hook of type `T` (a hook that is running
    /// now does not count: it is out of the UI).
    pub fn has_hook<T: UiHook>(&self) -> bool {
        self.hooks.find::<T>().is_some()
    }

    /// True when the UI has any hook.
    #[inline]
    pub fn has_hooks(&self) -> bool {
        !self.hooks.list.is_empty()
    }

    /// Run `f` with the first hook of type `T` and the UI. The hook is
    /// out of the UI while `f` runs and keeps its place. `None` when the
    /// UI has no such hook.
    pub fn with_hook<T: UiHook, R>(&mut self, f: impl FnOnce(&mut T, &mut Ui) -> R) -> Option<R> {
        let p = self.hooks.find::<T>()?;
        let id = self.hooks.list[p].id;
        let mut hook = self.hooks.list[p].hook.take()?;
        let result = (hook.as_mut() as &mut dyn Any).downcast_mut::<T>().map(|t| f(t, self));
        self.hooks.put_back(id, hook);
        result
    }

    /// Ask the hooks in order until one answers. Inside a hook's call
    /// only the hooks after it are asked.
    fn ask_hooks<R>(&mut self, mut ask: impl FnMut(&mut dyn UiHook, &mut Ui) -> Option<R>) -> Option<R> {
        let outer = self.hooks.running;
        let mut i = match outer {
            Some(id) => self.hooks.list.iter().position(|s| s.id == id).map_or(0, |p| p + 1),
            None => 0,
        };
        let mut answer = None;
        while i < self.hooks.list.len() {
            let id = self.hooks.list[i].id;
            if let Some(mut hook) = self.hooks.list[i].hook.take() {
                self.hooks.running = Some(id);
                answer = ask(hook.as_mut(), self);
                // (the call may have changed the list: find the slot again)
                i = self.hooks.put_back(id, hook).unwrap_or(i);
                if answer.is_some() {
                    break;
                }
            }
            i += 1;
        }
        self.hooks.running = outer;
        answer
    }

    /// Give `input` to the hooks. `Some`: a hook took it.
    pub(crate) fn hook_input(&mut self, input: &Input) -> Option<Vec<Action>> {
        self.ask_hooks(|hook, ui| hook.input(ui, input))
    }

    /// Give pasted text to the hooks. `Some`: a hook took it.
    pub(crate) fn hook_paste(&mut self, text: Option<&str>, html: Option<&str>) -> Option<Vec<Action>> {
        self.ask_hooks(|hook, ui| hook.paste(ui, text, html))
    }

    /// Tell the hooks that an update starts.
    pub(crate) fn hook_before_update(&mut self) {
        self.ask_hooks(|hook, ui| -> Option<()> {
            hook.before_update(ui);
            None
        });
    }

    /// Tell the hooks that the UI was updated.
    pub(crate) fn hook_updated(&mut self) {
        self.ask_hooks(|hook, ui| -> Option<()> {
            hook.updated(ui);
            None
        });
    }

    /// Queue an action: the next [`Ui::take_actions`] returns it. For a
    /// hook that makes actions outside `input` (rf-widgets: a search
    /// field's late change).
    pub fn push_action(&mut self, action: Action) {
        self.input.pending.push(action);
    }
}

#[cfg(test)]
mod tests {
    use crate::{Action, Input, Key, Modifiers, Ui, UiHook};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Keeps the key 'k' and the paste "mine", and counts the input it saw.
    struct Keep(Arc<AtomicUsize>);

    impl UiHook for Keep {
        fn input(&mut self, ui: &mut Ui, input: &Input) -> Option<Vec<Action>> {
            self.0.fetch_add(1, Ordering::Relaxed);
            // the hook is out of the UI now: input it gives goes straight in
            assert!(!ui.has_hook::<Keep>());
            drop(ui.input(Input::PointerLeave));
            matches!(input, Input::Key { key: Key::Char('k'), .. }).then(Vec::new)
        }
        fn paste(&mut self, _ui: &mut Ui, text: Option<&str>, _html: Option<&str>) -> Option<Vec<Action>> {
            (text == Some("mine")).then(Vec::new)
        }
    }

    /// Passes every event on and adds an action of its own to the answer.
    struct Adds(Arc<AtomicUsize>, Arc<AtomicUsize>);

    impl UiHook for Adds {
        fn input(&mut self, ui: &mut Ui, input: &Input) -> Option<Vec<Action>> {
            self.0.fetch_add(1, Ordering::Relaxed);
            let mut actions = ui.input(input.clone());
            actions.push(Action { name: "added".into(), event: "emit", ..Action::default() });
            Some(actions)
        }
        fn updated(&mut self, _ui: &mut Ui) {
            self.1.fetch_add(1, Ordering::Relaxed);
        }
    }

    fn ui() -> Ui {
        let mut ui = Ui::with_threads(1);
        let root = ui.load_markup(r#"<box style="width: 100; height: 100"/>"#).unwrap();
        ui.set_root(root).unwrap();
        ui.update(100.0, 100.0);
        ui
    }

    fn key(c: char) -> Input {
        Input::Key { key: Key::Char(c), pressed: true, mods: Modifiers::default() }
    }

    #[test]
    fn the_hook_sees_input_and_pastes_first() {
        let mut ui = ui();
        let seen = Arc::new(AtomicUsize::new(0));
        assert!(!ui.has_hooks());
        ui.add_hook(Box::new(Keep(seen.clone())));
        assert!(ui.input(key('k')).is_empty());
        drop(ui.input(key('x')));
        assert!(ui.paste(Some("mine"), None).is_empty());
        assert!(ui.has_hook::<Keep>());
        assert!(ui.take_hook::<Keep>().is_some());
        assert_eq!(seen.load(Ordering::Relaxed), 2);
        assert!(!ui.has_hooks());
    }

    #[test]
    fn two_hooks_take_turns_in_order() {
        let mut ui = ui();
        let (first, second, updates) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        // (the widgets come in first, the host's tools later and in front)
        ui.add_hook(Box::new(Adds(second.clone(), updates.clone())));
        ui.add_hook_first(Box::new(Keep(first.clone())));
        // the first hook keeps 'k': the second never sees it
        assert!(ui.input(key('k')).is_empty());
        assert_eq!((first.load(Ordering::Relaxed), second.load(Ordering::Relaxed)), (1, 1), "the second saw only the pointer event the first one made");
        // another key goes on to the second hook, which answers
        let actions = ui.input(key('x'));
        assert_eq!(actions.iter().filter(|a| &*a.name == "added").count(), 1);
        assert_eq!(first.load(Ordering::Relaxed), 2);
        // both are back in place, in order
        assert!(ui.has_hook::<Keep>() && ui.has_hook::<Adds>());
        assert_eq!(ui.with_hook(|_: &mut Keep, ui| ui.has_hook::<Adds>() && !ui.has_hook::<Keep>()), Some(true));
        // an update tells the hooks once
        ui.update(100.0, 100.0);
        assert_eq!(updates.load(Ordering::Relaxed), 1);
    }
}
