/* Enums with values which don't fit in an int. Returns the number of the failed
 * check. */
enum flags { LOW = 1, HIGH = 1u << 31 };
enum wide { ONE = 1, LARGE = 1L << 40, NEXT };
enum mixed { MINUS = -1, OVER = 1u << 31 };
enum whole { MAX = -1ul };
enum usual { A = -5, B = 0x7fffffff };
enum { LAST = 0x7fffffff, AFTER };

struct event { enum flags flags; enum wide wide; };
enum flags flags = HIGH;
enum wide wides[] = {ONE, LARGE};

int name(enum wide wide) {
    switch (wide) {
    case ONE: return 1;
    case LARGE: return 2;
    case NEXT: return 3;
    }
    return 0;
}

#define IS(value, type) _Generic(value, type: 1, default: 0)

int main(void) {
    if (sizeof(enum flags) != 4 || sizeof(enum wide) != 8) return 1;
    if (sizeof(enum mixed) != 8 || sizeof(enum whole) != 8) return 2;
    if (sizeof(enum usual) != 4) return 3;

    /* all of them have the same type if any doesn't fit */
    if (!IS(HIGH, unsigned) || !IS(LOW, unsigned)) return 4;
    if (!IS(LARGE, unsigned long) || !IS(ONE, unsigned long)) return 5;
    if (!IS(MINUS, long) || !IS(OVER, long) || !IS(MAX, unsigned long)) return 6;
    if (!IS(A, int) || !IS(B, int)) return 7;

    if (flags != 0x80000000 || HIGH < 0) return 8;
    if (wides[1] != 1L << 40 || NEXT - LARGE != 1) return 9;
    if (MINUS >= 0 || OVER != 0x80000000) return 10;
    if (MAX != ~0ul || AFTER != 0x80000000) return 11;
    if (name(ONE) != 1 || name(LARGE) != 2 || name(NEXT) != 3) return 12;

    struct event event = {HIGH | LOW, NEXT};
    if (event.flags != 0x80000001 || event.wide != (1L << 40) + 1) return 13;
    if (sizeof(event) != 16) return 14;
    return 0;
}
