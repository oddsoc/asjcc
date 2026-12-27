/* Checks jumps which depend on a comparison. Returns the number of the failed
   check. */
int calls;
int yes(int n) { calls = calls * 10 + n; return 1; }
int no(int n) { calls = calls * 10 + n; return 0; }

/* one bit for each comparison that's true, when it's negated or not */
#define COMPARE(name, type)                                                   \
    int name(type a, type b) {                                                \
        int r = 0;                                                            \
        if (a == b) r |= 1;                                                   \
        if (a != b) r |= 2;                                                   \
        if (a < b) r |= 4;                                                    \
        if (a <= b) r |= 8;                                                   \
        if (a > b) r |= 16;                                                   \
        if (a >= b) r |= 32;                                                  \
        if (!(a == b)) r |= 64;                                               \
        if (!(a != b)) r |= 128;                                              \
        if (!(a < b)) r |= 256;                                               \
        if (!(a <= b)) r |= 512;                                              \
        if (!(a > b)) r |= 1024;                                              \
        if (!(a >= b)) r |= 2048;                                             \
        if (a) r |= 4096;                                                     \
        if (!a) r |= 8192;                                                    \
        return r;                                                             \
    }
COMPARE(ints, int)
COMPARE(unsigneds, unsigned)
COMPARE(chars, signed char)
COMPARE(longs, long)
COMPARE(pointers, char *)
COMPARE(floats, float)
COMPARE(doubles, double)
COMPARE(long_doubles, long double)

enum {
    EQUAL = 1 | 8 | 32 | 128 | 256 | 1024,
    BELOW = 2 | 4 | 8 | 64 | 1024 | 2048,
    ABOVE = 2 | 16 | 32 | 64 | 256 | 512,
    NEITHER = 2 | 64 | 256 | 512 | 1024 | 2048,
    TRUE = 4096,
    FALSE = 8192
};

int kept(int a, int b) {
    int less = a < b;
    if (less) a += 10;
    return a + less;
}

int logic(int a, int b, int c) {
    int r = 0;
    if (a && b) r |= 1;
    if (a || b) r |= 2;
    if (!(a && b) || c) r |= 4;
    if (!(a || b) && c) r |= 8;
    if ((a || b) && (b || c)) r |= 16;
    if ((a && b) || (b && c)) r |= 32;
    if (!!a && !(b && !c)) r |= 64;
    return r + ((a < b || c) ? 128 : 0) + 256 * (a && !b);
}

int main(void) {
    char text[4];
    double zero = 0, nan = zero / zero;

    if (ints(-1, 1) != (BELOW | TRUE) || ints(0, 0) != (EQUAL | FALSE)) return 1;
    if (ints(5, -7) != (ABOVE | TRUE)) return 2;
    if (unsigneds(-1, 1) != (ABOVE | TRUE)) return 3;
    if (chars(-1, 1) != (BELOW | TRUE) || chars(0, -3) != (ABOVE | FALSE)) return 4;
    if (longs(1L << 40, 0) != (ABOVE | TRUE)) return 5;
    if (pointers(text, text + 1) != (BELOW | TRUE)) return 6;
    if (pointers(0, 0) != (EQUAL | FALSE)) return 7;
    if (floats(1.5f, 2) != (BELOW | TRUE) || floats(-0.0f, 0) != (EQUAL | FALSE)) return 8;
    if (floats(nan, 1) != (NEITHER | TRUE)) return 9;
    if (doubles(3, 2) != (ABOVE | TRUE) || doubles(0, 1) != (BELOW | FALSE)) return 10;
    if (doubles(nan, nan) != (NEITHER | TRUE)) return 11;
    if (doubles(0, nan) != (NEITHER | FALSE)) return 12;
    if (long_doubles(2, 2) != (EQUAL | TRUE)) return 13;
    if (long_doubles(nan, 0) != (NEITHER | TRUE)) return 14;

    if (kept(1, 2) != 12 || kept(2, 1) != 2) return 15;

    for (int i = 0; i < 8; i++) {
        int a = i & 1, b = i >> 1 & 1, c = i >> 2;
        int r = (a & b) + (a | b) * 2 + (!(a & b) | c) * 4 + (!(a | b) & c) * 8
              + ((a | b) & (b | c)) * 16 + ((a & b) | (b & c)) * 32
              + (a & !(b & !c)) * 64 + ((a < b) | c) * 128 + (a & !b) * 256;
        if (logic(a, b, c) != r) return 16;
    }

    /* the second is only evaluated if it's needed */
    if (yes(1) && no(2) && yes(3)) return 17;
    if (no(4) || !yes(5) || !(yes(6) && no(7))) calls += 0; else return 18;
    if (!(no(8) || yes(9)) && yes(1)) return 19;
    if (calls != 1245 && calls != 12456789 ) return 20;

    int n = 0;
    while (n < 10 && !(n == 7)) n++;
    if (n != 7) return 21;
    do n--; while (n > 3 || n == 2);
    if (n != 3) return 22;
    for (; n != 9 && (n < 5 || n >= 5); n += 2) ;
    if (n != 9) return 23;
    return (n > 8 && n < 10 ? !n : 1) ? 24 : 0;
}
