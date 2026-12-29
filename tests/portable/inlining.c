/* Checks functions which are short enough to be put where they're called, and ones
 * which can't be. Returns the number of the failed check. */
#include <stdarg.h>
#include <stdint.h>

/* More than one return, and changes to a parameter. */
static int clamp(int x, int max) {
    if (x > max) return max;
    if (x < 0) x = 0;
    return x;
}

static int count_down(int n) {
    int steps = 0;
    while (n > 0) {
        n -= 2;
        steps++;
    }
    return steps;
}

/* Every call uses the same variable. */
static int next(void) {
    static int count;
    return ++count;
}

static void swap(int *a, int *b) {
    int old = *a;
    *a = *b;
    *b = old;
}

static int through_pointer(int x) {
    int *ptr = &x;
    *ptr += 1;
    return x;
}

struct pair { long a, b; };
struct large { int items[6]; };

static struct pair flip(struct pair pair) {
    struct pair result = {pair.b, pair.a};
    pair.a = 0;
    return result;
}

static int last(struct large large) {
    large.items[0] = 9;
    return large.items[5];
}

/* What's returned is converted, and so is what's passed. */
static unsigned char low_byte(int x) { return x; }
static _Bool is_set(double x) { return x; }
static float half(float x) { return x / 2; }
static long double twice(long double x) { return x + x; }

static double maybe(int x) {
    if (x) return 1.5;
}

static const char *name(int x) {
    switch (x) {
        case 0: return "zero";
        case 1: return "one";
    }
    return 0;
}

/* These call each other, or themselves. */
static int is_odd(unsigned n);
static int is_even(unsigned n) { return n == 0 ? 1 : is_odd(n - 1); }
static int is_odd(unsigned n) { return n == 0 ? 0 : is_even(n - 1); }
static int factorial(int n) { return n < 2 ? 1 : n * factorial(n - 1); }

static int fib(int n) { return n < 2 ? n : fib(n - 1) + fib(n - 2); }
static int gcd(int a, int b) { return b ? gcd(b, a % b) : a; }

/* The parameters and variables of each level have to be kept apart. */
static int moves(int n, int from, int to, int spare) {
    static int nr_moves;
    if (n == 0) return nr_moves;
    int before = nr_moves;
    moves(n - 1, from, spare, to);
    nr_moves += from * 3 + to;
    int middle = nr_moves;
    moves(n - 1, spare, to, from);
    return n * 100000 + (middle - before) * 100 + nr_moves - middle;
}

struct tree { struct tree *left, *right; int value; };
static void in_order(const struct tree *tree, int *total) {
    if (!tree) return;
    in_order(tree->left, total);
    *total = *total * 10 + tree->value;
    in_order(tree->right, total);
}

/* Each level has a variable in memory. */
static int depth(int n, int *above) {
    int here = above ? *above + 1 : 1;
    int below = n > 1 ? depth(n - 1, &here) : 0;
    return here > below ? here : below;
}

static int add(int a, int b) { return a + b; }
static int add3(int a, int b, int c) { return add(add(a, b), c); }
static int add6(int a, int b, int c) { return add3(a, b, c) + add3(a, b, c); }

/* The stack has to be the same after each call. */
static int fill(int n) {
    char bytes[n];
    bytes[n - 1] = 3;
    return bytes[n - 1];
}

static int second(int n, ...) {
    va_list args;
    va_start(args, n);
    (void)va_arg(args, int);
    n = va_arg(args, int);
    va_end(args);
    return n;
}

static int ignores_rest(int n, ...) { return n; }

/* Without a prototype. */
static int old_style(a, b) short a; float b; { return a + (int)b; }

static int is_aligned(void) {
    _Alignas(64) char byte = 1;
    return (uintptr_t)&byte % 64 == 0 && byte;
}

static int spin(volatile int *flag) {
    volatile int seen = *flag;
    return seen + seen;
}

static inline int sum(const int *items, int n) {
    int total = 0;
    for (int i = 0; i < n; i++) total += items[i];
    return total;
}

static int unused(int x) { return x; }

int main(void) {
    if (clamp(5, 3) != 3 || clamp(-5, 3) != 0 || clamp(2, 3) != 2) return 1;

    int n = 5;
    if (count_down(n) != 3 || n != 5 || clamp(n, 9) != n) return 2;

    int total = 0;
    for (int i = 0; i < 4; i++) total += count_down(i) + next();
    if (total != 14 || next() != 5) return 3;

    int a = 1, b = 2;
    swap(&a, &b);
    if (a != 2 || b != 1 || through_pointer(a) != 3 || a != 2) return 4;

    struct pair pair = {3, 4};
    pair = flip(pair);
    if (pair.a != 4 || pair.b != 3 || flip(flip(pair)).a != 4) return 5;
    struct large large = {{1, 2, 3, 4, 5, 6}};
    if (last(large) != 6 || large.items[0] != 1) return 6;

    if (low_byte(0x1ff) != 0xff || is_set(0.25) != 1 || is_set(0)) return 7;
    if (half(3) != 1.5f || twice(1.25L) != 2.5L) return 8;
    maybe(0);
    if (maybe(1) != 1.5) return 9;
    if (*name(0) != 'z' || *name(1) != 'o' || name(2)) return 10;

    if (!is_even(10) || is_even(7) || factorial(5) != 120) return 11;
    if (add6(1, 2, 3) != 12) return 12;
    if (fib(20) != 6765 || gcd(1071, 462) != 21 || depth(9, 0) != 9) return 22;
    if (moves(5, 0, 1, 2) != 505364) return 23;

    struct tree leaves[] = {{0, 0, 1}, {0, 0, 3}, {0, 0, 5}};
    struct tree branch = {&leaves[0], &leaves[1], 2};
    struct tree root = {&branch, &leaves[2], 4};
    int digits = 0;
    in_order(&root, &digits);
    if (digits != 12345) return 24;

    for (int i = 0; i < 100000; i++) {
        if (fill(1000) != 3) return 13;
    }
    if (second(1, 2, 3) != 3 || ignores_rest(4, 5, 6.0) != 4) return 14;
    if (old_style(3, 4.5) != 7) return 15;
    if (!is_aligned()) return 16;

    volatile int flag = 4;
    if (spin(&flag) != 8) return 17;

    int (*function)(int, int) = add;
    if (function(1, 2) != 3 || add(1, 2) != 3) return 18;
    if (sum((int[]){1, 2, 3}, 3) != 6) return 19;

    /* Neither side should run when it isn't needed. */
    int before = next();
    if ((a == 0 && next()) || !(a == 2 || next())) return 20;
    if (next() != before + 1) return 21;
    return 0;
}
