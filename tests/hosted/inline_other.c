/* Has only the inline definition of shared, so uses the one in inline.c. */
#include "inline.h"

int declared_first(void);
int declared_after(void);

static inline int twice(int x) {
    return x + x;
}

int check_other(void) {
    if (shared(5) != 6) return 11;
    if (declared_first() + declared_after() != 9) return 12;
    if (twice(3) != 6) return 13;
    return 0;
}
