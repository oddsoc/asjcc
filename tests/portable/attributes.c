/* Checks attributes and alignments. Returns the number of the failed check. */
int memcmp(const void *a, const void *b, unsigned long size);

struct __attribute__((packed)) event { unsigned events; long data; };
struct mixed { char a; int b; double c; } __attribute__((__packed__));
struct partly { char a; int b __attribute__((packed)); char c; int d; };
struct bits { char a; int b : 13, c : 30; long d : 50; } __attribute__((packed));
struct wide { int a; int b __attribute__((aligned(16))); };
struct moved { char a[5]; unsigned b : 24 __attribute__((aligned(2))); };
struct whole { char a; } __attribute__((unused, aligned(8)));
struct both { char a; long b; } __attribute__((packed, aligned(4)));
struct most { char a; } __attribute__((aligned));
typedef struct { char tag; struct event e; } __attribute__((packed)) nested;
typedef struct { long a; } named __attribute__((aligned));
typedef struct { long a; } plain;
typedef plain aligned __attribute__((aligned(16)));
typedef const aligned fixed;
typedef struct { int a; } first __attribute__((aligned(32))), second;
typedef struct later later __attribute__((aligned(8)));
struct later { char c; };
typedef struct later later __attribute__((aligned(4)));
typedef struct later later;
struct of_plain { char c; plain p; };
struct of_aligned { char c; aligned a; };
struct of_later { char c; later l; };
typedef unsigned long number __attribute__((aligned(8)));

struct bits global = {'g', -4000, 500000000, -123456789012345};
static struct mixed list[2] __attribute__((unused)) = {{1, 2, 3.5}, {4, 5, 6}};

static __attribute__((noinline)) int quiet(int a __attribute__((unused)))
    __attribute__((const, hot));
static int quiet(int a) { return a; }
extern int memcmp(const void *, const void *, unsigned long)
    __attribute__((__pure__)) __attribute__((__nonnull__(1, 2)));

struct mixed change(struct mixed m, int n) {
    m.a += n;
    m.b *= n;
    m.c /= n;
    return m;
}
struct wide last(int a, int b, int c, int d, int e, int f, int g,
                 struct wide w) {
    w.b += a + b + c + d + e + f + g;
    return w;
}

int main(void) {
    if (sizeof(struct event) != 12 || sizeof(struct mixed) != 13) return 1;
    if (sizeof(struct partly) != 12 || sizeof(struct bits) != 13) return 2;
    if (sizeof(struct wide) != 32 || sizeof(struct whole) != 8) return 3;
    if (sizeof(struct both) != 12 || sizeof(struct most) != 16) return 4;
    if (sizeof(nested) != 13 || sizeof(number) != 8) return 5;
    if (__alignof__(struct event) != 1 || _Alignof(struct wide) != 16) return 6;
    if (_Alignof(struct both) != 4 || _Alignof(long double) != 16) return 7;
    if (_Alignof(int[3]) != 4 || __alignof(char *) != sizeof(void *)) return 8;
    if (sizeof(struct moved) != 12) return 20;
    if (sizeof(named) != 8 || _Alignof(named) != 16) return 19;

    /* A typedef only changes the alignment of its own name. */
    if (_Alignof(plain) != 8 || _Alignof(aligned) != 16) return 22;
    if (_Alignof(fixed) != 16 || sizeof(aligned) != 8) return 23;
    if (_Alignof(first) != 32 || _Alignof(second) != 4) return 24;
    if (_Alignof(later) != 8 || _Alignof(struct later) != 1) return 25;
    if (sizeof(struct of_plain) != 16 || sizeof(struct of_aligned) != 32)
        return 26;
    if (sizeof(struct of_later) != 16) return 27;
    plain from = {5}, *at_plain;
    aligned to = from;
    at_plain = &to;
    from = to;
    if (at_plain->a != 5 || from.a != 5 || (long)&to % 16) return 28;

    if (global.b != -4000 || global.c != 500000000) return 9;
    if (global.a != 'g' || global.d != -123456789012345) return 10;
    if (list[1].b != 5 || list[1].c != 6 || list[0].c != 3.5) return 11;
    struct bits local = {'g', -4000, 500000000, -123456789012345};
    if (memcmp(&local, &global, sizeof local)) return 12;
    local.c--;
    if (local.b != -4000 || local.c != 499999999 || local.d != global.d)
        return 13;
    local.d = 1;
    if (local.a != 'g' || local.c != 499999999 || local.d++ != 1) return 14;

    struct mixed m = change(list[0], 2);
    if (m.a != 3 || m.b != 4 || m.c != 1.75) return 15;
    struct wide w = {1, 2};
    w = last(1, 2, 3, 4, 5, 6, 7, w);
    if (w.a != 1 || w.b != 30 || (long)&w % 16) return 16;
    nested n = {'n', {7, 1L << 40}}, *p = &n;
    p->e.data++;
    if (p->e.events != 7 || n.e.data != (1L << 40) + 1 || n.tag != 'n')
        return 17;

    switch (quiet(1)) {
    case 1:
        m.a = 0;
        __attribute__((fallthrough));
    default:
        m.a++;
    }
    if (m.a != 1) return 18;

    enum { LOW __attribute__((deprecated)), HIGH __attribute__((unused)) = 5 };
    __attribute__((unused)) int count = 0, *__attribute__((unused)) at = &count;
    __extension__ int (__attribute__((unused)) *call)(int) = quiet;
again: __attribute__((unused))
    ++*at;
    if (count < HIGH) goto again;
    if (__extension__ call(count) + -__extension__ LOW != 5) return 21;
    return 0;
}
