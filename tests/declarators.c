/* Checks declarators with parameter lists. Returns the number of the failed
 * check. */
int (*pointer)(int x);
int x = 10;

int (parenthesised)(int a) {
    return a + 1;
}

int with_callback(int (*callback)(int x, int y), int after) {
    return callback == 0 ? after : 0;
}

int (*returns_pointer(int a))(int b) {
    x = x + a;
    return 0;
}

int nested(int (*f)(int (*g)(int x), int y), int x, int y) {
    return x * y;
}

struct table {
    int (*open)(int x);
    int (*close)(int x, int y);
    int last;
};

int prototype(int x, int y);

int main(void) {
    int (*local)(int x) = 0;
    int y = 3;

    if (pointer != 0 || local != 0) return 1;
    if (x != 10) return 2;
    if (parenthesised(4) != 5) return 3;
    if (with_callback(0, 6) != 6) return 4;
    if (returns_pointer(2) != 0) return 5;
    if (x != 12) return 6;
    if (nested(0, 4, 5) != 20) return 7;

    struct table table = {0, 0, 9};
    if (table.last != 9) return 8;
    if (sizeof(struct table) != 3 * sizeof(void *)) return 9;

    int declared(int y);
    if (y != 3 || declared(y) != 4) return 10;
    if (prototype(8, 2) != 6) return 11;

    return 0;
}

int declared(int y) {
    return y + 1;
}

int prototype(int x, int y) {
    return x - y;
}
