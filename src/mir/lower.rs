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

// What going from AIR to instructions has in common, whatever they are.

use crate::air::{self, Air, AirArena, AirId, Op};
use crate::ast::BinaryOp;
use crate::debug::{DebugInfo, Line, Storage};
use crate::mir::addressing::{Variables, as_compare_and_jump};
use crate::mir::data::{Data, Object, Tables};
use crate::types::{
    TypeRef, alignment_of, has_variable_size, is_fp_type, is_long_double_type,
    long_type, pointer_type,
};

pub trait Lower<'a> {
    type Function;
    // What a comparison leaves to be tested.
    type Test;

    fn air(&self) -> &'a AirArena;
    fn tables(&mut self) -> &mut Tables;
    // Those of the current function.
    fn variables(&self) -> &Variables;
    fn debug(&mut self) -> &mut Option<DebugInfo>;

    fn function(&mut self, function: &air::Function) -> Self::Function;
    fn op(&mut self, op: &Op);
    fn emit_label(&mut self, label: usize);
    fn emit_line(&mut self, line: Line);
    // Keeps a variable in memory, and returns its offset from the frame pointer.
    fn place_in_memory(
        &mut self,
        name: &str,
        ty: &TypeRef,
        alignment: usize,
    ) -> i32;
    // These do a comparison, returning when it's true.
    fn is_zero(&mut self, src: AirId) -> Self::Test;
    fn compare(
        &mut self,
        op: BinaryOp,
        ty: &TypeRef,
        lhs: AirId,
        rhs: AirId,
    ) -> Self::Test;
    fn jump_when(&mut self, test: Self::Test, when: bool, label: AirId);

    fn label(&self, id: AirId) -> usize {
        self.air().label(id).unwrap()
    }

    fn operand_type(&self, id: AirId) -> TypeRef {
        self.air().operand_type(id)
    }

    fn is_fp(&self, id: AirId) -> bool {
        is_fp_type(&self.operand_type(id))
    }

    fn is_long_double(&self, id: AirId) -> bool {
        is_long_double_type(&self.operand_type(id))
    }

    fn comparison(&mut self, op: &Op) -> Self::Test {
        match op {
            Op::Unary { src, .. } => self.is_zero(*src),
            Op::Binary {
                op, ty, lhs, rhs, ..
            } => self.compare(*op, ty, *lhs, *rhs),
            _ => unreachable!(),
        }
    }

    // Gives a place to every variable a debugger could ask about, even if it's
    // never used.
    fn place_variables(&mut self, function: &str) {
        let Some(mut debug) = self.debug().take() else {
            return;
        };

        let mut function =
            debug.functions.iter_mut().find(|f| f.name == function);
        for (length, offset) in function.iter_mut().flat_map(|f| &mut f.lengths)
        {
            *offset = Some(self.place_in_memory(length, &long_type(false), 8));
        }
        for variable in function.into_iter().flat_map(|f| &mut f.variables) {
            let Storage::Stack(offset) = &mut variable.storage else {
                continue;
            };
            // What's kept for one of these is a pointer to it.
            let ty = if has_variable_size(&variable.ty) {
                pointer_type(&variable.ty)
            } else {
                variable.ty.clone()
            };
            let alignment = variable.alignment.max(alignment_of(&ty));
            let name = &variable.symbol;
            *offset = Some(self.place_in_memory(name, &ty, alignment));
        }

        *self.debug() = Some(debug);
    }

    fn body(&mut self, body: &[AirId]) {
        let air = self.air();
        let mut ids = body.iter().copied().peekable();

        while let Some(id) = ids.next() {
            let next = ids.peek().copied();
            if let Some((op, when, label)) =
                as_compare_and_jump(air, id, next, self.variables())
            {
                let test = self.comparison(op);
                self.jump_when(test, when, label);
                ids.next();
                continue;
            }

            match &air[id] {
                Air::Op(op) => self.op(op),
                Air::Meta(air::Meta::Label(label)) => self.emit_label(*label),
                Air::Meta(air::Meta::Line(line)) => self.emit_line(*line),
                _ => unreachable!(),
            }
        }
    }

    // Everything in the program, including what had to be added.
    fn objects(&mut self) -> Vec<Object<Self::Function>> {
        let air = self.air();
        let mut objects = Vec::with_capacity(air.top_level.len());
        for id in &air.top_level {
            objects.push(match &air[*id] {
                Air::Object(air::Object::Function(function)) => {
                    Object::Function(self.function(function))
                }
                Air::Object(air::Object::Data(data)) => {
                    Object::Data(Data::new(air, data))
                }
                _ => unreachable!(),
            });
        }
        objects.extend(std::mem::take(self.tables()).into_objects());
        objects
    }
}
