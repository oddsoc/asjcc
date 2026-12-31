/* Copies and sets a few bytes, with every size and alignment up to a point. Returns the
 * number of the failed check. */
#include <string.h>

#define SIZES(use)                                                                \
    use(0) use(1) use(2) use(3) use(4) use(5) use(6) use(7) use(8) use(9) use(10) \
    use(11) use(12) use(13) use(14) use(15) use(16) use(17) use(20) use(23)       \
    use(24) use(25) use(28) use(31) use(32) use(33) use(40) use(64)

static unsigned char from[100], to[100], wanted[100];

static void reset(void) {
    for (int i = 0; i < 100; i++) {
        from[i] = i * 7 + 1;
        to[i] = wanted[i] = 200 - i;
    }
}

static int is_wrong(const unsigned char *found) {
    for (int i = 0; i < 100; i++)
        if (found[i] != wanted[i]) return 1;
    return 0;
}

static int check_copies(int a, int b) {
#define CHECK_COPY(size)                                             \
    reset();                                                         \
    for (int i = 0; i < size; i++) wanted[a + i] = from[b + i];      \
    if (memcpy(to + a, from + b, size) != to + a) return size + 1;   \
    if (is_wrong(to)) return size + 1;
    SIZES(CHECK_COPY)
    return 0;
}

static int check_moves(int a, int b) {
#define CHECK_MOVE(size)                                             \
    reset();                                                         \
    for (int i = 0; i < 100; i++) wanted[i] = from[i];               \
    for (int i = 0; i < size; i++) wanted[a + i] = b * 7 + i * 7 + 1; \
    if (memmove(from + a, from + b, size) != from + a) return size + 1; \
    if (is_wrong(from)) return size + 1;
    SIZES(CHECK_MOVE)
    return 0;
}

static int check_sets(int a) {
#define CHECK_SET(size)                                              \
    reset();                                                         \
    for (int i = 0; i < size; i++) wanted[a + i] = 0;                \
    if (memset(to + a, 0, size) != to + a) return size + 1;          \
    if (is_wrong(to)) return size + 1;                               \
    for (int i = 0; i < size; i++) wanted[a + i] = 0x9c;             \
    memset(to + a, 0x59c, size);                                     \
    if (is_wrong(to)) return size + 1;                               \
    for (int i = 0; i < size; i++) wanted[a + i] = 255;              \
    memset(to + a, -1, size);                                        \
    if (is_wrong(to)) return size + 1;
    SIZES(CHECK_SET)
    return 0;
}

struct item { char name[5]; short number; double value; void *next; };

static unsigned long bits_of(double x) {
    unsigned long bits;
    memcpy(&bits, &x, sizeof bits);
    return bits;
}

static float from_bits(unsigned bits) {
    float x;
    memcpy(&x, &bits, sizeof x);
    return x;
}

static int count;
static void *counted(void *p) { count++; return p; }

int main(void) {
    for (int a = 0; a < 9; a++) {
        if (check_sets(a)) return 1;
        for (int b = 0; b < 9; b++) {
            if (check_copies(a, b)) return 2;
            if (check_moves(a, b)) return 3;
        }
    }

    struct item a = {"abcd", 6, 7.5, &count}, b, c = a;
    memcpy(&b, &a, sizeof b);
    if (strcmp(b.name, "abcd") || b.number != 6 || b.value != 7.5) return 4;
    if (b.next != &count) return 5;
    memset(&c, 0, sizeof c);
    if (c.name[0] || c.number || c.value != 0 || c.next) return 6;
    memcpy(&c.value, &a.value, sizeof c.value);
    if (c.value != 7.5 || c.number || c.next) return 7;

    if (bits_of(1.0) != 0x3ff0000000000000 || bits_of(-0.0) != 1UL << 63) return 8;
    if (from_bits(0x40490fdb) < 3.14159f || from_bits(0x40490fdb) > 3.1416f) return 9;

    long numbers[2] = {1, 2}, swapped;
    memcpy(&swapped, &numbers[0], 8);
    memcpy(&numbers[0], &numbers[1], 8);
    memcpy(&numbers[1], &swapped, 8);
    if (numbers[0] != 2 || numbers[1] != 1) return 10;

    memcpy(counted(to), counted(from), 4);
    if (count != 2 || to[3] != from[3]) return 11;
    memcpy(counted(to), counted(from), 0);
    return count != 4 ? 12 : 0;
}
