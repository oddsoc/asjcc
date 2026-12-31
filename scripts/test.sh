#!/bin/bash

# Runs asjcc's own tests, with and without the simd feature.
#
# Usage: scripts/test.sh
#
# RISCV64_FLAGS can have more options for riscv64, such as where the headers are.
#
# tests/portable       work for every target, even without an operating system
# tests/hosted         need a whole C library
# tests/c23            need -std=c23
# tests/preprocessor   need PREPROCESSOR_FLAGS, and are tried with -E too
# tests/diagnostics    are only validated, and have what that prints in a .txt
# tests/debug          is run with GDB
# tests/shared         has a program and a shared library for it
# tests/purecap        are for CHERI, and run by scripts/test_purecap.sh
# tests/cheribsd       are run by scripts/test_cheribsd.sh
#
# A test which is run returns the number of the check which failed, or 0.

source "$(dirname "$0")/common.sh"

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
    for option in --use-maths-instructions --inline-functions \
        --inline-longer-functions --rotate-loops --fold-constants \
        --simplify-arithmetic --expand-copies \
        --eliminate-unreachable-code --split-structs \
        --eliminate-common-subexpressions \
        --propagate-copies --follow-known-branches --move-loop-invariants \
        --keep-running-totals --eliminate-dead-stores --step-addresses \
        --combine-range-checks --use-conditional-moves --use-tail-calls --reorder-blocks \
        --shorten-instructions --omit-frame-pointer --reuse-reloads \
        --load-whole-registers --free-frame-pointer --make-constants \
        --clear-with-memset --share-addresses --share-loads; do
        check tests/portable/values.c $option
    done
}

# Checks which functions a file has after optimising it, and what it still calls:
# check_functions <option> <functions and calls>
check_functions() {
    local found
    cat > $OUT/functions.c <<'END'
extern int other(int x);
static int unused(int x) { return x; }
static int uses_unused(int x) { return unused(x); }
static int half(int x) { return x / 2; }
__attribute__((noinline)) static int kept(int x) { return x; }
static int also_kept(int) __attribute__((__noinline__));
static int also_kept(int x) { return x; }
int third(int x) { return x / 3; }
inline int only_inline(int x) { return x + 1; }
inline int too_long(int x) {
    x = other(x + 1) * other(x + 2) * other(x + 3) * other(x + 4);
    x = other(x + 5) * other(x + 6) * other(x + 7) * other(x + 8);
    x = other(x + 9) * other(x + 10) * other(x + 11) * other(x + 12);
    x = other(x + 13) * other(x + 14) * other(x + 15) * other(x + 16);
    x = other(x + 17) * other(x + 18) * other(x + 19) * other(x + 20);
    return x;
}
int main(void) {
    return half(2) + half(4) + third(3) + only_inline(1) + too_long(1)
        + kept(1) + also_kept(1);
}
END
    $cc $1 -S $OUT/functions.c || fail "functions.c with $1"
    found=$(sed -nE 's/^([a-z_]+):.*/\1:/p; s/^\tcall +//p' $OUT/functions.s)
    [ "$(echo $found)" == "$2" ] || fail "functions.c with $1 has $(echo $found)"
}

# Structs have to be passed in the same way as they are by another compiler.
check_struct_args() {
    local other_cc=$1 option ours theirs
    for option in "" -O2; do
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

# A shared library has to work with a program made by either compiler, and the
# program's versions of what they both have should be used.
check_shared_library() {
    local option lib_cc main_cc
    local lib=$PWD/$OUT/libshared.so
    for option in "" -O2 "-g -O2"; do
        for lib_cc in $cc gcc; do
            for main_cc in "$cc" "$cc -pie" "gcc -no-pie" "gcc -fPIE -pie"; do
                [ "$lib_cc ${main_cc%% *}" == "gcc gcc" ] && continue
                $lib_cc $option -fPIC -shared -o $lib tests/shared/shared_other.c \
                    && $main_cc $option -c -o $OUT/shared.o tests/shared/shared.c \
                    && gcc $([[ $main_cc == *" -pie" ]] && echo -pie || echo -no-pie) \
                        -Wl,-z,text -o $OUT/shared $OUT/shared.o $lib -lm \
                    && $OUT/shared \
                    || fail "shared.c with $option, $lib_cc and $main_cc ($?)"
            done
        done
    done
    # It can also be loaded once the program has started.
    $cc -shared -o $lib tests/shared/shared_other.c -lm \
        && $cc -DLOAD="\"$lib\"" -o $OUT/load tests/shared/shared.c -ldl \
        && $OUT/load || fail "shared.c with dlopen ($?)"
}

# Checks what a debugger shows. The program is started by the emulator if there is
# one, which GDB then connects to: check_debug <gdb>
check_debug() {
    local gdb=$1 option socket=$OUT/debug.socket commands=tests/debug/debug.gdb
    if ! command -v $gdb >/dev/null; then
        echo "Not testing -g with $flags, as it needs $gdb"
        return
    fi

    if [ -n "$emulator" ]; then
        # What the program prints would come at a different point.
        commands=$OUT/debug.gdb
        sed "s#^run\$#set sysroot $QEMU_LD_PREFIX\ntarget remote $socket\ncontinue#" \
            tests/debug/debug.gdb > $commands
    fi
    for option in "" -O2; do
        $cc $flags -g $option -o $OUT/debug tests/debug/debug.c \
            || { fail "debug.c with $flags -g $option"; continue; }
        if [ -n "$emulator" ]; then
            rm -f $socket
            timeout 60 $emulator -g $socket $OUT/debug >/dev/null &
            while [ ! -S $socket ] && kill -0 $! 2>/dev/null; do sleep 0.1; done
        fi
        # The addresses and the messages about threads aren't always the same.
        timeout 60 $gdb -q -nx -batch -x $commands $OUT/debug 2>&1 \
            | grep -v -e libthread_db -e '^\[Inferior' -e '^?? () from' \
            | diff <(expected_debug) - || fail "debug.c with $flags -g $option"
        [ -z "$emulator" ] || wait $!
    done
}

# What GDB should print, without what the program does if that's kept apart.
expected_debug() {
    if [ -n "$emulator" ]; then
        grep -v '^308 ' tests/debug/debug.txt
    else
        cat tests/debug/debug.txt
    fi
}

test_x86_64() {
    local flags= emulator= option file decl

    # Being able to debug a program shouldn't change what it does.
    check_programs
    check_programs -O1
    check_programs -O2
    check_programs -g
    check_programs -g -O2
    check_programs -pie
    check_programs -pie -O2
    check_struct_args gcc
    check_shared_library

    check_each_optimisation
    check_functions --inline-functions "kept: also_kept: \
third: main: too_long kept also_kept"
    check_functions "-g --inline-functions" "unused: uses_unused: unused half: \
kept: also_kept: third: main: half half third only_inline too_long kept also_kept"

    # Naming the default target shouldn't change anything.
    check tests/portable/values.c --target=x86_64-linux-gnu

    # What -E writes should compile to the same thing.
    for file in $(tests_in preprocessor) tests/portable/packing.c; do
        $cc -E $PREPROCESSOR_FLAGS -o $OUT/$(basename $file) $file \
            && check $OUT/$(basename $file) || fail "$file with -E"
    done

    for file in $(tests_in diagnostics); do
        $cc --parse $file 2>&1 | sed 's/\x1b\[[0-9]*m//g' \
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

    check_debug gdb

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
        reject --parse "$OUT/$decl.c"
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
    check_programs -O2
    check_programs -g
    check_programs -g -O2
    check_each_optimisation
    check_struct_args riscv64-linux-gnu-gcc
    check_debug gdb-multiarch
    reject $flags -fPIC -S tests/portable/values.c
}

# test_build [<cargo option>...]
test_build() {
    local cc
    echo "=== Build + test ${*:-without features} ==="
    build "$@"
    cargo test -q --lib "$@" 2>&1 || fail "cargo test $*"
    test_x86_64
    test_riscv64
    CC=$cc scripts/test_purecap.sh || fail "the tests for purecap"
    echo
}

# Cargo would use this for the C in what asjcc's tests depend on.
unset CC

mkdir -p $OUT || exit 1

test_build
test_build --features simd

[ $nr_failed == 0 ] || { echo "$nr_failed failed"; exit 1; }
echo "All of them passed"
