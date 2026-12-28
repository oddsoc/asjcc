#!/bin/bash

# Runs the C17 parts of Clang's tests, which include one for each defect report and
# for most of the papers which changed C. They are downloaded the first time.
#
# Usage: scripts/test_clang.sh [<pattern>]
#
# With a pattern, such as C/drs or Sema/array, only tests with it in their names are
# run. These can be set too:
#
#   CC            the compiler to test, instead of a release build of asjcc
#   JOBS          how many tests to run at once
#   LLVM_VERSION  which release of LLVM to take the tests from
#   OPTIONAL      set this to 1 to include features which the compiler says it
#                 doesn't have
#
# These work in the same way as scripts/test_gcc_dg.sh, so gcc decides what should
# happen, and not the comments in the tests. Those also have errors for things which
# are only mistakes to Clang. Tests of extensions are left out.

cd "$(dirname "$0")/.." || exit 1

export PATTERN=$1 SUITE=clang
JOBS=${JOBS:-$(nproc)}
LLVM_VERSION=${LLVM_VERSION:-23.1.8}

DIR=$PWD/target/clang
export TESTS=$DIR/llvm-$LLVM_VERSION/clang/test

download() {
    local new=$DIR/llvm.new

    echo "Downloading the tests from LLVM $LLVM_VERSION"
    rm -rf "$new"
    git init -q "$new" \
        && git -C "$new" sparse-checkout set --no-cone /LICENSE.TXT \
            /clang/LICENSE.TXT /clang/test/C/ /clang/test/CodeGen/ \
            /clang/test/Lexer/ /clang/test/Parser/ /clang/test/Preprocessor/ \
            /clang/test/Sema/ \
        && git -C "$new" remote add origin \
            https://github.com/llvm/llvm-project.git \
        && git -C "$new" fetch -q --depth 1 --filter=blob:none origin \
            "refs/tags/llvmorg-$LLVM_VERSION" \
        && git -C "$new" -c advice.detachedHead=false checkout -q FETCH_HEAD \
        && mv "$new" "$DIR/llvm-$LLVM_VERSION"
}

# Prints the names of the tests, other than those for later versions of C.
choose() {
    (cd "$TESTS" && find C CodeGen Lexer Parser Preprocessor Sema -name '*.c') \
        | grep -v '^C/C2\|/Inputs/' | grep -F -e "$PATTERN" | sort
}

. scripts/check_errors.sh
