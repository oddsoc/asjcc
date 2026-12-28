#ifndef __ASJCC_TGMATH_H
#define __ASJCC_TGMATH_H

#include <complex.h>
#include <math.h>

/* FreeBSD doesn't have these, but their names are still needed to choose from. */
#ifdef __FreeBSD__
long double _Complex ccosl(long double _Complex);
long double _Complex csinl(long double _Complex);
long double _Complex ctanl(long double _Complex);
long double _Complex ccoshl(long double _Complex);
long double _Complex csinhl(long double _Complex);
long double _Complex ctanhl(long double _Complex);
#endif

/* A zero of the type which an argument is used as. Integers become doubles. */
#define __TG_ZERO(x) \
    _Generic((x), float: 0.0f, long double: 0.0L, default: 0.0, \
        float _Complex: __builtin_complex(0.0f, 0.0f), \
        double _Complex: __builtin_complex(0.0, 0.0), \
        long double _Complex: __builtin_complex(0.0L, 0.0L))

/* The version of a function for the type of an expression. */
#define __TG_CHOOSE(name, x) \
    _Generic((x), float: name##f, long double: name##l, default: name)

/* As above, for one which has another name for complex numbers. */
#define __TG_CHOOSE_ANY(name, complex_name, x) \
    _Generic((x), float: name##f, long double: name##l, default: name, \
        float _Complex: complex_name##f, double _Complex: complex_name, \
        long double _Complex: complex_name##l)

/* This is for those which are only for complex numbers. */
#define __TG_CHOOSE_COMPLEX(name, x) __TG_CHOOSE_ANY(name, name, x)

#define __TG_CHOOSE2(name, x, y) __TG_CHOOSE(name, __TG_ZERO(x) + __TG_ZERO(y))
#define __TG_CHOOSE3(name, x, y, z) \
    __TG_CHOOSE(name, __TG_ZERO(x) + __TG_ZERO(y) + __TG_ZERO(z))

#define acos(x) __TG_CHOOSE_ANY(acos, cacos, x)(x)
#define asin(x) __TG_CHOOSE_ANY(asin, casin, x)(x)
#define atan(x) __TG_CHOOSE_ANY(atan, catan, x)(x)
#define acosh(x) __TG_CHOOSE_ANY(acosh, cacosh, x)(x)
#define asinh(x) __TG_CHOOSE_ANY(asinh, casinh, x)(x)
#define atanh(x) __TG_CHOOSE_ANY(atanh, catanh, x)(x)
#define cos(x) __TG_CHOOSE_ANY(cos, ccos, x)(x)
#define sin(x) __TG_CHOOSE_ANY(sin, csin, x)(x)
#define tan(x) __TG_CHOOSE_ANY(tan, ctan, x)(x)
#define cosh(x) __TG_CHOOSE_ANY(cosh, ccosh, x)(x)
#define sinh(x) __TG_CHOOSE_ANY(sinh, csinh, x)(x)
#define tanh(x) __TG_CHOOSE_ANY(tanh, ctanh, x)(x)
#define exp(x) __TG_CHOOSE_ANY(exp, cexp, x)(x)
#define exp2(x) __TG_CHOOSE(exp2, x)(x)
#define expm1(x) __TG_CHOOSE(expm1, x)(x)
#define log(x) __TG_CHOOSE_ANY(log, clog, x)(x)
#define log10(x) __TG_CHOOSE(log10, x)(x)
#define log1p(x) __TG_CHOOSE(log1p, x)(x)
#define log2(x) __TG_CHOOSE(log2, x)(x)
#define logb(x) __TG_CHOOSE(logb, x)(x)
#define ilogb(x) __TG_CHOOSE(ilogb, x)(x)
#define sqrt(x) __TG_CHOOSE_ANY(sqrt, csqrt, x)(x)
#define cbrt(x) __TG_CHOOSE(cbrt, x)(x)
#define fabs(x) __TG_CHOOSE_ANY(fabs, cabs, x)(x)
#define erf(x) __TG_CHOOSE(erf, x)(x)
#define erfc(x) __TG_CHOOSE(erfc, x)(x)
#define lgamma(x) __TG_CHOOSE(lgamma, x)(x)
#define tgamma(x) __TG_CHOOSE(tgamma, x)(x)
#define ceil(x) __TG_CHOOSE(ceil, x)(x)
#define floor(x) __TG_CHOOSE(floor, x)(x)
#define nearbyint(x) __TG_CHOOSE(nearbyint, x)(x)
#define rint(x) __TG_CHOOSE(rint, x)(x)
#define lrint(x) __TG_CHOOSE(lrint, x)(x)
#define llrint(x) __TG_CHOOSE(llrint, x)(x)
#define round(x) __TG_CHOOSE(round, x)(x)
#define lround(x) __TG_CHOOSE(lround, x)(x)
#define llround(x) __TG_CHOOSE(llround, x)(x)
#define trunc(x) __TG_CHOOSE(trunc, x)(x)

#define carg(x) __TG_CHOOSE_COMPLEX(carg, x)(x)
#define cimag(x) __TG_CHOOSE_COMPLEX(cimag, x)(x)
#define conj(x) __TG_CHOOSE_COMPLEX(conj, x)(x)
#define cproj(x) __TG_CHOOSE_COMPLEX(cproj, x)(x)
#define creal(x) __TG_CHOOSE_COMPLEX(creal, x)(x)

#define atan2(x, y) __TG_CHOOSE2(atan2, x, y)(x, y)
#define copysign(x, y) __TG_CHOOSE2(copysign, x, y)(x, y)
#define fdim(x, y) __TG_CHOOSE2(fdim, x, y)(x, y)
#define fmax(x, y) __TG_CHOOSE2(fmax, x, y)(x, y)
#define fmin(x, y) __TG_CHOOSE2(fmin, x, y)(x, y)
#define fmod(x, y) __TG_CHOOSE2(fmod, x, y)(x, y)
#define hypot(x, y) __TG_CHOOSE2(hypot, x, y)(x, y)
#define nextafter(x, y) __TG_CHOOSE2(nextafter, x, y)(x, y)
#define pow(x, y) \
    __TG_CHOOSE_ANY(pow, cpow, __TG_ZERO(x) + __TG_ZERO(y))(x, y)
#define remainder(x, y) __TG_CHOOSE2(remainder, x, y)(x, y)
#define remquo(x, y, p) __TG_CHOOSE2(remquo, x, y)(x, y, p)
#define fma(x, y, z) __TG_CHOOSE3(fma, x, y, z)(x, y, z)

/* Only the type of the first argument matters to these. */
#define frexp(x, p) __TG_CHOOSE(frexp, x)(x, p)
#define ldexp(x, n) __TG_CHOOSE(ldexp, x)(x, n)
#define nexttoward(x, y) __TG_CHOOSE(nexttoward, x)(x, y)
#define scalbln(x, n) __TG_CHOOSE(scalbln, x)(x, n)
#define scalbn(x, n) __TG_CHOOSE(scalbn, x)(x, n)

#endif
