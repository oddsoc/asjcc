/* Checks inline functions, along with inline_other.c. Returns the number of the
 * failed check. */
#include "inline.h"

static inline int twice(int x) {
    return x * 2;
}

inline static int thrice(int x);
static int thrice(int x) {
    return x * 3;
}

/* Each of these has a definition which other files can use. */
extern int shared(int x);

int declared_first(void);
inline int declared_first(void) {
    return 4;
}

inline int declared_after(void) {
    return 5;
}
int declared_after(void);

inline const char *pointer(void) {
    return "p";
}
extern const char *pointer(void);

int check_other(void);

int main(void) {
    if (twice(2) != 4) return 1;
    if (thrice(2) != 6) return 2;
    if (shared(2) != 3) return 3;
    if (declared_first() != 4 || declared_after() != 5) return 4;
    if (*pointer() != 'p') return 5;
    return check_other();
}
