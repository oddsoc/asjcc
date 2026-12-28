/* Checks that using a result again gives the same answer as working it out again.
 * Returns the number of the failed check. */
#include <limits.h>

static int same_values(int a, int b) {
    int first = (a * 7 + b) / 3, second = (a * 7 + b) / 3;
    return first == second ? (a * 7 + b) % 3 + first : -1;
}

/* These look the same, but aren't. */
static int changed_between(int a, int b) {
    int first = a * b + 1;
    a++;
    int second = a * b + 1;
    b = first;
    return second * 1000 + a * b;
}

static int other_order(int a, int b) { return (a - b) * 100 + (b - a); }

static long other_types(int a) {
    unsigned b = a;
    long wide = a, wide_unsigned = b;
    return (wide == wide_unsigned) + 2 * (a / 2 == (int)(b / 2)) + 4 * (a >> 1 == (int)(b >> 1));
}

static int narrowed(int a) {
    signed char low = a;
    unsigned char unsigned_low = a;
    short middle = a;
    return low * 3 + unsigned_low * 5 + middle * 7;
}

static int in_branches(int a, int b, int which) {
    int total = a * b;
    if (which) total += a * b + 1;
    else total -= a * b - 1;
    for (int i = 0; i < 3; i++) {
        total += a * b + i;
        a += i;
        total += a * b + i;
    }
    return total + a * b;
}

static int grid[8][8];

static int elements(int i, int j) {
    grid[i][j] = 5;
    grid[i][j] += grid[i][j + 1] + grid[i][j];
    grid[i][j + 1] = grid[i][j] * 2;
    return grid[i][j] + grid[i][j + 1];
}

static int through_pointer(int *a, int *b) {
    int first = *a + 1;
    *b = 10;
    return first * 100 + *a + 1;
}

static int reads;
static volatile int changing = 3;
static int read_twice(void) {
    int first = changing * 2;
    changing = 4;
    return first + changing * 2;
}
static int next(void) { return ++reads; }

static double fractions(double x, float y) {
    double zero = x * 0.0, negative_zero = x * -0.0;
    return (1 / zero > 0) + 2 * (1 / negative_zero < 0) + (x * y + x * y);
}

int main(void) {
    int x = 1;

    if (same_values(5, 4) != 13) return 1;
    if (changed_between(2, 3) != 10021) return 2;
    if (other_order(9, 4) != 495) return 3;
    if (other_types(6) != 7 || other_types(-6) != 0) return 4;
    if (narrowed(511) != -3 + 1275 + 3577) return 5;
    if (in_branches(2, 3, 1) != 85 || in_branches(2, 3, 0) != 73) return 6;
    if (elements(2, 3) != 30 || grid[2][3] != 10 || grid[2][4] != 20) return 7;
    if (through_pointer(&x, &x) != 211) return 8;
    if (read_twice() != 14) return 9;
    if (next() + 1 + (next() + 1) != 5) return 10;
    if (fractions(2, 1.5f) != 9) return 11;
    return 0;
}
