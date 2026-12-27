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

double many(struct mixed a, struct pointer b, struct bytes c, struct big d,
            struct mixed e, struct bytes f, struct aligned g, struct floats h) {
    return a.d + a.s + *b.p + b.f + c.v[0] + c.v[10] + d.v[2] + e.d + e.s
        + f.v[0] + f.v[10] + g.l + h.x + h.y;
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
