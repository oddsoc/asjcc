#!/bin/bash

# Runs the tests from Writing a C Compiler, with and without the simd feature.
#
# Usage: scripts/book.sh [<chapter> [<stage>]]
#
# With a stage, only the tests for that chapter and stage are run, and then all of
# the ones for the chapters which are finished. If CC is set then only that compiler
# is tested. The stage can't be parse, as asjcc's --parse does the checks which the
# book leaves for validate.
#
# test_compiler has to be in the PATH, and comes from
# https://github.com/nlsandler/writing-a-c-compiler-tests

source "$(dirname "$0")/common.sh"

LATEST=20
CHAPTER=${1:-$LATEST}
STAGE=$2

if ! command -v test_compiler >/dev/null; then
    echo "test_compiler isn't installed, which $0 explains" >&2
    exit 1
fi

# The tests have an option for each stage, but --parse does what they want from
# --validate.
if [ "$STAGE" == parse ]; then
    echo "There's no option which only parses. The validate stage does that too" >&2
    exit 1
fi

test_book() {
    local cc=$1
    if [ "$STAGE" == "" ]; then
        echo "Testing $cc against all tests <= chapter $CHAPTER"
        test_compiler $cc --chapter $CHAPTER --extra-credit || fail "the book's tests"
    else
        echo "Testing $cc against chapter $CHAPTER up to $STAGE stage"
        printf '#!/bin/bash\nexec "%s" "${@/#--validate/--parse}"\n' \
            "$(realpath "$cc")" >target/book_cc && chmod +x target/book_cc || exit 1
        test_compiler target/book_cc --chapter $CHAPTER --stage $STAGE --extra-credit \
            --latest-only || fail "the book's tests for chapter $CHAPTER"
        echo
        echo "Testing $cc against all tests <= chapter $LATEST"
        test_compiler $cc --chapter $LATEST --extra-credit || fail "the book's tests"
    fi
    echo
}

if [ -n "$CC" ]; then
    test_book "$CC"
else
    echo "=== Without features ==="
    build
    test_book $cc
    echo "=== With the simd feature ==="
    build --features simd
    test_book $cc
fi

[ $nr_failed == 0 ] || { echo "$nr_failed failed"; exit 1; }
echo "All of them passed"
