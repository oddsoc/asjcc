#!/bin/bash

# Compiles SQLite with asjcc and runs some queries with it on CheriBSD, checking
# that they give the same results as when it's compiled with gcc for this machine.
#
# Usage: CHERIBSD=<dir> OPENSBI=<file> SQLITE=<dir> scripts/test_cheribsd_sqlite.sh
#
# SQLITE is where sqlite3.c and sqlite3.h are, such as contrib/sqlite3 in
# CheriBSD's source. The one in benches/data can't be used, as it was preprocessed
# for x86_64. scripts/cheribsd.sh explains the others, and what has to be
# installed. gcc is needed too.
#
# CheriBSD is started twice at once, with and without --optimize, and each uses
# up to 1GB of memory. TIMEOUT is 300 seconds by default.

TIMEOUT=${TIMEOUT:-300}
source "$(dirname "$0")/cheribsd.sh"

if [ ! -f "$SQLITE/sqlite3.c" ]; then
    echo "SQLITE has to be set, which $0 explains" >&2
    exit 1
fi

DIR=$PWD/target/cheribsd_sqlite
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
    local dir=$DIR/$name
    local console=$dir/console.log
    shift

    make_root "$dir"
    if ! compile "$@" "${DEFINES[@]}" -o "$dir/root/bin/queries" "${SOURCES[@]}" \
        -lm -lpthread; then
        echo "FAILED: $name didn't compile"
        return 1
    fi

    # The disk is only read from once this has finished, so it doesn't matter
    # that CheriBSD is stopped without being shut down.
    make_disk "$dir" <<'RC' || return 1
cd /tmp
echo "BEGIN"
queries < /dev/null
echo "RESULT $?"
while :; do read -t 60 line < /dev/console; done
RC

    start_cheribsd "$dir" 1024 &
    qemu=$!
    while kill -0 $qemu 2>/dev/null \
        && ! grep -qs '^RESULT [0-9]' "$console"; do
        sleep 1
    done
    kill $qemu 2>/dev/null
    wait $qemu 2>/dev/null

    status=$(tr -d '\r' < "$console" | sed -n 's/^RESULT //p')
    tr -d '\r' < "$console" | sed '1,/^BEGIN$/d; /^RESULT /,$d' \
        > "$dir/results.txt"
    if [ "$status" != 0 ]; then
        echo "FAILED: $name returned ${status:-nothing} instead of 0." \
            "The console is in $console"
        return 1
    fi
    if ! diff "$DIR/expected.txt" "$dir/results.txt" > "$dir/results.diff"; then
        echo "FAILED: $name gave different results, which are in $dir/results.diff"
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
