# What the test scripts share. They source this, which also moves to the top of
# the repository.

cd "$(dirname "${BASH_SOURCE[0]}")/.." || exit 1

nr_failed=0

fail() {
    echo "FAILED: $*"
    nr_failed=$((nr_failed + 1))
}

# Prints the files of a test. If it has a second one, that ends with _other.c.
files_of() {
    ls "$1" "${1%.c}_other.c" 2>/dev/null
}

# Prints the tests in a directory, without the second files.
tests_in() {
    ls "tests/$1"/*.c | grep -v '_other\.c$'
}

# Uses a release build of asjcc if CC isn't set.
choose_compiler() {
    if [ -z "$CC" ]; then
        cargo build -r || exit 1
        CC=target/release/asjcc
    fi
}
