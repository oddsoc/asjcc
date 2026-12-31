//  SPDX-License-Identifier: MIT
/*
 *  Copyright (c) 2025 Andrew Scott-Jones
 *
 *  Permission is hereby granted, free of charge, to any person obtaining a
 *  copy of this software and associated documentation files (the "Software"),
 *  to deal in the Software without restriction, including without limitation
 *  the rights to use, copy, modify, merge, publish, distribute, sublicense,
 *  and/or sell copies of the Software, and to permit persons to whom the
 *  Software is furnished to do so, subject to the following conditions:
 *
 *  The above copyright notice and this permission notice shall be included in
 *  all copies or substantial portions of the Software.
 *
 *  THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS
 *  OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
 *  FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
 *  AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
 *  LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING
 *  FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER
 *  DEALINGS IN THE SOFTWARE.
 */

// Makes a function whose last act is to call another jump to it instead, so that the
// other one returns straight to where this was called from. What this one had on the
// stack has gone by then, so nothing which the other could use can be there.

use std::collections::HashMap;

use crate::air::block_order::never_returns;
use crate::air::optimise::is_interchangeable;
use crate::air::*;
use crate::air::{cfg, ssa};

// How many arguments there are always registers for, whatever the target is.
const MAX_INTS: usize = 6;
const MAX_FPS: usize = 8;

fn is_local(air: &AirArena, id: AirId) -> bool {
    matches!(air[id], Air::Operand(Operand::Pseudo { .. }))
}

fn is_same(air: &AirArena, a: AirId, b: AirId) -> bool {
    match (&air[a], &air[b]) {
        (
            Air::Operand(Operand::Pseudo { name: a, .. }),
            Air::Operand(Operand::Pseudo { name: b, .. }),
        ) => a == b,
        _ => false,
    }
}

// Whether something else could have the address of what's on the stack.
fn shares_stack(air: &AirArena, body: &[AirId]) -> bool {
    air.ops(body).any(|op| match op {
        Op::GetAddr { src, .. } => is_local(air, *src),
        Op::GetStack { .. } | Op::VaStart { .. } => true,
        _ => false,
    })
}

// Whether all of the arguments go in registers.
fn has_simple_args(
    air: &AirArena,
    args: &[AirId],
    nr_named: Option<usize>,
    is_purecap: bool,
) -> bool {
    let types: Vec<TypeRef> =
        args.iter().map(|arg| air.operand_type(*arg)).collect();
    let nr_fp = types.iter().filter(|ty| is_fp_type(ty)).count();
    let nr_int = types.len() - nr_fp;
    let has_room = match nr_named {
        None => nr_int <= MAX_INTS && nr_fp <= MAX_FPS,
        // These can put either kind in the same registers, or with capabilities on
        // the stack.
        Some(_) => !is_purecap && types.len() <= MAX_INTS,
    };
    has_room && types.iter().all(fits_in_register)
}

// Whether all that's done after a call is to return what it did.
fn is_last(
    air: &AirArena,
    body: &[AirId],
    labels: &HashMap<usize, usize>,
    call: usize,
) -> bool {
    let Some(Op::Call { ty, dst, .. }) = air.op(body[call]) else {
        return false;
    };
    let mut result = *dst;
    let mut pos = call + 1;

    // There's only so far that this could go without repeating something.
    for _ in 0..body.len() {
        let Some(id) = body.get(pos) else {
            return false;
        };
        match air.op(*id) {
            None => {}
            Some(Op::Jump(label)) => {
                pos = labels[&air.label(*label).unwrap()];
            }
            Some(Op::Copy { src, dst })
                if result.is_some_and(|result| is_same(air, *src, result))
                    && is_local(air, *dst)
                    && is_interchangeable(
                        &air.operand_type(*src),
                        &air.operand_type(*dst),
                    ) =>
            {
                result = Some(*dst);
            }
            Some(Op::Return(_, None)) => return true,
            Some(Op::Return(return_ty, Some(value))) => {
                return is_unqualified_match(ty, return_ty)
                    && result
                        .is_some_and(|result| is_same(air, *value, result));
            }
            _ => return false,
        }
        pos += 1;
    }
    false
}

// This has to come after the phis have been removed, as only then is it clear what's
// done after a call.
pub fn run(stage: &mut AirStage, is_purecap: bool) {
    ssa::remove_phis(stage);
    stage.air.update_functions(|air, _, body| {
        // Going back to one of its own calls needs the frame too.
        if shares_stack(air, body) || cfg::can_go_back(air, body) {
            return;
        }
        let labels: HashMap<usize, usize> = body
            .iter()
            .enumerate()
            .filter_map(|(pos, id)| Some((air.label(*id)?, pos)))
            .collect();
        let mut changed = false;

        for pos in 0..body.len() {
            let Some(Op::Call {
                ty,
                func,
                args,
                nr_named,
                ..
            }) = air.op(body[pos])
            else {
                continue;
            };
            // It's more useful for a debugger to see what called abort().
            if (is_void_type(ty) || fits_in_register(ty))
                && !never_returns(air, *func)
                && has_simple_args(air, args, *nr_named, is_purecap)
                && is_last(air, body, &labels, pos)
            {
                let call = Op::TailCall {
                    func: *func,
                    args: args.clone(),
                    nr_named: *nr_named,
                };
                body[pos] = air.new_op(call);
                changed = true;
            }
        }
        if changed {
            cfg::remove_unreachable_blocks(air, body);
            cfg::remove_useless_labels(air, body);
        }
    });
}
