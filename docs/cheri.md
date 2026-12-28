# The CHERI targets

On a CHERI processor a pointer is a capability. As well as an address, it has bounds, permissions, and a tag bit that software can't forge. Using one outside its bounds stops the program, and so does using one which was made out of thin air, as it won't have the tag.

There are two targets, and both are pure capability, meaning that every pointer is one:

- `riscv64y-none-elf` for programs without an operating system
- `riscv64y-unknown-freebsd` for CheriBSD

They use the [RISC-V backend](riscv64.md) with a different ABI. The main README explains which tools they need.

## Types

A pointer is 16 bytes, and has to be aligned to 16 for the tag to be kept. A `long` is still 8, and so is `size_t`, because an address is still 64 bits. asjcc's own check for whether a target has capabilities is that a pointer is bigger than a `long`.

`uintptr_t` can't be a `long` any more, since converting a pointer to one and back would lose the tag. There's a type for this, `__uintcap_t`, called `IntCap` in the code. It does arithmetic as a 64-bit integer but remembers which capability it came from. [air.md](air.md#capabilities) says how asjcc picks the capability when there are two operands.

## Bounds

The interesting part for a compiler is where bounds come from. `malloc` sets them on what it returns. For globals, the linker writes capabilities into a table with the size of each symbol, and code loads them from there with `lgy`. For that to work every symbol needs a size, and the linker doesn't see local labels. So names like `.LS0` become `__asjcc_S0` on these targets.

Variables on the stack are up to asjcc. When a program takes the address of one, the backend adds an instruction to set the bounds. For example, in this function:

```c
int pick(int n) { int t[4]; t[n] = n; return t[n]; }
```

the first access is:

```asm
	yaddi   a1, s0, -48
	ybndswi a1, a1, 16
	slli    a2, a0, 2
	yadd    a1, a1, a2
	sw      a0, 0(a1)
```

If `n` is 4 or more, or negative, the store traps.

It isn't needed when every use of the address can be seen to be inside the variable, as with `t[2]`. `find_contained` finds those and they go through the frame pointer, with no extra instructions.

Struct members don't get their own bounds. A pointer to one can reach the rest of the struct, and plenty of real code depends on that.

## Large objects

Bounds are compressed to fit, so for a large object they can only be multiples of some power of two. If an array's size isn't one, its capability would cover a little of whatever is next to it. `bounds_alignment` gives the multiple for a size, and big objects are padded and aligned to it, both in data and on the stack. Objects under 4096 bytes don't need any of this.

A variable-length array has to do the same when the program runs. `yamask` gives the alignment for its size.

## Copying

Copying a capability in two halves with integer loads would lose the tag. Anything which could have a pointer in it is copied with 16-byte loads and stores if it's aligned for them. That includes structs with arrays of `char` in them, as a program can keep whatever it likes in one. `can_hold_pointer` decides. Larger copies call `memcpy`, which has to keep tags too.

## Other differences

- Moving a pointer is `ymv` and `yadd` instead of `mv` and `add`, so MIR has separate instructions for pointers: `PtrAdd`, `PtrAddImm` and `PtrSetAddress`. The assembly printer turns them into ordinary ones for the plain RISC-V target.
- An offset can only be left for a later load to add if it's small. The backend doesn't put off adding a large one.
- There are no jump tables. An entry would have to be a capability, 16 bytes long and filled in when the program starts, so a `switch` is always compared.
- Read-only data containing pointers can't be in `.rodata`, for the same reason. It goes in `.data.rel.ro`, which becomes read-only after startup.
- Variadic arguments always go on the stack, never in registers.
- To compare two registers for equality, the one with the higher number goes first. The other order is reserved.
- Whether an atomic pointer has changed depends on all of the capability, and not only its address.

## CheriBSD

CheriBSD's ABI differs in two ways. Each is a flag on `RiscvAbi`.

A function doesn't use the stack pointer to get at its arguments on the stack. The caller passes a capability in `t6` which only covers those arguments (`has_bounded_args`), so a function can't go wandering through its caller's frame. The function moves it to `t0` before setting up its own frame, because the prologue needs `t6`. When there isn't anything on the stack for a variadic function, or one without a prototype, the caller passes zero.

Thread-local variables are reached through a table which each thread has, with a capability for every variable (`has_thread_table`). On the bare-metal target, the address is made from `tp` and asjcc sets the bounds itself.

## Builtins

`<cheriintrin.h>` has the usual functions such as `cheri_length_get` and `cheri_bounds_set`. They're macros for builtins, and most of those become a `CapabilityOp` in AIR and then a single instruction.
