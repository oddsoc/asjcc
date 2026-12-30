/* So many values are needed across calls that some have to go on the stack. They're
 * loaded back each time they're used, and changed in between. Returns the number of
 * the failed check. */

struct pair {
    long first;
    long second;
};

__attribute__((noinline)) long touch(long x) {
    return x;
}

__attribute__((noinline)) double touch_fp(double x) {
    return x;
}

/* The pointers are read through, so they're loaded as addresses. */
long pointers(struct pair *a, struct pair *b, struct pair *c, struct pair *d,
              struct pair *e, struct pair *f, struct pair *g) {
    long total = touch(0);
    total += a->first + b->first + c->first + d->first;
    total += touch(e->first + f->first + g->first);
    a->second = total;
    total += a->second + a->first;
    b->second = a->second + 1;
    total += touch(b->second) + c->second + d->second + e->second;
    f->second = g->second + total;
    return total + f->second + a->first + g->first;
}

/* More pointers are needed across the calls than there are registers to keep them
 * in, and each is read through several times in a row. */
long many(struct pair *a, struct pair *b, struct pair *c, struct pair *d,
          struct pair *e, struct pair *f, struct pair *g, struct pair *h) {
    long total = touch(a->first + b->first + c->first + d->first);
    total += touch(e->first + f->first + g->first + h->first);
    total += a->first + a->second + b->first + b->second + c->first + c->second;
    total += d->first + d->second + e->first + e->second + f->first;
    total += f->second + g->first + g->second + h->first + h->second;
    a->first = total;
    total += a->first + a->second;
    total += touch(total);
    return total + a->first + b->first + c->first + d->first + e->first +
           f->first + g->first + h->first;
}

/* The pointer which is moved on is on the stack, and is changed there between
 * two loads through it. */
long moved(struct pair *q, long a, long b, long c, long d, long e, long f,
           long g) {
    long total = touch(a + b + c + d + e + f + g);
    for (int i = 0; i < 2; i++) {
        total += touch(a * b + c * d + e * f + g);
        total += q->first;
        q++;
        total += q->first + q->second;
        total += touch(total + a * b + c * d + e * f + g);
        total += touch(a - b + c - d + e - f + g);
        total += touch(a * c + b * d + e * g + f);
        total += touch(a * d + b * e + c * f + g);
        total += touch(a + b * c + d * e + f * g);
    }
    return total + a + b + c + d + e + f + g + q->first;
}

/* A value is changed between two uses of it in the same block. */
long changed(long a, long b, long c, long d, long e, long f, long g, long h) {
    long x = touch(a);
    long y = touch(b);
    x += c + d + e + f + g + h + y;
    x = touch(x);
    y = x + a;
    y += b;
    x = y * 2 + x;
    return touch(x) + y + a + b + c + d + e + f + g + h;
}

long small(char a, short b, char c, short d, char e, short f, char g) {
    long total = touch(a);
    total += touch(b + c);
    a = (char)(a + 1);
    b = (short)(b * 3);
    total += touch(d + e + f + g);
    return total + a + b + c + d + e + f + g;
}

double floating(double a, double b, double c, double d, double e) {
    double x = touch_fp(a);
    x += touch_fp(b + c);
    a = a * 2;
    x += touch_fp(d + e);
    return x + a + b + c + d + e;
}

int main(void) {
    struct pair p[7];
    for (int i = 0; i < 7; i++) {
        p[i].first = i + 1;
        p[i].second = 10 * (i + 1);
    }

    if (pointers(&p[0], &p[1], &p[2], &p[3], &p[4], &p[5], &p[6]) != 490)
        return 1;
    if (p[0].second != 28 || p[1].second != 29 || p[5].second != 276)
        return 2;
    if (many(&p[0], &p[1], &p[2], &p[3], &p[4], &p[5], &p[6], &p[0]) != 3737)
        return 6;
    if (moved(&p[0], 1, 2, 3, 4, 5, 6, 7) != 3724)
        return 7;
    if (changed(1, 2, 3, 4, 5, 6, 7, 8) != 189)
        return 3;
    if (small(1, 2, 3, 4, 5, 6, 7) != 61)
        return 4;
    if (floating(1, 2, 3, 4, 5) != 31)
        return 5;
    return 0;
}
