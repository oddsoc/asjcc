#!/bin/bash

# Compiles SQLite with orc and runs some queries with it on CheriBSD, checking
# that they give the same results as when it's compiled with gcc for this machine.
#
# Usage: CHERIBSD=<dir> OPENSBI=<file> SQLITE=<dir> scripts/test_cheribsd_sqlite.sh
#
# SQLITE is where sqlite3.c and sqlite3.h are, such as contrib/sqlite3 in
# CheriBSD's source. The one in benches/data can't be used, as it was preprocessed
# for x86_64. The others are the same as for scripts/test_cheribsd.sh, which
# explains them and what has to be installed. gcc is needed too.
#
# CheriBSD is started twice at once, with and without --optimize, and each uses
# up to 1GB of memory. TIMEOUT is how many seconds to wait, 300 by default.

cd "$(dirname "$0")/.." || exit 1

TIMEOUT=${TIMEOUT:-300}
MAKEFS=${MAKEFS:-makefs}
DIR=$PWD/target/cheribsd_sqlite

if [ ! -f "$CHERIBSD/boot/kernel/kernel" ] || [ ! -f "$OPENSBI" ] \
    || [ ! -f "$SQLITE/sqlite3.c" ]; then
    echo "CHERIBSD, OPENSBI and SQLITE have to be set, which $0 explains" >&2
    exit 1
fi
for tool in "$MAKEFS" clang gcc ld.lld qemu-system-riscv64y; do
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
mkdir -p "$DIR" || exit 1

# SQLite aligns what it allocates to 8 bytes, but a capability has to be aligned
# to 16. Without this, creating an index stops with SIGBUS, with clang as well.
sed -E 's/^(# *define ROUND8P?\(x\)).*/\1 (((x)+15)\&~15)/
        s/^(# *define ROUNDDOWN8\(x\)).*/\1 ((x)\&~15)/' \
    "$SQLITE/sqlite3.c" > "$DIR/sqlite3.c"
for macro in ROUND8 ROUND8P ROUNDDOWN8; do
    if ! grep -qE "^# *define $macro\(x\) .*~15\)" "$DIR/sqlite3.c"; then
        echo "$macro wasn't found in $SQLITE/sqlite3.c" >&2
        exit 1
    fi
done

# There are fewer rows than in the benchmark, as QEMU is slow.
sed 's/i < 60000/i < 10000/' benches/sqlite.c > "$DIR/queries.c"

SOURCES=("$DIR/queries.c" "$DIR/sqlite3.c")
DEFINES=(-DSQLITE_THREADSAFE=1 -DHAVE_STDINT_H=1 -DHAVE_INTTYPES_H=1
    -DHAVE_USLEEP=1 -DHAVE_LOCALTIME_R=1 -DHAVE_GMTIME_R=1)

# run <name> [<option>...]
run() {
    local name=$1 status qemu
    local root=$DIR/$name/root console=$DIR/$name/console.log
    shift

    mkdir -p "$root"/{bin,dev,etc,lib,libexec,root,sbin,tmp}
    cp "$CHERIBSD"/bin/sh "$root/bin"
    cp "$CHERIBSD"/sbin/{init,mount} "$root/sbin"
    cp "$CHERIBSD"/libexec/ld-elf*.so.1 "$root/libexec"
    cp "$CHERIBSD"/lib/lib{c,m,sys,thr,edit,tinfow,ncursesw,util,xo,gcc_s}.so.* \
        "$root/lib" 2>/dev/null

    if ! $CC --target=riscv64y-unknown-freebsd --sysroot="$CHERIBSD" "$@" \
        "${DEFINES[@]}" -o "$root/bin/queries" "${SOURCES[@]}" -lm -lpthread
    then
        echo "FAILED: $name didn't compile"
        return 1
    fi

    # The disk is only read from once this has finished, so it doesn't matter
    # that CheriBSD is stopped without being shut down.
    cat > "$root/etc/rc" <<'RC'
/sbin/mount -u -o rw /
ulimit -c 0
export HOME=/root PATH=/bin:/sbin
cd /tmp
echo "BEGIN"
queries < /dev/null
echo "RESULT $?"
while :; do read -t 60 line < /dev/console; done
RC
    echo '/dev/vtbd0 / ufs rw 1 1' > "$root/etc/fstab"
    echo 'root::0:0::0:0:root:/root:/bin/sh' > "$root/etc/master.passwd"

    "$MAKEFS" -t ffs -o version=2 -b 40% -f 1000 -B le "$DIR/$name/root.img" \
        "$root" > "$DIR/$name/makefs.log" 2>&1 \
        || { cat "$DIR/$name/makefs.log"; return 1; }

    timeout "$TIMEOUT" qemu-system-riscv64y -M virt \
        -cpu rv64,Svyrg=true,Zylg=true -m 1024 -nographic -bios "$OPENSBI" \
        -kernel "$CHERIBSD/boot/kernel/kernel" \
        -drive if=none,file="$DIR/$name/root.img",id=drv,format=raw \
        -device virtio-blk-device,drive=drv -no-reboot \
        < /dev/null > "$console" 2>&1 &
    qemu=$!
    while kill -0 $qemu 2>/dev/null && ! grep -q '^RESULT [0-9]' "$console"; do
        sleep 1
    done
    kill $qemu 2>/dev/null
    wait $qemu 2>/dev/null

    status=$(tr -d '\r' < "$console" | sed -n 's/^RESULT //p')
    tr -d '\r' < "$console" | sed '1,/^BEGIN$/d; /^RESULT /,$d' \
        > "$DIR/$name/results.txt"
    if [ "$status" != 0 ]; then
        echo "FAILED: $name returned ${status:-nothing} instead of 0." \
            "The console is in $console"
        return 1
    fi
    if ! diff "$DIR/expected.txt" "$DIR/$name/results.txt" \
        > "$DIR/$name/results.diff"; then
        echo "FAILED: $name gave different results, which are in" \
            "$DIR/$name/results.diff"
        return 1
    fi
}

gcc -w "${DEFINES[@]}" -o "$DIR/expected" "${SOURCES[@]}" -lm \
    && "$DIR/expected" > "$DIR/expected.txt" || exit 1

echo "Running SQLite on CheriBSD"
run unoptimised &
unoptimised=$!
run optimised --optimize &
optimised=$!

failed=0
wait $unoptimised || failed=1
wait $optimised || failed=1
[ $failed == 0 ] && echo "All of the results are the same"
exit $failed
