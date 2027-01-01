# The design of asjcc

This describes how asjcc is put together, what each stage does, and why it was done that way. It's for anyone who is about to change the compiler, or who wants to know what to expect from the code it produces. The code has the details, so this names the files and functions to look at and explains the decisions which aren't obvious from reading them.

How to build it, run it and test it is in the [README](../README.md).

## Contents

1. [Overview](#overview)
2. [The driver](#the-driver)
3. [Targets and ABIs](#targets-and-abis)
4. [Shared structures](#shared-structures)
5. [Preprocessing](#preprocessing)
6. [Tokenising](#tokenising)
7. [Parsing](#parsing)
8. [Types](#types)
9. [Type checking and analysis](#type-checking-and-analysis)
10. [Constant evaluation](#constant-evaluation)
11. [AIR](#air)
12. [Generating AIR](#generating-air)
13. [Control flow and SSA form](#control-flow-and-ssa-form)
14. [Optimisation](#optimisation)
15. [Leaving SSA form](#leaving-ssa-form)
16. [MIR and lowering](#mir-and-lowering)
17. [Register allocation](#register-allocation)
18. [The x86-64 backend](#the-x86-64-backend)
19. [The RISC-V backend](#the-risc-v-backend)
20. [The CHERI targets](#the-cheri-targets)
21. [Debug information](#debug-information)
22. [Errors and warnings](#errors-and-warnings)
23. [Testing](#testing)
24. [Known limits](#known-limits)
25. [Making common changes](#making-common-changes)

## Overview

asjcc is a compiler for C17, written in Rust. Its only dependency in a normal build is `unicode-ident`, which has the tables of characters that C23 allows in names. It produces assembly for x86-64 Linux, 64-bit RISC-V Linux, and two CHERI versions of RISC-V, and leaves assembling and linking to an existing C toolchain.

A file goes through these stages in order:

| Stage | From | To | Code |
| --- | --- | --- | --- |
| Preprocessing | files | text | `src/preprocessing.rs`, `src/preprocessing/` |
| Tokenising | text | tokens | `src/tokenising.rs`, `src/token.rs` |
| Parsing | tokens | AST and symbol table | `src/parsing.rs`, `src/ast.rs`, `src/symtab.rs` |
| Checking and folding | AST | AST with types | `src/types.rs`, `src/semantics.rs`, `src/expr.rs`, `src/semantics/jumps.rs` |
| Generating AIR | AST | AIR | `src/air.rs`, `src/air/generate.rs` |
| Optimising | AIR | AIR | `src/air/optimise.rs`, `src/air/optimise/`, `src/air/ssa.rs` |
| Lowering | AIR | MIR | `src/mir/` |
| Printing | MIR | assembly | `src/asm/` |

There are three representations of the program along the way. The AST is C, with every name resolved and every conversion written out. AIR is a list of simple instructions which is the same for every target. MIR is a list of processor instructions, and each backend has its own.

### What it's trying to be

Most of the decisions in this document follow from a few preferences.

The compiler should be readable. Each stage does one job and hands over a complete result. When a cleverer method gains a little speed at the cost of a lot of code, the simpler one is used.

The generated code has to be correct before it's fast. An optimisation is left out where it can't be sure, and most of the limits in a pass are there because of a case which would go wrong without them.

How good the generated code is matters more than how fast the compiler runs, up to a point. The passes over AIR mostly look through a whole function several times, and rebuild what they need to know about it instead of keeping it up to date.

There should be one way of doing each thing. The backends share register allocation, switch planning, address folding and data. The code which decides whether `a < b` is true for two constants exists once, although two folders use it.

### Whole files at once

Each stage finishes before the next begins, apart from the tokeniser, which the parser runs as it goes. The whole file is held in memory as text, then as an AST, then as AIR.

The alternative is to compile one function at a time and forget it, as small compilers often do. That uses much less memory. But having the whole file is what allows functions to be inlined whatever order they're written in, unused `static` functions to be dropped, and an error at the end of the file to prevent any output. It also means that each stage can be run and tested by itself.

### Following a function through

This function is used as the example for several stages:

```c
int sum(int *a, int n)
{
    int total = 0;
    for (int i = 0; i < n; i++)
        total += a[i];
    return total;
}
```

The parser turns it into a tree in which `total` and `i` have become `total.1` and `i.2` or similar, with numbers for their scopes. The type annotator makes the conversions explicit, so that `a[i]` is `*(a + (long)i)`. AIR generation flattens it into about ten instructions, SSA form splits `total` and `i` into separate values, and the backend turns the multiplication by four and the addition into part of the load. The result without any optimisation is:

```asm
sum:
	pushq   %rbp
	movq    %rsp, %rbp
	movl    $0, %eax
	movl    $0, %ecx
.L0:
	cmpl    %esi, %ecx
	jge     .L1
	movslq  %ecx, %rdx
	movl    0(%rdi, %rdx, 4), %edx
	addl    %edx, %eax
	addl    $1, %ecx
	jmp     .L0
.L1:
	popq    %rbp
	ret
```

This is already reasonable code, because registers are always allocated properly. Many compilers keep every variable on the stack unless asked to optimise. asjcc only does that with `-g`.

## The driver

`src/driver.rs` parses the command line and runs the stages. The function to start with is `codegen`, which is short and calls everything in order.

Several files can be given at once. They're compiled one after another, and no assembly is written until all of them have compiled, so a mistake in the last file doesn't leave the output of the others lying around. The cost is that the MIR for every file is in memory at the same time.

The assembly goes in a temporary directory called `asjcc-<pid>-<n>` unless `-S` was used. Each file gets a numbered directory inside it, so `a/util.c` and `b/util.c` don't overwrite each other. The directory is made new rather than reused, which lets a parallel build run many copies of asjcc at once.

These options stop early, which helps when working out which stage has gone wrong:

| Option | Stops after | Prints |
| --- | --- | --- |
| `-E` | preprocessing | the text |
| `--lex` | tokenising | the number of tokens |
| `--parse` | type checking and analysis | errors and warnings |
| `--codegen` | generating code, unless there's also `-S` or `-o` | the AIR and the MIR as Rust structures |

Parsing and checking share an option. They're separate stages in the code, but a parser which accepts a program with a type error in it isn't much use to anyone, and the messages are clear about what was wrong.

If more than one is given, the one that's furthest down the `Action` enum wins, whatever order they're written in. `--codegen` prints a lot for anything but a tiny file.

### Using an existing assembler and linker

asjcc stops at assembly text and runs `cc`, `riscv64-linux-gnu-gcc` or `clang` for the rest. Writing object files directly would be faster and remove the need for a toolchain, but it means encoding every instruction, writing ELF with relocations, and knowing where each system keeps its startup files and libraries. Text can also be read when something goes wrong, and the assembler checks that each instruction exists.

The assembler is relied on for a few other things: it makes the DWARF line table from `.loc` directives, picks short or long jumps, and on RISC-V it works with the linker to shorten calls.

### Optimisation options

Every optimisation has its own option, and `-O1` and `-O2` turn on several at once. They're listed once, in the `optimisations!` macro in `src/air/optimise.rs`, which makes a struct of flags and works out the name of each option from its field. Having them separate makes it possible to find which pass broke a program, and the tests for the book asjcc began with need them that way.

`-O2` turns on everything. `-O1` leaves out [inlining longer functions](#inlining), which is the only optimisation that makes programs much larger, and takes the most time. With it, SQLite is 20% larger and takes about 40% longer to compile, for 5% more speed. Everything else tends to make programs smaller as well as faster, so there's no use for a level in between. `-O0` is the default. A level replaces whatever came before it, so other options for optimisations go after it.

`-g` turns inlining off, because there's no way yet to describe where an inlined variable went. It turns [ordering blocks](#ordering-blocks) off too, as the debug information says where each scope starts and ends, and moving blocks around would put some of the code of one outside it. The other optimisations still run, but have less to do, for reasons given under [debug information](#debug-information).

## Targets and ABIs

`src/target.rs` has the list of targets as an enum. Each function on it answers one question: which ABI the target uses, which macros are predefined, where the system headers are, which program to link with and what to pass it, and which backend generates its code. Adding a target means adding a case to each of those, and the Rust compiler points out any which were missed.

The front end can't ignore the target completely. The type of a constant depends on the size of a `long`, `sizeof` has to be known while parsing, and `#if` needs the predefined macros. What it needs is in the `Abi` struct in `src/abi.rs`:

| Field | x86-64 | RISC-V | CHERI |
| --- | --- | --- | --- |
| `pointer_size` | 8 | 8 | 16 |
| `is_char_signed` | yes | no | no |
| `long_double_format` | x87 extended | IEEE quad | IEEE quad |
| `va_list_type` | array of one struct | pointer | pointer |
| `has_bounded_args` | no | no | only on CheriBSD |
| `has_thread_table` | no | no | only on CheriBSD |

Everything else is the same for all of them: an `int` is 4 bytes, a `long` is 8, and the stack is aligned to 16. Those are constants. They would have to become fields for a 32-bit target, or for Windows, where a `long` is 4 bytes.

### A global ABI

The driver sets the ABI once, before doing anything else, and `abi()` returns it from anywhere. Nearly every function which touches a type would need it as an argument otherwise, including `size_of`.

The cost is that one run of asjcc can only compile for one target, and that a unit test can't change it part of the way through. Neither has been a problem. It would need to change if asjcc were ever used as a library by a program that compiles for several targets.

### Backends behind one method

The driver gets a `Box<dyn Code>` from a backend. `Code` is a trait with one method, `emit`, which writes the assembly. Each backend has its own MIR and nothing outside it can see which, so the two can be as different as their processors are.

## Shared structures

### Arenas

The AST, AIR and the operands of x86-64 MIR are arenas: a `Vec` of nodes which refer to each other by index. `AstId`, `AirId` and `OperandId` are only numbers.

This suits Rust well. A tree of boxes would need the borrow checker to agree each time a pass changes one node while looking at another. With an index, a pass can hold on to as many nodes as it likes, compare them cheaply, and replace one without rebuilding what points at it. The disadvantage is that nothing is freed until the whole arena is, so nodes which an optimisation made useless still take up memory, and that an index can outlive its meaning without the compiler noticing.

Information about only a few nodes goes in a separate map beside the arena. `AstArena` has one for the locations of statements, one for constants which overflowed, and one for scopes that a jump leaves, among others. That keeps the nodes small, and most of the time the map isn't looked at.

### Walking the AST

`src/walk.rs` has the trait `Pass`. A pass can do something on the way into a node, after its children, or both, and `walk` visits the children in between. A tuple of two passes is also a pass, so several can share one walk:

```rust
let mut passes = ((TypeAnnotator::default(), Analyser::default()), Folder);
passes.walk_roots(stage)
```

One on the left of a tuple sees each node before the one on its right. This keeps the passes as separate pieces of code without walking a large tree three times. It does mean that the order matters: the analyser can rely on types being there, but not on constants having been folded in anything it reaches on the way in.

### Positions in the source

Every position is an offset into the preprocessed text. The preprocessor can turn an offset back into a file, a line and a column, and nothing else has to know that macros or headers existed. A `SourceLoc` is two numbers wherever it's used.

Most nodes don't store a position. Statements and numbers do, and for anything else a token that's part of the node is used, such as the operator of an expression.

### Basic blocks

`src/flow.rs` splits code into basic blocks, and finds dominators, loops and what's live. It's only told whether each instruction is a label, a jump, a branch which might not be taken, or none of those. AIR and both kinds of MIR can be described that way, so the optimiser, the SSA builder and the register allocator all use the same code. `src/bitset.rs` has the sets it works with, which are plain arrays of 64-bit words.

### Long double

Rust has no type for a `long double`, and its format depends on the target. `src/long_double.rs` does the arithmetic with a sign, a 128-bit mantissa and an exponent, and rounds every result to the target's format. That's either the x87 format with 64 bits of precision or IEEE quad with 113.

Using the host's `long double` through C would be much less code. But it would give wrong constants when compiling for RISC-V on x86-64, and the answers would change with the machine asjcc runs on. The same code also rounds hexadecimal `float` and `double` constants, which Rust's standard library can't read.

## Preprocessing

The preprocessor takes a file and produces text, which the tokeniser then reads. That means everything is scanned twice. A design which passed tokens straight to the parser would avoid that. In return for the extra work, `-E` shows exactly what the next stage sees, the tokeniser can be tested and measured by itself, and every later stage has a single piece of text to point at.

Given this:

```c
#define SQUARE(x) ((x) * (x))
#define NAME(a, b) a ## b

int NAME(fo, o)(int n)
{
    return SQUARE(n + 1);
}
```

`asjcc -E` prints this:

```c
# 4 "pp.c"
int foo(int n)
{
    return ((n + 1) * (n + 1));
}
```

It's split up by job:

| File | |
| --- | --- |
| `source.rs` | loads files and joins continued lines |
| `scanner.rs` | splits text into tokens |
| `directives.rs` | does what each `#` line says |
| `macros.rs` | defines and expands macros |
| `include.rs` | finds headers, and does `#embed` |
| `condition.rs` | evaluates `#if` |
| `predefined.rs` | makes the predefined macros |
| `packing.rs` | follows `#pragma pack` |
| `output.rs` | writes the text |
| `report.rs` | prints errors and warnings with the original source |

### Loading files

`Sources` loads each file once, however often it's included. For each one it keeps the original bytes, and a copy in which lines ending with a backslash have been joined to the next. A list of where the joins were is enough to get from an offset in the copy to one in the original, using a binary search. The scanner never has to think about a backslash in the middle of a name, which would slow down every character for something that's rare outside macros.

Trigraphs are replaced at the same time, but not in C23, which doesn't have them. Hardly any files have a `??`, so those which do are loaded by a slower function.

A file doesn't have to be valid UTF-8. Bytes which aren't are replaced by 0x1A, and it's only an error if one of those ends up in a token that's output. So a comment can be in any encoding, which matters for old headers.

The text has a few NUL bytes added to the end. The scanner can then look a couple of characters ahead without checking whether it's at the end. Offsets are 32 bits, so a file has to be smaller than 4 GiB.

### Tokens

`scanner.rs` is a separate scanner from the one in `tokenising.rs`. C's preprocessing tokens really are different from its tokens: a preprocessing number is anything shaped like a number, including `0x1.p` and `1.2.3`, and a stray quote is allowed if it's skipped or never used. Sharing one scanner would fill it with special cases for both.

A token is a small `Copy` struct with a kind, a file, a range, and a few flags such as whether there was a space before it. Tokens can also be made by macros. When `##` or `#` makes some new text, the text is added to a scratch file and the token refers to that, so all tokens work the same way and copying one never allocates.

A name can be written with `\u` escapes. Macros are looked up by the plain name, and that's what is output too, so nothing after the preprocessor has to know about them. The token still has the original text, because `#` and comparing two definitions need it.

### Reading tokens

There are two stacks. One has the files which are open, with the current one on top. The other has layers of tokens which have to be read before going back to the file. `next_token` takes a token from the top layer, or from the file if there aren't any layers, and expands it if it's the name of a macro.

Expanding a macro means pushing its replacement as a new layer. The macro is disabled until that layer has been used up, which is how C stops `#define f f` from going on forever. A name found while its macro is disabled is marked and is never expanded again, even if it's later passed somewhere the macro is enabled. The standard asks for that.

An explicit stack was chosen over functions which call each other for two reasons. The arguments of a function-like macro can start in one layer and finish in another, or in the file itself, which follows naturally when they're all read by `next_token`. And a deep nest of macros can't overflow the real stack.

Arguments and `#if` lines are expanded in a layer whose end can't be read past. Without that, a function-like macro at the end of an argument would go looking for its `(` in whatever came after the argument.

### Macros

A definition is split into parts when it's defined: plain tokens, parameters, `#` parameters and `__VA_OPT__`, with a flag for each `##`. Mistakes such as a `##` at the start are found then, even if the macro is never used. Expanding is a loop over the parts. An argument is only fully expanded if some part needs it expanded, and only once, however often the parameter appears.

GNU's `, ##__VA_ARGS__` is supported, as nearly every logging macro written before C23 uses it. Leaving out the variadic argument altogether is only a warning.

Most of the predefined macros are ordinary text. `predefined.rs` puts together a file called `<built-in>` full of `#define` lines and reads it before anything else, and `-D` and `-U` are turned into another called `<command line>`. They need no code of their own, and an error in a `-D` option is reported like any other. The few which do need code, such as `__LINE__` and `__has_include`, are in `macros.rs`.

asjcc doesn't define `__GNUC__`, because headers would then use extensions that it doesn't have. It defines `__TINYC__` instead. glibc's headers remove every use of `__attribute__` for a compiler they don't recognise, which would silently drop `packed` and change the layout of structs, and TCC is one of the compilers they make an exception for. This is a trick, and depends on glibc carrying on with it. `__STRICT_ANSI__` is defined too, which keeps most of the headers to plain C.

`__REDIRECT` and the two like it are also defined, as TCC does. glibc uses them to declare a function which has another name in the library, such as `readdir` when `_FILE_OFFSET_BITS` is 64, and only defines them itself for gcc and Clang. Some of its headers can't be compiled without them.

### Includes

Headers are looked for next to the file which includes them (for `"..."`), then in the `-I` directories, then among asjcc's own headers, then in the system directories. asjcc's own are the ones a compiler has to supply, such as `stdarg.h` and `stddef.h`. They're in `include/` and are built into the executable, so asjcc is one file which can be put anywhere. The cost is that changing one means building the compiler again.

A file with an include guard is recognised as having one the first time it's read, provided that nothing is outside the `#ifndef` and `#endif`. Including it again does nothing if the guard is still defined, so the file isn't scanned again. `#pragma once` works by device and inode, so a link to the file counts as the same file.

A directory which is given twice is ignored the second time. `#include_next` carries on from the directory where the current file was found, and would find the same file again otherwise.

Files can include each other up to 200 deep. A header which includes itself is reported instead of using all of the memory.

### Conditions

`condition.rs` evaluates `#if` with 64-bit values that are signed or unsigned. Operands which don't matter, such as the right of `0 &&`, are still parsed but can't cause an error, so `#if 0 && 1 / 0` is fine. Numbers and characters are handed to the real tokeniser to avoid having two versions of the rules for them.

When a group is skipped, only its directives are looked at.

### Output

Tokens stay on the line they came from where that's possible. Up to eight blank lines are written as they are, and after that it's shorter to write a `# 123 "file.c"` marker. The markers are only for people and for other tools, as asjcc itself uses the source map.

Spaces need some care. A space is only added when the source had one, or when leaving it out would join two tokens into something else, for example a macro that becomes `-` straight after another `-`.

Most pragmas are ignored, as the standard allows. `#pragma pack` affects the layout of structs from there on, so `packing.rs` records the limit at each offset in the output, and the parser asks for it at the end of a struct. Keeping it beside the text saves the tokeniser and the parser from having to understand a pragma which could appear between any two tokens.

### Finding the way back

As it writes, the preprocessor records where each piece of output came from. An origin is a file and an offset, and a context, which is either the `#include` or the macro expansion that led there. Contexts are linked, so following them gives the whole chain. A run of text copied straight from a file needs only one entry, so the map is small for code without many macros.

`report.rs` looks up an offset, prints the line from the original file, and follows it with a note for each context:

```
e2.c:1:24: error: struct or union has no member named 'first'
 1 │  #define FIRST(p) ((p)->first)
   │                         ~~~~
e2.c:5:12: in the expansion of 'FIRST'
```

If the origin is in a macro from a system header, the place where the macro was used is shown instead, because the user can't do anything about the header. Warnings from system headers aren't shown at all.

## Tokenising

`src/tokenising.rs` turns preprocessed text into tokens. It's written by hand, and it's an iterator, so the parser pulls out tokens as it needs them and there's never a list of them all.

A token has a tag and a location, which is a start and an end in the text. It doesn't have its own text. Anything which needs the name of an identifier slices the source, so making a token never allocates.

Constants have their value in the tag, with two exceptions. A `long double` would make every token bigger, and a string would have to be allocated. The tokeniser checks these and works out where they end, and the parser reads their values later.

### Speed

There's a benchmark for the tokeniser, and the README has some numbers from it. Three things make most of the difference:

- The text has four bytes of padding after it, so the tokeniser can always read a few bytes ahead. That allows unchecked indexing in the inner loops. Anything which changes how the text is loaded has to keep the padding, because reading past the end without it is undefined behaviour.
- Identifiers are the most common token. Before looking one up in the table of keywords, its first letter is checked to see whether any keyword starts with it.
- Integers with few enough digits that they can't overflow, such as 19 in decimal, are read without checking for it. Longer ones, hexadecimal floating point and escapes are handled by separate functions marked as cold, to keep the common path small.

With the `simd` feature, whitespace, comments and identifiers are scanned a vector at a time: 16 bytes for whitespace and identifiers, which are short, and 64 for comments. It uses `portable_simd`, so it needs nightly Rust and is off by default. Both versions have to give the same tokens, which is why `scripts/test.sh` runs the tests with and without it.

The unsafe code and the second version of three loops are the price for this. The tokeniser is a very small part of the time spent [compiling a whole program](#how-it-compares), so if any of this ever gets in the way of a change, the plain version is fast enough.

### What it knows about C

Lines starting with `#` are skipped in the same way as comments. By this point the only ones left are line markers and `#pragma pack`, and the preprocessor already knows about both.

The type of an integer constant is the first in C's list which it fits in. A decimal constant without a `u` is never given an unsigned type unless nothing else can hold it, and then there's a warning. Hexadecimal and octal ones can be unsigned.

`bool`, `true` and `false` are only keywords in C23. The capability builtins are only recognised on targets with capabilities, and are ordinary identifiers anywhere else.

Typedef names come out as identifiers. Telling them apart needs scopes, which only the parser has.

A mistake such as a string without an end stops compilation. There's no good place to carry on from, since everything after it would be read inside out.

## Parsing

The parser in `src/parsing.rs` is recursive descent, with precedence climbing for binary operators. It looks at up to two tokens beyond the one it last took, which covers nearly everything in C.

A generated parser would need its grammar bent to fit C's declarations, and usually gives poor messages. By hand, each function follows the shape of one rule, and it can look at the symbol table whenever it needs to. It's the largest file in the compiler. It also uses the real stack for nesting, and so do the passes over the AST. A program with 100,000 brackets inside each other overflows it, and asjcc crashes instead of reporting an error.

It produces an AST and a symbol table. Each node has a kind, a scope, its qualifiers, and a type which is left undefined until [type checking](#type-checking-and-analysis).

### Why it isn't only parsing

C can't be parsed without knowing what has been declared. `a * b;` declares `b` if `a` is a typedef, and multiplies if it isn't. So symbols are declared as they're parsed, and the parser looks names up to decide what it's looking at.

Some constants are needed early too. The size of an array, the value of an enumerator, the width of a bit-field and a `_Static_assert` can all have an expression in them, and that can have `sizeof` in it, which needs types. `eval_while_parsing` in `src/expr.rs` runs the type checker and the folder on just that expression. Afterwards the types are removed from the nodes again, since things declared later in the file could change them.

The alternative would be to check types while parsing, all the time, as many C compilers do. That does everything in one go, but the two are then hard to separate, and every rule has to work with only part of the file seen. Here only constant expressions are checked twice, and they're short.

For the same reason a struct's layout is worked out at its closing brace. Once the file has been parsed, all of the structs are marked as incomplete again, and the type checker completes them as it reaches each definition. That's how it notices one being used before it was defined.

`_Generic` is also resolved here. Only the chosen expression goes in the tree, so nothing later has to know that it exists.

### Declarators

C's declarators are inside out. In `int (*f)(void)`, the `*` applies to a function type which hasn't been seen yet when the parser gets to it.

When there's a parenthesis, the parser saves its state and skips to the matching one. It parses what follows, which gives the type that the inside applies to. Then it goes back, parses the inside with that type, and jumps to the end. It means reading some tokens twice, but the types get built in the right order the first time. The other usual method is to build a chain with a hole in it and fill the hole in later, which needs types that can be changed after they've been made.

Only the parser's position is saved and restored. Nodes and symbols made in between aren't removed, so anything speculative has to avoid declaring things.

The length of an array needs this too. It's evaluated to see whether it's constant, which changes the expression if it isn't, so then it's parsed again.

### Rewriting

A few things are replaced by something simpler as they're parsed: `p->x` becomes `(*p).x`, `offsetof` becomes the address of a member in a struct at address zero, and strings next to each other are joined. Each of these saves the later stages from handling another kind of node.

The tree otherwise stays close to the source. In particular a `for` loop isn't turned into a `while`, because `continue` and the debug information need to know the difference.

### Symbols

`SymTab` in `src/symtab.rs` has an arena of symbols and a tree of scopes. Every declaration gets a symbol, including repeated ones for the same name. `entries` groups those with linkage by name, so all of the declarations of a function can be compared later.

A local variable is given a unique name by adding the number of its scope, so `i` might become `i.4`. The stages after this only see the unique names and have no idea that scopes exist. A dot can't be in a C identifier, so these never clash with anything. Names are strings all the way to the assembly, which takes more memory and time than numbering them would, but makes every dump readable.

An `__asm__("name")` after a declarator says what the assembler and linker should call something. `SymTab` keeps those apart from the names of symbols, so that declarations are still matched up by the name in the source. Only `assembly_name` gives the other one, and everything from AIR onwards uses it.

Struct, union and enum tags have their own namespace, as do labels, which belong to a function.

### Initialisers

An initialiser for an array or a struct becomes a `CompoundInitialiser`: a list of values with the index of the element that each is for, sorted by index. Anything not in the list is zero. Designators, missing inner braces and later values replacing earlier ones are all dealt with here, so the rest of the compiler never sees them. Because it's sparse, `int a[1000000] = { [999999] = 1 };` has one entry.

The values which were replaced are kept in a separate list. They're never used, but they still have to be checked, as `static int a[] = { f(), [0] = 2 };` isn't valid. An expression for a whole struct can also be replaced in part, as in `{ .t = x, .t.l = 41 }`. The other members of `t` then come from `x` and not from zero, so `Rest` says which it is. GCC makes them zero, but the answer to defect report 413 says that they should be kept.

Missing braces are the awkward part. In `struct outer x = { a, 1 }`, `a` might be a whole struct for the first member, or the first scalar inside it. The type of the expression decides, so it's parsed and type checked to find out, and then the parser goes back.

### Attributes

`aligned`, `noinline` and `packed` are supported. Most of the others only affect warnings or optimisation, so they're ignored. There's a list of those which would change what the program does, such as `section`, `cleanup` and `vector_size`, and using one is an error. Ignoring them would mean compiling a different program from the one that was written.

A typedef can ask for a struct to be aligned more than it would be. That only applies to the name being declared, and isn't a different type, so the alignment is kept in the `Type` which the name stands for and comparing types ignores it. A function and its caller can use different names, so what decides where an argument goes is `own_alignment_of`, which leaves it out, as it does in gcc and clang.

### Statements in expressions

`({ int x = f(); x * 2; })` is an extension which glibc uses for macros such as `CPU_SET`. It becomes a `StatementExpr`, which has a list of statements like a block does. If the last one is an expression, `value_of_body` finds it, and that gives the value. The statements share the function's scopes and labels, so `break`, `goto` and `return` can leave one. Jumping into one is an error, as the rest of the expression wouldn't have been worked out.

There's a warning for these, other than after `__extension__` or when they're from a system header. glibc does put `__extension__` before them, but removes it for compilers that it doesn't know.

### C23

`-std=c23` turns on the parts of C23 that asjcc has. Without it, new syntax such as an empty initialiser or a parameter without a name is reported as needing `-std=c23`, and parsing carries on as though it had been given. That's more use than a syntax error. The new keywords can't be dealt with like this, since a C17 program can use `bool` as a name of its own.

### Carrying on after an error

The parser continues after an error, so several can be reported at once. `src/parsing/recovery.rs` decides where to start again, usually after the next semicolon or closing brace at the same depth of brackets. Mistakes inside the brackets of an `if` or a `for` only skip to the closing one, so the body is still parsed.

What matters most is not reporting errors that only exist because of an earlier one:

- An undeclared name is only reported once in each function.
- A name whose own declaration was broken is known about, so using it isn't reported at every use.
- A function defined inside another is likely to mean that a `}` is missing. It's reported once, and then parsed as though it was outside.

This is tuned to say too little. It can miss a second mistake close to the first, which will be found the next time.

If there were any errors, compilation ends after parsing. Checking the types of a tree with pieces missing would mostly find problems that aren't there.

## Types

`TypeRef` in `src/types.rs` is an `Rc<Type>`. A type has a kind, a size, an alignment, some flags for signedness and qualifiers, and for a derived type, the type it's made from. Types are compared by their contents, so `int *` can be made in two places and still be one type. They're never changed once they've been made.

Some choices which aren't obvious:

- Qualifiers on an array are kept on its elements, which is what C says they apply to.
- Two structs are the same type only if they're the same definition. `Struct` holds a shared `StructType`, and two are equal if they're the same object in memory. The layout is filled in when the definition is complete, and everything that refers to the struct sees it. This is the one part of a type that does change, and it's what lets a struct have a pointer to itself.
- An enum is the same as its integer type. The enum it came from is kept, but only so a debugger can be told about it. C says that they're compatible, so there's little to gain from keeping them apart. If a value doesn't fit in an `int`, the enum and all of its enumerators have the smallest type that holds every value, which is what C23 says. C17 doesn't allow it, so there's a warning, but system headers such as `<sys/epoll.h>` rely on it.
- `long` and `long long` are different types, although they're the same size on every target, because C says so and `_Generic` can tell.
- `_Atomic` is kept with the qualifiers, and is dropped along with them when a value is read. Unlike the others it makes a different type, so `_Atomic int *` can't be converted to `int *`, and it can need more alignment.

### Struct layout

Positions inside a struct are counted in bits, using 128-bit numbers so that a struct which is too large is noticed rather than wrapping around. A bit-field's position is a number of bits from the start of the struct, and ordinary members are a special case which starts on a whole byte.

C leaves nearly everything about bit-fields to the implementation, so the rules are gcc's, including how `packed` and `#pragma pack` change them. Following another compiler exactly is necessary here. Programs share structs with libraries which were compiled by it.

### Variable-length arrays

The type of a variable-length array has the AST node of the expression for its length, instead of a number. Two of them with different expressions are different types, so there's a cast between pointers to them, but they're compatible.

`size_of` can't be used for one, so `sizeof` is left without a value if `has_variable_size` is true, and is worked out by the program. Any code which asks for a size has to consider this, which is the main cost of supporting them.

### Complex types

The base type of a complex type is that of its parts. `is_scalar_type` is false for one, because the rest of the compiler has to treat it as two values, even though C calls it a scalar.

## Type checking and analysis

Three passes run over the AST once it's been parsed, in one walk. The type annotator works on the way in, asking for the types of children when it needs them. The analyser checks everything else. The folder works on the way out, when the children have already been folded. After the walk, `verify_decls` compares declarations and `check_jumps` looks at jumps.

Unlike the parser, these stop at the first error. An expression with the wrong type has no sensible type to carry on with, and a made-up one tends to cause more errors. An error type which is compatible with everything would allow for more of them, but every check would have to know about it.

### The type annotator

This gives every expression a type and checks that operands make sense. Where C converts something implicitly, it adds a cast to the tree. An array or a function used as a value gets an `AddrOf`. After this pass no conversion is hidden, and generating code for an addition only has to deal with two operands of the same type.

It also changes the shape of the tree in small ways to leave fewer cases for later. An integer plus a pointer is swapped so that the pointer is on the left, for instance.

If only one operand of an operator is complex, the other is converted to the type of its parts and stays real. Giving it an imaginary part of zero would be simpler, but multiplying that by an infinity gives a NaN.

The functions in `<stdatomic.h>` are builtins, which are checked here too. They work on objects of any type, which an ordinary function can't be declared to do.

### Comparing declarations

The declarations of each function and variable with linkage are compared at the end, by `verify_decls`. It can't be done as they're reached because a later declaration can complete the type of an earlier one, as with `extern int a[];` and `int a[10];`. If several are wrong, the first one in the file is reported.

### The analyser

`src/semantics.rs` checks what's left: names that don't exist, assigning to something that isn't an lvalue, a `break` outside a loop, a `goto` without a label, two cases with the same value, a static initialiser that isn't constant, an `inline` function that uses something `static` when another file has to define it too.

### Jumps and variable-length arrays

`src/semantics/jumps.rs` only does anything if a file has variable-length arrays. A jump can leave the scope of one but not enter it, whether it's a `goto` or a `switch`.

It keeps a list of the arrays in scope, and saves a copy of it at each label and each `goto`. A jump is allowed if the label's list is the start of the list at the `goto`. Whatever is left over has gone out of scope, and is recorded against the jump, so that the generator knows where the stack has to go back to.

## Constant evaluation

`src/expr.rs` evaluates constant expressions. This always runs, whatever the optimisation options, because C requires it for case labels and static initialisers.

### What counts as constant

An array length, enumerator, bit-field width or `case` has to be an integer constant expression, which C defines more narrowly than something with a constant value. `(int)(1.0 + 1)` isn't one, and nor is the way `offsetof` used to be written, with a null pointer. Other compilers accept these and programs rely on it, so there's only a warning. This has to be decided before folding, after which they all look the same.

Inside a function, an array with such a length is a variable-length one, whose type is compatible with an array of any other length. One of those can't have an initialiser, so if this has one its length is fixed instead, with the same warning.

### Addresses

An address can be constant as well. `&array[3].x` isn't a number until the program is linked, but it's a known distance from `array`. `const_address` finds the symbol and the offset, and those end up in the data section for the linker to fill in. The address of a thread-local variable isn't constant, since each thread has a different one.

### Overflow warnings

There's a warning if the value of a constant doesn't fit in its type. That can't be given straight away, because the overflow might be in a part that's never evaluated, such as the right of `0 &&`. So each one is recorded against its node, moves up to the parent when that is folded, and is dropped if the parent doesn't use it. Whatever is left at the end is a warning.

### Floating point

A `float` is evaluated as a `double` and then rounded. For a single addition, subtraction, multiplication or division that always gives the same answer as working in `float`, because a `double` has more than twice as many bits. asjcc assumes the usual rounding mode, so a program which changes that can get different results from a constant expression and from the same thing at run time.

`src/expr/complex.rs` is for complex constants. It has to give the same results for infinities and NaNs as the functions from libgcc would. The last bit of a division can be different.

### Two folders

There's a second folder in the optimiser. That one works on AIR, and catches constants which only show up once variables have been looked through. Both use `BinaryOp::fold_int`, `fold_fp` and `is_true`, so they can't disagree about arithmetic.

Having only the second isn't possible, since array lengths are needed while parsing. Having only the first would miss most of what an optimiser can find.

## AIR

AIR is asjcc's intermediate representation. It's three-address code: a function is a flat list of instructions, each of which does one thing to a couple of operands and puts the result somewhere. There are no expressions within expressions, and all control flow is labels and jumps. The definitions are in `src/air.rs`.

The [example from the overview](#following-a-function-through) becomes something like this once it's in SSA form. This is a tidied up version with shorter names, as what `--codegen` prints is the Rust structures and goes on for pages.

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

### Instructions

`Op` has the instructions, which fall into these groups:

| Group | Instructions |
| --- | --- |
| Arithmetic | `Unary`, `Binary`, `AddPtr`, `Select` |
| Moving values | `Copy`, `CopyToOffset`, `CopyFromOffset` |
| Memory | `GetAddr`, `Load`, `Store` |
| Control flow | `Jump`, `JumpIf`, `Switch`, `Return`, `Phi` |
| Calls | `Call`, `VaStart`, `VaArg` |
| Threads | `AtomicLoad`, `AtomicStore`, `AtomicUpdate`, `CompareExchange`, `Fence` |
| Special to some programs or targets | `GetStack`, `SetStack`, `Capability` |

`sources()`, `target()`, `operands()` and `jump_labels()` list an instruction's operands whatever it is, and most passes use them instead of matching on every kind. An instruction has at most one target. That's why there's no instruction for a division which gives both the quotient and the remainder.

`Phi` only exists between building SSA form and handing over to a backend. The atomic instructions load, store or change something in one step, as far as other threads can tell, and `Fence` only keeps memory in order. The optimiser treats them all like calls, since another thread can have written to anything by the end of one.

Some of the choices are about what the backends need:

- `AddPtr` is a pointer, an index and a scale. It could be a multiplication and an addition, but then each backend would have to recognise them again to use an addressing mode, and on CHERI a pointer can't be added to like an integer.
- `CopyToOffset` and `CopyFromOffset` use part of a named variable. Taking its address and loading through that would work too, but would make every struct look as though its address had escaped.
- `Select` compares two operands and gives one of two values. The comparison is part of it, so nothing can come between them and change the processor's flags. Only the [optimiser](#conditional-moves) makes these, and only for targets with an instruction to do it.
- `Switch` stays as one instruction, since the best way to do one depends on the target.
- A comparison is an ordinary `Binary` that gives 0 or 1, and `JumpIf` tests a value. The two are joined up again in the backend. Combining them in AIR would save that, but there would be two kinds of comparison for every pass to deal with.

### Operands

Operands are constants, variables, temporaries or symbols, and are nodes in the arena like instructions are. Each has a C type. Names that the compiler made up start with a dot: `.tmp.3` for a temporary, `.LS0` for a string.

A variable is identified by its name, and anything which works on a function starts by giving each name a number (`Vars` in `optimise.rs`).

### Using C's types

AIR has no types of its own. Its values have the same `TypeRef` as the AST, including qualifiers, and that has mixed results. There's nothing to convert, `volatile` is there for the optimiser to see, and the backends can classify a struct for a call by looking at its members. But an `int` and an `unsigned int` with the same bits are different, and `is_interchangeable` has to say when one can stand in for the other. A smaller set of types, such as "32 bits" and "64 bits", would suit the optimiser better and make AIR independent of C.

### Undefined behaviour

Little is assumed from the rules about undefined behaviour. Stepped addresses rely on signed integers not overflowing. Nothing assumes that a pointer isn't null because it was used, or that a loop ends, or that pointers of different types can't be equal. Those assumptions let other compilers go further, at the cost of surprising people whose programs break the rules.

## Generating AIR

`AirGenerator` in `src/air/generate.rs` walks the AST and emits instructions into a flat list. It aims to be straightforward and leaves nearly all improvement to later passes. What it does take care of are things which would be hard to recover afterwards.

### Places

Evaluating an expression gives a `Place`, which isn't always a value. It can be a variable, part of a variable, or what a pointer points at, and it can be only some of the bits. `convert` turns a place into a value by loading it, and `store_to` writes to one.

Assignment, `&` and compound assignment all need the place, and working it out only once is what stops `*p++ += 1` from incrementing twice. Taking the address of what a pointer points at gives back the pointer, so `&*p` doesn't load anything, as C requires.

An access to something `volatile` happens exactly as often as it was written, even if the value isn't used. The other stages leave these alone too.

### Conditions

`if (a && !b)` compiles straight to jumps. `jump_if` takes the condition, when to jump, and where to, and calls itself for `&&`, `||` and `!`. The obvious way would be to work out a 0 or 1 for each part and test it, which the optimiser could mostly undo later, but doing it well here is only a few lines and helps code that isn't optimised.

### Conversions

Everything a target might not be able to do is written out here, in terms of simpler instructions:

- Neither target has a conversion between floating point and integers smaller than an `int`, so those go through an `int`.
- x86-64 only converts signed integers to and from floating point. A large `unsigned long` is halved, converted and doubled. The lowest bit is kept when halving, or the result could be rounded the wrong way. Going the other way, 2^63 is taken off a value which is too large for a signed integer, and added back afterwards.

RISC-V does have unsigned conversions, and gets the slower code anyway. That's a small loss for not needing the choice to be made in each backend.

### Bit-fields

A bit-field is loaded with the smallest aligned access which covers it, and shifted into place. A store only writes the bytes which the field is in, so it can't disturb a neighbouring member that another thread is using. C11 requires that, and a compiler which reads and writes the whole unit, as older ones did, breaks it.

A packed bit-field can cross more boundaries than one load can cover, or be at the very end of a struct. Those are put together from pieces, as reading any further could go past the end.

### Initialisers

An initialiser for an array or a struct sets each value in turn, and zeroes the rest. If every member was given a value the padding is left alone.

### Atomic objects

`src/air/generate/atomics.rs` is for `_Atomic` objects, and for functions such as `__atomic_add_fetch` which use ordinary ones. Adding to an integer is one instruction. Anything else that changes an object is a loop, which works out the new value and stores it if the object still has the old one. A `float` or a small struct is used as an integer of the same size. Objects which are too large for the processor are left to functions from libatomic, and the program has to be linked with that, as it does with gcc.

Only `AtomicLoad` and `AtomicStore` have a memory order. Anything that changes an object always has the strictest order. The difference is small on x86-64, where the instructions are the same, and it can be noticeable on RISC-V. If the order given to one of the functions isn't constant, it's taken to be the strictest.

### Variable-length arrays

These are in `src/air/generate/variable_arrays.rs`. When the program reaches a type with one in it, the length is stored in a variable of its own, so changing `n` after `int a[n]` doesn't change `sizeof a`. A typedef stores it where it's declared, and not where it's used.

The array itself is a pointer to space on the stack, which is made by moving the end of the stack with `GetStack` and `SetStack`. Leaving the array's scope sets it back to the old value, which is kept in another variable. That includes a `goto`, `break` or `continue`, and without it a loop would use more of the stack each time.

Nothing checks whether there's enough stack for the array, which is the same as in other compilers.

`__builtin_alloca` makes space in the same way (`stack_space`), but nothing sets the stack back until the function returns, or until the program leaves the scope of a variable-length array which was declared before it.

### Complex numbers

`src/air/generate/complex.rs` splits operations on complex numbers into ones on their parts, so nothing after this has to know how to do them. A complex value is kept in memory, like a struct, unless the optimiser [splits it](#splitting-structs). The parts of one which has just been worked out are remembered, which saves loading them again.

Multiplying only calls a function from libgcc if both parts come out as NaNs, which could be because of an infinity. Division always calls one, as doing it without overflowing on the way takes a lot of code.

### Functions

Each `return` is an instruction, and another is added to the end of every function. It returns zero if the function returns a scalar. `main` needs that, and in any other function using the result would be undefined anyway.

In an old-style definition without a prototype, the caller only knew to pass promoted types, so a `float` parameter arrives as a `double` and is converted at the start of the function.

An `inline` function without `extern` in one file has to be defined in another, so it isn't generated unless inlining is on, and then only to be copied from.

Data comes after the code: static variables, compound literals and strings. Strings with the same contents share one copy.

## Control flow and SSA form

`src/air/ssa.rs` puts a function into static single assignment form, where every value is set in exactly one place. A variable that's assigned three times becomes three values, `x#1` to `x#3`, and where control flow joins, a phi picks between them.

It's always built, even without any optimisation, because it helps the register allocator as well. A variable that's used for two unrelated things becomes two values, and they can go in different registers. It also means that there's one route through the compiler to test. The cost is that taking the phis out again is needed even when nothing used them.

### Which variables are split

Not every variable can be split. One that has its address taken could be changed through a pointer, so it stays in memory and is read and written like before. So do statics, anything too large for a register, and with `-g`, every named variable, since a debugger needs to find them.

This divides variables into two kinds, and most of the optimiser has to think about both. A value never changes, so anything known about it is true wherever it can be used. A variable in memory can change at any store or call.

A struct is in memory too. The optimiser can [split a small one](#splitting-structs) into variables for each of its members, which are then treated like any others.

Variables which are only set once, and are certain to be set before they're used, already satisfy the rules and keep their names. Most temporaries are like this.

### Building it

The method is the usual one:

1. Split the function into blocks, and find the block which immediately dominates each. This iterates until nothing changes, which is simpler than the algorithm by Lengauer and Tarjan and is quick for functions of a normal size.
2. Put phis on the dominance frontiers of each assignment, leaving out variables which aren't live there. Without that check there would be many phis whose result is never used, and each could keep a value in a register for no reason.
3. Walk over the dominator tree and rename each use to the latest value.

The walk uses its own stack, so a function with a huge number of blocks can't overflow the real one.

`ssa::is_valid` checks the rules, and runs in debug builds after optimising. A pass which breaks them usually fails there, rather than producing a program that goes wrong much later.

### Blocks are temporary

The body of a function is always a flat list. Blocks are ranges of it, which each pass finds again when it needs them. That's repeated work, but there's no graph to keep up to date, and a pass that replaces one instruction with another doesn't need to know about blocks at all.

Passes which move code between blocks use `BlockEditor` in `src/air/cfg.rs`. It keeps the contents of each block in a list of its own, can add a label to one or put a new block between two, and joins them together at the end.

### Loops

`find_loops` in `src/flow.rs` finds natural loops: a block that dominates one which jumps back to it, and everything between them. It gives the first block, the block before it if there's only one, the blocks which jump back, and which blocks are run every time round.

C can have loops with more than one way in, using `goto` or a `switch`. Those aren't found, so nothing is optimised in them. Known branches needs to be sure that there aren't any, and uses `find_all_loops`, which gives nothing if there are.

## Optimisation

The optimiser works on AIR in SSA form and leaves it in SSA form. It's off by default.

### Order

[Inlining](#inlining) and then [rotating loops](#rotating-loops) are done once, before SSA form is built. The rest are done afterwards. `optimise_function` in `src/air/optimise.rs` runs them in this order until none of them change anything:

1. [constant folding](#constant-folding) (`--fold-constants`)
2. [simpler arithmetic](#simpler-arithmetic) (`--simplify-arithmetic`)
3. [small copies](#small-copies) (`--expand-copies`)
4. [unreachable code](#unreachable-code) (`--eliminate-unreachable-code`)
5. [splitting structs](#splitting-structs) (`--split-structs`)
6. [common subexpressions](#common-subexpressions) (`--eliminate-common-subexpressions`)
7. [copy propagation](#copy-propagation) (`--propagate-copies`)
8. [known branches](#known-branches) (`--follow-known-branches`)
9. [loop invariants](#loop-invariants) (`--move-loop-invariants`)
10. [running totals](#running-totals) (`--keep-running-totals`)
11. [dead stores](#dead-stores) (`--eliminate-dead-stores`)

When there's nothing left for those to do, [addresses are stepped](#stepped-addresses) (`--step-addresses`), and if that changes anything they all go again. Last of all, [range checks are combined](#range-checks) (`--combine-range-checks`), and short branches become [conditional moves](#conditional-moves) (`--use-conditional-moves`). Once the phis have been taken out, [tail calls](#tail-calls) are found (`--use-tail-calls`) and the blocks are [put in order](#ordering-blocks) (`--reorder-blocks`). The x86-64 backend also has [shorter instructions](#shorter-instructions) (`--shorten-instructions`).

They feed each other. Copy propagation puts a constant into a comparison, folding decides a jump with it, the code that can't be reached goes away, and then the stores it was reading are dead.

Going round until nothing changes means that the order hardly affects the result, only how many rounds it takes. It also means that the last round always does nothing. Larger compilers run a fixed list of passes, some of them several times, which is faster and harder to get right. Each pass here has to be sure to stop: two which undid each other's work would go on forever.

After the fourth step there's a check on which variables still have their address taken. If the last use of `&x` has gone, `x` no longer has to be in memory, so SSA form is built again and `x` is split into values like any other variable.

### What it doesn't know

The optimiser looks at one function at a time, and has a simple idea of memory. A call or a store through a pointer could change any variable whose address has been taken. [Running totals](#running-totals) is the only pass which works out whether two addresses could overlap. The rest of the passes treat memory as one thing which either has or hasn't changed.

Better knowledge of what pointers point at would help several passes at once.

### Choosing what to include

SQLite has been the main way of measuring, as it's a large program with many kinds of code. An optimisation is also kept if it clearly helps some other kind of program, even if SQLite doesn't get any faster. Loops over arrays are the main example: SQLite has few of them, and other programs do little else.

### Maths functions

`src/air/optimise/maths.rs` uses an instruction in place of calls to `fabs`, `sqrt` and the versions of them for `float`. It goes before inlining, since a function which only has an instruction in it is more likely to be short enough. If the program defines a function with one of those names, or declares it with other types, the call is left alone. Those for `long double` are still calls.

Giving `sqrt` a number below zero sets `errno`, other than on FreeBSD. The instruction doesn't, so it's only used if the number is at least zero, and the function is called if not. The call is hardly ever made, but it still means that values which are needed afterwards can't be in the registers that a call could change. gcc does the same without `-fno-math-errno`.

### Inlining

`src/air/optimise/inline.rs` (`--inline-functions`) puts a copy of a function where it's called. The copy has variables and labels of its own. The arguments are copied to its parameters, and each `return` becomes a copy to the result and a jump to the end. As SSA form hasn't been built yet, it doesn't matter that these can be set more than once, and there are no phis to look after. The later passes remove the copies.

Functions are done after those they call, so a short function which only calls other short functions ends up as one piece of code. If several call each other, one of them is done first and the calls to it are left alone.

The limits are at the top of the file:

| Function | Most instructions |
| --- | --- |
| any | 8 |
| any, with `--inline-longer-functions` | 16 |
| declared `inline` | 60 |
| called in a loop, with `--inline-longer-functions` | 60 |
| `static` and only used once | 200 |

A call in a loop is likely to be run more often than others, and it's where the passes for loops can do the most with what's inlined. The last limit is higher because the original isn't needed any more. The sizes are from before anything is optimised, so copies and jumps aren't counted, and a call counts one more for each argument. Counting after optimising would be more accurate, but the passes would then have to be run on each function before inlining as well as after.

The limits come from measuring SQLite. Allowing 60 in loops made it 5% to 9% faster and 15% larger than the limit of 8 did, and compiling it takes 30% to 40% longer. The time grows faster than the size, probably because some passes take longer for each instruction in a larger function. Around half of that speed can be had for 1% more code with a limit of 16, which adds less than 10% to the time, so this is the limit to lower if either matters more.

The limit of 16 for other calls is mostly for programs such as Redis, which spends a lot of its time in short functions which only just miss the limit of 8. It made `LRANGE` 11% faster and `ZRANGE` 16%. SQLite is 2.5% faster and 5% larger, and takes 10% longer to compile. The gains for Redis were about the same with `-O1`, but SQLite was 7% larger for only 1.4% more speed, so that's left at 8.

Code which grows this much is why longer functions have an option of their own, which `-O2` turns on and `-O1` doesn't.

The same option is for recursion. A function which calls itself has those calls replaced with copies of how it was to begin with, up to twice, so that one call does the work of several. It stops before the function gets larger than 100 instructions. Working out Fibonacci numbers this way takes two thirds of the time. A function with variables in memory is left alone, as every copy would need its own, and deep recursion could run out of stack sooner.

These aren't inlined, whatever their size:

- functions declared `noinline`
- functions which call themselves, other than in themselves
- those which use `va_start`, or have a variable-length array, as both depend on the function having a stack frame of its own
- those with more than 128 bytes of large variables, which would be on the caller's stack for as long as the caller runs
- calls with arguments which don't match the function, which is possible without a prototype

Calls through a pointer are never inlined, even if the pointer turns out to be constant, because that's only found out later.

At the end, `src/air/optimise/unused.rs` removes any `static` functions and data which nothing refers to. It starts from what other files can see and follows the names from there, so two unused functions which call each other both go.

Inlining is worth more for what it lets the other passes do than for the call it saves. Given `int both(int a, int b) { return a && b; }`, the test in `if (both(a, b))` becomes two jumps, with no sign of the function or of its 0 and 1.

### Rotating loops

A `while` or `for` loop is written with its test at the start, so each round has a jump out if it's over and another back to the start. `src/air/optimise/rotate.rs` (`--rotate-loops`) copies the test to the end, where one jump does both. The test at the start stays, but is only used once, and often goes away because the first answer is already known.

With this and the other optimisations, the loop from the example loses its second jump:

```asm
.L4:
	movslq  %ecx, %rdx
	movl    0(%rdi, %rdx, 4), %edx
	addl    %edx, %eax
	addl    $1, %ecx
	cmpl    %esi, %ecx
	jl      .L4
```

It matters to the other passes too. Whatever is in the loop is now only reached if it's going to be run at least once, so more can be moved out of it safely.

It's done before SSA form is built, because an instruction can be copied then without any other changes. Afterwards, each value set by the test would have two places which set it, and would need new phis. A test of more than 12 instructions stays where it is, and so does one which isn't the only way into the loop.

### Constant folding

An instruction with constant operands becomes a copy of the result. Jumps and switches on a constant become plain jumps, or go away.

Some things are left alone even though the operands are known. Dividing by zero is undefined, but the program might never get there, so it's not for the compiler to complain about or to pick an answer for. Converting a `double` which is out of range to an integer is the same.

`strlen` of a string literal is a constant too, unless the program has its own `strlen`. That's in `string_lengths.rs`, as it has to find which literal the pointer is to.

When a jump goes away, the block it went to loses a predecessor, and its phis have to lose the matching source.

### Simpler arithmetic

This is for an operation where only one side is constant. Dividing is the slowest thing which an ordinary instruction does, so dividing by a power of two becomes a shift, and a remainder becomes a mask. Multiplying by a power of two becomes a shift too. Adding zero or dividing by one does nothing, which is more common than it sounds: subtracting two `char` pointers divides by the size of a `char`.

Division of a negative number rounds towards zero, but a shift rounds down. So for a signed type, one less than the divisor is added first if the number is negative. `x / 8` becomes:

```asm
	movl    %edi, %eax
	sarl    $31, %eax
	andl    $7, %eax
	addl    %eax, %edi
	sarl    $3, %edi
```

That's five instructions, and still much quicker than dividing.

A constant on the left of something like `2 + x` is moved to the right, so that the passes and backends only have one case to look for.

Two operations which undo each other, such as `~~x`, become a copy. `!!x` is the same as `x != 0`, and `!(x < y)` is the same as `x >= y`, so each only takes one comparison. For floating point that's only done with `==` and `!=`, since `x < y` and `x >= y` are both false if either is a NaN.

The constant in an index such as `a[i - 1]` is added after the rest, as if it were `(a + i) - 1`. An instruction which uses the address can do that by itself, and `a[i]` and `a[i + 1]` then have a part which is the same and only has to be worked out once. There are limits:

- An `unsigned int` could wrap round, and then `i + 1` as an index isn't the same as adding 1 afterwards. An `int` can't, and a 64-bit index wraps in the same way as the address.
- If the sum is used for anything else it has to be worked out anyway, so `a[++i]` stays as it is.
- The constant is at most 2047 bytes. The address without it could be outside the array, and on CHERI it can't be far outside.

Floating point is otherwise left alone. `x + 0.0` isn't always `x`, since it turns negative zero into zero.

Dividing by any other positive constant becomes a multiplication by its reciprocal, scaled up by a power of two, and then a shift down. The multiplier is rounded up, and has enough bits that the error never reaches the result. A remainder takes away the quotient times the divisor from the original number. This is in `simpler_arithmetic/division.rs`, and follows the method published by Granlund and Montgomery:

- A 32 bit number is extended, since the product fits in 64 bits.
- For 64 bits only the upper half of the product is needed, which is what `MultiplyHigh` gives. The optimiser is the only thing that makes one.
- Some unsigned divisors, such as 7, need a multiplier with one more bit than there's room for. With 32 bits a wider multiplier is used instead, and with 64 the missing part is added on afterwards.

So `x / 7` for an `int` is a multiplication, a shift, and one more shift and a subtraction to correct negative numbers:

```asm
	movslq  %edi, %rax
	movl    $-1840700269, %r11d
	imulq   %r11, %rax
	sarq    $34, %rax
	sarl    $31, %edi
	subl    %edi, %eax
```

Dividing by zero, by a negative number, or by more than half of the largest unsigned number is left alone.

### Small copies

`memcpy(&x, p, 8)` is the usual way to read a number which might not be aligned. A call takes far longer than the load which it's for, and loses whatever is in the registers which a call can change. So `src/air/optimise/block_copies.rs` replaces `memcpy`, `memmove` and `memset` with loads and stores, if the size is constant and takes at most four of each. `memmove` does all of its loads first, as the two places could overlap. The value given to `memset` has to be constant too.

This is only for x86-64, which doesn't mind if an address isn't aligned. On RISC-V that might not work, and nothing in the AIR says how well a pointer is aligned. With capabilities, a copy of a pointer also has to be made with a capability load, or it can't be used.

### Unreachable code

This removes blocks that nothing leads to, jumps to the instruction straight after, and labels nothing jumps to. A jump can't always be removed just because it does nothing: if it goes past an empty block to one with a phi, going through that block would change what the phi gets.

### Splitting structs

`src/air/optimise/split_structs.rs` replaces a struct with a variable for each of its members. They can be values, so they get registers of their own and every other pass can work on them. Copying the whole struct becomes a copy of each part, and those which turn out not to be needed are removed later. Given short functions which add and scale a vector of three `double`s by value, a loop which calls them ends up as three additions, with nothing in memory.

Complex numbers are split into their two parts in the same way, and so are arrays which are only used with constant indexes. Structs inside structs are split all the way down.

These are left alone:

- anything whose address is still used once pointers have been [looked through](#copy-propagation)
- unions, and structs which have a union, a bit-field, or something volatile or atomic in them, as their members don't match separate variables
- packed structs with members which aren't aligned
- anything with more than eight parts, which is better copied as a whole
- variables which are used as a type that doesn't match their parts

The limit of eight also protects capabilities on [CHERI](#the-cheri-targets). An array of bytes could have one in it, which copying a byte at a time would lose, but only if it has at least 16.

Padding isn't copied. C allows for that, although a program which uses `memcmp` on a struct might notice.

A call or a `return` needs the struct to be in one piece, so a new variable is filled in just before, and a parameter is taken apart where the function starts. That can be more work than leaving it alone. So the pass counts the loads and stores which each variable would need both ways, and only splits those with fewer. An argument counts twice for each part, since the part probably has to be loaded from the stack as well: few registers are kept across a call, and on x86-64 no floating point ones are. Without this, loops with calls to `creal` in them were slower than before.

The count treats every instruction as being run equally often. A struct which is used a lot in a loop, and passed to several functions outside it, might not be split when it should be.

### Common subexpressions

If an instruction does the same thing to the same values as an earlier one in its block, it becomes a copy of that one's result, and copy propagation then removes the copy. Programs rarely repeat themselves on purpose, but `a[i] += a[j]` hides several additions and multiplications, and so does a short function which is inlined twice.

Values never change once they're set, so there's no need to check whether anything in between did. Variables in memory do change, so expressions which use them are left alone.

Loads are different: a load through the same pointer, or of the same member of a struct, gives the same result until something changes memory. Any store or call counts as changing all of it, since nothing here knows which pointers could be equal. A count of the changes is part of what's compared, so a load from before one never matches a load from after it. What was just stored is known too, so loading it straight back uses the value which was stored. Volatile objects are always read again, and so is everything after an atomic operation or a fence.

It doesn't look beyond one block. Doing that finds slightly more, but the results have to be kept in registers for longer, and when it was tried the code came out slower. Comparisons are left alone too, because they're usually part of a jump, which is quicker than keeping the answer.

### Copy propagation

If `b` is a copy of `a`, uses of `b` can use `a`. In SSA form that's nearly all there is to it, as neither can change.

Phis make it more interesting. A phi whose sources are all the same value is only a copy of that value. In a loop, one of the sources might be the phi itself, or another phi that depends on it. So the pass starts by assuming every phi is a copy, and goes back over them until it stops finding ones that aren't. Each can only be found out once, so it ends. Starting from the opposite assumption would be safe at every step, but would never find a pair of phis that depend on each other.

Copies that feed a phi are kept, because removing them can force the phi's values into different registers and need a new copy later.

A pointer which is only ever set to `&x` is another way of writing `x`, so loading or storing through it becomes a copy. The type has to match, and cover all of `x`. If `x` is something which could be [split](#splitting-structs), part of it can be used as well, at a constant distance from the start. This matters most after inlining a function which was given `&x`. Once nothing else uses the address, `x` doesn't have to be in memory.

A variable which has to be in memory can still change, so it needs a separate analysis which follows copies forwards through the blocks. A call or a store through a pointer ends any copy that involves a variable whose address was taken.

Two operands are only swapped if they have the same size and signedness, and are both floating point or both not. The backends pick instructions based on an operand's type, so replacing an `int` with an `unsigned int` could turn a signed comparison into an unsigned one.

### Known branches

Careful code checks the same thing more than once, and inlining puts those checks next to each other. This removes them in two ways.

The first is for a test which an earlier one has already answered. If a block can only be reached by one side of a jump, then whatever that jump tested is known there, and in everything which that block always comes before. Each fact says which of less, equal and greater are still possible between two values, using one bit for each, so several can be put together: `x >= 5` and `x <= 5` leave only equal. A fact about one constant can answer a test of another, such as `x < 10` after `x < 5`.

Only integers and pointers have facts, because with a NaN none of the three is true. Facts aren't combined across different variables, so `a < b` and `b < c` say nothing about `a` and `c`.

The second is for a block that does nothing except test what the block before it decided. An inlined `return a && b;` gives a phi of 0 and 1, which the caller then tests. Each block that leads there with a constant can jump straight to where the test would have gone. A block that only jumps somewhere else is skipped in the same way.

The first block of a loop is never skipped, since that would make another way into the loop. If a function already has a loop with two ways in, nothing in it is skipped, as otherwise this might never finish.

### Loop invariants

An instruction in a loop which uses only constants, and values from outside the loop, gives the same result every time round. So it moves to the end of the block before the loop. Inner loops are done first, so that something can move out of several at once.

It could be wasted work, or worse, if the loop wouldn't have done it, so there are limits:

- Only blocks which are run every time round are looked at, not those after an `if`.
- Nothing which could trap is moved, such as division, unless it's by a positive constant.
- A load only moves if nothing in the loop changes memory, and if it's in the first block. That's always run at least once, so a bad pointer would have been used anyway.
- An address which can be part of the instruction that uses it, such as that of a struct's member, is free. Moving it would only use up a register, so it stays unless something which needs it moves.

A loop needs a single block before it which leads nowhere else. Nearly all do, and the rest are left alone. Always making one would be the usual way to do this, but the extra blocks would then have to be cleaned up when they weren't used.

What moves needs a register for the whole loop, and there might not be one. The pass doesn't try to guess. The [register allocator](#choosing-what-goes-on-the-stack) counts uses inside loops as worth more, so if something has to go on the stack it's less likely to be what the loop needs.

### Running totals

`total += x` in a loop loads `total`, adds to it, and stores it again, every time. If nothing else could see it, then it can be kept in a register, with one load before the loop and one store after it. The processor has to wait for each store before the next load, so this can double the speed of a short loop. With a global `total` and `total += i`, the result is:

```asm
	movl    total(%rip), %eax
.L9:
	addl    %ecx, %eax
	addl    $1, %ecx
	cmpl    %edi, %ecx
	jl      .L9
	movl    %eax, total(%rip)
```

It's easy to get wrong, so all of these have to be true:

- The loop has only one way out, which is where the store goes.
- The loop is sure to store it at least once. Otherwise it would be written to when it shouldn't be, which could trap if it's read only.
- There are no calls, and nothing atomic or volatile in the loop.
- Nothing else in the loop could overlap it. Two things don't overlap if they're in different variables, or at different distances from the same pointer. A pointer from somewhere unknown could be to any variable that has had its address taken.

The last rules out a common case. In `s->total += a[i]`, both pointers came from outside the function and `a` might point into `s`, so `total` is stored every time. C's rules about types would allow an `int` and a `long` to be told apart, but asjcc [doesn't use them](#undefined-behaviour).

The total becomes an ordinary variable that's set more than once, so SSA form is built again to split it into values. That saves the pass from having to place any phis itself.

### Dead stores

For SSA values this starts with the instructions that have an effect, marks whatever they use, then whatever those use, and removes the rest. Doing it that way round also gets rid of two phis in a loop which are only used by each other, which counting uses would never do.

Variables in memory use liveness: a store is dead if nothing can read it before it's overwritten or the function returns.

Calls, volatile and atomic accesses, and `va_arg` are never removed. A call to a function which has no effects stays too, because nothing records that about a function.

### Stepped addresses

`grid[y][x]` needs `y` to be multiplied by the size of a row. In a loop over `y`, the address moves by the size of a row each time round, so a pointer can be kept and added to instead. Clearing one member of each of an array of 12-byte structs becomes:

```asm
.L4:
	movl    $0, 4(%rdi)
	addl    $1, %eax
	leaq    12(%rdi), %rdi
	cmpl    %esi, %eax
	jl      .L4
```

This looks for a signed counter which changes by a constant, and for addresses worked out from it by adding and multiplying. An unsigned counter could wrap around, so it's left alone. The first address is made before the loop by copying the instructions which work it out, with the counter's first value.

An address is only stepped if that saves a multiplication. An `int` or a pointer is close enough to the next one for an x86-64 instruction to find by itself, and a stepped pointer needs a register of its own.

It also has to be one which is used every time round. On CHERI, a pointer that goes too far outside what it points into can't be used again, even if it comes back.

The counter stays even if nothing but the test uses it. Comparing the pointer with where it will end up would save an instruction and a register.

This goes after the others because it hides which variable a pointer is to, and running totals need to know that.

### Range checks

`c >= '0' && c <= '9'` has two comparisons and two branches. `src/air/optimise/range_checks.rs` makes it `(unsigned)c - '0' <= 9`, as anything less than `'0'` wraps round to a large number. It looks for a block which ends with one comparison, where one way leads to a block that only has the other, and both go to the same place if the number is outside the range. The phis there have to get the same values from both. `c < '0' || c > '9'` ends up as the same blocks, with the ways out swapped.

This hides what's known about the number from [known branches](#known-branches), so it waits until those have finished.

### Conditional moves

A processor guesses which way each branch goes, and has to throw away what it's done since if it was wrong. In `total += v > limit ? v & 7 : 1`, with values in no particular order, that's most of the time the loop takes. `src/air/optimise/conditional_moves.rs` replaces a branch like this with a `Select`, which becomes:

```asm
	andl    $7, %r8d
	cmpl    $8000000, %edi
	movl    $1, %edi
	cmovg   %r8d, %edi
```

That loop takes a sixth of the time, and a binary search over an array takes less than half.

It looks for a block which ends with a branch, where both ways meet again after at most one block each, and a phi there picks the result. Both sides are then always worked out, so there are limits:

- They can have two instructions between them, which have to be simple arithmetic on values. Anything which could trap, reads memory, or takes a while isn't moved.
- They can choose at most two values, neither of which is floating point, since `cmov` only works on integer registers.
- The comparison can't be whether two floating point numbers are equal, because that depends on two of the flags.

If the values are 1 and 0, the result is the comparison itself.

A branch is better when it's easy to guess, since the processor can carry on without waiting for the comparison. Nothing is known about that here, other than for one common case: finding the largest or smallest of something. The best so far doesn't change often, and with a conditional move each round of the loop would have to wait for the one before. So if a value is compared with what it was the last time round, the branch stays. Without this check, looking for the largest number in an array took nearly twice as long.

It made no difference to SQLite, where most branches choose what to do and not only a value.

This comes last because the other passes learn a lot from branches, and nothing from a `Select`. Some tidying up is done afterwards, but not all of the passes again. When it did repeat them, SQLite took about a quarter longer to compile and was no faster.

It's only for x86-64. RISC-V has an extension for this, which isn't part of what asjcc compiles for.

### Tail calls

When the last thing a function does is to call another, `src/air/optimise/tail_calls.rs` turns the call into a `TailCall`. The backend undoes the frame and then jumps, so the other function returns straight to whoever called this one. That saves a return and usually the whole frame, as a function which only makes tail calls doesn't need to keep its return address. It also means that functions which end by calling each other don't use up the stack.

By then the frame has gone, so nothing in it can be needed. A call is left alone if:

- anything in the function takes the address of a local variable, or it has a variable-length array or a `va_list`. Nothing works out whether the other function could get that address.
- an argument isn't a scalar, or there might not be a register for it. The limits are the same for every target, other than variadic calls with capabilities, which always use the stack.
- the result isn't what this function returns, or has to be converted first. Returning an `unsigned long` as a pointer doesn't count, unless pointers are capabilities, as it's the same value in the same register.
- it's to something like `abort`, where a debugger is likely to be asked how it got there.
- the function calls `setjmp` or something like it, as `longjmp` would then go back to a frame which has gone.

A pointer to the function has to be in a register which undoing the frame doesn't change, so it's copied to `r11`, or to `t1` on RISC-V.

This is done after the phis have been removed, since what follows a call is often a copy and a jump to a shared `return`. With `-g` it isn't done at all, so that backtraces are complete.

### Ordering blocks

`src/air/optimise/block_order.rs` (`--reorder-blocks`) chooses the order of the blocks of each function. A jump which goes to the next block isn't needed, and a conditional one which isn't taken costs almost nothing, so what's most likely to run next should follow each block. What's unlikely to run at all is better out of the way, where it doesn't take up room in the cache between the parts which do.

Nothing says which way a branch goes, so it's guessed from what's on each side, in the way that GCC does without a profile. Each of these makes a guess, and they're combined:

| Going to | Chance |
| --- | --- |
| a call to `abort`, `exit`, `longjmp` or similar, or what can only lead to one | 0.5% |
| outside the loop the branch is in | 12.5% |
| a `return`, if the other way doesn't | 35% |
| where a pointer is null, or equal to another | 30% |
| where two integers are equal, unless one is zero | 34% |
| where an integer is less than zero | 36% |

How often each block runs is then worked out from the chances, guessing that a loop goes round eight times as the register allocator does. Blocks are joined into chains, taking the most frequent ways from one to another first, as Pettis and Hansen did. The chains go in the order which their first blocks were in, apart from the first block of the function, which stays first, and those which are guessed to run less than once in twenty calls, which go at the end. Lastly, the jumps are changed so that each block still goes where it did: a conditional jump to what's now next is turned round, and a block which used to carry on into one which has moved gets a jump to it.

A few things stop it from making the code worse:

- A jump back to the start of a loop is never made into a block carrying on to the next. [Rotating loops](#rotating-loops) already gives the best order, with the test at the end, and joining that jump into a chain would undo it.
- Moving a block away from the one before it means jumping there and then back. That costs more than the jump it saves unless the block runs less than about 30% of the time, so the way into a block from the one before it counts for two and a half times as much. A block which returns doesn't need to jump back, and doesn't get this.
- When nothing is known, the order stays as it was, which is the order of the source.

Before any of that, a jump to a block which only jumps somewhere else goes straight there, and a conditional jump over an unconditional one is turned round so that one is enough. `if (x) break;` makes both of these.

It's done after the phis have been removed, unlike the other passes. Taking them out can add blocks of copies on the way from one block to another, and those go at the end of the function, which needs two jumps on the way through. This puts them where they're needed.

With it, SQLite is 1% to 2% faster and 1% larger, and has 2% fewer unconditional jumps. Taking out the guesses, one kind at a time or all at once, made no difference that could be measured, so it isn't clear which part of this helps most. They're kept because they're cheap and other programs may depend more on them. Turning off the same thing in `gcc -O2` makes its SQLite 5% to 6% slower, but its code has fewer other costs for this to be a part of. A guess that a block which makes a call is unlikely was tried too, as Ball and Larus suggest, and made no difference, so it was left out.

## Leaving SSA form

Processors don't have a phi, so `remove_phis`, in `src/air/ssa/phis.rs`, takes them out before a backend is given the AIR. Only [tail calls](#tail-calls) and [ordering blocks](#ordering-blocks) come after that.

A phi can be replaced by copies at the end of each block that leads to it. Most of those copies would be pointless, so first it tries to give the phi's result and its sources the same name, which works as long as none of them are needed at the same time. In the example, `total#1`, `total#2` and `total#3` all become one variable again and no copies are needed.

To do that it needs to know which values are needed at once. That would take a lot of memory for every pair of values in a large function, so it's only worked out for the ones which phis use.

The copies that are left all happen at once, in principle. Two phis can swap a pair of values, and doing the copies one after another would lose one of them. They're put in an order that works, with a temporary if they go in a circle.

If the block before a phi ends in a conditional jump, a copy there would also run when the jump goes the other way. Those get a new block of their own.

The register allocator also merges copies, so this could be left to it. It works on each function as a whole with a graph that's costly to build, and the fewer copies it's given the better. Merging here also means that a swap is dealt with while it's still clear that the copies belong together.

## MIR and lowering

MIR is the last form of the code before assembly. An instruction in MIR is an instruction of the processor, more or less, but its operands can be pseudo registers, which stand for a value that hasn't been given a place yet.

Each backend has its own MIR. They don't have much in common: x86-64 instructions overwrite one of their operands and can use memory for either, while RISC-V instructions have a separate destination and only load and store touch memory. A single MIR for both would have to be either too vague to allocate registers for, or full of instructions which only one of them has.

Both backends go through the same steps:

1. Choose instructions for each function, with pseudo registers for operands.
2. Allocate registers.
3. Rewrite what isn't a real instruction, now that it's known what ended up on the stack, and add the code for entering and leaving the function.

The rest of this section is about the code they share, which is in `src/mir/`.

### Lowering

`lower.rs` has the trait `Lower`, which goes through the objects in a program and the instructions of each function. A backend implements it by saying how to do one AIR instruction, a comparison and a jump, and how to start and finish a function.

Instructions are chosen one at a time, with two exceptions which are described next. Matching larger patterns, or covering a graph of the whole block, would find better code for x86-64 in particular. What's here gets most of the benefit from addressing modes and from jumps on comparisons, and it's easy to see which instruction came from where.

### Which variables can be in registers

A variable gets a pseudo register if it's small enough to fit and nothing takes its address. Everything else is given a place in the stack frame straight away. `aliased_variables` in `addressing.rs` finds those which have to be in memory.

### Folding addresses

AIR works out an address in one instruction and uses it in another. Processors can do some of that in the load itself, for example `movl 0(%rdi, %rdx, 4), %edx`.

`find_foldable` looks for addresses that can be treated like this. Every use has to be a load, a store, or another address made from it. They all have to be in the same block, and before anything the address depends on changes. For these, the backend doesn't emit any code at the point where the address is made. It remembers what the pointer points at, and uses that when it gets to the load.

An address that's used by several instructions is folded into each of them. That works something out more than once, but in the addressing hardware, where it's nearly free, and it saves a register.

### Folding comparisons

A comparison followed by a jump gets similar treatment. If the jump is the only use of the result, there's no need to make a 0 or 1 and then test it. `as_compare_and_jump` finds these. They have to be next to each other, which is why passes that move code are careful to leave a comparison beside its jump.

### Switches

`switches.rs` sorts out the cases of a `switch`. Cases which are close together are grouped, and a group becomes a jump table if it has at least five cases and no more than four entries in the table for each. Other cases are groups of one.

Up to four groups are tried one after another. With more than that, the code compares with the middle one and does each half in the same way. All of this is turned into a list of steps, such as "go to this label if the value is 5", which each backend has instructions for.

Cases 1, 2, 3, 4, 6 and 100 give a table of six entries and one comparison. On x86-64 that starts:

```asm
	movl    %edi, %eax
	subl    $1, %eax
	cmpl    $5, %eax
	ja      .L7
	leaq    .LJ0(%rip), %rcx
	movl    %eax, %eax
	movslq  0(%rcx, %rax, 4), %rax
	addq    %rcx, %rax
	jmp     *%rax
.L7:
	cmpl    $100, %edi
	je      .L6
	jmp     .L0
```

The entries are distances from the start of the table, which need 4 bytes each and nothing from the dynamic linker. The RISC-V backend uses whole addresses of 8 bytes, which saves an addition.

Groups are found from the lowest case upwards, and each is as long as it can be. That doesn't always give the fewest tables, but finding the best split takes time that grows with the square of the number of cases.

### Data

`data.rs` has the static variables, strings, constants and jump tables of a program. They're the same for every target apart from the size of a pointer and the format of a `long double`, so both the lowering and the printing in `src/asm/syntax.rs` are shared.

An object which is all zeros goes in `.bss` and takes no space in the file. Zeros at the end of one are written as a count. Arrays of at least 16 bytes are aligned to 16, as other compilers do.

## Register allocation

`src/mir/regalloc.rs` allocates registers by colouring a graph. It doesn't know what processor it's for. A backend tells it which integer and floating point registers there are, which of them a function has to save, what each instruction reads and writes, and where the jumps go. It gets back a register or a stack slot for each pseudo register.

Linear scan is the usual alternative. It's faster and shorter, and needs no graph, but gives slightly worse results, particularly for the copies that x86-64's two-operand instructions and both calling conventions are full of.

### The graph

Real registers and pseudo registers are both nodes. Two nodes have an edge between them if they're needed at the same time, and can't share a register. Integer and floating point nodes never have edges between them, so the two kinds are coloured separately.

Instructions that insist on certain registers don't need any special handling. A call writes every register that it's allowed to overwrite, so anything needed after the call has an edge to all of those and ends up somewhere safe. A division on x86-64 reads and writes `rax` and `rdx`, with the same effect.

`setjmp` can return again, after something called later on calls `longjmp`. Any variable which hasn't changed in between has to be as it was, even if it's no longer needed by the code which made that call, so nothing else can have been put in its place. In a function which calls `setjmp`, or one of a few others like it, the backend says that whatever comes after any call could be what comes after `setjmp` instead. What's needed there is then needed at each call too. Blocks of AIR don't show this, so in those functions [leaving SSA form](#leaving-ssa-form) doesn't merge anything, and leaves it all to the allocator.

### Merging copies

It looks for copies between two nodes with no edge between them, and merges the nodes if that can't make the graph harder to colour. Once merged, the copy does nothing and is dropped. This repeats, building the graph again each time, until there's nothing left to merge.

There are two tests for whether it's safe, named after Briggs and George. The first says that the merged node must have few enough neighbours which are themselves hard to colour. The second is for merging with a real register, and says that each neighbour is either easy to colour or already has an edge to that register. Both can say no when merging would have been fine. Merging everything possible removes more copies, but can turn a function that fits in the registers into one that doesn't.

This is what lets the lowering code be simple. It can copy an operand into place whenever it isn't sure, and rely on most of those copies going away.

### Choosing what goes on the stack

Nodes are taken out of the graph one at a time, starting with any that have fewer neighbours than there are registers, since there's sure to be something left for them. If there aren't any, it takes the one that looks cheapest to keep in memory. That's the one with the fewest uses for its number of neighbours.

A use inside a loop counts as eight, one in a loop inside that as 64, and so on up to a limit. Eight is a guess at how often a loop goes round. The exact number matters less than inner loops coming first.

Counting each use by how often its block is guessed to run was tried too, worked out as for [ordering blocks](#ordering-blocks), but only from the shape of the code: each way out of a block is as likely as the others, other than leaving a loop. It made SQLite 7% slower, and still 1.4% slower when no block counted for less than a quarter of what its loops would give. In the interpreter loop of `sqlite3VdbeExec`, each of about 185 cases of the `switch` is then taken to run once in 185 times round. The pointer to the current instruction is used in almost all of them, but those uses then count for very little, and it went on the stack. As each value is in one place for its whole life, a value which is used everywhere but in no one place often is better kept in a register, and counting by loops says so.

Then they're put back in reverse order, and each is given a register that none of its neighbours has. If there isn't one, it goes on the stack. Something which looked too hard may still be lucky, as its neighbours can have shared registers.

If a node is copied to or from one which already has a register, that's the first to be tried, since the copy then does nothing. Merging the two would have done the same, but wasn't sure to be safe. SQLite ran a quarter fewer copies between registers with this on x86-64, and a third fewer on RISC-V. It was 0.9% faster on x86-64.

Otherwise, registers that would have to be saved are chosen last, so a small function usually doesn't save any.

### Slots on the stack

What doesn't get a register is given a slot on the stack in the same way, so two values which are never needed at the same time can share one. There's always another slot to use, so nothing gets harder to colour. Any two with no edge between them are merged if one is copied to the other, as that copy would be a load and a store, and from a slot to itself it does nothing.

The most used are given slots first. Those are the nearest to `rsp` or `sp`, where the instructions which use them are shorter. The frame of `sqlite3VdbeExec` went from 2,472 bytes to 1,608 with this on x86-64, and SQLite was 0.7% faster and 1.5% smaller.

### One pass

A textbook allocator would then add loads and stores for whatever went on the stack, give the values in between new pseudo registers, and start again. asjcc keeps a few registers aside for that instead, and never allocates them.

Those registers are lost even to functions that don't need them: two integer and two floating point registers on x86-64, and three and two on RISC-V. In return there's only ever one pass, and it can't fail to finish.

Some other improvements were left out for the same reason, of keeping it to one simple pass:

- A value is in one place for its whole life. It can't be in a register for one loop and on the stack for the rest of the function.
- On x86-64, a value which could easily be made again, such as the address of a variable, is stored on the stack and loaded back like any other. RISC-V [makes it again](#sharing-addresses-and-constants).

Splitting values at loops was tried, without changing the allocator: each value used in an innermost loop was given another name in it, with copies on the way in and out, so that the allocator could keep the two apart. SQLite was no faster, and was up to 1% larger. Its slowest functions spend most of their time outside loops, in code which reloads a value between calls.

So splitting values around calls was tried next. Each part of a value's life with no call in it became a value of its own, loaded from the stack where that was guessed to run the least, and stored there whenever it changed. Registers were then chosen again. A third of the loads from the stack went, but SQLite was only 1.6% faster, and it took another 670 lines, so that was left out too.

## The x86-64 backend

This is for `x86_64-linux-gnu`, the default target, and it follows the System V ABI. The code is in `src/mir/x86_64/sysv/` and `src/asm/x86_64/linux/`.

| File | |
| --- | --- |
| `mir.rs` | the instructions |
| `lower.rs` | chooses them |
| `calls.rs` | passes arguments and results |
| `regalloc.rs` | describes the registers to the shared allocator |
| `fixup.rs` | makes sure that everything can be encoded, and adds the stack frame |
| `shorten.rs` | finds shorter instructions |
| `abi.rs` | sizes, and the type of a `va_list` |
| `asm.rs` | prints the assembly |

An instruction refers to its operands by number, since the base of an address can be a pseudo register too, and the function has the list of them. Replacing the pseudo registers is then a single walk over that list, without looking at the instructions.

### Choosing instructions

`lower.rs` goes through the AIR an instruction at a time, and doesn't worry about whether an operand might turn out to be in memory. If the processor needs a particular register, a copy to or from it is added. A division copies to `rax`, and a shift by a variable amount copies the count to `cl`. The allocator removes these copies when it can.

Most instructions overwrite their second operand, so `c = a + b` becomes a copy to `c` followed by an add. `lea` could do that in one, but isn't used for ordinary arithmetic.

Floating point constants can't be immediates. They go in read-only data as `.LC0` and so on, with only one of each. Zero and negative zero are compared by their bits so they aren't mixed up.

A comparison with a NaN sets the flags in the same way as less than does. `compare` swaps the operands where it has to so that only "above" is ever tested, which is false for a NaN. Equality also has to look at the parity flag.

Copies of large structs are done eight bytes at a time, however big the struct is, and not by calling `memcpy`. That's quick for small ones, and makes for a lot of code with a very large one.

### Addressing

Symbols are found relative to the instruction pointer, and programs are linked with `-no-pie` unless `-pie` or `-shared` was used.

The address of a function from elsewhere is loaded from the GOT, a table which the dynamic linker fills in. Otherwise a program would get the address of its own stub for a function in a shared library, which isn't the address that the library has for it. The linker turns the load back into a `lea` if the function was in the program after all.

With `-pie`, variables from elsewhere are found in the same way. With `-shared` or `-fPIC` so is everything which isn't `static`, even if it's defined in the same file, because a program can have its own version of a library's function or variable, and then everything has to use that one. For the same reason global functions aren't inlined, unless they're declared `inline`. `MirGenerator::symbol` chooses what to do. Calls don't need any of this, as the linker sends them through the PLT where it has to. An address is loaded again each time it's needed, so code for a library which uses a lot of global variables is slower than code for a program.

Thread-local variables use the initial-exec model: the offset is loaded from the GOT, and added to `%fs:0`. In a shared library that needs room which was set aside when the program started. There's always some for a library which the program was linked with, but one opened with `dlopen` can only have a small amount, and fails to load if it needs more. The general model would call a function to find each variable.

`GetStack` and `SetStack` are copies from and to `rsp`. Everything in the frame is found from `rbp`, so it doesn't matter that `rsp` moves, but the epilogue has to work out where the saved registers are before popping them.

### Atomic instructions

Changing something atomic uses `lock xadd`, `xchg` or `lock cmpxchg`. The processor keeps loads and stores in order, other than a load after a store to somewhere else, so only a store with the strictest order needs anything special. That uses `xchg`. A fence is only an instruction if it has the strictest order. With any other, it still stops the optimiser from moving things past it.

### long double

These use the x87, and nothing else does. A `long double` is never in a register between AIR instructions. Each operation loads its operands onto the x87 stack, does its work, and stores the result, so the stack is always empty in between and nothing has to keep track of it. The exception is returning a `long double _Complex`, which leaves both of its parts there.

Allocating x87 registers would need a different kind of allocator, because they're a stack. All of the loads and stores make `long double` slow, and few programs use enough of it to notice.

Converting to an integer means changing the control word for a moment, as the x87 rounds to nearest and C truncates. Going the other way, there's only an instruction for signed integers, so a large `unsigned long` comes out negative and has 2^64 added to it.

### Calls

A struct of up to 16 bytes is passed in registers. `classify` splits it into pieces of eight bytes, and works out whether each belongs in an integer or a vector register. An argument that doesn't completely fit in the registers that are left goes on the stack, and those registers stay free for later arguments.

The last piece of a struct might be fewer than eight bytes. Loading a whole eight could read past the end of the struct and into a page that isn't there, so sizes which aren't a power of two are copied to the stack first.

A larger struct is returned in memory. The caller passes a pointer in `rdi`, and gets it back in `rax`.

Arguments on the stack are pushed just before the call, and removed after it. Reserving room for them in the frame, as the RISC-V backend does, would save moving `rsp` around each call, but `push` is a very short instruction.

A variadic function saves all the argument registers its named parameters didn't use. `va_list` has an offset into that area for each kind of register, and a pointer to the arguments on the stack. `va_arg` generates code to choose between the two at run time.

### Registers

`r10`, `r11`, `xmm14` and `xmm15` are kept for `fixup`. `rsp` is the stack pointer, and `rbp` is the frame pointer unless [the frame is found from `rsp`](#finding-the-frame-from-rsp). The other 12 integer registers and 14 vector registers can be allocated. Only the integer ones can be kept across a call, since the ABI doesn't have any vector registers that a function has to save. A `double` which is needed after a call is always on the stack.

### Fixup

Once the pseudo registers have been replaced, there can be instructions which don't exist. Some examples:

- both operands are in memory
- an immediate is too big for 32 bits, which only a move to a register can have
- the destination has to be a register, as with `imul`, but is in memory
- the base of an address was itself put on the stack

`fixup` rewrites these with the reserved registers. It also drops moves from a place to itself, which is what merging in the allocator leaves behind.

Leaving this until the end keeps every rule about encoding in one file. Code can come out worse than if the allocator had known: two values on the stack which are added together need a load and an add to memory, when it might have been possible to keep one in a register at that point.

### Frames

This is also where the start and end of a function are added. The frame uses `rbp` unless the function has nothing on the stack:

```
    arguments on the stack
    return address
    saved rbp                <- rbp
    variables in memory
    values without a register
    saved registers          <- rsp
```

Using `rbp` costs three instructions in each function and one register. Finding everything from `rsp` would save those, but its distance changes with each push. A fixed `rbp` also keeps variable-length arrays and debug information simple, and lets profilers follow the stack.

With `--omit-frame-pointer`, a function which finds nothing from `rbp` doesn't set it up: there are no variables or values on the stack, no arguments were passed on the stack, and `rsp` isn't moved for a variable-length array or extra alignment. Its frame is only the registers it saves, and if it calls anything, eight more bytes so that `rsp` is a multiple of 16 at the call. A function like that needs nothing from `rbp`, so only those three instructions are saved, not the register. That's 1,194 of the 1,836 functions in SQLite. It made no difference to how fast that runs, and it's 0.6% smaller with this and the change to zeroing below.

Profilers which follow `rbp` miss the functions without it, as with gcc's `-fomit-frame-pointer`, and nothing describes their frames other than with `-g`, which turns this off.

If a variable needs more than 16-byte alignment, the prologue rounds `rsp` down. The arguments are then no longer at a fixed distance from `rbp`, so the old `rsp` is saved just above it and they're found from that.

### Finding the frame from rsp

With `--free-frame-pointer`, `rbp` is allocated like `rbx` and `r12` to `r15`, as a sixth register which a call leaves alone. gcc does the same. Five is often too few for what's needed across calls, such as in the binary search of `sqlite3BtreeIndexMoveto`, which calls a comparison function each time round.

Everything is still placed from `rbp` while the code is made, using one operand for the frame that's kept apart from any other use of `rbp`. The allocator doesn't count that operand as a use of the register. After `fixup` and reusing reloads, `frame.rs` finds each of those places from `rsp` instead:

```
    arguments on the stack
    return address
    saved registers
    padding, so that the variables start at a multiple of 16
    variables in memory
    values without a register    <- rsp at the start
    arguments being pushed
```

How far `rsp` is from the frame changes with each push and pop for a call, so that's followed through the code. It's only done if what's pushed is always popped before the next label or jump, so it's the same at every label. That's always the case for calls, as their arguments are pushed straight before and popped straight after. A function keeps `rbp` if it moves `rsp` for a variable-length array, needs more than 16-byte alignment, or has `-g`, which describes the frame from `rbp`.

This made SQLite 2.4% faster and 0.5% smaller, with 15% fewer loads and stores to the stack. Profilers which follow `rbp` don't work with it, as with gcc.

### Reusing reloads

A value without a register is loaded into `r10` or `r11`, or `xmm14` or `xmm15`, each time an instruction needs it in one. With `--reuse-reloads`, `reloads.rs` leaves the load out when the register still has the same value from earlier in the block. It forgets what's in one when it's written to, when the value's slot is written to, at calls, and at labels, since another way into the block could have left something else.

Only the slots which the allocator gave to values are followed, as nothing else can change them. Variables in memory have their addresses taken, so a store through any pointer could change one.

About one load in six goes, which made SQLite 1.4% faster and 0.6% smaller. Almost all of those left are the first in their block. Following what's in the registers from one block to another removed a few more, but made less than 0.3% of a difference, so it was left out.

### Shorter instructions

With `--shorten-instructions`, `shorten.rs` goes over the finished code of each function and swaps some instructions for shorter ones:

- Comparing a register with zero becomes `test`, which sets the same flags. If the register has just been set by `and`, `or` or `xor`, which set them too, it isn't needed at all. Adding, subtracting and shifting also change the flags for a carry and an overflow, so after those it's only left out if all that's needed is whether the result is zero. That's about 2,300 fewer in SQLite.
- Setting a register to zero becomes `xor`. If the flags are needed afterwards, which `xor` would change, it goes before what set them, as long as that and anything in between leave the register alone. Otherwise, if `setcc` is about to write the low byte, that goes first and is then zero extended. Only a few are left as moves, out of about 7,800 in SQLite.
- Loading a small value and then extending it becomes one instruction. `extend_loads` does most of these before registers are chosen, so that the two values don't need one each, and copies the low part of the result if the value is needed at its own size too. The rest are found afterwards, when both are in the same register. SQLite has about 1,100 fewer instructions from doing it early, and any difference to its speed was too small to be sure of.
- Writing the low 32 bits of a register clears the rest, so constants and zero extension only use 64 bits if they have to.

With `--load-whole-registers`, a load of one or two bytes into a register is zero extended to 32 bits, which is a byte longer. Writing only the low byte or two of a register keeps the rest, so the processor has to wait for whatever last wrote it. That was where the most time went in `sqlite3BtreeIndexMoveto`, after loading a byte into `r15b` which had just been used for something else. There were about 2,200 of those loads in SQLite and gcc makes none. Leaving them out made SQLite about 1% faster.

`xor` overwrites the flags, but `mov` doesn't, so it's only used if nothing reads them before they're next set. Nothing uses flags from before a label or a jump.

Other than `extend_loads`, this has to come last, since it needs to know which register everything is in. It isn't in `fixup`, which only does what's needed for the code to be valid.

### Assembly

`asm.rs` prints the MIR in AT&T syntax, which is what `gcc -S` prints by default and every version of the GNU assembler reads. By now there's one line for each instruction, apart from a few like the x87 comparison.

## The RISC-V backend

This is for `riscv64-linux-gnu`, using the LP64D ABI. The same code also does the two [CHERI targets](#the-cheri-targets), and `is_purecap` marks where they differ.

It's in `src/mir/riscv64/` and `src/asm/riscv64/mod.rs`:

| File | |
| --- | --- |
| `mir.rs` | the instructions |
| `lower.rs` | chooses them |
| `calls.rs` | passes arguments and results |
| `bounds.rs` | finds out which bounds capabilities need |
| `shared_addresses.rs` | avoids making the same address or constant twice |
| `regalloc.rs` | describes the registers to the shared allocator |
| `frame.rs` | the stack frame, and anything the allocator put on the stack |
| `abi.rs` | sizes and formats |

Registers and addresses are stored directly in the instruction, as RISC-V has too few kinds of operand to need a separate list.

The example without optimisation:

```asm
sum:
	mv      a2, zero
	mv      a3, zero
.L0:
	bge     a3, a1, .L1
	slli    a4, a3, 2
	add     a4, a0, a4
	lw      a4, 0(a4)
	addw    a2, a2, a4
	addiw   a3, a3, 1
	j       .L0
.L1:
	mv      a0, a2
	ret
```

### Values in registers

A register always holds the whole of a value, extended to 64 bits. Something 32 bits wide is sign extended even if it's an `unsigned int`, which looks wrong but is what the ABI says and what instructions like `addw` do. Smaller types are extended to 32 bits according to their own sign, and then sign extended from there.

Since that's always true, many conversions are free, and `is_extended_as` says which. In the example, `i` is already right for use as a 64-bit index. Comparisons can use the whole register without checking the type's size. The cost is that arithmetic on a `char` or a `short` has to be followed by a shift left and right to get back to the right form.

The x86-64 backend makes the opposite choice, and says nothing about the upper bits of a register. Its instructions can work on part of one, so there's no need to.

There aren't any flags. A comparison produces a condition and two registers, which become either a branch or an instruction that makes a 0 or 1.

### Addresses

A load can add a 12-bit constant to a register and that's all. `Address` is a base and an offset, where the base is a register or a symbol. An index has to be added separately.

Offsets from the frame pointer aren't checked when instructions are being chosen, because where things are on the stack isn't settled. `frame.rs` splits up any that don't fit. With `--share-addresses`, other large offsets are split into a multiple of 2048 and what's left, so that members of a struct which are near each other can use the same address.

### Sharing addresses and constants

The address of a global takes two instructions, and with CHERI one of those is a load. A large constant takes two or more. The optimiser doesn't see any of these, since they're only part of using a variable, so `shared_addresses.rs` looks for them after instructions have been chosen. It moves them out of loops, and then uses the first of each kind in the blocks it dominates. A small constant is left alone, as making it again is as quick as copying it, and moving those out of loops took registers from other things and made programs slower.

This would be a bad trade if it filled the stack with addresses. So anything which only takes a constant, a symbol or the frame pointer to make isn't put on the stack when there's no register for it. Its place is `Remade`, and `frame.rs` makes it again wherever it's used. One that isn't used much doesn't get a register which the function would have to save for it, either.

`--share-loads` does something similar for variables. While instructions are being chosen, `loaded` has the registers which already hold part of a variable. It's emptied by a label, a call, a store or anything atomic. The optimiser does this for loads through pointers, but reading a global is an operand and not a load.

### Constants and clearing memory

With `--make-constants`, a `float` is made from an integer and moved across, rather than being loaded. A `double` is too if its lower half is zero and pointers are capabilities, as loading it would take two loads.

An initialiser stores zeros one word at a time. With `--clear-with-memset`, more than 16 of those in a row for something in the frame become a call to `memset`.

### Atomic instructions

These use fixed registers, as if they were calls. A loop with `lr` and `sc` can't have anything else in it, such as loading a value from the stack, so it's a single instruction until it's written as assembly. There aren't any for less than a word without CHERI, so those change part of the word which the object is in.

Using fixed registers means more copies around each one. The alternative is to teach the allocator about registers which are used up part of the way through an instruction, for the sake of something that's rare and slow anyway.

### long double

It's IEEE quad precision, which the hardware doesn't have, so every operation is a call to a library function such as `__addtf3`. libgcc has them. Values are kept in memory and passed as two integer registers each. Negating one only flips a bit, so that's done directly.

When arguments are being put in registers, nothing after the first one can be allowed to make a call, or the earlier ones would be lost. The same goes for copies of large structs, which use `memcpy` if they'd take more than 16 loads. `call` does all of that first, and only then fills in the registers.

These calls are made by the backend, so the optimiser doesn't see them. It believes that adding two `long double`s is one instruction.

### Calls

The convention is the same for a result as for a first argument, so one function, `Assigner::assign`, does both.

- A struct with one or two members, at least one of them floating point, has each member in a register of the right kind. `flatten` looks through nested structs and arrays for this.
- Anything else up to 16 bytes is passed as one or two integer registers. Unlike on x86-64, it can be half in a register and half on the stack.
- Anything bigger is copied, and a pointer to the copy is passed.

Variadic arguments are all treated as integers. A variadic function saves the leftover argument registers directly below the arguments that came on the stack, which puts them all in order in memory. `va_list` is then only a pointer, and `va_arg` has nothing to decide.

Space for outgoing arguments is part of the frame, and is as big as the largest call needs. `sp` only moves in the middle of a function to make space for variable-length arrays. They go above the space for arguments, so `GetStack` and `SetStack` add and subtract the size of that. It isn't known until the whole function has been lowered, so those instructions are filled in at the end.

### Registers

`t4` and `t5` (`x29` and `x30`) hold integers which are on the stack while an instruction uses them, `ft10` and `ft11` do the same for floating point, and `t6` (`x31`) is for making addresses. `s0` is the frame pointer. That leaves 23 integer registers and 30 floating point ones. Twelve of the floating point ones are kept across calls, so a `double` in a loop with a call can stay in a register, which it can't on x86-64.

### Frames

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

With `--free-frame-pointer`, everything is found from `sp` instead of `s0` if the frame is small enough for the offsets to fit and nothing moves `sp`. The return address is then only saved if there's a call. It's worth more here than on x86-64, as saving `s0` takes two more instructions in every function. `s0` still isn't used for anything else.

A function which doesn't call anything or use the stack has no frame at all. That's easier here than on x86-64, because a call doesn't push anything.

The epilogue puts `sp` back last. A signal handler can use anything below `sp` at any moment, so moving it before the loads would sometimes give back the wrong registers.

If a variable needs extra alignment `s0` is rounded down, and what it would have been is kept in a third slot at the top of the frame to find the arguments with.

### What it leaves to the linker

The assembler and the linker relax calls and addresses themselves, so asjcc doesn't try to. A call is always written as `call`, and becomes one instruction if the function turns out to be close enough. The assembler also chooses the compressed instructions. Most of those can only name eight of the registers, and six of them are the first which the allocator tries.

## The CHERI targets

On a CHERI processor a pointer is a capability. As well as an address, it has bounds, permissions, and a tag bit that software can't forge. Using one outside its bounds stops the program, and so does using one which was made out of thin air, as it won't have the tag.

There are two targets, and both are pure capability, meaning that every pointer is one:

- `riscv64y-none-elf` for programs without an operating system
- `riscv64y-unknown-freebsd` for CheriBSD

They use the [RISC-V backend](#the-risc-v-backend) with a different ABI. The README explains which tools they need. The extension isn't final, and these are for version 0.9.10 or later of it.

CHERI's other style, in which only some pointers are capabilities and are marked with `__capability`, isn't supported. It would need two kinds of pointer in the type system.

### Types

A pointer is 16 bytes, and has to be aligned to 16 for the tag to be kept. A `long` is still 8, and so is `size_t`, because an address is still 64 bits. The check for whether a target has capabilities is that a pointer is bigger than a `long`.

`uintptr_t` can't be a `long` any more, since converting a pointer to one and back would lose the tag. There's a type for this, `__uintcap_t`, called `IntCap` in the code. It does arithmetic as a 64-bit integer but remembers which capability it came from.

### Arithmetic

Arithmetic on a `uintptr_t` is done on the address, and the result is then given to the capability that it came from. With `a + b` there are two to choose between. The generator keeps track of values that can't have come from a pointer, such as constants and converted integers, in `untagged`, and uses the other one. If both might have, it's the left operand.

### Bounds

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

Struct members don't get their own bounds. A pointer to one can reach the rest of the struct, and plenty of real code depends on that. The cost is that an overflow from one member into the next isn't caught.

### Large objects

Bounds are compressed to fit, so for a large object they can only be multiples of some power of two. If an array's size isn't one, its capability would cover a little of whatever is next to it. `bounds_alignment` gives the multiple for a size, and big objects are padded and aligned to it, both in data and on the stack. Objects under 4096 bytes don't need any of this.

A variable-length array has to do the same when the program runs. `yamask` gives the alignment for its size.

### Copying

Copying a capability in two halves with integer loads would lose the tag. Anything which could have a pointer in it is copied with 16-byte loads and stores if it's aligned for them. That includes structs with arrays of `char` in them, as a program can keep whatever it likes in one. `can_hold_pointer` decides. Larger copies call `memcpy`, which has to keep tags too.

### Other differences

- Moving a pointer is `ymv` and `yadd` instead of `mv` and `add`, so MIR has separate instructions for pointers: `PtrAdd`, `PtrAddImm` and `PtrSetAddress`. The assembly printer turns them into ordinary ones for the plain RISC-V target.
- An offset can only be left for a later load to add if it's small. The backend doesn't put off adding a large one.
- An address in a jump table would have to be a capability, 16 bytes long and filled in when the program starts. Each entry is how far the label is from the table instead, in 4 bytes. That's added to the table's address, and `auipc` gives a capability for the code to put the result in.
- Read-only data containing pointers can't be in `.rodata`, for the same reason. It goes in `.data.rel.ro`, which becomes read-only after startup.
- Variadic arguments always go on the stack, never in registers.
- To compare two registers for equality, the one with the higher number goes first. The other order is reserved.
- Whether an atomic pointer has changed depends on all of the capability, and not only its address.

### CheriBSD

CheriBSD's ABI differs in two ways. Each is a flag in [`Abi`](#targets-and-abis).

A function doesn't use the stack pointer to get at its arguments on the stack. The caller passes a capability in `t6` which only covers those arguments (`has_bounded_args`), so a function can't go wandering through its caller's frame. The function moves it to `t0` before setting up its own frame, because the prologue needs `t6`. When there isn't anything on the stack for a variadic function, or one without a prototype, the caller passes zero.

Thread-local variables are reached through a table which each thread has, with a capability for every variable (`has_thread_table`). On the bare-metal target, the address is made from `tp` and asjcc sets the bounds itself.

The place in that table is known when a program is linked, but not when a library is. With `-shared` or `-fPIC` it's loaded from the GOT instead (`LibraryThreadPointer`), which is the initial-exec model that [x86-64](#the-x86-64-backend) uses. CheriBSD sets aside very little room for that: only about four libraries opened with `dlopen` can have thread-local variables, including those which only use `<ctype.h>`, whose inline functions have one. `-D__RUNETYPE_INTERNAL` makes those call a function in the C library instead. Nothing else is different in a library, as every other symbol is found through the capability table anyway.

### Builtins

`<cheriintrin.h>` has the usual functions such as `cheri_length_get` and `cheri_bounds_set`. They're macros for builtins, and most of those become a `CapabilityOp` in AIR and then a single instruction.

## Debug information

With `-g`, `src/debug.rs` collects what a debugger needs while the AIR is being generated: files, functions, variables, types and scopes. The AIR also gets markers saying which line the following code came from.

Named variables all stay in memory for their whole life. DWARF can describe a variable that moves between registers, but every pass would have to keep track of where it went, and forgetting to in one place would show the programmer a wrong value. The code is slower for it, and the optimiser can do little, since almost everything a program does is to its variables. In exchange, any variable can be read or changed at any point, which is what matters most when debugging.

`src/asm/dwarf.rs` writes version 4 of DWARF, for every target. All that a backend has to tell it is the number of the frame pointer, and how to write where a thread-local variable is. The entries and types are written out by hand, and the line table is left to the assembler using `.loc`. Entries with the same shape share an abbreviation, and each type is only written once. There's nothing in this version for an `_Atomic` type, so those are shown as the type they're made from.

Prologues and epilogues also have `.cfi` directives, so that a debugger can find the caller from any instruction. A frame that's been aligned can't be described by the simple ones, so those use DWARF expressions. `Cfi` in `src/mir/code.rs` has what can be said, with registers as the numbers which DWARF gives them, and each backend adds them along with the instructions they describe.

Without `-g` there are no `.cfi` directives, so tools which need them can't unwind through asjcc's code. On x86-64 following `rbp` still works, other than through [functions without it](#frames).

The length of a variable-length array is also given a place on the stack, which the array's type refers to, so a debugger can print all of it.

With CHERI, addresses in the debug information are still 64 bits. A register has the same number whether it holds a capability or an integer, and the address is the first half of a capability in memory, so a frame is described in the same way. Only the size of a pointer is different. This is what Clang does too. The usual versions of GDB can't read a register or a pointer of 16 bytes, so it takes one made for CHERI.

## Errors and warnings

`src/errors.rs` has every message. Each stage has an enum of what can go wrong, made by a macro which puts the message next to the name:

```rust
ExpectedMacroName(directive: String) =>
    "#{directive} needs the name of a macro",
```

So code reports a value and not a string, and all of the wording is in one place where it can be kept consistent. An error is one of those with a location, and is returned as an ordinary `Result`.

The stages differ in how many errors they report:

| Stage | Errors |
| --- | --- |
| Preprocessing | stops at the first |
| Tokenising | stops at the first |
| Parsing | carries on, up to 20 |
| Checking | stops at the first |

An error after checking has finished would be a bug in asjcc. The later stages have no way to report one, and use `unreachable!` and assertions instead. A failure to assemble or link is reported by the tool which was run.

There are few warnings, and no options to choose them. They're for code which is almost certainly wrong, or isn't standard C but is accepted.

## Testing

`scripts/ci.sh` runs everything, and the README describes each script. The kinds of test look for different things:

| Tests | What they're good for |
| --- | --- |
| asjcc's own, in `tests/` | features, one file for each, and bugs which have been fixed |
| from *Writing a C Compiler* | the basics, and that each optimisation does what it should |
| GCC's torture tests | odd programs which have broken compilers before |
| `gcc.dg` and Clang's tests | the details of the standard, and that mistakes are reported |
| Csmith | combinations which nobody would think of writing |
| SQLite | a large real program, and how fast it runs |

Most work by comparison. A program has to do the same as when it's compiled by gcc, or return zero after checking itself, on every target and with and without `-O2`. That suits a compiler better than checking the assembly, which would have to be updated every time it got better.

The outside tests are downloaded, not copied into the repository. A few of the things they check are wrong in asjcc and known about, and are listed in `tests/known`, so that anything new stands out.

Debug builds have assertions which release builds don't, including `ssa::is_valid` after optimising each function. When working on a pass, use one.

### How it compares

These are from `scripts/bench_sqlite.sh` in January 2027, on one machine. The times are in seconds, and running is for a fixed set of queries:

| Compiler | Compiling | Size | Running |
| --- | --- | --- | --- |
| `gcc -O0` | 3.7 | 1,141 KB | 0.80 |
| `gcc -O2` | 26.4 | 1,035 KB | 0.21 |
| `clang -O0` | 1.7 | 1,027 KB | 0.48 |
| `clang -O2` | 20.7 | 1,098 KB | 0.21 |
| `asjcc` | 1.8 | 766 KB | 0.37 |
| `asjcc -O1` | 4.9 | 705 KB | 0.24 |
| `asjcc -O2` | 6.9 | 844 KB | 0.24 |

The times are for the processor, and compiling includes running the assembler. With `-O0`, gcc and clang keep every variable in memory, while asjcc always allocates registers, which probably explains most of the difference between them. The [limits](#known-limits) below are the likely reasons for being behind them with `-O2`.

`scripts/bench_redis.sh` does the same with Redis, and checks that each server gives the same replies. These are how many times as long as with `gcc -O2` the server takes, from January 2027 on the same machine, as a range over two runs of the script:

| Command | `clang -O2` | `asjcc -O1` | `asjcc -O2` |
| --- | --- | --- | --- |
| `GET` | 0.98 to 1.02 | 1.16 to 1.17 | 1.14 to 1.16 |
| `SET` | 0.94 to 0.99 | 1.07 to 1.19 | 1.01 to 1.09 |
| `RPUSH` | 0.92 to 0.96 | 1.13 to 1.16 | 1.09 to 1.19 |
| `LRANGE` | 1.02 to 1.07 | 1.65 to 1.72 | 1.21 to 1.33 |
| `ZRANGE` | 0.89 to 0.99 | 1.53 to 1.57 | 1.18 |

Without the assembler, `asjcc -S` takes 1.6 seconds, or 6.7 with `-O2`. Running the first stages by themselves shows where it goes:

| Stage | Seconds |
| --- | --- |
| Preprocessing | 0.07 |
| Tokenising | 0.01 |
| Parsing | 0.15 |
| Checking and folding | 0.13 |
| Everything from AIR to assembly | 1.21 |
| Optimising with `-O2` | about 5.1, including work on the larger code it gives |

This copy of SQLite has already been preprocessed, so that stage has less to do than usual. Memory reaches about 260 MB, or 310 MB with `-O2`.

## Known limits

What the language support leaves out:

- C23 is only partly done.
- GNU extensions aren't supported, other than some attributes, statements in expressions, names for the assembler and a few things which headers rely on. There's no inline assembly.
- Attributes such as `section` and `cleanup` are errors.

What the generated code can't do:

- Code for Linux or bare metal on RISC-V can't be put in a shared library or a position-independent executable. On x86-64 and CheriBSD it can, but a library with a lot of thread-local variables can't be opened with `dlopen`.

What the optimiser and backends could do better, roughly in order of how much it would be likely to help:

- Use what was last stored in one round of a loop in the next, instead of loading it again. That's safe even if another pointer could overlap it, unlike a [running total](#running-totals).
- Tidy up arithmetic on values which are on the stack, which can store and load the same value several times.
- Unroll loops and use vector instructions. This halves the time for multiplying matrices, and is a lot of work.
- Know more about which pointers can be equal, and look for common subexpressions in more than one block. Turning either of these off in gcc made SQLite about 1% slower at most, so they matter less than they might seem to.
- Move values in and out of registers part of the way through a function.
- Use what one function does while optimising another, other than by inlining.

The figures are from turning off parts of `gcc -O2`, on SQLite and on some short programs. What an optimisation is worth depends a lot on the program. Splitting structs made no difference to SQLite, but a program which used vectors ran more than three times as fast.

In the driver, `-S` always writes the assembly next to the source file. If `-o` is given too, the program is also assembled and linked, and `-o` says where that goes. Other compilers would write the assembly there. There's no way to pass options through to the linker other than `-l`.

## Making common changes

### Adding an AIR instruction

Add it to `Op` in `src/air.rs`, then update the functions which list operands, since the passes rely on them. Say whether it writes to memory or keeps threads in order (`writes_memory`, `synchronises`). Dead stores removes anything whose result isn't used, so an instruction which does more than that has to be excluded in `can_remove`. Then add it to the `op` function in both backends.

### Adding an optimisation

Add a name to `optimisations!`, which gives it an option, and a call in `optimise_function`. Add the option to the usage message in the driver and to the README. A pass takes the arena, the body and the `Vars` of a function, and says whether it changed anything. It has to keep the function in SSA form or have it built again, and must stop finding things to change. For loops, start with `edit_loops`.

### Adding an x86-64 or RISC-V instruction

Add it to the backend's `mir.rs`, say what it reads and writes in `regalloc.rs` (RISC-V has `visit_regs` in `mir.rs` for that), and print it. For x86-64, `fixup.rs` also has to know which of its operands can be in memory, and `shorten.rs` what it does to the flags. Getting the reads and writes wrong gives code which only fails when registers are short, so test it in a function with a lot of variables.

### Adding a target

Add it to `Target`, with an `Abi`. One which is similar to an existing target, as CheriBSD is to bare-metal CHERI, needs little more than that. A new processor needs its own MIR, an implementation of `Lower`, a list of registers, and something to print it.

### Adding a feature to the language

Start with the parser, and try to turn the feature into something which already exists, as `_Generic` and `->` are. If it needs a new kind of node, `child` in `src/ast.rs` has to list what's inside it, or the passes won't see it.
