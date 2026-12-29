/* Checks division by constants, which can be done by multiplying, against division by
 * variables. Returns the number of the failed check. */
#include <limits.h>

/* The compiler can't tell that this doesn't change. */
#define CHECK(type, x, constant)                                                      \
    do {                                                                              \
        volatile type divisor = (constant);                                           \
        if (x / (type)(constant) != x / divisor || x % (type)(constant) != x % divisor) \
            return 1;                                                                 \
    } while (0)

/* Some of these need a multiplier which is as large as possible. */
#define CHECK_ALL(type, x, max) \
    do {                        \
        CHECK(type, x, 3);      \
        CHECK(type, x, 5);      \
        CHECK(type, x, 6);      \
        CHECK(type, x, 7);      \
        CHECK(type, x, 10);     \
        CHECK(type, x, 14);     \
        CHECK(type, x, 28);     \
        CHECK(type, x, 100);    \
        CHECK(type, x, 125);    \
        CHECK(type, x, 641);    \
        CHECK(type, x, 1000);   \
        CHECK(type, x, 86400);  \
        CHECK(type, x, 1000000007); \
        CHECK(type, x, -7);     \
        CHECK(type, x, max);    \
        CHECK(type, x, max - 1); \
        CHECK(type, x, max / 2); \
        CHECK(type, x, max / 2 + 2); \
        CHECK(type, x, max / 3); \
    } while (0)

static int check_int(int x) { CHECK_ALL(int, x, INT_MAX); return 0; }
static int check_unsigned(unsigned x) { CHECK_ALL(unsigned, x, UINT_MAX); return 0; }
static int check_long(long x) {
    CHECK_ALL(long, x, LONG_MAX);
    CHECK(long, x, 86400000000000);
    return 0;
}
static int check_unsigned_long(unsigned long x) {
    CHECK_ALL(unsigned long, x, ULONG_MAX);
    CHECK(unsigned long, x, 10000000000000000000u);
    return 0;
}

static int check(unsigned long x) {
    if (check_int((int)x)) return 1;
    if (check_unsigned((unsigned)x)) return 2;
    if (check_long((long)x)) return 3;
    if (check_unsigned_long(x)) return 4;
    return 0;
}

static int small_types(void) {
    for (int i = SCHAR_MIN; i <= UCHAR_MAX; i++) {
        volatile int seven = 7;
        signed char c = i;
        unsigned char u = i;
        short s = i * 100;
        if (c / 7 != c / seven || u % 7 != u % seven || s / 7 != s / seven) return 1;
        c /= 7;
        if (c != (signed char)i / seven) return 2;
    }
    return 0;
}

static int to_digits(unsigned long value, char *text) {
    int len = 0;
    do {
        text[len++] = '0' + value % 10;
        value /= 10;
    } while (value);
    return len;
}

int main(void) {
    unsigned long x = 88172645463325252;
    int failed;
    char text[20];

    for (int shift = 0; shift < 64; shift++)
        for (int near = -8; near <= 8; near++)
            if ((failed = check((1UL << shift) + near)) || (failed = check(-(1UL << shift) + near)))
                return failed;
    for (unsigned long i = 0; i < 300; i++) {
        unsigned long multiple = ULONG_MAX / 7 - i;
        if ((failed = check(multiple * 7)) || (failed = check(multiple * 7 - 1))) return failed;
        if ((failed = check(i * 1000)) || (failed = check(i * 1000 - 1))) return failed;
    }
    for (int i = 0; i < 2000; i++) {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        if ((failed = check(x >> i % 64))) return failed;
    }
    if (small_types()) return 5;
    if (to_digits(ULONG_MAX, text) != 20 || text[0] != '5' || text[19] != '1') return 6;
    return 0;
}
