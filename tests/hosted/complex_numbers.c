/* Checks complex numbers, without using the C library. Returns the number of the failed check. */
#include <stdarg.h>

#define I __builtin_complex(0.0f, 1.0f)
#define INF (1e300 * 1e10)
#define NAN (INF - INF)
#define IS(z, re, im) (real_part(&(z)) == (re) && imaginary_part(&(z)) == (im))
#define KIND(x) _Generic((x), float _Complex: 1, double _Complex: 2, \
    long double _Complex: 3, default: 0)

typedef double _Complex complex;

static double real_part(const complex *z) {
    return ((const double *)z)[0];
}

static double imaginary_part(const complex *z) {
    return ((const double *)z)[1];
}

struct small { float _Complex z; };
struct mixed { float x; float _Complex z; };
struct large { complex z; char c; };
struct wide { long double _Complex z; };
union either { complex z; double parts[2]; };

_Static_assert(sizeof(float _Complex) == 8, "size of float complex");
_Static_assert(_Alignof(float _Complex) == 4, "alignment of float complex");
_Static_assert(sizeof(_Complex long double) == 32, "size of long double");
_Static_assert(KIND(1.0f + I) == 1 && KIND(1 * I) == 1, "float complex");
_Static_assert(KIND(1.0 + I) == 2 && KIND(1 ? 1.0 : I) == 2, "double complex");
_Static_assert(KIND(1.0L / I) == 3 && KIND(-I) == 1, "long double complex");

float _Complex file_float = 1.5f + 2.25f * I;
complex file_double = (1 + 2 * I) * (3 - 4 * I);
long double _Complex file_long = 3.0L * I * I + 1;
complex file_array[3] = {1, 2.0 * I, [2] = -(3 + I)};
double file_real = 4.0 + 5.0 * I;
complex file_infinite = 1 / (0 * I + 0.0);
volatile complex file_volatile;
_Atomic float _Complex file_atomic;

int constants(void) {
    complex z = file_float;
    if (!IS(z, 1.5, 2.25)) return 1;
    if (!IS(file_double, 11, 2)) return 2;
    z = file_long;
    if (!IS(z, -2, 0)) return 3;
    if (!IS(file_array[0], 1, 0) || !IS(file_array[1], 0, 2)) return 4;
    if (!IS(file_array[2], -3, -1)) return 5;
    if (file_real != 4) return 6;
    if (real_part(&file_infinite) != INF) return 7;
    static float _Complex inside = {7};
    z = inside;
    if (!IS(z, 7, 0)) return 8;
    return 0;
}

int arithmetic(void) {
    complex a = 1 + 2.0 * I, b = 3 - 4.0 * I, z;
    double x = 2;
    int n = 3;

    z = a + b;
    if (!IS(z, 4, -2)) return 10;
    z = a - b;
    if (!IS(z, -2, 6)) return 11;
    z = a * b;
    if (!IS(z, 11, 2)) return 12;
    z = (a * b) / b;
    if (!IS(z, 1, 2)) return 13;
    z = -a;
    if (!IS(z, -1, -2)) return 14;
    z = +a;
    if (!IS(z, 1, 2)) return 15;
    z = a + x;
    if (!IS(z, 3, 2)) return 16;
    z = x - a;
    if (!IS(z, 1, -2)) return 17;
    z = a - n;
    if (!IS(z, -2, 2)) return 18;
    z = n * a;
    if (!IS(z, 3, 6)) return 19;
    z = a / x;
    if (!IS(z, 0.5, 1)) return 20;
    z = 5 / a;
    if (!IS(z, 1, -2)) return 21;
    z = (float _Complex)a * 2.0L;
    if (!IS(z, 2, 4)) return 22;
    return 0;
}

/* The parts of a real operand aren't used, so no NaNs come from it. */
int special_values(void) {
    double inf = INF, zero = 0, nan = NAN;
    complex z = inf * __builtin_complex(1.0, 2.0);
    if (!IS(z, inf, inf)) return 30;
    complex w = __builtin_complex(1.0, 1.0);
    z = __builtin_complex(inf, nan) * w;
    if (real_part(&z) != inf && real_part(&z) != -inf) return 31;
    z = w / __builtin_complex(zero, zero);
    if (!IS(z, inf, inf)) return 32;
    z = w / __builtin_complex(inf, inf);
    if (!IS(z, 0, 0)) return 33;
    z = 0 - __builtin_complex(1.0, zero);
    if (1 / imaginary_part(&z) != -inf) return 34;
    z = nan;
    if (z == z || !(z != z) || !z) return 35;
    return 0;
}

int comparisons(void) {
    complex z = 1 + 2.0 * I, real = 3;
    double x = 3;
    if (z == real || !(z != real) || !(real == x) || x != real) return 40;
    if (z == 1 || !(z == 1 + 2 * I)) return 41;
    if (!z || !(z && real) || !(0 * z || 1)) return 42;
    if (0 * z || !!(0 * z)) return 43;
    z = 2.0 * I;
    if (z) x = 4;
    if (x != 4) return 44;
    if ((z ? 1 : 2) != 1 || (_Bool)z != 1 || (_Bool)(z * 0) != 0) return 45;
    int count = 0;
    for (complex left = 3; left; left -= 1) count++;
    if (count != 3) return 46;
    return 0;
}

int conversions(void) {
    complex z = 5;
    if (!IS(z, 5, 0)) return 50;
    z = 2.75 + 9.0 * I;
    int n = z;
    float f = z;
    if (n != 2 || f != 2.75f) return 51;
    unsigned char c = 200;
    z = c;
    if (!IS(z, 200, 0)) return 52;
    z = -1UL;
    if (!IS(z, 18446744073709551616.0, 0)) return 53;
    float _Complex narrow = z = 0.1 + 0.2 * I;
    long double _Complex wide = narrow;
    z = wide;
    if (!IS(z, 0.1f, 0.2f)) return 54;
    z = n ? 1 : z;
    if (!IS(z, 1, 0)) return 55;
    return 0;
}

int calls;

static complex *next(complex *z) {
    calls++;
    return z;
}

int assignments(void) {
    complex z = 1;
    z += 2.0 * I;
    z -= 3;
    z *= z;
    if (!IS(z, 0, -8)) return 60;
    z /= 2;
    if (!IS(z, 0, -4)) return 61;
    *next(&z) += 1;
    if (!IS(z, 1, -4) || calls != 1) return 62;
    int n = 5;
    n += 2.5 + I;
    if (n != 7) return 63;
    double x = 3;
    x *= 2 + I;
    if (x != 6) return 64;
    complex a = 1 + 2 * I;
    a = __builtin_complex(imaginary_part(&a), real_part(&a));
    if (!IS(a, 2, 1)) return 65;
    file_volatile = a;
    file_volatile *= 2;
    a = file_volatile;
    if (!IS(a, 4, 2)) return 66;
    file_atomic = 1 + I;
    file_atomic += 2;
    file_atomic *= I;
    a = file_atomic;
    if (!IS(a, -1, 3)) return 67;
    a = (z, (complex){n});
    if (!IS(a, 7, 0)) return 68;
    union either either = {.z = 7 + 8 * I};
    if (either.parts[0] != 7 || either.parts[1] != 8) return 69;
    return 0;
}

float _Complex pass_floats(float _Complex a, int n, float _Complex b) {
    return a * b + n;
}

complex pass_doubles(complex a, double x, complex b, complex c, complex d,
    complex e, float _Complex f) {
    return a * x - b + c * d + e - f;
}

long double _Complex pass_long(long double _Complex a, long double _Complex b) {
    return a * b;
}

struct small pass_small(struct small s) { s.z *= I; return s; }
struct mixed pass_mixed(struct mixed s) { s.z += s.x; return s; }
struct large pass_large(struct large s) { s.z = -s.z; return s; }
struct wide pass_wide(struct wide s) { s.z /= 2; return s; }

complex sum(int n, ...) {
    va_list args;
    complex result = 0;
    va_start(args, n);
    for (int i = 0; i < n; i++) {
        result += va_arg(args, complex);
        result += va_arg(args, float _Complex);
        result += va_arg(args, long double _Complex);
        result *= va_arg(args, int);
    }
    va_end(args);
    return result;
}

complex old_style(z, w) complex z; float _Complex w; { return z - w; }

int functions(void) {
    complex z = pass_floats(1 + 2 * I, 7, 3 - I);
    if (!IS(z, 12, 5)) return 70;
    z = pass_doubles(1 + I, 2, 3 + I, 4 - I, 5, 6 * I, 1);
    if (!IS(z, 18, 2)) return 71;
    z = pass_long(1 + 2 * I, 3 - I);
    if (!IS(z, 5, 5)) return 72;
    z = pass_small((struct small){1 + 2 * I}).z;
    if (!IS(z, -2, 1)) return 73;
    z = pass_mixed((struct mixed){3, 1 + 2 * I}).z;
    if (!IS(z, 4, 2)) return 74;
    struct large large = pass_large((struct large){1 + 2 * I, 9});
    if (!IS(large.z, -1, -2) || large.c != 9) return 75;
    z = pass_wide((struct wide){4 + 2 * I}).z;
    if (!IS(z, 2, 1)) return 76;
    z = sum(3, 1.0 * I, 2.0f + I, 3.0L * I, 1, 5.0 + 0 * I, 6 * I,
        7.0L + 0 * I, 2, 1.0 * I, 1 + I, 2.0L * I, 1);
    if (!IS(z, 29, 26)) return 77;
    z = old_style((complex)3, 1 + I);
    if (!IS(z, 2, -1)) return 78;
    pass_long(1, 2);
    return 0;
}

int main(void) {
    int failed;
    if ((failed = constants())) return failed;
    if ((failed = arithmetic())) return failed;
    if ((failed = special_values())) return failed;
    if ((failed = comparisons())) return failed;
    if ((failed = conversions())) return failed;
    if ((failed = assignments())) return failed;
    return functions();
}
