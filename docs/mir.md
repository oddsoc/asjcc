# MIR

MIR is the last form of the code before assembly. An instruction in MIR is an instruction of the processor, more or less, but its operands can be pseudo registers, which stand for a value that hasn't been given a place yet.

Each backend has its own MIR. They don't have much in common: x86-64 instructions overwrite one of their operands and can use memory for either, RISC-V instructions have a separate destination and only load and store touch memory. The only thing the driver sees is `Code`, a trait with one method, `emit`, which writes the assembly file.

Both backends go through the same steps:

1. Remove the phis from the AIR.
2. Choose instructions for each function, with pseudo registers for operands.
3. Allocate registers.
4. Rewrite what isn't a real instruction, now that it's known what ended up on the stack, and add the code for entering and leaving the function.

The rest of this is about the code they share, which is in `src/mir/`.

## Lowering

`lower.rs` has the trait `Lower`, which goes through the objects in a program and the instructions of each function. A backend implements it by saying how to do one AIR instruction, a comparison and a jump, and how to start and finish a function.

## Which variables can be in registers

A variable gets a pseudo register if it's small enough to fit and nothing takes its address. Everything else is given a place in the stack frame straight away. `aliased_variables` in `addressing.rs` finds those which have to be in memory.

## Addresses

AIR works out an address in one instruction and uses it in another. Processors can do some of that in the load itself, for example `movl 0(%rdi, %rdx, 4), %edx`.

`find_foldable` looks for addresses that can be treated like this. Every use has to be a load, a store, or another address made from it. They all have to be in the same block, and before anything the address depends on changes. For these, the backend doesn't emit any code at the point where the address is made. It remembers what the pointer points at, and uses that when it gets to the load.

A comparison followed by a jump gets similar treatment. If the jump is the only use of the result, there's no need to make a 0 or 1 and then test it. `as_compare_and_jump` finds these.

## Switches

`switches.rs` sorts out the cases of a `switch`. Cases which are close together are grouped, and a group becomes a jump table if it has at least five cases and no more than four entries in the table for each. Other cases are groups of one. On x86-64 the entries of a table are relative to its start, so it works in position-independent code.

Up to four groups are tried one after another. With more than that, the code compares with the middle one and does each half in the same way. All of this is turned into a list of steps, such as "go to this label if the value is 5", which each backend has instructions for.

## Data

`data.rs` has the static variables, strings, constants and jump tables of a program. They're the same for every target apart from the size of a pointer and the format of a `long double`, so both the lowering and the printing in `src/asm/syntax.rs` are shared.

## Register allocation

`regalloc.rs` allocates registers by colouring a graph. It doesn't know what processor it's for. A backend tells it how many integer and floating point registers there are, which of them a function has to save, what each instruction reads and writes, and where the jumps go. It gets back a register or a stack slot for each pseudo register.

Real registers and pseudo registers are both nodes in the graph. Two nodes have an edge between them if they're needed at the same time, and can't share a register. Instructions that insist on certain registers don't need any special handling. A call writes every register that it's allowed to overwrite, so anything needed after the call has an edge to all of those and ends up somewhere safe.

Then it goes like this:

1. Look for copies between two nodes with no edge between them, and merge the nodes if that can't make the graph harder to colour (the Briggs and George tests). Once merged, the copy does nothing and is dropped. This repeats until there's nothing left to merge.
2. Take nodes out of the graph one at a time, starting with any that have fewer neighbours than there are registers. If there aren't any, take the one that looks cheapest to keep in memory, which is the one with the fewest uses for its number of neighbours.
3. Put them back in reverse order, giving each a register that none of its neighbours has. If there isn't one, it goes on the stack.

Registers that would have to be saved are chosen last, so a small function usually doesn't save any.

A textbook allocator would then add loads and stores for whatever went on the stack and start again. asjcc keeps a few registers aside for that instead, and never allocates them. Those registers are lost even to functions that don't need them, but there's only ever one pass.

The number of uses doesn't take loops into account, so a value used once in an inner loop looks cheaper than one used twice outside it.
