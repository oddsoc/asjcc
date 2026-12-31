/* Checks operations which undo each other, and the opposites of comparisons. The same
 * thing is done with variables which could change, to compare it with. Returns the
 * number of the failed check. */
#include <limits.h>

static int g;

#define DEFINE_CHECK(name, type)                                \
    static int name(type x, type y) {                           \
        volatile type vx = x, vy = y;                           \
        int zero = vx == 0, equal = vx == vy, less = vx < vy;   \
        int more = vx > vy;                                     \
        int no = !x, yes = !!x, no_again = !!!x;                \
        if (no != zero || yes != 1 - zero || no_again != zero)  \
            return 1;                                           \
        if (!(x == y) != 1 - equal || !(x != y) != equal)       \
            return 2;                                           \
        if (!(x < y) != 1 - less || !(x > y) != 1 - more)       \
            return 3;                                           \
        if (!(x <= y) != more || !(x >= y) != less) return 4;   \
        if (!!(x < y) != less || !!(x == y) != equal) return 5; \
        if (!!(x && y) != (vx != 0 && vy != 0)) return 6;       \
        return 0;                                               \
    }

DEFINE_CHECK(check_char, signed char)
DEFINE_CHECK(check_unsigned_char, unsigned char)
DEFINE_CHECK(check_short, short)
DEFINE_CHECK(check_int, int)
DEFINE_CHECK(check_unsigned, unsigned)
DEFINE_CHECK(check_long, long)
DEFINE_CHECK(check_unsigned_long, unsigned long)
DEFINE_CHECK(check_float, float)
DEFINE_CHECK(check_double, double)

static int undone(int x, long y, unsigned char z) {
    volatile int vx = x;
    volatile long vy = y;
    volatile unsigned char vz = z;
    if (~~x != vx || -(-(unsigned)x) != (unsigned)vx) return 1;
    if (~~y != vy || -(-(unsigned long)y) != (unsigned long)vy) return 2;
    if (~~z != vz || (unsigned char)~(unsigned char)~z != vz) return 3;
    if ((unsigned)~(int)~(unsigned)x != (unsigned)vx) return 4;
    if (-~x != (int)((unsigned)vx + 1)) return 5;
    return 0;
}

static int pointers(int *p, int *q) {
    int is_set = !!p, is_null = !p, differ = !(p == q);
    return is_set * 4 + is_null * 2 + differ;
}

/* Something which has changed since can't be looked at again. */
static int change(void) { g++; return 0; }
static int changed(int *p) {
    int no = !*p;
    *p = 5;
    int was_set = !no;
    int same = g == 1;
    change();
    return was_set * 2 + !same;
}

static int nans(double x, double y, float z) {
    if (!(x < y) != 1 || !(x > y) != 1 || !(x <= y) != 1) return 1;
    if (!(x >= y) != 1 || !(x == x) != 1 || !(x != x) != 0) return 2;
    if (!(z < 1) != 1 || !(z >= 1) != 1 || !!z != 1) return 3;
    return 0;
}

int main(void) {
    long values[] = {0, 1, -1, 2, 255, 256, 65536, INT_MAX, INT_MIN, 1L << 32,
                     LONG_MAX, LONG_MIN};
    int count = sizeof values / sizeof *values;
    for (int i = 0; i < count; i++) {
        for (int j = 0; j < count; j++) {
            long x = values[i], y = values[j];
            if (check_char(x, y) || check_unsigned_char(x, y)) return 1;
            if (check_short(x, y) || check_int(x, y)) return 2;
            if (check_unsigned(x, y) || check_long(x, y)) return 3;
            if (check_unsigned_long(x, y)) return 4;
            if (check_float(x, y) || check_double(x, y)) return 5;
            if (undone(x, y, x)) return 6;
        }
    }

    int a, b;
    if (pointers(&a, &a) != 4 || pointers(&a, &b) != 5) return 7;
    if (pointers(0, 0) != 2 || pointers(0, &a) != 3) return 8;

    g = 1;
    a = 0;
    if (changed(&a) != 0 || g != 2) return 9;
    if (changed(&a) != 3) return 10;

    volatile double zero = 0;
    if (nans(zero / zero, 1, zero / zero)) return 11;
    if (nans(zero / zero, zero / zero, zero / zero)) return 12;
    return 0;
}
