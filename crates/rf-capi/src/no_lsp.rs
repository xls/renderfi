//! Without the `lsp` feature: no language servers. The calls the rest of
//! the library makes do nothing (the C functions are rf-gen's stubs).

use crate::generated::RfContext;
use renderfi::Ui;

#[inline]
pub(crate) fn update(_context: RfContext, _ui: &mut Ui) {}

#[cfg(feature = "code-editor")]
#[inline]
pub(crate) fn handle(_context: RfContext, _ui: &mut Ui, _node: renderfi::NodeId, _event: &rf_widgets::code::CodeEvent) {}

#[inline]
pub(crate) fn forget(_context: RfContext) {}
