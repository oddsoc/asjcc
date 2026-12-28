#!/bin/bash

# Runs the book's tests and asjcc's own, with and without the simd feature.
#
# Usage: scripts/test.sh [<chapter> [<stage>]]
#
# With a stage, only the tests for that chapter and stage are run, and then all of
# the ones for the chapters which are finished. RISCV64_FLAGS can have more
# options for riscv64, such as where the headers are.
#
# tests/portable       work for every target, even without an operating system
# tests/hosted         need a whole C library
# tests/c23            need -std=c23
# tests/preprocessor   need PREPROCESSOR_FLAGS, and are tried with -E too
# tests/diagnostics    are only validated, and have what that prints in a .txt
# tests/debug          is run with GDB
# tests/purecap        are for CHERI, and run by scripts/test_purecap.sh
# tests/cheribsd       are run by scripts/test_cheribsd.sh
#
# A test which is run returns the number of the check which failed, or 0.

source "$(dirname "$0")/common.sh"

LATEST=20
CHAPTER=${1:-$LATEST}
STAGE=$2

OUT=target/tests
PREPROCESSOR_FLAGS="-DONE -D VALUE=42 -DGONE -UGONE -D OPTION=42 -DREMOVED
    -U REMOVED -Itests/preprocessor/include -Itests/preprocessor/include/other"

# Compiles a test and runs it: check <file> [<option>...]
check() {
    local file=$1 program
    program=$OUT/$(basename "$file" .c)
    shift
    $cc $flags -o $program "$@" $(files_of $file) -lm -latomic && $emulator $program \
        || fail "$file with $flags $* ($?)"
}

# Checks that the compiler doesn't accept something: reject [<option>...] <file>
reject() {
    $cc "$@" >/dev/null 2>&1 && fail "$* was accepted"
}

# Runs everything which works on Linux, with some options.
check_programs() {
    local file
    for file in $(tests_in portable) $(tests_in hosted); do
        check $file "$@"
    done
    for file in $(tests_in c23); do
        check $file -std=c23 "$@"
    done
    for file in $(tests_in preprocessor); do
        check $file $PREPROCESSOR_FLAGS "$@"
    done
}

# Each optimisation has to work without the others.
check_each_optimisation() {
    local option
    for option in --fold-constants --eliminate-unreachable-code \
        --propagate-copies --eliminate-dead-stores; do
        check tests/portable/values.c $option
    done
}

# Structs have to be passed in the same way as they are by another compiler.
check_struct_args() {
    local other_cc=$1 option ours theirs
    for option in "" --optimize; do
        for ours in struct_args struct_args_other; do
            theirs=struct_args_other
            [ $ours == struct_args ] || theirs=struct_args
            $cc $flags $option -c -o $OUT/ours.o tests/hosted/$ours.c \
                && $other_cc -O1 -c -o $OUT/theirs.o tests/hosted/$theirs.c \
                && $other_cc -o $OUT/struct_args $OUT/ours.o $OUT/theirs.o \
                && $emulator $OUT/struct_args \
                || fail "$ours.c with $flags $option and $other_cc ($?)"
        done
    done
}

test_book() {
    if [ "$STAGE" == "" ]; then
        echo "Testing $cc against all tests <= chapter $CHAPTER"
        test_compiler $cc --chapter $CHAPTER --extra-credit || fail "the book's tests"
    else
        echo "Testing $cc against chapter $CHAPTER up to $STAGE stage"
        test_compiler $cc --chapter $CHAPTER --stage $STAGE --extra-credit \
            --latest-only || fail "the book's tests for chapter $CHAPTER"
        echo
        echo "Testing $cc against all tests <= chapter $LATEST"
        test_compiler $cc --chapter $LATEST --extra-credit || fail "the book's tests"
    fi
}

test_x86_64() {
    local flags= emulator= option file decl

    # Being able to debug a program shouldn't change what it does.
    check_programs
    check_programs --optimize
    check_programs -g
    check_programs -g --optimize
    check_struct_args gcc

    check_each_optimisation

    # Naming the default target shouldn't change anything.
    check tests/portable/values.c --target=x86_64-linux-gnu

    # What -E writes should compile to the same thing.
    for file in $(tests_in preprocessor) tests/portable/packing.c; do
        $cc -E $PREPROCESSOR_FLAGS -o $OUT/$(basename $file) $file \
            && check $OUT/$(basename $file) || fail "$file with -E"
    done

    for file in $(tests_in diagnostics); do
        $cc --validate $file 2>&1 | sed 's/\x1b\[[0-9]*m//g' \
            | diff ${file%.c}.txt - || fail "$file"
    done

    # Compiling the same file again should give the same thing, apart from
    # __TIME__. -S writes next to the source, so this uses a copy.
    for file in $(tests_in portable); do
        cp $file $OUT/repeat.c
        for run in 1 2 3; do
            $cc -S $OUT/repeat.c \
                && sed 's/"..:..:.."/""/' $OUT/repeat.s | cksum
        done | uniq | wc -l | grep -qx 1 || fail "$file isn't always the same"
    done

    # The addresses and the messages about threads aren't always the same.
    if command -v gdb >/dev/null; then
        for option in "" --optimize; do
            $cc -g $option -o $OUT/debug tests/debug/debug.c \
                && gdb -q -nx -batch -x tests/debug/debug.gdb $OUT/debug 2>&1 \
                | grep -v -e libthread_db -e '^\[Inferior' \
                | diff tests/debug/debug.txt - || fail "debug.c with -g $option"
        done
    fi

    # A jump table can be anywhere in memory.
    cat > $OUT/table.c <<'END'
int choose(int n) {
    switch (n) {
    case 1: return 5;
    case 2: return 9;
    case 3: return 1;
    case 4: return 7;
    case 6: return 8;
    default: return 0;
    }
}
int main(void) {
    return choose(1) != 5 || choose(6) != 8 || choose(5) || choose(-1);
}
END
    $cc -c -o $OUT/table.o $OUT/table.c \
        && gcc -pie -Wl,-z,text -o $OUT/table $OUT/table.o && $OUT/table \
        || fail "a jump table with -pie"

    # A string can only initialise an array of the same kind of character.
    for decl in 'int a[] = "a"' 'char a[] = L"a"' 'unsigned a[] = L"a"' \
        'int a[1] = L"ab"' 'char *a = L"a"'; do
        echo "$decl;" > "$OUT/$decl.c"
        reject --validate "$OUT/$decl.c"
    done

    reject --target=unknown -S tests/portable/values.c

    # A failed link must be reported.
    echo 'int missing(void); int main(void) { return missing(); }' > $OUT/missing.c
    $cc -c -o $OUT/missing.o $OUT/missing.c || fail "missing.c didn't compile"
    reject -o $OUT/missing $OUT/missing.c
}

test_riscv64() {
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
    check_programs --optimize
    check_each_optimisation
    check_struct_args riscv64-linux-gnu-gcc
    reject $flags -g -S tests/portable/values.c
}

# test_build [<cargo option>...]
test_build() {
    local cc=target/$profile/asjcc
    echo "=== Build + test ${*:-without features} ==="
    cargo build --profile $cargo_profile "$@" 2>&1 || exit 1
    cargo test -q --lib "$@" 2>&1 || fail "cargo test $*"
    test_book
    test_x86_64
    test_riscv64
    CC=$cc scripts/test_purecap.sh || fail "the tests for purecap"
    echo
}

mkdir -p $OUT || exit 1

# A debug build is quicker to make, if there isn't a release build already.
profile=release cargo_profile=release
[ -f target/release/asjcc ] || profile=debug cargo_profile=dev

test_build
test_build --features simd

[ $nr_failed == 0 ] || { echo "$nr_failed failed"; exit 1; }
echo "All of them passed"
