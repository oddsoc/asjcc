# orc

**orc** is an in-development C compiler based on the book *Writing a C Compiler* by Nora Sandler.

The compiler currently supports all C language features required to pass the book's official test suite up through **chapter 20**, including every extra-credit feature. I have also added support for some features not covered by the book, for example, orc can handle lazy array initialisers with nested brackets omitted (see tests/diagnostics/array_decls.c for examples that are handled).

The long-term vision for orc is to serve as a playground for exploring language design. For now, I am focussed on working through the book with a secondary goal of learning Rust as I go along.

Each chapter corresponds to a single commit in the repository, the only exception is chapters 6 and 7 — the test cases for chapter 7 passed as a side effect of changes I made for chapter 6 (oops!). 

To keep the history aligned with the book, commits are limited to chapter completions. Each commit will contain the changes needed to pass the chapter's test cases and will also incorporate any refactoring, bug fixes, and general improvements made since completing the previous chapter.

While the implementation mostly follows the book’s approach, some areas differ, orc has a hand written tokeniser for example (for more on that see [performance](#tokeniser-performance)).

---

## Current Limitations

orc runs on Linux on x86_64. It can compile for that, or for Linux on 64-bit RISC-V with `--target=riscv64-linux-gnu`, which doesn't support `-g` yet. There's also experimental support for [CHERI](#cheri).

---

## Building

orc targets stable Rust (edition **2024**) and depends only on the Rust standard library and unicode-ident crate. However, the preprocessor and tokeniser can take advantage of SIMD acceleration when built with the nightly Rust compiler - just enable the "simd" feature. 

To build without SIMD acceleration:

```bash
cargo build -r
```

or, with SIMD acceleration:

```bash
cargo +nightly build -r --features "simd"
```

## Tests

`scripts/test.sh` runs the book's tests and orc's own. The ones for RISC-V are only run if `riscv64-linux-gnu-gcc` and `qemu-riscv64` are installed, and the ones for CHERI if [its tools](#cheri) are.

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
orc [options] <file.c> [<file.c> ...]
```

orc compiles one or more C source files into an executable. It calls out to `cc` (gcc or clang) to assemble and link, so a C toolchain must be installed on your system.

### Examples

Compile a single file — produces an executable named `prog` in the current directory:

```bash
orc prog.c
```

Compile and write the output to a specific path:

```bash
orc -o build/my_program src/main.c
```

Compile to an object file without linking:

```bash
orc -c prog.c
```

Produce assembly output (`prog.s` written next to the source file):

```bash
orc -S prog.c
```

Compile multiple source files into a single executable:

```bash
orc -o my_app src/a.c src/b.c src/c.c
```

Link against an external library:

```bash
orc -lm -o math_app main.c
```

Compile for 64-bit RISC-V, and run the result with QEMU. This needs a cross compiler, `riscv64-linux-gnu-gcc`, to assemble and link, and its C library's headers in `/usr/riscv64-linux-gnu/include`:

```bash
orc --target=riscv64-linux-gnu -o prog prog.c
qemu-riscv64 -L /usr/riscv64-linux-gnu ./prog
```

#### CHERI

With `--target=riscv64y-none-elf` every pointer is a CHERI capability, which can only be used to access what it points to. Going outside an array or a variable, or using a pointer which was made from a number, stops the program instead of doing something else. This is for version 0.9.10 or later of the RVY extension, and programs which run without an operating system.

It needs a `clang`, `lld` and `qemu-system-riscv64y` which are for that extension. These have been tested: the `rvy-0910-wip` branch of [LLVM](https://github.com/Capabilities-Limited/cheri-alliance-llvm-project), and its version of [QEMU](https://github.com/Capabilities-Limited/cheri-alliance-qemu). `tests/purecap/bare` has an example of what a program needs to start:

```bash
orc --target=riscv64y-none-elf -c -o prog.o prog.c
```

`uintptr_t` can hold a capability, as it's `__uintcap_t`, so a pointer which is converted to it and back can still be used. `<cheriintrin.h>` has functions for looking at capabilities and limiting them, such as `cheri_length_get` and `cheri_bounds_set`.

`--target=riscv64y-unknown-freebsd` is for programs which run on [CheriBSD](https://www.cheribsd.org), and has to be told where its headers and libraries are:

```bash
orc --target=riscv64y-unknown-freebsd --sysroot=<dir> -o prog prog.c
```

`scripts/test_cheribsd.sh` starts CheriBSD with QEMU and runs orc's tests there. It explains what it needs. The `cheri-rv64y-0910` branch of [CheriBSD](https://github.com/CTSRD-CHERI/cheribsd) has been tested.

`scripts/test_cheribsd_sqlite.sh` compiles SQLite and runs some queries with it there, checking the results against gcc's.

Debug a program with GDB:

```bash
orc -g -o prog prog.c
gdb ./prog
```

### Options

| Flag | Description |
|---|---|
| `-o <path>` | Write output to `<path>`. Defaults to `<name>` for single-file builds or `a.out` for multi-file builds. |
| `-c` | Compile only — produce `.o` object files without linking. |
| `-S` | Produce assembly (`.s`) files next to the source files instead of a final executable. |
| `-g` | Include information for debuggers such as GDB. Variables are kept on the stack so that they can always be found, so the code is slower. |
| `-l <lib>` | Link against library `<lib>`. Can be specified multiple times. Passed through to `cc` as `-l<lib>`. |
| `-D <name>[=<value>]` | Define a macro. Can be specified multiple times. |
| `-U <name>` | Undefine a macro. Can be specified multiple times. |
| `-I <dir>` | Search `<dir>` for headers. Can be specified multiple times. |
| `-E` | Stop after preprocessing — print the result, or write it to the `-o` path. |
| `--lex` | Stop after tokenisation — print the token stream and exit. |
| `--parse` | Stop after parsing — run the tokeniser and parser, then exit. |
| `--validate` | Run the parser and full semantic analysis (type checking, etc.) without generating code. |
| `--codegen` | Run the full pipeline and print intermediate representations (three-address-code, MIR) to stdout. |
| `-std=<standard>` | The version of C to compile: `c17`, the default, or `c23`, which isn't complete. `gnu17` and `gnu23` mean the same. |
| `--target=<target>` | What to compile for: `x86_64-linux-gnu`, the default, `riscv64-linux-gnu`, `riscv64y-none-elf` or `riscv64y-unknown-freebsd`. |
| `--sysroot=<dir>` | Use the headers and libraries in `<dir>`. |
| `--optimize` | Enable all of the optimisations below. None are enabled by default. |
| `--fold-constants` | Evaluate constant expressions at compile time. |
| `--eliminate-unreachable-code` | Remove code which can never run, along with useless jumps and labels. |
| `--propagate-copies` | Replace variables with the values last copied to them. |
| `--eliminate-dead-stores` | Remove instructions whose results are never used. |
| `--help` | Print usage information and exit. |

### Exit behaviour

- If no source files are provided, the compiler exits with an error.
- `-o` can only be specified once; specifying it twice is an error.
- Unknown options cause the compiler to exit with an error message.
