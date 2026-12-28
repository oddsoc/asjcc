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

export PATTERN=$1
JOBS=${JOBS:-$(nproc)}
GCC_VERSION=${GCC_VERSION:-15.2.0}

DIR=$PWD/target/gcc-dg
export TESTS=$DIR/gcc-$GCC_VERSION/gcc/testsuite/gcc.dg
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

# Checks one test, and prints a line for each result.
read -r -d '' CHECK <<'PERL'
use strict;
use warnings;
use File::Basename;

my ($name) = @ARGV;
# How much the compiler can use, in kilobytes. The sanitisers need far more.
my @cc = ("prlimit", "--as=" . 1000000 * 1024, $ENV{CC});
my %missing = map { $_ => 1 } split /\|/, $ENV{MISSING};
my $path = "$ENV{TESTS}/$name";
my $base = basename($name);

# Names which gcc accepts without saying that they're extensions.
my $standard = qr/^(?:
    __(?:func__|FILE__|LINE__|DATE__|TIME__|VA_ARGS__|STDC\w*)
    | _(?:Alignas|Alignof|Atomic|Bool|Complex|Generic|Imaginary
        |Noreturn|Pragma|Static_assert|Thread_local|Exit)
    # Every compiler which works with the system headers has these.
    | __(?!FLT|DBL|LDBL|\w*(?:LEAST|FAST))\w+_(?:TYPE|MAX|MIN)__
    | __(?:CHAR_BIT|SIZEOF_\w+|BYTE_ORDER|ORDER_\w+)__
)$/x;

sub result {
    my ($result, $line, $detail) = @_;
    $detail =~ s/\s+/ /g;
    print join("\t", $result, $name, $line, substr($detail, 0, 200)), "\n";
}

sub leave_out { result("left-out", "", $_[0]); exit }

sub contents {
    open my $file, "<", $_[0] or return "";
    local $/;
    return scalar <$file>;
}

my %seen;
sub code {
    my ($path) = @_;
    return "" if $seen{$path}++;
    my $text = contents($path);
    my @included = $text =~ /^\s*#\s*include\s*"([^"]+)"/gm;
    $text =~ s{/\*.*?\*/|//[^\n]*|("(?:\\.|[^"\\\n])*"|'(?:\\.|[^'\\\n])*')}
              {defined $1 ? '""' : " "}gse;
    return join "\n", $text, map { code(dirname($path) . "/$_") } @included;
}

# Runs a command, and gives its status and what it printed.
sub run {
    my $pid = open my $output, "-|";
    if (!$pid) {
        open STDERR, ">&", \*STDOUT;
        open STDIN, "<", "/dev/null";
        exec "timeout", 20, @_ or exit 127;
    }
    my $text = do { local $/; <$output> } // "";
    close $output;
    $text =~ s/\e\[[0-9;]*m//g;
    return ($? & 127 ? 128 + ($? & 127) : $? >> 8, $text);
}

# Gives the lines which gcc has errors for, and the first error for each. The
# line for an error in a macro is where that's used.
sub errors {
    my ($text) = @_;
    my (%errors, $line, $message);
    for (split /\n/, $text) {
        if (/^(.*?):(\d+):(?:\d+:)? (?:fatal )?error: (.*)/) {
            $errors{$line} //= $message if $line;
            ($line, $message) = (basename($1) eq $base ? $2 : 0, $3);
        } elsif (/^(.*?):(\d+):(?:\d+:)? note: in expansion of macro/) {
            $line = $2 if defined $message && basename($1) eq $base;
        }
    }
    $errors{$line} //= $message if $line;
    return %errors;
}

sub first_error {
    my ($text) = @_;
    return $1 if $text =~ /error: ([^\n]*)/ || $text =~ /(panicked[^\n]*)/;
    return "no message";
}

# Things which gcc has errors for, but which C17 doesn't say need one.
my $unspecified = qr/^(?:
    \W*\#warning\W+before[ ]C23
    | embedding[ ]a[ ]directive[ ]within[ ]macro[ ]arguments
    | extra[ ]tokens[ ]at[ ]end[ ]of[ ]\W*\#line
    | style[ ]of[ ]line[ ]directive
    | inline[ ]function[ ].*[ ]declared[ ]but[ ]never[ ]defined
)/x;

my $text = contents($path);
my $code = code($path);
my ($kind) = $text =~ /dg-do\s+(\w+)/;
$kind //= "compile";

# These use a $ in a name, and a macro from an extension to C11.
leave_out("extension")
    if $name =~ /^(ucnid-5(-utf8)?|cr-decimal-dig-1)\.c$/;
leave_out("extension")
    if $code =~ /^\s*#\s*pragma\s+(GCC|push_macro|pop_macro)|<unwind\.h>/m
    || grep { !/$standard/ } $code =~ /\b(__\w+|_[A-Z]\w*)/g;
leave_out("COMPLEX")
    if $missing{COMPLEX} && $code =~ /\b(_Complex|_Imaginary|complex|carg)\b/;
leave_out("ATOMICS")
    if $missing{ATOMICS} && $code =~ /\b_Atomic\b|<stdatomic\.h>/;
leave_out("VLA") if $missing{VLA} && $code =~ /\[\s*\*\s*\]/;
leave_out("THREADS") if $missing{THREADS} && $code =~ /<threads\.h>/;

my @options = ("-std=c17", "-I" . dirname($path));
while ($text =~ /dg-(?:additional-)?options\s+(?:"([^"]*)"|\{([^}]*)\})/g) {
    push @options, grep { /^-[DU]\w/ } split " ", $1 // $2;
}
my @gcc = ("gcc", @options, "-pedantic-errors", "-fdiagnostics-plain-output");
my @check = $kind eq "preprocess" ? ("-E") : ("-fsyntax-only");
my @validate = $kind eq "preprocess" ? ("-E") : ("--validate");

chdir $ENV{WORK} or die;
mkdir $$ and chdir $$ or die;
# This is where the compiler puts its own files.
$ENV{TMPDIR} = "$ENV{WORK}/$$";

my @lines = split /^/, $text;
my %removed;

# Writes the test without the lines which were removed, apart from one. There's
# a declaration at the end, as a file isn't allowed to be empty.
sub write_test {
    my ($kept) = @_;
    open my $file, ">", $base or die;
    for my $line (1 .. @lines) {
        my $blank = $removed{$line} && $line != $kept;
        print $file $blank ? "\n" : $lines[$line - 1];
    }
    print $file "\nextern int not_empty;\n" if $kind ne "preprocess";
    close $file;
}

# Removing a line can cause other errors, so this takes a few attempts.
my (%bad, $status, $output);
for my $attempt (0 .. 5) {
    write_test(0);
    ($status, $output) = run(@gcc, @check, "-Wvla", $base);
    leave_out("missing header") if $output =~ /fatal error: .*No such file/;
    leave_out("VLA") if $missing{VLA} && $output =~ /Wvla\]/;
    last if $status == 0;
    my %errors = errors($output);
    %bad = %errors if $attempt == 0;
    my @new = grep { !$removed{$_} } keys %errors or last;
    $removed{$_} = 1 for @new;
}
leave_out("unclear") if $status != 0;

# Find out whether gcc can run what's left. The sanitisers find undefined
# behaviour.
my $runs = $kind eq "run" || $kind eq "link";
if ($runs) {
    ($status) = run(@gcc, "-fsanitize=undefined,address",
        "-fno-sanitize-recover=all", "-w", "-o", "test", $base, "-lm", "-latomic");
    ($status) = run("./test") if $status == 0 && $kind eq "run";
    leave_out("undefined") if $status != 0;
}

my $accepted = 1;
for my $optimize ([], ["--optimize"]) {
    my @output = $kind eq "preprocess" ? ("-E")
        : $runs ? ("-o", "test") : ("-c", "-o", "test.o");
    ($status, $output) = run(@cc, @options, @$optimize, @output, $base,
        $runs ? ("-lm", "-latomic") : ());
    if ($status != 0) {
        $accepted = 0;
        my ($line) = $output =~ /\Q$base\E:(\d+):(?:\d+:)? error/;
        result($status == 1 ? "rejected" : $status == 124 ? "timeout" : "crash",
            $line // "", first_error($output));
        last;
    }
    if ($kind eq "run") {
        ($status) = run("./test");
        if ($status != 0) {
            result("run-failed", "", "exit status $status @$optimize");
            last;
        }
    }
    result("compiled", "", "") if @$optimize;
}

for my $line (sort { $a <=> $b } keys %bad) {
    write_test($line);
    my ($gcc_status, $gcc_output) = run(@gcc, @check, $base);
    my %errors = errors($gcc_output);
    # The error could depend on another line which was removed.
    if ($gcc_status == 0 || join(",", keys %errors) ne $line) {
        result("unclear-line", $line, $bad{$line});
        next;
    }
    ($status, $output) = run(@cc, @options, @validate, $base);
    if ($status > 1) {
        result($status == 124 ? "timeout" : "crash", $line, first_error($output));
    } elsif ($status == 1
        && ($accepted || $output =~ /\Q$base\E:$line:(?:\d+:)? error/)) {
        result("found", $line, $bad{$line});
    } elsif ($status == 1) {
        result("unclear-line", $line, $bad{$line});
    } elsif ($output =~ /\Q$base\E:$line:(?:\d+:)? warning/) {
        result("found", $line, $bad{$line});
    } elsif ($errors{$line} !~ $unspecified) {
        result("missed", $line, $errors{$line});
    }
}
PERL
export CHECK

check() {
    perl -e "$CHECK" "$1" || printf 'script-failed\t%s\t\t\n' "$1"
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
