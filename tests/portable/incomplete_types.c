/* Checks things which don't need a complete type. */
typedef struct late late;

late before;
late before;
late *address = &before;
union number same_line;

static int calls;
static void *next(void) {
    calls++;
    return &calls;
}

struct late {
    int a;
    long b;
};
union number {
    int i;
    double d;
};

late initialised;
late initialised = {1, 2};

int main(void) {
    const void *constant = &calls;
    volatile void *hidden = &calls;
    void *p = &calls;

    if (before.a != 0 || address != &before) return 1;
    before.b = 5;
    if (address->b != 5 || sizeof before != 16) return 2;
    same_line.d = 1.5;
    if (same_line.d != 1.5 || initialised.b != 2) return 3;

    *p;
    *constant;
    *hidden;
    (void)*p;
    *next();
    calls == 1 ? *next() : *p;
    *p, *next();
    if (calls != 3) return 4;
    return &*p != p;
}
