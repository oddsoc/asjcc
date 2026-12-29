#!/bin/bash

# Compiles SQLite and runs some queries with it, checking that they give the
# same results as when it's compiled with gcc. The best time of several runs is
# shown, in seconds.
#
# Usage: scripts/bench_sqlite.sh [<compiler> ...]
#
# This tests a release build if no compilers are given. Give more than one to
# compare them. RUNS is how many times to run each, which is 3 by default.
#
# gcc -O2 takes a while, so what gcc compiles is kept for next time.

cd "$(dirname "$0")/.." || exit 1

RUNS=${RUNS:-3}
DIR=target/sqlite
SOURCE=$DIR/sqlite3.c
TIMEFORMAT=%U
failed=0

if [ $# -eq 0 ]; then
    cargo build -r || exit 1
    set -- target/release/asjcc
fi

mkdir -p $DIR || exit 1

# The source has already been preprocessed, so has parts of the system headers
# in it which asjcc doesn't support. SQLite doesn't need any of these.
prepare_source() {
    gcc -fpreprocessed -E -P benches/data/sqlite3.c | perl -0777 -pe '
        s/__asm__\s*\((?:\s*"[^"]*")+\s*\)//g;
        s/[^;{}]*\b(?:__int128|__float128|_Float\d+x?|_Complex)\b[^;{}]*;//g;
        s/__attribute__\s*\(\(\s*__mode__\s*\(\w+\)\s*\)\)//g;
        s/__sync_synchronize\(\)/(void)0/g;
        s/\bdls_serpath\[0\]/dls_serpath[1]/g;
    '
}

# Prints the shortest time which a command takes.
best_time() {
    local output=$1
    shift
    for ((run = 0; run < RUNS; run++)); do
        { time "$@" >"$output" 2>"$output.errors"; } 2>&1 \
            || { cat "$output.errors" >&2; return 1; }
    done | sort -n | head -1
    return "${PIPESTATUS[0]}"
}

# Compiles SQLite, saving how long it took.
compile() {
    local program=$DIR/$1
    shift

    rm -f "$program.time"
    best_time "$program.log" "$@" -c -o "$program.o" $SOURCE \
        >"$program.time.new" && mv "$program.time.new" "$program.time"
}

# Does the same with gcc, if anything has changed since the last time.
compile_reference() {
    local program=$DIR/$1

    if [ ! -s "$program.time" ] || [ $SOURCE -nt "$program.time" ] \
        || [ $DIR/gcc.version -nt "$program.time" ]; then
        RUNS=1 compile "$1" gcc -w "$2"
    fi
}

# Replaces a file with another if they're different.
update() {
    if cmp -s "$1" "$2"; then
        rm "$1"
    else
        mv "$1" "$2"
    fi
}

# Runs what was compiled, and prints a line of the results.
measure() {
    local name=$1 run_time size result
    local program=$DIR/$2

    if [ ! -s "$program.time" ]; then
        echo "FAILED: $name didn't compile"
        return 1
    fi
    gcc -no-pie -o "$program" benches/sqlite.c "$program.o" -lm || return 1
    if ! run_time=$(best_time "$program.txt" "$program"); then
        echo "FAILED: $name didn't run"
        return 1
    fi

    size=$(size "$program.o" | awk 'NR == 2 { print $1 }')
    result=same
    cmp -s "$program.txt" $DIR/gcc-O0.txt || result=DIFFERENT
    printf '%-40s %8s %9s %8s  %s\n' \
        "$name" "$(<"$program.time")" "$size" "$run_time" $result
    [ $result == same ]
}

set -o pipefail
prepare_source >$SOURCE.new && update $SOURCE.new $SOURCE || exit 1
gcc --version >$DIR/gcc.version.new || exit 1
update $DIR/gcc.version.new $DIR/gcc.version

printf '%-40s %8s %9s %8s  %s\n' compiler compile size run results
for level in -O0 -O2; do
    compile_reference gcc$level $level
    measure "gcc $level" gcc$level || exit 1
done

idx=0
for cc in "$@"; do
    idx=$((idx + 1))
    compile "asjcc$idx" "$cc"
    measure "$cc" "asjcc$idx" || failed=1
    for level in -O1 -O2; do
        compile "asjcc$idx$level" "$cc" $level
        measure "$cc $level" "asjcc$idx$level" || failed=1
    done
done

exit $failed
