# AIR

AIR is asjcc's intermediate representation. It's three-address code: a function is a flat list of instructions, each of which does one thing to a couple of operands and puts the result somewhere. There are no expressions within expressions, and all control flow is labels and jumps. The definitions are in `src/air.rs`, and `src/air/generate.rs` makes it from the syntax tree.

This function:

```c
int sum(int *a, int n)
{
    int total = 0;
    for (int i = 0; i < n; i++)
        total += a[i];
    return total;
}
```

becomes something like this once it's in SSA form. This is a tidied up version with shorter names, as what `--codegen` prints is the Rust structures and goes on for pages.

```
    total#1 = 0
    i#1 = 0
.L0:
    total#2 = phi(total#1, total#3)
    i#2 = phi(i#1, i#3)
    t1 = i#2 < n
    jump to .L1 if t1 is zero
    t2 = sign extend i#2
    t3 = a + t2 * 4
    t4 = load t3
    total#3 = total#2 + t4
    i#3 = i#2 + 1
    jump to .L0
.L1:
    return total#2
```

## Instructions

`Op` has the instructions. They're typed, and an operand carries its own type too. `sources()`, `target()`, `operands()` and `jump_labels()` list an instruction's operands whatever it is, and most passes use them instead of matching on every kind. If you add an instruction, update those first.

Operands are constants, variables, temporaries or symbols. Names that the compiler made up start with a dot: `.tmp.3` for a temporary, `.LS0` for a string.

`Phi` only exists between building SSA and handing over to a backend.

`Atomic` loads, stores or changes something in one step, as far as other threads can tell, and `Fence` only keeps memory in order. The optimiser treats both like calls, since another thread can have written to anything by the end of one.

## Generating it

`AirGenerator` walks the AST. Evaluating an expression gives a location, which isn't always a value. It can be a variable, what a pointer points at, part of a struct, or a bit-field. `convert` turns a location into a value by loading it, and `store_to` writes to one. Assignment, `&` and compound assignment all need the location, and working it out only once is what stops `*p++ += 1` from incrementing twice.

Taking the address of what a pointer points at gives back the pointer, so `&*p` doesn't load anything.

An access to something `volatile` happens exactly as often as it was written. The other stages leave these alone too.

`src/air/generate/atomics.rs` is for `_Atomic` objects. Adding to an integer is one instruction. Anything else that changes an object is a loop, which works out the new value and stores it if the object still has the old one. A `float` or a small struct is used as an integer of the same size. Objects which are too large for the processor are left to functions from libatomic.

If the memory order given to one of the functions isn't constant, it's taken to be the strictest.

`src/air/generate/variable_arrays.rs` is for variable-length arrays. When the program reaches a type with one in it, the length is stored in a variable of its own, so changing `n` after `int a[n]` doesn't change `sizeof a`. A typedef stores it where it's declared, and not where it's used. The array itself is a pointer to space on the stack, which is made by moving the end of the stack with `GetStack` and `SetStack`. Leaving the array's scope sets it back to the old value, which is kept in another variable. That includes a `goto`, `break` or `continue`, and without it a loop would use more of the stack each time.

`src/air/generate/complex.rs` splits operations on complex numbers into ones on their parts, so nothing after this has to know how to do them. A complex value is kept in memory, like a struct. The parts of one which has just been worked out are remembered, which saves loading them again. Multiplying only calls a function from libgcc if both parts come out as NaNs, which could be because of an infinity. Division always calls one, as doing it without overflowing on the way takes a lot of code.

Bit-fields are loaded with the smallest aligned access which covers them. A store only writes the bytes which the field is in, so it can't disturb a neighbouring member that another thread is using.

A `return` is added to the end of every function. It returns zero if the function returns a scalar. `main` needs that, and in any other function using the result would be undefined anyway.

Data comes after the code: static variables, compound literals and strings.

## SSA

`src/air/ssa.rs` puts a function into static single assignment form, where every value is set in exactly one place. A variable that's assigned three times becomes three values, `x#1` to `x#3`, and where control flow joins, a phi picks between them.

It's always built, even without any optimisation, because it helps the register allocator as well. A variable that's used for two unrelated things becomes two values, and they can go in different registers.

Not every variable can be split. One that has its address taken could be changed through a pointer, so it stays in memory and is read and written like before. So do statics, anything too large for a register, and with `-g`, every named variable, since a debugger needs to find them.

The method is the usual one. Dominators are found by iterating until they stop changing, phis go on the dominance frontiers of each assignment, and a walk over the dominator tree does the renaming. Phis for variables that aren't live are left out. The walk uses its own stack, so a function with a huge number of blocks can't overflow the real one.

`ssa::is_valid` checks the rules, and runs in debug builds after optimising. If you're writing a pass, use a debug build.

## Leaving SSA

Processors don't have a phi, so the first thing each backend does is call `remove_phis`.

A phi can be replaced by copies at the end of each block that leads to it. Most of those copies would be pointless, so first it tries to give the phi's result and its sources the same name, which works as long as none of them are needed at the same time. In the example, `total#1`, `total#2` and `total#3` all become one variable again and no copies are needed.

The copies that are left all happen at once, in principle. Two phis can swap a pair of values, and doing the copies one after another would lose one of them. They're put in an order that works, with a temporary if they go in a circle.

If the block before a phi ends in a conditional jump, a copy there would also run when the jump goes the other way. Those get a new block of their own.

## Capabilities

On the CHERI targets a pointer isn't just an address, and neither is a `uintptr_t`. Arithmetic on one is done on the address, and the result is then given to the capability that it came from. With `a + b` there are two to choose between, so the generator keeps track of values that can't have come from a pointer, such as constants, and uses the other one. There's more in [cheri.md](cheri.md).

## Shared parts

`src/flow.rs` splits code into basic blocks and finds what's live in them. It doesn't know about AIR, only whether something is a label, a jump or neither, so the register allocator uses it for MIR too. `src/bitset.rs` has the sets for that.
