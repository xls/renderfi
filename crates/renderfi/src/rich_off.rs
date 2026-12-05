//! Without the `contenteditable` feature: `contenteditable` does nothing,
//! and these stand-ins of rich/ cost nothing.

use crate::clipboard::EditCommand;
use crate::input::{Key, Modifiers};
use crate::richtext::Clip;
use crate::{Action, NodeId, Rect, Ui};
use std::sync::Arc;

#[derive(Default)]
pub(crate) struct RichStore;

#[allow(clippy::unused_self)]
impl Ui {
    pub(crate) fn rich_sync(&mut self) {}
    pub(crate) fn rich_host_of(&self, _node: NodeId) -> Option<NodeId> {
        None
    }
    pub(crate) fn rich_focused(&self) -> Option<NodeId> {
        None
    }
    /// Always false without the `contenteditable` feature.
    pub fn is_contenteditable(&self, _node: NodeId) -> bool {
        false
    }
    pub(crate) fn rich_focus_changed(&mut self, _old: Option<NodeId>, _new: Option<NodeId>) {}
    pub(crate) fn rich_newer_markup(&self, _node: NodeId) -> Option<Arc<str>> {
        None
    }
    pub(crate) fn rich_access_text(&self, _node: NodeId) -> Option<String> {
        None
    }
    pub(crate) fn rich_access_caret(&self, _node: NodeId) -> Option<usize> {
        None
    }
    pub(crate) fn rich_pointer_down(&mut self, _hit: Option<NodeId>, _x: f32, _y: f32, _mods: Modifiers) -> bool {
        false
    }
    pub(crate) fn rich_drag(&mut self, _x: f32, _y: f32) {}
    pub(crate) fn rich_pointer_up(&mut self) {}
    pub(crate) fn rich_key(&mut self, _key: &Key, _mods: Modifiers) -> Vec<Action> {
        Vec::new()
    }
    pub(crate) fn rich_text(&mut self, _s: &str) -> Option<Vec<Action>> {
        None
    }
    pub(crate) fn rich_preedit(&mut self, _text: String) -> bool {
        false
    }
    pub(crate) fn rich_finish_preedit(&mut self) -> Vec<Action> {
        Vec::new()
    }
    pub(crate) fn rich_paste(&mut self, _text: Option<&str>, _html: Option<&str>) -> Option<Vec<Action>> {
        None
    }
    pub(crate) fn rich_drop(&mut self, _x: f32, _y: f32, _mime: &str, _data: &[u8]) -> Option<Vec<Action>> {
        None
    }
    pub(crate) fn rich_edit_command(&mut self, _cmd: EditCommand) -> Option<Vec<Action>> {
        None
    }
    pub(crate) fn rich_selected_text(&self) -> Option<String> {
        None
    }
    pub(crate) fn rich_clip(&self, _host: NodeId) -> Option<Clip> {
        None
    }
    pub(crate) fn rich_ime_area(&self) -> Option<Rect> {
        None
    }
    pub(crate) fn rich_reveal(&mut self) {}
    pub(crate) fn rich_filter_actions(&self, _out: &mut Vec<Action>) {}
}
