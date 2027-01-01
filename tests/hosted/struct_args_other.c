/* The functions which struct_args.c calls. */
#include <stdarg.h>
#include "struct_args.h"

/* What's returned is what was passed, unless something else was wrong. */
#define SAME(type, name) \
    type name(int n, type a, int last) { \
        type none = {0}; \
        return n == 1 && last == 2 ? a : none; \
    }
SAME(struct one_float, one_float)
SAME(struct floats, floats)
SAME(struct doubles, doubles)
SAME(struct mixed, mixed)
SAME(struct pointer, pointer)
SAME(struct bits, bits)
SAME(struct long_bits, long_bits)
SAME(struct unnamed, unnamed)
SAME(struct packed, packed)
SAME(struct bytes, bytes)
SAME(struct aligned, aligned)
SAME(struct big, big)
SAME(union either, either)
SAME(struct with_complex, with_complex)
SAME(struct long_complex, long_complex)
SAME(float _Complex, narrow)
SAME(double _Complex, normal)
SAME(long double _Complex, wide)

long by_name(int a, int b, int c, int d, int e, int f, int g, aligned_big h) {
    return g + h.v[0] + h.v[1] + h.v[2];
}

long by_name_variadic(int n, ...) {
    va_list args;
    va_start(args, n);
    for (int i = 0; i < 6; i++) va_arg(args, int);
    aligned_big a = va_arg(args, aligned_big);
    int last = va_arg(args, int);
    va_end(args);
    return a.v[0] + a.v[1] + a.v[2] + last;
}

double many(struct mixed a, struct pointer b, struct bytes c, struct big d,
            struct mixed e, struct bytes f, struct aligned g, struct floats h) {
    return a.d + a.s + *b.p + b.f + c.v[0] + c.v[10] + d.v[2] + e.d + e.s
        + f.v[0] + f.v[10] + g.l + h.x + h.y;
}

double _Complex many_complex(double _Complex a, float _Complex b,
    double _Complex c, long double _Complex d, double _Complex e,
    double _Complex f, float _Complex g) {
    return a - b + c - d + e - f + g;
}

double _Complex variadic_complex(int n, ...) {
    va_list args;
    va_start(args, n);
    double _Complex result = n;
    for (int i = 0; i < 3; i++) {
        result += va_arg(args, double _Complex);
        result -= va_arg(args, float _Complex);
        result += va_arg(args, long double _Complex);
    }
    va_end(args);
    return result;
}

double variadic(int n, ...) {
    va_list args;
    va_start(args, n);
    struct mixed a = va_arg(args, struct mixed);
    struct aligned b = va_arg(args, struct aligned);
    struct bits c = va_arg(args, struct bits);
    struct big d = va_arg(args, struct big);
    struct floats e = va_arg(args, struct floats);
    struct aligned f = va_arg(args, struct aligned);
    va_end(args);
    return n + a.d + a.s + b.l + c.f + c.b + d.v[2] + e.x + e.y + f.l;
}
