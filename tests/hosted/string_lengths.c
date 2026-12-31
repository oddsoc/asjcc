/* Finds the lengths of strings which are known, and of some which aren't. Returns the
 * number of the failed check. */
#include <string.h>

static size_t length_of(const char *text) { return strlen(text); }

static int is_command(const char *text, const char *name) {
    return strncmp(text, name, strlen(name)) == 0;
}

static const char constant[] = "constant";
static char variable[] = "variable";

int main(int argc, char **argv) {
    if (strlen("") != 0 || strlen("hello") != 5) return 1;
    if (strlen("one\0two") != 3 || strlen("\0") != 0) return 2;
    if (strlen("joined " "together") != 15 || strlen(u8"\u00e9") != 2) return 3;
    if (strlen("hello" + 2) != 3 || strlen(&"hello"[4]) != 1) return 4;
    if (length_of("inline") != 6 || length_of(argv[0]) == 0) return 5;
    if (!is_command("print this", "print") || is_command("pr", "print")) return 6;
    if (strlen(constant) != 8 || strlen(variable) != 8) return 7;
    variable[3] = 0;
    if (strlen(variable) != 3 || length_of(variable) != 3) return 8;
    if (strlen(argc > 100 ? "a" : "abc") != 3) return 9;

    char copy[] = "hello";
    copy[argc] = 0;
    if (strlen(copy) != 1) return 10;

    size_t (*function)(const char *) = strlen;
    if (function("pointer") != 7) return 11;
    if (sizeof(strlen("x")) != sizeof(size_t)) return 12;
    strlen("unused");
    return 0;
}
