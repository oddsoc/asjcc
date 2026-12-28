#!/bin/bash

# Runs a command in a container which has what the tests need, or a shell if there
# isn't one. The container is made from the Dockerfile the first time.
#
# Usage: [CHERI=1] scripts/docker.sh [<command> [<argument>...]]
#
# For example, scripts/docker.sh scripts/test.sh
#
# With CHERI=1 the container also has the tools for CHERI, and CheriBSD. These are
# built from source the first time, which takes about three hours and needs about
# 30GB of disk space. Without it, the tests which need them are left out.
#
# This directory is mounted in the container, so changes to it can be tested straight
# away. What's built there goes in target/docker, to keep it apart from what's built
# outside. These are passed on if they're set: CC, CSMITH_FLAGS, JOBS, OPTIONAL and
# RISCV64_FLAGS.

cd "$(dirname "$0")/.." || exit 1

if [ "$CHERI" = 1 ]; then
    STAGE=cheri IMAGE=asjcc-tests-cheri
else
    STAGE=tests IMAGE=asjcc-tests
fi

# Nothing is sent to Docker other than the Dockerfile. This only shows what it's doing
# the first time, as after that there's usually nothing to do.
quiet=
docker image inspect $IMAGE >/dev/null 2>&1 && quiet=-q
docker build $quiet --target $STAGE -t $IMAGE - <Dockerfile >/dev/null || exit 1
mkdir -p target/docker || exit 1

options=(--rm --init --user "$(id -u):$(id -g)")
options+=(-v "$PWD:/asjcc" -v "$PWD/target/docker:/asjcc/target")
# GDB turns off the randomisation of addresses, which isn't usually allowed.
options+=(--security-opt seccomp=unconfined)
for name in CC CSMITH_FLAGS JOBS OPTIONAL RISCV64_FLAGS; do
    [ -n "${!name}" ] && options+=(-e "$name")
done
[ -t 0 ] && [ -t 1 ] && options+=(-it)

exec docker run "${options[@]}" $IMAGE "$@"
