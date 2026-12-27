/* Checks variadic functions which use their extra arguments. Returns the number
 * of the failed check. */
#include <stdarg.h>

int vsnprintf(char *buf, unsigned long size, const char *format, va_list args);
int strcmp(const char *a, const char *b);

struct point { int x, y; };
struct mixed { double d; long l; };
struct floats { float a, b, c; };
struct big { long v[4]; };
struct reader { int count; va_list args; };

char buf[256];

int is(const char *expected) { return !strcmp(buf, expected); }

int sum(int count, ...) {
    int total = 0;
    va_list args;
    va_start(args, count);
    while (count--)
        total += va_arg(args, int);
    va_end(args);
    return total;
}

double sum_all(const char *types, ...) {
    double total = 0;
    va_list args;
    va_start(args, types);
    for (; *types; types++) {
        switch (*types) {
        case 'i': total += va_arg(args, int); break;
        case 'l': total += va_arg(args, long); break;
        case 'd': total += va_arg(args, double); break;
        case 's': total += *va_arg(args, char *) - '0'; break;
        case 'p': total += va_arg(args, struct point).y; break;
        case 'm': {
            struct mixed m = va_arg(args, struct mixed);
            total += m.d * m.l;
            break;
        }
        case 'f': {
            struct floats f = va_arg(args, struct floats);
            total += f.a + f.b * f.c;
            break;
        }
        case 'b': total += va_arg(args, struct big).v[3]; break;
        }
    }
    va_end(args);
    return total;
}

int format(const char *fmt, ...) {
    va_list args;
    va_start(args, fmt);
    int len = vsnprintf(buf, sizeof buf, fmt, args);
    va_end(args);
    return len;
}

/* the caller sees how far a function it passes a list to has got, but only if
 * a list is an array, or it passes a pointer to one */
int next(va_list args) { return va_arg(args, int); }
int next_through(va_list *args) { return va_arg(*args, int); }
int shared(int first, ...) {
    va_list args;
    va_start(args, first);
    int a = sizeof args != sizeof(void *) ? next(args) : next_through(&args), b = next_through(&args), c = va_arg(args, int);
    va_end(args);
    return first * 1000 + a * 100 + b * 10 + c;
}

int twice(int count, ...) {
    va_list args, again;
    int total = 0;
    va_start(args, count);
    total = va_arg(args, int);
    va_copy(again, args);
    for (int i = 1; i < count; i++)
        total += va_arg(args, int);
    va_end(args);
    for (int i = 1; i < count; i++)
        total += 100 * va_arg(again, int);
    va_end(again);
    va_start(args, count);
    total += 10000 * va_arg(args, int);
    va_end(args);
    return total;
}

/* the named parameters use registers and the stack too */
double named(double a, int b, float c, struct mixed d, long e, long f, long g,
             long h, long i, struct big j, ...) {
    va_list args;
    va_start(args, j);
    double r = va_arg(args, double);
    r += va_arg(args, int) * 10;
    va_end(args);
    return r + (a + b + c + d.d + d.l + e + f + g + h + i + j.v[0]) * 1000;
}

struct big in_memory(int count, ...) {
    struct reader r = {count};
    struct big b = {{0}};
    va_start(r.args, count);
    for (int i = 0; i < r.count; i++)
        b.v[i % 4] += va_arg(r.args, long);
    va_end(r.args);
    return b;
}

int main(void) {
    if (sum(0) != 0 || sum(3, 1, 2, 3) != 6) return 1;
    if (sum(10, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10) != 55) return 2;
    float f = 1.5f;
    char c = 'c';
    if (sum_all("idldi", 1, 2.5, 3L, f, c) != 107) return 3;
    if (sum_all("dddddddddd", 1., 2., 3., 4., 5., 6., 7., 8., 9., 10.) != 55)
        return 4;
    struct point p = {1, 2};
    struct mixed m = {1.5, 4};
    struct floats fl = {1, 2, 3};
    struct big b = {{1, 2, 3, 4}};
    if (sum_all("pmfbs", p, m, fl, b, "7") != 26) return 5;
    /* a struct is only taken from registers if all of it is in them */
    if (sum_all("iiiipmi", 1, 1, 1, 1, p, m, 5) != 17) return 6;
    if (sum_all("mmmmmmmlb", m, m, m, m, m, m, m, 3L, b) != 49) return 7;
    if (sum_all("dddddddfd", 1., 1., 1., 1., 1., 1., 1., fl, 9.) != 23) return 8;
    if (format("%d %s %.2f %c", 42, "text", f, c) != 14) return 9;
    if (!is("42 text 1.50 c")) return 10;
    format("%d%d%d%d%d%d%d %g%g", 1, 2, 3, 4, 5, 6, 7, .5, f);
    if (!is("1234567 0.51.5")) return 11;
    if (shared(1, 2, 3, 4) != 1234 || twice(3, 1, 2, 3) != 10506) return 12;
    if (named(1, 2, 3, m, 1, 1, 1, 1, 1, b, 0.5, 7) != 17570.5) return 13;
    if (in_memory(7, 1L, 2L, 3L, 4L, 5L, 6L, 7L).v[2] != 10) return 14;
#ifdef __x86_64__
    if (sizeof(va_list) != 24) return 15;
#endif
    return 0;
}
