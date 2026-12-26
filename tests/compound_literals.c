/* Checks compound literals. Returns the number of the failed check. */
#include <stdarg.h>
#include <string.h>

struct point { int x, y; };
struct shape { struct point at; const char *name; struct point *more; };
struct large { long n[5]; };
union number { int i; float f; };
typedef int row[];

/* These last for the whole of the program. */
int *numbers = (int[]){1, 2, 3};
struct point *point = &(struct point){.y = 5};
struct shape shape = {{1, 2}, (char[]){"abc"}, (struct point[]){{3, 4}, {5}}};
struct shape *nested = &(struct shape){.more = &(struct point){6, 7}};
int *second = (int[]){10, 20, 30} + 1, *member = &((struct point){8, 9}).y;
const char *const *names = (const char *const[]){"one", "two", 0};
char sized[sizeof((int[]){1 + 2, 3, 4})];
char *text = (char[8]){"hi"};
int (*matrix)[2] = (int[][2]){{1, 2}, {3, 4}};
double *real = &(double){2.5};

int sum(const int *n, int count) {
    int total = 0;
    while (count--) total += *n++;
    return total;
}

int area(struct point p) { return p.x * p.y; }
long last(struct large l) { return l.n[4]; }
struct point make(int n) { return (struct point){n, n + 1}; }

int variadic(int count, ...) {
    va_list args;
    va_start(args, count);
    struct point p = va_arg(args, struct point);
    int *n = va_arg(args, int *);
    va_end(args);
    return p.x + p.y + n[1];
}

int statics(void) {
    if (sum(numbers, 3) != 6 || point->x || point->y != 5) return 1;
    if (strcmp(shape.name, "abc") || shape.more[1].x != 5) return 2;
    if (shape.at.y != 2 || nested->more->y != 7 || nested->name) return 3;
    if (*second != 20 || second[1] != 30 || *member != 9) return 4;
    if (strcmp(names[1], "two") || names[2]) return 5;
    if (sizeof sized != 12 || strcmp(text, "hi") || text[7]) return 6;
    if (matrix[1][0] != 3 || *real != 2.5) return 7;
    numbers[0] = 5;
    shape.name = "changed";
    *real += 1;
    return sum(numbers, 3) != 10 || *real != 3.5 ? 8 : 0;
}

int main(void) {
    int n = 3, calls = 0;
    int failed = statics();
    if (failed) return failed;

    /* They can be used like any other object. */
    struct point p = (struct point){n, .y = n * 2};
    if (p.x != 3 || p.y != 6 || area((struct point){4, 5}) != 20) return 11;
    p = (struct point){p.y, p.x};
    if (p.x != 6 || p.y != 3) return 12;
    if (sum((int[]){n, n + 1, n + 2}, 3) != 12) return 13;
    if (sum((int[10]){[2] = 5, [9] = n}, 10) != 8) return 14;
    if (last((struct large){{1, 2, 3, 4, n}}) != 3 || make(4).y != 5) return 15;
    if (variadic(2, (struct point){1, 2}, (int[]){3, 4}) != 7) return 16;
    if ((struct point){1, 2}.y != 2 || (int[]){1, 2, 3}[n - 1] != 3) return 17;

    /* Each is a new object which can be changed. */
    struct point *q = &(struct point){1};
    q->y = q->x + n;
    if (q->x != 1 || q->y != 4 || q == point) return 18;
    int *i = &(int){n};
    if (++*i != 4 || n != 3) return 19;
    if (((int){n} += 2) != 5 || (int){n}++ != 3 || ++(int){n} != 4) return 20;
    if (((int[]){1, calls++, 5}[1] += 7) != 7 || calls != 1) return 21;
    char *s = (char[]){"abc"};
    s[0] = 'x';
    if (strcmp(s, "xbc") || strcmp((char[]){"abc"}, "abc")) return 22;

    /* The initialiser is used every time. */
    int total = 0;
    for (int k = 0; k < 3; k++) {
        int *each = (int[4]){k, k};
        total += sum(each, 4);
        each[3] = 100;
    }
    if (total != 6) return 23;

    if (sizeof(int[]){1, 2} != 8 || sizeof (row){1, 2, 3} != 12) return 24;
    if (sizeof((struct large){{0}}).n[0] != 8 || sizeof (int){1} != 4) return 25;
    if (sizeof (char[]){"abc"} != 4 || sizeof((int[]){[7] = calls++}) != 32
        || calls != 1) return 26;
    if ((union number){.f = 1}.i != 0x3f800000 || (float){n} != 3) return 27;
    if ((_Bool){0.5} != 1 || (char){300} != 44 || (int *){0}) return 28;
    if ((n ? (struct point){1, 2} : (struct point){3, 4}).x != 1) return 29;
    if (((void)0, (struct point){5, 6}).y != 6) return 30;

    struct shape inner = {(struct point){1, 2}, (char[]){"in"},
                          &(struct point){(int){n}, (struct point){7, 8}.y}};
    if (inner.at.y != 2 || inner.more->x != 3 || inner.more->y != 8) return 31;
    const struct point *fixed = &(const struct point){1, 2};
    volatile int *v = &(volatile int){n};
    if (fixed->y != 2 || *v != 3 || !&(int){0}) return 32;
    if (*&(int){n} != 3 || (*(struct point *)&(int[]){1, 2}).y != 2) return 33;
    return 0;
}
