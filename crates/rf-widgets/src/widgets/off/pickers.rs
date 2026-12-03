//! The date, time and colour pickers when the `pickers` feature is off:
//! the names and calls the router uses, doing nothing. No node is ever a
//! picker, so no calendar or colour popup ever opens.

use super::{Names, Widgets};
use crate::off::NO_TYPE;
use renderfi::{Action, Context, Error, Key, Modifiers, NodeId, TypeId, Ui};

impl Widgets {
    #[inline]
    pub(crate) fn calendar_click(&mut self, _ui: &mut Ui, _node: NodeId) -> Result<(), Error> {
        Ok(())
    }
    #[inline]
    pub(crate) fn calendar_key(&mut self, _ui: &mut Ui, _key: &Key, _mods: Modifiers) -> bool {
        false
    }
    #[inline]
    pub(crate) fn date_button(&mut self, _ui: &mut Ui, _button: NodeId) -> Result<(), Error> {
        Ok(())
    }
    #[inline]
    pub(crate) fn date_commit(&mut self, _ui: &mut Ui, _picker: NodeId) -> Result<(), Error> {
        Ok(())
    }
    #[inline]
    pub(crate) fn date_key(&mut self, _ui: &mut Ui, _input: NodeId, _key: &Key) -> bool {
        false
    }
    #[inline]
    pub(crate) fn date_typed(&mut self, _ui: &mut Ui, _input: NodeId, _submit: bool) -> Result<(), Error> {
        Ok(())
    }
    #[inline]
    pub(crate) fn time_key(&mut self, _ui: &mut Ui, _picker: NodeId, _key: &Key) -> Result<bool, Error> {
        Ok(false)
    }
    #[inline]
    pub(crate) fn open_color(&mut self, _ui: &mut Ui, _picker: NodeId) -> Result<(), Error> {
        Ok(())
    }
    #[inline]
    pub(crate) fn color_pick(&mut self, _ui: &mut Ui, _a: &Action) -> Result<(), Error> {
        Ok(())
    }
    #[inline]
    pub(crate) fn color_hex(&mut self, _ui: &mut Ui, _a: &Action) -> Result<(), Error> {
        Ok(())
    }
}

/// Never called: no node is a picker.
pub(crate) fn no_sync(_ui: &mut Ui, _n: &Names, _picker: NodeId) -> Result<(), Error> {
    Ok(())
}

pub(crate) fn no_register(_ctx: &mut Context) -> Result<(), Error> {
    Ok(())
}

pub(crate) mod date_picker {
    use super::*;
    pub(crate) use super::{no_register as register, no_sync as sync};

    #[derive(Clone, Copy)]
    pub(crate) struct DateNames {
        pub picker: TypeId,
        pub input: TypeId,
    }

    impl DateNames {
        pub(crate) fn new(_ui: &Ui) -> Result<DateNames, Error> {
            Ok(DateNames { picker: NO_TYPE, input: NO_TYPE })
        }
    }

    pub(crate) struct Calendar;
}

pub(crate) mod time_picker {
    use super::*;
    pub(crate) use super::{no_register as register, no_sync as sync};

    #[derive(Clone, Copy)]
    pub(crate) struct TimeNames {
        pub picker: TypeId,
        pub(crate) segment: TypeId,
    }

    impl TimeNames {
        pub(crate) fn new(_ui: &Ui) -> Result<TimeNames, Error> {
            Ok(TimeNames { picker: NO_TYPE, segment: NO_TYPE })
        }
    }
}

pub(crate) mod color {
    pub(crate) use super::no_sync as sync;
}

pub(crate) mod color_popup {
    pub(crate) struct Picker;
}
