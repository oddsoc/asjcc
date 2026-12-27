#ifndef __ASJCC_TGMATH_H
#define __ASJCC_TGMATH_H

#include <math.h>

/* A zero of the type which an argument is used as. Integers become doubles. */
#define __TG_ZERO(x) \
    _Generic((x), float: 0.0f, long double: 0.0L, default: 0.0)

/* The version of a function for the type of an expression. */
#define __TG_CHOOSE(name, x) \
    _Generic((x), float: name##f, long double: name##l, default: name)

#define __TG_CHOOSE2(name, x, y) __TG_CHOOSE(name, __TG_ZERO(x) + __TG_ZERO(y))
#define __TG_CHOOSE3(name, x, y, z) \
    __TG_CHOOSE(name, __TG_ZERO(x) + __TG_ZERO(y) + __TG_ZERO(z))

#define acos(x) __TG_CHOOSE(acos, x)(x)
#define asin(x) __TG_CHOOSE(asin, x)(x)
#define atan(x) __TG_CHOOSE(atan, x)(x)
#define acosh(x) __TG_CHOOSE(acosh, x)(x)
#define asinh(x) __TG_CHOOSE(asinh, x)(x)
#define atanh(x) __TG_CHOOSE(atanh, x)(x)
#define cos(x) __TG_CHOOSE(cos, x)(x)
#define sin(x) __TG_CHOOSE(sin, x)(x)
#define tan(x) __TG_CHOOSE(tan, x)(x)
#define cosh(x) __TG_CHOOSE(cosh, x)(x)
#define sinh(x) __TG_CHOOSE(sinh, x)(x)
#define tanh(x) __TG_CHOOSE(tanh, x)(x)
#define exp(x) __TG_CHOOSE(exp, x)(x)
#define exp2(x) __TG_CHOOSE(exp2, x)(x)
#define expm1(x) __TG_CHOOSE(expm1, x)(x)
#define log(x) __TG_CHOOSE(log, x)(x)
#define log10(x) __TG_CHOOSE(log10, x)(x)
#define log1p(x) __TG_CHOOSE(log1p, x)(x)
#define log2(x) __TG_CHOOSE(log2, x)(x)
#define logb(x) __TG_CHOOSE(logb, x)(x)
#define ilogb(x) __TG_CHOOSE(ilogb, x)(x)
#define sqrt(x) __TG_CHOOSE(sqrt, x)(x)
#define cbrt(x) __TG_CHOOSE(cbrt, x)(x)
#define fabs(x) __TG_CHOOSE(fabs, x)(x)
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

#define atan2(x, y) __TG_CHOOSE2(atan2, x, y)(x, y)
#define copysign(x, y) __TG_CHOOSE2(copysign, x, y)(x, y)
#define fdim(x, y) __TG_CHOOSE2(fdim, x, y)(x, y)
#define fmax(x, y) __TG_CHOOSE2(fmax, x, y)(x, y)
#define fmin(x, y) __TG_CHOOSE2(fmin, x, y)(x, y)
#define fmod(x, y) __TG_CHOOSE2(fmod, x, y)(x, y)
#define hypot(x, y) __TG_CHOOSE2(hypot, x, y)(x, y)
#define nextafter(x, y) __TG_CHOOSE2(nextafter, x, y)(x, y)
#define pow(x, y) __TG_CHOOSE2(pow, x, y)(x, y)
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
