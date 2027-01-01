/* Checks how structs are passed and returned. Either file can be compiled by
 * another compiler, to check that they agree. Returns the number of the failed
 * check. */
#include "struct_args.h"

#define I __builtin_complex(0.0f, 1.0f)

int complex_numbers(void) {
    struct with_complex a = {1.5f, 2 - 3 * I};
    struct long_complex b = {0.1L + 0.2L * I};
    a = with_complex(1, a, 2);
    if (a.x != 1.5f || a.z != 2 - 3 * I) return 20;
    if (long_complex(1, b, 2).z != b.z) return 21;
    if (narrow(1, 1.5f - 2 * I, 2) != 1.5f - 2 * I) return 22;
    if (normal(1, 1.5 - 2 * I, 2) != 1.5 - 2 * I) return 23;
    if (wide(1, b.z, 2) != b.z) return 24;
    if (many_complex(1, 2 * I, 3 + I, 4, 5 * I, 6, 7 - I) != 1 + 3 * I)
        return 25;
    float _Complex c = 2 + I;
    double _Complex d = 3 - 2 * I;
    long double _Complex e = 4 * I;
    if (variadic_complex(1, d, c, e, d, c, e, d, c, e) != 4 + 3 * I) return 26;
    return 0;
}

int main(void) {
    struct one_float a = {1.5f};
    struct floats b = {1.5f, -2.5f};
    struct doubles c = {{1.5, -2.5}};
    struct mixed d = {1.5, -300};
    char byte = 7;
    struct pointer e = {&byte, 2.5f};
    struct bits f = {1.5f, -9};
    struct long_bits g = {1.5f, -500000};
    struct unnamed h = {1.5f};
    struct packed i = {3, -2.5};
    struct bytes j = {{-1, 2, 3, 4, 5, 6, 7, 8, 9, 10, -11}};
    struct aligned k = {0.1L};
    struct big l = {{1, 2, 3}};
    union either m = {-2.5};

    if (one_float(1, a, 2).x != 1.5f) return 1;
    b = floats(1, b, 2);
    if (b.x != 1.5f || b.y != -2.5f) return 2;
    c = doubles(1, c, 2);
    if (c.v[0] != 1.5 || c.v[1] != -2.5) return 3;
    d = mixed(1, d, 2);
    if (d.d != 1.5 || d.s != -300) return 4;
    e = pointer(1, e, 2);
    if (e.p != &byte || e.f != 2.5f) return 5;
    f = bits(1, f, 2);
    if (f.f != 1.5f || f.b != -9) return 6;
    g = long_bits(1, g, 2);
    if (g.f != 1.5f || g.b != -500000) return 7;
    if (unnamed(1, h, 2).f != 1.5f) return 8;
    i = packed(1, i, 2);
    if (i.c != 3 || i.d != -2.5) return 9;
    j = bytes(1, j, 2);
    if (j.v[0] != -1 || j.v[7] != 8 || j.v[8] != 9 || j.v[10] != -11) return 10;
    if (aligned(1, k, 2).l != 0.1L) return 11;
    l = big(1, l, 2);
    if (l.v[0] != 1 || l.v[1] != 2 || l.v[2] != 3) return 12;
    if (either(1, m, 2).d != -2.5) return 13;

    k.l = 0.5L;
    if (many(d, e, j, l, d, j, k, b) != -609.0) return 14;
    if (variadic(1, d, k, f, l, b, k) != -302.0) return 15;
    aligned_big n = {{4, 5, 6}};
    if (by_name(1, 2, 3, 4, 5, 6, 7, l) != 13) return 27;
    if (by_name(1, 2, 3, 4, 5, 6, 7, n) != 22) return 28;
    if (by_name_variadic(1, 2, 3, 4, 5, 6, 7, n, 8) != 23) return 29;
    return complex_numbers();
}
