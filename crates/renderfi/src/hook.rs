//! [`UiHook`]: one slot in a `Ui` for code of the host. The host (rf-app)
//! keeps its add-ins there, such as the developer tools, so that they go
//! wherever the UI goes and see its input first. A UI without a hook pays
//! one branch per input event.

use crate::{Input, Ui};
use std::any::Any;

/// Code of the host that lives in a [`Ui`] ([`Ui::set_hook`]). It sees
/// each input event ([`Ui::input`]) and each paste ([`Ui::paste`]) before
/// the UI does, and can keep it. While a hook method runs, the hook is
/// out of the UI: input that the hook gives to the UI goes straight in.
pub trait UiHook: Any + Send {
    /// An input event, before the UI handles it. True: the hook used it,
    /// and the UI does not see it.
    fn input(&mut self, ui: &mut Ui, input: &Input) -> bool;

    /// Pasted text, before the UI takes it. True: the hook used it.
    fn paste(&mut self, _ui: &mut Ui, _text: Option<&str>, _html: Option<&str>) -> bool {
        false
    }
}

impl Ui {
    /// Put the host's hook into the UI, or take it out with `None`.
    /// Returns the hook that was there.
    pub fn set_hook(&mut self, hook: Option<Box<dyn UiHook>>) -> Option<Box<dyn UiHook>> {
        std::mem::replace(&mut self.hook, hook)
    }

    /// Take the hook out of the UI (put it back with [`Ui::set_hook`]).
    pub fn take_hook(&mut self) -> Option<Box<dyn UiHook>> {
        self.hook.take()
    }

    /// The hook, when the UI has one.
    pub fn hook(&self) -> Option<&dyn UiHook> {
        self.hook.as_deref()
    }

    /// True when the UI has a hook.
    #[inline]
    pub fn has_hook(&self) -> bool {
        self.hook.is_some()
    }

    /// Give `input` to the hook. True when the hook used it.
    pub(crate) fn hook_input(&mut self, input: &Input) -> bool {
        let Some(mut hook) = self.hook.take() else { return false };
        let used = hook.input(self, input);
        self.restore_hook(hook);
        used
    }

    /// Give pasted text to the hook. True when the hook used it.
    pub(crate) fn hook_paste(&mut self, text: Option<&str>, html: Option<&str>) -> bool {
        let Some(mut hook) = self.hook.take() else { return false };
        let used = hook.paste(self, text, html);
        self.restore_hook(hook);
        used
    }

    /// Put the hook back after a call, unless the call put a new one in.
    fn restore_hook(&mut self, hook: Box<dyn UiHook>) {
        if self.hook.is_none() {
            self.hook = Some(hook);
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{Input, Key, Modifiers, Ui, UiHook};

    /// Keeps the key 'k' and the paste "mine", and counts the input it saw.
    struct Keep(usize);

    impl UiHook for Keep {
        fn input(&mut self, ui: &mut Ui, input: &Input) -> bool {
            self.0 += 1;
            // the hook is out of the UI now: input it gives goes straight in
            assert!(!ui.has_hook());
            drop(ui.input(Input::PointerLeave));
            matches!(input, Input::Key { key: Key::Char('k'), .. })
        }
        fn paste(&mut self, _ui: &mut Ui, text: Option<&str>, _html: Option<&str>) -> bool {
            text == Some("mine")
        }
    }

    #[test]
    fn the_hook_sees_input_and_pastes_first() {
        let mut ui = Ui::with_threads(1);
        let root = ui.load_markup(r#"<box style="width: 100; height: 100"/>"#).unwrap();
        ui.set_root(root).unwrap();
        ui.update(100.0, 100.0);
        assert!(ui.set_hook(Some(Box::new(Keep(0)))).is_none());
        let key = |c| Input::Key { key: Key::Char(c), pressed: true, mods: Modifiers::default() };
        assert!(ui.input(key('k')).is_empty());
        drop(ui.input(key('x')));
        assert!(ui.paste(Some("mine"), None).is_empty());
        let mut hook = ui.take_hook().expect("still there");
        let seen = (hook.as_mut() as &mut dyn std::any::Any).downcast_mut::<Keep>().unwrap().0;
        assert_eq!(seen, 2);
        assert!(!ui.has_hook());
    }
}

