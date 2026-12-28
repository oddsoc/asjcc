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

// Uses atomic objects. A processor can only do so for something which has the size
// of an integer or a pointer, so anything else is left to libatomic.

use super::*;
use crate::tokenising::AtomicFn;

// What a new value is made from the old one with.
type Change<'c, 'a> = &'c mut dyn FnMut(&mut TacGenerator<'a>, TacId) -> TacId;

// The type which an instruction uses an object as, if there is one. It's the type
// it already has, other than for floating point and structs.
fn unit_type(ty: &TypeRef) -> Option<TypeRef> {
    if is_int_type(ty) || is_pointer_type(ty) {
        return Some(unqualified_type(ty));
    }
    matches!(size_of(ty), 1 | 2 | 4 | 8).then(|| unsigned_type(size_of(ty)))
}

// Whether adding to a value is the same as adding to its bits.
fn is_plain_int(ty: &TypeRef) -> bool {
    is_int_type(ty) && !is_bool_type(ty) && !is_intcap_type(ty)
}

impl<'a> TacGenerator<'a> {
    fn atomic(
        &mut self,
        op: AtomicOp,
        ty: &TypeRef,
        ptr: TacId,
        value: Option<TacId>,
        expected: Option<TacId>,
        order: MemoryOrder,
    ) -> TacId {
        let dst = self.tmp_var(ty.clone());
        self.emit_op(Op::Atomic {
            op,
            ty: ty.clone(),
            ptr,
            value,
            expected,
            order,
            dst: (op != AtomicOp::Store).then_some(dst),
        });
        dst
    }

    // Something in memory which can be used as either of two types of the same
    // size, and its address.
    fn shared_object(&mut self, ty: &TypeRef) -> (TacId, TacId) {
        let object = Operand::Pseudo {
            ty: ty.clone(),
            name: self.tmp_name(),
            alignment: alignment_of(ty).max(size_of(ty).min(8)),
        };
        let object = self.operand(object);
        let address = self.address(Base::Object(object), ty);
        (object, address)
    }

    fn unit_value(
        &mut self,
        value: TacId,
        ty: &TypeRef,
        unit: &TypeRef,
    ) -> TacId {
        if ty == unit {
            return value;
        }
        let (object, src) = self.shared_object(ty);
        self.emit_copy(value, object);
        let dst = self.tmp_var(unit.clone());
        let ty = unit.clone();
        self.emit_op(Op::Load { ty, src, dst });
        dst
    }

    fn object_value(
        &mut self,
        src: TacId,
        ty: &TypeRef,
        unit: &TypeRef,
    ) -> TacId {
        if ty == unit {
            return src;
        }
        let (object, dst) = self.shared_object(ty);
        let ty = unit.clone();
        self.emit_op(Op::Store { ty, src, dst });
        object
    }

    // Calls a function from libatomic, which is given the size of the object.
    fn call_libatomic(
        &mut self,
        name: &str,
        ty: &TypeRef,
        pointers: &[TacId],
        orders: &[MemoryOrder],
        return_ty: TypeRef,
    ) -> TacId {
        let mut args =
            vec![self.integer(&long_type(false), size_of(ty) as u64)];
        args.extend(pointers);
        for order in orders {
            args.push(self.integer(&int_type(true), *order as u64));
        }

        let param_tys = args.iter().map(|arg| self.operand_type(*arg));
        let func_ty = function_type(param_tys.collect(), return_ty.clone());
        let func = self.operand(Operand::Sym(func_ty, name.to_string()));
        let result = self.tmp_var(return_ty.clone());
        self.emit_op(Op::Call {
            dst: (!is_void_type(&return_ty)).then_some(result),
            ty: return_ty,
            func,
            args,
            nr_named: None,
        });
        result
    }

    pub(super) fn atomic_load(
        &mut self,
        ptr: TacId,
        ty: &TypeRef,
        order: MemoryOrder,
    ) -> TacId {
        let ty = &unqualified_type(ty);
        if let Some(unit) = &unit_type(ty) {
            let op = AtomicOp::Load;
            let bits = self.atomic(op, unit, ptr, None, None, order);
            return self.object_value(bits, ty, unit);
        }

        let (object, address) = self.shared_object(ty);
        let args = [ptr, address];
        self.call_libatomic("__atomic_load", ty, &args, &[order], void_type());
        object
    }

    pub(super) fn atomic_store(
        &mut self,
        ptr: TacId,
        ty: &TypeRef,
        value: TacId,
        order: MemoryOrder,
    ) {
        let ty = &unqualified_type(ty);
        if let Some(unit) = &unit_type(ty) {
            let bits = self.unit_value(value, ty, unit);
            let op = AtomicOp::Store;
            self.atomic(op, unit, ptr, Some(bits), None, order);
            return;
        }

        let (object, address) = self.shared_object(ty);
        self.emit_copy(value, object);
        let args = [ptr, address];
        self.call_libatomic("__atomic_store", ty, &args, &[order], void_type());
    }

    fn atomic_exchange(
        &mut self,
        ptr: TacId,
        ty: &TypeRef,
        value: TacId,
        order: MemoryOrder,
    ) -> TacId {
        if let Some(unit) = &unit_type(ty) {
            let bits = self.unit_value(value, ty, unit);
            let op = AtomicOp::Exchange;
            let old = self.atomic(op, unit, ptr, Some(bits), None, order);
            return self.object_value(old, ty, unit);
        }

        let (new, new_address) = self.shared_object(ty);
        self.emit_copy(value, new);
        let (old, old_address) = self.shared_object(ty);
        let args = [ptr, new_address, old_address];
        let name = "__atomic_exchange";
        self.call_libatomic(name, ty, &args, &[order], void_type());
        old
    }

    // Stores a value if an object still has the expected one. Returns what it had,
    // and whether that was the same.
    fn replace_if_same(
        &mut self,
        ptr: TacId,
        unit: &TypeRef,
        expected: TacId,
        value: TacId,
    ) -> (TacId, TacId) {
        let seen = self.atomic(
            AtomicOp::CompareExchange,
            unit,
            ptr,
            Some(value),
            Some(expected),
            MemoryOrder::SeqCst,
        );
        let is_capability = abi().has_capabilities()
            && (is_pointer_type(unit) || is_intcap_type(unit));
        let is_same = if is_capability {
            let op = CapabilityOp::IsSame;
            self.capability_op(&int_type(true), op, seen, Some(expected))
        } else {
            self.binary(BinaryOp::Equal, unit, seen, expected)
        };
        (seen, is_same)
    }

    // Replaces what's expected with what was there if they aren't the same.
    fn compare_exchange(
        &mut self,
        ptr: TacId,
        ty: &TypeRef,
        expected_ptr: TacId,
        value: TacId,
    ) -> TacId {
        let Some(unit) = &unit_type(ty) else {
            let (new, new_address) = self.shared_object(ty);
            self.emit_copy(value, new);
            let args = [ptr, expected_ptr, new_address];
            let orders = [MemoryOrder::SeqCst; 2];
            let name = "__atomic_compare_exchange";
            return self.call_libatomic(name, ty, &args, &orders, bool_type());
        };

        let expected = self.tmp_var(ty.clone());
        self.emit_op(Op::Load {
            ty: ty.clone(),
            src: expected_ptr,
            dst: expected,
        });
        let expected = self.unit_value(expected, ty, unit);
        let new = self.unit_value(value, ty, unit);
        let (seen, is_same) = self.replace_if_same(ptr, unit, expected, new);

        let end = self.tac.new_label();
        self.jump_when(is_same, true, end);
        let src = self.object_value(seen, ty, unit);
        self.emit_op(Op::Store {
            ty: ty.clone(),
            src,
            dst: expected_ptr,
        });
        self.emit(end);
        self.cast(&int_type(true), &bool_type(), is_same)
    }

    // Changes an object, trying again if something else changed it first. Returns
    // the old value and the new one.
    fn atomic_change(
        &mut self,
        ptr: TacId,
        ty: &TypeRef,
        change: Change<'_, 'a>,
    ) -> (TacId, TacId) {
        let order = MemoryOrder::Relaxed;
        let retry = self.tac.new_label();

        let Some(unit) = &unit_type(ty) else {
            // What's expected is only written to by libatomic, as copying a long
            // double wouldn't keep its padding.
            let (old, old_address) = self.shared_object(ty);
            let args = [ptr, old_address];
            let name = "__atomic_load";
            self.call_libatomic(name, ty, &args, &[order], void_type());
            self.emit(retry);
            let new = change(self, old);
            let is_done = self.compare_exchange(ptr, ty, old_address, new);
            self.jump_when(is_done, false, retry);
            return (old, new);
        };

        let bits = self.tmp_var(unit.clone());
        let loaded = self.atomic(AtomicOp::Load, unit, ptr, None, None, order);
        self.emit_copy(loaded, bits);
        self.emit(retry);
        let expected = self.tmp_var(unit.clone());
        self.emit_copy(bits, expected);
        let old = self.object_value(expected, ty, unit);
        let new = change(self, old);
        let new_bits = self.unit_value(new, ty, unit);
        let (seen, is_same) =
            self.replace_if_same(ptr, unit, expected, new_bits);
        self.emit_copy(seen, bits);
        self.jump_when(is_same, false, retry);
        (old, new)
    }

    // Adds to an integer, or subtracts from it, and returns what it was. What's
    // added can have a larger type.
    fn atomic_add(
        &mut self,
        ptr: TacId,
        ty: &TypeRef,
        op: BinaryOp,
        by_ty: &TypeRef,
        mut by: TacId,
    ) -> TacId {
        let wide_ty = unsigned_type(size_of(by_ty).max(4));
        by = self.cast(by_ty, &wide_ty, by);
        if op == BinaryOp::Subtract {
            by = self.unary(UnaryOp::Negate, &wide_ty, by);
        }
        let by = self.cast(&wide_ty, ty, by);
        let order = MemoryOrder::SeqCst;
        self.atomic(AtomicOp::Add, ty, ptr, Some(by), None, order)
    }

    // Adds or subtracts one, and returns the old value and the new one.
    pub(super) fn atomic_step(
        &mut self,
        op: BinaryOp,
        ty: &TypeRef,
        ptr: TacId,
    ) -> (TacId, TacId) {
        if is_plain_int(ty) {
            let one = self.integer(ty, 1);
            let old = self.atomic_add(ptr, ty, op, ty, one);
            return (old, self.step(op, ty, old));
        }
        self.atomic_change(ptr, ty, &mut |this, old| this.step(op, ty, old))
    }

    // Does the operation of a compound assignment, which has its own type, and
    // returns the new value. The left operand is converted to its type first.
    pub(super) fn atomic_assign(
        &mut self,
        op: BinaryOp,
        ptr: TacId,
        ty: &TypeRef,
        [lhs_ty, rhs_ty, op_ty]: [&TypeRef; 3],
        rhs: TacId,
    ) -> TacId {
        let mut change = |this: &mut Self, old| {
            let lhs = this.cast(ty, lhs_ty, old);
            let result = this.binary(op, op_ty, lhs, rhs);
            this.cast(op_ty, ty, result)
        };

        let is_sum = matches!(op, BinaryOp::Add | BinaryOp::Subtract);
        if is_sum && is_plain_int(ty) && is_plain_int(op_ty) {
            let old = self.atomic_add(ptr, ty, op, rhs_ty, rhs);
            return change(self, old);
        }
        self.atomic_change(ptr, ty, &mut change).1
    }

    fn atomic_fetch(
        &mut self,
        op: BinaryOp,
        ptr: TacId,
        ty: &TypeRef,
        rhs: TacId,
    ) -> TacId {
        let is_sum = matches!(op, BinaryOp::Add | BinaryOp::Subtract);
        if is_sum && is_plain_int(ty) {
            return self.atomic_add(ptr, ty, op, ty, rhs);
        }

        let op_ty = if is_bool_type(ty) {
            int_type(true)
        } else {
            ty.clone()
        };
        let is_pointer = is_pointer_type(ty);
        let mut change = |this: &mut Self, old| {
            let lhs = this.cast(ty, &op_ty, old);
            let rhs = if is_pointer {
                rhs
            } else {
                this.cast(ty, &op_ty, rhs)
            };
            let result = this.binary(op, &op_ty, lhs, rhs);
            this.cast(&op_ty, ty, result)
        };
        self.atomic_change(ptr, ty, &mut change).0
    }

    // An order which isn't constant could be the strictest one.
    fn memory_order(&mut self, order: AstId) -> MemoryOrder {
        match const_int_value(self.ast, order) {
            Some(0) => MemoryOrder::Relaxed,
            Some(1 | 2) => MemoryOrder::Acquire,
            Some(3) => MemoryOrder::Release,
            Some(4) => MemoryOrder::AcquireRelease,
            _ => {
                self.expr_and_convert(order);
                MemoryOrder::SeqCst
            }
        }
    }

    pub(super) fn atomic_builtin(
        &mut self,
        result_ty: &TypeRef,
        function: AtomicFn,
        args: &[AstId],
    ) -> TacId {
        let (operands, orders) =
            args.split_at(args.len() - function.nr_orders());
        let vals: Vec<TacId> = operands
            .iter()
            .map(|&arg| self.expr_and_convert(arg))
            .collect();
        let orders: Vec<MemoryOrder> =
            orders.iter().map(|&arg| self.memory_order(arg)).collect();

        let object_ty = |this: &Self, arg: usize| {
            unqualified_type(&as_base_type(&this.type_of(args[arg])))
        };
        let op = match function {
            AtomicFn::ThreadFence | AtomicFn::SignalFence => {
                // The compiler's order is all that matters to a signal handler,
                // and a fence always keeps that.
                let order = if function == AtomicFn::ThreadFence {
                    orders[0]
                } else {
                    MemoryOrder::Relaxed
                };
                self.emit_op(Op::Fence(order));
                return self.tmp_var(result_ty.clone());
            }
            AtomicFn::IsLockFree => {
                let ty = object_ty(self, 1);
                let size = const_int_value(self.ast, args[0]);
                let is_free = matches!(size, Some(1 | 2 | 4 | 8))
                    || size == Some(size_of(&ty) as i128)
                        && unit_type(&ty).is_some();
                return self.integer(result_ty, is_free as u64);
            }
            AtomicFn::Load | AtomicFn::LoadPlain => {
                return self.atomic_load(vals[0], result_ty, orders[0]);
            }
            AtomicFn::Store | AtomicFn::StorePlain => {
                let ty = object_ty(self, 0);
                self.atomic_store(vals[0], &ty, vals[1], orders[0]);
                return self.tmp_var(result_ty.clone());
            }
            AtomicFn::Exchange => {
                let ty = object_ty(self, 0);
                return self.atomic_exchange(vals[0], &ty, vals[1], orders[0]);
            }
            AtomicFn::CompareExchange => {
                let ty = object_ty(self, 0);
                return self.compare_exchange(vals[0], &ty, vals[1], vals[2]);
            }
            AtomicFn::FetchAdd => BinaryOp::Add,
            AtomicFn::FetchSub => BinaryOp::Subtract,
            AtomicFn::FetchAnd => BinaryOp::And,
            AtomicFn::FetchOr => BinaryOp::Or,
            AtomicFn::FetchXor => BinaryOp::Xor,
        };
        self.atomic_fetch(op, vals[0], result_ty, vals[1])
    }
}
