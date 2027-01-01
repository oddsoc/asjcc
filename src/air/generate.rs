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

// Goes from the syntax tree to AIR.

use std::collections::{HashMap, HashSet};

use super::*;
use crate::abi::{STACK_ALIGNMENT, abi};
use crate::debug::{self, DebugBuilder, Storage};
use crate::expr::{
    AddressBase, const_address, const_int_value, convert_const,
    is_function_name, is_lvalue, is_static_literal,
};
use crate::preprocessing::Preprocessor;
use crate::tokenising::{CapabilityFn, Encoding, Token};

mod atomics;
mod complex;
mod variable_arrays;

use variable_arrays::is_type_spec;
pub use variable_arrays::length_name;

#[derive(Debug, Clone, Copy)]
enum Base {
    Object(AirId),
    // At an offset into an object.
    Part(AirId, usize),
    // What a pointer points at.
    Pointer(AirId),
}

// Part of what something with static storage starts with.
type StaticValue = (TypeRef, AirId);

// Where the value of an expression is, which can be a bit-field of a struct.
#[derive(Debug, Clone, Copy)]
struct Place {
    base: Base,
    bits: Option<BitField>,
}

impl From<Base> for Place {
    fn from(base: Base) -> Self {
        Self { base, bits: None }
    }
}

// What a jump in the program goes to.
#[derive(Debug, PartialEq, Eq, Hash)]
enum JumpTarget {
    Named(String),
    Case(AstId),
    // The end of a loop's body, and what comes after a loop or a switch.
    Continue(ScopeId),
    Break(ScopeId),
}

struct AirGenerator<'a> {
    ast: &'a AstArena<'a>,
    symtab: &'a SymTab,
    air: AirArena,
    // What's been generated of the current function.
    body: Vec<AirId>,
    tmp_idx: usize,
    // Those of the current function.
    labels: HashMap<JumpTarget, LabelId>,
    // The lengths which were worked out where a typedef was declared.
    typedef_lengths: HashSet<AstId>,
    // The name of a function is separate from a string which is the same.
    str_consts: HashMap<(Encoding, Vec<u8>, bool), usize>,
    // The compound literals with static storage which have been used.
    literals: Vec<AstId>,
    debug: Option<DebugBuilder<'a>>,
    // What's been made from an integer which can't hold a pointer.
    untagged: HashSet<AirId>,
    // What the complex numbers which have been worked out were made from.
    complex_parts: HashMap<AirId, [AirId; 2]>,
    keep_inline_definitions: bool,
}

// Also collects what a debugger needs if it's given the preprocessor, which
// knows where the code came from. The functions which can only be inlined are
// left out unless they're asked for.
pub fn generate(
    stage: &AstStage<'_>,
    preprocessor: Option<&Preprocessor>,
    keep_inline_definitions: bool,
) -> AirStage {
    let mut generator = AirGenerator {
        ast: &stage.arena,
        symtab: &stage.symtab,
        air: AirArena {
            keep_variables: preprocessor.is_some(),
            ..AirArena::default()
        },
        body: Vec::new(),
        tmp_idx: 0,
        labels: HashMap::new(),
        typedef_lengths: HashSet::new(),
        str_consts: HashMap::new(),
        literals: Vec::new(),
        debug: preprocessor.map(DebugBuilder::new),
        untagged: HashSet::new(),
        complex_parts: HashMap::new(),
        keep_inline_definitions,
    };
    for &id in &stage.root {
        generator.stmt_or_decl(id);
    }
    generator.symbols();

    let debug = generator.debug.map(|builder| {
        let symtab = &stage.symtab;
        let mut info = builder.info;
        info.scope_parents = symtab.scope_parents();
        info.enums = symtab
            .enums
            .iter()
            .filter(|(scope, _)| !symtab.has_parent(*scope))
            .map(|(_, ty)| ty.clone())
            .collect();
        info
    });
    AirStage {
        air: generator.air,
        debug,
    }
}

impl<'a> AirGenerator<'a> {
    // Records that what follows is from this offset into the source.
    fn emit_line(&mut self, offset: usize, scope: ScopeId) {
        self.emit_line_for(offset, scope, false);
    }

    fn emit_line_for(
        &mut self,
        offset: usize,
        scope: ScopeId,
        is_body_start: bool,
    ) {
        if let Some(place) = self.debug.as_mut().and_then(|d| d.place(offset)) {
            let line = self.alloc(Air::Meta(Meta::Line(Line {
                place,
                scope,
                is_body_start,
            })));
            self.emit(line);
        }
    }

    fn emit_stmt_line(&mut self, stmt: AstId) {
        if let Some(offset) = self.start_of_stmt(stmt) {
            self.emit_line(offset, self.ast[stmt].scope);
        }
    }

    // The condition of a loop is run again after the body, so has a line of its
    // own. Without a name to go by, it's taken to be where the loop is.
    fn emit_cond_line(
        &mut self,
        cond: AstId,
        offset: Option<usize>,
        scope: ScopeId,
    ) {
        let offset = self.ast.key_token(cond).map(|t| t.loc.start).or(offset);
        if let Some(offset) = offset {
            self.emit_line(offset, scope);
        }
    }

    // The debugger stops here for a breakpoint on the function.
    fn emit_body_start(&mut self, body: AstId, scope: ScopeId) {
        let AstKind::Block { body: stmts } = &self.ast[body].kind else {
            unreachable!()
        };
        let offset = stmts
            .iter()
            .find_map(|stmt| self.first_code(*stmt))
            .or_else(|| Some(self.ast.stmt_loc(body)?.end - 1));
        if let Some(offset) = offset {
            self.emit_line_for(offset, scope, true);
        }
    }

    fn debug_variable(
        &mut self,
        sym: SymId,
        name: &Token,
        ty: &TypeRef,
        is_param: bool,
    ) {
        let symtab = self.symtab;
        let symbol = &symtab[sym];
        let is_static = has_static_storage_duration(symtab, sym);
        let Some(debug) = &mut self.debug else {
            return;
        };

        let variable = debug::Variable {
            name: self.ast.token_str(name).to_string(),
            symbol: symtab.assembly_name(sym).to_string(),
            ty: ty.clone(),
            alignment: alignment_of(ty).max(symtab.alignment(sym)),
            scope: symbol.at_scope,
            place: debug.place(name.loc.start),
            storage: if !is_static {
                Storage::Stack(None)
            } else if symbol.is_thread_local {
                Storage::ThreadLocal
            } else {
                Storage::Static
            },
            is_param,
            is_global: has_linkage(symtab, sym)
                && symbol.storage_class != Some(StorageClass::Static),
        };

        // Those in functions belong to the one which is being generated.
        match debug.info.functions.last_mut() {
            Some(function) if symtab.has_parent(symbol.at_scope) => {
                function.variables.push(variable);
            }
            _ => debug.info.variables.push(variable),
        }
    }

    fn debug_function(
        &mut self,
        sym: SymId,
        name: &Token,
        node: &Ast,
        is_global: bool,
    ) {
        if let Some(debug) = &mut self.debug {
            let place = debug.place(name.loc.start);
            debug.info.functions.push(debug::Function {
                name: self.ast.token_str(name).to_string(),
                symbol: self.symtab.assembly_name(sym).to_string(),
                ty: node.ty.clone(),
                scope: node.scope,
                place,
                is_global,
                variables: Vec::new(),
                lengths: Vec::new(),
            });
        }
    }

    // Records where the length of an array is going to be.
    fn debug_length(&mut self, dimension: AstId) {
        if let Some(debug) = &mut self.debug
            && let Some(function) = debug.info.functions.last_mut()
        {
            function.lengths.push((length_name(dimension), None));
        }
    }

    fn debug_typedef(&mut self, name: &Token, node: &Ast) {
        if let Some(debug) = &mut self.debug {
            let place = debug.place(name.loc.start);
            debug.info.typedefs.push(debug::Typedef {
                name: self.ast.token_str(name).to_string(),
                ty: node.ty.clone(),
                place,
            });
        }
    }

    fn alloc(&mut self, air: Air) -> AirId {
        self.air.alloc(air)
    }

    fn emit_op(&mut self, op: Op) {
        let id = self.air.new_op(op);
        self.emit(id);
    }

    fn emit_copy(&mut self, src: AirId, dst: AirId) {
        self.emit_op(Op::Copy { src, dst });
    }

    // A copy which stays the same if the original changes.
    fn copy_of(&mut self, ty: &TypeRef, src: AirId) -> AirId {
        let dst = self.tmp_var(ty.clone());
        self.emit_copy(src, dst);
        dst
    }

    fn load(&mut self, ty: &TypeRef, src: AirId) -> AirId {
        let dst = self.tmp_var(ty.clone());
        let ty = ty.clone();
        self.emit_op(Op::Load { ty, src, dst });
        dst
    }

    fn store(&mut self, ty: &TypeRef, src: AirId, dst: AirId) {
        let ty = ty.clone();
        self.emit_op(Op::Store { ty, src, dst });
    }

    // Stores something at an offset into an object.
    fn store_part(&mut self, ty: &TypeRef, src: AirId, dst: AirId, off: usize) {
        let ty = ty.clone();
        self.emit_op(Op::CopyToOffset { ty, src, dst, off });
    }

    fn emit_unary(&mut self, op: UnaryOp, src: AirId, dst: AirId) {
        self.emit_op(Op::Unary { op, src, dst });
    }

    // Does something which has a result of this type.
    fn unary(&mut self, op: UnaryOp, ty: &TypeRef, src: AirId) -> AirId {
        let dst = self.tmp_var(ty.clone());
        self.emit_unary(op, src, dst);
        dst
    }

    // Does something with a left operand of this type.
    fn binary(
        &mut self,
        op: BinaryOp,
        ty: &TypeRef,
        lhs: AirId,
        rhs: AirId,
    ) -> AirId {
        if [lhs, rhs]
            .iter()
            .any(|id| is_complex_type(&self.operand_type(*id)))
        {
            return self.complex_op(op, lhs, rhs);
        }

        if op.is_comparison() {
            let dst = self.tmp_var(int_type(true));
            self.emit_binary(op, ty, lhs, rhs, dst);
            return dst;
        }

        let dst = self.tmp_var(ty.clone());
        if is_pointer_type(ty) {
            self.pointer_op(op, ty, lhs, rhs, dst);
        } else if is_intcap_type(ty) {
            self.intcap_op(op, ty, lhs, rhs, dst);
        } else {
            self.emit_binary(op, ty, lhs, rhs, dst);
        }
        dst
    }

    fn emit_binary(
        &mut self,
        op: BinaryOp,
        ty: &TypeRef,
        lhs: AirId,
        rhs: AirId,
        dst: AirId,
    ) {
        let ty = ty.clone();
        self.emit_op(Op::Binary {
            op,
            ty,
            lhs,
            rhs,
            dst,
        });
    }

    fn jump_when(&mut self, expr: AirId, when: bool, label: LabelId) {
        self.emit_op(Op::JumpIf { expr, when, label });
    }

    fn start_of_stmt(&self, stmt: AstId) -> Option<usize> {
        let loc = self.ast.stmt_loc(stmt);
        let loc = loc.or_else(|| Some(self.ast.key_token(stmt)?.loc));
        loc.map(|loc| loc.start)
    }

    fn type_of(&self, id: AstId) -> TypeRef {
        self.ast[id].ty.clone()
    }

    fn operand(&mut self, operand: Operand) -> AirId {
        self.air.new_operand(operand)
    }

    fn operand_type(&self, id: AirId) -> TypeRef {
        self.air.operand_type(id)
    }

    fn add_ptr(&mut self, lhs: AirId, rhs: AirId, scale: usize, dst: AirId) {
        self.emit_op(Op::AddPtr {
            lhs,
            rhs,
            scale,
            dst,
        });
    }

    // A constant of a floating point type.
    fn const_fp(&mut self, ty: &TypeRef, value: f64) -> AirId {
        self.operand(fp_constant(ty, LongDouble::from_f64(value)))
    }

    fn const_string(
        &mut self,
        encoding: Encoding,
        bytes: &[u8],
        is_function_name: bool,
    ) -> AirId {
        let key = (encoding, bytes.to_vec(), is_function_name);
        let idx = *self
            .str_consts
            .entry(key)
            .or_insert_with(|| self.air.new_label());

        let name = format!("{STRING_PREFIX}{idx}");
        self.operand(Operand::Sym(string_type(encoding, bytes), name))
    }

    fn label_for(&mut self, target: JumpTarget) -> LabelId {
        *self
            .labels
            .entry(target)
            .or_insert_with(|| self.air.new_label())
    }

    fn named_label(&mut self, name: &Token) -> LabelId {
        let name = self.ast.token_str(name).to_string();
        self.label_for(JumpTarget::Named(name))
    }

    fn continue_label(&mut self, scope: ScopeId) -> LabelId {
        let scope = self.symtab.upto(scope, &[ScopeKind::Loop]).unwrap();
        self.label_for(JumpTarget::Continue(scope))
    }

    fn break_label(&mut self, scope: ScopeId) -> LabelId {
        let kinds = [ScopeKind::Loop, ScopeKind::Switch];
        let scope = self.symtab.upto(scope, &kinds).unwrap();
        self.label_for(JumpTarget::Break(scope))
    }

    // The most which is needed by the variables used since this point, and the
    // arguments passed.
    fn stack_alignment(&self, start: usize) -> usize {
        let of_operand = |id: &AirId| match &self.air[*id] {
            Air::Operand(Operand::Sym(ty, _) | Operand::ThreadLocal(ty, _)) => {
                alignment_of(ty)
            }
            _ => 1,
        };

        self.air.arena[start..]
            .iter()
            .map(|node| match node {
                Air::Operand(Operand::Pseudo { alignment, .. }) => *alignment,
                Air::Op(Op::Call { args, .. }) => {
                    args.iter().map(of_operand).max().unwrap_or(1)
                }
                _ => 1,
            })
            .max()
            .unwrap_or(1)
    }

    fn tmp_var(&mut self, ty: TypeRef) -> AirId {
        self.tmp_object(unqualified_type(&ty))
    }

    fn tmp_object(&mut self, ty: TypeRef) -> AirId {
        let name = self.tmp_name();
        self.operand(Operand::pseudo(ty, name))
    }

    fn aligned_object(&mut self, ty: &TypeRef, alignment: usize) -> AirId {
        let object = Operand::Pseudo {
            ty: ty.clone(),
            name: self.tmp_name(),
            alignment: alignment_of(ty).max(alignment),
        };
        self.operand(object)
    }

    fn tmp_name(&mut self) -> String {
        let name = format!(".tmp.{}", self.tmp_idx);
        self.tmp_idx += 1;
        name
    }

    fn variable_operand(&self, sym: SymId, ty: TypeRef) -> Operand {
        let symtab = self.symtab;
        let name = symtab.assembly_name(sym).to_string();

        if !has_static_storage_duration(symtab, sym) {
            let alignment = alignment_of(&ty).max(symtab.alignment(sym));
            Operand::Pseudo {
                ty,
                name,
                alignment,
            }
        } else if symtab[sym].is_thread_local {
            Operand::ThreadLocal(ty, name)
        } else {
            Operand::Sym(ty, name)
        }
    }

    // Stores a value, and returns where the value can be used from.
    fn store_to(&mut self, place: Place, ty: &TypeRef, src: AirId) -> Place {
        if let Some(bits) = place.bits {
            let stored = self.store_bits(place.base, bits, ty, src);
            return Base::Object(stored).into();
        }
        if is_atomic(ty) {
            let ptr = self.address(place.base, ty);
            self.atomic_store(ptr, ty, src, MemoryOrder::SeqCst);
            return Base::Object(src).into();
        }

        let ty = ty.clone();
        let is_volatile = is_volatile(&ty);
        self.emit_op(match place.base {
            Base::Object(dst) => Op::Copy { src, dst },
            Base::Part(dst, off) => Op::CopyToOffset { ty, src, dst, off },
            Base::Pointer(dst) => Op::Store { ty, src, dst },
        });

        // Using the result mustn't read the object again.
        match place.base {
            Base::Object(_) if !is_volatile => place,
            _ => Base::Object(src).into(),
        }
    }

    fn integer(&mut self, ty: &TypeRef, value: u64) -> AirId {
        self.air.new_integer(ty.clone(), value)
    }

    // Moves the bits of a value to the left, or to the right if it's negative.
    fn move_bits(&mut self, ty: &TypeRef, val: AirId, count: isize) -> AirId {
        let op = if count < 0 {
            BinaryOp::RightShift
        } else {
            BinaryOp::LeftShift
        };
        self.shift_by(op, ty, val, count.unsigned_abs())
    }

    fn shift_by(
        &mut self,
        op: BinaryOp,
        ty: &TypeRef,
        val: AirId,
        count: usize,
    ) -> AirId {
        if count == 0 {
            return val;
        }
        let count = self.integer(&int_type(true), count as u64);
        self.binary(op, ty, val, count)
    }

    fn mask(&mut self, ty: &TypeRef, val: AirId, mask: u64) -> AirId {
        let mask = self.integer(ty, mask);
        self.binary(BinaryOp::And, ty, val, mask)
    }

    // Swaps the halves of an unsigned value, the halves of those, and so on down
    // to single bytes, starting with those.
    fn swap_bytes(&mut self, ty: &TypeRef, size: usize, val: AirId) -> AirId {
        let work_ty = &unsigned_type(size.max(4));
        let mut val = self.cast(ty, work_ty, val);
        let mut width = 8;
        while width < size * 8 {
            // The lower half of each pair.
            let pairs = u64::MAX >> (64 - size * 8);
            let mask = pairs / ((1 << width) + 1);
            let high = self.shift_by(BinaryOp::RightShift, work_ty, val, width);
            let high = self.mask(work_ty, high, mask);
            let low = self.mask(work_ty, val, mask);
            let low = self.shift_by(BinaryOp::LeftShift, work_ty, low, width);
            val = self.binary(BinaryOp::Or, work_ty, high, low);
            width *= 2;
        }
        self.cast(work_ty, ty, val)
    }

    // Counts the zeros at the top of an unsigned value, by setting every bit below
    // the highest one and then counting those which still aren't set.
    fn leading_zeros(&mut self, size: usize, mut val: AirId) -> AirId {
        let ty = &unsigned_type(size);
        let all = u64::MAX >> (64 - size * 8);
        let mut width = 1;
        while width < size * 8 {
            let low = self.shift_by(BinaryOp::RightShift, ty, val, width);
            val = self.binary(BinaryOp::Or, ty, val, low);
            width *= 2;
        }
        val = self.unary(UnaryOp::Complement, ty, val);

        // Adds up the bits in each pair, then in each four, and then in each byte.
        for width in [1, 2, 4] {
            let mask = all / ((1 << width) + 1);
            let high = self.shift_by(BinaryOp::RightShift, ty, val, width);
            let high = self.mask(ty, high, mask);
            let low = self.mask(ty, val, mask);
            val = self.binary(BinaryOp::Add, ty, high, low);
        }
        // The top byte of this is the sum of all of them.
        let ones = self.integer(ty, all / 255);
        val = self.binary(BinaryOp::Multiply, ty, val, ones);
        val = self.shift_by(BinaryOp::RightShift, ty, val, size * 8 - 8);
        self.cast(ty, &int_type(true), val)
    }

    // Gets some of the bits of an unsigned value, as the value of a bit-field.
    fn extract_bits(
        &mut self,
        val: AirId,
        val_ty: &TypeRef,
        bits: BitField,
        ty: &TypeRef,
    ) -> AirId {
        let nr_bits = size_of(val_ty) * 8;
        let high = self.move_bits(val_ty, val, (nr_bits - bits.end()) as isize);

        // This copies the sign into the bits above it, if there is one.
        let shift_ty = if is_signed(ty) && nr_bits == 64 {
            long_type(true)
        } else if is_signed(ty) {
            int_type(true)
        } else {
            val_ty.clone()
        };
        let high = self.cast(val_ty, &shift_ty, high);
        let low = self.shift_by(
            BinaryOp::RightShift,
            &shift_ty,
            high,
            nr_bits - bits.width,
        );

        self.cast(&shift_ty, &unqualified_type(ty), low)
    }

    fn load_bits(
        &mut self,
        object: Base,
        bits: BitField,
        ty: &TypeRef,
    ) -> AirId {
        // The smallest type which can be read with all of the bits in it.
        let size: Option<usize> = [1, 2, 4, 8].into_iter().find(|size| {
            bits.start / (size * 8) == (bits.end() - 1) / (size * 8)
        });
        let Some(size) = size.filter(|size| *size == 1 || !bits.is_packed)
        else {
            return self.load_packed_bits(object, bits, ty);
        };
        let off = bits.start / (size * 8) * size;
        let unit_ty = unsigned_type(size);
        let val_ty = unsigned_type(size.max(4));

        let unit = self.base_at(object, off);
        let load_ty = qualified_type(&unit_ty, qualifiers_of(ty));
        let val = self.convert(unit.into(), &load_ty);
        let val = self.cast(&unit_ty, &val_ty, val);

        let bits = BitField {
            start: bits.start - off * 8,
            ..bits
        };
        self.extract_bits(val, &val_ty, bits, ty)
    }

    // Joins up the bytes which a bit-field is in, as reading any more of them
    // could go past the end of a packed struct.
    fn load_packed_bits(
        &mut self,
        object: Base,
        bits: BitField,
        ty: &TypeRef,
    ) -> AirId {
        let val_ty = unsigned_type(size_of(ty).max(4));
        let last = bits.end().div_ceil(8);
        let mut pos = bits.start / 8;
        let mut val = self.integer(&val_ty, 0);

        while pos < last {
            let size = bit_field_unit(pos, last, size_of(&val_ty));
            let unit_ty = unsigned_type(size);
            let load_ty = qualified_type(&unit_ty, qualifiers_of(ty));

            let unit = self.base_at(object, pos);
            let part = self.convert(unit.into(), &load_ty);
            let part = self.cast(&unit_ty, &val_ty, part);
            let left = (pos * 8) as isize - bits.start as isize;
            let part = self.move_bits(&val_ty, part, left);

            val = self.binary(BinaryOp::Or, &val_ty, val, part);
            pos += size;
        }

        self.extract_bits(val, &val_ty, BitField { start: 0, ..bits }, ty)
    }

    // Only the bytes which the bit-field is in are written to, as the others
    // can belong to members which something else is using.
    fn store_bits(
        &mut self,
        object: Base,
        bits: BitField,
        ty: &TypeRef,
        src: AirId,
    ) -> AirId {
        let val_ty = unsigned_type(size_of(ty).max(4));
        let val = self.cast(&unqualified_type(ty), &val_ty, src);
        let last = bits.end().div_ceil(8);
        let mut pos = bits.start / 8;

        while pos < last {
            let size = bit_field_unit(pos, last, size_of(&val_ty));
            let unit_ty = unsigned_type(size);
            let store_ty = qualified_type(&unit_ty, qualifiers_of(ty));
            let unit = self.base_at(object, pos);

            // The part of the bit-field which is in this unit.
            let unit_start = pos * 8;
            let start = bits.start.max(unit_start) - unit_start;
            let end = bits.end().min(unit_start + size * 8) - unit_start;

            let left = bits.start as isize - unit_start as isize;
            let mut part = self.move_bits(&val_ty, val, left);

            if end - start < size * 8 {
                let mask = ((1u64 << (end - start)) - 1) << start;
                let old = self.convert(unit.into(), &store_ty);
                let old = self.cast(&unit_ty, &val_ty, old);
                let old = self.mask(&val_ty, old, !mask);
                let new = self.mask(&val_ty, part, mask);
                part = self.binary(BinaryOp::Or, &val_ty, old, new);
            }

            let part = self.cast(&val_ty, &unit_ty, part);
            self.store_to(unit.into(), &store_ty, part);
            pos += size;
        }

        let bits = BitField { start: 0, ..bits };
        self.extract_bits(val, &val_ty, bits, ty)
    }

    fn add_offset(&mut self, ptr: AirId, off: usize) -> AirId {
        if off == 0 {
            return ptr;
        }

        let addr = self.tmp_var(pointer_type(&char_type()));
        let index = self.integer(&long_type(true), off as u64);
        self.add_ptr(ptr, index, 1, addr);
        addr
    }

    // Adds or subtracts one.
    fn step(&mut self, op: BinaryOp, ty: &TypeRef, val: AirId) -> AirId {
        if is_bool_type(ty) {
            let int_ty = int_type(true);
            let val = self.cast(ty, &int_ty, val);
            let val = self.step(op, &int_ty, val);
            return self.cast(&int_ty, ty, val);
        }

        if is_pointer_type(ty) || is_intcap_type(ty) {
            let step: i64 = if op == BinaryOp::Add { 1 } else { -1 };
            let rhs = self.integer(&long_type(true), step as u64);
            let (rhs, scale) = if is_pointer_type(ty) {
                self.scaled(rhs, ty)
            } else {
                (rhs, 1)
            };
            let dst = self.tmp_var(ty.clone());
            self.add_ptr(val, rhs, scale, dst);
            return dst;
        }

        let one = if is_fp_type(ty) {
            self.const_fp(ty, 1.0)
        } else {
            self.integer(ty, 1)
        };
        self.binary(op, ty, val, one)
    }

    // Adds or subtracts one from an object, and returns the value it had before or
    // after.
    fn step_object(
        &mut self,
        op: BinaryOp,
        ty: &TypeRef,
        object: AstId,
        gives_old: bool,
    ) -> AirId {
        let loc = self.expr(object);
        let loc_ty = self.type_of(object);
        if is_atomic(&loc_ty) {
            let ptr = self.address(loc.base, &loc_ty);
            let (old, new) = self.atomic_step(op, ty, ptr);
            return if gives_old { old } else { new };
        }

        let val = self.convert(loc, &loc_ty);
        let old = gives_old.then(|| self.copy_of(ty, val));
        let new = self.step(op, ty, val);
        let stored = self.store_to(loc, &loc_ty, new);

        match old {
            Some(old) => old,
            // The new value might not have fitted in a bit-field.
            None if loc.bits.is_some() => {
                self.convert(stored, &unqualified_type(&loc_ty))
            }
            None => new,
        }
    }

    // Jumps to a label if a condition is true, or if it's false. Otherwise
    // carries on with what comes next.
    fn jump_if(&mut self, cond: AstId, when: bool, label: LabelId) {
        match &self.ast[cond].kind {
            AstKind::Not { expr } => self.jump_if(*expr, !when, label),
            AstKind::LogicAnd { left, right } => {
                self.jump_if_either(*left, *right, false, when, label)
            }
            AstKind::LogicOr { left, right } => {
                self.jump_if_either(*left, *right, true, when, label)
            }
            _ => {
                let expr = self.condition(cond);
                self.jump_when(expr, when, label);
            }
        }
    }

    // Something which is zero if an expression is false.
    fn condition(&mut self, cond: AstId) -> AirId {
        let val = self.expr_and_convert(cond);
        let ty = self.type_of(cond);
        if is_complex_type(&ty) {
            self.cast_to_bool(&ty, val)
        } else {
            val
        }
    }

    // As above for two conditions, where one being the deciding value settles
    // it. The second is only evaluated if the first didn't.
    fn jump_if_either(
        &mut self,
        lhs: AstId,
        rhs: AstId,
        deciding: bool,
        when: bool,
        label: LabelId,
    ) {
        if deciding == when {
            self.jump_if(lhs, when, label);
            self.jump_if(rhs, when, label);
        } else {
            let end_label = self.air.new_label();
            self.jump_if(lhs, deciding, end_label);
            self.jump_if(rhs, when, label);
            self.emit_label(end_label);
        }
    }

    fn logical(
        &mut self,
        ty: &TypeRef,
        lhs: AstId,
        rhs: AstId,
        deciding: bool,
    ) -> AirId {
        let decided_label = self.air.new_label();
        let end_label = self.air.new_label();
        let result = self.tmp_var(ty.clone());
        self.jump_if(lhs, deciding, decided_label);
        self.jump_if(rhs, deciding, decided_label);
        self.copy_bool(ty, !deciding, result);
        self.emit_op(Op::Jump(end_label));
        self.emit_label(decided_label);
        self.copy_bool(ty, deciding, result);
        self.emit_label(end_label);
        result
    }

    fn copy_bool(&mut self, ty: &TypeRef, value: bool, dst: AirId) {
        let src = self.integer(ty, value as u64);
        self.emit_copy(src, dst);
    }

    fn assign(&mut self, lhs: AstId, rhs: AstId) -> Place {
        let loc = self.expr(lhs);
        let rhs_val = self.expr_and_convert(rhs);

        self.store_to(loc, &self.type_of(lhs), rhs_val)
    }

    fn compound_assign(&mut self, rhs: AstId) -> Place {
        let inner = match &self.ast[rhs].kind {
            AstKind::Cast { expr, .. } => *expr,
            _ => rhs,
        };
        let AstKind::Binary { op, left, right } = self.ast[inner].kind else {
            unreachable!()
        };
        let object = match &self.ast[left].kind {
            AstKind::Cast { expr, .. } => *expr,
            _ => left,
        };

        let loc = self.expr(object);
        let loc_ty = self.type_of(object);
        if is_atomic(&loc_ty) {
            let ptr = self.address(loc.base, &loc_ty);
            let ty = unqualified_type(&loc_ty);
            let lhs_ty = self.type_of(left);
            let rhs_ty = self.type_of(right);
            let op_ty = self.type_of(inner);
            let rhs_val = self.expr_and_convert(right);
            let tys = [&lhs_ty, &rhs_ty, &op_ty];
            let new = self.atomic_assign(op, ptr, &ty, tys, rhs_val);
            return Base::Object(new).into();
        }
        let val = self.convert(loc, &loc_ty);
        let val = self.cast(&loc_ty, &self.type_of(left), val);
        let rhs_val = self.expr_and_convert(right);

        let result = self.binary(op, &self.ast[inner].ty, val, rhs_val);
        let result = self.cast(&self.ast[inner].ty, &self.ast[rhs].ty, result);
        self.store_to(loc, &loc_ty, result)
    }

    fn ternary(
        &mut self,
        ty: &TypeRef,
        lhs: AstId,
        middle: AstId,
        rhs: AstId,
    ) -> AirId {
        let else_label = self.air.new_label();
        self.jump_if(lhs, false, else_label);
        let then_val = self.expr_and_convert(middle);
        let result = self.tmp_var(ty.clone());
        if !is_void_type(ty) {
            self.emit_copy(then_val, result);
        }
        let end_label = self.air.new_label();
        self.emit_op(Op::Jump(end_label));
        self.emit_label(else_label);
        let else_val = self.expr_and_convert(rhs);
        if !is_void_type(ty) {
            self.emit_copy(else_val, result);
        }
        self.emit_label(end_label);
        result
    }

    fn capability_op(
        &mut self,
        ty: &TypeRef,
        op: CapabilityOp,
        src: AirId,
        argument: Option<AirId>,
    ) -> AirId {
        let dst = self.tmp_var(ty.clone());
        self.emit_op(Op::Capability {
            op,
            src,
            argument,
            dst,
        });
        dst
    }

    fn capability_fn(
        &mut self,
        ty: &TypeRef,
        function: CapabilityFn,
        value: AirId,
        argument: Option<AirId>,
    ) -> AirId {
        let value_ty = self.operand_type(value);
        let long_ty = &long_type(false);
        let get =
            |this: &mut Self, op| this.capability_op(long_ty, op, value, None);

        let (op, argument) = match function {
            CapabilityFn::GetAddress => {
                return self.cast(&value_ty, ty, value);
            }
            CapabilityFn::GetOffset => {
                let address = self.cast(&value_ty, ty, value);
                let base = get(self, CapabilityOp::GetBase);
                return self.binary(BinaryOp::Subtract, ty, address, base);
            }
            CapabilityFn::IsSealed => {
                let sealed_ty = get(self, CapabilityOp::GetType);
                return self.cast(long_ty, ty, sealed_ty);
            }
            CapabilityFn::SetOffset => {
                let base = get(self, CapabilityOp::GetBase);
                let offset = argument.unwrap();
                let address = self.binary(BinaryOp::Add, long_ty, base, offset);
                (CapabilityOp::SetAddress, Some(address))
            }
            CapabilityFn::KeepPermissions => {
                let kept = argument.unwrap();
                let cleared = self.unary(UnaryOp::Complement, long_ty, kept);
                (CapabilityOp::ClearPermissions, Some(cleared))
            }
            CapabilityFn::ClearTag => {
                let metadata = get(self, CapabilityOp::GetMetadata);
                (CapabilityOp::SetMetadata, Some(metadata))
            }
            CapabilityFn::GetTag => (CapabilityOp::GetTag, None),
            CapabilityFn::GetBase => (CapabilityOp::GetBase, None),
            CapabilityFn::GetLength => (CapabilityOp::GetLength, None),
            CapabilityFn::GetPermissions => {
                (CapabilityOp::GetPermissions, None)
            }
            CapabilityFn::GetType => (CapabilityOp::GetType, None),
            CapabilityFn::SetAddress => (CapabilityOp::SetAddress, argument),
            CapabilityFn::SetBounds => (CapabilityOp::SetBounds, argument),
            CapabilityFn::SetExactBounds => {
                (CapabilityOp::SetExactBounds, argument)
            }
            CapabilityFn::IsSame => (CapabilityOp::IsSame, argument),
        };
        self.capability_op(ty, op, value, argument)
    }

    // The address which something that can hold a pointer has.
    fn address_part(&mut self, ty: &TypeRef, val: AirId) -> AirId {
        if is_intcap_type(&self.operand_type(val)) {
            self.unary(UnaryOp::Truncate, ty, val)
        } else {
            val
        }
    }

    // Does something with addresses. The result can be used in the same way as
    // the left operand, unless only the right one can have come from a pointer.
    fn intcap_op(
        &mut self,
        op: BinaryOp,
        ty: &TypeRef,
        lhs: AirId,
        rhs: AirId,
        dst: AirId,
    ) {
        let is_untagged = |id: &AirId| {
            self.untagged.contains(id)
                || matches!(
                    self.air[*id],
                    Air::Operand(Operand::Integer { .. })
                )
        };
        let rhs_ty = self.operand_type(rhs);
        let is_from_right =
            is_intcap_type(&rhs_ty) && is_untagged(&lhs) && !is_untagged(&rhs);
        if is_untagged(&lhs) && !is_from_right {
            self.untagged.insert(dst);
        }

        let long_ty = long_type(is_signed(ty));
        let lhs_address = self.address_part(&long_ty, lhs);
        let rhs_address = self.address_part(&long_ty, rhs);
        let (source, address) = if is_from_right {
            (rhs, rhs_address)
        } else {
            (lhs, lhs_address)
        };
        let result = self.binary(op, &long_ty, lhs_address, rhs_address);
        self.move_intcap(source, address, result, dst);
    }

    // Changes the address of something which can hold a pointer.
    fn move_intcap(&mut self, src: AirId, from: AirId, to: AirId, dst: AirId) {
        let distance =
            self.binary(BinaryOp::Subtract, &long_type(true), to, from);
        self.add_ptr(src, distance, 1, dst);
    }

    fn pointer_op(
        &mut self,
        op: BinaryOp,
        ty: &TypeRef,
        lhs: AirId,
        rhs: AirId,
        dst: AirId,
    ) {
        let (mut rhs, scale) = self.scaled(rhs, ty);
        if op == BinaryOp::Add {
            return self.add_ptr(lhs, rhs, scale, dst);
        }

        let long_ty = long_type(false);
        if scale != 1 {
            let scale = self.integer(&long_ty, scale as u64);
            rhs = self.binary(BinaryOp::Multiply, &long_ty, rhs, scale);
        }
        let rhs = self.unary(UnaryOp::Negate, &long_ty, rhs);
        self.add_ptr(lhs, rhs, 1, dst);
    }

    fn unary_expr(&mut self, op: UnaryOp, ty: &TypeRef, lhs: AstId) -> AirId {
        let src = self.expr_and_convert(lhs);
        if !is_intcap_type(ty) {
            return self.unary(op, ty, src);
        }

        let dst = self.tmp_var(ty.clone());
        let long_ty = long_type(is_signed(ty));
        let address = self.address_part(&long_ty, src);
        let result = self.unary(op, &long_ty, address);
        self.move_intcap(src, address, result, dst);
        dst
    }

    fn binary_expr(
        &mut self,
        op: BinaryOp,
        ty: &TypeRef,
        lhs: AstId,
        rhs: AstId,
    ) -> AirId {
        let lhs_ty = self.type_of(lhs);
        let lhs_val = self.expr_and_convert(lhs);
        let rhs_val = self.expr_and_convert(rhs);

        if op.is_comparison() {
            self.binary(op, &lhs_ty, lhs_val, rhs_val)
        } else if is_pointer_type(&self.type_of(rhs)) {
            // How many elements apart two pointers are.
            let size = self.size_value(ty, &as_base_type(&lhs_ty));
            let distance = self.binary(op, ty, lhs_val, rhs_val);
            self.binary(BinaryOp::Divide, ty, distance, size)
        } else {
            self.binary(op, ty, lhs_val, rhs_val)
        }
    }

    fn identifier(&mut self, id: AstId) -> AirId {
        let sym = resolve(self.symtab, self.ast, &id).unwrap();
        let sym_node = &self.ast[sym_as_node(self.symtab, sym).unwrap()];

        let operand = match &sym_node.kind {
            AstKind::Function { .. } => Operand::Sym(
                sym_node.ty.clone(),
                self.symtab.assembly_name(sym).to_string(),
            ),
            _ => self.variable_operand(sym, self.type_of(id)),
        };
        self.operand(operand)
    }

    fn call(&mut self, ty: TypeRef, lhs: AstId, args: &[AstId]) -> AirId {
        let arg_vals =
            args.iter().map(|&arg| self.expr_and_convert(arg)).collect();
        let func_ty = self.type_of(lhs);
        let is_direct = is_function_type(&func_ty);
        let func_ty = if is_direct {
            func_ty
        } else {
            as_base_type(&func_ty)
        };
        // Without a prototype, it could turn out to be variadic.
        let nr_named = if has_prototype(&func_ty) {
            is_variadic_type(&func_ty).then(|| param_types(&func_ty).len())
        } else {
            Some(args.len())
        };

        let func = if is_direct {
            match self.expr(lhs).base {
                Base::Object(func) | Base::Pointer(func) => func,
                Base::Part(..) => unreachable!(),
            }
        } else {
            self.expr_and_convert(lhs)
        };

        self.emit_call(func, arg_vals, nr_named, ty)
    }

    fn emit_call(
        &mut self,
        func: AirId,
        args: Vec<AirId>,
        nr_named: Option<usize>,
        ty: TypeRef,
    ) -> AirId {
        let returns_value = !is_void_type(&ty);
        let result = self.tmp_var(ty);
        self.emit_op(Op::Call {
            func,
            args,
            nr_named,
            dst: returns_value.then_some(result),
        });
        result
    }

    // Calls one of the functions which come with a compiler.
    fn call_function(
        &mut self,
        name: &str,
        param_tys: Vec<TypeRef>,
        args: Vec<AirId>,
        return_ty: TypeRef,
    ) -> AirId {
        let func_ty = function_type(param_tys, return_ty.clone());
        let func = self.operand(Operand::Sym(func_ty, name.to_string()));
        self.emit_call(func, args, None, return_ty)
    }

    fn cast_fp_to_ulong(
        &mut self,
        from_ty: &TypeRef,
        ty: &TypeRef,
        lhs: AirId,
        dst: AirId,
    ) {
        let out_of_range = self.air.new_label();
        let end = self.air.new_label();
        let limit = self.const_fp(from_ty, (i64::MAX as u64 + 1) as f64);

        let too_large = self.binary(BinaryOp::GreaterOrEq, from_ty, lhs, limit);
        self.jump_when(too_large, true, out_of_range);
        self.emit_unary(UnaryOp::FpToInt, lhs, dst);
        self.emit_op(Op::Jump(end));

        self.emit_label(out_of_range);
        let reduced = self.binary(BinaryOp::Subtract, from_ty, lhs, limit);
        let converted = self.unary(UnaryOp::FpToInt, ty, reduced);
        let bias = self.integer(ty, 1 << 63);
        let biased = self.binary(BinaryOp::Add, ty, converted, bias);
        self.emit_copy(biased, dst);
        self.emit_label(end);
    }

    fn cast_ulong_to_fp(&mut self, ty: &TypeRef, lhs: AirId, dst: AirId) {
        let long_ty = long_type(false);
        let out_of_range = self.air.new_label();
        let end = self.air.new_label();

        let zero = self.integer(&long_ty, 0);
        let is_neg = self.binary(BinaryOp::Less, &long_type(true), lhs, zero);
        self.jump_when(is_neg, true, out_of_range);
        self.emit_unary(UnaryOp::IntToFp, lhs, dst);
        self.emit_op(Op::Jump(end));

        // Halves it, keeping the lowest bit so that it's rounded correctly.
        self.emit_label(out_of_range);
        let saved = self.copy_of(&long_ty, lhs);
        let shifted = self.copy_of(&long_ty, saved);
        let one = self.integer(&long_ty, 1);
        let high = self.binary(BinaryOp::RightShift, &long_ty, shifted, one);
        let low = self.mask(&long_ty, saved, 1);
        let fixed = self.binary(BinaryOp::Or, &long_ty, high, low);

        let as_fp = self.unary(UnaryOp::IntToFp, ty, fixed);
        let doubled = self.binary(BinaryOp::Add, ty, as_fp, as_fp);
        self.emit_copy(doubled, dst);
        self.emit_label(end);
    }

    // Anything other than zero is true, so none of the value can be ignored.
    fn cast_to_bool(&mut self, from_ty: &TypeRef, src: AirId) -> AirId {
        let zero = if is_fp_type(&real_type(from_ty)) {
            self.const_fp(&real_type(from_ty), 0.0)
        } else {
            self.integer(&unqualified_type(from_ty), 0)
        };

        let is_true = self.binary(BinaryOp::NotEq, from_ty, src, zero);
        self.unary(UnaryOp::Truncate, &bool_type(), is_true)
    }

    fn cast(
        &mut self,
        from_ty: &TypeRef,
        to_ty: &TypeRef,
        src: AirId,
    ) -> AirId {
        if is_unqualified_match(from_ty, to_ty) {
            return src;
        }

        if is_bool_type(to_ty) {
            return self.cast_to_bool(from_ty, src);
        }

        if is_complex_type(from_ty) || is_complex_type(to_ty) {
            return self.cast_complex(from_ty, to_ty, src);
        }

        // There are no conversions between floating point and types smaller than
        // int, go via int instead.
        if (is_smaller_than_int(from_ty) && is_fp_type(to_ty))
            || (is_fp_type(from_ty) && is_smaller_than_int(to_ty))
        {
            let int_ty = int_type(true);
            let as_int = self.cast(from_ty, &int_ty, src);
            return self.cast(&int_ty, to_ty, as_int);
        }

        // Only the address matters to anything which can't hold a pointer.
        if is_intcap_type(from_ty) && !is_pointer_type(to_ty) {
            let long_ty = long_type(is_signed(from_ty));
            if !is_intcap_type(to_ty) {
                let address = self.address_part(&long_ty, src);
                return self.cast(&long_ty, to_ty, address);
            }
        } else if is_intcap_type(to_ty) && !is_pointer_type(from_ty) {
            let long_ty = long_type(is_signed(to_ty));
            let address = self.cast(from_ty, &long_ty, src);
            let dst = self.tmp_object(to_ty.clone());
            self.emit_unary(UnaryOp::ZeroExt, address, dst);
            self.untagged.insert(dst);
            return dst;
        }

        let dst = self.tmp_object(to_ty.clone());
        let (from_size, to_size) = (size_of(from_ty), size_of(to_ty));

        let op = match (is_fp_type(from_ty), is_fp_type(to_ty)) {
            (true, true) => UnaryOp::FpToFp,
            (true, false) if is_signed(to_ty) => UnaryOp::FpToInt,
            (true, false) if to_size == 8 => {
                self.cast_fp_to_ulong(from_ty, to_ty, src, dst);
                return dst;
            }
            (true, false) => {
                let long_ty = long_type(true);
                let wide = self.unary(UnaryOp::FpToInt, &long_ty, src);
                self.emit_unary(UnaryOp::Truncate, wide, dst);
                return dst;
            }
            // A long double can hold any integer.
            (false, true)
                if is_signed(from_ty) || is_long_double_type(to_ty) =>
            {
                UnaryOp::IntToFp
            }
            (false, true) if from_size == 8 => {
                self.cast_ulong_to_fp(to_ty, src, dst);
                return dst;
            }
            (false, true) => {
                let extended = self.unary(UnaryOp::ZeroExt, from_ty, src);
                self.emit_unary(UnaryOp::IntToFp, extended, dst);
                return dst;
            }
            (false, false) if to_size == from_size => {
                self.emit_copy(src, dst);
                return dst;
            }
            (false, false) if to_size < from_size => UnaryOp::Truncate,
            (false, false) if is_signed(from_ty) => UnaryOp::SignExt,
            (false, false) => UnaryOp::ZeroExt,
        };
        self.emit_unary(op, src, dst);
        dst
    }

    fn negate(&mut self, ty: &TypeRef, lhs: AstId) -> AirId {
        if !is_fp_type(&real_type(ty)) {
            return self.unary_expr(UnaryOp::Negate, ty, lhs);
        }
        let src = self.expr_and_convert(lhs);
        if is_complex_type(ty) {
            self.negate_complex(src)
        } else {
            self.negate_value(ty, src)
        }
    }

    fn negate_value(&mut self, ty: &TypeRef, src: AirId) -> AirId {
        if is_long_double_type(ty) {
            return self.unary(UnaryOp::Negate, ty, src);
        }
        let sign = self.const_fp(ty, -0.0);
        self.binary(BinaryOp::Xor, ty, src, sign)
    }

    fn addr_of(&mut self, ptr_ty: &TypeRef, object: AstId) -> AirId {
        let base = self.expr(object).base;
        self.pointer_to(ptr_ty, base)
    }

    // The address of something, given its type.
    fn address(&mut self, base: Base, ty: &TypeRef) -> AirId {
        self.pointer_to(&pointer_type(ty), base)
    }

    fn pointer_to(&mut self, ptr_ty: &TypeRef, base: Base) -> AirId {
        let (src, off) = match base {
            Base::Object(object) => (object, 0),
            Base::Part(object, off) => (object, off),
            Base::Pointer(ptr) => return ptr,
        };

        let dst = self.tmp_var(ptr_ty.clone());
        self.emit_op(Op::GetAddr { src, dst });
        self.add_offset(dst, off)
    }

    // A pointer to a va_list, which is what it is already if it's an array.
    fn va_list(&mut self, list: AstId) -> AirId {
        let list_ty = (abi().va_list_type)();
        if is_array_type(&list_ty) {
            self.expr_and_convert(list)
        } else {
            self.addr_of(&pointer_type(&list_ty), list)
        }
    }

    // Gets the value which is in a place.
    fn convert(&mut self, place: Place, ty: &TypeRef) -> AirId {
        if let Some(bits) = place.bits {
            return self.load_bits(place.base, bits, ty);
        }
        if is_atomic(ty) && !is_void_type(ty) {
            let ptr = self.address(place.base, ty);
            return self.atomic_load(ptr, ty, MemoryOrder::SeqCst);
        }
        if let Base::Object(value) = place.base
            && !is_volatile(ty)
        {
            return value;
        }

        let ty = ty.clone();
        let dst = self.tmp_var(ty.clone());
        self.emit_op(match place.base {
            // The object is read once, even if the value isn't used.
            Base::Object(src) => Op::Copy { src, dst },
            // There's nothing to load through a pointer to void.
            Base::Pointer(_) if is_void_type(&ty) => return dst,
            Base::Pointer(src) => Op::Load { ty, src, dst },
            Base::Part(src, off) => Op::CopyFromOffset { ty, src, off, dst },
        });
        dst
    }

    fn member(&mut self, object: AstId, name: &Token) -> Place {
        let object_ty = self.type_of(object);
        let TypeKind::Struct(def) = &object_ty.kind else {
            unreachable!()
        };
        let member = def.member(self.ast.token_str(name)).unwrap();
        let base = self.expr(object).base;

        match member.bits {
            Some(_) => Place {
                base,
                bits: member.bits,
            },
            None => self.base_at(base, member.offset).into(),
        }
    }

    // What's at an offset from something.
    fn base_at(&mut self, base: Base, offset: usize) -> Base {
        match base {
            Base::Object(object) => Base::Part(object, offset),
            Base::Part(object, off) => Base::Part(object, off + offset),
            Base::Pointer(ptr) => Base::Pointer(self.add_offset(ptr, offset)),
        }
    }

    fn subscript(&mut self, lhs: AstId, rhs: AstId) -> AirId {
        let ptr_ty = self.type_of(lhs);
        let ptr = self.expr_and_convert(lhs);
        let index = self.expr_and_convert(rhs);
        let (index, size) = self.scaled(index, &ptr_ty);

        let addr = self.tmp_var(ptr_ty);
        self.add_ptr(ptr, index, size, addr);
        addr
    }

    fn expr_and_convert(&mut self, lhs: AstId) -> AirId {
        let operand = self.expr(lhs);
        let mut ty = self.type_of(lhs);
        // An initialiser has the type of the object, but isn't one.
        if is_atomic(&ty) && !is_lvalue(self.ast, lhs) {
            ty = unqualified_type(&ty);
        }

        self.convert(operand, &ty)
    }

    fn expr(&mut self, id: AstId) -> Place {
        let node = &self.ast[id];
        let ty = node.ty.clone();

        if let Some(constant) = const_operand(&node.kind, &ty) {
            return Base::Object(self.operand(constant)).into();
        }

        let result = match &node.kind {
            AstKind::ConstString(encoding, bytes) => self.const_string(
                *encoding,
                bytes,
                is_function_name(self.ast, id),
            ),
            AstKind::Complement { expr } => {
                self.unary_expr(UnaryOp::Complement, &ty, *expr)
            }
            AstKind::Negate { expr } => self.negate(&ty, *expr),
            AstKind::Not { expr } => {
                let is_true = self.condition(*expr);
                self.unary(UnaryOp::Not, &ty, is_true)
            }
            AstKind::Alloca { size } => {
                let size = self.expr_and_convert(*size);
                let old = self.tmp_var(ty.clone());
                self.emit_op(Op::GetStack { dst: old });
                self.stack_space(&ty, old, size, STACK_ALIGNMENT)
            }
            AstKind::SwapBytes { size, expr } => {
                let val = self.expr_and_convert(*expr);
                self.swap_bytes(&ty, *size, val)
            }
            AstKind::ConstComplex(parts) => self.complex_constant(&ty, parts),
            AstKind::Complex { real, imaginary } => {
                let real = self.expr_and_convert(*real);
                let imaginary = self.expr_and_convert(*imaginary);
                self.complex([real, imaginary])
            }
            AstKind::Plus { expr }
            | AstKind::Initialiser {
                value: Some(expr), ..
            } => self.expr_and_convert(*expr),
            AstKind::PreStep { op, expr } => {
                self.step_object(*op, &ty, *expr, false)
            }
            AstKind::PostStep { op, expr } => {
                self.step_object(*op, &ty, *expr, true)
            }
            AstKind::Binary { op, left, right } => {
                self.binary_expr(*op, &ty, *left, *right)
            }
            AstKind::LogicAnd { left, right } => {
                self.logical(&ty, *left, *right, false)
            }
            AstKind::LogicOr { left, right } => {
                self.logical(&ty, *left, *right, true)
            }
            AstKind::Ternary {
                left,
                middle,
                right,
            } => self.ternary(&ty, *left, *middle, *right),
            AstKind::Identifier { .. } if has_variable_size(&ty) => {
                let sym = resolve(self.symtab, self.ast, &id).unwrap();
                return Base::Pointer(self.array_pointer(sym, &ty)).into();
            }
            AstKind::Identifier { .. } => self.identifier(id),
            AstKind::CompoundLiteral { .. } => self.compound_literal(id),
            AstKind::Comma { left, right } => {
                self.expr_and_convert(*left);
                self.expr_and_convert(*right)
            }
            AstKind::Call { expr, args } => self.call(ty, *expr, args),
            AstKind::Cast { expr, type_spec } => {
                if let Some(type_spec) = type_spec {
                    self.lengths(*type_spec);
                }
                let val = self.expr_and_convert(*expr);
                if is_void_type(&ty) {
                    self.tmp_var(ty)
                } else {
                    self.cast(&self.type_of(*expr), &ty, val)
                }
            }
            AstKind::VaOp { op, list, src } => {
                let list = self.va_list(*list);
                match op {
                    VaOp::Start => self.emit_op(Op::VaStart { list }),
                    VaOp::Copy => self.va_copy(src.unwrap(), list),
                    VaOp::End => {}
                }
                self.tmp_var(ty)
            }
            AstKind::VaArg { list, type_spec } => {
                self.lengths(*type_spec);
                let list = self.va_list(*list);
                let dst = self.tmp_var(ty.clone());
                self.emit_op(Op::VaArg { list, dst });
                dst
            }
            AstKind::StatementExpr { body } => {
                self.statement_expr(id, &ty, body)
            }
            AstKind::LeadingZeros { size, expr } => {
                let val = self.expr_and_convert(*expr);
                self.leading_zeros(*size, val)
            }
            AstKind::Atomic { function, args, .. } => {
                self.atomic_builtin(&ty, *function, args)
            }
            AstKind::Capability {
                function,
                value,
                argument,
            } => {
                let value = self.expr_and_convert(*value);
                let argument = argument.map(|arg| self.expr_and_convert(arg));
                self.capability_fn(&ty, *function, value, argument)
            }
            AstKind::SizeOf {
                operand,
                size: None,
            } => {
                // Only an operand like this one is evaluated.
                self.lengths(*operand);
                if !is_type_spec(&self.ast[*operand].kind) {
                    self.expr(*operand);
                }
                self.size_value(&ty, &self.type_of(*operand))
            }
            AstKind::SizeOf {
                size: Some(value), ..
            }
            | AstKind::AlignOf {
                alignment: value, ..
            } => self.integer(&ty, *value as u64),
            AstKind::Assign { left, right } => {
                return self.assign(*left, *right);
            }
            AstKind::CompoundAssign { right, .. } => {
                return self.compound_assign(*right);
            }
            AstKind::Deref { expr } => {
                return Base::Pointer(self.expr_and_convert(*expr)).into();
            }
            AstKind::Subscript { left, right } => {
                return Base::Pointer(self.subscript(*left, *right)).into();
            }
            AstKind::AddrOf { expr } => self.addr_of(&ty, *expr),
            AstKind::Member { expr, name } => {
                return self.member(*expr, name);
            }
            _ => unreachable!(),
        };

        Base::Object(result).into()
    }

    fn va_copy(&mut self, src: AstId, dst: AirId) {
        let mut src = self.expr_and_convert(src);
        let mut ty = (abi().va_list_type)();
        if is_array_type(&ty) {
            ty = as_base_type(&ty);
            src = self.load(&ty, src);
        }
        self.store(&ty, src, dst);
    }

    fn function(
        &mut self,
        node: &Ast,
        name: &Token,
        sym: SymId,
        params: &[AstId],
        body: AstId,
    ) {
        let is_inline_definition = self.symtab.is_inline_definition(sym);
        if is_inline_definition && !self.keep_inline_definitions {
            return;
        }

        self.labels.clear();
        let arena_start = self.air.arena.len();

        let TypeKind::Function {
            param_tys,
            return_ty,
            ..
        } = &node.ty.kind
        else {
            unreachable!()
        };
        let mut air_params: Vec<AirId> = vec![];

        let visibility = if is_inline_definition {
            Visibility::InlineOnly
        } else if self.symtab[sym].storage_class == Some(StorageClass::Static) {
            Visibility::File
        } else {
            Visibility::Program
        };
        self.debug_function(sym, name, node, visibility != Visibility::File);

        for (idx, &param) in params.iter().enumerate() {
            // One without a name still takes up its register or its place
            // on the stack.
            let AstKind::Parameter { name, .. } = &self.ast[param].kind else {
                air_params.push(self.tmp_var(param_tys[idx].clone()));
                continue;
            };

            let sym = resolve(self.symtab, self.ast, &param).unwrap();
            let ty = self.type_of(param);
            self.debug_variable(sym, name, &ty, true);
            let param = self.variable_operand(sym, ty.clone());
            let param = self.operand(param);

            let passed_ty = promoted_param_type(&ty);
            if has_prototype(&node.ty) || is_unqualified_match(&ty, &passed_ty)
            {
                air_params.push(param);
                continue;
            }

            // The caller only knew to pass the promoted type.
            let passed = self.tmp_var(passed_ty.clone());
            air_params.push(passed);
            let src = self.cast(&passed_ty, &ty, passed);
            self.emit_copy(src, param);
        }

        for &param in params {
            if let AstKind::Parameter { type_spec, .. } = self.ast[param].kind {
                self.lengths(type_spec);
            }
        }

        self.emit_body_start(body, node.scope);
        self.stmt_or_decl(body);
        if let Some(loc) = self.ast.stmt_loc(body) {
            self.emit_line(loc.end - 1, node.scope);
        }

        let ret = if is_void_type(return_ty) || is_in_parts(return_ty) {
            Op::Return(None)
        } else {
            let zero = self.integer(&int_type(true), 0);
            Op::Return(Some(zero))
        };
        self.emit_op(ret);

        let function = Function {
            name: self.symtab.assembly_name(sym).to_string(),
            visibility,
            inlining: self.symtab.inlining(sym),
            return_ty: return_ty.clone(),
            alignment: self.stack_alignment(arena_start),
            params: air_params,
            body: std::mem::take(&mut self.body),
        };
        self.air.objects.push(Object::Function(function));
    }

    fn if_stmt(&mut self, cond: AstId, then: AstId, otherwise: Option<AstId>) {
        let else_label = otherwise.map(|_| self.air.new_label());
        let end_label = self.air.new_label();
        self.jump_if(cond, false, else_label.unwrap_or(end_label));
        self.stmt_or_decl(then);
        if let (Some(otherwise), Some(else_label)) = (otherwise, else_label) {
            self.emit_op(Op::Jump(end_label));
            self.emit_label(else_label);
            self.stmt_or_decl(otherwise);
        }
        self.emit_label(end_label);
    }

    fn switch_stmt(&mut self, cond: AstId, body: AstId, case_ids: &[AstId]) {
        let cond_val = self.expr_and_convert(cond);
        let switch_val = self.copy_of(&self.ast[cond].ty, cond_val);

        let break_label = self.break_label(self.ast[body].scope);
        let mut cases = Vec::new();
        let mut default = break_label;
        for &c in case_ids {
            let label = self.label_for(JumpTarget::Case(c));
            if let AstKind::Case { expr, .. } = &self.ast[c].kind {
                let value = const_int_value(self.ast, *expr).unwrap();
                cases.push((value as u64, label));
            } else {
                default = label;
            }
        }

        self.emit_op(Op::Switch {
            expr: switch_val,
            cases,
            default,
        });
        self.stmt_or_decl(body);
        self.emit_label(break_label);
    }

    fn do_while_stmt(&mut self, stmt: AstId, cond: AstId, body: AstId) {
        let start_label = self.air.new_label();
        self.emit_label(start_label);
        self.stmt_or_decl(body);
        let continue_label = self.continue_label(self.ast[body].scope);
        self.emit_label(continue_label);
        let end = self.ast.stmt_loc(stmt).map(|loc| loc.end - 1);
        self.emit_cond_line(cond, end, self.ast[stmt].scope);
        self.jump_if(cond, true, start_label);
        let break_label = self.break_label(self.ast[body].scope);
        self.emit_label(break_label);
    }

    fn while_stmt(&mut self, stmt: AstId, cond: AstId, body: AstId) {
        let continue_label = self.continue_label(self.ast[body].scope);
        self.emit_label(continue_label);
        self.emit_stmt_line(stmt);
        let break_label = self.break_label(self.ast[body].scope);
        self.jump_if(cond, false, break_label);
        self.stmt_or_decl(body);
        self.emit_op(Op::Jump(continue_label));
        self.emit_label(break_label);
    }

    fn for_stmt(
        &mut self,
        stmt: AstId,
        init: &Option<AstId>,
        cond: &Option<AstId>,
        post: &Option<AstId>,
        body: AstId,
    ) {
        if let Some(init_id) = init {
            self.stmt_or_decl(*init_id);
        }
        let start_label = self.air.new_label();
        self.emit_label(start_label);
        let break_label = self.break_label(self.ast[body].scope);
        if let Some(cond_id) = cond {
            let start = self.start_of_stmt(stmt);
            self.emit_cond_line(*cond_id, start, self.ast[body].scope);
            self.jump_if(*cond_id, false, break_label);
        }
        self.stmt_or_decl(body);
        let continue_label = self.continue_label(self.ast[body].scope);
        self.emit_label(continue_label);
        if let Some(post_id) = post {
            self.stmt_or_decl(*post_id);
        }
        self.emit_op(Op::Jump(start_label));
        self.emit_label(break_label);
        self.leave_arrays(stmt);
    }

    fn array_string_init(&self, init: AstId) -> Option<&'a [u8]> {
        if let AstKind::Initialiser {
            value: Some(expr), ..
        } = &self.ast[init].kind
            && let AstKind::ConstString(_, bytes) = &self.ast[*expr].kind
        {
            Some(bytes)
        } else {
            None
        }
    }

    fn init_elem_layout(
        ty: &TypeRef,
        idx: usize,
    ) -> (TypeRef, usize, Option<BitField>) {
        match &ty.kind {
            TypeKind::Struct(def) => {
                let member = &def.members()[idx];
                (member.ty.clone(), member.offset, member.bits)
            }
            _ => {
                let elem_ty = as_base_type(ty);
                let offset = idx * size_of(&elem_ty);
                (elem_ty, offset, None)
            }
        }
    }

    fn copy_string(
        &mut self,
        bytes: &[u8],
        dst: AirId,
        offset: usize,
        size: usize,
    ) {
        let mut pos = 0;

        while pos < size {
            let ty = match size - pos {
                8.. => long_type(false),
                4..8 => int_type(false),
                _ => unsigned_char_type(),
            };
            let width = size_of(&ty);

            let mut chunk = [0u8; 8];
            for (i, b) in bytes.iter().skip(pos).take(width).enumerate() {
                chunk[i] = *b;
            }

            let src = self.integer(&ty, u64::from_le_bytes(chunk));
            self.store_part(&ty, src, dst, offset + pos);

            pos += width;
        }
    }

    // Anything without an initialiser is zeroed, unless it's part of an expression.
    fn initialise(&mut self, init: AstId, dst: AirId, offset: usize) {
        let ty = self.ast[init].ty.clone();
        let size = size_of(&ty);

        if let AstKind::CompoundInitialiser(ci) = &self.ast[init].kind {
            let mut pos = 0;
            let mut next = 0;
            let is_zeroed = ci.rest == Rest::Zero;
            if let Rest::Value(value) = ci.rest {
                self.initialise(value, dst, offset);
            }
            let has_bit_fields = matches!(&ty.kind, TypeKind::Struct(def)
                if def.members().iter().any(|m| m.bits.is_some()));

            // The first bit-field to be stored keeps the bits around it.
            if has_bit_fields && is_zeroed {
                self.copy_string(&[], dst, offset, size);
            }

            for &ElementInitialiser { index, value } in &ci.initialisers {
                let (elem_ty, elem_off, bits) =
                    Self::init_elem_layout(&ty, index);

                if index > next && !has_bit_fields && is_zeroed {
                    let gap = elem_off - pos;
                    self.copy_string(&[], dst, offset + pos, gap);
                }
                next = index + 1;

                if let Some(bits) = bits {
                    let src = self.expr_and_convert(value);
                    let object = Base::Part(dst, offset);
                    self.store_bits(object, bits, &elem_ty, src);
                } else {
                    self.initialise(value, dst, offset + elem_off);
                    pos = elem_off + size_of(&elem_ty);
                }
            }

            // Padding is left as it is if every member had an initialiser.
            let is_whole = matches!(&ty.kind, TypeKind::Struct(def)
                if ci.initialisers.len() == def.members().len());
            if !is_whole && !has_bit_fields && is_zeroed {
                self.copy_string(&[], dst, offset + pos, size - pos);
            }
        } else if let Some(bytes) = self.array_string_init(init) {
            self.copy_string(bytes, dst, offset, size);
        } else {
            let src = self.expr_and_convert(init);
            self.store_part(&ty, src, dst, offset);
        }
    }

    fn variable(
        &mut self,
        node: &Ast,
        id: AstId,
        name: &Token,
        sym: SymId,
        init: Option<AstId>,
    ) {
        if let AstKind::Variable { type_spec, .. } = node.kind {
            self.lengths(type_spec);
        }
        if has_variable_size(&node.ty) {
            self.variable_array(id, sym, &node.ty);
        }

        if !has_linkage(self.symtab, sym) {
            self.debug_variable(sym, name, &node.ty, false);
        }

        if let Some(init) = init
            && !has_static_storage_duration(self.symtab, sym)
        {
            let var = self.variable_operand(sym, node.ty.clone());
            let var = self.operand(var);
            self.initialise_object(init, var);
        }
    }

    fn initialise_object(&mut self, init: AstId, dst: AirId) {
        if matches!(self.ast[init].kind, AstKind::CompoundInitialiser(_))
            || self.array_string_init(init).is_some()
        {
            self.initialise(init, dst, 0);
        } else {
            let src = self.expr_and_convert(init);
            self.emit_copy(src, dst);
        }
    }

    fn compound_literal(&mut self, id: AstId) -> AirId {
        let AstKind::CompoundLiteral {
            init,
            alignment,
            type_spec,
        } = self.ast[id].kind
        else {
            unreachable!()
        };
        let ty = self.ast[id].ty.clone();

        if is_static_literal(self.ast, id) {
            self.literals.push(id);
            let name = Self::literal_name(id);
            return self.operand(Operand::Sym(ty, name));
        }

        self.lengths(type_spec);
        let object = self.aligned_object(&ty, alignment);
        self.initialise_object(init, object);
        object
    }

    fn statement_expr(
        &mut self,
        id: AstId,
        ty: &TypeRef,
        body: &[AstId],
    ) -> AirId {
        let mut result = None;
        for &stmt in body {
            if Some(&stmt) == body.last()
                && let Some(value) = self.ast.value_of_body(body)
            {
                self.emit_stmt_line(stmt);
                result = Some(self.expr_and_convert(value));
            } else {
                self.stmt_or_decl(stmt);
            }
        }

        // What it's from could be changed before this is used.
        let result = match result {
            Some(result) if !is_void_type(ty) => self.copy_of(ty, result),
            _ => self.tmp_var(ty.clone()),
        };
        self.leave_arrays(id);
        result
    }

    fn literal_name(id: AstId) -> String {
        format!(".LL{}", id.0)
    }

    // Whether a statement or declaration starts with code of its own. Loops
    // don't, as their conditions come after a label.
    fn has_code(&self, id: AstId) -> bool {
        match &self.ast[id].kind {
            AstKind::If { .. }
            | AstKind::Switch { .. }
            | AstKind::Return { .. }
            | AstKind::GoTo { .. }
            | AstKind::Break
            | AstKind::Continue
            | AstKind::ExprStmt { .. } => true,
            AstKind::Variable {
                sym: Some(sym),
                init: Some(_),
                ..
            } => !has_static_storage_duration(self.symtab, *sym),
            AstKind::Variable { type_spec, .. }
            | AstKind::Typedef { type_spec, .. } => {
                self.ast.variable_type(*type_spec).is_some()
            }
            _ => false,
        }
    }

    // Where the first code of a statement or declaration is, if it has any.
    fn first_code(&self, id: AstId) -> Option<usize> {
        let first = match &self.ast[id].kind {
            AstKind::Block { body } => {
                return body.iter().find_map(|id| self.first_code(*id));
            }
            AstKind::Label { stmt, .. }
            | AstKind::Case { stmt, .. }
            | AstKind::Default { stmt } => {
                return self.first_code(*stmt);
            }
            AstKind::DoWhile { body, .. } => self.first_code(*body),
            AstKind::For {
                init: Some(init), ..
            } => self.first_code(*init),
            AstKind::While { .. } | AstKind::For { .. } => None,
            _ if self.has_code(id) => None,
            _ => return None,
        };
        first.or_else(|| self.start_of_stmt(id))
    }

    fn stmt_or_decl(&mut self, ast: AstId) {
        let node = &self.ast[ast];

        if self.has_code(ast) {
            self.emit_stmt_line(ast);
        }

        match &node.kind {
            AstKind::Function {
                name: Some(name),
                sym: Some(sym),
                params,
                block: Some(body),
                ..
            } => self.function(node, name, *sym, params, *body),
            AstKind::Block { body } => {
                for stmt in body {
                    self.stmt_or_decl(*stmt);
                }
                self.leave_arrays(ast);
            }
            AstKind::If {
                cond,
                then,
                otherwise,
            } => self.if_stmt(*cond, *then, *otherwise),
            AstKind::Switch { cond, body, cases } => {
                self.switch_stmt(*cond, *body, cases)
            }
            AstKind::DoWhile { cond, body } => {
                self.do_while_stmt(ast, *cond, *body)
            }
            AstKind::While { cond, body } => self.while_stmt(ast, *cond, *body),
            AstKind::For {
                init,
                cond,
                post,
                body,
            } => self.for_stmt(ast, init, cond, post, *body),
            AstKind::Return { expr } => {
                let value = expr.map(|e| self.expr_and_convert(e));
                self.emit_op(Op::Return(value));
            }
            AstKind::GoTo { label } => {
                let label = self.named_label(label);
                self.leave_arrays(ast);
                self.emit_op(Op::Jump(label));
            }
            AstKind::Label { name, stmt } => {
                let label = self.named_label(name);
                self.emit_label(label);
                self.stmt_or_decl(*stmt);
            }
            AstKind::Case { stmt, .. } | AstKind::Default { stmt } => {
                let label = self.label_for(JumpTarget::Case(ast));
                self.emit_label(label);
                self.stmt_or_decl(*stmt);
            }
            AstKind::Break => {
                let label = self.break_label(node.scope);
                self.leave_arrays(ast);
                self.emit_op(Op::Jump(label));
            }
            AstKind::Continue => {
                let label = self.continue_label(node.scope);
                self.leave_arrays(ast);
                self.emit_op(Op::Jump(label));
            }
            AstKind::ExprStmt { expr } => {
                _ = self.expr_and_convert(*expr);
            }
            AstKind::Variable {
                name,
                sym: Some(sym),
                init,
                ..
            } => self.variable(node, ast, name, *sym, *init),
            AstKind::Typedef {
                name,
                previous: None,
                ..
            } if !self.symtab.has_parent(node.scope) => {
                self.debug_typedef(name, node);
            }
            AstKind::Typedef { type_spec, .. } => self.typedef(*type_spec),
            _ => {}
        }
    }

    fn emit(&mut self, ir: AirId) {
        self.body.push(ir);
    }

    fn emit_label(&mut self, label: LabelId) {
        let label = self.air.place_label(label);
        self.emit(label);
    }

    fn emit_data(&mut self, data: Data) {
        self.air.objects.push(Object::Data(data));
    }

    // Emits a variable with static storage, if this file defines it.
    fn static_variable(&mut self, sym: SymId) {
        let symtab = self.symtab;
        let Some(node) = sym_as_node(symtab, sym) else {
            return;
        };
        let node = &self.ast[node];
        let AstKind::Variable {
            init, name: token, ..
        } = &node.kind
        else {
            return;
        };

        let symbol = &symtab[sym];
        let (ty, inits) = if symbol.definition == Some(Definition::Concrete) {
            let init = self.static_init(&node.ty, init.unwrap());
            (node.ty.clone(), init)
        } else {
            let mut ty = declared_type(self.ast, symtab, sym).unwrap();
            // An array which is never given a length has one element.
            if let TypeKind::Array(0) = ty.kind {
                ty = array_type(&as_base_type(&ty), 1);
            }
            let zero = self.static_zeros(&ty);
            (ty, vec![zero])
        };

        // Those in functions have already been done.
        if !symtab.has_parent(symbol.at_scope) {
            self.debug_variable(sym, token, &ty, false);
        }

        let section = if symbol.is_thread_local {
            Section::ThreadLocal
        } else {
            Section::Data
        };
        self.emit_data(Data {
            name: symtab.assembly_name(sym).to_string(),
            is_global: symbol.storage_class != Some(StorageClass::Static),
            section,
            alignment: alignment_of(&ty).max(symtab.alignment(sym)),
            ty,
            inits,
        });
    }

    // Emits everything with static storage which has been used.
    fn symbols(&mut self) {
        for sym in self.symtab.defs() {
            if has_static_storage_duration(self.symtab, sym) {
                self.static_variable(sym);
            }
        }

        // One literal can refer to others, which are then done as well.
        let mut done = HashSet::new();
        while let Some(id) = self.literals.pop() {
            if !done.insert(id.0) {
                continue;
            }
            let AstKind::CompoundLiteral {
                init, alignment, ..
            } = self.ast[id].kind
            else {
                unreachable!()
            };
            let ty = self.type_of(id);
            let inits = self.static_init(&ty, init);
            self.emit_data(Data {
                name: Self::literal_name(id),
                is_global: false,
                section: Section::Data,
                alignment: alignment_of(&ty).max(alignment),
                ty,
                inits,
            });
        }

        let mut str_consts: Vec<_> =
            std::mem::take(&mut self.str_consts).into_iter().collect();
        str_consts.sort_by_key(|(_, idx)| *idx);
        for ((encoding, bytes, _), idx) in str_consts {
            let ty = string_type(encoding, &bytes);
            let inits = vec![self.static_value(&ty, Operand::Str(bytes))];
            self.emit_data(Data {
                name: format!("{STRING_PREFIX}{idx}"),
                is_global: false,
                section: Section::ReadOnly,
                alignment: alignment_of(&ty),
                ty,
                inits,
            });
        }
    }

    fn static_value(&mut self, ty: &TypeRef, value: Operand) -> StaticValue {
        (ty.clone(), self.operand(value))
    }

    fn static_integer(&mut self, ty: &TypeRef, value: u64) -> StaticValue {
        (ty.clone(), self.integer(ty, value))
    }

    fn static_zeros(&mut self, ty: &TypeRef) -> StaticValue {
        self.static_integer(ty, 0)
    }

    fn static_padding(&mut self, size: usize) -> Option<StaticValue> {
        (size > 0).then(|| self.static_zeros(&array_type(&char_type(), size)))
    }

    fn static_bytes(&mut self, bytes: &[u8]) -> Vec<StaticValue> {
        let ty = unsigned_char_type();
        bytes
            .iter()
            .map(|byte| self.static_integer(&ty, *byte as u64))
            .collect()
    }

    fn address_base(&mut self, base: AddressBase) -> Option<AirId> {
        let id = match base {
            AddressBase::Name(id) | AddressBase::String(id) => id,
            AddressBase::None => return None,
        };
        match self.expr(id).base {
            Base::Object(symbol) => Some(symbol),
            _ => unreachable!(),
        }
    }

    // The values which an object with static storage starts with, in order and
    // without any gaps.
    fn static_init(&mut self, ty: &TypeRef, init: AstId) -> Vec<StaticValue> {
        let value = match &self.ast[init].kind {
            AstKind::CompoundInitialiser(ci) => {
                return self.static_compound_init(ty, ci);
            }
            AstKind::Initialiser {
                value: Some(expr), ..
            } => return self.static_init(ty, *expr),
            AstKind::Cast { .. }
            | AstKind::AddrOf { .. }
            | AstKind::Binary { .. } => {
                let Some(address) = const_address(self.ast, self.symtab, init)
                else {
                    let AstKind::Cast { expr, .. } = &self.ast[init].kind
                    else {
                        unreachable!()
                    };
                    return self.static_init(ty, *expr);
                };

                match self.address_base(address.base) {
                    Some(base) => Operand::SubObject {
                        base,
                        off: address.offset as usize,
                    },
                    None => Operand::Integer {
                        ty: ty.clone(),
                        value: address.offset as u64,
                    },
                }
            }
            AstKind::ConstString(_, bytes) => Operand::Str(bytes.clone()),
            kind => {
                // Pointers don't have constants of their own.
                let kind =
                    convert_const(kind, ty).unwrap_or_else(|| kind.clone());
                if let AstKind::ConstComplex(parts) = kind {
                    let ty = real_type(ty);
                    return parts
                        .map(|part| {
                            let part = fp_constant(&ty, part);
                            self.static_value(&ty, part)
                        })
                        .to_vec();
                }
                const_operand(&kind, ty).unwrap()
            }
        };

        vec![self.static_value(ty, value)]
    }

    fn static_compound_init(
        &mut self,
        ty: &TypeRef,
        init: &CompoundInitialiser,
    ) -> Vec<StaticValue> {
        let mut values = Vec::new();
        let mut pos = 0;
        // The bytes of the bit-fields since the last other member.
        let mut bytes: Vec<u8> = Vec::new();

        for elem in &init.initialisers {
            let (elem_ty, elem_off, bits) =
                Self::init_elem_layout(ty, elem.index);
            let elem_values = self.static_init(&elem_ty, elem.value);

            if let Some(bits) = bits {
                let Air::Operand(Operand::Integer { value, .. }) =
                    self.air[elem_values[0].1]
                else {
                    unreachable!()
                };
                set_bits(&mut bytes, pos * 8, bits, value);
            } else {
                pos += bytes.len();
                values.extend(self.static_bytes(&bytes));
                bytes.clear();

                values.extend(self.static_padding(elem_off - pos));
                values.extend(elem_values);
                pos = elem_off + size_of(&elem_ty);
            }
        }

        pos += bytes.len();
        values.extend(self.static_bytes(&bytes));
        values.extend(self.static_padding(size_of(ty) - pos));
        values
    }
}

fn fp_constant(ty: &TypeRef, value: LongDouble) -> Operand {
    if is_float_type(ty) {
        Operand::Float(value.to_f32())
    } else if is_double_type(ty) {
        Operand::Double(value.to_f64())
    } else {
        Operand::LongDouble(value)
    }
}

fn const_operand(kind: &AstKind, ty: &TypeRef) -> Option<Operand> {
    let value = match *kind {
        AstKind::ConstChar(value) => value as u64,
        AstKind::ConstUnsignedChar(value) => value as u64,
        AstKind::ConstInt(value) => value as u64,
        AstKind::ConstUnsignedInt(value) => value as u64,
        AstKind::ConstLong(value) => value as u64,
        AstKind::ConstUnsignedLong(value) => value,
        AstKind::ConstFloat(value) => return Some(Operand::Float(value)),
        AstKind::ConstDouble(value) => return Some(Operand::Double(value)),
        AstKind::ConstLongDouble(value) => {
            return Some(Operand::LongDouble(value));
        }
        _ => return None,
    };
    Some(Operand::Integer {
        ty: ty.clone(),
        value,
    })
}

// The size of the next aligned part of the bytes which a bit-field is in.
fn bit_field_unit(pos: usize, last: usize, max: usize) -> usize {
    [8, 4, 2, 1]
        .into_iter()
        .find(|size| {
            *size <= max && pos.is_multiple_of(*size) && pos + size <= last
        })
        .unwrap()
}

// Sets a bit-field in some bytes, which start at a number of bits into the
// struct.
fn set_bits(bytes: &mut Vec<u8>, first: usize, bits: BitField, value: u64) {
    let len = (bits.end() - first).div_ceil(8);
    if bytes.len() < len {
        bytes.resize(len, 0);
    }

    for idx in 0..bits.width {
        let pos = bits.start + idx - first;
        bytes[pos / 8] |= ((value >> idx & 1) as u8) << (pos % 8);
    }
}
