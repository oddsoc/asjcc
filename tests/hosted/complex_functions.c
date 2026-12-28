/* Checks <complex.h>. Returns the number of the failed check. */
#include <complex.h>
#include <math.h>

#define PI 3.14159265358979323846
#define INF (1e300 * 1e10)

static double complex file_scope = CMPLX(1, -0.0);
static float complex narrow = 2 + 3 * I;

/* The functions come from the C library, so these are passed to and returned
 * from code which another compiler made. */
int functions(void) {
    float complex f = 3 + 4 * I;
    double complex d = 3 + 4 * I;
    long double complex l = 3 + 4 * I;
    if (crealf(f) != 3 || cimagf(f) != 4 || cabsf(f) != 5) return 1;
    if (creal(d) != 3 || cimag(d) != 4 || cabs(d) != 5) return 2;
    if (creall(l) != 3 || cimagl(l) != 4 || cabsl(l) != 5) return 3;
    if (conjf(f) != 3 - 4 * I || conj(d) != 3 - 4 * I) return 4;
    if (conjl(l) != 3 - 4 * I || cprojl(l) != l) return 5;
    if (csqrtf(f) != 2 + I || csqrt(d) != 2 + I) return 6;
    if (cabsl(csqrtl(l) - (2 + I)) > 1e-15L) return 7;
    if (cabs(cexp(PI * I) + 1) > 1e-15) return 8;
    if (cabs(cpow(d, 2) - d * d) > 1e-13) return 9;
    if (fabs(carg(-1 + 0 * I) - PI) > 1e-15) return 10;
    return 0;
}

int macros(void) {
    if (creal(file_scope) != 1 || !signbit(cimag(file_scope))) return 20;
    if (crealf(narrow) != 2 || cimagf(narrow) != 3) return 21;
    double complex z = CMPLX(0.0, INF);
    if (creal(z) != 0 || cimag(z) != INF) return 22;
    if (sizeof CMPLXF(1, 2) != sizeof(float complex)) return 23;
    if (cimagl(CMPLXL(1, 2.5L)) != 2.5L) return 24;
    if (I * I != -1 || _Complex_I != I) return 25;
#undef I
    int I = 5;
    return I == 5 ? 0 : 26;
}

/* Finds how many steps it takes for a point to leave a circle. */
int steps(double complex c) {
    double complex z = 0;
    int n = 0;
    while (n < 100 && cabs(z) <= 2) {
        z = z * z + c;
        n++;
    }
    return n;
}

int main(void) {
    int failed = functions();
    if (!failed) failed = macros();
    if (failed) return failed;
    if (steps(0) != 100 || steps(CMPLX(-1, 0)) != 100) return 30;
    if (steps(1) != 3 || steps(CMPLX(0.5, 0.5)) != 5) return 31;
    return 0;
}
