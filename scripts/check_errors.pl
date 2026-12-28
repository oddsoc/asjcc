# Checks one test, and prints a line for each result. This is run by
# check_errors.sh, which sets what's used from the environment.
#
# What should happen is decided by gcc -std=c17 -pedantic-errors. The lines which it
# has errors for are removed from a test, and what's left has to compile, and to run
# if it's meant to. Then each of those lines is put back on its own, and the
# compiler has to have an error for it.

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
    return scalar(<$file>) // "";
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

# Gives what kind of test this is, and the options it needs.
sub from_gcc {
    my ($text) = @_;
    my ($kind) = $text =~ /dg-do\s+(\w+)/;
    my @flags;
    while ($text =~ /dg-(?:additional-)?options\s+(?:"([^"]*)"|\{([^}]*)\})/g) {
        push @flags, $1 // $2;
    }
    return ($kind // "compile", "@flags");
}

# One of Clang's tests can be for a few versions of C, or for other languages. This
# takes the command for whichever is closest to C17.
sub from_clang {
    my ($text) = @_;
    $text =~ s/\\\n[^\n]*?RUN://g;

    my ($best, $best_rank);
    for my $command ($text =~ /RUN:([^\n]*%clang(?:_cc1)?\s[^\n]*)/g) {
        # Some are meant to fail, or define something as an extension.
        next if $command =~ /\bnot\s+%clang|\s-D\s*\w+=__/;
        next if $command =~ /-x\s*(?!c\s)\S|-fblocks|-fms-|-fopenmp|-cl-std/;
        my ($standard) = $command =~ /-std=(\S+)/;
        my $rank = !$standard ? 3
            : $standard =~ /^(c|iso9899:20)1[78]$/ ? 0
            : $standard =~ /^(c1[1x]|iso9899:2011)$/ ? 1
            : $standard =~ /^(c9[9x]|iso9899:1999)$/ ? 2
            : $standard =~ /^gnu(99|9x|1[1x78])$/ ? 4 : next;
        ($best, $best_rank) = ($command, $rank)
            if !defined $best || $rank < $best_rank;
    }
    leave_out("another language") if !defined $best;

    $best =~ s/-([DU])\s+/-$1/g;
    return ($best =~ /\s-E(only)?\s/ ? "preprocess" : "compile", $best);
}

my $text = contents($path);
my $code = code($path);
my ($kind, $flags) = $ENV{SUITE} eq "clang" ? from_clang($text) : from_gcc($text);

# These use a $ in a name, and a macro from an extension to C11.
leave_out("extension")
    if $name =~ /^(ucnid-5(-utf8)?|cr-decimal-dig-1)\.c$/;
leave_out("extension")
    if $code =~ /^\s*#\s*pragma\s+(GCC|push_macro|pop_macro)|<unwind\.h>/m
    || grep { !/$standard/ } $code =~ /\b(__\w+|_[A-Z]\w*)/g;
# These are for headers and pragmas which only some compilers have.
leave_out("extension")
    if $ENV{SUITE} eq "clang"
    && $code =~ /^\s*#\s*(include\s*<\w*intrin\.h>|pragma\s+(pack|mark)\b)/m;
# The first has an array of 4 GB, and the second has an initialiser which doesn't
# have to count as constant.
leave_out("unspecified")
    if $name =~ m{^CodeGen/(array-init|2008-08-07-GEPIntToPtr)\.c$};
# This needs a header with a GNU attribute in it.
leave_out("extension") if $name eq "CodeGen/memcpy-nobuiltin.c";
leave_out("COMPLEX")
    if $missing{COMPLEX} && $code =~ /\b(_Complex|_Imaginary|complex|carg)\b/;
leave_out("ATOMICS")
    if $missing{ATOMICS} && $code =~ /\b_Atomic\b|<stdatomic\.h>/;
leave_out("VLA") if $missing{VLA} && $code =~ /\[\s*\*\s*\]/;
leave_out("THREADS") if $missing{THREADS} && $code =~ /<threads\.h>/;

my @options = ("-std=c17", "-I" . dirname($path),
    grep { /^-[DU]\w/ } split " ", $flags);
my @gcc = ("gcc", @options, "-pedantic-errors", "-fdiagnostics-plain-output");
my @check = $kind eq "preprocess" ? ("-E")
    # Some errors are only found by compiling all of it.
    : ("-S", "-o", "/dev/null");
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
