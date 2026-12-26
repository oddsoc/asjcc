/* Checks function definitions with unnamed parameters. Returns the number of
 * the failed check. */
#include <stdarg.h>

struct small { int a, b; };
struct mixed { double d; long n; };
struct large { long n[4]; };
typedef int number;
typedef void nothing;

int first(int a, int) { return a; }
int second(int, int b) { return b; }
int none(int, char *, double) { return 3; }
int typedefs(number, number n) { return n; }
int nothing_at_all(nothing) { return 4; }
double doubles(double, int, double b, float, float c) { return b + c; }
int structs(struct small, struct mixed, struct large, struct small s, int n) {
    return s.a * 10 + s.b + n;
}
struct large big(struct large, struct large l, int) { l.n[0]++; return l; }
int arrays(int[3], int a[], int[const static 2], int (*)[4], int b[2]) {
    return a[0] + b[1];
}
int functions(int(int), int f(int), int (*)(void), int n) { return f(n); }
long stack(int, int, int, int, int, int, int, long, char, long j, short, long l,
           double) {
    return j * 100 + l;
}
int qualified(const int, volatile long, register int, const int n) { return n; }
int shadowed(int, int a) { int b = 1; { int c = 2; b += c; } return a + b; }
int calls(int, int b) { return second(b, first(b + 1, b)) + b; }
int variadic(int, int count, ...) {
    va_list args;
    int sum = 0;
    va_start(args, count);
    while (count--) sum += va_arg(args, int);
    va_end(args);
    return sum;
}
int variadic_unnamed(int, ...) { return 9; }
long double wide(long double, int, long double x) { return x; }
static int triple(int n) { return n * 3; }

int main(void) {
    int a[4] = {1, 2, 3, 4}, grid[1][4] = {{0}};
    struct small s = {5, 6};
    struct mixed m = {1.5, 7};
    struct large l = {{8, 9, 10, 11}}, other = {{20, 21, 22, 23}};

    if (first(1, 2) != 1 || second(1, 2) != 2 || none(1, 0, 2) != 3) return 1;
    if (typedefs(1, 2) != 2 || nothing_at_all() != 4) return 2;
    if (doubles(1, 2, 3, 4, 5) != 8) return 3;
    if (structs(s, m, l, s, 4) != 60) return 4;
    other = big(l, other, 1);
    if (other.n[0] != 21 || other.n[3] != 23 || l.n[0] != 8) return 5;
    if (arrays(a, a + 1, a, grid, a + 2) != 6) return 6;
    if (functions(triple, triple, 0, 5) != 15) return 7;
    if (stack(1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13) != 1012) return 8;
    if (qualified(1, 2, 3, 4) != 4 || shadowed(1, 2) != 5) return 9;
    if (calls(1, 2) != 5 || variadic(1, 3, 10, 20, 30) != 60) return 10;
    if (variadic_unnamed(1, 2) != 9 || wide(1.5L, 2, 3.5L) != 3.5L) return 11;
    return 0;
}
