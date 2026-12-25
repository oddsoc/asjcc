/* Checks asjcc's own headers, which are found with -Iinclude. Returns the
 * number of the failed check. */
#include <float.h>
#include <iso646.h>
#include <stdalign.h>
#include <stdarg.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdnoreturn.h>

#ifndef __ASJCC_STDDEF_H
#error "these aren't asjcc's headers"
#endif

struct item { char tag; double value; };

static int total(int count, ...) {
    va_list args, again;
    int sum = 0;
    va_start(args, count);
    va_copy(again, args);
    for (int i = 0; i < count; i++)
        sum += va_arg(args, int);
    for (int i = 0; i < count; i++)
        sum += va_arg(again, int);
    va_end(again);
    va_end(args);
    return sum;
}

/* Halves a value until it's zero, and returns the last one before that. */
static float smallest_float(void) {
    float f = 1.0f;
    while (f / 2 > 0) f /= 2;
    return f;
}
static double smallest_double(void) {
    double d = 1.0;
    while (d / 2 > 0) d /= 2;
    return d;
}
static long double smallest_long_double(void) {
    long double l = 1.0L;
    while (l / 2 > 0) l /= 2;
    return l;
}

int main(void) {
    size_t size = -1;
    ptrdiff_t diff = -1;
    wchar_t wide = -1;
    int *none = NULL;
    bool yes = 5;
    float f = 1.0f + FLT_EPSILON;
    double d = 1.0 + DBL_EPSILON;
    long double l = 1.0L + LDBL_EPSILON;

    if (size < 0 || sizeof(size) != 8) return 1;
    if (diff > 0 || sizeof(diff) != 8) return 2;
    if (wide > 0 || sizeof(wide) != 4) return 3;
    if (none) return 4;
    if (sizeof(max_align_t) != 32 || alignof(max_align_t) != 16) return 5;
    if (offsetof(struct item, value) != 8) return 6;
    if (yes != true || false || sizeof(bool) != 1) return 7;
    if (total(3, 1, 2, 3) != 12) return 8;
    if (not yes or (6 bitand 3) not_eq 2) return 9;

    if (f == 1.0f || (float)(1.0f + FLT_EPSILON / 2) != 1.0f) return 10;
    if (d == 1.0 || 1.0 + DBL_EPSILON / 2 != 1.0) return 11;
    if (l == 1.0L || 1.0L + LDBL_EPSILON / 2 != 1.0L) return 12;
    if (smallest_float() != FLT_TRUE_MIN) return 13;
    if (smallest_double() != DBL_TRUE_MIN) return 14;
    if (smallest_long_double() != LDBL_TRUE_MIN) return 15;
    if (FLT_MIN / FLT_TRUE_MIN != 1 << (FLT_MANT_DIG - 1)) return 16;
    if (DBL_MIN / DBL_TRUE_MIN != 1L << (DBL_MANT_DIG - 1)) return 17;
    if (LDBL_MIN / LDBL_TRUE_MIN != 1UL << (LDBL_MANT_DIG - 1)) return 18;
    if (FLT_MAX == FLT_MAX * 2 || DBL_MAX == DBL_MAX * 2) return 19;
    if (LDBL_MAX == LDBL_MAX * 2) return 20;
    return 0;
}
