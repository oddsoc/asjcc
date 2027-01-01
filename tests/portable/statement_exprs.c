/* Statements in expressions. Returns the number of the failed check. */
#define MAX(a, b) __extension__ ({ \
    int a_ = (a); \
    int b_ = (b); \
    a_ > b_ ? a_ : b_; \
})

struct point { int x, y; char name[20]; };

int calls;
int next(void) { return ++calls; }

int first_even(const int *p, int n) {
    for (int i = 0; i < n; i++) {
        int v = ({
            if (p[i] < 0) break;
            if (p[i] % 2) continue;
            p[i];
        });
        return v;
    }
    return -1;
}

int early(int n) {
    return 1 + ({ if (n > 5) return 100; n; });
}

int sum_lengths(int n) {
    int total = 0;
    for (int i = 1; i <= n; i++)
        total += ({
            int array[i];
            for (int j = 0; j < i; j++) array[j] = j;
            array[i - 1] + (int)(sizeof(array) / sizeof(*array));
        });
    return total;
}

int main(void) {
    if (MAX(3, 4) != 4 || MAX(next(), 0) != 1 || calls != 1) return 1;
    if (MAX(MAX(1, 9), MAX(5, 7)) != 9) return 2;

    int x = 5;
    if (({ x; }) + ({ int x = 6; x; }) != 11) return 3;
    if (({ int y = x; x = 7; y; }) != 5 || x != 7) return 4;

    struct point p = ({ struct point q = {1, 2, "point"}; q.x = 8; q; });
    if (p.x != 8 || p.y != 2 || p.name[4] != 't') return 5;
    if (({ p; }).y != 2) return 6;

    ({ x = 1; });
    ({ });
    ({ int unused; });
    ({ if (x) x = 2; });
    if (x != 2) return 7;
    (void)({ while (x < 10) x++; x; });
    if (x != 10) return 8;

    int list[] = {3, 5, 8, 9}, odd[] = {1, -1, 2};
    if (first_even(list, 4) != 8 || first_even(odd, 3) != -1) return 9;
    if (early(2) != 3 || early(6) != 100) return 10;

    /* an array is converted to a pointer, and a char stays as it is */
    static char text[] = "abc";
    if (sizeof(({ text; })) != sizeof(char *)) return 11;
    if (sizeof(({ char c = 'a'; c; })) != 1) return 12;
    if (*({ text + 1; }) != 'b') return 13;
    if (_Generic(({ long l = 1; l; }), long: 0, default: 1)) return 14;

    int found = ({
        int i = 0;
    again:
        if (++i < 5) goto again;
        switch (i) { case 5: i = 50; break; default: i = 0; }
        i;
    });
    if (found != 50) return 15;

    while (({ x--; x > 3; })) calls++;
    if (x != 3 || calls != 7) return 16;
    for (int i = ({ 1; }); ({ i < 3; }); ({ i++; })) x += i;
    if (x != 6) return 17;
    if (x == 6 && ({ x = 0; 1; }) && x) return 18;

    /* the stack goes back to what it was each time */
    if (sum_lengths(4) != 16) return 19;
    for (int i = 0; i < 100000; i++)
        x += ({ char large[x + 1000]; large[i % 1000] = 1; large[i % 1000]; }) - 1;
    if (x != 0) return 20;
    return 0;
}
