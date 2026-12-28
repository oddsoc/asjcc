/* Checks arithmetic with constants which there's a quicker way to do. The same thing
 * is done with variables which could change, to compare it with. Returns the number of
 * the failed check. */
#include <limits.h>

#define CHECK(type, op, constant)                                                   \
    do {                                                                            \
        volatile type divisor = (constant);                                         \
        if ((type)(x op (type)(constant)) != (type)(x op divisor)) return __LINE__; \
        if ((type)((type)(constant) op x) != (type)(divisor op x)) return __LINE__; \
    } while (0)

#define CHECK_POWERS(type, op)  \
    do {                        \
        CHECK(type, op, 1);     \
        CHECK(type, op, 2);     \
        CHECK(type, op, 4);     \
        CHECK(type, op, 64);    \
        CHECK(type, op, 4096);  \
        CHECK(type, op, 3);     \
        CHECK(type, op, 10);    \
        CHECK(type, op, 1 << 30); \
    } while (0)

#define DEFINE_CHECKS(name, type)                     \
    static int name(type x) {                         \
        CHECK_POWERS(type, /);                        \
        CHECK_POWERS(type, %);                        \
        return 0;                                     \
    }

DEFINE_CHECKS(check_int, int)
DEFINE_CHECKS(check_unsigned, unsigned)
DEFINE_CHECKS(check_long, long)
DEFINE_CHECKS(check_unsigned_long, unsigned long)

/* These can't overflow. */
#define DEFINE_PRODUCTS(name, type)                   \
    static int name(type x) {                         \
        CHECK_POWERS(type, *);                        \
        CHECK_POWERS(type, +);                        \
        CHECK_POWERS(type, &);                        \
        CHECK_POWERS(type, |);                        \
        CHECK_POWERS(type, ^);                        \
        CHECK(type, *, 0);                            \
        CHECK(type, *, -1);                           \
        CHECK(type, &, 0);                            \
        CHECK(type, &, -1);                           \
        CHECK(type, |, 0);                            \
        CHECK(type, ^, -1);                           \
        CHECK(type, +, 0);                            \
        CHECK(type, -, 0);                            \
        return 0;                                     \
    }

DEFINE_PRODUCTS(check_products, unsigned)
DEFINE_PRODUCTS(check_long_products, unsigned long)

static int negative(int x, long y) {
    volatile int by = -4, lowest = INT_MIN;
    if (x / -4 != x / by || x % -4 != x % by || x / -1 != -x) return 1;
    if (x / INT_MIN != x / lowest || x % INT_MIN != x % lowest) return 2;
    if (y / LONG_MIN != 0 || y % LONG_MIN != y) return 3;
    if (x * -2 != x * (by + 2)) return 4;
    volatile long wide = 1L << 40;
    unsigned long z = y;
    if (y / (1L << 40) != y / wide || y % (1L << 40) != y % wide) return 5;
    if (z / (1L << 40) != z / (unsigned long)wide) return 6;
    if (z % (1UL << 63) != (z & ~(1UL << 63)) || z / (1UL << 63) != z >> 63) return 7;
    return 0;
}

struct sixteen { long a, b; };

static long distances(char *a, char *b, struct sixteen *c, struct sixteen *d) {
    return (b - a) * 1000 + (d - c);
}

static int count;
static int counted(void) { return ++count; }

static void set(int *ptr, int value) { *ptr = value; }

/* Once nothing uses its address, x is only a value, even though it's set often. */
static int often_set(int n) {
    int x = 1, total = 0;
    for (int i = 0; i < n; i++) {
        set(&x, x * 2 + i / 4);
        if (i % 2) set(&x, x - i);
        total += x;
    }
    return total;
}

int main(void) {
    long values[] = {1, 2, 3, 5, 7, 8, 63, 64, 65, 4095, 4096, 99999, INT_MAX,
                     (long)INT_MAX + 1, UINT_MAX, 1L << 40, LONG_MAX};

    for (int i = 0; i < (int)(sizeof values / sizeof *values); i++) {
        long x = values[i];
        if ((int)x != 0 && (int)x != INT_MIN) {
            if (check_int(x) || check_int(-(int)x)) return 1;
            if (check_unsigned(x) || check_unsigned(-x)) return 2;
        }
        if (check_long(x) || check_long(-x)) return 3;
        if (check_unsigned_long(x) || check_unsigned_long(-x)) return 4;
        if (check_products(x) || check_products(-x)) return 5;
        if (check_long_products(x) || check_long_products(-x)) return 6;
    }
    if (check_int(INT_MIN) || check_long(LONG_MIN)) return 7;
    if (negative(9, 9) || negative(-9, -9) || negative(8, LONG_MAX)) return 8;

    char text[20];
    struct sixteen items[9];
    volatile int idx = 5;
    items[idx].b = 6;
    if (distances(text, text + 7, items + 8, items + 3) != 6995) return 9;
    if (items[5].b != 6 || &items[idx] - items != 5) return 10;

    if (often_set(6) != 73) return 12;

    /* The other side still has to be run. */
    if (counted() * 0 + (counted() & 0) + counted() % 1 != 0 || count != 3) return 11;
    return 0;
}
