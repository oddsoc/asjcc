# Parsing

The parser in `src/parsing.rs` is recursive descent, with precedence climbing for binary operators. It looks at up to two tokens beyond the one it last took, which covers nearly everything in C.

It produces an AST and a symbol table. The nodes are in an arena and refer to each other with an `AstId`. Each has a kind, a scope, and a type which is left undefined until [type checking](semantics.md).

## Why it isn't only parsing

C can't be parsed without knowing what has been declared. `a * b;` declares `b` if `a` is a typedef, and multiplies if it isn't. So symbols are declared as they're parsed, and the parser looks names up to decide what it's looking at.

Some constants are needed early too. The size of an array, the value of an enumerator, the width of a bit-field and a `_Static_assert` can all have an expression in them, and that can have `sizeof` in it, which needs types. `eval_while_parsing` runs the type checker and the folder on just that expression. Afterwards the types are removed from the nodes again, since things declared later in the file could change them.

For the same reason a struct's layout is worked out at its closing brace. Once the file has been parsed, all of the structs are marked as incomplete again, and the type checker completes them as it reaches each definition. That's how it notices one being used before it was defined.

## Declarators

C's declarators are inside out. In `int (*f)(void)`, the `*` applies to a function type which hasn't been seen yet when the parser gets to it.

When there's a parenthesis, the parser saves its state and skips to the matching one. It parses what follows, which gives the type that the inside applies to. Then it goes back, parses the inside with that type, and jumps to the end. It means reading some tokens twice, but the types get built in the right order the first time.

Only the parser's position is saved and restored. Nodes and symbols made in between aren't removed, so anything speculative has to avoid declaring things.

The length of an array needs this too. It's evaluated to see whether it's constant, which changes the expression if it isn't, so then it's parsed again.

## Symbols

`SymTab` in `src/symtab.rs` has an arena of symbols and a tree of scopes. Every declaration gets a symbol, including repeated ones for the same name. `entries` groups those with linkage by name, so all of the declarations of a function can be compared later.

A local variable is given a unique name by adding the number of its scope, so `i` might become `i.4`. The stages after this only see the unique names and have no idea that scopes exist. A dot can't be in a C identifier, so these never clash with anything.

Struct, union and enum tags have their own namespace, as do labels, which belong to a function.

## Initialisers

An initialiser for an array or a struct becomes a `CompoundInitialiser`: a list of values with the index of the element that each is for, sorted by index. Anything not in the list is zero. Designators, missing inner braces and later values replacing earlier ones are all dealt with here.

The values which were replaced are kept in a separate list. They're never used, but they still have to be checked, as `static int a[] = { f(), [0] = 2 };` isn't valid. An expression for a whole struct can also be replaced in part, as in `{ .t = x, .t.l = 41 }`. The other members of `t` then come from `x` and not from zero, so `Rest` says which it is. GCC makes them zero, but the answer to defect report 413 says that they should be kept.

Missing braces are the awkward part. In `struct outer x = { a, 1 }`, `a` might be a whole struct for the first member, or the first scalar inside it. The type of the expression decides, so it's parsed and type checked to find out, and then the parser goes back.

## Attributes

`aligned`, `noinline` and `packed` are supported. Most of the others only affect warnings or optimisation, so they're ignored. There's a list of those which would change what the program does, and using one is an error. Ignoring them would mean compiling a different program from the one that was written.

## Errors

The parser carries on after an error, so several can be reported at once. `parsing/recovery.rs` decides where to start again, usually after the next semicolon or closing brace at the same depth of brackets. Mistakes inside the brackets of an `if` or a `for` only skip to the closing one, so the body is still parsed.

What matters most is not reporting errors that only exist because of an earlier one:

- An undeclared name is only reported once in each function.
- A name whose own declaration was broken is known about, so using it isn't reported at every use.
- A function defined inside another is likely to mean that a `}` is missing. It's reported once, and then parsed as though it was outside.

An error from the tokeniser stops everything, as there's no good place to carry on from in the middle of a broken string.

If there were any errors, compilation ends after parsing.
