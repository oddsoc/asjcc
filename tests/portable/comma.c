/* Checks the comma operator. Returns the number of the failed check. */
struct pair {
    int a;
    int b;
};

struct pair pairs[2] = {{1, 2}, {3, 4}};
int table[3] = {1, 2, 3};
int calls = 0;

int add(int a, int b) {
    return a + b;
}

int count(void) {
    calls = calls + 1;
    return calls;
}

void reset(void) {
    calls = 0;
}

struct pair make(int a) {
    struct pair p = {a, a + 1};
    return p;
}

int last(int a) {
    return a = a + 1, a * 2;
}

int main(void) {
    int a = 0;
    int b = 0;
    int c;
    int *p;
    char ch = 'x';

    a = 1, b = 2;
    if (a != 1 || b != 2) return 1;

    c = (a = 5, a + 1);
    if (c != 6) return 2;

    /* assignment binds more tightly */
    c = 3, 4;
    if (c != 3) return 3;

    /* groups to the left */
    if ((1, 2, 3) != 3) return 4;
    if ((a = 1, a = a + 1, a = a * 5, a) != 10) return 5;

    /* the left side is always evaluated, and may be void */
    if ((count(), count(), 9) != 9) return 6;
    if (calls != 2) return 7;
    if ((reset(), calls) != 0) return 8;
    if ((0, count()) != 1) return 9;

    /* lists still separate on commas */
    if (add(1, 2) != 3) return 10;
    if (add((a = 4, a), 2) != 6) return 11;
    int x = (1, 2), y = 7;
    if (x != 2 || y != 7) return 12;
    int list[] = {1, (8, 9), 3};
    if (sizeof(list) != 12 || list[1] != 9) return 13;
    if (pairs[1].a != 3 || table[2] != 3) return 14;

    for (a = 0, b = 9; a < b; a++, b--)
        ;
    if (a != 5 || b != 4) return 15;

    a = 0;
    while (a++, a < 5)
        ;
    if (a != 5) return 16;
    do
        a--;
    while (b = a, b > 2);
    if (b != 2) return 17;

    if (table[a = 1, a + 1] != 3) return 18;
    if (last(4) != 10) return 19;
    c = a ? b = 3, b + 1 : 0;
    if (c != 4) return 20;
    switch (a = 6, a) {
        case 6: break;
        default: return 21;
    }

    /* the type is that of the right side, after conversion */
    if (sizeof(a, 1.0) != 8) return 22;
    if (sizeof(1.0, a) != 4) return 23;
    if (sizeof(0, table) != sizeof(void *)) return 24;
    if (sizeof(0, ch) != 1) return 25;
    p = (a, table);
    if (p[1] != 2) return 26;
    if ((0, table)[2] != 3) return 27;

    /* structs */
    struct pair s = (a, make(3));
    if (s.a != 3 || s.b != 4) return 28;
    if ((a, s).b != 4) return 29;
    if ((a, make(8)).b != 9) return 30;
    struct pair two[2] = {make(1), (a, make(5))};
    if (two[1].b != 6) return 31;

    if ((a = 0, 1) && (a = 1, 0)) return 32;
    if (a != 1) return 33;

    return 0;
}
