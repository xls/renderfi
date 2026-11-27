//! The property-grid when the `property-grid` feature is off: the names
//! and calls the router uses, doing nothing. No node is ever a grid.

use super::super::Widgets;
use crate::off::NO_TYPE;
use renderfi::{Action, Context, Error, Key, Modifiers, NodeId, TypeId, Ui};

#[derive(Clone, Copy)]
pub(crate) struct GridNames {
    pub grid: TypeId,
}

impl GridNames {
    pub(crate) fn new(_ui: &Ui) -> Result<GridNames, Error> {
        Ok(GridNames { grid: NO_TYPE })
    }
}

pub(crate) struct PropertyGrid;

/// Only the fields the router touches.
#[derive(Default)]
pub(crate) struct Gesture {
    pub pointer_down: bool,
    pub inbox: Vec<Action>,
}

pub(crate) fn register(_ctx: &mut Context) -> Result<(), Error> {
    Ok(())
}

impl Widgets {
    #[inline]
    pub(crate) fn find_prop_grids(&mut self, _ui: &mut Ui, _nodes: &[NodeId]) {}
    #[inline]
    pub(crate) fn prop_action(&mut self, _ui: &mut Ui, _a: &Action) -> Result<(), Error> {
        Ok(())
    }
    #[inline]
    pub(crate) fn prop_after_input(&mut self, _ui: &mut Ui) {}
    #[inline]
    pub(crate) fn prop_context_menu(&mut self, _ui: &mut Ui, _x: f32, _y: f32) -> Result<(), Error> {
        Ok(())
    }
    #[inline]
    pub(crate) fn prop_edit_key(&mut self, _ui: &mut Ui, _key: &Key, _mods: Modifiers) -> bool {
        false
    }
    #[inline]
    pub(crate) fn prop_escape(&mut self, _ui: &mut Ui) {}
    #[inline]
    pub(crate) fn prop_grids_frame(&mut self, _ui: &mut Ui) -> bool {
        false
    }
    #[inline]
    pub(crate) fn prop_key(&mut self, _ui: &mut Ui, _focus: NodeId, _key: &Key, _mods: Modifiers) -> Option<bool> {
        None
    }
}
