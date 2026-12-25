/* Checks addresses which are part of the instructions using them. Returns the
   number of the failed check. */
struct inner { char tag; short pair[3]; long wide; };
struct node {
    int value;
    struct node *next;
    struct inner in, many[4];
    double real;
    long double precise;
    unsigned low : 5, high : 11;
};
struct node nodes[3];
int table[5][7];
long filler[8];

int set(int *p, int value) { *p = value; return value; }

/* the pointer is changed after the address has been worked out */
int moved(struct node *p) {
    int *value = &p->value;
    struct node **next = &p->next;
    p = p->next;
    *value = 5;
    value = &p->value;
    p = p->next;
    p->value += *value;
    return (*next)->value * 100 + p->value;
}

int walk(struct node *p) {
    int sum = 0;
    while (p) {
        int *value = &p->value;
        p = p->next;
        sum = sum * 10 + *value;
    }
    return sum;
}

long chained(struct node *p, long i, int j) {
    p->many[i].pair[j] = 7;
    p[1].many[i - 1].pair[j + 1] = 8;
    (&p->many[i])[-1].wide = 9;
    return p->many[i].pair[j] + 10 * p[1].many[i - 1].pair[j + 1]
         + 100 * p->many[i - 1].wide;
}

/* more is needed at once than there are registers for */
long crowded(long *a, long *b, long *c, long *d, long i, long j, long k, long l) {
    long s = i + j, t = j + k, u = k + l, v = l + i, w = i * j, x = k * l;
    for (long n = 0; n < 3; n++) {
        a[i] += b[j] + s; b[j] += c[k] + t; c[k] += d[l] + u; d[l] += a[i] + v;
        a[j] ^= b[k] * w; b[k] ^= c[l] * x; c[l] ^= d[i] * n; d[i] ^= a[j] + s;
        s += a[k]; t += b[l]; u += c[i]; v += d[j]; w++; x--;
        i ^= 1; j ^= 1; k ^= 1; l ^= 1;
    }
    return a[0] + b[1] * 3 + c[2] * 5 + d[3] * 7 + s + t + u + v + w + x
         + i + j + k + l;
}

struct inner whole(struct node *p, int i) {
    struct inner copy = p->many[i];
    p->many[i - 1] = p->many[i];
    p[1].in = copy;
    return p[1].in;
}

int main(void) {
    struct node *n = nodes;
    n[0].next = &n[1];
    n[1].next = &n[2];
    n[0].value = 1; n[1].value = 2; n[2].value = 3;

    if (walk(n) != 123) return 1;
    if (moved(n) != 205 || n[0].value != 5) return 2;
    if (n[2].value != 5) return 3;
    if (chained(n, 2, 1) != 7 + 80 + 900) return 4;
    if (n[0].many[2].pair[1] != 7 || n[1].many[1].pair[2] != 8) return 5;
    if (n[0].many[1].wide != 9) return 6;

    n->many[3].tag = 'x';
    n->many[3].pair[2] = -2;
    n->many[3].wide = 1L << 40;
    struct inner in = whole(n, 3);
    if (in.tag != 'x' || in.pair[2] != -2 || in.wide != 1L << 40) return 7;
    if (n->many[2].tag != 'x' || n[1].in.pair[2] != -2) return 8;

    int i = 4, *cell = &table[i][6];
    table[i][6] = 11;
    i = 1;
    table[i][i + 1] = *cell + 1;
    if (table[4][6] != 11 || table[1][2] != 12) return 9;
    cell = &table[i][i];
    i = 3;
    *cell = set(&table[i][i], 4) + 1;
    if (table[1][1] != 5 || table[3][3] != 4 || *cell != 5) return 10;

    n[2].real = 1.5;
    n[2].precise = n[i - 1].real * 2;
    n[i - 1].real += n[i - 1].precise;
    if (n[2].real != 4.5 || n[2].precise != 3) return 11;
    n[i - 2].low = 21; n[i - 2].high = 1000; n[i - 2].low++;
    if (n[1].low != 22 || n[1].high != 1000) return 12;

    char text[] = "abcdef", *c = text;
    char *second = c + 1;
    c += 2;
    *second = c[-2];
    *c++ = second[3];
    char *end = c + 2;
    c = text;
    while (c < end) *c++ ^= 1;
    if (text[0] != ('a' ^ 1) || text[1] != text[0] || *end != 'f') return 13;

    long a[4] = {1, 2, 3, 4}, b[4] = {5, 6, 7, 8}, d[4] = {9, 8, 7, 6};
    long e[4] = {5, 4, 3, 2};
    if (crowded(a, b, d, e, 0, 1, 2, 3) != 1006) return 14;

    int first = 3;
    int *far = &first;
    far[0] += far[first - 3];
    return first == 6 ? 0 : 15;
}
