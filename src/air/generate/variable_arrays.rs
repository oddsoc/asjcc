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

// Arrays with a length which isn't known until the program runs. The length is
// kept in a variable of its own, named after the expression for it, and another
// one points at the array on the stack.

use super::*;

// Whether a node stands for a type, rather than being an expression.
pub fn is_type_spec(kind: &AstKind) -> bool {
    matches!(
        kind,
        AstKind::Array { .. }
            | AstKind::Pointer { .. }
            | AstKind::Function { .. }
    )
}

// The debugger uses this, so it can't start with a dot.
pub fn length_name(dimension: AstId) -> String {
    format!("{}.length", dimension.0)
}

impl AirGenerator<'_> {
    fn length(&mut self, dimension: AstId) -> AirId {
        let name = length_name(dimension);
        self.operand(Operand::pseudo(long_type(false), name))
    }

    // Works out the lengths in a type, where it's written.
    pub fn lengths(&mut self, type_spec: AstId) {
        let Some(type_spec) = self.ast.variable_type(type_spec) else {
            return;
        };
        match self.ast[type_spec].kind {
            AstKind::Array {
                type_spec: elem,
                dimension,
                is_variable,
                ..
            } => {
                if let Some(dimension) = dimension.filter(|_| is_variable)
                    && !self.typedef_lengths.contains(&dimension)
                {
                    let value = self.expr_and_convert(dimension);
                    let length = self.length(dimension);
                    self.emit_copy(value, length);
                    self.debug_length(dimension);
                }
                self.lengths(elem);
            }
            AstKind::Pointer {
                base_type_spec: inner,
            }
            | AstKind::Function {
                type_spec: inner, ..
            } => self.lengths(inner),
            _ => {}
        }
    }

    // The lengths in one of these stay as they were when it was declared.
    pub fn typedef(&mut self, type_spec: AstId) {
        self.lengths(type_spec);

        let mut next = self.ast.variable_type(type_spec);
        while let Some(id) = next {
            let inner = match self.ast[id].kind {
                AstKind::Array {
                    type_spec,
                    dimension,
                    ..
                } => {
                    self.typedef_lengths.extend(dimension);
                    type_spec
                }
                AstKind::Pointer { base_type_spec } => base_type_spec,
                AstKind::Function { type_spec, .. } => type_spec,
                _ => return,
            };
            next = self.ast.variable_type(inner);
        }
    }

    // The size of a type, as an integer of another one.
    pub fn size_value(&mut self, int_ty: &TypeRef, ty: &TypeRef) -> AirId {
        if !has_variable_size(ty) {
            return self.integer(int_ty, size_of(ty) as u64);
        }

        let long_ty = long_type(false);
        let len = match ty.kind {
            TypeKind::VariableArray(dimension) => self.length(dimension),
            TypeKind::Array(len) => self.integer(&long_ty, len as u64),
            _ => unreachable!(),
        };
        let elem_ty = as_base_type(ty);
        if !has_variable_size(&elem_ty) && size_of(&elem_ty) == 1 {
            return self.cast(&long_ty, int_ty, len);
        }
        let size = self.size_value(&long_ty, &elem_ty);
        let size = self.binary(BinaryOp::Multiply, &long_ty, len, size);
        self.cast(&long_ty, int_ty, size)
    }

    // An index and what it has to be multiplied by to move a pointer, which is
    // done here if that isn't constant.
    pub fn scaled(&mut self, index: AirId, ptr_ty: &TypeRef) -> (AirId, usize) {
        let elem_ty = as_base_type(ptr_ty);
        if !has_variable_size(&elem_ty) {
            return (index, size_of(&elem_ty));
        }

        let long_ty = long_type(true);
        let size = self.size_value(&long_ty, &elem_ty);
        let index = self.binary(BinaryOp::Multiply, &long_ty, index, size);
        (index, 1)
    }

    // The variable which points at an array.
    pub fn array_pointer(&mut self, sym: SymId, ty: &TypeRef) -> AirId {
        let ptr_ty = pointer_type(ty);
        let alignment = self.array_alignment(sym, ty);
        self.operand(Operand::Pseudo {
            name: self.symtab[sym].name.clone(),
            // The frame has to be aligned to what the array needs.
            alignment: alignment.max(alignment_of(&ptr_ty)),
            ty: ptr_ty,
        })
    }

    fn array_alignment(&self, sym: SymId, ty: &TypeRef) -> usize {
        alignment_of(ty).max(self.symtab.alignment(sym))
    }

    // Where the stack was before an array was declared.
    fn old_stack(&mut self, array: AstId) -> AirId {
        let name = format!(".stack.{}", array.0);
        self.operand(Operand::pseudo(pointer_type(&void_type()), name))
    }

    // Makes space for an array.
    pub fn variable_array(&mut self, id: AstId, sym: SymId, ty: &TypeRef) {
        let ptr_ty = pointer_type(ty);
        let long_ty = long_type(false);
        let size = self.size_value(&long_ty, ty);

        let old = self.old_stack(id);
        self.emit_op(Op::GetStack { dst: old });

        let alignment = self.array_alignment(sym, ty).max(STACK_ALIGNMENT);
        let ptr = self.stack_space(&ptr_ty, old, size, alignment);
        let array = self.array_pointer(sym, ty);
        self.emit_copy(ptr, array);
    }

    // Moves the stack down from where it is now to make space for some number of
    // bytes, and returns a pointer to them.
    pub fn stack_space(
        &mut self,
        ptr_ty: &TypeRef,
        old: AirId,
        size: AirId,
        alignment: usize,
    ) -> AirId {
        let long_ty = long_type(false);
        let mut mask =
            self.integer(&long_ty, (alignment as u64).wrapping_neg());
        let mut used = size;

        // Large bounds can't be exact unless the size and address are aligned.
        let is_capability = abi().has_capabilities();
        if is_capability {
            let op = CapabilityOp::AlignmentMask;
            let exact = self.capability_op(&long_ty, op, size, None);
            let extra = self.unary(UnaryOp::Complement, &long_ty, exact);
            used = self.binary(BinaryOp::Add, &long_ty, size, extra);
            used = self.binary(BinaryOp::And, &long_ty, used, exact);
            mask = self.binary(BinaryOp::And, &long_ty, mask, exact);
        }

        let end = self.cast(&pointer_type(&void_type()), &long_ty, old);
        let start = self.binary(BinaryOp::Subtract, &long_ty, end, used);
        let start = self.binary(BinaryOp::And, &long_ty, start, mask);

        if is_capability {
            let op = CapabilityOp::SetAddress;
            let ptr = self.capability_op(ptr_ty, op, old, Some(start));
            self.emit_op(Op::SetStack { src: ptr });
            let op = CapabilityOp::SetBounds;
            self.capability_op(ptr_ty, op, ptr, Some(size))
        } else {
            let ptr = self.cast(&long_ty, ptr_ty, start);
            self.emit_op(Op::SetStack { src: ptr });
            ptr
        }
    }

    // Goes back to how the stack was, if this leaves the scope of any arrays.
    pub fn leave_arrays(&mut self, id: AstId) {
        if let Some(&array) = self.ast.left_arrays.get(&id) {
            let src = self.old_stack(array);
            self.emit_op(Op::SetStack { src });
        }
    }
}
