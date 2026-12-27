/* Checks what the capabilities in a program allow. Returns the number of the
   failed check. */

#include <stdarg.h>
#include <stddef.h>
#include <stdlib.h>
#include <string.h>

size_t length_of(const volatile void *ptr);
size_t base_of(const volatile void *ptr);
int has_tag(const volatile void *ptr);

struct node {
    char tag;
    struct node *next;
};
struct pair { int *ptr; long n; };

struct __attribute__((packed)) unaligned {
    char name;
    long double value;
    struct { long double value; } inner;
};
union either { int *ptr; long words[2]; };

_Static_assert(sizeof(void *) == 16 && _Alignof(void *) == 16, "");
_Static_assert(sizeof(struct node) == 32, "");
_Static_assert(offsetof(struct node, next) == 16, "");
_Static_assert(sizeof(size_t) == 8 && sizeof(long) == 8, "");
_Static_assert(__CHERI_PURE_CAPABILITY__, "");

int numbers[10];
int *third = &numbers[3];
static int hidden[7];
int *const constant = hidden + 1;
char large[100001];
const char *text = "some text";
int (*function)(int);
_Thread_local int per_thread[5];
struct node nodes[2] = {{1, &nodes[1]}, {2, nodes}};

/* These are all the same size, but only some of them are capabilities. */
struct two_longs { long a, b; } pair = {1, 2};
long double quad = 1.5L, quad_copy = 2.5L;
struct { struct two_longs pair, *ptr; long double quad, *quad_ptr;
    unsigned long address; } mixed = {{3, 4}, &pair, 2.5L, &quad,
    (unsigned long)&pair};

static int twice(int n) { return n * 2; }
int (*const functions[])(int) = {twice, 0};

static int is(const volatile void *ptr, size_t length) {
    return has_tag(ptr) && base_of(ptr) == (size_t)ptr
        && length_of(ptr) == length;
}

static struct pair make_pair(int *ptr, long n) {
    struct pair made = {ptr, n};
    return made;
}

static union either make_either(int *ptr) {
    union either made = {ptr};
    return made;
}

static int sum(int count, ...) {
    va_list args, again;
    int total = 0;
    va_start(args, count);
    va_copy(again, args);
    for (int i = 0; i < count; i++) {
        total += va_arg(args, int);
        total += *va_arg(args, int *);
        total += va_arg(args, double);
        struct pair pair = va_arg(args, struct pair);
        total += *pair.ptr + pair.n;
        total += *va_arg(args, union either).ptr;
        long double number = va_arg(args, long double);
        total += !memcmp(&number, &(long double){1.5L}, sizeof number);
    }
    total += va_arg(again, int) * 1000;
    va_end(args);
    va_end(again);
    return total;
}

static int many(int a, int b, int c, int d, int e, int f, int g, int *h, int i,
                int *j, struct pair k) {
    return a + b + c + d + e + f + g + *h + i + *j + *k.ptr + k.n;
}

/* Enough variables that some have to be on the stack. */
static int spill(int *p, int n) {
    int *a = p + n, *b = p + n * 2, *c = p + n * 3, *d = p + n * 4;
    int *e = p + n * 5, *f = p + n * 6, *g = p + n * 7, *h = p + n * 8;
    int *i = p + n * 9, *j = p + n - 1, *k = p + n + 1, *l = p + n + 2;
    int *m = p + n + 3, *o = p + n + 4, *q = p + n + 5, *r = p + n + 6;
    twice(n);
    return *a + *b + *c + *d + *e + *f + *g + *h + *i + *j + *k + *l + *m + *o
        + *q + *r;
}

/* The bounds of something large are only exact if it's aligned, whatever the
   stack is like when a function is called. */
static int is_exact(int depth) {
    char large[70001];
    volatile char small[16] = {0};
    if (base_of(large) != (unsigned long)large) return 0;
    return depth == small[0] || is_exact(depth - 1);
}

int main(void) {
    int one = 1, array[3] = {1, 2, 3};
    char bytes[300], many_bytes[70001];

    if (!is(&one, 4) || !is(array, 12) || !is(bytes, 300)) return 1;
    if (length_of(many_bytes) < sizeof many_bytes || !has_tag(many_bytes)
        || length_of(many_bytes) > sizeof many_bytes + 128)
        return 2;
    if (!is_exact(5)) return 2;
    if (mixed.pair.a != 3 || mixed.pair.b != 4
        || memcmp(&mixed.quad, &quad_copy, sizeof quad)
        || !is(mixed.ptr, 16) || mixed.ptr->b != 2
        || !is(mixed.quad_ptr, 16) || mixed.quad_ptr != &quad
        || mixed.address != (unsigned long)&pair)
        return 2;
    many_bytes[70000] = 5;
    if (many_bytes[70000] != 5) return 2;

    if (!is(numbers, 40) || !is(hidden, 28) || !is(per_thread, 20)) return 3;
    if (third != numbers + 3 || length_of(third) != 40) return 4;
    if (constant != hidden + 1 || base_of(constant) != (size_t)hidden) return 5;
    if (!is(text, 10) || strcmp(text, "some text")) return 6;
    if (length_of(large) < sizeof large || length_of(large) > 100001 + 256)
        return 7;
    if (nodes[0].next->next != nodes || nodes[1].next->tag != 1) return 8;

    /* Only a pointer can be made into one that works. */
    long address = (long)&one;
    if (has_tag((void *)address) || (long)(void *)address != address) return 9;
    if (has_tag((void *)0) || (void *)0 != 0) return 10;
    if (has_tag((int *)0 + 1) || (long)((int *)0 + 1) != 4) return 11;

    function = twice;
    if (function(4) != 8 || functions[0](5) != 10 || functions[1]) return 12;
    if (function != twice || !has_tag(function)) return 13;

    /* Copying keeps them. */
    struct pair pair = make_pair(&one, 5), copy = pair, *heap;
    if (*copy.ptr != 1 || copy.n != 5 || !is(copy.ptr, 4)) return 14;
    heap = malloc(sizeof *heap);
    *heap = copy;
    if (*heap->ptr != 1 || !is(heap, 32)) return 15;
    memcpy(nodes, (struct node[2]){{7, nodes}}, sizeof nodes);
    if (nodes[0].next->tag != 7 || nodes[1].next) return 16;
    if (*make_either(array + 2).ptr != 3) return 17;

    if (sum(2, 1, &one, 2.0, pair, make_either(array + 1), 1.5L, 3, array, 4.0,
            pair, make_either(array), 2.5L) != 1000 + 13 + 15)
        return 18;
    if (many(1, 2, 3, 4, 5, 6, 7, &one, 8, array + 1, pair) != 45) return 19;

    for (int i = 0; i < 10; i++) numbers[i] = i;
    if (spill(numbers, 1) != 45 + 0 + 2 + 3 + 4 + 5 + 6 + 7) return 20;

    /* Pointers are compared by where they point. */
    int *last = array + 2, *past = &array[3];
    if (!(array < last) || past <= last || past - array != 3) return 21;
    if (past - 1 != last || (last > array) + (last == array) != 1) return 22;
    if (!last || (_Bool)last != 1 || (last ? 0 : 1)) return 23;
    last -= 2;
    if (last++ != array || *last != 2 || *--last != 1) return 24;

    /* These are as big as a pointer, but they aren't aligned like one. */
    static struct unaligned large = {'a', 1.5L, {2.5L}}, small[2];
    volatile int one_more = 1;
    small[one_more] = large;
    small[0].value = small[one_more].value;
    small[0].inner = small[one_more].inner;
    if (memcmp(&small[0].value, &large.value, 32) || small[1].name != 'a')
        return 25;
    return 0;
}
