# Preprocessing

The preprocessor takes a file and produces text, which the tokeniser then reads. That means everything is scanned twice. In return, `-E` shows exactly what the next stage sees, and the tokeniser can be tested and measured by itself.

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

## Loading files

`Sources` in `source.rs` loads each file once, however often it's included. For each one it keeps the original bytes, and a copy in which lines ending with a backslash have been joined to the next. A list of where the joins were is enough to get from an offset in the copy to one in the original, for error messages.

Trigraphs are replaced at the same time, but not in C23, which doesn't have them. Hardly any files have a `??`, so those which do are loaded by a slower function.

A file doesn't have to be valid UTF-8. Bytes which aren't are replaced by 0x1A, and it's only an error if one of those ends up in a token that's output. So a comment can be in any encoding, which matters for old headers.

The text has a few NUL bytes added to the end. The scanner can then look a couple of characters ahead without checking whether it's at the end.

## Tokens

`scanner.rs` is a separate scanner from the one in `tokenising.rs`. It splits text up only as far as directives and macros need, so a number is anything shaped like a number, and `08` isn't its problem. A token is a small `Copy` struct with a kind, a file, a range, and a few flags such as whether there was a space before it.

Tokens can also be made by macros. When `##` or `#` makes some new text, the text is added to a scratch file and the token refers to that, so all tokens work the same way.

A name can be written with `\u` escapes. Macros are looked up by the plain name, and that's what is output too, so nothing after the preprocessor has to know about them. The token still has the original text, because `#` and comparing definitions need it.

## Reading tokens

There are two stacks. One has the files which are open, with the current one on top. The other has layers of tokens which have to be read before going back to the file. `next_token` takes a token from the top layer, or from the file if there aren't any layers, and expands it if it's the name of a macro.

Expanding a macro means pushing its replacement as a new layer. The macro is disabled until that layer has been used up, which is how C stops `#define f f` from going on forever. A name found while its macro is disabled is marked and is never expanded again, even if it's later passed somewhere the macro is enabled. The standard asks for that.

Arguments and `#if` lines are expanded in a layer whose end can't be read past. Without that, a function-like macro at the end of an argument would go looking for its `(` in whatever came after the argument.

## Macros

A definition is split into parts when it's defined: plain tokens, parameters, `#` parameters and `__VA_OPT__`, with a flag for each `##`. Expanding is then a loop over the parts. An argument is only fully expanded if some part needs it expanded, and only once.

Most of the predefined macros are ordinary text. `predefined.rs` puts together a file called `<built-in>` full of `#define` lines and reads it before anything else, and `-D` and `-U` are turned into another called `<command line>`. The few which need code, such as `__LINE__` and `__has_include`, are in `macros.rs`.

asjcc defines `__TINYC__`. glibc's headers remove every use of `__attribute__` for a compiler they don't recognise, which would silently drop `packed`, and TCC is one of the compilers they make an exception for.

## Includes

Headers are looked for next to the file which includes them (for `"..."`), then in the `-I` directories, then among asjcc's own headers, then in the system directories. asjcc's own are the ones a compiler has to supply, such as `stdarg.h` and `stddef.h`. They're built into the executable.

A file with an include guard is recognised as having one the first time it's read, provided that nothing is outside the `#ifndef` and `#endif`. Including it again does nothing if the guard is still defined. `#pragma once` works by device and inode, so a link to the file counts as the same file.

## Conditions

`condition.rs` evaluates `#if` with 64-bit values that are signed or unsigned. Operands which don't matter, such as the right of `0 &&`, are still parsed but can't cause an error, so `#if 0 && 1 / 0` is fine. Numbers and characters are handed to the real tokeniser to avoid having two versions of the rules for them.

When a group is skipped, only its directives are looked at.

## Output

`output.rs` writes the text. Tokens stay on the line they came from where that's possible. Up to eight blank lines are written as they are, and after that it's shorter to write a `# 123 "file.c"` marker.

Spaces need some care. A space is only added when leaving it out would join two tokens into something else, for example a macro that becomes `-` straight after another `-`.

`#pragma pack` is the one pragma that affects the program and lasts beyond its own line. `packing.rs` keeps track of it, recording the limit at each offset in the output. The parser asks for the limit at the end of a struct.

## Finding the way back

As it writes, the preprocessor records where each piece of output came from. An origin is a file and an offset, and a context, which is either the `#include` or the macro expansion that led there. Contexts are linked, so following them gives the whole chain.

Every later stage reports errors as an offset into the output. `report.rs` looks up the origin and prints the line from the original file, followed by notes such as "in the expansion of" for each context. If the origin is in a macro from a system header, the place where the macro was used is shown instead.

It gives up after 20 errors.
