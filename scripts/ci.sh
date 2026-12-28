#!/bin/bash

# Runs all of the checks and tests, and says which of them failed.
#
# Usage: scripts/ci.sh [<step>...]
#
# Everything is run unless some steps are named:
#
#   format           cargo fmt
#   lint             cargo clippy, where any warning is a failure
#   test             scripts/test.sh, which has the unit tests and asjcc's own
#   book             scripts/book.sh
#   torture          scripts/test_torture.sh
#   gcc_dg           scripts/test_gcc_dg.sh
#   clang            scripts/test_clang.sh
#   csmith           scripts/test_csmith.sh
#   sqlite           scripts/bench_sqlite.sh, only checking the results
#   cheribsd         scripts/test_cheribsd.sh
#   cheribsd_sqlite  scripts/test_cheribsd_sqlite.sh
#
# The last two are skipped if what they need isn't set, which the scripts explain.
# What each step prints goes in target/ci/<step>.log. CSMITH_COUNT and CSMITH_SEED
# say which programs to try with Csmith.
#
# scripts/docker.sh scripts/ci.sh runs this with everything other than the tools for
# CHERI installed.

source "$(dirname "$0")/common.sh"

STEPS="format lint test book torture gcc_dg clang csmith sqlite cheribsd
    cheribsd_sqlite"
LOGS=$PWD/target/ci

for step in "$@"; do
    if [[ " $(echo $STEPS) " != *" $step "* ]]; then
        echo "There's no step called $step. These are the ones there are:" $STEPS >&2
        exit 1
    fi
done
CHOSEN=" $(echo ${*:-$STEPS}) "

# The scripts use their own release builds, unless they're given this one.
unset CC
rm -rf "$LOGS"
mkdir -p "$LOGS" || exit 1

# Stops everything if this is interrupted.
trap 'trap - INT TERM; kill 0' INT TERM

report() {
    printf '%-16s %-8s %s\n' "$1" "$2" "$3"
}

# Prints why a step can't be run, if it can't be.
missing() {
    case $1 in
        cheribsd | cheribsd_sqlite)
            [ -n "$CHERIBSD" ] && [ -n "$OPENSBI" ] \
                || echo "CHERIBSD and OPENSBI aren't set"
            ;;&
        cheribsd_sqlite) [ -n "$SQLITE" ] || echo "SQLITE isn't set" ;;
    esac
}

command_for() {
    case $1 in
        format) cargo fmt --check ;;
        lint) cargo clippy --release --all-targets -- -D warnings ;;
        test) scripts/test.sh ;;
        # This tries more than one build.
        book) env -u CC scripts/book.sh ;;
        csmith) scripts/test_csmith.sh "${CSMITH_COUNT:-60}" "${CSMITH_SEED:-1}" ;;
        sqlite) RUNS=1 scripts/bench_sqlite.sh "$CC" ;;
        *) "scripts/test_$1.sh" ;;
    esac
}

# Runs steps one after another, other than any which weren't chosen.
run() {
    local step log reason start result
    for step in "$@"; do
        [[ $CHOSEN == *" $step "* ]] || continue
        log=$LOGS/$step.log
        reason=$(missing "$step" | paste -sd ';')
        if [ -n "$reason" ]; then
            report "$step" skipped "$reason"
            continue
        fi

        start=$SECONDS
        if command_for "$step" >"$log" 2>&1 </dev/null; then
            result=passed
        else
            result=FAILED
            touch "$LOGS/failed"
        fi
        report "$step" $result "$((SECONDS - start))s"
        # Parts of the tests are left out without some tools.
        grep -h '^Not testing' "$log" | sort -u | sed 's/^/    /'
        [ $result == passed ] || grep -h 'FAILED' "$log" | head -n 20 | sed 's/^/    /'
    done
}

run format lint

echo "Building asjcc"
cargo build -r >"$LOGS/build.log" 2>&1 || { cat "$LOGS/build.log"; exit 1; }
# The tests build it again with other features, while the rest are using this.
cp target/release/asjcc "$LOGS/asjcc" || exit 1
export CC=$LOGS/asjcc

# The first of these mostly use one processor each, and the others all of the ones
# they're given.
run test book cheribsd cheribsd_sqlite &
if [ -z "$JOBS" ]; then
    JOBS=$(nproc)
    [ "$JOBS" -gt 1 ] && JOBS=$((JOBS - 1))
fi
export JOBS
run torture gcc_dg clang csmith sqlite &
wait

if [ -e "$LOGS/failed" ]; then
    echo "Some of them failed. What they printed is in target/ci"
    exit 1
fi
echo "Nothing failed"
