/* Finds elements of arrays from an index with a constant added. The same thing is done
 * with variables which could change, to compare it with. Returns the number of the
 * failed check. */
#include <limits.h>

struct item { int a; short b; char c[6]; };

static int ints[64];
static struct item items[64];
static unsigned char bytes[300];
static int grid[8][8];

static int neighbours(int *p, int i) {
    return p[i - 1] * 100 + p[i] * 10 + p[i + 1];
}

static int items_near(struct item *p, long i) {
    return p[i + 2].b + p[i - 2].b * 3 + p[i].c[1] + p[1 + i].c[i - 7];
}

static int by_unsigned(int *p, unsigned i) { return p[i + 1] + p[i - 3u]; }

static int by_unsigned_long(int *p, unsigned long i) { return p[i - 1] + p[i + 4]; }

static int by_char(unsigned char *p, unsigned char i) {
    /* The first index is an int, so is more than 255. */
    return p[i + 1] * 1000 + p[(unsigned char)(i + 1)];
}

static int in_grid(int y, int x) {
    return grid[y - 1][x] + grid[y + 1][x] + grid[y][x - 1] + grid[y][x + 1];
}

static int far_away(unsigned char *p, int i) { return p[i - 2047] + p[i - 2048]; }

/* The sum is used for more than an index. */
static int counted(int *p, int i, int *last) {
    int total = 0;
    while (p[++i] < 20) total += p[i];
    *last = i;
    int j = i + 1;
    return total * 100 + p[j] + j;
}

static void store(int *p, int i, int value) {
    p[i + 1] = value;
    p[i] = p[i + 1] + 1;
    p[i - 1] = p[i] + p[i + 1];
}

static void insert(int *p, int n, int value) {
    int i = n;
    for (; i > 0 && p[i - 1] > value; i--) p[i] = p[i - 1];
    p[i] = value;
}

static int *address(int *p, int i) { return &p[i + 5]; }

int main(void) {
    static unsigned char large[5000];
    for (int i = 0; i < 64; i++) {
        ints[i] = i % 10;
        items[i].b = i;
        for (int j = 0; j < 6; j++) items[i].c[j] = i + j;
        grid[i / 8][i % 8] = i;
    }
    for (int i = 0; i < 300; i++) bytes[i] = i * 7;
    for (int i = 0; i < 5000; i++) large[i] = i * 13;

    for (int i = 1; i < 63; i++) {
        volatile int before = i - 1, after = i + 1;
        if (neighbours(ints, i) != ints[before] * 100 + ints[i] * 10 + ints[after])
            return 1;
    }
    volatile int seven = 7;
    if (items_near(items, seven) != 9 + 15 + 8 + 8) return 2;
    if (by_unsigned(ints, seven) != 8 + 4) return 3;
    /* This goes round to the start. */
    if (by_unsigned(ints + 4, seven - 4u) != 8 + 4) return 4;
    volatile unsigned largest = UINT_MAX;
    if (largest + 1 != 0 || ints[largest + 6] != 5) return 5;
    if (by_unsigned_long(ints + 8, seven - 8UL) != 6 + 1) return 6;
    if (by_char(bytes, 255) != (unsigned char)(256 * 7) * 1000) return 7;
    if (by_char(bytes, 9) != 70 * 1000 + 70) return 8;
    if (in_grid(3, 4) != 20 + 36 + 27 + 29) return 9;
    if (far_away(large, 4000) != (unsigned char)(1953 * 13) + (unsigned char)(1952 * 13))
        return 10;

    int values[] = {1, 2, 3, 40, 5}, last;
    if (counted(values, -1, &last) != 609 || last != 3) return 11;
    store(values, 1, 6);
    if (values[0] != 13 || values[1] != 7 || values[2] != 6) return 12;

    int sorted[8];
    for (int i = 0; i < 8; i++) insert(sorted, i, i * 5 % 8);
    for (int i = 0; i < 8; i++)
        if (sorted[i] != i) return 13;
    if (address(ints, -5) != ints || address(ints, 3) - ints != 8) return 14;
    return 0;
}
