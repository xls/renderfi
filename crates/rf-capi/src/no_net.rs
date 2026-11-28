//! Without the `net` feature: no network layer. The calls the rest of the
//! library makes do nothing (the C functions are rf-gen's stubs).

use crate::generated::RfContext;
use renderfi::{Action, Ui};
use std::collections::VecDeque;

#[inline]
pub(crate) fn update(_context: RfContext, _ui: &mut Ui, _queue: &mut VecDeque<Action>) {}

#[inline]
pub(crate) fn forget(_context: RfContext) {}
