/* Checks loops which do some of the same things each time round. Returns the number of
 * the failed check. */
#include <stddef.h>

struct list { int length, *items; };

static int simple(int a, int b, int n) {
    int total = 0;
    for (int i = 0; i < n; i++) total += (a * b + 3) ^ i;
    return total;
}

/* These loops might not do what would trap. */
static int divided(int a, int b, int n) {
    int total = 0;
    for (int i = 0; i < n; i++) total += a / b + a % 7 + a / 3;
    return total;
}

static int guarded(int *ptr, int by, int n) {
    int total = 0;
    for (int i = 0; i < n; i++) {
        if (ptr) total += *ptr;
        if (by) total += 100 / by;
    }
    return total;
}

static int never_run(const struct list *l, int n) {
    int total = 0;
    while (n-- > 0) total += l->length + l->items[0];
    return total;
}

static int sum(const struct list *l) {
    int total = 0;
    for (int i = 0; i < l->length; i++) total += l->items[i];
    return total;
}

/* The length changes on the way. */
static int shrinking(struct list *l) {
    int times = 0;
    for (int i = 0; i < l->length; i++) {
        l->items[i] = 0;
        times++;
    }
    return times;
}

static void shorten(struct list *l) { l->length--; }
static void (*volatile shorten_later)(struct list *) = shorten;
static int with_calls(struct list *l) {
    int times = 0;
    for (int i = 0; i < l->length; i++, times++) shorten_later(l);
    return times;
}

static int nested(int a, int b, int n) {
    int total = 0;
    for (int i = 0; i < n; i++)
        for (int j = 0; j < n; j++) {
            if (j == a) continue;
            for (int k = 0; k < 2; k++) total += (a * b) + (i * a + b) + j * b;
            if (total > 10000) break;
        }
    return total;
}

/* What a loop sets is also used after it. */
static int used_after(int a, int n) {
    int last = -1, i = 0;
    do {
        last = a * 5;
        i++;
    } while (i < n);
    return last + i;
}

static int swapped(int a, int b, int n) {
    while (n-- > 0) {
        int c = a;
        a = b;
        b = c;
    }
    return a * 10 + b;
}

static int with_jumps(int a, int n) {
    int i = 0, total = 0;
    if (a > 100) goto middle;
again:
    total += a * 3;
middle:
    total += a + 1;
    if (++i < n) goto again;
    return total;
}

static volatile int ticks = 5;
static int volatile_reads(void) {
    int times = 0;
    while (ticks > 0) {
        ticks--;
        times++;
    }
    return times;
}

static double floating(double x, double y, int n) {
    double total = 0;
    for (int i = 0; i < n; i++) total += x / y + x * y;
    return total;
}

/* The rows stay the same, but not always which one it is. */
static int grid[4][3];
static int rows(int y, int n) {
    int total = 0;
    for (int x = 0; x < 3; x++) grid[y][x] = y * 10 + x;
    for (int i = 0; i < n; i++) {
        int *row = grid[y];
        for (int x = 0; x < 3; x++) total += grid[y][x] * row[2 - x] + grid[i][x];
    }
    return total;
}

int main(void) {
    int items[] = {1, 2, 3, 4, 5};
    struct list list = {5, items}, bad = {3, &bad.length};

    if (simple(2, 3, 4) != 38) return 1;
    if (divided(20, 0, 0) != 0 || divided(20, 4, 2) != 34) return 2;
    if (guarded(NULL, 0, 3) != 0 || guarded(items, 50, 3) != 9) return 3;
    if (never_run(NULL, 0) != 0 || never_run(&list, 2) != 12) return 4;
    if (sum(&list) != 15) return 5;
    if (shrinking(&bad) != 1 || bad.length != 0) return 6;
    if (with_calls(&list) != 3 || list.length != 2) return 7;
    if (nested(1, 2, 3) != 84) return 8;
    if (used_after(3, 4) != 19 || used_after(3, 0) != 16) return 9;
    if (swapped(1, 2, 3) != 21 || swapped(1, 2, 4) != 12) return 10;
    if (with_jumps(2, 3) != 27 || with_jumps(101, 2) != 507) return 11;
    if (volatile_reads() != 5) return 12;
    if (floating(3, 2, 2) != 15) return 13;
    if (rows(1, 2) != 2 * (120 + 121 + 120) + 33) return 14;
    return 0;
}
