//! Batches: many tree changes in one call (`rfApplyCommands`), so a script
//! host or a ctypes binding pays the cost of crossing the boundary once.
//! The commands become one transaction, routed like every other change.

use crate::generated::*;
use crate::create::style_plan;
use crate::{ctx_ref, err, fail, guard, submit_ops, value_from_c};
use renderfi::{Atom, NodeId, Op, Value};

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfApplyCommands(context: RfContext, pCommands: *const RfCommand, commandCount: u32, pNodes: *mut RfNode) -> RfResult {
    guard(|| {
        let Some(c) = (unsafe { ctx_ref(context) }) else { return RF_ERROR_INVALID_HANDLE };
        if pCommands.is_null() && commandCount > 0 {
            return RF_ERROR_INVALID_ARGUMENT;
        }
        let cmds = if commandCount == 0 { &[][..] } else { unsafe { std::slice::from_raw_parts(pCommands, commandCount as usize) } };

        // check every command first, so a bad batch changes nothing (and reserves no ids)
        let mut values: Vec<Value> = Vec::new();
        let mut styles: Vec<Vec<(Atom, Value)>> = Vec::new();
        for (i, cmd) in cmds.iter().enumerate() {
            let bad = |what: &str| fail(RF_ERROR_INVALID_ARGUMENT, format!("rfApplyCommands: command {i}: {what}"));
            if cmd.sType != RF_STRUCTURE_TYPE_COMMAND {
                return bad("sType must be RF_STRUCTURE_TYPE_COMMAND");
            }
            for r in [cmd.nodeRef, cmd.otherRef] {
                if r != 0 && (r as usize > i || cmds[r as usize - 1].r#type != RF_COMMAND_CREATE_NODE) {
                    return bad("a node reference must name an earlier CREATE_NODE command (its index + 1)");
                }
            }
            match cmd.r#type {
                RF_COMMAND_CREATE_NODE if c.remote.find_type(Atom(cmd.name)).is_none() => {
                    return fail(RF_ERROR_UNKNOWN_TYPE, format!("rfApplyCommands: command {i}: no type with that name"));
                }
                RF_COMMAND_SET_PROPERTY => match value_from_c(&cmd.value) {
                    Some(v) => values.push(v),
                    None => return bad("bad value"),
                },
                RF_COMMAND_SET_STYLE => {
                    let Some(Value::String(css)) = value_from_c(&cmd.value) else { return bad("SET_STYLE needs a STRING value") };
                    // the type of the node tells what its CSS may say
                    let ty = if cmd.nodeRef != 0 {
                        c.remote.find_type(Atom(cmds[cmd.nodeRef as usize - 1].name))
                    } else if c.is_owner() && !c.is_busy() {
                        unsafe { c.ui() }.context().node(NodeId(cmd.node)).map(|n| n.ty)
                    } else {
                        return fail(RF_ERROR_WRONG_THREAD, format!("rfApplyCommands: command {i}: SET_STYLE needs a node of this batch (nodeRef) off the owner thread"));
                    };
                    let Some(ty) = ty else { return fail(RF_ERROR_INVALID_HANDLE, format!("rfApplyCommands: command {i}: no such node")) };
                    match style_plan(c, ty, &css, &format!("rfApplyCommands: command {i}")) {
                        Ok(p) => styles.push(p),
                        Err(r) => return r,
                    }
                }
                RF_COMMAND_CREATE_NODE..=RF_COMMAND_SET_ROOT => {}
                _ => return bad("unknown command type"),
            }
        }

        // then build the ops; created nodes get their ids now, valid at once
        let mut tx = c.remote.transaction();
        let mut made: Vec<u64> = vec![0; cmds.len()];
        let mut values = values.into_iter();
        let mut styles = styles.into_iter();
        // the command each op came from (a SET_STYLE makes many ops)
        let mut op_command: Vec<usize> = Vec::new();
        let pick = |handle: RfNode, r: u32, made: &[u64]| NodeId(if r == 0 { handle } else { made[r as usize - 1] });
        for (i, cmd) in cmds.iter().enumerate() {
            let (node, other) = (pick(cmd.node, cmd.nodeRef, &made), pick(cmd.other, cmd.otherRef, &made));
            match cmd.r#type {
                RF_COMMAND_CREATE_NODE => made[i] = tx.create(Atom(cmd.name)).0,
                RF_COMMAND_DESTROY_NODE => tx.push(Op::Destroy(node)),
                RF_COMMAND_APPEND_CHILD => tx.push(Op::Append { parent: node, child: other }),
                RF_COMMAND_INSERT_CHILD => tx.push(Op::Insert { parent: node, index: cmd.index as usize, child: other }),
                RF_COMMAND_DETACH_NODE => tx.push(Op::Detach(node)),
                RF_COMMAND_SET_ROOT => tx.push(Op::SetRoot(node)),
                RF_COMMAND_SET_STYLE => styles.next().unwrap_or_default().into_iter().for_each(|(prop, value)| tx.push(Op::Set { node, prop, value })),
                _ => tx.push(Op::Set { node, prop: Atom(cmd.name), value: values.next().unwrap_or(Value::Null) }),
            }
            op_command.resize(tx.ops().len(), i);
        }
        made.iter().filter(|&&m| m != 0).for_each(|&m| crate::owner::track(c, || crate::owner::Reg::Node(NodeId(m))));
        if !pNodes.is_null() {
            unsafe { std::ptr::copy_nonoverlapping(made.as_ptr(), pNodes, made.len()) };
        }
        match submit_ops(c, tx.into_ops()) {
            Ok(r) => r,
            Err(e) => fail(err(&e.error), format!("rfApplyCommands: command {} failed: {}", op_command[e.index], e.error)),
        }
    })
}
