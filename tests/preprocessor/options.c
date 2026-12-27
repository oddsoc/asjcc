/* Checks -D, -U and -I. Returns the number of the failed check. */
#include <options.h>

#ifdef GONE
#define IS_GONE 0
#else
#define IS_GONE 1
#endif

int main(void) {
    if (ONE != 1) return 1;
    if (VALUE != 42) return 2;
    if (!IS_GONE) return 3;
    if (FROM_HEADER != 43) return 4;

    return 0;
}
