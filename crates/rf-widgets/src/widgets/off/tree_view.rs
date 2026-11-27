//! The tree-view when the `tree-view` feature is off: the names and calls
//! the router uses, doing nothing. No node is ever a tree-view.

use super::super::Widgets;
use crate::off::NO_TYPE;
use renderfi::{Action, Context, Error, Key, Modifiers, NodeId, TypeId, Ui};

#[derive(Clone, Copy)]
pub(crate) struct TreeNames {
    pub view: TypeId,
}

impl TreeNames {
    pub(crate) fn new(_ui: &Ui) -> Result<TreeNames, Error> {
        Ok(TreeNames { view: NO_TYPE })
    }
}

pub(crate) struct TreeView;

pub(crate) fn register(_ctx: &mut Context) -> Result<(), Error> {
    Ok(())
}

impl Widgets {
    #[inline]
    pub(crate) fn cancel_rename(&mut self, _ui: &mut Ui) {}
    #[inline]
    pub(crate) fn commit_rename(&mut self, _ui: &mut Ui) -> Result<(), Error> {
        Ok(())
    }
    #[inline]
    pub(crate) fn rename_ended(&mut self, _ui: &mut Ui) -> bool {
        false
    }
    #[inline]
    pub(crate) fn find_trees(&mut self, _ui: &mut Ui, _nodes: &[NodeId]) {}
    #[inline]
    pub(crate) fn tree_column_resize(&mut self, _ui: &mut Ui, _a: &Action) -> Result<(), Error> {
        Ok(())
    }
    #[inline]
    pub(crate) fn tree_column_sort(&mut self, _ui: &mut Ui, _a: &Action) -> Result<(), Error> {
        Ok(())
    }
    #[inline]
    pub(crate) fn tree_escape(&mut self, _ui: &mut Ui) -> bool {
        false
    }
    #[inline]
    pub(crate) fn tree_focused(&self, _ui: &Ui) -> bool {
        false
    }
    #[inline]
    pub(crate) fn tree_key(&mut self, _ui: &mut Ui, _node: NodeId, _key: &Key, _mods: Modifiers) -> Result<bool, Error> {
        Ok(false)
    }
    #[inline]
    pub(crate) fn tree_pointer(&mut self, _ui: &mut Ui, _a: &Action) -> Result<(), Error> {
        Ok(())
    }
    #[inline]
    pub(crate) fn trees_after_input(&mut self, _ui: &mut Ui) {}
    #[inline]
    pub(crate) fn trees_frame(&mut self, _ui: &mut Ui) -> bool {
        false
    }
    #[inline]
    pub(crate) fn trees_wake_at(&self) -> Option<f64> {
        None
    }
    #[inline]
    pub(crate) fn tree_tab(&mut self, _ui: &mut Ui, _forward: bool) -> bool {
        false
    }
    #[inline]
    pub(crate) fn tree_tab_landed(&mut self, _ui: &mut Ui, _before: Option<NodeId>) {}
}
