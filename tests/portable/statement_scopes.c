/* Checks that statements are blocks, even without braces. Returns the number of
 * the failed check. */
struct s { char a; };
enum { E = 1 };

extern const void unused;
static int size_of_address(void) { return sizeof(&unused); }

static int is_same(const char *a, const char *b) { return a == b; }

int main(void) {
    int n = 0, sum = 0;

    if (sizeof(struct s { int a[9]; }) != 9 * sizeof(int)) return 1;
    if (sizeof(struct s) != 1) return 2;
    if (n) n = sizeof(struct s { int a[2]; });
    else n = sizeof(struct s { int a[3]; });
    if (n != 3 * sizeof(int) || sizeof(struct s) != 1) return 3;

    while (sizeof(struct s { int a[4]; }) && n) n = 0;
    do n = sizeof(struct s { int a[5]; });
    while (sizeof(struct s { int a[6]; }) == 0);
    if (n != 5 * sizeof(int) || sizeof(struct s) != 1) return 4;

    switch (sizeof(enum { E = 7 })) default: n = E;
    if (n != 7 || E != 1) return 5;
    for (n = 0; n < 1; n++) sum = sizeof(struct s { int a[7]; });
    if (sum != 7 * sizeof(int) || sizeof(struct s) != 1) return 6;

    sum = 0;
    for (auto int i = 0; i < 4; i++) sum += i;
    for (register int i = 0; i < 4; i++) sum += i;
    for (_Static_assert(1, ""); sum < 20; sum++);
    if (sum != 20) return 7;

    if (size_of_address() != sizeof(void *)) return 12;
    if (is_same(__func__, "main") || !is_same(__func__, __func__)) return 8;
    if (sizeof(__func__) != 5 || __func__[0] != 'm') return 9;
    /* These aren't null pointers, so the result is a void *. */
    if (_Generic(1 ? &n : (void *)(__SIZE_TYPE__)(int)+0.0, void *: 0,
        default: 1)) return 10;
    if (_Generic(1 ? &n : (void *)(int)0.0, int *: 0, default: 1)) return 11;
    return 0;
}
