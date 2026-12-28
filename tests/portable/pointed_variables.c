/* Checks variables which are used both by name and through pointers to them. Returns
 * the number of the failed check. */
struct pair { int a, b; };

static int shared = 1;

static void set(int *ptr, int value) { *ptr = value; }
static void set_pair(struct pair *ptr, struct pair value) { *ptr = value; }

static void divide(int a, int b, int *result, int *remainder) {
    *result = a / b;
    *remainder = a % b;
}

/* The pointer can be to either of them. */
static int either(int which) {
    int a = 1, b = 2;
    int *ptr = which ? &a : &b;
    *ptr = 5;
    return a * 10 + b;
}

static int moves(int n) {
    int a = 0, b = 0, *ptr = &a;
    for (int i = 0; i < n; i++) {
        *ptr += i;
        ptr = &b;
    }
    return a * 100 + b;
}

static int *kept;
static void keep(int *ptr) { kept = ptr; }
static void change_kept(void) { ++*kept; }

/* Only part of each is used, or it's used as another type. */
static int views(void) {
    int x = 0x01020304, one[1] = {7}, *first = one;
    unsigned char *byte = (unsigned char *)&x;
    if (*byte != 4 && *byte != 1) return 1;
    *byte = 0;
    if (x != 0x01020300 && x != 0x00020304) return 2;

    unsigned bits = 0x3fc00000;
    union { unsigned bits; float value; } both = {bits};
    unsigned *ptr = &both.bits;
    *ptr += 1 << 22;
    if (both.value != 2) return 3;

    *first = -1;
    if (one[0] != -1) return 4;
    int negative = -1;
    return *(unsigned *)&negative / 2 == 0x7fffffff ? 0 : 5;
}

static int counts(void) {
    volatile int x = 1;
    int y = 2;
    volatile int *ptr = &y;
    *ptr = *ptr + x;
    return *ptr + y;
}

int main(void) {
    int a, b;
    divide(17, 5, &a, &b);
    if (a != 3 || b != 2) return 1;

    int old = a;
    set(&a, 9);
    if (old != 3 || a != 9) return 2;

    if (either(1) != 52 || either(0) != 15) return 3;
    if (moves(1) != 0 || moves(4) != 6) return 4;

    struct pair pair = {1, 2}, copy = pair;
    set_pair(&pair, (struct pair){3, 4});
    if (pair.a + pair.b != 7 || copy.a + copy.b != 3) return 5;

    /* Calls can change it too, once there's a pointer to it elsewhere. */
    int seen = 1;
    keep(&seen);
    int before = seen;
    change_kept();
    if (before != 1 || seen != 2) return 6;

    set(&shared, 4);
    if (shared != 4 || *&shared != 4) return 7;
    if (views()) return 10 + views();
    if (counts() != 6) return 8;

    int total = 0;
    for (int i = 0; i < 5; i++) {
        int square;
        set(&square, i * i);
        total += square;
    }
    return total == 30 ? 0 : 9;
}
