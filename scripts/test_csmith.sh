#!/bin/bash

# Compiles programs which Csmith makes up at random, and checks that they do the
# same as when they're compiled with gcc. Csmith is downloaded and built the first
# time, which needs cmake, curl, g++ and m4.
#
# Usage: scripts/test_csmith.sh [<number of programs> [<first seed>]]
#
# There are 60 programs unless a number is given, which takes about a minute. A
# seed always gives the same program, so give a different one to try others. These
# can be set too:
#
#   CC              the compiler to test, instead of a release build of asjcc
#   JOBS            how many programs to try at once
#   CSMITH_FLAGS    more options for Csmith, such as --packed-struct
#   CSMITH_VERSION  which release of Csmith to use
#
# Csmith mixes up pointers to different types, which gcc allows but C doesn't, so
# casts are added to the programs where gcc -pedantic-errors asks for them. After
# that they're standard C, apart from relying on things which C leaves to the
# compiler, such as the size of a long.
#
# Each program prints a checksum of its variables, which has to be the same with
# and without --optimize. Ones which gcc doesn't always agree with itself about, or
# which take too long, are left out. The ones which fail are kept.

cd "$(dirname "$0")/.." || exit 1

COUNT=${1:-60}
FIRST=${2:-1}
JOBS=${JOBS:-$(nproc)}
CSMITH_VERSION=${CSMITH_VERSION:-2.3.0}

DIR=$PWD/target/csmith
export CSMITH=$DIR/csmith-$CSMITH_VERSION
export FAILED=$DIR/failed
export RUNTIME=$CSMITH/include/csmith-$CSMITH_VERSION
export CSMITH_FLAGS
RESULTS=$DIR/results.txt

if [ -z "$CC" ]; then
    cargo build -r || exit 1
    CC=target/release/asjcc
fi
CC=$(realpath "$(command -v "$CC")") || exit 1
export CC

download() {
    local new=$DIR/new url=https://github.com/csmith-project/csmith/archive

    for tool in cmake curl g++ m4; do
        if ! command -v $tool >/dev/null; then
            echo "Building Csmith needs $tool"
            return 1
        fi
    done

    echo "Downloading and building Csmith $CSMITH_VERSION"
    rm -rf "$new"
    mkdir -p "$new/source" \
        && curl -sfL "$url/refs/tags/csmith-$CSMITH_VERSION.tar.gz" \
        | tar xz -C "$new/source" --strip-components=1 \
        && env -u CC cmake -S "$new/source" -B "$new/build" \
            -DCMAKE_BUILD_TYPE=Release -DCMAKE_POLICY_VERSION_MINIMUM=3.5 \
            -DCMAKE_INSTALL_PREFIX="$new/installed" >"$new/log.txt" 2>&1 \
        && cmake --build "$new/build" -j "$JOBS" --target install \
            >>"$new/log.txt" 2>&1 \
        && cp "$new/source/COPYING" "$new/installed" \
        && mv "$new/installed" "$CSMITH" \
        && rm -rf "$new"
}

read -r -d '' ADD_CASTS <<'PERL'
use strict;
use warnings;

use JSON::PP;

open my $output, "<", "gcc.txt" or die;
my $errors = do { local $/; decode_json(<$output>) };

my %casts;
for my $error (grep { $_->{kind} eq "error" } @$errors) {
    my $message = $error->{message};
    my $at = $error->{locations}[0]{caret};
    my $start = $error->{locations}[0]{start} // $at;

    if ($message =~ /^comparison of distinct pointer types/) {
        # The cast is for what's after the operator.
        $casts{$at->{line}}{$at->{"byte-column"} + 1} = 1;
    } elsif ($message =~ /^pointer targets in assignment .* in signedness/) {
        $casts{$at->{line}}{$at->{"byte-column"}} = 1;
    } elsif ($message =~ /^pointer targets in .* in signedness/) {
        $casts{$start->{line}}{$start->{"byte-column"} - 1} = 1;
    }
}
exit 1 if !%casts;

while (<>) {
    for my $column (sort { $b <=> $a } keys %{$casts{$.}}) {
        substr($_, $column, 0) = "(void *)";
    }
    print;
}
PERL
export ADD_CASTS

result() {
    printf '%s\t%s\t%s\n' "$1" "$seed" "$2"
}

fail() {
    cp test.c "$FAILED/$seed.c"
    result "$@"
}

# Prints what a program does, including how it ended.
run() {
    timeout "$1" "$2" 2>&1
    echo "exit status $?"
}

# Adds a cast wherever pointers to different types are mixed up. Adding one can
# lead to another being needed, so this takes a few attempts.
add_casts() {
    sed -i 's/transparent_crc_bytes *(/&(char *)/' test.c

    for _ in 1 2 3 4 5; do
        gcc -std=c17 -pedantic-errors -fsyntax-only "-I$RUNTIME" test.c \
            -fdiagnostics-format=json-stderr \
            >gcc.txt 2>&1 && return
        perl -i -e "$ADD_CASTS" test.c || return
    done
    return 1
}

# Tries the program for one seed, and prints a line with the result.
check() {
    local seed=$1 flags="-std=c17 -w -I$RUNTIME"
    local options="--no-packed-struct" expected actual status

    # Some have features which others don't, so that both kinds are tried.
    [ $((seed % 2)) = 0 ] && options="$options --float"
    [ $((seed % 3)) = 0 ] && options="$options --inline-function"

    mkdir "$WORK/$seed" && cd "$WORK/$seed" || return
    # This is where the compiler puts its own files.
    export TMPDIR=$PWD
    # shellcheck disable=SC2086
    if ! timeout 30 "$CSMITH/bin/csmith" --seed "$seed" $options \
        $CSMITH_FLAGS >test.c; then
        result left-out "Csmith failed"
        return
    fi
    if ! add_casts; then
        result left-out "not standard C"
        return
    fi

    # shellcheck disable=SC2086
    if ! gcc $flags -O0 -o gcc0 test.c -lm 2>gcc.txt \
        || ! gcc $flags -O2 -o gcc2 test.c -lm 2>gcc.txt; then
        result left-out "gcc failed"
        return
    fi
    expected=$(run 2 ./gcc0)
    case $expected in
        *"exit status 0") ;;
        *"exit status 124") result left-out "slow"; return ;;
        *) result left-out "crashes with gcc"; return ;;
    esac
    if [ "$(run 2 ./gcc2)" != "$expected" ]; then
        result left-out "gcc disagrees with itself"
        return
    fi

    for optimize in "" --optimize; do
        # shellcheck disable=SC2086
        timeout 60 "$CC" -std=c17 "-I$RUNTIME" $optimize -o test test.c -lm >errors.txt 2>&1
        status=$?
        if [ $status != 0 ]; then
            fail "not-compiled" "status $status $optimize: $(grep -m 1 -E \
                'error|panicked' errors.txt | tr -d '\t\033')"
            return
        fi
        actual=$(run 20 ./test)
        if [ "$actual" != "$expected" ]; then
            # It might only be that the program relies on undefined behaviour.
            # shellcheck disable=SC2086
            if ! gcc $flags -fsanitize=undefined,address \
                -fno-sanitize-recover=all -o checked test.c -lm 2>gcc.txt \
                || ! timeout 60 ./checked >checked.txt 2>&1; then
                result left-out "undefined"
            else
                fail wrong "$(echo "$actual" | tail -n 2 | paste -sd ' ') $optimize"
            fi
            return
        fi
    done
    result passed
}

check_and_clean() {
    (check "$1")
    rm -rf "${WORK:?}/$1"
}
export -f result fail run add_casts check check_and_clean

# A limit of one byte stops programs which abort from being sent to a crash
# reporter, which takes seconds. A limit of zero doesn't.
prlimit --core=1:1 --pid $$ || exit 1

mkdir -p "$DIR" || exit 1
WORK=$(mktemp -d "$DIR/work.XXXXXX") || exit 1
export WORK
trap 'rm -rf "$WORK"' EXIT
set -o pipefail

[ -d "$CSMITH" ] || download || exit 1
mkdir -p "$FAILED" || exit 1

seq "$FIRST" $((FIRST + COUNT - 1)) \
    | xargs -P "$JOBS" -I {} bash -c 'check_and_clean "$1"' _ {} \
    | sort -t $'\t' -k 2,2n >"$RESULTS" || exit 1

awk -F '\t' -v count="$COUNT" '
    $1 == "left-out" { left_out[$3]++; next }
    $1 == "passed" { passed++; next }
    { print "FAILED: seed " $2 " (" $1 ": " $3 ")"; failed++ }
    END {
        print "Programs which were left out:"
        for (reason in left_out) printf "%6d  %s\n", left_out[reason], reason
        print "Results:"
        printf "%6d  passed\n%6d  failed\n", passed, failed
        if (NR != count) print "Only " NR " of " count " programs were tried"
        exit failed > 0 || passed == 0 || NR != count
    }' "$RESULTS"
status=$?
echo "The results are in ${RESULTS#"$PWD/"}, and any programs which failed are in" \
    "${FAILED#"$PWD/"}"
exit $status
