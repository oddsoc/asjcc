/* In standard C, a for loop can only declare variables. */
int loops(int n) {
    for (struct pair { int a, b; } it = {0, 1}; it.a < n; it.a++) n -= it.b;
    for (enum { START = 1 } i = START; i < n; i++) n--;
    for (struct unknown *it = 0; it;) n--;
    for (int i = sizeof(struct inner { int a; }); i < n; i++) n--;
    return n;
}

/* There's nothing wrong with these. */
struct outer { int a; };
int valid(int n) {
    for (struct { int a; } it = {0}; it.a < n; it.a++) n--;
    for (struct outer it = {0}, *p = &it; p->a < n; it.a++) n--;
    for (register int i = 0; i < n; i++) {
        struct local { int a; } it = {1};
        enum { ONE = 1 };
        n -= it.a + ONE;
    }
    return n;
}
