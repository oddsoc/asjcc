# Type checking and analysis

Three passes run over the AST once it's been parsed. They're separate pieces of code but share one walk:

```rust
let mut passes = ((TypeAnnotator::default(), Analyser), Folder);
passes.walk_roots(stage)
```

A pass can do something on the way into a node, or after its children, or both. The type annotator works on the way in, asking for the types of children when it needs them. The folder works on the way out, when the children have already been folded. A pass on the left of a tuple sees each node before the one on its right, so the analyser always has types to look at.

Unlike the parser, these stop at the first error.

## Types

`TypeRef` in `src/types.rs` is an `Rc<Type>`. A type has a kind, a size, an alignment, some flags for things like signedness and qualifiers, and for a derived type, the type it's made from.

A few choices which aren't obvious:

- Qualifiers on an array are kept on its elements, which is what C says they apply to.
- Two structs are the same type only if they're the same definition. The layout is filled in when the definition is complete, and everything that refers to the struct sees it.
- An enum is the same as its integer type. The enum it came from is kept, but only so a debugger can be told about it.
- A bit-field's position is a number of bits from the start of the struct.

## The type annotator

This gives every expression a type and checks that operands make sense. Where C converts something implicitly, it adds a cast to the tree. After this pass no conversion is hidden, and generating code for an addition only has to deal with two operands of the same type.

The declarations of each function and variable with linkage are compared at the end, by `verify_decls`. It can't be done as they're reached because a later declaration can complete the type of an earlier one, as with `extern int a[];` and `int a[10];`. If several are wrong, the first one in the file is reported.

`_Atomic` is kept with the qualifiers, and is dropped along with them when a value is read. Unlike the others it makes a different type, so `_Atomic int *` can't be converted to `int *`, and it can need more alignment. `<stdatomic.h>` is made of builtin functions, which are checked here too.

The type of a variable-length array has the node of the expression for its length, instead of a number. Two of them with different expressions are different types, so there's a cast between pointers to them, but they're compatible. `size_of` can't be used for one, so `sizeof` is left without a value if `has_variable_size` is true, and is worked out by the program.

The base type of a complex type is that of its parts. `is_scalar_type` is false for one, because the rest of the compiler has to treat it as two values, even though C calls it a scalar. If only one operand is complex, the other is converted to the type of its parts and stays real. Giving it an imaginary part of zero would be simpler, but multiplying that by an infinity gives a NaN.

## The analyser

`src/semantics.rs` checks what's left: names that don't exist, assigning to something that isn't an lvalue, a `break` outside a loop, a `goto` without a label, two cases with the same value, a static initialiser that isn't constant, an `inline` function that uses something `static` when another file has to define it too.

`src/jumps.rs` only runs if a file has variable-length arrays. A jump can leave the scope of one but not enter it, whether it's a `goto` or a `switch`. This checks that, and records where the stack has to go back to what it was before an array was declared.

## The folder

`src/expr.rs` evaluates constant expressions. This always runs, whatever the optimisation options, because C requires it for case labels and static initialisers.

An array length, enumerator, bit-field width or `case` has to be an integer constant expression, which C defines more narrowly than something with a constant value. `(int)(1.0 + 1)` isn't one, and nor is the way `offsetof` used to be written, with a null pointer. Other compilers accept these and programs rely on it, so there's only a warning. This has to be decided before folding, after which they all look the same.

Inside a function, an array with such a length is a variable-length one, whose type is compatible with an array of any other length. One of those can't have an initialiser, so if this has one its length is fixed instead, with the same warning.

`src/expr/complex.rs` is for complex constants. It has to give the same results for infinities and NaNs as the functions from libgcc would. The last bit of a division can be different.

There's a warning if the value of a constant doesn't fit in its type. That can't be given straight away, because the overflow might be in a part that's never evaluated, such as the right of `0 &&`. So each one is recorded against its node, moves up to the parent when that is folded, and is dropped if the parent doesn't use it. Whatever is left at the end is a warning.

An address can be constant as well. `&array[3].x` isn't a number until the program is linked, but it's a known distance from `array`. `const_address` finds the symbol and the offset, and those end up in the data section for the linker to fill in.

There's a second folder in the optimiser. That one works on AIR, and catches constants which only show up once variables have been looked through.

## long double

Rust doesn't have a type for `long double`, and the format depends on the target: x87 extended precision on x86-64, IEEE quad on RISC-V. `src/long_double.rs` does the arithmetic in software and rounds every result to the target's format. The answers are the same whichever machine asjcc runs on.
