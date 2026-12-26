#!/bin/bash

cd "$(dirname "$0")/.." || exit 1

LATEST=20
COMPLETE=$LATEST
CHAPTER=${1:-$LATEST}
STAGE=$2

CC=target/release/asjcc

build_release() {
    local features=$1
    if [ "$features" == "" ]; then
        cargo build -r 2>&1
    else
        cargo build -r --features "$features" 2>&1
    fi
}

build_debug() {
    local features=$1
    if [ "$features" == "" ]; then
        cargo build 2>&1
    else
        cargo build --features "$features" 2>&1
    fi
}

run_tests() {
    local cc=$1
    if [ "$STAGE" == "" ]; then
        echo "Testing $cc against all tests <= chapter $CHAPTER"
        test_compiler $cc --chapter $CHAPTER --extra-credit
    else
        echo "Testing $cc against all tests <= chapter $CHAPTER up to $STAGE stage"
        test_compiler $cc --chapter $CHAPTER --stage $STAGE --extra-credit --latest-only
        echo
        echo "Testing $cc against all tests <= chapter $COMPLETE previously completed"
        test_compiler $cc --chapter $COMPLETE --extra-credit
    fi

    # Writing a C Compiler does not cover all the ways arrays can be declared but we
    # do so make sure that the compiler can validate these sloppy array declarations.
    $cc --validate tests/array_decls.c

    # Each of these returns the number of the failed check.
    for name in int_literals unary_plus comma for_decls const_exprs enums declarators typedefs qualifiers function_pointers address_consts redeclarations shorts floats variadic_calls variadic_defs bit_fields anonymous_members flexible_arrays array_params attributes headers bools offsets atomics string_labels struct_cycles long_doubles fp_literals designators switches conditions addressing predefined_macros own_headers packing own_bool block_functions compound_literals static_asserts generic_selections long_longs alignments values old_style_functions hex_floats incomplete_types; do
        $cc -o target/$name tests/$name.c && target/$name \
            || echo "FAILED: tests/$name.c ($?)"
    done

    # Each optimisation has to work without the others.
    for option in --optimize --fold-constants --eliminate-unreachable-code --propagate-copies --eliminate-dead-stores; do
        $cc $option -o target/values tests/values.c && target/values \
            || echo "FAILED: tests/values.c with $option ($?)"
    done

    # These need C23.
    for name in bool_names empty_initialisers unnamed_params labels; do
        $cc -std=c23 -o target/$name tests/$name.c && target/$name \
            || echo "FAILED: tests/$name.c ($?)"
    done

    $cc -DONE -D VALUE=42 -DGONE -UGONE -Itests/include -o target/options \
        tests/options.c && target/options \
        || echo "FAILED: tests/options.c ($?)"

    $cc -D OPTION=42 -DREMOVED -U REMOVED -o target/macros tests/macros.c \
        && target/macros \
        || echo "FAILED: tests/macros.c ($?)"

    $cc -Itests/include -Itests/include/other -o target/includes \
        tests/includes.c && target/includes \
        || echo "FAILED: tests/includes.c ($?)"

    $cc -o target/type_generic_maths tests/type_generic_maths.c -lm \
        && target/type_generic_maths \
        || echo "FAILED: tests/type_generic_maths.c ($?)"

    # What -E writes should compile to the same thing.
    for name in includes packing; do
        $cc -E -Itests/include -Itests/include/other -o target/$name.c \
            tests/$name.c \
            && $cc -o target/$name target/$name.c && target/$name \
            || echo "FAILED: tests/$name.c with -E ($?)"
    done

    $cc -o target/inline tests/inline.c tests/inline_other.c && target/inline \
        || echo "FAILED: tests/inline.c ($?)"

    $cc -o target/thread_locals tests/thread_locals.c \
        tests/thread_locals_other.c && target/thread_locals \
        || echo "FAILED: tests/thread_locals.c ($?)"

    # Only the first errors are shown.
    [ "$($cc --parse tests/many_errors.c 2>&1 | grep -c ' error: ')" == 20 ] \
        || echo "FAILED: tests/many_errors.c"

    # Each of these has mistakes in it, and the errors for them in a text file.
    for name in error_places error_recovery needs_c23 static_assert_errors alignment_errors thread_local_errors old_style_errors; do
        $cc --validate tests/$name.c 2>&1 | sed 's/\x1b\[[0-9]*m//g' \
            | diff tests/$name.txt - \
            || echo "FAILED: tests/$name.c"
    done

    # Compiling the same file again should give the same thing.
    for name in floats designators string_labels; do
        cp tests/$name.c target/repeat.c
        for run in 1 2 3; do
            $cc -S target/repeat.c && cksum < target/repeat.s
        done | uniq | wc -l | grep -qx 1 \
            || echo "FAILED: tests/$name.c isn't the same every time"
    done

    # A failed link must be reported.
    $cc -o target/undefined_symbol tests/undefined_symbol.c 2>/dev/null \
        && echo "FAILED: tests/undefined_symbol.c linked"
}

echo "=== Build + test without simd ==="
if [ ! -f $CC ]; then
    build_debug ""
    CC=target/debug/asjcc
else
    build_release ""
fi
cargo test -q --lib 2>&1
run_tests $CC

echo
echo "=== Build + test with simd feature ==="
if [ ! -f $CC ]; then
    build_debug "simd"
    CC_SIMD=target/debug/asjcc
else
    build_release "simd"
    CC_SIMD=target/release/asjcc
fi
cargo test -q --lib --features simd 2>&1
run_tests $CC_SIMD
