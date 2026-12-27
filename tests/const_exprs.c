/* Checks constant expressions. Returns the number of the failed check. */
struct node {
    struct node *next;
    char name[2 * 8];
    int id;
};

struct holder {
    struct node nodes[1 + 1];
    char tail[sizeof(struct node) / 2];
};

/* mixed types */
long mask = (long)1 << 40;
unsigned long high = 1ul << 63;
int narrow = 1 << 3l;
long long product = (long long)5 * 2;
unsigned long long wide = ~0ull >> 4;
long long negative = -(long long)7 / 2;
int by_minus_one = (-2147483647 - 1) / -1 == -2147483647 - 1;

/* doubles */
double sum = 1.0 + 2.5;
double mixed = 1 / 2.0 - 3;
double scaled = -(2.0 * 4) / 0.5;
int less = 1.5 < 2.5;
int logic = !0.0 && 0.5;
int truncated = (int)(2.5 * 3);
double chosen = 1.0 > 2.0 ? 1.0 : 9.0;

/* the side which isn't evaluated needn't be constant */
int either = 1 || 1 / 0;
int neither = 0 && 1 / 0;

int plain[4] = {1, 2, 3, 4};
int added[2 + 3];
int sized[sizeof(long)];
int same[sizeof(plain) / sizeof(plain[0])];
int nested[2 * 2][(3 > 2) ? 3 : 1];
int cast[(int)2.9 + 'a' - 'a'];
char object[sizeof(struct holder)];
char member[sizeof(((struct holder *)0)->nodes[0].name)];
int filled[1 << 2] = {1, 2, 3};
int product_type[sizeof(1 + 2l)];

int count(int values[2 + 1], int n) {
    int buffer[sizeof(n) * 2];
    buffer[7] = values[2];
    return buffer[7] + sizeof(buffer);
}

int main(void) {
    if (mask != 1099511627776) return 1;
    if (high != 9223372036854775808ul) return 2;
    if (narrow != 8) return 3;
    if (product != 10) return 4;
    if (wide != 1152921504606846975) return 5;
    if (negative != -3) return 6;
    if (!by_minus_one) return 7;

    if (sum != 3.5) return 8;
    if (mixed != -2.5) return 9;
    if (scaled != -16.0) return 10;
    if (!less) return 11;
    if (!logic) return 12;
    if (truncated != 7) return 13;
    if (chosen != 9.0) return 14;

    if (!either) return 15;
    if (neither) return 16;

    if (sizeof(added) != 20) return 17;
    if (sizeof(sized) != 32) return 18;
    if (sizeof(same) != 16) return 19;
    if (sizeof(nested) != 48) return 20;
    if (sizeof(cast) != 8) return 21;
    int is_large = sizeof(void *) == 16;
    if (sizeof(struct node) != (is_large ? 48 : 32)) return 22;
    if (sizeof(object) != (is_large ? 128 : 80)) return 23;
    if (sizeof(member) != 16) return 24;
    if (sizeof(filled) != 16 || filled[2] != 3 || filled[3] != 0) return 25;
    if (sizeof(product_type) != 32) return 26;
    if (count(plain, 0) != 35) return 27;

    /* sizes from locals, and from types defined in place */
    struct point {
        int x;
        int y;
    } points[3];
    char bytes[sizeof(points) + sizeof(struct point) + sizeof(points[0])];
    if (sizeof(bytes) != 40) return 28;
    int list[] = {1, 2, 3};
    int copy[sizeof(list) / sizeof(list[0]) + 1];
    if (sizeof(copy) != 16) return 29;
    char in_cast[sizeof(char[3 * 3])];
    if (sizeof(in_cast) != 9) return 30;
    points[2].y = 5;
    if (points[2].y != 5) return 31;

    /* an inner struct hides an outer one */
    {
        struct node {
            char c;
        };
        char small[sizeof(struct node)];
        if (sizeof(small) != 1) return 32;
    }
    char large[sizeof(struct node)];
    if (sizeof(large) != (is_large ? 48 : 32)) return 33;

    double nan = 0.0 / 0.0;
    if (nan == nan || 0.0 / 0.0 == 0.0 / 0.0) return 34;
    if (!(0.0 / 0.0 != 0.0)) return 35;

    switch (mask) {
        case (long)1 << 40: break;
        default: return 36;
    }

    return 0;
}
