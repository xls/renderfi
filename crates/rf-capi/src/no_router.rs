//! Without the `router` feature: no router. The calls the rest of the
//! library makes do nothing (the C functions are rf-gen's stubs).

use crate::generated::RfContext;
use renderfi::{Action, Input, Ui};
use std::collections::VecDeque;

#[inline]
pub(crate) fn register(_ui: &mut Ui) {}

#[inline]
pub(crate) fn forget(_context: RfContext) {}

#[inline]
pub(crate) fn input(_context: RfContext, _ui: &mut Ui, _input: &Input) -> Option<Vec<Action>> {
    None
}

#[inline]
pub(crate) fn actions(_context: RfContext, _ui: &mut Ui, _actions: &mut Vec<Action>) {}

#[inline]
pub(crate) fn update(_context: RfContext, _ui: &mut Ui, _queue: &mut VecDeque<Action>) {}
