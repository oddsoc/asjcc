/* Checks _Generic. Returns the number of the failed check. */
#include <stddef.h>
#include <string.h>

struct point { int x, y; };
union number { int i; float f; };
typedef unsigned long size;
enum { ONE = 1 };

#define KIND(x) _Generic((x), \
    _Bool: 1, char: 2, signed char: 3, unsigned char: 4, short: 5, \
    unsigned short: 6, int: 7, unsigned: 8, long: 9, unsigned long: 10, \
    long long: 11, unsigned long long: 12, float: 13, double: 14, \
    long double: 15, char *: 16, const char *: 17, void *: 18, \
    struct point: 19, union number: 20, struct point *: 21, \
    int (*)(int): 22, int (*)[3]: 23, int *: 24, default: 0)

#define name(x) _Generic((x), int: "int", double: "double", default: "other")
#define twice(x) _Generic((x), int: twice_int, double: twice_double)(x)

int twice_int(int n) { return n * 2; }
double twice_double(double n) { return n * 2; }
int count(int *calls) { return ++*calls; }

/* What's chosen is constant if its expression is. */
int global = _Generic(1.0f, float: 5, default: 6);
char sized[_Generic(global, int: 3, default: 1)];
char text[] = "from a file";
const char *kind = _Generic(text, char *: "pointer", default: "array");
_Static_assert(_Generic((size)0, unsigned long: 1, default: 0), "a typedef");

int types(void) {
    char c = 0;
    signed char sc = 0;
    unsigned char uc = 0;
    short s = 0;
    unsigned short us = 0;
    const long cl = 0;
    volatile float f = 0;
    int a[3] = {0};
    struct point p = {0};
    const struct point *cp = &p;
    union number u = {0};

    if (KIND((_Bool)1) != 1 || KIND(c) != 2 || KIND(sc) != 3) return 1;
    if (KIND(uc) != 4 || KIND(s) != 5 || KIND(us) != 6) return 2;
    if (KIND(1) != 7 || KIND(1u) != 8 || KIND('a') != 7) return 3;
    if (KIND(1L) != 9 || KIND(1UL) != 10 || KIND(1LL) != 11) return 4;
    if (KIND(1ULL) != 12 || KIND(1.0f) != 13 || KIND(1.0) != 14) return 5;
    if (KIND(1.0L) != 15 || KIND("a") != 16 || KIND(kind) != 17) return 6;
    if (KIND((void *)0) != 18 || KIND(p) != 19 || KIND(u) != 20) return 7;
    if (KIND(&p) != 21 || KIND(cp) != 0 || KIND(*cp) != 19) return 8;
    if (KIND(twice_int) != 22 || KIND(&a) != 23 || KIND(a) != 24) return 9;

    /* Small types are promoted by operators, and qualifiers are dropped. */
    if (KIND(c + c) != 7 || KIND(+us) != 7 || KIND(-uc) != 7) return 10;
    if (KIND(cl) != 9 || KIND(f) != 13 || KIND(cl + 1u) != 9) return 11;
    if (KIND(s ? 1 : 2.0) != 14 || KIND(!f) != 7 || KIND(ONE) != 7) return 12;
    if (KIND(sizeof c) != 10 || KIND(&a[1] - a) != 9) return 13;
    if (KIND((c, s)) != 5 || KIND(s = 1) != 5 || KIND(c++) != 2) return 14;
    return 0;
}

int main(void) {
    int failed = types();
    if (failed) return failed;

    if (twice(4) != 8 || twice(1.5) != 3) return 21;
    if (strcmp(name(1.0), "double") || strcmp(name('a'), "int")) return 22;
    if (global != 5 || sizeof sized != 3 || strcmp(kind, "pointer")) return 23;

    /* Only what's chosen is run. */
    int a = 0, b = 0;
    int n = _Generic(count(&a), int: count(&b), default: count(&a));
    if (n != 1 || a != 0 || b != 1) return 24;

    /* It's still something which can be assigned to. */
    double d = 0;
    _Generic(1, int: a, default: d) = 7;
    if (a != 7 || *&_Generic(1.0, double: b, int: a) != 1) return 25;
    struct point p = {1, 2};
    if (_Generic(0, int: p, default: 0).y != 2) return 26;
    if (_Generic(0, default: 3, long: 4) + 1 != 4) return 27;
    if (_Generic(1, int: _Generic(1L, int: 1, long: 2), long: 3) != 2) return 28;
    if (_Generic((int (*)[2])0, int (*)[]: 1, default: 2) != 1) return 29;
    if (_Generic((const int *)0, int *: 1, const int *: 2) != 2) return 30;
    int *null = _Generic(0, int: 0);
    if (null || sizeof(_Generic(0, int: sized)) != 3) return 31;
    if (_Generic((struct point){1, 2}, struct point: 1) != 1) return 32;
    switch (3) {
    case _Generic(d, double: 3): break;
    default: return 33;
    }
    return 0;
}
