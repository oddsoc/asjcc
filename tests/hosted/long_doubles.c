/* Checks long doubles. Returns the number of the failed check. */
#include <float.h>
#include <stdarg.h>
#include <stdio.h>
#include <string.h>

struct one { long double value; };
struct pair { long double value; int count; };
union either { long double value; long parts[2]; };

static long double third = 1.0L / 3;
static const long double table[3] = {1, -2.5f, 1e4000l};
static double biggest = (double)DBL_MAX, infinite = (double)1e3666L;
char size[(int)(2.75L * 2)];

long double add(int a, long double b, double c, long double d) {
    return a + b * c - d;
}

struct one wrap(long double value) {
    struct one result = {value};
    return result;
}

struct pair count(struct pair p, union either e, struct one o) {
    p.value += e.value + o.value;
    p.count++;
    return p;
}

long double sum(int n, ...) {
    long double total = 0;
    va_list args;
    va_start(args, n);
    while (n--) {
        total += va_arg(args, int);
        total += va_arg(args, long double);
        total += va_arg(args, struct one).value;
    }
    va_end(args);
    return total;
}

int main(void) {
    long double one = 1, ten = 10.0L, x = one / ten, *p = &x;
    char text[64];

    /* These need more precision than a double has. */
    if (x == 0.1 || x != 0.1L || (double)x != 0.1) return 1;
    unsigned long big = 18446744073709551615ul;
    long low = -9223372036854775807l;
    long double wide = big, negative = low;
    if (wide != 18446744073709551615.0L || wide - 1 != big - 1) return 2;
    if ((unsigned long)wide != big || (long)negative != low) return 3;

    if (third != one / 3 || table[1] != -2.5L || table[2] < 1e3999L) return 4;
    if (biggest != DBL_MAX || infinite <= DBL_MAX || sizeof size != 5 || sizeof 1.0L != 16) return 5;
    if ((int)-2.9L != -2 || (int)(x * -29) != -2 || (char)ten != 10) return 6;
    if ((float)x != 0.1f || (_Bool)(x - x) || !(_Bool)x) return 7;

    if (add(2, 3, 4, 5) != 9 || wrap(2.5L).value != 2.5L) return 8;
    struct pair c = {1.5L, 6};
    union either e = {2};
    c = count(c, e, wrap(3));
    if (c.value != 6.5L || c.count != 7) return 9;
    if (sum(2, 1, 0.5L, wrap(2), 3, 0.25L, wrap(4)) != 10.75L) return 10;

    /* Results which aren't used mustn't be left behind. */
    for (int i = 0; i < 20; i++) add(1, 2, 3, 4);
    if (add(1, 2, 3, 4) != 3) return 11;

    ++*p;
    x *= 2;
    x -= 0.2L;
    if (x-- != 2 || x != 1 || -x != -1 || !x) return 12;
    long double nan = (x - x) / (x - x), zero = -(x - x);
    if (nan == nan || nan < 1 || nan >= 1 || !(nan != nan) || !nan) return 13;
    if (1 / zero >= 0 || zero || (x > 0 ? 0 : 1)) return 14;

    sprintf(text, "%.20Lg %Lf %d", third, ten, 7);
#if LDBL_MANT_DIG == 64
    if (strcmp(text, "0.33333333333333333334 10.000000 7")) return 15;
#else
    if (strcmp(text, "0.33333333333333333333 10.000000 7")) return 15;
#endif
    if (LDBL_MAX * 2 <= LDBL_MAX || LDBL_EPSILON + 1 == 1) return 16;
    if (LDBL_MIN / 2 == 0) return 17;
    return 0;
}
