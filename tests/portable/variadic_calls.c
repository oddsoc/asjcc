/* Checks calls to variadic functions. Returns the number of the failed check. */
int snprintf(char *buf, unsigned long size, const char *format, ...);
int sscanf(const char *str, const char *format, ...);
int strcmp(const char *a, const char *b);

typedef int formatter(char *, unsigned long, const char *, ...);
struct handlers { formatter *print; int (*scan)(const char *, const char *, ...); };

/* a variadic function doesn't have to use its extra arguments */
int first(int a, ...);
int first(int a, ...) { return a; }
double second(int a, double b, ...) { return a + b; }

char buf[256];
int calls;

int next(void) { return ++calls; }
int is(const char *expected) { return !strcmp(buf, expected); }

int main(void) {
    if (snprintf(buf, sizeof buf, "none") != 4 || !is("none")) return 1;
    snprintf(buf, sizeof buf, "%d %s %c", 42, "text", 'x');
    if (!is("42 text x")) return 2;

    /* small types are promoted */
    signed char c = -5;
    unsigned char uc = 250;
    short s = -300;
    unsigned short us = 65535;
    float f = 1.5f;
    snprintf(buf, sizeof buf, "%d %d %d %d %.2f", c, uc, s, us, f);
    if (!is("-5 250 -300 65535 1.50")) return 3;
    snprintf(buf, sizeof buf, "%ld %lu %u %llx", -1L, ~0ul, -1u, 1ull << 40);
    if (!is("-1 18446744073709551615 4294967295 10000000000")) return 4;

    /* more than fit in registers */
    snprintf(buf, sizeof buf, "%d%d%d%d%d%d%d %g %g %g %g %g %g %g %g %g %g",
             1, 2, 3, 4, 5, 6, 7, 1.0, 2.0f, 3.0, 4.5, 5.0, 6.0, 7.0, 8.0, 9.5f,
             10.0);
    if (!is("1234567 1 2 3 4.5 5 6 7 8 9.5 10")) return 5;
    snprintf(buf, sizeof buf, "%d %g %d %g %s %g", 1, .5, 2, f, "z", f * f);
    if (!is("1 0.5 2 1.5 z 2.25")) return 6;

    /* arrays and functions are passed as pointers */
    int array[2] = {3, 4};
    snprintf(buf, sizeof buf, "%d%d", array == &array[0], first(8, main, array));
    if (!is("18")) return 7;

    /* through pointers */
    struct handlers h = {snprintf, sscanf};
    formatter *print = c ? snprintf : 0;
    print(buf, sizeof buf, "%.1f|%5d|%-4d|", f, next(), next());
    if (!is("1.5|    1|2   |") && !is("1.5|    2|1   |")) return 8;
    (*h.print)(buf, sizeof buf, "%s%.0f", "p", 2.0);
    if (!is("p2")) return 9;

    int i = 0;
    double d = 0;
    if (h.scan("17 2.5 word", "%d %lf %s", &i, &d, buf) != 3) return 10;
    if (i != 17 || d != 2.5 || !is("word")) return 11;

    struct { long a, b, c; } big = {1, 2, 3};
    if (first(5) != 5 || first(6, 1.5, big, 'c', f) != 6) return 12;
    if (second(1, 2, 3.0, 4) != 3 || second(1, 2.5f) != 3.5) return 13;
    return 0;
}
