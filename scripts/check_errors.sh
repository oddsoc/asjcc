# Runs a suite of tests, checking which mistakes in them are found, and then prints
# the results. The scripts for gcc.dg and Clang source this, once they've set DIR,
# TESTS, SUITE, PATTERN and JOBS, and have these functions:
#
#   download  gets the tests, which it puts in TESTS
#   choose    prints the names of the ones to run

RESULTS=$DIR/results.txt

if [ -z "$CC" ]; then
    cargo build -r || exit 1
    CC=target/release/asjcc
fi
CC=$(realpath "$(command -v "$CC")") || exit 1
export CC

check() {
    perl scripts/check_errors.pl "$1" || printf 'script-failed\t%s\t\t\n' "$1"
}
export -f check

# A limit of one byte stops programs which abort from being sent to a crash
# reporter, which takes seconds. A limit of zero doesn't.
prlimit --core=1:1 --pid $$ || exit 1

mkdir -p "$DIR" || exit 1
WORK=$(mktemp -d "$DIR/work.XXXXXX") || exit 1
export WORK
trap 'rm -rf "$WORK"' EXIT
set -o pipefail

[ -d "$TESTS" ] || download || exit 1

# A compiler doesn't have to support features which it says it doesn't have.
MISSING=
if [ "$OPTIONAL" != 1 ]; then
    for feature in VLA COMPLEX ATOMICS THREADS; do
        printf '#ifdef __STDC_NO_%s__\nmissing %s\n#endif\n' $feature $feature
    done >"$WORK/features.c"
    MISSING=$("$CC" -std=c17 -E "$WORK/features.c" \
        | sed -n 's/^missing //p' | paste -sd '|')
fi
export MISSING

choose | xargs -P "$JOBS" -I {} bash -c 'check "$1"' _ {} \
    | sort -t $'\t' -k 2,2 -k 3,3n >"$RESULTS" || exit 1
if [ ! -s "$RESULTS" ]; then
    echo "There are no tests to run"
    exit 1
fi

awk -F '\t' '
    $1 == "left-out" { left_out[$4]++; next }
    { count[$1]++ }
    $1 == "compiled" || $1 == "found" || $1 == "unclear-line" { next }
    { failed[$2]++ }
    failed[$2] <= 3 { print "FAILED: " $2 ($3 ? ":" $3 : "") " (" $1 ": " $4 ")" }
    END {
        for (name in failed) {
            tests++
            if (failed[name] > 3) printf "%6d  more in %s\n", failed[name] - 3, name
        }
        print "\nTests which were left out:"
        for (reason in left_out) printf "%6d  %s\n", left_out[reason], reason
        print "Results:"
        for (result in count) printf "%6d  %s\n", count[result], result
        printf "%6d  tests with something wrong\n", tests
        exit tests > 0
    }' "$RESULTS"
status=$?
echo "The results are in ${RESULTS#"$PWD/"}"
exit $status
