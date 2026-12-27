#!/bin/bash

# Runs orc's tests on CheriBSD, where every pointer is a capability.
#
# Usage: CHERIBSD=<dir> OPENSBI=<file> scripts/test_cheribsd.sh
#
# CHERIBSD is where CheriBSD was installed for riscv64y-purecap, with its headers,
# libraries and kernel. OPENSBI is the firmware for it. These can be set too:
#
#   CC       the compiler to test, instead of a release build of orc
#   MAKEFS   CheriBSD's makefs, if it isn't in the PATH
#   TIMEOUT  how many seconds to wait for all of the tests
#
# The versions of clang, lld and QEMU for CHERI's RVY extension have to be in the
# PATH. The tests are put on a disk which only has what's needed to run them, and
# CheriBSD is started from that, so nothing else is changed.

cd "$(dirname "$0")/.." || exit 1

TIMEOUT=${TIMEOUT:-900}
MAKEFS=${MAKEFS:-makefs}
DIR=$PWD/target/cheribsd
ROOT=$DIR/root

if [ ! -f "$CHERIBSD/boot/kernel/kernel" ] || [ ! -f "$OPENSBI" ]; then
    echo "CHERIBSD and OPENSBI have to be set, which $0 explains" >&2
    exit 1
fi
for tool in "$MAKEFS" clang ld.lld qemu-system-riscv64y; do
    if ! command -v "$tool" >/dev/null; then
        echo "$tool isn't installed" >&2
        exit 1
    fi
done

if [ -z "$CC" ]; then
    cargo build -r || exit 1
    CC=target/release/orc
fi

rm -rf "$DIR"
mkdir -p "$ROOT"/{bin,dev,etc,lib,libexec,root,sbin,tests,tmp,usr/lib}
cp "$CHERIBSD"/bin/sh "$ROOT/bin"
cp "$CHERIBSD"/sbin/{init,mount,reboot} "$ROOT/sbin"
cp "$CHERIBSD"/libexec/ld-elf*.so.1 "$ROOT/libexec"
cp "$CHERIBSD"/lib/lib{c,m,sys,thr,edit,tinfow,ncursesw,util,xo,gcc_s}.so.* \
    "$ROOT/lib" 2>/dev/null
ln -s reboot "$ROOT/sbin/halt"

expected=$DIR/expected.txt
nr_failed=0

fail() {
    echo "FAILED: $*"
    nr_failed=$((nr_failed + 1))
}

# add <name> <what it should return> [<option>...] <file>...
add() {
    local name=$1 status=$2 option
    shift 2
    for option in "" --optimize; do
        if $CC --target=riscv64y-unknown-freebsd --sysroot="$CHERIBSD" $option \
            -o "$ROOT/tests/$name$option" "$@"; then
            echo "$name$option $status" >> "$expected"
        else
            fail "$name $option didn't compile"
        fi
    done
}

for file in tests/cheribsd/*.c tests/purecap/{capabilities,builtins,intcaps}.c; do
    add "$(basename "$file" .c)" 0 "$file" tests/cheribsd/lib/pointers.c \
        -lpthread
done
for name in int_literals unary_plus comma for_decls const_exprs enums \
    declarators typedefs qualifiers function_pointers address_consts \
    redeclarations shorts floats variadic_calls variadic_defs bit_fields \
    anonymous_members flexible_arrays array_params attributes bools offsets \
    atomics string_labels struct_cycles long_doubles fp_literals designators \
    switches conditions addressing predefined_macros own_headers packing \
    own_bool block_functions compound_literals static_asserts \
    generic_selections long_longs alignments values old_style_functions \
    hex_floats incomplete_types wide_strings noreturn; do
    add $name 0 tests/$name.c
done
add headers 0 tests/headers.c -lpthread
add thread_locals 0 tests/thread_locals.c tests/thread_locals_other.c -lpthread
add struct_args 0 tests/struct_args.c tests/struct_args_other.c
# type_generic_maths isn't here, as sqrtl in CheriBSD's libm can leave the rounding
# mode as something invalid, which stops whatever next uses it. That's because
# feholdexcept in its <fenv.h> for RISC-V doesn't save anything.

# Each of these is a different way of going outside something, which has to stop
# the program with SIGPROT. The first doesn't.
for case in {0..20}; do
    [ $case == 0 ] && status=0 || status=$((128 + 34))
    add traps$case $status -DCASE=$case tests/purecap/traps.c
done

cat > "$ROOT/etc/rc" <<'RC'
/sbin/mount -u -o rw /
ulimit -c 0
export HOME=/root PATH=/bin:/sbin
cd /tests
for name in *; do
    ./$name > /dev/null 2>&1 < /dev/null
    echo "RESULT $name $?"
done
/sbin/halt -p
RC
echo '/dev/vtbd0 / ufs rw 1 1' > "$ROOT/etc/fstab"
echo 'root::0:0::0:0:root:/root:/bin/sh' > "$ROOT/etc/master.passwd"

$MAKEFS -t ffs -o version=2 -b 20% -f 1000 -B le "$DIR/root.img" "$ROOT" \
    > "$DIR/makefs.log" 2>&1 || { cat "$DIR/makefs.log"; exit 1; }

echo "Running $(wc -l < "$expected") tests on CheriBSD"
timeout "$TIMEOUT" qemu-system-riscv64y -M virt -cpu rv64,Svyrg=true,Zylg=true \
    -m 2048 -nographic -bios "$OPENSBI" \
    -kernel "$CHERIBSD/boot/kernel/kernel" \
    -drive if=none,file="$DIR/root.img",id=drv,format=raw \
    -device virtio-blk-device,drive=drv -no-reboot \
    < /dev/null > "$DIR/console.log" 2>&1

results=$DIR/results.txt
tr -d '\r' < "$DIR/console.log" | sed -n 's/.*RESULT //p' > "$results"
while read -r name status; do
    found=$(sed -n "s/^$name //p" "$results")
    [ "$found" == "$status" ] \
        || fail "$name returned ${found:-nothing} instead of $status"
done < "$expected"

if [ $nr_failed != 0 ]; then
    echo "$nr_failed failed. The console is in $DIR/console.log"
    exit 1
fi
echo "All of them passed"
