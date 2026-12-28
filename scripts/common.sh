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

# Builds asjcc with some options for cargo, and sets cc to what was built. A debug
# build is quicker to make, if there isn't a release build already.
build() {
    local profile=release cargo_profile=release
    [ -f target/release/asjcc ] || profile=debug cargo_profile=dev
    cargo build --profile $cargo_profile "$@" 2>&1 || exit 1
    cc=target/$profile/asjcc
}

# Uses a release build of asjcc if CC isn't set.
choose_compiler() {
    if [ -z "$CC" ]; then
        cargo build -r || exit 1
        CC=target/release/asjcc
    fi
}
