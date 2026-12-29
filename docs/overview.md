# How asjcc works

These notes describe how the compiler is put together, for anyone who's about to change it. The code has the details.

A file goes through these stages in order:

| Stage | Code | Notes |
| --- | --- | --- |
| Preprocessing | `src/preprocessing.rs`, `src/preprocessing/` | [preprocessing.md](preprocessing.md) |
| Tokenising | `src/tokenising.rs`, `src/token.rs` | [tokenising.md](tokenising.md) |
| Parsing | `src/parsing.rs`, `src/ast.rs`, `src/symtab.rs` | [parsing.md](parsing.md) |
| Type checking and analysis | `src/types.rs`, `src/semantics.rs`, `src/expr.rs` | [semantics.md](semantics.md) |
| AIR, the three-address code | `src/air.rs`, `src/air/generate.rs`, `src/air/ssa.rs` | [air.md](air.md) |
| Optimisation | `src/air/optimise.rs`, `src/air/optimise/`, `src/air/inline.rs` | [optimisation.md](optimisation.md) |
| MIR, close to machine code | `src/mir/` | [mir.md](mir.md) |
| Assembly | `src/asm/` | with each backend |

There are two backends. [x86_64.md](x86_64.md) covers x86-64 Linux, along with the debug information, which only that target has. [riscv64.md](riscv64.md) covers 64-bit RISC-V Linux. The two CHERI targets share the RISC-V backend, and what's different about them is in [cheri.md](cheri.md).

asjcc stops at assembly. Assembling and linking are done by whatever C toolchain the target uses.

## The driver

`src/driver.rs` parses the command line and runs the stages. The function to start with is `codegen`, which is short and calls everything in order.

Several files can be given at once. They're compiled one after another, and no assembly is written until all of them have compiled, so a mistake in the last file doesn't leave the output of the others lying around. The `.s` files go in a temporary directory unless `-S` was used.

These options stop early, which helps when working out which stage has gone wrong:

- `-E` prints the preprocessed text
- `--lex` counts the tokens
- `--parse` stops after parsing
- `--validate` stops after type checking
- `--codegen` prints the AIR and the MIR, which is a lot of output for anything but a tiny file

## Targets

`src/target.rs` has the list of targets. Each one says which ABI it uses, which macros are predefined, where the system headers are, how to run the linker, and which backend to use.

The front end can't ignore the target completely. The type of `40000000000` depends on the size of a `long`, `sizeof` has to be known while parsing, and preprocessing `#if` needs the predefined macros. What it needs is behind the `Abi` trait in `src/abi.rs`. The driver sets the ABI once before doing anything else, and `abi()` returns it from anywhere. It's a global because nearly every function that touches a type would need it otherwise. It also means that one run of asjcc can only compile for one target.

## Things used throughout

The AST, the AIR and the x86-64 MIR are arenas: a `Vec` of nodes which refer to each other by index. A pass can change a node without having to rebuild what points at it.

`src/walk.rs` has the trait for walking the AST. Passes can be put together in a tuple, and then they all run in a single walk.

Every position in the source is an offset into the preprocessed text. The preprocessor can turn an offset back into a file, line and column, and nothing else has to know that macros or headers existed.
