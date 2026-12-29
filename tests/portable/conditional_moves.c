/* Checks branches which only choose between values. Returns the number of the
 * failed check. */

static int max(int a, int b) { return a > b ? a : b; }
static unsigned umin(unsigned a, unsigned b) { return a < b ? a : b; }
static long labs_(long x) { return x < 0 ? -x : x; }
static int above(double x, double y) { return x > y ? 10 : 20; }
static int not_above(double x, double y) { return x <= y ? 10 : 20; }
static int is_same(double x, double y) { return x == y ? 10 : 20; }
static int is_above(double x, double y) { return x > y ? 1 : 0; }
static int is_zero(int x) { return !x ? 7 : 8; }
static double larger(double a, double b) { return a > b ? a : b; }
static char letter(int x) { return x ? 'a' : 'b'; }
static const int *either(int x, const int *a, const int *b) {
    return x ? a + 1 : b;
}

/* Both values change, and each depends on the old ones. */
static int order(int a, int b) {
    if (a > b) {
        int old = a;
        a = b;
        b = old;
    }
    return a * 100 + b;
}

/* These can't be done before knowing whether they're needed. */
static int divide(int a, int b) { return b ? a / b : -1; }
static int read(const int *ptr) { return ptr ? *ptr : -1; }
static int nr_calls;
static int call(void) { return ++nr_calls; }
static int maybe_call(int x) { return x ? call() : 0; }
static int maybe_set(int x) {
    static int set;
    if (x) set = x;
    return set;
}
static int reads_volatile(int x, volatile int *flag) { return x ? *flag : 0; }

static int loop(const int *items, int n) {
    int best = items[0], where = 0, total = 0;
    for (int i = 0; i < n; i++) {
        if (items[i] > best) {
            best = items[i];
            where = i;
        }
        total += items[i] > 3 ? items[i] & 3 : 1;
    }
    return best * 10000 + where * 100 + total;
}

static int nested(int x) { return x < 0 ? -1 : x > 0 ? 1 : 0; }
static int clamp(int x) {
    if (x < 10) x = 10;
    if (x > 20) x = 20;
    return x;
}

/* There aren't enough registers for all of these. */
static int many(int a, int b, int c, int d, int e, int f) {
    int g = a + b, h = b + c, i = c + d, j = d + e, k = e + f, l = f + a;
    int m = a > b ? g : h, n = c > d ? i : j, o = e > f ? k : l;
    int p = g > h ? 5 : l, q = i < j ? m : 6, r = k == l ? n : o;
    int s = m < n ? a : b, t = o < p ? c : d, u = q < r ? e : f;
    return a + 2 * b + 3 * c + 4 * d + 5 * e + 6 * f + 7 * g + 8 * h + 9 * i
        + 10 * j + 11 * k + 12 * l + 13 * m + 14 * n + 15 * o + 16 * p
        + 17 * q + 18 * r + 19 * s + 20 * t + 21 * u;
}

int main(void) {
    volatile double zero = 0;
    double nan = zero / zero;
    int items[] = {1, 5, 9, 2, 6};

    if (max(1, 2) != 2 || max(2, 1) != 2 || max(-1, -2) != -1) return 1;
    if (umin(1, -1) != 1 || umin(-1, 1) != 1) return 2;
    if (labs_(-5000000000) != 5000000000 || labs_(3) != 3) return 3;
    if (above(2, 1) != 10 || above(1, 2) != 20 || above(nan, 1) != 20) return 4;
    if (not_above(1, 1) != 10 || not_above(nan, 1) != 20) return 5;
    if (is_same(1, 1) != 10 || is_same(nan, nan) != 20) return 6;
    if (is_above(2, 1) != 1 || is_above(nan, 1) != 0) return 7;
    if (is_zero(0) != 7 || is_zero(5) != 8) return 8;
    if (larger(1, 2) != 2 || larger(nan, 3) != 3) return 9;
    if (letter(1) != 'a' || letter(0) != 'b') return 10;
    if (*either(1, items, items) != 5 || *either(0, items, items) != 1) return 11;
    if (order(1, 2) != 102 || order(2, 1) != 102) return 12;
    if (divide(6, 3) != 2 || divide(6, 0) != -1) return 13;
    if (read(items) != 1 || read(0) != -1) return 14;
    if (maybe_call(0) || nr_calls || maybe_call(1) != 1) return 15;
    if (maybe_set(3) != 3 || maybe_set(0) != 3) return 16;
    if (reads_volatile(1, &items[1]) != 5 || reads_volatile(0, 0)) return 17;
    if (loop(items, 5) != 90206) return 18;
    if (nested(-4) != -1 || nested(4) != 1 || nested(0)) return 19;
    if (clamp(5) != 10 || clamp(15) != 15 || clamp(25) != 20) return 20;
    if (many(1, 2, 3, 4, 5, 6) != 1333 || many(9, 7, 8, 2, 5, 1) != 1586) {
        return 21;
    }
    return 0;
}
