# asjcc

> **Note:** asjcc began as an implementation of the compiler in *Writing a C Compiler* by Nora Sandler. The book chapters can be found on the [`book`](https://github.com/oddsoc/asjcc/tree/book) branch.

**asjcc** is an in-development C compiler, written in Rust. The long-term vision is for it to serve as a playground for exploring language design.

[docs/DESIGN.md](docs/DESIGN.md) describes how each stage works and why it was done that way.

---

## Current Limitations

asjcc runs on Linux on x86_64. It can compile for that, or for Linux on 64-bit RISC-V with `--target=riscv64-linux-gnu`, which doesn't support `-g` yet. There's also experimental support for [CHERI](#cheri).

---

## Building

asjcc targets stable Rust (edition **2024**) and depends only on the Rust standard library and unicode-ident crate. However, the preprocessor and tokeniser can take advantage of SIMD acceleration when built with the nightly Rust compiler - just enable the "simd" feature. 

To build without SIMD acceleration:

```bash
cargo build -r
```

or, with SIMD acceleration:

```bash
cargo +nightly build -r --features "simd"
```

To install it, or update what's installed, run this:

```bash
cargo install --path . --locked
```

That puts `asjcc` in `~/.cargo/bin`, which has to be in `$PATH`. The headers it needs are part of the program, so nothing else is installed. `--root <dir>` puts it in `<dir>/bin` instead.

## Tests

`scripts/ci.sh` runs all of the tests described here, and checks the formatting and Clippy's lints too. It takes about ten minutes, and says which of them failed. Name some to only run those, for example `scripts/ci.sh lint test`.

`scripts/docker.sh` runs a command in a container which has everything the tests need. It only needs Docker, and makes the container the first time. What's built there is kept in `target/docker`. To run everything other than the tests for CHERI:

```bash
scripts/docker.sh scripts/ci.sh
```

With `CHERI=1` the container also has [the tools for CHERI](#cheri) and CheriBSD, so nothing is left out. They have to be built from source, using [cheribuild](https://github.com/CTSRD-CHERI/cheribuild), so making it takes about three hours the first time:

```bash
CHERI=1 scripts/docker.sh scripts/ci.sh
```

`scripts/book.sh` runs [the book's tests](https://github.com/nlsandler/writing-a-c-compiler-tests), and needs `test_compiler` from there to be in your `PATH`. It can be given a chapter, and a stage of that chapter.

`scripts/test.sh` runs asjcc's own tests. The ones for RISC-V are only run if `riscv64-linux-gnu-gcc` and `qemu-riscv64` are installed, and use `gdb-multiarch` to test `-g`, and the ones for CHERI if [its tools](#cheri) are.

To add a test, put it in the right directory in `tests` and it will be run:

| Directory | Tests |
|---|---|
| `portable` | Work for every target, even without an operating system. They return 0, or the number of the check which failed. |
| `hosted` | The same, but need a whole C library. A second file for a test ends with `_other.c`. |
| `c23` | The same, but need `-std=c23`. |
| `preprocessor` | The same, but need some `-D`, `-U` and `-I` options. They're also tried with `-E`. |
| `diagnostics` | Are only validated. What that should print is in a `.txt` file with the same name. |
| `debug` | Is debugged with GDB. |
| `purecap` | Are for CHERI, and are run by `scripts/test_purecap.sh`. |
| `cheribsd` | Are only for CheriBSD, and are run by `scripts/test_cheribsd.sh`. |

## GCC's torture tests

`scripts/test_torture.sh` downloads GCC's torture tests, and runs the ones which are standard C17. It needs gcc, git and perl. Give it part of a name to only run some of them, for example `scripts/test_torture.sh execute/ieee`.

## GCC's gcc.dg tests

`scripts/test_gcc_dg.sh` downloads GCC's `gcc.dg` tests, and runs the ones for C99, C11 and C17. These go through the standard one feature at a time, and also check that mistakes are found. gcc decides what should happen in each. It needs gcc, git and perl. Tests for optional features which asjcc doesn't have are left out, unless `OPTIONAL=1` is set. Give it part of a name to only run some of them, for example `scripts/test_gcc_dg.sh c11-align`.

What asjcc is known to get wrong in these and in Clang's tests is listed in `tests/known`, and only anything else counts as a failure. Run the script with `UPDATE_KNOWN=1` to change the list.

## Clang's tests

`scripts/test_clang.sh` does the same with Clang's tests, which include one for each defect report and for most of the papers which changed C. Tests of extensions and of other languages are left out. It needs gcc, git and perl. Give it part of a name to only run some of them, for example `scripts/test_clang.sh C/drs`.

## Csmith

`scripts/test_csmith.sh` compiles programs which [Csmith](https://github.com/csmith-project/csmith) makes up at random, and checks that they do the same as when they're compiled with gcc. It downloads and builds Csmith the first time, and needs cmake, curl, g++, m4 and perl. The same programs are used each time, unless you give it how many to try and which seed to start from, for example `scripts/test_csmith.sh 500 1000`. Any which fail are kept in `target/csmith/failed`.

## Tokeniser Performance

I've measured the performance of the tokeniser (using Criterion) at **~945MiB/s (4.55 cpb)** on the sqlite3.c amalgamation* with SIMD enabled, and **~644MiB/s (6.68 cpb)** without. Tested on an AMD EPYC 9655, YMMV.

*preprocessed to remove # directives but with comments left in place.

To run the benchmark yourself, with simd:

```bash
cargo +nightly bench --features "simd" --bench tokeniser
```

or, without simd:

```bash
cargo bench --bench tokeniser
```

---

## Usage

```
asjcc [options] <file.c> [<file.c> ...]
```

asjcc compiles one or more C source files into an executable. It calls out to `cc` (gcc or clang) to assemble and link, so a C toolchain must be installed on your system.

### Examples

Compile a single file — produces an executable named `prog` in the current directory:

```bash
asjcc prog.c
```

Compile and write the output to a specific path:

```bash
asjcc -o build/my_program src/main.c
```

Compile to an object file without linking:

```bash
asjcc -c prog.c
```

Produce assembly output (`prog.s` written next to the source file):

```bash
asjcc -S prog.c
```

Compile multiple source files into a single executable:

```bash
asjcc -o my_app src/a.c src/b.c src/c.c
```

Link against an external library:

```bash
asjcc -lm -o math_app main.c
```

Programs with `_Atomic` objects which are too large for the processor to use in one go, such as a `long double`, need libatomic, as they do with gcc:

```bash
asjcc -latomic -o program main.c
```

Compile for 64-bit RISC-V, and run the result with QEMU. This needs a cross compiler, `riscv64-linux-gnu-gcc`, to assemble and link, and its C library's headers in `/usr/riscv64-linux-gnu/include`:

```bash
asjcc --target=riscv64-linux-gnu -o prog prog.c
qemu-riscv64 -L /usr/riscv64-linux-gnu ./prog
```

#### CHERI

With `--target=riscv64y-none-elf` every pointer is a CHERI capability, which can only be used to access what it points to. Going outside an array or a variable, or using a pointer which was made from a number, stops the program instead of doing something else. This is for version 0.9.10 or later of the RVY extension, and programs which run without an operating system.

It needs a `clang`, `lld` and `qemu-system-riscv64y` which are for that extension. These have been tested: the `rvy-0910-wip` branch of [LLVM](https://github.com/Capabilities-Limited/cheri-alliance-llvm-project), and its version of [QEMU](https://github.com/Capabilities-Limited/cheri-alliance-qemu). `tests/purecap/bare` has an example of what a program needs to start:

```bash
asjcc --target=riscv64y-none-elf -c -o prog.o prog.c
```

`uintptr_t` can hold a capability, as it's `__uintcap_t`, so a pointer which is converted to it and back can still be used. `<cheriintrin.h>` has functions for looking at capabilities and limiting them, such as `cheri_length_get` and `cheri_bounds_set`.

`--target=riscv64y-unknown-freebsd` is for programs which run on [CheriBSD](https://www.cheribsd.org), and has to be told where its headers and libraries are:

```bash
asjcc --target=riscv64y-unknown-freebsd --sysroot=<dir> -o prog prog.c
```

`scripts/test_cheribsd.sh` starts CheriBSD with QEMU and runs asjcc's tests there. It explains what it needs. The `cheri-rv64y-0910` branch of [CheriBSD](https://github.com/CTSRD-CHERI/cheribsd) has been tested.

`scripts/test_cheribsd_sqlite.sh` compiles SQLite and runs some queries with it there, checking the results against gcc's.

Debug a program with GDB:

```bash
asjcc -g -o prog prog.c
gdb ./prog
```

### Options

| Flag | Description |
|---|---|
| `-o <path>` | Write output to `<path>`. Defaults to `<name>` for single-file builds or `a.out` for multi-file builds. |
| `-c` | Compile only — produce `.o` object files without linking. |
| `-S` | Produce assembly (`.s`) files next to the source files instead of a final executable. |
| `-g` | Include information for debuggers such as GDB. Variables are kept on the stack so that they can always be found, so the code is slower. GDB needs to know about CHERI to debug programs for it. |
| `-fPIC` | Generate code which can go in a shared library. This is only for x86-64 and CheriBSD, and so are the next two. |
| `-shared` | Make a shared library, using `-fPIC`. |
| `-pie` | Make a program which can be loaded anywhere in memory. |
| `-l <lib>` | Link against library `<lib>`. Can be specified multiple times. Passed through to `cc` as `-l<lib>`. |
| `-D <name>[=<value>]` | Define a macro. Can be specified multiple times. |
| `-U <name>` | Undefine a macro. Can be specified multiple times. |
| `-I <dir>` | Search `<dir>` for headers. Can be specified multiple times. |
| `-E` | Stop after preprocessing — print the result, or write it to the `-o` path. |
| `--lex` | Stop after tokenisation — print the token stream and exit. |
| `--parse` | Parse and check the files, showing any errors and warnings, without generating code. |
| `--codegen` | Run the full pipeline and print intermediate representations (AIR, MIR) to stdout. |
| `-std=<standard>` | The version of C to compile: `c17`, the default, or `c23`, which isn't complete. `gnu17` and `gnu23` mean the same. |
| `--target=<target>` | What to compile for: `x86_64-linux-gnu`, the default, `riscv64-linux-gnu`, `riscv64y-none-elf` or `riscv64y-unknown-freebsd`. |
| `--sysroot=<dir>` | Use the headers and libraries in `<dir>`. |
| `-O0` | Don't optimise, which is the default. |
| `-O1` | Enable the optimisations below, other than `--inline-longer-functions`, which makes programs larger and slower to compile. |
| `-O2` | Enable all of the optimisations below. |
| `--use-maths-instructions` | Use an instruction instead of calling `fabs`, `sqrt` or the versions of them for `float`. |
| `--inline-functions` | Put short functions where they're called, and remove any `static` ones which aren't needed. This does nothing with `-g`. |
| `--inline-longer-functions` | Do the same for longer functions, most of all if they're called in a loop, and put copies of functions which call themselves in themselves. |
| `--rotate-loops` | Test whether a loop carries on at the end of it, so there's one jump each time round and not two. |
| `--fold-constants` | Evaluate constant expressions at compile time. |
| `--simplify-arithmetic` | Use shifts and masks for powers of two, multiply instead of dividing by other constants, and remove arithmetic which does nothing. |
| `--expand-copies` | Copy or set a few bytes on x86-64 without calling `memcpy`, `memmove` or `memset`. |
| `--eliminate-unreachable-code` | Remove code which can never run, along with useless jumps and labels. |
| `--split-structs` | Keep the members of a struct, or the parts of a complex number, in registers instead of in memory. |
| `--eliminate-common-subexpressions` | Work out a value once if it's needed again soon after. |
| `--propagate-copies` | Replace variables with the values last copied to them. |
| `--follow-known-branches` | Don't test what's already known. |
| `--move-loop-invariants` | Do what's the same each time round a loop once, before it. |
| `--keep-running-totals` | Keep what a loop changes in memory in a register until the loop ends. |
| `--eliminate-dead-stores` | Remove instructions whose results are never used. |
| `--step-addresses` | Move a pointer on each time round a loop, rather than multiplying to find where it should be. |
| `--combine-range-checks` | Find whether a number is in a range with one comparison instead of two. |
| `--use-conditional-moves` | Choose between two values without a branch, on x86-64. |
| `--use-tail-calls` | Jump to a function which is called just before returning, so that it returns straight to the caller. This does nothing with `-g`. |
| `--reorder-blocks` | Put what's likely to run next after each branch, and what's unlikely to run at all at the end of the function. This does nothing with `-g`. |
| `--shorten-instructions` | Use smaller x86-64 instructions which do the same thing. |
| `--free-frame-pointer` | Find what's on the stack from the stack pointer, so the frame pointer isn't needed. On x86-64, `rbp` can then hold a value. This does nothing with `-g`. |
| `--reuse-reloads` | Don't load a value from the stack into a register which still has it, on x86-64. |
| `--load-whole-registers` | Load one or two bytes into all of a register on x86-64, so as not to wait for what's in the rest of it. |
| `--make-constants` | Make floating point constants from integers on RISC-V, instead of loading them, where it's quicker. |
| `--clear-with-memset` | Call `memset` to clear large variables on RISC-V, instead of storing one word at a time. |
| `--share-addresses` | Don't make the same address or constant more than once on RISC-V, and make them before a loop instead of in it. |
| `--share-loads` | Don't load the same variable again on RISC-V if it can't have changed. |
| `--omit-frame-pointer` | Don't set up `rbp` in x86-64 functions which have nothing on the stack. This does nothing with `-g`. |
| `--help` | Print usage information and exit. |

### Exit behaviour

- If no source files are provided, the compiler exits with an error.
- `-o` can only be specified once; specifying it twice is an error.
- Unknown options cause the compiler to exit with an error message.
