/* Compares the results of arithmetic with zero in every way, which needs different
 * flags on some processors. The same thing is done with variables which could change,
 * to compare it with. Returns the number of the failed check. */
#include <limits.h>

static int nr_calls;
static void called(void) { nr_calls++; }

#define DEFINE_CHECK(name, type, unsigned_type, expr)                           \
    static int name(unsigned_type x, unsigned_type y) {                         \
        volatile type stored = (type)(expr);                                    \
        type same = stored;                                                     \
        type a = (type)(expr);                                                  \
        int kind = 0, value = 0;                                                \
        if (a == 0) called(), kind |= 1;                                        \
        type b = (type)(expr);                                                  \
        if (b < 0) kind |= 2;                                                   \
        type c = (type)(expr);                                                  \
        if (c > 0) called(), kind |= 4;                                         \
        type d = (type)(expr);                                                  \
        value += (d <= 0) * 8;                                                  \
        type e = (type)(expr);                                                  \
        value += (e != 0) * 16;                                                 \
        type f = (type)(expr);                                                  \
        value += f >= 0 ? 32 : 0;                                               \
        int wanted = (same == 0) | (same < 0) << 1 | (same > 0) << 2            \
            | (same <= 0) << 3 | (same != 0) << 4 | (same >= 0) << 5;           \
        return (kind | value) == wanted && a == same && f == same;              \
    }                                                                           \
    static int name##_first(unsigned_type x, unsigned_type y) {                 \
        type a = (type)(expr);                                                  \
        return a < 0 ? 1 : a == 0 ? 2 : 3;                                      \
    }                                                                           \
    static int name##_all(unsigned_type x, unsigned_type y) {                   \
        volatile type stored = (type)(expr);                                    \
        return name(x, y)                                                       \
            && name##_first(x, y) == (stored < 0 ? 1 : stored == 0 ? 2 : 3);    \
    }

#define DEFINE_CHECKS(name, type, unsigned_type)                 \
    DEFINE_CHECK(name##_and, type, unsigned_type, x & y)         \
    DEFINE_CHECK(name##_or, type, unsigned_type, x | y)          \
    DEFINE_CHECK(name##_xor, type, unsigned_type, x ^ y)         \
    DEFINE_CHECK(name##_add, type, unsigned_type, x + y)         \
    DEFINE_CHECK(name##_sub, type, unsigned_type, x - y)         \
    DEFINE_CHECK(name##_add_one, type, unsigned_type, x + 1)     \
    DEFINE_CHECK(name##_sub_one, type, unsigned_type, x - 1)     \
    DEFINE_CHECK(name##_mask, type, unsigned_type, x & 4)        \
    DEFINE_CHECK(name##_left, type, unsigned_type, x << 3)       \
    DEFINE_CHECK(name##_right, type, unsigned_type, x >> 5)      \
    DEFINE_CHECK(name##_signed, type, unsigned_type, (type)x >> 5) \
    DEFINE_CHECK(name##_by, type, unsigned_type, x << (y & 7))   \
    DEFINE_CHECK(name##_negated, type, unsigned_type, -x)        \
    static int name(unsigned_type x, unsigned_type y) {          \
        if (!name##_and_all(x, y) || !name##_or_all(x, y)) return 1;            \
        if (!name##_xor_all(x, y) || !name##_add_all(x, y)) return 1;           \
        if (!name##_sub_all(x, y) || !name##_add_one_all(x, y)) return 1;       \
        if (!name##_sub_one_all(x, y) || !name##_mask_all(x, y)) return 1;      \
        if (!name##_left_all(x, y) || !name##_right_all(x, y)) return 1;        \
        if (!name##_signed_all(x, y) || !name##_by_all(x, y)) return 1;         \
        return !name##_negated_all(x, y);                                       \
    }

DEFINE_CHECKS(check_char, signed char, unsigned char)
DEFINE_CHECKS(check_short, short, unsigned short)
DEFINE_CHECKS(check_int, int, unsigned)
DEFINE_CHECKS(check_long, long, unsigned long)

int main(void) {
    unsigned long values[] = {0, 1, 2, 4, 5, 31, 32, 127, 128, 255, 256, 32767,
                              32768, 65535, 65536, INT_MAX, (unsigned long)INT_MIN,
                              UINT_MAX, 1UL << 32, 1UL << 61, LONG_MAX, 1UL << 63,
                              -1UL, -4UL};
    int count = sizeof values / sizeof *values;
    for (int i = 0; i < count; i++) {
        for (int j = 0; j < count; j++) {
            unsigned long x = values[i], y = values[j];
            if (check_char(x, y)) return 1;
            if (check_short(x, y)) return 2;
            if (check_int(x, y)) return 3;
            if (check_long(x, y)) return 4;
        }
    }
    return nr_calls == 0;
}
