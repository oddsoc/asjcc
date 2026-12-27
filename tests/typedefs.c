/* Checks typedefs. Returns the number of the failed check. */
typedef int number;
typedef unsigned long int size, *size_pointer;
typedef char name[8];
typedef int list[];
typedef struct node node;
typedef struct node node;
struct node {
    node *next;
    number value;
};
typedef struct { number x, y; } point;
typedef enum { OFF, ON } state;
typedef number binary(number a, number b);
typedef void nothing;
typedef number (*callback)(number a, void *data);
typedef number number;
long unsigned typedef odd_order;

binary add, sub;
list two = {1, 2}, three = {1, 2, 3};
static size total = sizeof(size) * 2;
point origin = {3, 4};
number table[sizeof(point) / sizeof(number)] = {5, 6};

number add(number a, number b) {
    return a + b;
}

int sub(int a, int b) {
    return a - b;
}

number sum(node *first) {
    number result = 0;
    for (node *n = first; n; n = n->next)
        result += n->value;
    return result;
}

state flip(state s, callback unused) {
    return s == ON ? OFF : ON;
}

number hidden_by_parameter(number number) {
    return number * 2;
}

int no_parameters(nothing) {
    return 6;
}

int after = sizeof(number);

int main(void) {
    number n = 5;
    size s = -1;
    size_pointer p = &s;
    name text = "typedef";
    list local = {1, 2, 3, 4};

    if (n != 5) return 1;
    if (s != 18446744073709551615ul || *p != s) return 2;
    if (sizeof(name) != 8 || text[6] != 'f') return 3;
    if (sizeof(two) != 8 || sizeof(three) != 12) return 4;
    if (sizeof(local) != 16) return 5;
    if (total != 16 || after != 4) return 6;
    if (origin.x != 3 || origin.y != 4 || table[1] != 6) return 7;

    if (add(2, 3) != 5 || sub(2, 3) != -1) return 8;
    node last = {0, 7}, first = {&last, 8};
    if (sum(&first) != 15) return 9;
    if (flip(ON, 0) != OFF) return 10;
    if (hidden_by_parameter(4) != 8) return 11;

    /* casts, sizeof and expressions which look like them */
    if ((number)2.9 != 2) return 12;
    if ((size)-1 != s) return 13;
    if (sizeof(size) != 8 || sizeof(number *) != sizeof(void *)) return 14;
    if ((n)-1 != 4) return 15;
    if (sizeof(n) != 4 || sizeof (n) + 1 != 5) return 16;
    if (((point *)&origin)->y != 4) return 17;

    /* names can be hidden and reused */
    {
        int size = 3;
        if (size * 2 != 6) return 18;
        typedef char number;
        if (sizeof(number) != 1) return 19;
        point point = {1, 2};
        if (point.y != 2) return 20;
    }
    if (sizeof(number) != 4) return 21;
    struct number {
        name number;
    } member;
    if (sizeof(member.number) != 8) return 22;
    int unsigned size = 9;
    if (size != 9) return 23;

    for (number i = 0; i < 3; i++)
        n += i;
    if (n != 8) return 24;
    if (sizeof(odd_order) != 8) return 25;

    typedef point points[2];
    points pair = {{1, 2}, {3, 4}};
    if (pair[1].y != 4 || sizeof(points) != 16) return 26;

    if (no_parameters() != 6) return 27;

    goto number;
    return 28;
number:
    return 0;
}
