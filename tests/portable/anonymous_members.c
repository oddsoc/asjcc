/* Checks anonymous struct and union members. Returns the number of the failed
 * check. */
struct value {
    int kind;
    union {
        long number;
        double real;
        struct { short x, y; };
        const char *text;
    };
    int last;
};
struct bits {
    char tag;
    struct { unsigned low : 4, high : 12; };
    union { int whole; struct { int a : 3, b : 5; }; };
};
struct fixed { int a; const struct { int b; }; };
union either { struct { char first, second; }; short both; };
struct node { struct node *next; union { struct node *child; int leaf; }; };
struct point { int x, y; };
struct shape { struct { struct point from, to; }; struct { float scale; }; };

struct value global = {1, {42}, 7};
static struct value list[] = {{1, 2, 3}, 4, 5, 6, {7, {8}, 9}};
struct bits flags = {'t', {5, 1000}, {-1}};
const char *address = (char *)&global.y;

struct value swap(struct value v) {
    short x = v.x;
    v.x = v.y;
    v.y = x;
    return v;
}

int main(void) {
    if (sizeof(struct value) != 3 * sizeof(void *)) return 1;
    if (sizeof(struct bits) != 12) return 1;
    if (global.number != 42 || global.last != 7 || global.x != 42) return 2;
    if (list[0].number != 2 || list[1].kind != 4 || list[1].last != 6) return 3;
    if (sizeof list != 3 * sizeof(struct value) || list[2].number != 8 || list[2].last != 9) return 4;
    if (flags.low != 5 || flags.high != 1000 || flags.a != -1) return 5;
    if (address != (char *)&global.number + 2) return 6;

    struct value v = {3, .5, 4}, *p = &v;
    if (v.number != 0 || v.last != 4) return 7;
    p->real = 2.5;
    if (v.real != 2.5) return 8;
    p->x = 1;
    p->y = 2;
    v = swap(v);
    if (v.x != 2 || p->y != 1 || swap(v).x != 1 || v.kind != 3) return 9;
    if ((char *)&p->last - (char *)p != 2 * (int)sizeof(void *)) return 10;

    struct bits b = {'u'};
    b.high = 4095;
    b.b--;
    if (b.low || b.high != 4095 || b.a || b.b != -1 || b.whole != 248) return 11;
    struct fixed f = {1, {2}};
    f.a += f.b;
    if (f.a != 3) return 12;
    union either e = {{1, 2}};
    if (e.both != 513) return 13;

    struct node leaf = {0, {0}}, root = {&leaf, {&leaf}};
    leaf.leaf = 9;
    if (root.child->leaf != 9 || root.next->next) return 14;
    struct point a = {1, 2};
    struct shape s = {a, {3, 4}, 1.5f};
    if (s.from.y != 2 || s.to.y != 4 || s.scale != 1.5f) return 15;
    s = (s.to = s.from, s);
    if (s.to.x != 1) return 16;
    return 0;
}
