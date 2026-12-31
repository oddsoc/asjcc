#!/bin/bash

# Runs asjcc's tests where every pointer is a CHERI capability, on an emulator with
# no operating system. tests/purecap/bare has what they need instead of one.
#
# This needs the versions of clang, lld and QEMU which are for CHERI's RVY
# extension, and does nothing without them. These can be set:
#
#   CC            the compiler to test, instead of a release build of asjcc
#   PURECAP_LIBS  the functions for long doubles and complex numbers, which some of the
#                 tests need

source "$(dirname "$0")/common.sh"

BARE=tests/purecap/bare
OUT=target/purecap
ASSEMBLE="clang --target=riscv64-none-elf -march=rv64y0p910mafdc
    -menable-experimental-extensions -mabi=l64pc128d -c"

if ! command -v qemu-system-riscv64y >/dev/null \
    || ! $ASSEMBLE -x assembler /dev/null -o /dev/null 2>/dev/null; then
    echo "Not testing purecap, as it needs qemu-system-riscv64y and its clang"
    exit
fi

# Compiles, links and runs a test: run <file> [<option>...]
run() {
    local test=$1 file objects=()
    shift
    for file in $BARE/libc.c $(files_of $test); do
        objects+=("$OUT/$(basename $file .c).o")
        $CC --target=riscv64y-none-elf "$@" -I$BARE/include -c \
            -o ${objects[-1]} $file || return
    done
    ld.lld -T $BARE/link.ld -o $OUT/program $OUT/start.o "${objects[@]}" \
        $PURECAP_LIBS || return
    timeout 60 qemu-system-riscv64y -machine virt -bios none -display none \
        -monitor none -serial stdio -kernel $OUT/program </dev/null
}

# check <what it should return> <file> [<option>...]
check() {
    local expected=$1 status
    shift
    run "$@"
    status=$?
    [ $status == $expected ] || fail "$* returned $status instead of $expected"
}

choose_compiler
echo "Testing $CC for purecap"
mkdir -p $OUT
$ASSEMBLE -o $OUT/start.o $BARE/start.S || exit 1

files="$(tests_in purecap) $(tests_in portable)"
if [ "$PURECAP_LIBS" != "" ]; then
    files+=" $(ls tests/hosted/{conditions,addressing,own_headers,struct_args}.c)"
    files+=" tests/hosted/complex_numbers.c"
fi

for option in "" -O2 -g "-g -O2"; do
    for file in $files; do
        check 0 $file $option
    done

    # Each of these is a different way of going outside something. What's
    # returned says whether it was found by running, loading or storing.
    for case in {0..20}; do
        case $case in
            0) expected=0 ;;
            17) expected=96 ;;
            2 | 4 | 11 | 16 | 18) expected=98 ;;
            *) expected=97 ;;
        esac
        check $expected tests/purecap/traps/traps.c $option -DCASE=$case
    done
done

[ $nr_failed == 0 ]
