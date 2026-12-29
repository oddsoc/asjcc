// Structs, complex numbers and short arrays which can be split into their parts,
// and some which can't be.

struct vec { double x, y, z; };
struct mixed { char c; short s; int i; float f; long l; };
struct pair { int a, b; };
struct nested { struct pair first, second; char tag; };
struct with_array { int n; int items[4]; };
struct node { struct node *next; long value; };
union either { int i; float f; };
struct with_union { int kind; union either u; };
struct bits { unsigned a : 3, b : 7; int c; };
struct with_volatile { int a; volatile int b; };
struct large { long a[12]; };
#pragma pack(push, 1)
struct packed { char c; int i; };
#pragma pack(pop)

static struct vec add(struct vec a, struct vec b) {
    struct vec r = { a.x + b.x, a.y + b.y, a.z + b.z };
    return r;
}
static struct vec scale(struct vec a, double k) {
    struct vec r = { a.x * k, a.y * k, a.z * k };
    return r;
}

struct vec far_add(struct vec a, const struct vec *b);
struct pair swapped(struct pair p);
void change(struct pair *p);

static double vectors(int n) {
    struct vec p = { 0, 0, 0 }, d = { 1, 2, 3 };
    for (int i = 0; i < n; i++) {
        p = add(p, scale(d, 0.5));
        if (i % 3 == 0) p = far_add(p, &d);
    }
    return p.x + 10 * p.y + 100 * p.z;
}

static long mix(struct mixed *p, struct mixed *q) {
    struct mixed a = *p, b = *q, t;
    a.c++;
    b.s--;
    a.i += b.i;
    a.f *= 2;
    b.l -= a.l;
    t = a;
    a = b;
    b = t;
    *p = a;
    *q = b;
    return a.c + b.c + a.s + b.s;
}

// The members change places each time round.
static int swaps(int n) {
    struct pair p = { 1, 2 };
    for (int i = 0; i < n; i++) {
        struct pair t = { p.b, p.a + i };
        p = t;
    }
    return p.a * 1000 + p.b;
}

static int nests(struct pair p, int n) {
    struct nested x = { p, { 7, 8 }, 'x' };
    for (int i = 0; i < n; i++) {
        struct pair old = x.first;
        x.first = x.second;
        x.second = old;
        x.first.a++;
    }
    return x.first.a + 10 * x.first.b + 100 * x.second.a + 1000 * x.second.b
        + (x.tag == 'x');
}

static int arrays(int k) {
    struct with_array x = { 4, { k, 2, 3 } };
    int t[3] = { 5, 6, 7 };
    x.items[3] = x.items[0] + t[2];
    x.items[1] += t[1];
    struct with_array y = x;
    y.items[0] = 0;
    return x.items[0] + x.items[1] + x.items[3] + y.items[0] + y.items[3] + y.n;
}

static int indexed(int k) {
    struct with_array x = { 4, { 1, 2, 3, 4 } };
    x.items[k] = 9;
    return x.items[0] + 10 * x.items[1] + 100 * x.items[2] + 1000 * x.items[3];
}

static double complexes(int n) {
    double _Complex z = 0, c;
    ((double *)&c)[0] = -0.5;
    ((double *)&c)[1] = 0.25;
    for (int i = 0; i < n; i++) z = z * z + c;
    double *parts = (double *)&z;
    return parts[0] * 1024 + parts[1];
}

static long lists(struct node *list) {
    struct node here = *list;
    long total = here.value;
    while (here.next) {
        here = *here.next;
        total = total * 10 + here.value;
    }
    return total;
}

static float unions(int i) {
    struct with_union x = { 1, { i } }, y = x;
    y.u.f = 1.5f;
    x.kind += y.kind;
    return x.u.i + x.kind + y.u.f;
}

static int bit_fields(int i) {
    struct bits x = { 5, 100, i }, y = x;
    y.a++;
    y.b += x.b;
    return y.a + 10 * y.b + 10000 * y.c;
}

static int volatiles(int i) {
    struct with_volatile x = { i, 2 }, y = x;
    y.b++;
    return x.a + x.b + y.a * y.b;
}

static int packs(struct packed *p) {
    struct packed x = *p, y = { 'b', x.i + 1 };
    *p = y;
    return x.c + y.c + y.i;
}

static long larges(long k) {
    struct large x = { { k, 1, 2 } }, y = x;
    y.a[11] = 5;
    return x.a[0] + x.a[11] + y.a[2] + y.a[11];
}

// Not every member is set on every path.
static int partly_set(int k) {
    struct pair p;
    p.a = k;
    if (k > 3) p.b = k * 2;
    struct pair q = p;
    return k > 3 ? q.a + q.b : q.a;
}

static void set(struct pair *p, int a) { p->a = a; }
static void set_second(int *p, int b) { p[1] = b; }

// Nothing needs the address once these are inlined.
static int through_pointers(int k) {
    struct pair p;
    set(&p, k);
    set_second(&p.a, k + 1);
    return p.a * 100 + p.b;
}

static int escapes(int k) {
    struct pair p = { k, k + 1 }, q = p;
    change(&p);
    return p.a * 100 + p.b + q.a + q.b;
}

static int calls(int k) {
    struct pair p = { k, k + 1 };
    p = swapped(p);
    p.a += 5;
    p = swapped(swapped(p));
    return p.a * 100 + p.b;
}

// One element is copied over another of the same array.
static int elements(int k) {
    struct pair a[3] = { { k, 1 }, { k + 1, 2 }, { k + 2, 3 } };
    struct pair t = a[0];
    a[0] = a[2];
    a[2] = a[1];
    a[1] = t;
    return a[0].a + 10 * a[1].a + 100 * a[2].a + a[0].b + a[2].b;
}

// Each byte is the same, so the order of them doesn't matter.
static int as_bytes(int a) {
    struct pair p = { a, 0x02020202 };
    unsigned char *bytes = (unsigned char *)&p;
    bytes[4] = bytes[5] = bytes[6] = bytes[7] = bytes[1] + 2;
    struct pair q = p;
    return q.b + bytes[2];
}

static struct pair shared = { 3, 4 };
static int statics(int k) {
    struct pair p = shared;
    p.a += k;
    shared = p;
    p.b = 100;
    return shared.a * 10 + shared.b + p.b;
}

int main(void) {
    if (vectors(10) != 2729) return 1;

    struct mixed a = { 1, 2, 3, 4.5f, 5 }, b = { 6, 7, 8, 9.5f, 10 };
    if (mix(&a, &b) != 16) return 2;
    if (a.c != 6 || a.s != 6 || a.i != 8 || a.f != 9.5f || a.l != 5) return 3;
    if (b.c != 2 || b.s != 2 || b.i != 11 || b.f != 9 || b.l != 5) return 4;
    if (swaps(7) != 11013 || swaps(0) != 1002) return 5;

    struct pair p = { 1, 2 };
    if (nests(p, 3) != 2290 || nests(p, 4) != 8924) return 6;
    if (arrays(1) != 29) return 7;
    if (indexed(0) != 4329 || indexed(2) != 4921) return 8;
    /* z is -0.5 + 0.25i, and then -0.3125 + 0i. */
    if (complexes(1) != -511.75 || complexes(2) != -320) return 9;

    struct node last = { 0, 3 }, middle = { &last, 2 }, first = { &middle, 1 };
    if (lists(&first) != 123) return 10;
    if (unions(4) != 7.5f || bit_fields(2) != 20726) return 11;
    if (volatiles(3) != 14) return 12;

    struct packed packed = { 'a', 41 };
    if (packs(&packed) != 237 || packs(&packed) != 239) return 13;
    if (larges(4) != 11) return 14;
    if (partly_set(2) != 2 || partly_set(5) != 15) return 15;
    if (through_pointers(6) != 607) return 16;
    if (escapes(2) != 308 || calls(1) != 701) return 17;
    if (elements(4) != 551) return 18;
    if (statics(1) != 144 || statics(2) != 164) return 19;
    if (as_bytes(0x01010101) != 0x03030304) return 20;
    return 0;
}

struct vec far_add(struct vec a, const struct vec *b) {
    a.x += b->x;
    a.y -= b->y;
    a.z += b->z;
    return a;
}

struct pair swapped(struct pair p) {
    struct pair r = { p.b, p.a };
    return r;
}

void change(struct pair *p) {
    int t = p->a;
    p->a = p->b;
    p->b = t + 1;
}
