/* Checks function pointers. Returns the number of the failed check. */
typedef int binary(int a, int b);
typedef int (*unary)(int x);
typedef struct { long a, b, c; } big;
typedef struct { double x; int n; } mixed;

struct shape {
    int size;
    int (*area)(const struct shape *s);
    struct shape *(*next)(struct shape *s);
};

int calls;
unary global;

int add(int a, int b) { return a + b; }
int sub(int a, int b) { return a - b; }
int negate(int x) { return -x; }
int square(int x) { return x * x; }
void count(void) { calls++; }
int area(const struct shape *s) { return s->size * s->size; }
struct shape *next(struct shape *s) { return s + 1; }
double halve(double x) { return x / 2; }
big make_big(long a, long b, long c) {
    big result = {a, b, c};
    return result;
}
mixed make_mixed(double x, int n) {
    mixed result = {x, n};
    return result;
}
long many(int a, int b, int c, int d, int e, int f, long g, char h, double i) {
    return a + b * 2 + c * 3 + d * 4 + e * 5 + f * 6 + g * 7 + h * 8 + i;
}

int apply_unnamed(int (int), int);
int apply(binary *f, int a, int b) { return f(a, b); }
int apply_name(int f(int, int), int a, int b) { return (*f)(a, b); }
int apply_typedef(binary f, int a, int b) { return f(a, b); }
int apply_unnamed(int f(int), int x) { return f(x); }
unary choose(int which) { return which ? square : &negate; }
int (*choose_long(int which))(int) { return which ? negate : square; }
int change(void) {
    global = square;
    return 3;
}

int main(void) {
    int (*f)(int, int) = add;
    if (f(2, 3) != 5) return 1;
    f = &sub;
    if ((*f)(2, 3) != -1 || (**f)(5, 3) != 2 || (***sub)(1, 1)) return 2;
    if (apply(add, 1, 2) != 3 || apply(&sub, 1, 2) != -1) return 3;
    if (apply_name(f, 4, 1) != 3 || apply_typedef(add, 4, 1) != 5) return 4;

    void (*g)(void) = count;
    g();
    (*g)();
    if (calls != 2) return 5;

    if (choose(1)(5) != 25 || choose(0)(5) != -5) return 6;
    if (choose_long(1)(5) != -5) return 7;

    global = negate;
    if (global(4) != -4) return 8;
    change();
    if (global(4) != 16) return 9;

    int (*table[])(int, int) = {add, sub, add};
    int total = 0;
    for (int i = 0; i < 3; i++)
        total += table[i](10, i);
    if (total != 10 + 9 + 12) return 10;

    struct shape shapes[2] = {{3, area, next}, {4, area, 0}};
    struct shape *s = shapes;
    if (s->area(s) != 9 || shapes[1].area(&shapes[1]) != 16) return 11;
    if (s->next(s)->area(s->next(s)) != 16) return 12;
    if (shapes[1].next) return 13;

    big (*make)(long, long, long) = make_big;
    big b = make(1, 2, 3);
    if (b.a != 1 || b.c != 3 || make(4, 5, 6).b != 5) return 14;
    mixed (*mix)(double, int) = make_mixed;
    if (mix(1.5, 2).x + mix(1.5, 2).n != 3.5) return 15;
    double (*h)(double) = halve;
    if (h(3) != 1.5) return 16;
    long (*m)(int, int, int, int, int, int, long, char, double) = many;
    if (m(1, 2, 3, 4, 5, 6, 7, 8, 9.0) != 213) return 17;

    if (f == add || f != sub || !f) return 18;
    f = 0;
    if (f) return 19;
    void *any = (void *)add;
    if (((binary *)any)(6, 7) != 13) return 20;
    unsigned long size = sizeof(void *);
    if (sizeof(f) != size || sizeof(&add) != size) return 21;
    if (sizeof(int (*)(int)) != size) return 21;
    unary *indirect = &global;
    if ((*indirect)(3) != 9 || indirect[0](4) != 16) return 22;
    if ((1 ? add : sub)(1, 1) != 2 || (calls++, sub)(1, 1) != 0) return 23;
    unary volatile v = negate;
    if (v(1) != -1) return 24;
    if (apply_unnamed(square, 3) != 9) return 25;
    if (sizeof(int (*(*)(int))(void)) != size) return 25;
    add;
    return 0;
}
