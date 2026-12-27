/* Checks type qualifiers. Returns the number of the failed check. */
typedef const int fixed;
typedef int triple[3];
typedef struct { int x; const int y; int z[2]; } mixed;
typedef struct node node;
struct node {
    const node *next;
    const char *const name;
    volatile int count;
};

const int one = 1;
int const two = 2;
static const char *const names[] = {"zero", "one", "two"};
const char text[] = "text";
const struct { int x, y; } origin = {3, 4};
extern const volatile unsigned long int ticks;
const volatile unsigned long int ticks = 9;
const triple primes = {2, 3, 5};
fixed long_way_round = 7;
volatile int counter;

int length(const char *s);
int length(const char *const s) {
    const char *p = s;
    while (*p)
        p++;
    return p - s;
}

int same(int a);
int same(const int a) {
    return a;
}

void copy(char *restrict to, const char *restrict from) {
    while ((*to++ = *from++))
        ;
}

const int *find(const int *list, int n, int value) {
    for (const int *p = list; p < list + n; p++)
        if (*p == value) return p;
    return 0;
}

int total(const node *n) {
    int result = 0;
    for (; n; n = n->next)
        result += n->count;
    return result;
}

int read(int *__restrict a, const int *__restrict__ b) {
    return *a + *b;
}

int main(void) {
    if (one + two != 3) return 1;
    if (length(names[0]) != 4 || names[2][1] != 'w') return 2;
    if (sizeof(text) != 5 || text[3] != 't') return 3;
    if (origin.x != 3 || origin.y != 4) return 4;
    if (ticks != 9 || long_way_round != 7) return 5;
    if (find(primes, 3, 5) != primes + 2 || find(primes, 3, 4)) return 6;
    if (same(5) != 5) return 7;

    char buffer[8];
    copy(buffer, "copied");
    if (length(buffer) != 6 || buffer[5] != 'd') return 8;

    const node last = {0, "last", 4};
    node start = {&last, "start", 5};
    if (total(&start) != 9 || start.next->name[0] != 'l') return 9;
    if (start.count++ != 5 || start.count != 6) return 10;

    volatile int v = 1;
    volatile int *const p = &v;
    *p = 5;
    if (v != 5) return 11;
    v += 2;
    if (v++ != 7 || --v != 7) return 12;
    int w = v = 3;
    if (w != 3 || v != 3) return 13;
    volatile char c = 'a';
    c += 1;
    if (c != 'b') return 14;
    volatile double d = 1.5;
    d *= 2;
    if (d != 3.0) return 15;
    counter = 2;
    counter++;
    if (counter != 3) return 16;

    const mixed m = {1, 2, {3, 4}};
    const int *z = m.z;
    if (m.y != 2 || z[1] != 4) return 17;
    volatile mixed n = {5, 6, {7, 8}};
    n.x = 9;
    if (n.x + n.y + n.z[1] != 23) return 18;

    char *plain = buffer;
    const char *view = w ? plain : "other";
    if (view != plain || view - plain != 0 || view < plain) return 19;
    const void *any = view;
    if (any != plain) return 20;
    *(char *)view = 'C';
    if (buffer[0] != 'C') return 21;
    if (sizeof(const int) != 4) return 22;
    if (sizeof(volatile char *const) != sizeof(void *)) return 22;
    if ((const int)2.5 != 2) return 23;

    const char *const *list = names;
    list++;
    if (list[0][0] != 'o') return 24;
    triple const grid[2] = {{1, 2, 3}, {4, 5, 6}};
    if (grid[1][2] != 6) return 25;
    if (read(&w, &one) != 4) return 26;
    v;
    (void)v;
    return 0;
}
