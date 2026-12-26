/* Checks _Alignas. Returns the number of the failed check. */
#include <stdalign.h>
#include <stdarg.h>
#include <stddef.h>
#include <string.h>

#define IS_ALIGNED(p, n) ((unsigned long)(p) % (n) == 0)

alignas(64) char global[3] = "ab";
static _Alignas(128) int zeros;
char before = 1;
const alignas(double) char typed = 2;
extern int redeclared;
extern _Alignas(256) int redeclared;
int redeclared = 3;
int _Alignas(16) _Alignas(32) strictest = 4, *both;
_Alignas(0) int nothing;
int attribute __attribute__((aligned(64))) = 5;

struct line { char a; alignas(64) int b; char c; };
struct pair { alignas(8) char a, b; _Alignas(long double) struct { int c; }; };
struct vector { alignas(32) float v[8]; };
_Static_assert(sizeof(struct line) == 128, "");
_Static_assert(alignof(struct line) == 64, "");
_Static_assert(offsetof(struct pair, b) == 8, "");
_Static_assert(offsetof(struct pair, c) == 16, "");
_Static_assert(sizeof(struct pair) == 32, "");
_Static_assert(alignof(struct vector) == 32, "");
alignas(32) char text[] = "text";
extern alignas(64) struct later later;
struct later { int a; } later = {7};
int *literal = (alignas(64) int[]){1, 2};
struct line lines[2] = {{1, 2, 3}, {4, 5, 6}};

/* Those after the first six are on the stack, below an aligned frame. */
int many(int a, int b, int c, int d, int e, int f, int g, char h, double i) {
    alignas(128) int here = a + b + c + d + e + f;
    int *p = &here;
    if (!IS_ALIGNED(p, 128)) return -1;
    return *p + g * 100 + h * 1000 + (int)i * 10000;
}

int by_value(int n, struct line l, struct vector v, int m) {
    if (!IS_ALIGNED(&l, 64) || !IS_ALIGNED(&v, 32)) return -1;
    return n + l.a + l.b + l.c + (int)v.v[7] + m;
}

struct line returned(int n) {
    struct line l = {n, n + 1, n + 2};
    return l;
}

int variadic(int n, ...) {
    alignas(64) char buffer[10];
    va_list args;
    int total = IS_ALIGNED(buffer, 64) ? 0 : -1000;
    va_start(args, n);
    total += va_arg(args, struct vector).v[1];
    for (int i = 0; i < n; i++) total += va_arg(args, int);
    total += va_arg(args, struct line).b;
    va_end(args);
    return total;
}

int recursive(int n) {
    alignas(64) int here = n;
    int *p = &here, below = n > 0 ? recursive(n - 1) : 0;
    return IS_ALIGNED(p, 64) && *p == n && below >= 0 ? below + 1 : -1000;
}

int main(void) {
    if (!IS_ALIGNED(global, 64) || !IS_ALIGNED(&zeros, 128)) return 1;
    if (!IS_ALIGNED(&typed, 8) || !IS_ALIGNED(&redeclared, 256)) return 2;
    if (!IS_ALIGNED(&strictest, 32) || !IS_ALIGNED(&both, 32)) return 3;
    if (!IS_ALIGNED(&attribute, 64) || !IS_ALIGNED(lines, 64)) return 4;
    if (sizeof global != 3 || strcmp(global, "ab") || lines[1].b != 5) return 5;
    if (zeros || before != 1 || typed != 2 || strictest != 4) return 6;

    if (!IS_ALIGNED(text, 32) || sizeof text != 5) return 17;
    if (!IS_ALIGNED(&later, 64) || later.a != 7) return 18;
    if (!IS_ALIGNED(literal, 64) || literal[1] != 2) return 19;
    int *local = (alignas(128) int[]){3, 4};
    if (!IS_ALIGNED(local, 128) || local[1] != 4) return 20;

    char small = 1;
    alignas(16) char middle = 2;
    static alignas(512) char kept = 3;
    register int quick = 4;
    if (!IS_ALIGNED(&middle, 16) || !IS_ALIGNED(&kept, 512)) return 7;
    if (small + middle + kept + quick != 10) return 8;

    if (many(1, 2, 3, 4, 5, 6, 7, 8, 9.5) != 98721) return 9;
    struct vector v = {{1, 2, 3, 4, 5, 6, 7, 8}};
    if (by_value(10, lines[1], v, 20) != 53) return 10;
    if (by_value(10, returned(1), v, 20) != 44) return 11;
    if (variadic(8, v, 1, 2, 3, 4, 5, 6, 7, 8, lines[0]) != 40) return 12;
    if (recursive(5) != 6) return 13;

    int (*volatile call)(int, int, int, int, int, int, int, char, double) = many;
    for (alignas(64) int i = 0; i < 3; i++) {
        alignas(32) char inner[5] = {i};
        int *p = &i;
        if (!IS_ALIGNED(p, 64) || !IS_ALIGNED(inner, 32)) return 14;
        if (inner[0] != i || inner[4]) return 15;
        if (call(i, 0, 0, 0, 0, 0, 1, 1, 1) != 11100 + i) return 16;
    }
    return 0;
}
