/* Checks arrays without a length at the end of a struct. Returns the number of
 * the failed check. */
void *malloc(unsigned long size);
void free(void *ptr);
int memcmp(const void *a, const void *b, unsigned long size);

struct text { int length; char chars[]; };
struct numbers { char count; long items[]; };
struct tail { int a; char b; short rest[]; };
struct point { int x, y; };
struct path { unsigned closed : 1; int length; struct point points[]; };
struct table { int rows; double cells[][3]; };
struct list { struct list *next; int length; struct list *others[]; };
struct outer { struct { int n; }; char name[]; };

struct text empty = {5};
static struct { int before; struct text text; } nested = {1, {2}};

struct text *copy(const char *s) {
    int n = 0;
    while (s[n]) n++;
    struct text *t = malloc(sizeof *t + n + 1);
    t->length = n;
    for (int i = 0; i <= n; i++) t->chars[i] = s[i];
    return t;
}
struct tail change(struct tail t) {
    t.a++;
    t.b--;
    return t;
}

int main(void) {
    if (sizeof(struct text) != 4 || sizeof(struct numbers) != 8) return 1;
    if (sizeof(struct tail) != 8 || sizeof(struct path) != 8) return 2;
    if (sizeof(struct table) != 8) return 3;
    if (sizeof(struct list) != 2 * sizeof(void *)) return 3;
    if ((long)&((struct tail *)0)->rest != 6) return 4;
    if (empty.length != 5 || nested.before != 1 || nested.text.length != 2)
        return 5;

    struct text *t = copy("hello");
    if (t->length != 5 || memcmp(t->chars, "hello", 6)) return 6;
    if (*t->chars != 'h' || t->chars + 5 != (char *)t + 9) return 7;
    struct text start = *t;
    if (start.length != 5) return 8;
    free(t);

    struct numbers *n = malloc(sizeof(struct numbers) + 4 * sizeof(long));
    n->count = 4;
    for (int i = 0; i < n->count; i++) n->items[i] = i * 10000000000;
    n->items[1] += n->items[3]--;
    if (n->items[1] != 40000000000 || n->items[3] != 29999999999) return 9;
    free(n);

    struct path *p = malloc(sizeof(struct path) + 3 * sizeof(struct point));
    struct point end = {7, 8}, *last = &p->points[2];
    p->points[2] = end;
    p->points[0].y = 3;
    if (last->x != 7 || p->points[2].y + p->points->y != 11) return 10;
    free(p);

    struct table *m = malloc(sizeof(struct table) + sizeof(double[2][3]));
    m->cells[1][2] = 1.5;
    if (sizeof m->cells[0] != 24 || *(&m->cells[0][0] + 5) != 1.5) return 11;
    free(m);

    struct tail a = {1, 2}, b;
    b = change(a);
    if (b.a != 2 || b.b != 1 || a.a != 1) return 12;

    struct list *l = malloc(sizeof(struct list) + 2 * sizeof(struct list *));
    l->length = 6;
    l->others[1] = l;
    if (l->others[1]->others[1]->length != 6) return 13;
    free(l);

    long space[3];
    struct outer *o = (struct outer *)space;
    o->n = 1;
    o->name[0] = 'a';
    if (((char *)space)[4] != 'a' || o->n != 1) return 14;
    return 0;
}
