#!/bin/bash

# Runs a command in a container which has what the tests need, or a shell if there
# isn't one. The container is made from the Dockerfile the first time.
#
# Usage: scripts/docker.sh [<command> [<argument>...]]
#
# For example, scripts/docker.sh scripts/test.sh
#
# This directory is mounted in the container, so changes to it can be tested straight
# away. What's built there goes in target/docker, to keep it apart from what's built
# outside. These are passed on if they're set: CC, CSMITH_FLAGS, JOBS, OPTIONAL and
# RISCV64_FLAGS.

cd "$(dirname "$0")/.." || exit 1

IMAGE=asjcc-tests

# Nothing is sent to Docker other than the Dockerfile.
docker build -q -t $IMAGE - <Dockerfile >/dev/null || exit 1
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
