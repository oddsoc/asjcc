/* Uses the functions in <math.h> which can be instructions instead of calls. Returns
 * the number of the failed check. */
#include <errno.h>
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

static double length(double x, double y) { return sqrt(x * x + y * y); }

static float lengthf(float x, float y) { return sqrtf(x * x + y * y); }

static double roots(const double *values, int n) {
    double total = 0;
    for (int i = 0; i < n; i++) total += sqrt(values[i]) * values[i];
    return total;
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

    double squares[] = {1, 4, 9, 16};
    if (length(3, 4) != 5 || lengthf(6, 8) != 10) return 10;
    if (sqrt(6.25) != 2.5 || sqrtf(0.25f) != 0.5f) return 11;
    if (roots(squares, 4) != 1 + 8 + 27 + 64) return 12;
    if (bits(sqrt(zero)) != bits(-0.0) || sqrt(infinity) != infinity) return 13;
    x = sqrt(x + 4);
    if (x * x < 6.49 || x * x > 6.51) return 14;
    if (sqrt(x) != sqrt((double)x) || sqrtl(2.25L) != 1.5L) return 15;

    errno = 0;
    if (sqrt(4 * x) < 0 || sqrtf(-f) < 0 || errno != 0) return 16;
    double root = sqrt(-x);
    if (root == root) return 17;
    if ((math_errhandling & MATH_ERRNO) && errno != EDOM) return 18;
    errno = 0;
    float rootf = sqrtf(f);
    if (rootf == rootf) return 19;
    if ((math_errhandling & MATH_ERRNO) && errno != EDOM) return 20;
    errno = 0;
    root = sqrt(nan);
    return root == root || errno != 0 ? 21 : 0;
}
