#ifndef __ASJCC_COMPLEX_H
#define __ASJCC_COMPLEX_H

/* The functions come from the C library. FreeBSD's header uses this to check
 * itself, but has only defined it for other compilers. */
#ifdef __FreeBSD__
#define _Complex_I __builtin_complex(0.0f, 1.0f)
#endif
#include_next <complex.h>

#undef complex
#undef _Complex_I
#undef I
#undef CMPLX
#undef CMPLXF
#undef CMPLXL

#define complex _Complex
#define _Complex_I __builtin_complex(0.0f, 1.0f)
#define I _Complex_I

#define CMPLX(x, y) __builtin_complex((double)(x), (double)(y))
#define CMPLXF(x, y) __builtin_complex((float)(x), (float)(y))
#define CMPLXL(x, y) __builtin_complex((long double)(x), (long double)(y))

#endif
