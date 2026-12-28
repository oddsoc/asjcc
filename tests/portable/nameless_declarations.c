/* A tag with a qualifier isn't declared again, but one on its own is. */
struct item { int a, b; };

int same(void) {
    const struct item;
    return sizeof(struct item) == sizeof(int[2]);
}

int hidden(void) {
    struct item;
    struct item { char c; };
    return sizeof(struct item) == 1;
}

int main(void) {
    int total = 0;
    for (struct pair { int i, step; } it = {0, 2}; it.i < 6; it.i += it.step)
        total += it.i;
    return same() && hidden() && total == 6 ? 0 : 1;
}
