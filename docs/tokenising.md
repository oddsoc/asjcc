# Tokenising

`src/tokenising.rs` turns preprocessed text into tokens. It's written by hand, and it's an iterator, so the parser pulls out tokens as it needs them and there's never a list of them all.

A token has a tag and a location, which is a start and an end in the source. It doesn't have its own text. Anything which needs the name of an identifier slices the source. Constants do have their value in the tag, except for a `long double`, which would make every token bigger. Those are read by the parser instead.

## Speed

There's a benchmark for the tokeniser, and the main README has some numbers from it.

The source has padding after it, so the tokeniser can always read a few bytes ahead. That allows unchecked indexing in the inner loops. If you change how the text is loaded, keep the padding, because reading past the end without it is undefined behaviour.

Identifiers are the most common token. Before looking one up in the table of keywords, its first letter is checked to see whether any keyword starts with it. An identifier containing `\u` escapes goes down a separate, slower path, which leaves the usual one alone.

With the `simd` feature, whitespace, comments and identifiers are scanned a vector at a time. It uses `portable_simd`, so it needs nightly Rust. Both versions have to give the same tokens.

## What it knows about C

Lines starting with `#` are skipped in the same way as comments. By this point the only ones left are line markers and `#pragma pack`, and the preprocessor already knows about both.

The type of an integer constant is the first in C's list which it fits in. That depends on the size of a `long`, so it uses the ABI.

`bool`, `true` and `false` are only keywords in C23. The capability builtins are only recognised on targets with capabilities, and are ordinary identifiers anywhere else.

Typedef names come out as identifiers. Telling them apart needs scopes, which only the parser has.
