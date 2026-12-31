/* Uses the functions in <math.h> which can be instructions instead of calls. Returns
 * the number of the failed check. */
#include <math.h>
#include <string.h>

static unsigned long bits(double x) {
    unsigned long result;
    memcpy(&result, &x, sizeof result);
    return result;
}

static unsigned bitsf(float x) {
    unsigned result;
    memcpy(&result, &x, sizeof result);
    return result;
}

static double distance(double a, double b) { return fabs(a - b); }

static double sum(const double *values, int n) {
    double total = 0;
    for (int i = 0; i < n; i++) total += fabs(values[i]);
    return total;
}

int main(void) {
    volatile double x = -2.5, zero = -0.0;
    volatile float f = -1.25f, zerof = -0.0f;
    double values[] = {-1, 2, -3, 4};

    if (fabs(x) != 2.5 || fabs(-x) != 2.5 || fabs(-7.5) != 7.5) return 1;
    if (fabsf(f) != 1.25f || fabsf(-f) != 1.25f) return 2;
    if (bits(fabs(zero)) != 0 || bitsf(fabsf(zerof)) != 0) return 3;
    /* FreeBSD's INFINITY and NAN are builtins which asjcc doesn't have. */
    double infinity = 1 / fabs(zero), nan = zero / zero;
    if (fabs(-infinity) != infinity || fabs(x / 0.0) != infinity) return 4;
    /* The sign of a NaN is cleared too. */
    if (bits(fabs(-(zero / zero))) >> 63 || bits(fabs(zero / zero)) >> 63) return 5;
    if (distance(1, 4) != 3 || distance(4, 1) != 3) return 6;
    if (sum(values, 4) != 10) return 7;
    if (fabsl(-3.5L) != 3.5L) return 8;
    x = fabs(x);
    if (x != 2.5) return 9;
    fabs(x);
    return 0;
}
