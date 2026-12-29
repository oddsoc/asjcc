/* Checks loading small values, constants of different sizes, and zeros next to
 * comparisons. Returns the number of the failed check. */
#include <limits.h>

struct small { signed char c; unsigned char uc; short s; unsigned short us; int i; unsigned u; };

static long widened(const struct small *s) {
    long c = s->c, uc = s->uc, sh = s->s, us = s->us, i = s->i, u = s->u;
    return c + uc * 3 + sh * 5 + us * 7 + i * 11 + u * 13;
}

static int narrowed_again(const struct small *s) {
    unsigned char from_signed = s->c;
    signed char from_unsigned = s->uc;
    unsigned short wide = s->c;
    return from_signed * 100000 + from_unsigned * 1000 + wide % 1000;
}

/* The answers have to be kept while other things are set to zero. */
static int answers(int a, int b, int *zeroed) {
    int less = a < b, zero = 0, same = a == b;
    *zeroed = zero;
    int more = a > b;
    long wide_zero = 0;
    return less + same * 2 + more * 4 + (int)wide_zero + (a == 0) * 8 + !b * 16;
}

static int with_floats(double a, double b) {
    int same = a == b, zero = 0, differs = a != b;
    return same + differs * 2 + zero + (a < b) * 4;
}

static int choose(int a) {
    int result;
    if (a == 0) result = 0;
    else if (a < 0) result = 0;
    else result = a > 5 ? 0 : 1;
    return result;
}

static unsigned long constants(int which) {
    switch (which) {
    case 0: return 0;
    case 1: return INT_MAX;
    case 2: return (unsigned long)INT_MAX + 1;
    case 3: return UINT_MAX;
    case 4: return (unsigned long)UINT_MAX + 1;
    case 5: return -1L;
    case 6: return (long)INT_MIN;
    default: return LONG_MIN;
    }
}

int main(void) {
    struct small s = {-1, 255, -2, 65535, -3, UINT_MAX};
    int zeroed = 9;
    volatile double zero = 0;
    double nan = zero / zero;
    volatile int shift = 1;

    if (widened(&s) != -1 + 765 - 10 + 458745 - 33 + 13L * UINT_MAX) return 1;
    if (narrowed_again(&s) != 25500000 - 1000 + 535) return 2;
    if (answers(1, 2, &zeroed) != 1 || zeroed != 0) return 3;
    if (answers(0, 0, &zeroed) != 26 || answers(3, 0, &zeroed) != 20) return 4;
    if (with_floats(1, 1) != 1 || with_floats(1, 2) != 6 || with_floats(nan, 1) != 2) return 5;
    if (choose(0) || choose(-1) || !choose(3) || choose(9)) return 6;
    if (constants(0) || constants(1) != (1UL << 31) - 1 || constants(2) != 1UL << 31) return 7;
    if (constants(3) != (shift + 0UL << 32) - 1 || constants(4) != shift + 0UL << 32) return 8;
    if (~constants(5) || constants(6) != -(1UL << 31) || constants(7) != 1UL << 63) return 9;
    return 0;
}
