/* Checks functions which are declared or defined without a prototype. */
#include <stdarg.h>
#include <stdio.h>

struct pair {
    long a, b;
};
struct big {
    int values[10];
};

typedef int number;

int no_params();
int later();
int promoted(int, double);
double *pointer();

static int add(a, b) int a, b; { return a + b; }

static int mixed(c, s, f, d, p, b)
    register signed char c;
    short s;
    float f;
    double d;
    const char *p;
    _Bool b;
{
    return c == -1 && s == -2 && f == 1.5f && d == 2.5 && p[1] == 'i' && b == 1;
}

/* The declarations don't have to be in the same order. */
static long reorder(first, second, third) long third; number first; char second;
{
    return first * 100 + second * 10 + third;
}

static int arrays(a, f, n) int a[], f(), n; {
    int total = 0;
    for (int i = 0; i < n; i++) total += f(a[i], 1);
    return total;
}

static struct pair swap(p) struct pair p; {
    struct pair result = {p.b, p.a};
    return result;
}

static int sum(b, last) struct big b; int last; {
    int total = last;
    for (int i = 0; i < 10; i++) total += b.values[i];
    return total;
}

/* Some of these are passed on the stack. */
static int many(a, b, c, d, e, f, g, h, x)
    int a, b, c, d, e, f;
    unsigned char g;
    float h;
    float x;
{
    return a + b + c + d + e + f == 21 && g == 7 && h == 8.5f && x == 9.25f;
}

static int floats(a, b, c, d, e, f, g, h, i) float a, b, c, d, e, f, g, h, i; {
    return a == 1 && b == 2 && c == 3 && d == 4 && e == 5 && f == 6 && g == 7
        && h == 8 && i == 9;
}

static int modified(x) float x; {
    float *p = &x;
    *p += 1;
    x *= 2;
    return x == 5;
}

/* The return type is a pointer to a function. */
static int (*choose(which))(int, int) int which; {
    return which ? 0 : add;
}

static int count(n) int n; { return n == 0 ? 0 : 1 + count(n - 1); }

static double with_prototype(double a) { return a * 2; }

/* This can be combined with the prototype, as nothing is promoted. */
int promoted(i, d) int i; double d; { return i + d; }

int main() {
    char buffer[40];
    double (*fp)() = with_prototype;
    int (*format)() = 0;
    struct pair p = {1, 2};
    struct big b = {{1, 2, 3, 4, 5, 6, 7, 8, 9, 10}};
    int values[3] = {1, 2, 3};
    signed char minus_one = -1;
    short minus_two = -2;
    float one_and_half = 1.5f;
    _Bool yes = 1;

    if (no_params() != 3) return 1;
    if (later(1, 2.0f, 'c') != 102) return 2;
    if (add(1, 2) != 3) return 3;
    if (!mixed(minus_one, minus_two, one_and_half, 2.5, "hi", yes)) return 4;
    if (!mixed(255, 65534, 1.5, 2.5, "hi", 6)) return 5;
    if (reorder(1, '\2', 3L) != 123) return 6;
    if (arrays(values, add, 3) != 9) return 7;
    p = swap(p);
    if (p.a != 2 || p.b != 1) return 8;
    if (sum(b, 5) != 60) return 9;
    if (!many(1, 2, 3, 4, 5, 6, 7, 8.5f, 9.25)) return 10;
    if (!floats(1.f, 2.f, 3.f, 4.f, 5.f, 6.f, 7.f, 8.f, 9.f)) return 11;
    if (!modified(1.5f)) return 12;
    if (choose(0)(4, 5) != 9 || choose(1)) return 13;
    if (count(20) != 20) return 14;
    if (fp(2.5) != 5) return 15;
    if (promoted(1, 2) != 3) return 16;
    if (*pointer() != 7) return 17;
    if (_Generic(add, int (*)(int, int): 1, default: 0) != 1) return 18;
    if (_Generic(add, int (*)(char): 1, default: 2) != 2) return 19;
    return format != 0;
}

int no_params() { return 3; }

int later(a, f, c) int a; double f; int c; { return a + (int)f + c; }

double *pointer() {
    static double value = 7;
    return &value;
}
