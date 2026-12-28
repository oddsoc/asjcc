#!/bin/bash

# Runs the C17 parts of GCC's gcc.dg tests, which go through the standard one
# feature at a time. They are downloaded the first time.
#
# Usage: scripts/test_gcc_dg.sh [<pattern>]
#
# With a pattern, such as c11-align or cpp/, only tests with it in their names
# are run. These can be set too:
#
#   CC           the compiler to test, instead of a release build of asjcc
#   JOBS         how many tests to run at once
#   GCC_VERSION  which release of GCC to take the tests from
#   OPTIONAL     set this to 1 to include features which the compiler says it
#                doesn't have
#
# What should happen is decided by gcc -std=c17 -pedantic-errors, and not by the
# comments in the tests, as many of them are for another version of C.
#
# The lines which gcc has errors for are removed from a test, and what's left has
# to compile, and to run if it's meant to. Then each of those lines is put back
# on its own, and the compiler has to have an error for it. What the error says
# isn't checked.

cd "$(dirname "$0")/.." || exit 1

export PATTERN=$1 SUITE=gcc
JOBS=${JOBS:-$(nproc)}
GCC_VERSION=${GCC_VERSION:-15.2.0}

DIR=$PWD/target/gcc-dg
export TESTS=$DIR/gcc-$GCC_VERSION/gcc/testsuite/gcc.dg

download() {
    local new=$DIR/gcc.new

    echo "Downloading the tests from GCC $GCC_VERSION"
    rm -rf "$new"
    git init -q "$new" \
        && git -C "$new" sparse-checkout set --no-cone /COPYING \
            '/gcc/testsuite/gcc.dg/*.c' '/gcc/testsuite/gcc.dg/*.h' \
            '!/gcc/testsuite/gcc.dg/*/' /gcc/testsuite/gcc.dg/atomic/ \
            /gcc/testsuite/gcc.dg/cpp/ \
        && git -C "$new" remote add origin \
            https://github.com/gcc-mirror/gcc.git \
        && git -C "$new" fetch -q --depth 1 --filter=blob:none origin \
            "refs/tags/releases/gcc-$GCC_VERSION" \
        && git -C "$new" -c advice.detachedHead=false checkout -q FETCH_HEAD \
        && mv "$new" "$DIR/gcc-$GCC_VERSION"
}

# Prints the names of the tests for C99, C11 and C17.
choose() {
    (cd "$TESTS" && find . -name '*.c' | sed 's|^\./||' | sort) | perl -ne '
        chomp;
        next if index($_, $ENV{PATTERN}) < 0;
        open my $file, "<", "$ENV{TESTS}/$_" or next;
        my $text = do { local $/; <$file> };
        print "$_\n" if m{(^|/)c(99|11|17|18)-}
            || $text =~ /dg-options[^\n]*-std=(c99|c11|c1[78]|iso9899:(1999|199x|2011|201[78]))\b/;
    '
}

. scripts/check_errors.sh
