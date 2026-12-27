/* Checks static assertions which pass. Returns the number of the failed check. */
#include <assert.h>
#include <limits.h>
#include <stddef.h>

_Static_assert(sizeof(int) == 4, "int is " "4 bytes");
static_assert(CHAR_BIT == 8, "from <assert.h>");
_Static_assert(-1, "anything but zero");
_Static_assert(~0ULL, "\x41 large value");

struct message {
    char kind;
    _Static_assert(sizeof(short) == 2, "between members");
    int length;
    struct { long id; static_assert(1, "in a nested struct"); };
};
_Static_assert(offsetof(struct message, length) == 4, "after a struct");

enum { COUNT = 3 };
int table[] = {1, 2, 3};
_Static_assert(sizeof table / sizeof *table == COUNT, "all of the entries");
_Static_assert(sizeof((char[]){"abc"}) == 4, "a compound literal");

int sum(int n) {
    _Static_assert(COUNT > 2, "at the start of a block");
    int total = 0;
    _Static_assert(sizeof total == 4, "after a declaration");
    for (int i = 0; i < n; i++) {
        total += table[i];
        _Static_assert(1 ? 1 : 0, "after a statement");
    }
    return total;
    _Static_assert(1, "at the end");
}

int main(void) {
    if (sum(COUNT) != 6 || sizeof(struct message) != 16) return 1;
    return 0;
}
