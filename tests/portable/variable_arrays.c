/* Arrays whose length isn't known until the program runs. Each test returns the line of
   the first thing which is wrong. */
typedef unsigned long size;

struct wide { _Alignas(64) char c[64]; };

static int calls;
static int next(int n) { calls++; return n; }
static size address(const void *p) { return (size)p; }

static int sum(int rows, int columns, int a[rows][columns]) {
    int total = 0;
    for (int i = 0; i < rows; i++)
        for (int j = 0; j < columns; j++) total += a[i][j];
    return total;
}
int unspecified(int n, int a[*][*]);

/* A type in a length can have an unspecified length of its own. */
int unspecified_pointer(int n, int (*a)[sizeof(int (*)[*])]);
int unspecified_size(int n, int (*a)[sizeof(int[*])]);
int unspecified_pointer(int n, int (*a)[sizeof(void *)]) {
    return sizeof *a == sizeof(int) * sizeof(void *) ? n : 0;
}
int unspecified_size(int n, int (*a)[n]) { return sizeof *a / sizeof(int); }

/* These are the same type, whatever the lengths are. */
int repeated(int n, int m) {
    typedef int Function(int, int (*)[n]);
    typedef int Function(int, int (*)[m]);
    typedef int Function(int, int (*)[*]);
    Function *function = unspecified_size;
    int list[n];
    return function(n, &list);
}
int unspecified(int n, int a[n][n]) { return a[1][n - 1]; }
static int old_style(a, n) int n; int (*a)[n]; { return a[1][0] + sizeof *a; }
static int counted(int n, int a[next(n)]) { return a[n - 1]; }
static int minimum(int n, int a[static const n]) { return a[0] + n; }

static int basics(int n) {
    int a[n], (*whole)[n] = &a;
    for (int i = 0; i < n; i++) a[i] = i * i;
    if (sizeof a != n * sizeof(int) || sizeof *whole != sizeof a) return __LINE__;
    if ((*whole)[n - 1] != (n - 1) * (n - 1) || whole[0][1] != 1) return __LINE__;
    if ((char *)(whole + 1) - (char *)whole != sizeof a) return __LINE__;
    if (&a[n] != whole[1] || *(1 + a) != 1 || 2[a] != 4) return __LINE__;

    /* The length is worked out once, and only where the type is. */
    int m = n;
    char b[m++];
    if (sizeof b != n || m != n + 1) return __LINE__;
    m = 100;
    if (sizeof b != n) return __LINE__;
    if (sizeof(char[m++]) != 100 || m != 101) return __LINE__;
    if (sizeof(int (*)[m]) != sizeof(void *)) return __LINE__;
    if (_Alignof(double[m]) != _Alignof(double)) return __LINE__;
    const int three = 3;
    int c[three];
    if (sizeof c != 12) return __LINE__;
    short d['a' + (char)n], e[(_Bool)n];
    if (sizeof d != 2 * ('a' + n) || sizeof e != 2) return __LINE__;
    return 0;
}

static int dimensions(int n, int m) {
    int a[n][m], fixed[2][3] = {{1, 2, 3}, {4, 5, 6}}, half[2][m];
    int (*row)[m] = a, (*end)[m] = a + n;
    if (sizeof a != 4ul * n * m || sizeof a[0] != 4ul * m || sizeof half != 8ul * m)
        return __LINE__;
    for (int i = 0; i < n; i++)
        for (int j = 0; j < m; j++) a[i][j] = i * 10 + j;
    if (end - row != n || row + n != end || &a[1] - &a[n - 1] != 2 - n) return __LINE__;
    int count = 0;
    for (; row < end; row++) count += (*row)[1];
    if (count != 10 * (n * (n - 1) / 2) + n) return __LINE__;
    if ((--row)[0][2] != (n - 1) * 10 + 2 || row-- != a + n - 1) return __LINE__;
    row -= n - 2, row += 1, row -= 1;
    if (row != a || (*++row)[0] != 10) return __LINE__;
    if (sum(2, 3, fixed) != 21 || sum(1, m, a) != m * (m - 1) / 2) return __LINE__;
    half[1][m - 1] = 7;
    if (*(*(half + 1) + m - 1) != 7 || unspecified(3, (int (*)[3])fixed[0]) != 6)
        return __LINE__;
    if (old_style(fixed, 3) != 16) return __LINE__;

    long cube[n][2][m];
    cube[n - 1][1][m - 1] = 5;
    if (((long *)cube)[2 * n * m - 1] != 5 || sizeof cube[0] != 16ul * m) return __LINE__;
    int *rows[n];
    for (int i = 0; i < n; i++) rows[i] = a[i];
    if (rows[n - 1][1] != a[n - 1][1]) return __LINE__;
    return 0;
}

static int types(int n) {
    int start = n;
    typedef int row[n];
    typedef row table[2], *pointer;
    n = 50;
    row a, b;
    table t;
    const row *constant = (const row *)&a;
    a[start - 1] = 3, b[0] = 4;
    pointer p = &a;
    if (sizeof a != 4ul * start || sizeof t != 8ul * start) return __LINE__;
    if ((*constant)[start - 1] != 3 || p[0][start - 1] != 3 || b[0] != 4) return __LINE__;
    if (sizeof(row) != sizeof a || sizeof(int[n]) != 200) return __LINE__;

    int (*cast)[n] = (int (*)[n])a;
    if (sizeof *cast != 200 || sizeof *(char (*)[n + 1])a != 51) return __LINE__;
    static int storage[60], (*shared)[];
    shared = (int (*)[])storage;
    int (*view)[n] = shared;
    view[1][0] = 9;
    if (storage[50] != 9) return __LINE__;
    int (*chosen)[n] = n ? view : 0;
    if (sizeof *(n ? view : chosen) != 200 || chosen != view) return __LINE__;
    if (_Generic(view, int (*)[50]: 1, default: 2) != 1) return __LINE__;

    calls = 0;
    if (counted(start, a) != 3 || calls != 1) return __LINE__;
    if (minimum(start, a + start - 1) != start + 3) return __LINE__;
    int i = 0;
    if (sizeof cast[i++] != 200 || i != 1 || sizeof(a[i++]) != 4 || i != 1) return __LINE__;
    int (*literal)[n] = (int (*)[n]){view};
    return literal == view ? 0 : __LINE__;
}

/* Memory has to be used again, or these would need far more than there is. */
static int scopes(int n) {
    size first = 0;
    for (int i = 0; i < 200000; i++) {
        char a[n + i % 7];
        a[0] = a[n - 1] = i;
        if (i % 7 == 0) {
            if (!first) first = address(a);
            if (address(a) != first) return __LINE__;
        }
        if (i % 3 == 0) continue;
        {
            char inner[n];
            inner[0] = 1;
            if (i % 5 == 0) continue;
            if (a[0] != (char)i) return __LINE__;
        }
        switch (i % 4) {
            case 0: {
                char b[n];
                b[0] = 1;
                break;
            }
            case 1:;
                /* fall through */
            default: a[0]++;
        }
    }

    int i = 0;
again:;
    char b[n];
    b[n - 1] = i;
    if (++i < 200000) goto again;

    i = 0;
    while (1) {
        char c[n];
        c[0] = i;
        if (++i == 200000) break;
        if (i & 1) goto end;
        {
            char d[n];
            d[0] = c[0];
            if (i & 2) goto end;
        }
        c[0]++;
    end:;
    }
    do {
        for (char c[n], *p = c; p < c + n; p++) {
            char d[n];
            *p = d[0] = i;
            if (p == c + 5) break;
        }
    } while (i++ < 400000);

    char after[n];
    after[0] = b[n - 1];
    return after[0] == (char)199999 ? 0 : __LINE__;
}

static int alignment(int n) {
    char odd[n];
    struct wide w[n];
    _Alignas(128) char asked[n];
    double l[n];
    odd[0] = 1, w[n - 1].c[63] = 2, asked[n - 1] = 3, l[n - 1] = 4;
    if (address(w) % 64 || address(asked) % 128 || address(l) % 8) return __LINE__;
    return odd[0] + w[n - 1].c[63] + asked[n - 1] + (int)l[n - 1] == 10 ? 0 : __LINE__;
}

/* Calls with arguments on the stack, below an array. */
static int many(int a, int b, int c, int d, int e, int f, int g, int h, int i, int j, int *p) {
    p[0] += j;
    return a + b + c + d + e + f + g + h + i + j;
}
static int arguments(int n) {
    int a[n], before = n * 3;
    for (int i = 0; i < n; i++) a[i] = i;
    int result = many(1, 2, 3, 4, 5, 6, 7, 8, 9, 10, a);
    int b[n];
    b[n - 1] = 77;
    result += many(1, 2, 3, 4, 5, 6, 7, 8, 9, 10, a);
    for (int i = 1; i < n; i++)
        if (a[i] != i) return __LINE__;
    return result == 110 && a[0] == 20 && b[n - 1] == 77 && before == n * 3 ? 0 : __LINE__;
}

static long recursive(int n) {
    if (n == 0) return 0;
    long a[n], total = 0;
    for (int i = 0; i < n; i++) a[i] = n;
    long rest = recursive(n - 1);
    for (int i = 0; i < n; i++) total += a[i];
    return total + rest;
}

static int large(int n) {
    char a[n], b[n];
    a[0] = a[n - 1] = 1, b[0] = b[n - 1] = 2;
    return a[0] + a[n - 1] + b[0] + b[n - 1] == 6 && sizeof a == n ? 0 : __LINE__;
}

/* These have a constant value, but aren't constants in standard C, so the arrays
 * have variable lengths. */
#define ONE ((int)+1.0)
#define THREE ((int)+3.0)

int row_total(int rows, int a[rows][THREE]);
int row_total(int rows, int a[rows][3]) { return a[0][2] + a[rows - 1][0]; }

int nearly_constant(int n) {
    int one[ONE], three[THREE], rows[2][THREE];
    typedef int Triple[THREE];
    Triple triple;
    void *either = n ? &one : &three;
    if (either != (void *)one) return __LINE__;
    if (sizeof one != sizeof(int) || sizeof three != 3 * sizeof(int)) return __LINE__;
    if (sizeof rows != 6 * sizeof(int) || sizeof triple != sizeof three) return __LINE__;
    if (sizeof(Triple[2]) != sizeof rows) return __LINE__;

    for (int i = 0; i < 3; i++) {
        int inner[THREE];
        inner[i] = triple[i] = three[i] = i + n;
        rows[0][i] = rows[1][i] = inner[i];
        if (i == 1) continue;
        one[0] = inner[i];
    }
    if (one[0] != n + 2 || three[1] != n + 1 || triple[2] != n + 2) return __LINE__;
    if (&rows[1] - &rows[0] != 1 || row_total(2, rows) != 2 * n + 2) return __LINE__;
    return 0;
}

int main(void) {
    int line;
    if ((line = nearly_constant(5))) return line;
    for (int n = 3; n < 20; n++) {
        if ((line = basics(n)) || (line = dimensions(n, n + 1)) || (line = types(n)))
            return line;
        if ((line = alignment(n)) || (line = arguments(n))) return line;
    }
    if ((line = scopes(100)) || (line = scopes(5000))) return line;
    if (recursive(20) != 2870) return __LINE__;
    if (repeated(5, 6) != 5) return __LINE__;
    int pointers[sizeof(void *)];
    if (unspecified_pointer(7, &pointers) != 7) return __LINE__;
    return large(4099) ? __LINE__ : large(10007);
}
