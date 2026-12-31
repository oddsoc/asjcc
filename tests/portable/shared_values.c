/* Checks addresses, constants and values from memory which can be used more than once,
 * and that they aren't when they could be different. Returns the number of the failed
 * check. */

struct far { char before[5000]; int a, b; double d; char between[3000]; int c; };
static struct far far;
static int table[8] = {1, 2, 3, 4, 5, 6, 7, 8};
static int total;

static int far_members(struct far *p, int n) {
    for (int i = 0; i < n; i++) {
        p->a += i;
        p->b += p->a;
        far.c += p->b;
    }
    return p->a + p->b + far.c;
}

/* The pointer has no value the first time round, and is used before it's set. */
static int set_late(int n) {
    int *p, sum = 0;
    for (int i = 0; i < n; i++) {
        if (i > 0) sum += *p;
        p = &table[3];
        sum += table[3];
        table[3]++;
    }
    return sum;
}

/* The last index is still needed after the next one has been worked out. */
static long last_index(int n, const long *a) {
    long last, sum = 0;
    for (long i = 0; i < n; i++) {
        sum += *(const long *)((const char *)a + i * 8);
        if (i) sum += last * 3;
        last = i * 8;
    }
    return sum;
}

static int changing_index(int i) {
    int first = table[i];
    i++;
    int second = table[i];
    i += 2;
    return first * 100 + second * 10 + table[i];
}

static void add(int n) { total += n; }
static void (*volatile add_later)(int) = add;

static int across_calls(int n) {
    int first = total;
    add_later(n);
    int second = total;
    if (n > 2) add_later(1);
    return first * 100 + second * 10 + total;
}

static int through_pointer(int *p) {
    total = 5;
    int first = total;
    *p = 6;
    return first * 10 + total;
}

static int after_branches(int *p, int n) {
    int first = *p;
    if (n > 3) {
        if (n > 5) return first * 10 + *p;
        *p = n;
        if (n > 4) return first * 10 + *p;
    } else {
        first += *p;
    }
    return first * 10 + *p;
}

static double constants(double x, int n) {
    float f = 0.5f;
    for (int i = 0; i < n; i++) {
        x = x * 2.0 + 0.1;
        add_later(1);
        f = f * 1.5f - 0.25f;
        x += -8.0;
    }
    return x + f;
}

static int cleared(int n) {
    int a[100] = {0};
    long b[40] = {1};
    char c[333] = "abc";
    int sum = 0;
    a[n] = n;
    b[n] += n;
    c[n] += n;
    for (int i = 0; i < 100; i++) sum += a[i];
    for (int i = 0; i < 40; i++) sum += b[i];
    for (int i = 0; i < 333; i++) sum += c[i];
    return sum;
}

/* There are more of these than there are registers. */
static int many(int n) {
    static int a, b, c, d, e, f, g, h, i, j, k, l, m;
    for (int x = 0; x < n; x++) {
        a += x; b += a; c += b; d += c; e += d; f += e; g += f;
        h += g; i += h; j += i; k += j; l += k; m += l;
        add_later(a + b + c + d + e + f + g + h + i + j + k + l + m);
        a -= m & 1; b -= l & 1; c -= k & 1; d -= j & 1; e -= i & 1;
    }
    return a + b + c + d + e + f + g + h + i + j + k + l + m;
}

static int chosen(int n) {
    switch (n) {
        case 10: return 1;
        case 11: return 20;
        case 12: return 3;
        case 13: total++; /* fall through */
        case 14: return 5;
        case 16: return 60;
        case 17: return 7;
        default: return -1;
    }
}

int main(void) {
    static const long longs[5] = {1, 2, 3, 4, 5};

    if (far_members(&far, 4) != 6 + 10 + 15) return 1;
    if (set_late(3) != 4 + 5 + 5 + 6 + 6) return 2;
    if (last_index(5, longs) != 15 + 3 * (0 + 8 + 16 + 24)) return 3;
    if (changing_index(0) != 127) return 4;
    if (across_calls(2) != 22) return 5;
    if (across_calls(3) != 200 + 50 + 6) return 6;
    if (through_pointer(&total) != 56 || total != 6) return 7;
    if (after_branches(&total, 6) != 66) return 8;
    if (after_branches(&total, 5) != 65) return 9;
    if (after_branches(&total, 4) != 54) return 10;
    if (after_branches(&total, 1) != 84) return 11;
    double x = constants(4.0, 2) - (-7.7 + 0.5);
    if (x > 1e-9 || x < -1e-9) return 12;
    if (cleared(5) != 5 + 1 + 5 + 'a' + 'b' + 'c' + 5) return 13;
    total = 0;
    if (many(3) != 60 || total != 75) return 14;
    if (chosen(9) != -1 || chosen(10) != 1 || chosen(13) != 5) return 15;
    if (chosen(15) != -1 || chosen(17) != 7 || chosen(18) != -1) return 16;
    return 0;
}
