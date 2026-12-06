//! What the widget router needs from the groups that this build leaves out
//! (see the Cargo features). The router keeps one code path; the calls
//! into a missing group do nothing and are inlined away.

use renderfi::TypeId;

/// A type id no node has: the widgets of a missing group are never found.
pub(crate) const NO_TYPE: TypeId = TypeId(u32::MAX);

/// The data-grid's part of the router, when the `data-grid` feature is off.
#[cfg(not(feature = "data-grid"))]
pub(crate) mod datagrid {
    use crate::Widgets;
    use renderfi::{Action, Error, Input, NodeId, Ui};

    /// Action names no node sends (there is no data-grid).
    pub(crate) const INTERNAL_ACTION: &str = "widget:data-grid-missing";
    pub(crate) const EDITOR_SUBMIT: &str = "widget:data-grid-missing-submit";

    pub(crate) struct GridEditor;

    impl Widgets {
        #[inline]
        pub(crate) fn data_grid_escape(&mut self, _ui: &mut Ui) -> bool {
            false
        }
        #[inline]
        pub(crate) fn data_grid_press(&mut self, _ui: &mut Ui, _hit: NodeId) {}
        #[inline]
        pub(crate) fn data_grids_after_input(&mut self, _ui: &mut Ui, _actions: &mut Vec<Action>) {}
        #[inline]
        pub(crate) fn data_grids_sync(&mut self, _ui: &mut Ui) -> bool {
            false
        }
        #[inline]
        pub(crate) fn data_grid_tab(&mut self, _ui: &mut Ui, _forward: bool) -> bool {
            false
        }
        #[inline]
        pub(crate) fn data_grid_tab_landed(&mut self, _ui: &mut Ui, _before: Option<NodeId>, _forward: bool) {}
        #[inline]
        pub(crate) fn find_data_grids(&mut self, _ui: &mut Ui, _grids: Vec<NodeId>) {}
        #[inline]
        pub(crate) fn grid_action(&mut self, _ui: &mut Ui, _a: &Action) -> Result<(), Error> {
            Ok(())
        }
        #[inline]
        pub(crate) fn grid_after_input(&mut self, _ui: &mut Ui, _actions: &mut Vec<Action>) {}
        #[inline]
        pub(crate) fn grid_focused(&self, _ui: &Ui) -> bool {
            false
        }
        #[inline]
        pub(crate) fn grid_frame(&mut self, _ui: &mut Ui) -> bool {
            false
        }
        #[inline]
        pub(crate) fn grid_pre_input(&mut self, _ui: &mut Ui, _event: &Input) -> Option<Vec<Action>> {
            None
        }
    }
}
