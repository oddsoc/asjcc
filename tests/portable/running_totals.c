/* Checks loops which change something in memory each time round, when other things could
 * be using it too. Returns the number of the failed check. */
#include <stddef.h>

struct stats { int count; long sum; int *items; short small; unsigned char byte; };
union number { int i; unsigned char bytes[4]; };

static int total, other, grid[4][4];
static double values[8];

static int named(int n) {
    total = 5;
    for (int i = 0; i < n; i++) total += i;
    return total;
}

static void members(struct stats *s, int n) {
    for (int i = 0; i < n; i++) {
        s->count++;
        s->sum += i * 2;
        s->small += 1000;
        s->byte += 100;
    }
}

/* What's read could be the total itself. */
static int overlapping(int *sum, const int *items, int n) {
    for (int i = 0; i < n; i++) *sum += items[i];
    return *sum;
}

static int through_member(struct stats *s, int n) {
    for (int i = 0; i < n; i++) s->count += s->items[i];
    return s->count;
}

/* This can't write to what it's given unless it finds something. */
static void only_sometimes(int *found, const int *items, int n) {
    for (int i = 0; i < n; i++)
        if (items[i] == 3) *found = i;
}

static int leaves_early(int *sum, const int *items, int n) {
    for (int i = 0; i < n; i++) {
        *sum += items[i];
        if (*sum > 5) return i;
        if (items[i] == 4) break;
    }
    return -1;
}

static int never_run(int *sum, int n) {
    for (int i = 0; i < n; i++) *sum += i;
    return 1;
}

static void look(int *seen) { *seen = *seen * 10 + total; }
static void (*volatile look_later)(int *) = look;
static int seen_by_calls(void) {
    int seen = 0;
    total = 0;
    for (int i = 0; i < 4; i++) {
        total++;
        look_later(&seen);
    }
    return seen;
}

static int nested(int n) {
    total = 0;
    for (int i = 0; i < n; i++) {
        for (int j = 0; j < n; j++) total += grid[i][j] + 1;
        other = total;
        grid[i][0]++;
    }
    return total * 100 + other;
}

/* Different places in the same array. */
static int in_array(int a, int b) {
    grid[1][1] = 1;
    grid[2][2] = 2;
    for (int i = 0; i < 4; i++) {
        grid[a][a] += grid[b][b];
        grid[b][b]++;
    }
    return grid[1][1] * 100 + grid[2][2];
}

static int parts(union number *n) {
    n->i = 0;
    for (int i = 0; i < 4; i++) {
        n->bytes[0]++;
        n->i += 256;
    }
    return n->i;
}

static int changing_pointer(int **where, int *next) {
    for (int i = 0; i < 4; i++) {
        **where += 1;
        if (i == 1) *where = next;
    }
    return **where;
}

static double matrix(int n) {
    static double a[3][3], b[3][3], c[3][3];
    for (int i = 0; i < 9; i++) a[i / 3][i % 3] = b[i % 3][i / 3] = i;
    for (int i = 0; i < n; i++)
        for (int j = 0; j < n; j++)
            for (int k = 0; k < n; k++) c[i][j] += a[i][k] * b[k][j];
    return c[0][0] * 10000 + c[1][2] * 10 + c[2][2];
}

static int local(int n) {
    int counts[3] = {0};
    int *middle = &counts[1];
    for (int i = 0; i < n; i++) {
        counts[0] += i;
        *middle += 2;
        counts[i % 3]++;
    }
    return counts[0] * 100 + counts[1] * 10 + counts[2];
}

static float floats(int n) {
    for (int i = 0; i < n; i++) {
        values[1] += 0.5;
        values[2] += values[1];
    }
    return values[1] * 10 + values[2];
}

/* Only the loop uses the variable as the other kind of int. */
static unsigned other_sign(int n) {
    unsigned total = 7;
    int *p = (int *)&total;
    for (int i = 0; i < n; i++) *p -= i * 5;
    return total / 2;
}

int main(void) {
    int items[] = {1, 2, 3, 4}, same[] = {1, 2, 3, 4}, sum = 0;
    static const int fixed = 7;
    struct stats s = {0, 0, items, 0, 0}, self = {1, 0, &self.count, 0, 0};
    union number number;

    if (named(5) != 15 || named(0) != 5) return 1;
    members(&s, 40);
    if (s.count != 40 || s.sum != 1560 || s.small != (short)40000 || s.byte != 160) return 2;
    if (overlapping(&sum, items, 4) != 10) return 3;
    if (overlapping(&same[1], same, 4) != 13) return 4;
    if (through_member(&s, 4) != 50 || through_member(&self, 1) != 2) return 5;
    only_sometimes((int *)&fixed, items, 2);
    only_sometimes(&sum, items, 4);
    if (sum != 2) return 6;
    sum = 0;
    if (leaves_early(&sum, items, 4) != 2 || sum != 6) return 7;
    if (!never_run(NULL, 0)) return 8;
    if (seen_by_calls() != 1234) return 9;
    if (nested(3) != 909 || grid[2][0] != 1) return 10;
    if (in_array(1, 2) != 1506) return 11;
    if (in_array(1, 1) != 3102) return 12;
    if (parts(&number) != 1028) return 13;
    int first = 0, second = 0, *where = &first;
    if (changing_pointer(&where, &second) != 2 || first != 2) return 14;
    if (matrix(3) != 51009) return 15;
    if (local(7) != 2400 + 160 + 2) return 16;
    if (floats(4) != 25) return 17;
    if (other_sign(3) != -8u / 2 || other_sign(0) != 3) return 18;
    return 0;
}
