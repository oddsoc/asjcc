/* Checks that a program can have its own bool before C23, and that <stdbool.h>
 * still has one. Returns the number of the failed check. */
#if true || __STDC_VERSION__ != 201710L
#error this isn't C17
#endif

typedef enum { false, true } bool;

static bool yes = true;

bool same(bool value) { return value; }

int before_include(void) {
    return sizeof(bool) == 4 && sizeof(true) == 4 && yes == 1 && same(5) == 5;
}

#include <stdbool.h>

#if !true || !defined bool || !defined false
#error these are macros
#endif

int main(void) {
    bool b = 5;

    if (!before_include()) return 1;
    if (sizeof(bool) != 1 || sizeof(true) != 4 || b != true || false) return 2;
    return 0;
}
