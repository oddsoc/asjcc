/* Checks tests which have already been answered by another one. Returns the number of
 * the failed check. */
#include <limits.h>
#include <stddef.h>

/* Which of six comparisons are true, after finding out one thing. */
#define ANSWERS(a, b) \
    ((a < b) | (a <= b) << 1 | (a == b) << 2 | (a != b) << 3 | (a >= b) << 4 | (a > b) << 5)

/* The same, but the compiler can't know anything about it. */
#define DEFINE_COMPARE(name, type)                                       \
    static int name##_really(volatile type a, volatile type b) {         \
        return ANSWERS(a, b);                                            \
    }                                                                    \
    static int name(type a, type b) {                                    \
        int real = name##_really(a, b);                                  \
        if (a < b) { if (ANSWERS(a, b) != real) return 1; }              \
        else if (ANSWERS(a, b) != real) return 2;                        \
        if (a <= b) { if (ANSWERS(b, a) != name##_really(b, a)) return 3; } \
        else if (ANSWERS(a, b) != real) return 4;                        \
        if (a == b) { if (ANSWERS(a, b) != real) return 5; }             \
        else if (ANSWERS(a, b) != real) return 6;                        \
        if (!(a > b)) { if (ANSWERS(a, b) != real) return 7; }           \
        else if (ANSWERS(b, a) != name##_really(b, a)) return 8;         \
        if (a >= 5) {                                                    \
            if (ANSWERS(a, 4) != name##_really(a, 4)) return 9;          \
            if (ANSWERS(a, 5) != name##_really(a, 5)) return 10;         \
            if (ANSWERS(a, 6) != name##_really(a, 6)) return 11;         \
        } else {                                                         \
            if (ANSWERS(a, 4) != name##_really(a, 4)) return 12;         \
            if (ANSWERS(a, 5) != name##_really(a, 5)) return 13;         \
            if (ANSWERS(6, a) != name##_really(6, a)) return 14;         \
        }                                                                \
        if (a) { if (!a || a == 0 || !(a != 0)) return 15; }             \
        else if (a || a != 0) return 16;                                 \
        return 0;                                                        \
    }

DEFINE_COMPARE(ints, int)
DEFINE_COMPARE(unsigneds, unsigned)
DEFINE_COMPARE(longs, long)
DEFINE_COMPARE(chars, signed char)
DEFINE_COMPARE(doubles, double)

/* One of these being smaller says nothing about the other. */
static int mixed(int a) {
    unsigned b = a;
    if (a < 5) return b < 5u ? 1 : 2;
    return b < 5u ? 3 : 4;
}

static int changed_in_loop(int n) {
    int times = 0;
    while (n > 0) {
        if (n > 10) n -= 7;
        n--;
        if (n > 0) times++;
        if (n == 3) n = -1;
    }
    return times * 10 + (n < 0);
}

static int is_between(int x, int low, int high) { return x >= low && x < high; }
static int is_outside(int x, int low, int high) { return !is_between(x, low, high) || x == 3; }

static int with_functions(int x) {
    int total = 0;
    if (is_between(x, 0, 10)) total += 1;
    if (!is_between(x, 0, 5)) total += 2;
    if (is_outside(x, 0, 10)) total += 4;
    if (is_between(x, 0, 10) && is_outside(x, 2, 4)) total += 8;
    return total;
}

/* What's decided is also used later. */
static int used_later(int x) {
    int flag = x > 3 ? 1 : 0;
    if (flag) x += 10;
    return x * 2 + flag;
}

static int in_loop(const int *items, int n) {
    int found = 0, last = 0;
    for (int i = 0; i < n; i++) {
        int state = items[i] < 0 ? 0 : items[i] < 5 ? 1 : 2;
        switch (state) {
        case 0: continue;
        case 1: last += items[i]; break;
        case 2: found++; if (found > 2) goto done;
        }
        if (state == 1 && last > 5) break;
    }
done:
    return found * 100 + last;
}

/* A loop which can be entered in two places. */
static int two_ways_in(int a, int n) {
    int total = 0, first = 1;
    if (a) goto middle;
    while (n > 0) {
        first = 0;
        total += 10;
    middle:
        if (first) total += 1;
        n--;
        first = 1;
    }
    return total;
}

static int pointers(int *p) {
    if (!p) return p == NULL ? 1 : 2;
    if (p != NULL && p) return *p;
    return 3;
}

/* This is done differently if the last bit is set. */
static double to_double(unsigned long value) {
    if (value == 0) return 0;
    return value;
}

int main(void) {
    int ends[] = {0, 1, 3, 4, 5, 6, 7, -1, -5, 100, INT_MAX, INT_MIN};
    int items[] = {-1, 7, 2, 9, 1, 8, 4}, few[] = {3, -2, 4, 9};
    int nr_ends = sizeof ends / sizeof *ends, x = 42;

    for (int i = 0; i < nr_ends; i++)
        for (int j = 0; j < nr_ends; j++) {
            int a = ends[i], b = ends[j];
            if (ints(a, b)) return 1;
            if (unsigneds(a, b)) return 2;
            if (longs((long)a << 20, b)) return 3;
            if (chars(a, b)) return 4;
            if (doubles(a, b)) return 5;
        }
    /* Nothing is less than, equal to or greater than this. */
    volatile double zero = 0;
    double nan = zero / zero;
    if (doubles(nan, 1) || doubles(1, nan)) return 6;
    if (mixed(3) != 1 || mixed(-3) != 2 || mixed(7) != 4) return 7;
    if (changed_in_loop(20) != 31) return 8;
    if (with_functions(3) != 13 || with_functions(7) != 11 || with_functions(12) != 6) return 9;
    if (used_later(3) != 6 || used_later(4) != 29) return 10;
    if (in_loop(items, 7) != 303 || in_loop(few, 4) != 7) return 11;
    if (two_ways_in(1, 3) != 21 || two_ways_in(0, 2) != 20) return 12;
    if (pointers(&x) != 42 || pointers(NULL) != 1) return 13;
    if (to_double(ULONG_MAX) != 18446744073709551616.0 || to_double(6) != 6) return 14;
    return 0;
}
