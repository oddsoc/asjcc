/* What's on the stack is found from rsp, which moves as arguments are pushed for a
 * call, and rbp holds a value like any other register. Returns the number of the
 * failed check. */

typedef unsigned long ulong;

__attribute__((noinline)) long sum9(long a, long b, long c, long d, long e,
                                    long f, long g, long h, long i) {
    return a + 2 * b + 3 * c + 4 * d + 5 * e + 6 * f + 7 * g + 8 * h + 9 * i;
}

__attribute__((noinline)) long through(long *p) {
    return *p;
}

__attribute__((noinline)) int is_aligned(void *p) {
    return (ulong)p % 16 == 0;
}

/* The last three arguments are found above the return address. */
long incoming(long a, long b, long c, long d, long e, long f, long g, long h,
              long i) {
    long local = g + h;
    return through(&local) + sum9(i, h, g, f, e, d, c, b, a) + i;
}

/* So much is needed across the calls that some goes on the stack, and that's pushed
 * as arguments for the next call while rsp is moving. */
long pushed(long a, long b, long c, long d, long e, long f) {
    long u = through(&a) * 3, v = through(&b) * 5, w = through(&c) * 7;
    long x = through(&d) * 11, y = through(&e) * 13, z = through(&f) * 17;
    long total = sum9(u, v, w, x, y, z, a, b, c);
    total += sum9(z, y, x, w, v, u, f, e, d);
    total += sum9(a + u, b + v, c + w, d + x, e + y, f + z, u, v, w);
    return total + u + v + w + x + y + z;
}

/* Variables which have to be 16 byte aligned, with an even and an odd number of
 * registers saved. */
int aligned_leaf(void) {
    _Alignas(16) char buf[16];
    return (ulong)buf % 16 == 0;
}

int aligned_few(long a) {
    _Alignas(16) char buf[16];
    buf[0] = (char)a;
    return is_aligned(buf) && buf[0] == (char)a;
}

int aligned_many(long a, long b, long c, long d, long e) {
    _Alignas(16) char buf[16];
    long t = through(&a) + through(&b) + through(&c);
    long s = through(&d) * through(&e);
    buf[0] = (char)(t + s);
    return is_aligned(buf) && buf[0] == (char)(t + s) && t + s == a + b + c + d * e;
}

/* More pointers are needed across calls than there are other registers, so one of
 * them is kept in rbp. */
struct node {
    long value;
    struct node *next;
};

long walk(struct node *a, struct node *b, struct node *c, struct node *d,
          struct node *e, struct node *f) {
    long total = 0;
    for (int i = 0; i < 3; i++) {
        total += through(&a->value) + through(&b->value) + through(&c->value);
        total += through(&d->value) + through(&e->value) + through(&f->value);
        a = a->next;
        b = b->next;
        c = c->next;
        d = d->next;
        e = e->next;
        f = f->next;
    }
    return total;
}

/* The end of the only array in the frame is where rbp would have pointed. */
struct triple {
    int x, y, z;
};

__attribute__((noinline)) long length(struct triple *first,
                                      struct triple *last) {
    return last - first;
}

__attribute__((noinline)) int frame_end(void) {
    struct triple list[4];
    return length(list + 0, list + 4) == 4;
}

int main(void) {
    if (incoming(1, 2, 3, 4, 5, 6, 7, 8, 9) != 15 + 165 + 9)
        return 1;
    if (pushed(1, 2, 3, 4, 5, 6) != 3708)
        return 2;
    if (!aligned_leaf())
        return 3;
    if (!aligned_few(7))
        return 4;
    if (!aligned_many(1, 2, 3, 4, 5))
        return 5;

    struct node nodes[6];
    for (int i = 0; i < 6; i++) {
        nodes[i].value = i + 1;
        nodes[i].next = &nodes[(i + 1) % 6];
    }
    if (walk(&nodes[0], &nodes[1], &nodes[2], &nodes[3], &nodes[4],
             &nodes[5]) != 63)
        return 6;
    if (!frame_end())
        return 7;
    return 0;
}
