# The RISC-V backend

This is for `riscv64-linux-gnu`, using the LP64D ABI. The same code also does the two [CHERI](cheri.md) targets, and `is_purecap` marks where they differ.

It's in `src/mir/riscv64/` and `src/asm/riscv64/mod.rs`. Registers and addresses are stored directly in the instruction.

| File | |
| --- | --- |
| `mir.rs` | the instructions |
| `lower.rs` | choosing them |
| `calls.rs` | passing arguments and results |
| `bounds.rs` | finds out which bounds capabilities need |
| `regalloc.rs` | describes the registers to the shared allocator |
| `frame.rs` | the stack frame, and anything the allocator put on the stack |
| `abi.rs` | sizes and alignments |

The loop from the example in [air.md](air.md):

```asm
.L0:
	bge     a3, a1, .L1
	slli    a4, a3, 2
	add     a4, a0, a4
	lw      a4, 0(a4)
	addw    a2, a2, a4
	addiw   a3, a3, 1
	j       .L0
```

## Values in registers

A register always holds the whole of a value, extended to 64 bits. Something 32 bits wide is sign extended even if it's an `unsigned int`, which looks wrong but is what the ABI says and what instructions like `addw` do. Smaller types are extended to 32 bits according to their own sign, and then sign extended from there.

Since that's always true, many conversions are free, and `is_extended_as` says which. Comparisons can use the whole register without checking the type's size. The cost is that arithmetic on a `char` or a `short` has to be followed by a shift left and right to get back to the right form.

There aren't any flags. A comparison produces a condition and two registers, which become either a branch or an instruction that makes a 0 or 1.

## Addresses

A load can add a 12-bit constant to a register and that's all. `Address` is a base and an offset, where the base is a register or a symbol. An index has to be added separately.

Offsets aren't checked when instructions are being chosen, because where things are on the stack isn't settled. `frame.rs` splits up any that don't fit.

## Atomic instructions

These use fixed registers, as if they were calls. A loop with `lr` and `sc` can't have anything else in it, such as loading a value from the stack, so it's a single instruction until it's written as assembly. There aren't any for less than a word without CHERI, so those change part of the word which the object is in.

## long double

It's IEEE quad precision, which the hardware doesn't have, so every operation is a call to a library function such as `__addtf3`. libgcc has them. Values are kept in memory and passed as two integer registers each. Negating one only flips a bit, so that's done directly.

When arguments are being put in registers, nothing after the first one can be allowed to make a call, or the earlier ones would be lost. The same goes for copies of large structs, which use `memcpy` if they'd take more than 16 loads. `call` does all of that first, and only then fills in the registers.

## Calls

The convention is the same for a result as for a first argument, so one function, `Assigner::assign`, does both.

- A struct with one or two members, at least one of them floating point, has each member in a register of the right kind. `flatten` looks through nested structs and arrays for this.
- Anything else up to 16 bytes is passed as one or two integer registers. Unlike on x86-64, it can be half in a register and half on the stack.
- Anything bigger is copied, and a pointer to the copy is passed.

Variadic arguments are all treated as integers. A variadic function saves the leftover argument registers directly below the arguments that came on the stack, which puts them all in order in memory. `va_list` is then only a pointer.

Space for outgoing arguments is part of the frame, and is as big as the largest call needs. `sp` only moves in the middle of a function to make space for variable-length arrays. They go above the space for arguments, so `GetStack` and `SetStack` add and subtract the size of that.

## Registers

`t4` and `t5` (`x29` and `x30`) hold integers which are on the stack while an instruction uses them, `ft10` and `ft11` do the same for floating point, and `t6` (`x31`) is for making addresses. `s0` is the frame pointer. That leaves 23 integer registers and 30 floating point ones.

## Frames

`frame.rs` runs last. It replaces the pseudo registers, adding loads and stores for those on the stack, and then adds the prologue and epilogue.

```
    arguments on the stack
    saved argument registers, if it's variadic
    ----------------------------------------   <- s0
    return address
    caller's s0
    variables in memory
    values without a register, saved registers
    outgoing arguments                         <- sp
```

A function which doesn't call anything or use the stack has no frame at all.

The epilogue puts `sp` back last. A signal handler can use anything below `sp` at any moment, so moving it before the loads would sometimes give back the wrong registers.

If a variable needs extra alignment `s0` is rounded down, and what it would have been is kept in a third slot at the top of the frame to find the arguments with.

## What's missing

`-g` isn't supported. The markers for lines get this far and are ignored. The assembler and the linker relax calls and addresses themselves, so asjcc doesn't try to.
