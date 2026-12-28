# Optimisation

The optimiser works on [AIR](air.md) in SSA form and leaves it in SSA form. It's off by default. `--optimize` turns on all four passes, and each has an option of its own, which the book's tests use.

`optimise_function` in `src/air/optimise.rs` runs them in this order until none of them change anything:

1. constant folding (`--fold-constants`)
2. unreachable code (`--eliminate-unreachable-code`)
3. copy propagation (`--propagate-copies`)
4. dead stores (`--eliminate-dead-stores`)

They feed each other. Copy propagation puts a constant into a comparison, folding decides a jump with it, the code that can't be reached goes away, and then the stores it was reading are dead.

After the second step there's a check on which variables still have their address taken. If the last use of `&x` has gone, `x` no longer has to be in memory, so SSA is built again and `x` is split into values like any other variable.

There's no inlining, no moving code out of loops, and no strength reduction beyond what the backends do for themselves.

## Constant folding

An instruction with constant operands becomes a copy of the result. Jumps and switches on a constant become plain jumps, or go away.

Some things are left alone even though the operands are known. Dividing by zero is undefined, but the program might never get there, so it's not for the compiler to complain about or to pick an answer for.

When a jump goes away, the block it went to loses a predecessor, and its phis have to lose the matching source.

## Unreachable code

This removes blocks that nothing leads to, jumps to the instruction straight after, and labels nothing jumps to.

## Copy propagation

If `b` is a copy of `a`, uses of `b` can use `a`. In SSA form that's nearly all there is to it, as neither can change.

Phis make it more interesting. A phi whose sources are all the same value is only a copy of that value. In a loop, one of the sources might be the phi itself, or another phi that depends on it. So the pass starts by assuming every phi is a copy, and goes back over them until it stops finding ones that aren't. Each can only be found out once, so it ends.

Copies that feed a phi are kept, because removing them can force the phi's values into different registers and need a new copy later.

A variable which has to be in memory can still change, so it needs a separate analysis which follows copies forwards through the blocks. A call or a store through a pointer ends any copy that involves a variable whose address was taken.

Two operands are only swapped if they have the same size and signedness, and are both floating point or both not. The backends pick instructions based on an operand's type, so replacing an `int` with an `unsigned int` could turn a signed comparison into an unsigned one.

## Dead stores

For SSA values this starts with the instructions that have an effect, marks whatever they use, then whatever those use, and removes the rest. Doing it that way round also gets rid of two phis in a loop which are only used by each other, which counting uses would never do.

Variables in memory use liveness: a store is dead if nothing can read it before it's overwritten or the function returns.

Calls, volatile and atomic accesses, and `va_arg` are never removed.
