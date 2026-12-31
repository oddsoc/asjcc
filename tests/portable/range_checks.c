/* Checks whether numbers are in ranges, which only takes one comparison. The same thing
 * is done with variables which could change, to compare it with. Returns the number of
 * the failed check. */
#include <limits.h>

static int nr_calls;
static int called(void) { nr_calls++; return 1; }

#define DEFINE_CHECK(name, type, low, high)                               \
    static int name(type x) {                                             \
        volatile type lowest = (low), highest = (high);                   \
        int is_low = x < lowest, is_high = x > highest;                   \
        int wanted = !is_low && !is_high;                                 \
        int value = x >= (low) && x <= (high);                            \
        int other_way = (high) >= x && (low) <= x;                        \
        int outside = x < (low) || x > (high);                            \
        int choice = 0, kept = 7;                                         \
        if (x >= (low) && x <= (high)) called(), choice = 1;              \
        if (x > (high) || x < (low)) called(), kept = 8;                  \
        else choice += 2;                                                 \
        int open = x > (low) && x < (high);                               \
        int differs = x < (low) ? 1 : x > (high) ? 2 : 3;                 \
        return value == wanted && other_way == wanted                     \
            && outside == !wanted && choice == wanted * 3                 \
            && kept == 8 - wanted                                         \
            && open == (x > lowest && x < highest)                        \
            && differs == (is_low ? 1 : is_high ? 2 : 3);                 \
    }

#define DEFINE_CHECKS(name, type, min, max)            \
    DEFINE_CHECK(name##_0, type, '0', '9')             \
    DEFINE_CHECK(name##_1, type, 0, 100)               \
    DEFINE_CHECK(name##_2, type, 5, 5)                 \
    DEFINE_CHECK(name##_3, type, 9, 5)                 \
    DEFINE_CHECK(name##_4, type, min, 7)               \
    DEFINE_CHECK(name##_5, type, 7, max)               \
    DEFINE_CHECK(name##_6, type, min, max)             \
    DEFINE_CHECK(name##_7, type, (type)-3, (type)3)    \
    DEFINE_CHECK(name##_8, type, (type)-9, (type)-4)   \
    DEFINE_CHECK(name##_9, type, max - 1, max)         \
    static int name(type x) {                          \
        return name##_0(x) && name##_1(x) && name##_2(x) && name##_3(x)    \
            && name##_4(x) && name##_5(x) && name##_6(x) && name##_7(x)    \
            && name##_8(x) && name##_9(x);             \
    }

DEFINE_CHECKS(check_char, signed char, SCHAR_MIN, SCHAR_MAX)
DEFINE_CHECKS(check_unsigned_char, unsigned char, 0, UCHAR_MAX)
DEFINE_CHECKS(check_short, short, SHRT_MIN, SHRT_MAX)
DEFINE_CHECKS(check_int, int, INT_MIN, INT_MAX)
DEFINE_CHECKS(check_unsigned, unsigned, 0, UINT_MAX)
DEFINE_CHECKS(check_long, long, LONG_MIN, LONG_MAX)
DEFINE_CHECKS(check_unsigned_long, unsigned long, 0, ULONG_MAX)

/* The two comparisons don't have the same sign, or aren't of the same thing. */
static int mixed(int x, int y) {
    volatile int vx = x, vy = y;
    volatile unsigned ux = x;
    if ((x >= 5 && (unsigned)x <= 3000000000u) != (vx >= 5 && ux <= 3000000000u))
        return 0;
    if ((x >= -5 && (unsigned)x <= 9u) != (vx >= -5 && ux <= 9u)) return 0;
    if ((x >= 5 && y <= 9) != (vx >= 5 && vy <= 9)) return 0;
    return (x >= 5 && (long)x <= 9L) == (vx >= 5 && vx <= 9);
}

/* Something is done between the two. */
static int between(int x) {
    int before = nr_calls;
    int is_in = x >= 5 && called() && x <= 9;
    return is_in == (x == 5 || x == 6 || x == 7 || x == 8 || x == 9)
        && nr_calls == before + (x < 5 ? 0 : 1);
}

static int count_words(const char *text) {
    int words = 0, in_word = 0;
    for (; *text; text++) {
        if ((*text >= 'a' && *text <= 'z') || (*text >= 'A' && *text <= 'Z')
            || (*text >= '0' && *text <= '9')) {
            if (!in_word) words++;
            in_word = 1;
        } else {
            in_word = 0;
        }
    }
    return words;
}

static int number(const char *text) {
    int value = 0;
    while (*text >= '0' && *text <= '9') value = value * 10 + (*text++ - '0');
    return value;
}

int main(void) {
    long starts[] = {0, '0', '9', 100, SCHAR_MIN, SHRT_MIN, SHRT_MAX, INT_MIN,
                     INT_MAX, 3000000000, UINT_MAX, LONG_MIN + 12, LONG_MAX - 12};
    for (int i = 0; i < (int)(sizeof starts / sizeof *starts); i++) {
        for (int j = -12; j <= 12; j++) {
            long x = starts[i] + j;
            if (!check_char(x) || !check_unsigned_char(x)) return 1;
            if (!check_short(x) || !check_int(x)) return 2;
            if (!check_unsigned(x) || !check_long(x)) return 3;
            if (!check_unsigned_long(x)) return 4;
            if (!mixed(x, j) || !between(x)) return 5;
        }
    }
    if (count_words("One, two2 [3] `four` {five}@/:") != 5) return 6;
    if (number("4096:") != 4096 || number("/12") != 0) return 7;
    return nr_calls == 0;
}
