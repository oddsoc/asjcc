/* Counting leading zeros. Returns the number of the failed check. */
int constant = __builtin_clz(1);
char array[__builtin_clzl(0xff)];
enum { TOP = __builtin_clzll(-1) };

int calls;
unsigned next(void) {
    calls++;
    return 0x1000;
}

int main(void) {
    volatile unsigned i = 1;
    volatile unsigned long l = 1;
    volatile unsigned char c = 0x80;

    if (constant != 31 || sizeof(array) != 56 || TOP != 0) return 1;
    for (int bit = 0; bit < 32; bit++) {
        if (__builtin_clz(i << bit) != 31 - bit) return 2;
        /* the bits below it don't matter */
        if (__builtin_clz((i << bit) | ((i << bit) - 1)) != 31 - bit) return 3;
    }
    for (int bit = 0; bit < 64; bit++) {
        if (__builtin_clzl(l << bit) != 63 - bit) return 4;
        if (__builtin_clzll((l << bit) | (l << bit) / 3) != 63 - bit) return 5;
    }

    /* the argument is converted, and the result is an int */
    if (__builtin_clz(c) != 24 || __builtin_clzl(c) != 56) return 6;
    if (__builtin_clz((l << 40) | 2) != 30) return 7;
    if (__builtin_clzl(-(int)i) != 0) return 8;
    if (sizeof(__builtin_clzl(l)) != 4 || __builtin_clzl(l) - 64 > 0) return 9;
    if (__builtin_clz(next()) != 19 || calls != 1) return 10;
    return 0;
}
