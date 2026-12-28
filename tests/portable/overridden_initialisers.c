/* An initialiser for part of a struct only replaces that part, even if the rest of it
 * came from an expression. */
struct inner { int k, l, a[3]; };
struct outer { int i; struct inner t; char text[4]; };
struct bits { unsigned a : 3, b : 5, c : 9; };
struct with_bits { struct bits bits; int n; };
union either { struct inner t; int n; };
struct with_union { union either u; int n; };

static int calls;

static struct inner make(void) {
    calls++;
    return (struct inner){1, 2, {3, 4, 5}};
}

static int is(struct inner t, int k, int l, int a0, int a1, int a2) {
    return t.k == k && t.l == l && t.a[0] == a0 && t.a[1] == a1 && t.a[2] == a2;
}

int main(void) {
    struct inner x = {42, 43, {18, 19, 20}};

    struct outer s = {1, .t = x, .t.l = 41, .t.a[1] = 17};
    if (!is(s.t, 42, 41, 18, 17, 20) || s.i != 1 || s.text[0]) return 1;

    /* The order they're written in doesn't have to be that of the members. */
    struct outer backwards = {.t = x, .t.a[2] = 9, .t.k = 8, .i = 7};
    if (!is(backwards.t, 8, 43, 18, 19, 9) || backwards.i != 7) return 2;

    /* Braces are for all of an array, so the rest of it is zero. */
    struct outer braces = {.t = x, .t.a = {[1] = 6}};
    if (!is(braces.t, 42, 43, 0, 6, 0)) return 3;

    /* All of it can be replaced, after which nothing is kept. */
    struct outer replaced = {.t = x, .t.k = 5, .t = {.l = 6}, .t.a[0] = 7};
    if (!is(replaced.t, 0, 6, 7, 0, 0)) return 4;
    struct outer again = {.t = {1, 2}, .t.k = 5, .t = x, .t.a[0] = 7};
    if (!is(again.t, 42, 43, 7, 19, 20)) return 5;

    /* The expression is only used once. */
    struct inner list[] = {make(), [0].k = 6, [0].a[0] = 7, [2] = x, [2].l = 0};
    if (!is(list[0], 6, 2, 7, 4, 5) || !is(list[1], 0, 0, 0, 0, 0)) return 6;
    if (!is(list[2], 42, 0, 18, 19, 20) || calls != 1) return 7;

    struct bits b = {1, 2, 300};
    struct with_bits w = {b, .bits.b = 30, .n = 4};
    if (w.bits.a != 1 || w.bits.b != 30 || w.bits.c != 300 || w.n != 4) return 8;

    union either u = {x};
    struct with_union v = {u, .u.t.l = 3};
    if (!is(v.u.t, 42, 3, 18, 19, 20) || v.n) return 9;

    /* It works at any depth, and for a compound literal. */
    struct { struct outer o[2]; int n; } deep = {.o[1] = s, .o[1].t.a[0] = 2, .o[1].text = "ab"};
    if (!is(deep.o[1].t, 42, 41, 2, 17, 20) || deep.o[1].i != 1) return 10;
    if (deep.o[1].text[1] != 'b' || deep.o[1].text[3] || deep.o[0].t.k) return 11;
    return is((struct outer){.t = x, .t.l = 1}.t, 42, 1, 18, 19, 20) ? 0 : 12;
}
