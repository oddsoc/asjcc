/* Checks loops which go through things that are further apart than an instruction can
 * step over by itself. Returns the number of the failed check. */
#include <stddef.h>

struct item { int a; long b; char text[11]; };

static struct item items[10];
static int grid[6][5];

static void fill(void) {
    for (int i = 0; i < 10; i++) {
        items[i].a = i;
        items[i].b = i * 100L;
        items[i].text[i % 11] = 'a' + i;
    }
    for (int y = 0; y < 6; y++)
        for (int x = 0; x < 5; x++) grid[y][x] = y * 10 + x;
}

static long forwards(const struct item *i, int from, int to) {
    long total = 0;
    for (int n = from; n < to; n++) total += i[n].a + i[n].b;
    return total;
}

static long backwards(const struct item *i, int from) {
    long total = 0;
    for (int n = from; n >= 0; n -= 3) total = total * 10 + i[n].a;
    return total;
}

static int column(int x) {
    int total = 0;
    for (int y = 0; y < 6; y++) total += grid[y][x];
    return total;
}

static int diagonal(void) {
    int total = 0;
    for (int i = 0; i < 5; i++) total = total * 3 + grid[i][i] - grid[5 - i][4 - i];
    return total;
}

/* This would point outside the array if it wasn't checked first. */
static int checked(int from, int to) {
    int total = 0;
    for (int n = from; n < to; n++) {
        if (n < 0 || n >= 10) continue;
        total += items[n].a;
    }
    return total;
}

/* The counter is used in more than one way, and after it's changed. */
static long several(const struct item *i, int n) {
    long total = 0;
    int k = 0;
    while (k < n) {
        total += i[k].a * 2;
        k++;
        total += i[k].b + k;
        if (total > 100000) break;
    }
    return total + k;
}

static int unsigned_counter(unsigned from, int times) {
    int total = 0;
    for (unsigned n = from; times > 0; n++, times--) total += items[n + 2].a;
    return total;
}

static long long_counter(long n) {
    long total = 0;
    for (long i = 1; i < n; i += 2) total += items[i].b;
    return total;
}

static int moving_rows(int rows) {
    int total = 0;
    int (*row)[5] = grid;
    for (int y = 0; y < rows; y++, row++)
        for (int x = 0; x < 5; x++) total += (*row)[x] * (y + 1) + row[0][4 - x];
    return total;
}

static int never(struct item *i, int n) {
    int total = 1;
    for (int k = 0; k < n; k++) total += i[k * 7].a;
    return total;
}

static void swap_all(void) {
    for (int i = 0, j = 9; i < j; i++, j--) {
        struct item item = items[i];
        items[i] = items[j];
        items[j] = item;
    }
}

int main(void) {
    fill();
    if (forwards(items, 0, 10) != 4545 || forwards(items, 7, 9) != 1515) return 1;
    if (forwards(items, 5, 5) != 0 || forwards(NULL, 0, -3) != 0) return 2;
    if (backwards(items, 9) != 9630 || backwards(items, 1) != 1) return 3;
    if (column(3) != 168) return 4;
    if (diagonal() != -54 * 81 - 32 * 27 - 10 * 9 + 12 * 3 + 34) return 5;
    if (checked(-1000, 1000) != 45 || checked(-5, 3) != 3) return 6;
    if (several(items, 9) != 72 + 4500 + 45 + 9) return 7;
    if (unsigned_counter(-2u, 4) != 6) return 8;
    if (long_counter(10) != 2500) return 9;
    if (moving_rows(2) != 10 + 120 + 70) return 10;
    if (never(NULL, 0) != 1 || never(items, 2) != 8) return 11;
    swap_all();
    if (items[0].a != 9 || items[9].b != 0 || items[3].text[6] != 'g') return 12;
    return 0;
}
