#!/bin/bash

# Runs the C17 parts of GCC's torture tests. They are downloaded the first time.
#
# Usage: scripts/test_torture.sh [<pattern>]
#
# With a pattern, such as pr2 or execute/ieee, only tests with it in their names
# are run. These can be set too:
#
#   CC           the compiler to test, instead of a release build of asjcc
#   JOBS         how many tests to run at once
#   GCC_VERSION  which release of GCC to take the tests from
#
# Many of the tests use GNU extensions, or rely on undefined behaviour. The ones
# which do are left out, by looking for reserved names in them and then trying
# them with gcc. Which tests are left is kept for next time.
#
# Tests in compile only have to compile. The ones in execute have to run too.
# Each is tried with and without --optimize.

cd "$(dirname "$0")/.." || exit 1

PATTERN=$1
JOBS=${JOBS:-$(nproc)}
GCC_VERSION=${GCC_VERSION:-15.2.0}

export DIR=$PWD/target/torture
export TESTS=$DIR/gcc-$GCC_VERSION/gcc/testsuite/gcc.c-torture
SELECTED=$DIR/selected-$GCC_VERSION.txt
RESULTS=$DIR/results.txt

if [ -z "$CC" ]; then
    cargo build -r || exit 1
    CC=target/release/asjcc
fi
CC=$(realpath "$(command -v "$CC")") || exit 1
export CC

download() {
    local new=$DIR/gcc.new

    echo "Downloading the tests from GCC $GCC_VERSION"
    rm -rf "$new"
    git init -q "$new" \
        && git -C "$new" sparse-checkout set --no-cone \
            /COPYING /gcc/testsuite/gcc.c-torture/ \
        && git -C "$new" remote add origin \
            https://github.com/gcc-mirror/gcc.git \
        && git -C "$new" fetch -q --depth 1 --filter=blob:none origin \
            "refs/tags/releases/gcc-$GCC_VERSION" \
        && git -C "$new" -c advice.detachedHead=false checkout -q FETCH_HEAD \
        && mv "$new" "$DIR/gcc-$GCC_VERSION"
}

# Tests which gcc allows, but which C17 doesn't say have to work.
unspecified() {
    case $1 in
        # These go far past the sizes which have to be supported.
        compile/limits-* | compile/20050622-1.c | execute/991014-1.c) ;;
        # Bit-fields wider than an int aren't promoted by gcc.
        execute/bitfld-3.c | execute/pr32244-1.c | execute/pr34971.c) ;;
        # These have initialisers which don't have to count as constant.
        compile/20001116-1.c | compile/920928-[146].c) ;;
        compile/930326-1.c | compile/pr83222.c) ;;
        # Calls a missing function in code which never runs.
        execute/medce-1.c) ;;
        # Has its own version of a library function.
        execute/20021127-1.c) ;;
        # Uses a GNU pragma.
        execute/pushpop_macro.c) ;;
        # Isn't in UTF-8.
        execute/20000227-1.c) ;;
        *) return 1 ;;
    esac
}

# Prints the name of each test, whether it looks like standard C, and which
# optional features it uses. The tests in builtins are for GCC's own functions.
scan() {
    (cd "$TESTS" && find compile execute -name '*.c' \
        ! -path 'execute/builtins/*' | sort) | perl -ne '
        BEGIN {
            $standard = qr/^(?:
                __(?:func__|FILE__|LINE__|DATE__|TIME__|VA_ARGS__|STDC\w*)
                | _(?:Alignas|Alignof|Atomic|Bool|Complex|Generic|Imaginary
                    |Noreturn|Pragma|Static_assert|Thread_local|Exit)
                # Every compiler which works with the system headers has these.
                | __(?!FLT|DBL|LDBL|\w*(?:LEAST|FAST))\w+_(?:TYPE|MAX|MIN)__
                | __(?:CHAR_BIT|SIZEOF_\w+
                    |BYTE_ORDER|ORDER_\w+)__
            )$/x;
        }
        # Reads a file, and any others from the tests which it includes.
        sub code {
            my ($path) = @_;
            return "" if $seen{$path}++;
            open my $file, "<", $path or return "";
            my $text = do { local $/; <$file> };
            my ($dir) = $path =~ m{^(.*/)};
            my @included = $text =~ /^\s*#\s*include\s*"([^"]+)"/gm;
            $text =~ s{/\*.*?\*/|//[^\n]*|("(?:\\.|[^"\\\n])*"|\x27(?:\\.|[^\x27\\\n])*\x27)}
                      {defined $1 ? "\"\"" : " "}gse;
            return join "\n", $text, map { code("$dir$_") } @included;
        }
        chomp;
        %seen = ();
        my $text = code("$ENV{TESTS}/$_");
        my @reserved = grep { !/$standard/ } $text =~ /\b(__\w+|_[A-Z]\w*)/g;
        my @optional;
        push @optional, "COMPLEX" if $text =~ /\b_(Complex|Imaginary)\b|<complex\.h>/;
        push @optional, "ATOMICS" if $text =~ /\b_Atomic\b|<stdatomic\.h>/;
        print join(" ", $_, @reserved ? "extension" : "standard", @optional), "\n";
    '
}

# Tries a test with gcc. The sanitisers find undefined behaviour.
check_with_gcc() {
    local name=$1 kind=$2 optional=${*:3}
    local work status=standard

    if [ "$kind" != standard ]; then
        echo "$name $kind"
        return
    elif unspecified "$name"; then
        echo "$name unspecified"
        return
    fi

    work=$(mktemp -d "$WORK/XXXXXX") && cd "$work" || return 1
    local strict=(gcc -std=c17 -pedantic-errors -Wvla)
    if [[ $name == execute/* ]]; then
        if ! "${strict[@]}" -fsanitize=undefined,address \
            -fno-sanitize-recover=all -o test "$TESTS/$name" -lm 2>errors; then
            status=invalid
        elif ! ASAN_OPTIONS=detect_leaks=0 timeout 20 ./test \
            </dev/null >/dev/null 2>&1; then
            status=undefined
        fi
    elif ! "${strict[@]}" -fsyntax-only "$TESTS/$name" 2>errors; then
        status=invalid
    fi
    grep -q 'Wvla\]' errors && optional+=" VLA"
    echo "$name $status" $optional
    rm -rf "$work"
}

# Runs a test, and prints how it went.
run_test() {
    local name=$1 option work status result=pass detail=

    work=$(mktemp -d "$WORK/XXXXXX") && cd "$work" || return 1
    # This is where the compiler puts its own files.
    export TMPDIR=$work

    for option in "" --optimize; do
        local args=(-std=c17 $option -o test "$TESTS/$name")
        if [[ $name == execute/* ]]; then
            args+=(-lm)
        else
            args+=(-c)
        fi

        (ulimit -v $MEMORY && exec timeout 20 "$CC" "${args[@]}") \
            </dev/null >log 2>&1
        status=$?
        if [ $status -eq 124 ]; then
            result=compile-timeout
        elif [ $status -eq 1 ]; then
            result=compile-error
        elif [ $status -ne 0 ]; then
            result=compiler-crash
        elif [[ $name == execute/* ]]; then
            timeout 20 ./test </dev/null >log 2>&1
            status=$?
            [ $status -eq 124 ] && result=run-timeout
            [ $status -ne 0 ] && [ $status -ne 124 ] && result=run-failed
        fi

        if [ $result != pass ]; then
            case $result in
                compile-error | compiler-crash)
                    detail=$(sed "s/\x1b\[[0-9;]*m//g; s|$TESTS/||; s/^thread .* panicked/panicked/" log \
                        | grep -m1 -E 'error|panicked|Error' | cut -c1-300)
                    [ -n "$detail" ] || detail="exit status $status"
                    ;;
                run-failed) detail="exit status $status" ;;
            esac
            break
        fi
    done

    printf '%s\t%s\t%s\t%s\n' $result "$name" "$option" "$detail"
    rm -rf "$work"
}
export -f unspecified check_with_gcc run_test

# How much the compiler can use for each test, in kilobytes.
export MEMORY=1000000

# A limit of one byte stops programs which abort from being sent to a crash
# reporter, which takes seconds. A limit of zero doesn't.
prlimit --core=1:1 --pid $$ || exit 1

mkdir -p "$DIR" || exit 1
WORK=$(mktemp -d "$DIR/work.XXXXXX") || exit 1
export WORK
trap 'rm -rf "$WORK"' EXIT
set -o pipefail

[ -d "$TESTS" ] || download || exit 1

# Choose the tests again if this script or gcc has changed.
{ gcc --version && cat scripts/test_torture.sh; } | cksum >"$SELECTED.key.new" || exit 1
if [ ! -s "$SELECTED" ] || ! cmp -s "$SELECTED.key.new" "$SELECTED.key"; then
    echo "Finding the tests which are standard C17"
    scan | xargs -P "$JOBS" -L 1 bash -c 'check_with_gcc "$@"' _ 2>/dev/null \
        | sort >"$SELECTED.new" || exit 1
    mv "$SELECTED.new" "$SELECTED"
    mv "$SELECTED.key.new" "$SELECTED.key"
fi

# A compiler doesn't have to support features which it says it doesn't have.
for feature in VLA COMPLEX ATOMICS; do
    printf '#ifdef __STDC_NO_%s__\nmissing %s\n#endif\n' $feature $feature
done >"$WORK/features.c"
missing=$("$CC" -std=c17 -E "$WORK/features.c" \
    | sed -n 's/^missing //p' | paste -sd '|')

awk -v pattern="$PATTERN" -v missing="^(${missing:-none})\$" '
    index($1, pattern) == 0 { next }
    $2 == "standard" {
        for (i = 3; i <= NF; i++) if ($i ~ missing) $2 = "optional"
    }
    { print $1, $2 }
' "$SELECTED" >"$DIR/chosen.txt"

count() {
    awk -v kind="$1" '$2 == kind { n++ } END { print n + 0 }' "$DIR/chosen.txt"
}

total=$(count standard)
echo "Left out:"
printf '%6d  %s\n' \
    "$(count extension)" "use GNU extensions or other reserved names" \
    "$(count invalid)" "aren't valid C17, according to gcc -pedantic-errors" \
    "$(count undefined)" "have undefined behaviour, or fail with gcc" \
    "$(count unspecified)" "rely on things which C17 leaves to the compiler" \
    "$(count optional)" "need optional features which the compiler doesn't have"
if [ "$total" -eq 0 ]; then
    echo "There are no tests to run"
    exit 1
fi

echo "Running $total tests"
awk '$2 == "standard" { print $1 }' "$DIR/chosen.txt" \
    | xargs -P "$JOBS" -I {} bash -c 'run_test "$1"' _ {} \
    2>/dev/null | sort >"$RESULTS" || exit 1

grep -v '^pass' "$RESULTS" | awk -F '\t' '
    { print "FAILED: " $2 ($3 ? " with " $3 : "") " (" $1 ($4 ? ": " $4 : "") ")" }'
echo
cut -f 1 "$RESULTS" | uniq -c
echo "The results are in ${RESULTS#"$PWD/"}"

# Every test has to have given a result.
[ "$(grep -c '^pass' "$RESULTS")" -eq "$total" ]
