# Optimisation

The optimiser works on [AIR](air.md) in SSA form and leaves it in SSA form. It's off by default. `--optimize` turns on everything here, and each pass has an option of its own, which the book's tests use.

[Inlining](#inlining) and then [rotating loops](#rotating-loops) are done once, before SSA is built. The rest are done afterwards.

`optimise_function` in `src/air/optimise.rs` runs them in this order until none of them change anything:

1. constant folding (`--fold-constants`)
2. simpler arithmetic (`--simplify-arithmetic`)
3. unreachable code (`--eliminate-unreachable-code`)
4. common subexpressions (`--eliminate-common-subexpressions`)
5. copy propagation (`--propagate-copies`)
6. known branches (`--follow-known-branches`)
7. loop invariants (`--move-loop-invariants`)
8. running totals (`--keep-running-totals`)
9. dead stores (`--eliminate-dead-stores`)

When there's nothing left for those to do, [addresses are stepped](#stepped-addresses) (`--step-addresses`), and if that changes anything they all go again.

The x86-64 backend also has `--shorten-instructions`, which is in [x86_64.md](x86_64.md).

They feed each other. Copy propagation puts a constant into a comparison, folding decides a jump with it, the code that can't be reached goes away, and then the stores it was reading are dead.

After the third step there's a check on which variables still have their address taken. If the last use of `&x` has gone, `x` no longer has to be in memory, so SSA is built again and `x` is split into values like any other variable.

## Inlining

`src/air/inline.rs` (`--inline-functions`) puts a copy of a function where it's called. The copy has variables and labels of its own. The arguments are copied to its parameters, and each `return` becomes a copy to the result and a jump to the end. As SSA hasn't been built yet, it doesn't matter that these can be set more than once, and there are no phis to look after. The later passes remove the copies.

Functions are done after those they call, so a short function which only calls other short functions ends up as one piece of code. This also deals with recursion, as a function can only be inlined once it's been done itself.

How large a function can be is at the top of the file. There's one limit for most functions, a higher one for those declared `inline`, and another for a `static` function which is only used once, as the original isn't needed any more. The sizes are from before anything is optimised, so copies and jumps aren't counted. The limits come from measuring SQLite, which got larger with higher ones but no faster.

These aren't inlined, whatever their size:

- functions declared `noinline`
- functions which call themselves
- those which use `va_start`, or have a variable-length array, as both depend on the function having a stack frame of its own
- those with large variables, which would be on the caller's stack for as long as the caller runs
- calls with arguments which don't match the function, which is possible without a prototype

A function which is only declared `inline` isn't usually generated, because another file has to define it. With this it is, but only to be inlined.

At the end, `src/air/unused.rs` removes any `static` functions and data which nothing refers to.

With `-g` there's no inlining, as there's no way yet to tell the debugger where the variables went.

## Rotating loops

A `while` or `for` loop is written with its test at the start, so each round has a jump out if it's over and another back to the start. `src/air/rotate.rs` (`--rotate-loops`) copies the test to the end, where one jump does both. The test at the start stays, but is only used once, and often goes away because the first answer is already known.

It matters to the other passes too. Whatever is in the loop is now only reached if it's going to be run at least once, so more can be moved out of it safely.

It's done before SSA is built, because an instruction can simply be copied then. A test of more than 12 instructions stays where it is, and so does one which isn't the only way into the loop.

## Constant folding

An instruction with constant operands becomes a copy of the result. Jumps and switches on a constant become plain jumps, or go away.

Some things are left alone even though the operands are known. Dividing by zero is undefined, but the program might never get there, so it's not for the compiler to complain about or to pick an answer for.

When a jump goes away, the block it went to loses a predecessor, and its phis have to lose the matching source.

## Simpler arithmetic

This is for an operation where only one side is constant. Dividing is the slowest thing which an ordinary instruction does, so dividing by a power of two becomes a shift, and a remainder becomes a mask. Multiplying by a power of two becomes a shift too. Adding zero or dividing by one does nothing, which is more common than it sounds: subtracting two `char` pointers divides by the size of a `char`.

Division of a negative number rounds towards zero, but a shift rounds down. So for a signed type, one less than the divisor is added first if the number is negative. That's still much quicker than dividing.

A constant on the left of something like `2 + x` is moved to the right, so that the passes and backends only have one case to look for.

Dividing by any other positive constant becomes a multiplication by its reciprocal, scaled up by a power of two, and then a shift down. The multiplier is rounded up, and has enough bits that the error never reaches the result. A remainder takes away the quotient times the divisor from the original number. This is in `simpler_arithmetic/division.rs`:

- A 32 bit number is extended, since the product fits in 64 bits.
- For 64 bits only the upper half of the product is needed, which is what `MultiplyHigh` gives. The optimiser is the only thing that makes one.
- Some unsigned divisors, such as 7, need a multiplier with one more bit than there's room for. With 32 bits a wider multiplier is used instead, and with 64 the missing part is added on afterwards.

Dividing by zero, by a negative number, or by more than half of the largest unsigned number is left alone.

## Unreachable code

This removes blocks that nothing leads to, jumps to the instruction straight after, and labels nothing jumps to.

## Common subexpressions

If an instruction does the same thing to the same values as an earlier one in its block, it becomes a copy of that one's result, and copy propagation then removes the copy. Programs rarely repeat themselves on purpose, but `a[i] += a[j]` hides several additions and multiplications, and so does a short function which is inlined twice.

Values never change once they're set, so there's no need to check whether anything in between did. Variables in memory do change, so expressions which use them are left alone.

Loads are different: a load through the same pointer, or of the same member of a struct, gives the same result until something changes memory. Any store or call counts as changing all of it, since nothing here knows which pointers could be equal. What was just stored is known too, so loading it straight back uses the value which was stored. Volatile objects are always read again, and so is everything after an atomic operation or a fence.

It doesn't look beyond one block. Doing that finds slightly more, but the results have to be kept in registers for longer, and code came out slower. Comparisons are left alone too, because they're usually part of a jump, which is quicker than keeping the answer.

## Copy propagation

If `b` is a copy of `a`, uses of `b` can use `a`. In SSA form that's nearly all there is to it, as neither can change.

Phis make it more interesting. A phi whose sources are all the same value is only a copy of that value. In a loop, one of the sources might be the phi itself, or another phi that depends on it. So the pass starts by assuming every phi is a copy, and goes back over them until it stops finding ones that aren't. Each can only be found out once, so it ends.

Copies that feed a phi are kept, because removing them can force the phi's values into different registers and need a new copy later.

A pointer which is only ever set to `&x` is another way of writing `x`, so loading or storing through it becomes a copy. The type has to match, and cover all of `x`. This matters most after inlining a function which was given `&x`. Once nothing else uses the address, `x` doesn't have to be in memory.

A variable which has to be in memory can still change, so it needs a separate analysis which follows copies forwards through the blocks. A call or a store through a pointer ends any copy that involves a variable whose address was taken.

Two operands are only swapped if they have the same size and signedness, and are both floating point or both not. The backends pick instructions based on an operand's type, so replacing an `int` with an `unsigned int` could turn a signed comparison into an unsigned one.

## Known branches

Careful code checks the same thing more than once, and inlining puts those checks next to each other. This removes them in two ways.

The first is for a test which an earlier one has already answered. If a block can only be reached by one side of a jump, then whatever that jump tested is known there, and in everything which that block always comes before. Each fact says which of less, equal and greater are still possible between two values, so several can be put together: `x >= 5` and `x <= 5` leave only equal. A fact about one constant can answer a test of another, such as `x < 10` after `x < 5`. Only integers and pointers have facts, because with a NaN none of the three is true.

The second is for a block that does nothing except test what the block before it decided. An inlined `return a && b;` gives a phi of 0 and 1, which the caller then tests. Each block that leads there with a constant can jump straight to where the test would have gone. A block that only jumps somewhere else is skipped in the same way.

The first block of a loop is never skipped, since that would make another way into the loop. If a function already has a loop with two ways in, nothing in it is skipped, as otherwise this might never finish.

## Loop invariants

An instruction in a loop which uses only constants, and values from outside the loop, gives the same result every time round. So it moves to the end of the block before the loop. Inner loops are done first, so that something can move out of several at once.

It could be wasted work, or worse, if the loop wouldn't have done it, so there are limits:

- Only blocks which are run every time round are looked at, not those after an `if`.
- Nothing which could trap is moved, such as division, unless it's by a positive constant.
- A load only moves if nothing in the loop changes memory, and if it's in the first block. That's always run at least once, so a bad pointer would have been used anyway.
- An address which can be part of the instruction that uses it, such as that of a struct's member, is free. Moving it would only use up a register, so it stays unless something which needs it moves.

A loop needs a single block before it which leads nowhere else. Nearly all do, and the rest are left alone.

What moves needs a register for the whole loop. To choose what doesn't get one, the register allocator counts a use inside a loop as eight, and one in a loop inside that as 64.

## Running totals

`total += x` in a loop loads `total`, adds to it, and stores it again, every time. If nothing else could see it, then it can be kept in a register, with one load before the loop and one store after it. The processor has to wait for each store before the next load, so this can double the speed of a short loop.

It's easy to get wrong, so all of these have to be true:

- The loop has only one way out, which is where the store goes.
- The loop is sure to store it at least once. Otherwise it would be written to when it shouldn't be, which could trap if it's read only.
- There are no calls, and nothing atomic or volatile in the loop.
- Nothing else in the loop could overlap it. Two things don't overlap if they're in different variables, or at different distances from the same pointer. A pointer from somewhere unknown could be to any variable that has had its address taken.

It becomes an ordinary variable that's set more than once, so SSA is built again to split it into values.

## Dead stores

For SSA values this starts with the instructions that have an effect, marks whatever they use, then whatever those use, and removes the rest. Doing it that way round also gets rid of two phis in a loop which are only used by each other, which counting uses would never do.

Variables in memory use liveness: a store is dead if nothing can read it before it's overwritten or the function returns.

Calls, volatile and atomic accesses, and `va_arg` are never removed.

## Stepped addresses

`grid[y][x]` needs `y` to be multiplied by the size of a row. In a loop over `y`, the address moves by the size of a row each time round, so a pointer can be kept and added to instead.

This looks for a signed counter which changes by a constant, and for addresses worked out from it by adding and multiplying. An unsigned counter could wrap around, so it's left alone. The first address is made before the loop by copying the instructions which work it out, with the counter's first value.

An address is only stepped if that saves a multiplication. An `int` or a pointer is close enough to the next one for an x86-64 instruction to find by itself, and a stepped pointer needs a register of its own.

It also has to be one which is used every time round. On CHERI, a pointer that goes too far outside what it points into can't be used again, even if it comes back.

This goes last because it hides which variable a pointer is to, and running totals need to know that.
