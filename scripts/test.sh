#!/bin/bash

cd "$(dirname "$0")/.." || exit 1

LATEST=20
COMPLETE=$LATEST
CHAPTER=${1:-$LATEST}
STAGE=$2

CC=target/release/orc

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

# Compiles a program and runs it. What it returns is the number of the failed check.
check() {
    local name=$1
    shift
    $cc $flags -o target/$name "$@" && $emulator target/$name \
        || echo "FAILED: $flags $* ($?)"
}

# Structs have to be passed in the same way as they are by another compiler.
check_struct_args() {
    local other_cc=$1
    local ours theirs
    for option in "" --optimize; do
        for ours in struct_args struct_args_other; do
            theirs=struct_args_other
            [ $ours == struct_args ] || theirs=struct_args
            $cc $flags $option -c -o target/ours.o tests/$ours.c \
                && $other_cc -O1 -c -o target/theirs.o tests/$theirs.c \
                && $other_cc -o target/struct_args target/ours.o target/theirs.o \
                && $emulator target/struct_args \
                || echo "FAILED: $flags $option tests/$ours.c with $other_cc ($?)"
        done
    done
}

# These should work for every target.
check_programs() {
    for name in \
        int_literals unary_plus comma for_decls const_exprs enums declarators \
        typedefs qualifiers function_pointers address_consts redeclarations \
        shorts floats variadic_calls variadic_defs bit_fields \
        anonymous_members flexible_arrays array_params attributes headers \
        bools offsets atomics string_labels struct_cycles long_doubles \
        fp_literals designators switches conditions addressing \
        predefined_macros own_headers packing own_bool block_functions \
        compound_literals static_asserts generic_selections long_longs \
        alignments values old_style_functions hex_floats incomplete_types \
        wide_strings noreturn; do
        check $name tests/$name.c
    done

    # Each optimisation has to work without the others.
    for option in --optimize --fold-constants --eliminate-unreachable-code \
        --propagate-copies --eliminate-dead-stores; do
        check values $option tests/values.c
    done

    # These need C23.
    for name in bool_names empty_initialisers unnamed_params labels; do
        check $name -std=c23 tests/$name.c
    done

    check options -DONE -D VALUE=42 -DGONE -UGONE -Itests/include \
        tests/options.c
    check macros -D OPTION=42 -DREMOVED -U REMOVED tests/macros.c
    check includes -Itests/include -Itests/include/other tests/includes.c
    check type_generic_maths tests/type_generic_maths.c -lm
    check inline tests/inline.c tests/inline_other.c
    check thread_locals tests/thread_locals.c tests/thread_locals_other.c
    check struct_args tests/struct_args.c tests/struct_args_other.c
    check struct_args --optimize tests/struct_args.c tests/struct_args_other.c
}

# RISCV64_FLAGS can have more options, such as where the headers are.
test_riscv64() {
    local cc=$1
    local flags="--target=riscv64-linux-gnu $RISCV64_FLAGS"
    local emulator=qemu-riscv64
    export QEMU_LD_PREFIX=${QEMU_LD_PREFIX:-/usr/riscv64-linux-gnu}

    if ! command -v riscv64-linux-gnu-gcc >/dev/null \
        || ! command -v $emulator >/dev/null; then
        echo "Not testing riscv64, as it needs riscv64-linux-gnu-gcc and $emulator"
        return
    fi

    echo "Testing $cc for riscv64"
    check_programs
    for name in values alignments variadic_defs floats long_doubles bit_fields; do
        check $name --optimize tests/$name.c
    done
    check_struct_args riscv64-linux-gnu-gcc
    $cc $flags -g -S tests/values.c 2>/dev/null \
        && echo "FAILED: -g was accepted for riscv64"
}

# This needs the versions of clang, lld and QEMU which are for CHERI's RVY
# extension. PURECAP_LIBS can be the functions for long doubles.
test_purecap() {
    local cc=$1
    local triple=riscv64y-none-elf
    local dir=target/purecap
    local case expected option status name

    if ! command -v qemu-system-riscv64y >/dev/null \
        || ! clang --target=riscv64-none-elf -march=rv64y0p910mafdc \
            -menable-experimental-extensions -mabi=l64pc128d -c \
            -x assembler /dev/null -o /dev/null 2>/dev/null; then
        echo "Not testing purecap, as it needs qemu-system-riscv64y and its clang"
        return
    fi

    # Compiles, links and runs a program on the bare emulator.
    run_purecap() {
        local name=$1 option=$2
        shift 2
        local objects=()
        for file in tests/purecap/libc.c "$@"; do
            [[ $file == *.c ]] || continue
            objects+=("$dir/$(basename $file .c).o")
            $cc --target=$triple $option $flags -Itests/purecap/include \
                -Itests/include -c -o ${objects[-1]} $file || return
        done
        ld.lld -T tests/purecap/link.ld -o $dir/$name $dir/start.o \
            "${objects[@]}" $PURECAP_LIBS || return
        timeout 60 qemu-system-riscv64y -machine virt -bios none \
            -display none -monitor none -serial stdio -kernel $dir/$name \
            </dev/null
    }

    echo "Testing $cc for $triple"
    mkdir -p $dir
    clang --target=riscv64-none-elf -march=rv64y0p910mafdc \
        -menable-experimental-extensions -mabi=l64pc128d \
        -c -o $dir/start.o tests/purecap/start.S

    local flags=
    for option in "" --optimize; do
        for name in purecap/capabilities purecap/builtins \
            purecap/intcaps noreturn int_literals unary_plus comma \
            for_decls const_exprs enums declarators typedefs qualifiers \
            function_pointers address_consts redeclarations shorts floats \
            variadic_calls variadic_defs bit_fields anonymous_members \
            flexible_arrays array_params attributes bools offsets atomics \
            string_labels struct_cycles fp_literals designators switches \
            predefined_macros packing own_bool block_functions \
            compound_literals static_asserts generic_selections long_longs \
            alignments values old_style_functions hex_floats incomplete_types \
            wide_strings; do
            run_purecap $(basename $name) "$option" tests/$name.c \
                || echo "FAILED: $triple $option tests/$name.c ($?)"
        done

        if [ "$PURECAP_LIBS" != "" ]; then
            for name in conditions addressing own_headers struct_args; do
                other=tests/${name}_other.c
                [ -f $other ] || other=
                run_purecap $name "$option" tests/$name.c $other \
                    || echo "FAILED: $triple $option tests/$name.c ($?)"
            done
        fi

        # Each of these is a different way of going outside something. What's
        # returned says whether it was found by running, loading or storing.
        for case in {0..20}; do
            case $case in
                0) expected=0 ;;
                17) expected=96 ;;
                2 | 4 | 11 | 16 | 18) expected=98 ;;
                *) expected=97 ;;
            esac
            flags=-DCASE=$case
            run_purecap traps "$option" tests/purecap/traps.c
            status=$?
            [ $status == $expected ] || echo "FAILED: $triple $option" \
                "tests/purecap/traps.c with CASE=$case ($status)"
        done
        flags=
    done
}

run_tests() {
    local cc=$1
    local flags= emulator=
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

    check_programs
    check_struct_args gcc

    # What -E writes should compile to the same thing.
    for name in includes packing; do
        $cc -E -Itests/include -Itests/include/other -o target/$name.c \
            tests/$name.c \
            && check $name target/$name.c \
            || echo "FAILED: tests/$name.c with -E"
    done

    # Only the first errors are shown.
    [ "$($cc --parse tests/many_errors.c 2>&1 | grep -c ' error: ')" == 20 ] \
        || echo "FAILED: tests/many_errors.c"

    # Being able to debug a program shouldn't change what it does.
    for option in "" --optimize; do
        for name in values alignments variadic_defs thread_locals; do
            other=tests/${name}_other.c
            [ -f $other ] || other=
            check $name -g $option tests/$name.c $other
        done
    done

    # The addresses and the messages about threads aren't always the same.
    if command -v gdb >/dev/null; then
        for option in "" --optimize; do
            $cc -g $option -o target/debug_info tests/debug.c \
                && gdb -q -nx -batch -x tests/debug.gdb target/debug_info 2>&1 \
                | grep -v -e libthread_db -e '^\[Inferior' \
                | diff tests/debug.txt - \
                || echo "FAILED: tests/debug.c with -g $option"
        done
    fi

    # Each of these has mistakes in it, and the errors for them in a text file.
    for name in error_places error_recovery needs_c23 static_assert_errors \
        alignment_errors thread_local_errors old_style_errors \
        string_prefix_errors noreturn_errors; do
        $cc --validate tests/$name.c 2>&1 | sed 's/\x1b\[[0-9]*m//g' \
            | diff tests/$name.txt - \
            || echo "FAILED: tests/$name.c"
    done

    # A string can only initialise an array of the same kind of character.
    for decl in 'int a[] = "a"' 'char a[] = L"a"' 'unsigned a[] = L"a"' \
        'int a[1] = L"ab"' 'char *a = L"a"'; do
        echo "$decl;" > target/bad_string.c
        $cc --validate target/bad_string.c >/dev/null 2>&1 \
            && echo "FAILED: $decl was accepted"
    done

    # Compiling the same file again should give the same thing.
    for name in floats designators string_labels; do
        cp tests/$name.c target/repeat.c
        for run in 1 2 3; do
            $cc -S target/repeat.c && cksum < target/repeat.s
        done | uniq | wc -l | grep -qx 1 \
            || echo "FAILED: tests/$name.c isn't the same every time"
    done

    # Naming the default target shouldn't change anything.
    check target --target=x86_64-linux-gnu tests/values.c
    $cc --target=unknown -S tests/values.c 2>/dev/null \
        && echo "FAILED: an unknown target was accepted"

    # A failed link must be reported.
    $cc -o target/undefined_symbol tests/undefined_symbol.c 2>/dev/null \
        && echo "FAILED: tests/undefined_symbol.c linked"
}

echo "=== Build + test without simd ==="
if [ ! -f $CC ]; then
    build_debug ""
    CC=target/debug/orc
else
    build_release ""
fi
cargo test -q --lib 2>&1
run_tests $CC
test_riscv64 $CC
test_purecap $CC

echo
echo "=== Build + test with simd feature ==="
if [ ! -f $CC ]; then
    build_debug "simd"
    CC_SIMD=target/debug/orc
else
    build_release "simd"
    CC_SIMD=target/release/orc
fi
cargo test -q --lib --features simd 2>&1
run_tests $CC_SIMD
test_riscv64 $CC_SIMD
test_purecap $CC_SIMD
