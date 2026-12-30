/* Reversing the bytes of integers. Returns the number of the failed check. */
unsigned short constant16 = __builtin_bswap16(0x1234);
unsigned constant32 = __builtin_bswap32(0x12345678);
unsigned long long constant64 = __builtin_bswap64(0x123456789abcdef0);
char array[__builtin_bswap16(0x0300)];

static int calls;

unsigned next(void) {
    calls++;
    return 0x89abcdef;
}

unsigned short swap16(unsigned short n) { return __builtin_bswap16(n); }
unsigned swap32(unsigned n) { return __builtin_bswap32(n); }
unsigned long long swap64(unsigned long long n) { return __builtin_bswap64(n); }

int main(void) {
    volatile unsigned short s = 0xfe01;
    volatile unsigned i = 0xfedcba98;
    volatile unsigned long long l = 0xfedcba9876543210;
    volatile int negative = -2;

    if (constant16 != 0x3412) return 1;
    if (constant32 != 0x78563412) return 2;
    if (constant64 != 0xf0debc9a78563412) return 3;
    if (sizeof(array) != 3) return 4;

    if (swap16(s) != 0x01fe) return 5;
    if (swap32(i) != 0x98badcfe) return 6;
    if (swap64(l) != 0x1032547698badcfe) return 7;

    /* the argument is converted, and the result is unsigned */
    if (__builtin_bswap16(i) != 0x98ba) return 8;
    if (__builtin_bswap16(negative) != 0xfeff) return 9;
    if (__builtin_bswap32(negative) != 0xfeffffff) return 10;
    if (__builtin_bswap64(negative) != 0xfeffffffffffffff) return 11;
    if (__builtin_bswap32(i) / 2 != 0x4c5d6e7f) return 12;
    if (sizeof(__builtin_bswap16(i)) != 2) return 13;
    if (sizeof(__builtin_bswap32(s)) != 4) return 14;
    if (sizeof(__builtin_bswap64(s)) != 8) return 15;

    if (__builtin_bswap32(next()) != 0xefcdab89) return 16;
    if (calls != 1) return 17;
    return 0;
}
