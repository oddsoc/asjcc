/* Checks that <tgmath.h> calls the function for the type of its arguments.
 * Returns the number of the failed check. */
#include <tgmath.h>

#define KIND(x) _Generic((x), float: 1, double: 2, long double: 3, \
    int: 4, long: 5, long long: 6, default: 0)

/* The name in brackets is the function, not the macro. */
#define SAME(x, y) (KIND(x) == KIND(y) && (x) == (y))
#define CHECK1(name, x) \
    (SAME(name(x##f), (name##f)(x##f)) && SAME(name(x), (name)(x)) \
        && SAME(name(x##L), (name##l)(x##L)))
#define CHECK2(name, x, y) \
    (SAME(name(x##f, y##f), (name##f)(x##f, y##f)) \
        && SAME(name(x, y), (name)(x, y)) \
        && SAME(name(x##L, y##L), (name##l)(x##L, y##L)) \
        && SAME(name(x##f, y), (name)(x##f, y)) \
        && SAME(name(x, y##f), (name)(x, y##f)) \
        && SAME(name(x##f, y##L), (name##l)(x##f, y##L)) \
        && SAME(name(x##f, 2), (name)(x##f, 2)) \
        && SAME(name(3, 2), (name)(3, 2)))

int one(void) {
    if (!CHECK1(acos, 0.7) || !CHECK1(asin, 0.7)) return 1;
    if (!CHECK1(atan, 0.7) || !CHECK1(acosh, 1.7)) return 2;
    if (!CHECK1(asinh, 0.7) || !CHECK1(atanh, 0.7)) return 3;
    if (!CHECK1(cos, 0.7) || !CHECK1(sin, 0.7)) return 4;
    if (!CHECK1(tan, 0.7) || !CHECK1(cosh, 0.7)) return 5;
    if (!CHECK1(sinh, 0.7) || !CHECK1(tanh, 0.7)) return 6;
    if (!CHECK1(exp, 0.7) || !CHECK1(exp2, 0.7)) return 7;
    if (!CHECK1(expm1, 0.7) || !CHECK1(log, 0.7)) return 8;
    if (!CHECK1(log10, 0.7) || !CHECK1(log1p, 0.7)) return 9;
    if (!CHECK1(log2, 0.7) || !CHECK1(logb, 0.7)) return 10;
    if (!CHECK1(ilogb, 0.7) || !CHECK1(sqrt, 0.7)) return 11;
    if (!CHECK1(cbrt, 0.7) || !CHECK1(fabs, 0.7)) return 12;
    if (!CHECK1(erf, 0.7) || !CHECK1(erfc, 0.7)) return 13;
    if (!CHECK1(lgamma, 0.7) || !CHECK1(tgamma, 0.7)) return 14;
    if (!CHECK1(ceil, 0.7) || !CHECK1(floor, 0.7)) return 15;
    if (!CHECK1(nearbyint, 0.7) || !CHECK1(rint, 0.7)) return 16;
    if (!CHECK1(lrint, 0.7) || !CHECK1(llrint, 0.7)) return 17;
    if (!CHECK1(round, 0.7) || !CHECK1(lround, 0.7)) return 18;
    if (!CHECK1(llround, 0.7) || !CHECK1(trunc, 0.7)) return 19;
    return 0;
}

int two(void) {
    if (!CHECK2(atan2, 5.3, 2.1) || !CHECK2(copysign, 5.3, 2.1)) return 20;
    if (!CHECK2(fdim, 5.3, 2.1) || !CHECK2(fmax, 5.3, 2.1)) return 21;
    if (!CHECK2(fmin, 5.3, 2.1) || !CHECK2(fmod, 5.3, 2.1)) return 22;
    if (!CHECK2(hypot, 5.3, 2.1) || !CHECK2(nextafter, 5.3, 2.1)) return 23;
    if (!CHECK2(pow, 5.3, 2.1) || !CHECK2(remainder, 5.3, 2.1)) return 24;
    return 0;
}

int others(void) {
    int a, b;
    if (!SAME(fma(0.1f, 0.2f, 0.3f), (fmaf)(0.1f, 0.2f, 0.3f))) return 31;
    if (!SAME(fma(0.1f, 0.2f, 3), (fma)(0.1f, 0.2f, 3))) return 32;
    if (!SAME(fma(0.1f, 0.2L, 3), (fmal)(0.1f, 0.2L, 3))) return 33;
    if (!SAME(remquo(7.5f, 2.0f, &a), (remquof)(7.5f, 2.0f, &b))) return 34;
    if (!SAME(remquo(7.5f, 2, &a), (remquo)(7.5f, 2, &b)) || a != b) return 35;
    if (!SAME(frexp(9.1f, &a), (frexpf)(9.1f, &b)) || a != b) return 36;
    if (!SAME(frexp(9.1L, &a), (frexpl)(9.1L, &b)) || a != b) return 37;
    if (KIND(ldexp(1.5f, 3)) != 1 || ldexp(3, 2) != 12.0) return 38;
    if (KIND(scalbn(1.5L, 3)) != 3 || KIND(scalbln(1.5f, 3L)) != 1) return 39;
    if (KIND(nexttoward(1.0f, 2.0L)) != 1) return 40;
    if (KIND(nexttoward(1, 2.0L)) != 2) return 41;
    return 0;
}

#define COMPLEX_KIND(x) _Generic((x), float complex: 1, double complex: 2, \
    long double complex: 3, default: 0)
#define COMPLEX1(name, function, x) \
    (COMPLEX_KIND(name(x##F * I)) == 1 && COMPLEX_KIND(name(x * I)) == 2 \
        && COMPLEX_KIND(name(x##L * I)) == 3 \
        && name(x * I) == (function)(x * I))

int complex_numbers(void) {
    if (!COMPLEX1(acos, cacos, 0.7) || !COMPLEX1(asin, casin, 0.7)) return 30;
    if (!COMPLEX1(atan, catan, 0.7) || !COMPLEX1(acosh, cacosh, 0.7)) return 31;
    if (!COMPLEX1(asinh, casinh, 0.7) || !COMPLEX1(atanh, catanh, 0.7))
        return 32;
    if (!COMPLEX1(cos, ccos, 0.7) || !COMPLEX1(sin, csin, 0.7)) return 33;
    if (!COMPLEX1(tan, ctan, 0.7) || !COMPLEX1(cosh, ccosh, 0.7)) return 34;
    if (!COMPLEX1(sinh, csinh, 0.7) || !COMPLEX1(tanh, ctanh, 0.7)) return 35;
    if (!COMPLEX1(exp, cexp, 0.7) || !COMPLEX1(log, clog, 0.7)) return 36;
    if (!COMPLEX1(sqrt, csqrt, 0.7) || !COMPLEX1(conj, conj, 0.7)) return 37;
    if (!COMPLEX1(cproj, cproj, 0.7)) return 38;
    if (!SAME(fabs(3 + 4.0 * I), 5.0) || !SAME(creal(2.0f + I), 2.0f)) return 39;
    if (!SAME(cimag(2.0L + I), 1.0L) || !SAME(carg(1.0f), 0.0f)) return 40;
    if (COMPLEX_KIND(pow(2.0f, 1.0f * I)) != 1) return 41;
    if (COMPLEX_KIND(pow(I, 2)) != 2 || pow(I, 2) != (cpow)(I, 2)) return 42;
    if (COMPLEX_KIND(pow(2.0L, I)) != 3 || KIND(pow(2, 2)) != 2) return 43;
    return 0;
}

int main(void) {
    int failed = one();
    if (!failed) failed = two();
    if (!failed) failed = others();
    if (!failed) failed = complex_numbers();
    if (failed) return failed;

    /* Integers of any size are used as doubles. */
    const char c = 4;
    unsigned long long big = 1ULL << 40;
    if (sqrt(c) != 2.0 || KIND(sqrt(c)) != 2) return 51;
    if (sqrt(big) != 1048576.0 || KIND(pow(big, 1.0f)) != 2) return 52;

    /* Arguments are only used once, and can be calls to these themselves. */
    float f = 1;
    int i = 0;
    if (sqrt(f += 3) != 2 || f != 4) return 53;
    if (fmax(i++, 1.5) != 1.5 || i != 1) return 58;
    if (KIND(sqrt(fabs(sin(f)))) != 1) return 54;
    if (KIND(pow(sqrt(f), fmax(f, 1.0L))) != 3) return 55;
    if (pow(sqrt(f), fmax(f, 1.0f)) != 16) return 56;

    /* Without brackets after it, a name is still that of the function. */
    double (*function)(double) = sqrt;
    if (function(9) != 3) return 57;
    return 0;
}
