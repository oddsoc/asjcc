/* Checks that something is only read once from memory if it can't have changed.
 * Returns the number of the failed check. */

struct item { int weight, count; struct item *next; signed char small; unsigned char byte; };
union number { float f; unsigned bits; unsigned char bytes[4]; };

static int same(struct item *i) { return i->weight * i->weight + i->next->weight - i->next->weight; }

static int stored(struct item *i, int n) {
    i->count = n * 2;
    i->count += i->weight;
    if (i->count > 10) i->count -= 10;
    return i->count;
}

static int overlapping(int *a, int *b) {
    int first = *a;
    *b = first + 1;
    return first * 10 + *a;
}

static void change(struct item *i) { i->weight++; }
static void (*volatile change_later)(struct item *) = change;
static int across_call(struct item *i) {
    int first = i->weight;
    change_later(i);
    return first * 10 + i->weight;
}

/* What's stored is made to fit, and so must be what's read back. */
static int narrowed(struct item *i, int n) {
    i->small = n;
    i->byte = n;
    return i->small * 1000 + i->byte;
}

static unsigned as_bits(union number *n) {
    n->f = 1.0f;
    unsigned first = n->bits;
    n->bytes[3] = 0;
    return first - n->bits;
}

static int whole_struct(struct item *i, struct item *j) {
    int first = i->weight;
    *i = *j;
    return first * 10 + i->weight;
}

static int members(int n) {
    struct item local = {n, n + 1, &local, 0, 0}, other = {7, 8, 0, 0, 0};
    int first = local.weight + local.count;
    local.next->weight = 50;
    first += local.weight;
    local = other;
    return first + local.weight + local.count + local.weight;
}

static int changing_twice(volatile int *n) {
    *n = 1;
    int first = *n;
    *n += 1;
    return first * 10 + *n;
}

static int in_loop(int *n, int times) {
    int total = 0;
    for (int i = 0; i < times; i++) {
        total += *n;
        *n += i;
        total += *n;
    }
    return total + *n;
}

static int variable_length(int n) {
    int total = 0;
    for (int i = 1; i <= n; i++) {
        int array[i];
        array[i - 1] = i;
        total += array[i - 1] + array[i - 1];
    }
    return total;
}

int main(void) {
    struct item b = {5, 0, 0, 0, 0}, a = {3, 0, &b, 0, 0};
    union number number;
    int x = 4, y = 6;

    if (same(&a) != 9) return 1;
    if (stored(&a, 2) != 7 || stored(&a, 6) != 5 || a.count != 5) return 2;
    if (overlapping(&x, &x) != 45 || overlapping(&x, &y) != 55) return 3;
    if (across_call(&a) != 34) return 4;
    if (narrowed(&a, 511) != -745 || narrowed(&a, 128) != -127872) return 5;
    if (as_bits(&number) != 0x3f000000) return 6;
    if (whole_struct(&a, &b) != 45) return 7;
    if (members(1) != 75) return 8;
    if (changing_twice(&x) != 12) return 9;
    if (in_loop(&y, 3) != 50) return 10;
    if (variable_length(4) != 20) return 11;
    return 0;
}
