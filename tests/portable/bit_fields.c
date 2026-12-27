/* Checks bit-fields. Returns the number of the failed check. */
int memcmp(const void *a, const void *b, unsigned long size);

enum colour { RED, GREEN, BLUE };
struct flags { unsigned a : 1, b : 3; int c : 4; unsigned d : 24; };
struct mixed { char x; int y : 3; short z : 9; char w; long v : 40; int u : 20; };
struct gaps { int a : 5; int : 0; int b : 5; int : 7; int c : 8; };
struct odd { unsigned low : 24; char next; };
struct wide { unsigned long a : 33; long b : 31; unsigned long c : 64; };
struct colours { enum colour a : 2; enum colour b : 2; };
struct shared { char tag; unsigned kind : 4; unsigned : 2; int level : 10; double d; };
union both { unsigned whole; struct { unsigned low : 12, high : 20; } half; int five : 5; };

struct flags global = {1, 5, -3, 0xabcdef};
static struct mixed some[2] = {{'x', -2, 100, 'w', -5000000000, 77}, {'y'}};
union both one = {0xabcde123};
struct wide full = {0x1ffffffff, -7, 0xfedcba9876543210};

int is(const void *p, const char *bytes, int size) {
    return !memcmp(p, bytes, size);
}
struct shared next(struct shared s) {
    s.kind++;
    s.level = -s.level;
    s.d *= 2;
    return s;
}
int calls;
struct flags *once(void) {
    calls++;
    return &global;
}

int main(void) {
    if (sizeof(struct flags) != 4 || sizeof(struct mixed) != 16) return 1;
    if (sizeof(struct gaps) != 8 || sizeof(struct odd) != 4) return 2;
    if (sizeof(struct wide) != 16 || sizeof(union both) != 4) return 3;
    if (global.a != 1 || global.b != 5 || global.c != -3) return 4;
    if (global.d != 0xabcdef || !is(&global, "\xdb\xef\xcd\xab", 4)) return 5;
    if (some[0].y != -2 || some[0].z != 100 || some[0].w != 'w') return 6;
    if (some[0].v != -5000000000 || some[0].u != 77 || some[1].v) return 7;
    if (one.half.low != 0x123 || one.half.high != 0xabcde) return 8;
    if (full.a != 0x1ffffffff || full.b != -7) return 9;
    if (full.c != 0xfedcba9876543210) return 10;

    /* values are cut down to fit, and that's also the value of an assignment */
    struct flags f = {0};
    if ((f.b = 15) != 7 || (f.c = 12) != -4 || (f.a = 2) != 0) return 11;
    if (f.b != 7 || f.c != -4 || f.a != 0 || f.d != 0) return 12;
    if (++f.b != 0 || f.b-- != 0 || f.b != 7 || f.c != -4) return 13;
    f.c = 7;
    if (f.c++ != 7 || f.c != -8 || --f.c != 7) return 14;
    f.d = 0xfffff0;
    f.d += 0x11;
    f.d <<= 4;
    if (f.d != 0x10 || f.b != 7 || f.c != 7) return 15;

    /* small ones become int, whatever their type */
    if (f.b - 8 != -1 || -f.b > 0 || ~f.a != -1) return 16;
    if ((f.b = 1) - 2 > 0 || (f.a ? f.d : f.b) - 2 > 0) return 17;
    struct wide w = {1};
    if (w.a - 2 < 0 || sizeof(w.a + 1) != 8 || sizeof(f.d + 1) != 4) return 18;

    /* members next to one are left alone */
    struct odd o = {0x123456, 'n'};
    o.low = 0xffffff;
    if (o.next != 'n' || !is(&o, "\xff\xff\xffn", 4)) return 19;
    o.next = 0;
    if (o.low != 0xffffff) return 20;

    struct gaps g = {-1, -2, -3};
    if (g.a != -1 || g.b != -2 || g.c != -3) return 21;
    struct colours c = {BLUE, GREEN};
    if (c.a != BLUE || c.b != GREEN) return 22;
    struct shared s = {'t', 15, 300, 1.5};
    s = next(s);
    if (s.tag != 't' || s.kind != 0 || s.level != -300 || s.d != 3) return 23;
    if (next(s).level != 300) return 24;

    /* through pointers, with the address only worked out once */
    once()->d = 5;
    once()->d *= 3;
    once()->d++;
    if (global.d != 16 || calls != 3 || global.c != -3) return 25;
    volatile struct flags v = {1, 2, 3, 4};
    v.b |= 5;
    if (v.a != 1 || v.b != 7 || v.c != 3 || v.d != 4) return 26;
    switch (global.c) {
    case -3: break;
    default: return 27;
    }
    struct flags copy = global, *p = &copy;
    p->b = p->c = -1;
    if (copy.b != 7 || copy.c != -1 || copy.d != 16) return 28;
    union both b;
    b.whole = 0;
    b.five = -1;
    if (b.whole != 31 || b.five != -1) return 29;
    return 0;
}
