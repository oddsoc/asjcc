#!/bin/bash

# Runs asjcc's tests on CheriBSD, where every pointer is a capability.
#
# Usage: CHERIBSD=<dir> OPENSBI=<file> scripts/test_cheribsd.sh
#
# scripts/cheribsd.sh explains these, and what has to be installed. TIMEOUT is for
# all of the tests together, and is 900 seconds by default.

TIMEOUT=${TIMEOUT:-900}
source "$(dirname "$0")/cheribsd.sh"

DIR=$PWD/target/cheribsd
expected=$DIR/expected.txt
results=$DIR/results.txt

# add <name> <what it should return> [<option>...] <file>...
add() {
    local name=$1 status=$2 option
    shift 2
    for option in "" -O2 -g; do
        if compile $option -o "$DIR/root/tests/$name$option" "$@" -lm \
            -lpthread; then
            echo "$name$option $status" >> "$expected"
        else
            fail "$name $option didn't compile"
        fi
    done
}

rm -rf "$DIR"
make_root "$DIR"

for file in $(tests_in cheribsd) $(tests_in purecap); do
    add $(basename $file .c) 0 $file tests/cheribsd/lib/pointers.c
done
for file in $(tests_in portable) $(tests_in hosted); do
    name=$(basename $file .c)
    case $name in
        # sqrtl in CheriBSD's libm can leave the rounding mode as something
        # invalid, which stops whatever next uses it. That's because feholdexcept
        # in its <fenv.h> for RISC-V doesn't save anything.
        type_generic_maths) ;;
        # This hasn't been tried there.
        inline) ;;
        *) add $name 0 $(files_of $file) ;;
    esac
done

# The program opens the library once it's started.
for option in "" -O2; do
    library=libshared$option.so
    compile $option -shared -o "$DIR/root/lib/$library" tests/shared/shared_other.c -lm \
        || fail "$library didn't compile"
    add load$option 0 -DLOAD="\"/lib/$library\"" tests/shared/shared.c
done

# Each of these is a different way of going outside something, which has to stop
# the program with SIGPROT. The first doesn't.
for case in {0..20}; do
    [ $case == 0 ] && status=0 || status=$((128 + 34))
    add traps$case $status -DCASE=$case tests/purecap/traps/traps.c
done

make_disk "$DIR" <<'RC' || exit 1
cd /tests
for name in *; do
    ./$name > /dev/null 2>&1 < /dev/null
    echo "RESULT $name $?"
done
/sbin/halt -p
RC

echo "Running $(wc -l < "$expected") tests on CheriBSD"
(start_cheribsd "$DIR" 2048)

tr -d '\r' < "$DIR/console.log" | sed -n 's/.*RESULT //p' > "$results"
while read -r name status; do
    found=$(sed -n "s/^$name //p" "$results")
    [ "$found" == "$status" ] \
        || fail "$name returned ${found:-nothing} instead of $status"
done < "$expected"

if [ $nr_failed != 0 ]; then
    echo "$nr_failed failed. The console is in $DIR/console.log"
    exit 1
fi
echo "All of them passed"
