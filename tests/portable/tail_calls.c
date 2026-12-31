/* Functions whose last act is to call another, with arguments in and out of registers
 * and with things on the stack which the other one uses. Returns the number of the
 * failed check. */
#include <stdarg.h>

typedef int (*function)(int, int);
struct pair { long a, b; };
struct large { long values[6]; };

static int total;
int subtract(int a, int b) { return a - b; }
void add(int n) { total += n; }
int sum_of(int *values, int n) {
    int sum = 0;
    for (int i = 0; i < n; i++) sum += values[i];
    return sum;
}
double halve(double x) { return x / 2; }
signed char narrow(int x) { return x; }
unsigned char narrow_unsigned(int x) { return x; }
struct pair swap(struct pair p) { return (struct pair){p.b, p.a}; }
long sum_large(struct large l) { return l.values[0] + l.values[5]; }
long many(long a, long b, long c, long d, long e, long f, long g, long h, long i,
          long j) {
    return a + b * 2 + c * 3 + d * 4 + e * 5 + f * 6 + g * 7 + h * 8 + i * 9 + j * 10;
}
int variadic(int n, ...) {
    va_list list;
    va_start(list, n);
    int sum = 0;
    for (int i = 0; i < n; i++) sum = sum * 10 + va_arg(list, int);
    va_end(list);
    return sum;
}
double variadic_fp(int n, ...) {
    va_list list;
    va_start(list, n);
    double sum = 0;
    for (int i = 0; i < n; i++) sum = sum * 10 + va_arg(list, double);
    va_end(list);
    return sum;
}

/* These are global so that they aren't inlined away when they call each other. */
int is_odd(unsigned n);
int is_even(unsigned n) { return n == 0 ? 1 : is_odd(n - 1); }
int is_odd(unsigned n) { return n == 0 ? 0 : is_even(n - 1); }

int swapped(int a, int b) { return subtract(b, a); }
int through_pointer(function f, int a, int b) { return f(b, a); }
int from_table(const function *table, int which, int a, int b) {
    int extra = is_even(which);
    return table[which](a + extra, b);
}
/* The values are needed after a call, so are in registers which have to be saved. */
int after_call(function f, int a, int b, int c, int d) {
    int x = f(a, b), y = f(c, d), z = f(a, d);
    add(x + y);
    return f(x + y + z, a + b + c + d);
}
void only_sometimes(int n) {
    if (n > 5) add(n);
    else if (n > 2) add(n * 100);
}
void ignores_result(int n) { subtract(n, 1); }
int on_stack(int a) { int values[4] = {a, 2, 3, 4}; return sum_of(values, 4); }
int parameter(int a) { return sum_of(&a, 1); }
int variable_length(int n) {
    int values[n];
    for (int i = 0; i < n; i++) values[i] = i;
    return sum_of(values, n);
}
double fp(int a, double b, double c) { return halve(b * a + c); }
float converted(float x) { return halve(x); }
int narrowed(int x) { return narrow(x); }
signed char same_size(int x) { return narrow_unsigned(x); }
long widened(int x) { return subtract(x, 1); }
struct pair in_registers(long a, long b) { return swap((struct pair){a, b}); }
long by_reference(long a) { struct large l = {{a, 0, 0, 0, 0, 7}}; return sum_large(l); }
long too_many(long a) { return many(a, 2, 3, 4, 5, 6, 7, 8, 9, 10); }
long from_stack(long a, long b, long c, long d, long e, long f, long g, long h, long i) {
    return subtract(i, h) + 0L;
}
int from_stack_direct(int a, int b, int c, int d, int e, int f, int g, int h, int i,
                      int j) {
    return subtract(i, j);
}
int extras(int a) { return variadic(3, a, 2, 3); }
double extras_fp(double a) { return variadic_fp(2, a, 2.0); }
int with_changed_result(int a) { int r = subtract(a, 1); total = r; return r; }
int factorial(int n, int product) {
    return n <= 1 ? product : factorial(n - 1, product * n);
}
int by_switch(int n) {
    switch (n) {
    case 1: return subtract(n, 5);
    case 2: return swapped(n, 5);
    case 3: only_sometimes(n); return 3;
    default: return is_odd(n);
    }
}

int main(void) {
    const function table[] = {subtract, swapped};
    if (is_even(1001) || !is_odd(1001)) return 1;
    if (swapped(3, 10) != 7 || through_pointer(subtract, 3, 10) != 7) return 2;
    if (from_table(table, 0, 9, 4) != 6 || from_table(table, 1, 9, 4) != -5) return 3;
    total = 0;
    if (after_call(subtract, 10, 1, 20, 2) != 9 + 18 + 8 - 33 || total != 27) return 4;
    total = 0;
    only_sometimes(6), only_sometimes(3), only_sometimes(1), ignores_result(8);
    if (total != 306) return 5;
    if (on_stack(1) != 10 || parameter(8) != 8 || variable_length(5) != 10) return 6;
    if (fp(2, 3, 4) != 5 || converted(3) != 1.5f) return 7;
    if (narrowed(200) != -56 || same_size(200) != -56 || widened(-4) != -5) return 8;
    struct pair p = in_registers(1, 2);
    if (p.a != 2 || p.b != 1 || by_reference(4) != 11) return 9;
    if (too_many(1) != 385) return 10;
    if (from_stack(0, 0, 0, 0, 0, 0, 0, 5, 9) != 4) return 11;
    if (from_stack_direct(0, 0, 0, 0, 0, 0, 0, 0, 9, 3) != 6) return 12;
    if (extras(1) != 123 || extras_fp(1) != 12) return 13;
    if (with_changed_result(5) != 4 || total != 4) return 14;
    if (factorial(6, 1) != 720) return 15;
    if (by_switch(1) != -4 || by_switch(2) != 3 || by_switch(3) != 3) return 16;
    return by_switch(8) != 0 || by_switch(9) != 1 ? 17 : 0;
}
